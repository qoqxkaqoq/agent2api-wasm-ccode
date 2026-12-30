//! 模型目录：宿主 catalog 缓存、60 秒 TTL、`GET /v1/models` 映射与静态兜底。
//!
//! `-free` 孪生条目被过滤；空目录不覆盖上次成功值；无缓存时回退 6 个静态模型。
//! 刷新失败保留当前清单并附带 message，不伪造远程成功。

use agent2api_wasm_sdk::{self as sdk, json, Error, Result, Value};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use super::{account, client, errors};

pub const TTL_MS: i64 = 60_000;
const MAX_MODELS: usize = 4096;
const MAX_SNAPSHOT_BYTES: usize = 256 * 1024;

thread_local! {
    /// 按账号 identity（不是 API Key）记录 /models 限流退避截止时间。
    static RETRY_UNTIL: RefCell<BTreeMap<String, i64>> = const { RefCell::new(BTreeMap::new()) };
}

fn retry_until(identity: &str) -> Option<i64> {
    RETRY_UNTIL.with(|map| map.borrow().get(identity).copied())
}

fn set_retry_until(identity: &str, until: i64) {
    RETRY_UNTIL.with(|map| {
        map.borrow_mut().insert(identity.to_string(), until);
    });
}

fn clear_retry_until(identity: &str) {
    RETRY_UNTIL.with(|map| {
        map.borrow_mut().remove(identity);
    });
}

/// 限流退避截止时间：至少 60 秒 TTL，否则按 Retry-After（秒或 HTTP-date）。
pub fn backoff_until(now: i64, retry_after: Option<&str>) -> i64 {
    let delay = retry_after
        .and_then(|raw| errors::retry_after_delay_ms(raw, now))
        .unwrap_or(0);
    now.saturating_add(TTL_MS.max(delay))
}

/// 原 JS 插件的 6 个静态兜底模型（id、显示名、上下文、最大输出、是否推理）。
pub const FALLBACK_MODELS: [(&str, &str, u64, u64, bool); 6] = [
    ("glm-5.3", "GLM 5.3", 1_048_576, 943_718, true),
    ("glm-5.3-flash", "GLM 5.3 Flash", 1_048_576, 943_717, false),
    ("kimi-k3.1-pro", "Kimi K3.1 Pro", 1_048_576, 943_718, true),
    (
        "deepseek-v4.1-flash",
        "DeepSeek V4.1 Flash",
        1_048_576,
        943_718,
        false,
    ),
    ("qwen-4-max", "Qwen 4 Max", 1_000_000, 943_718, true),
    ("qwen-3.8-max", "Qwen 3.8 Max", 1_000_000, 943_718, false),
];

fn model_value(id: &str, name: &str, context: u64, output: u64, reasoning: bool) -> Value {
    json!({
        "id": id,
        "name": name,
        "supportsToolCall": true,
        "supportsReasoning": reasoning,
        "maxInputTokens": context,
        "maxOutputTokens": output,
    })
}

pub fn fallback_models() -> Vec<Value> {
    FALLBACK_MODELS
        .iter()
        .map(|(id, name, context, output, reasoning)| {
            model_value(id, name, *context, *output, *reasoning)
        })
        .collect()
}

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| {
            value
                .as_str()
                .and_then(|text| text.trim().parse::<f64>().ok())
        })
        .filter(|number| number.is_finite())
}

/// `-free` 孪生与正名同价同能力，外部调用没有收益，目录中过滤掉。
pub fn is_chat_model(entry: &Value) -> bool {
    entry["id"]
        .as_str()
        .map(str::trim)
        .is_some_and(|id| !id.is_empty() && !id.ends_with("-free"))
}

