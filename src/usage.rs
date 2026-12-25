//! CCode 额度查询：`GET /v1/limits` 的 5 小时/周/月美元池与 `GET /v1/key` 的付费余额。
//!
//! 输出对齐官方 windows schema：`amount` 为已用美元、`remaining` / `limit` 为美元、
//! `remainingPercent` 为剩余百分比、`resetsAt` 为毫秒时间戳。free plan 的
//! `credits.limit=0` 不产生余额窗口；`/key` 失败只记 warning，`/limits` 失败返回结构化错误。

use agent2api_wasm_sdk::{json, Error, Result, Value};

use super::{account, client, errors};

const WINDOWS: [(&str, &str, i64); 3] = [
    ("five_hour", "5-hour / 5 小时池", 5 * 3600),
    ("weekly", "Weekly / 周池", 7 * 86_400),
    ("monthly", "Monthly / 月池", 30 * 86_400),
];

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| {
            value
                .as_str()
                .and_then(|text| text.trim().parse::<f64>().ok())
        })
        .filter(|number| number.is_finite() && *number >= 0.0 && *number <= 1e12)
}

fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

pub fn fmt_usd(value: f64) -> String {
    let number = if value.is_finite() { value } else { 0.0 };
    let absolute = number.abs();
    let rounded = if absolute >= 100.0 {
        number.round()
    } else if absolute >= 1.0 {
        (number * 100.0).round() / 100.0
    } else if absolute >= 0.01 {
        (number * 1000.0).round() / 1000.0
    } else {
        (number * 100_000.0).round() / 100_000.0
    };
    format!("{rounded}")
}

pub fn limits_to_windows(data: &Value) -> Result<Vec<Value>> {
    let windows = data
        .get("windows")
        .and_then(Value::as_object)
        .ok_or_else(|| Error::http(502, "CCode quota response is empty / CCode 额度响应为空"))?;
    let mut out = Vec::new();
    for (key, label, span) in WINDOWS {
        let Some(window) = windows.get(key).filter(|value| value.is_object()) else {
            continue;
        };
        let Some(limit) = number(&window["limit"]).filter(|limit| *limit > 0.0) else {
            continue;
        };
        let used = number(&window["used"]).unwrap_or(0.0);
        let remaining = number(&window["remaining"]).unwrap_or_else(|| (limit - used).max(0.0));
        let remaining_percent = round1((remaining / limit * 100.0).clamp(0.0, 100.0));
        let resets_at = errors::timestamp(&window["resets_at"]);
        out.push(json!({
            "label": label,
            "window": key,
            "key": key,
            "unit": "USD",
            "amount": used,
            "remaining": remaining,
            "limit": limit,
            "remainingPercent": remaining_percent,
            "resetsAt": resets_at,
            "span": span,
            "display": format!("${} / ${}", fmt_usd(used), fmt_usd(limit)),
        }));
    }
    Ok(out)
}

pub fn key_to_balance(data: &Value) -> Option<Value> {
    let credits = data.get("credits")?;
    let limit = number(&credits["limit"]).filter(|limit| *limit > 0.0)?;
    let used = number(&credits["used"]).unwrap_or(0.0);
    let remaining = number(&credits["remaining"]).unwrap_or_else(|| (limit - used).max(0.0));
    let remaining_percent = round1((remaining / limit * 100.0).clamp(0.0, 100.0));
    Some(json!({
        "label": "Balance / 余额",
        "window": "credits",
        "key": "credits",
        "unit": "USD",
        "amount": used,
        "remaining": remaining,
        "limit": limit,
        "remainingPercent": remaining_percent,
        "resetsAt": Value::Null,
        "span": 30 * 86_400,
        "display": format!("${} left of ${}", fmt_usd(remaining), fmt_usd(limit)),
    }))
}

pub fn query() -> Result<Value> {
    let snapshot = account::Snapshot::read()?;
    let limits = match client::get_json("/limits", &snapshot.key, 10_000, 1024 * 1024) {
        Ok(response) => response,
        Err(error) if errors::propagate_host_failure(&error) => return Err(error),
        Err(error) => return Err(errors::unreachable(error, &snapshot.key)),
    };
    if !(200..300).contains(&limits.status) {
        return Err(errors::http_error(
            limits.status,
            &limits.data,
            &snapshot.key,
            limits.retry_after.as_deref(),
        ));
    }
    let mut windows = limits_to_windows(&limits.data)?;
    let plan_id = limits.data["plan"]
        .as_str()
        .map(str::trim)
        .filter(|plan| !plan.is_empty())
        .unwrap_or("unknown");
    let mut warnings = Vec::new();
    match client::get_json("/key", &snapshot.key, 5_000, 1024 * 1024) {
        Ok(response) if (200..300).contains(&response.status) => {
            if let Some(balance) = key_to_balance(&response.data) {
                windows.push(balance);
            }
        }
        Ok(response) => warnings.push(errors::redact_text(
            &format!(
                "CCode balance query failed (HTTP {}) / CCode 余额查询失败（HTTP {}）",
                response.status, response.status
            ),
            &snapshot.key,
        )),
        Err(error) if errors::propagate_host_failure(&error) => return Err(error),
        Err(error) => warnings.push(errors::redact_text(
            &format!(
                "CCode balance unreachable: {} / CCode 余额不可达：{}",
                error.message, error.message
            ),
            &snapshot.key,
        )),
    }
    snapshot.check()?;
    Ok(json!({
        "provider": "ccode",
        "unit": "%",
        "plan": format!("CCode {plan_id}"),
        "windows": windows,
        "warnings": warnings,
    }))
}