pub fn entry_to_model(entry: &Value, base: Option<&Value>) -> Value {
    let id = entry["id"].as_str().map(str::trim).unwrap_or("");
    let name = ["display_name", "name"]
        .iter()
        .find_map(|key| {
            entry[*key]
                .as_str()
                .map(str::trim)
                .filter(|name| !name.is_empty() && name.chars().count() <= 512)
        })
        .unwrap_or(id);
    let context = number(&entry["context_window"])
        .filter(|value| *value > 0.0)
        .map(|value| value as u64)
        .or_else(|| base.and_then(|value| value["maxInputTokens"].as_u64()))
        .unwrap_or(131_072);
    let output = number(&entry["max_output_tokens"])
        .filter(|value| *value > 0.0)
        .map(|value| value as u64)
        .or_else(|| base.and_then(|value| value["maxOutputTokens"].as_u64()))
        .unwrap_or(16_384);
    let tool_call = base
        .and_then(|value| value["supportsToolCall"].as_bool())
        .unwrap_or(true);
    let base_reasoning = base.and_then(|value| value["supportsReasoning"].as_bool());
    let reasoning = match entry
        .get("capabilities")
        .and_then(|caps| caps.get("reasoning"))
    {
        Some(Value::Object(capability)) => {
            let efforts = capability
                .get("efforts")
                .and_then(Value::as_array)
                .is_some_and(|efforts| !efforts.is_empty());
            if efforts {
                true
            } else {
                base_reasoning.unwrap_or(false)
            }
        }
        _ => base_reasoning.unwrap_or(false),
    };
    json!({
        "id": id,
        "name": name,
        "supportsToolCall": tool_call,
        "supportsReasoning": reasoning,
        "maxInputTokens": context,
        "maxOutputTokens": output,
    })
}

pub fn catalog_to_models(payload: &Value, base: &[Value]) -> Result<Vec<Value>> {
    let rows = payload["data"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let mut seen = BTreeSet::new();
    let mut models = Vec::new();
    for row in rows {
        if !row.is_object() || !is_chat_model(row) {
            continue;
        }
        let id = row["id"].as_str().map(str::trim).unwrap_or("");
        if id.is_empty() || id.len() > 512 || id.chars().any(char::is_control) {
            continue;
        }
        if !seen.insert(id.to_ascii_lowercase()) {
            continue;
        }
        let base_model = base.iter().find(|model| model["id"].as_str() == Some(id));
        models.push(entry_to_model(row, base_model));
        if models.len() > MAX_MODELS {
            return Err(Error::http(502, "CCode 模型目录超过条目限制"));
        }
    }
    if models.is_empty() {
        return Err(Error::http(
            502,
            "CCode catalog has no chat models; the key may be Free (app-only) or have no external models enabled. External API access requires Starter or Pro / CCode 模型目录为空：当前 Key 可能是 Free（仅限官方 App）或未启用外部模型；外部 API 调用需要 Starter 或 Pro",
        ));
    }
    Ok(models)
}

pub fn build_refreshed(payload: &Value, base: &[Value], refreshed_at: i64) -> Result<Value> {
    let models = catalog_to_models(payload, base)?;
    Ok(json!({
        "refreshed": true,
        "count": models.len(),
        "models": models,
        "meta": { "remote": true, "refreshed_at": refreshed_at },
    }))
}

pub fn outcome(mut list: Value, refreshed: bool, message: Option<String>) -> Value {
    list["refreshed"] = json!(refreshed);
    list["count"] = json!(list["models"].as_array().map(Vec::len).unwrap_or(0));
    if let Some(message) = message {
        list["message"] = json!(message);
    }
    list
}

pub fn within_ttl(previous: &Value, now: i64, force: bool) -> bool {
    if force || previous["meta"]["remote"] != true {
        return false;
    }
    let refreshed_at = previous["meta"]["refreshed_at"].as_i64().unwrap_or(0);
    let age = now.saturating_sub(refreshed_at);
    (0..TTL_MS).contains(&age)
}

pub fn fallback_snapshot() -> Value {
    json!({
        "models": fallback_models(),
        "meta": { "remote": false, "refreshed_at": 0 },
    })
}

pub fn cached() -> Result<Value> {
    let cached = sdk::catalog::cached()?;
    if cached["models"]
        .as_array()
        .is_some_and(|models| !models.is_empty())
        && cached["meta"].is_object()
    {
        Ok(json!({ "models": cached["models"], "meta": cached["meta"] }))
    } else {
        Ok(fallback_snapshot())
    }
}

pub fn list(_params: &Value) -> Result<Value> {
    cached()
}

fn fetch_models(key: &str, identity: &str) -> Result<Value> {
    let response = client::get_json("/models", key, 10_000, 4 * 1024 * 1024)?;
    let now = sdk::now();
    if !(200..300).contains(&response.status) {
        if matches!(response.status, 429 | 503 | 529) {
            set_retry_until(
                identity,
                backoff_until(now, response.retry_after.as_deref()),
            );
        }
        return Err(errors::http_error(
            response.status,
            &response.data,
            key,
            response.retry_after.as_deref(),
        ));
    }
    if response
        .data
        .get("error")
        .is_some_and(|error| !error.is_null())
    {
        return Err(errors::http_error(502, &response.data, key, None));
    }
    let base = fallback_models();
    build_refreshed(&response.data, &base, now)
}

/// 宿主未授予账号上下文（`params.account` 为空）时的提示。
///
/// 这种调用来自主程序的全局「刷新模型列表」（没有指定账号、也没有可选的 CCode 账号）。
/// 此时**不能**调用 `account.get`：主程序会以 `forbidden`「当前操作未被主程序授予账号上下文」
/// 拒绝，而 `forbidden` 属于必须原样传播的宿主失败，用户就会看到
/// 「刷新模型列表失败：当前操作未被主程序授予账号上下文」。
pub const NO_ACCOUNT_MESSAGE: &str = "CCode 模型目录刷新需要账号：本次调用未指定 CCode 账号，已保留当前清单；请先在 CCode 供应商下添加 sk- API Key 账号";

pub fn refresh(params: &Value) -> Result<Value> {
    if params["account"].as_str().is_none_or(str::is_empty) {
        let previous = cached().unwrap_or_else(|_| fallback_snapshot());
        return Ok(outcome(
            previous,
            false,
            Some(NO_ACCOUNT_MESSAGE.to_string()),
        ));
    }
    let previous = cached()?;
    let force = params["force"].as_bool().unwrap_or(false);
    let now = sdk::now();
    if within_ttl(&previous, now, force) {
        return Ok(outcome(previous, false, None));
    }
    let snapshot = match account::Snapshot::read() {
        Ok(snapshot) => snapshot,
        Err(error) if errors::propagate_host_failure(&error) => return Err(error),
        Err(error) => {
            return Ok(outcome(
                previous,
                false,
                Some(format!(
                    "CCode 模型目录刷新需要有效账号，请先登录并粘贴 sk- API Key：{}",
                    errors::redact_text(&error.message, "")
                )),
            ));
        }
    };
    let identity = snapshot.identity();
    if !force {
        if let Some(until) = retry_until(&identity) {
            if now < until {
                let seconds = (until - now).saturating_add(999) / 1000;
                return Ok(outcome(
                    previous,
                    false,
                    Some(format!(
                        "CCode 模型目录处于限流退避，约 {seconds} 秒后重试（保留现有清单）"
                    )),
                ));
            }
        }
    }
    let result = fetch_models(&snapshot.key, &identity);
    snapshot.check()?;
    match result {
        Ok(refreshed) => {
            clear_retry_until(&identity);
            if refreshed.to_string().len() > MAX_SNAPSHOT_BYTES {
                return Ok(outcome(
                    previous,
                    false,
                    Some("CCode 模型目录超过宿主限额（保留现有清单）".to_string()),
                ));
            }
            Ok(outcome(refreshed, true, None))
        }
        Err(error) if errors::propagate_host_failure(&error) => Err(error),
        Err(error) => Ok(outcome(
            previous,
            false,
            Some(format!(
                "CCode 模型目录未能刷新，已保留当前清单：{}",
                errors::redact_text(&error.message, &snapshot.key)
            )),
        )),
    }
}
