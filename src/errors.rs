//! CCode 错误分类与密钥脱敏。
//!
//! 401 登录失效、402 额度/余额不足、429 限流、403 plan_required 与普通 403 分别归类；
//! 所有对外错误文本都会隐藏完整 API Key。

use agent2api_wasm_sdk::{self as sdk, json, Error, Value};

pub const DEFAULT_MESSAGE: &str = "CCode 上游错误";

/// 原项目的双语升级提示：free plan 仅限官方应用，外部调用需要 Starter/Pro。
pub fn plan_required_message() -> String {
    "CCode's free plan works in the CCode app only; calling the API from other tools needs a Starter or Pro plan (app.ccode.si/plans). If you already have a paid plan, make sure you signed in with the API key created at app.ccode.si/keys. / CCode free plan 只能在官方应用内使用；从外部工具调用需要 Starter 或 Pro plan（app.ccode.si/plans）。若你已是付费 plan，请确认登录用的是 /keys 页创建的 API key。".to_string()
}

/// 隐藏完整 Key，并把看起来像 CCode API Key 的 `sk-...` 片段一并脱敏。
/// 只在词边界命中 `sk-`，不会误伤 `risk-free` / `task-force` 之类的普通文本。
pub fn redact_text(text: &str, key: &str) -> String {
    let input = if key.is_empty() {
        text.to_string()
    } else {
        text.replace(key, "[redacted]")
    };
    let mut output = String::new();
    let mut rest = input.as_str();
    while let Some(start) = rest.find("sk-") {
        let bytes = rest.as_bytes();
        let boundary =
            start == 0 || !(bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_');
        if !boundary {
            output.push_str(&rest[..start + 3]);
            rest = &rest[start + 3..];
            continue;
        }
        output.push_str(&rest[..start]);
        let after = &rest[start + 3..];
        let length = after
            .bytes()
            .take_while(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
            .count();
        if length >= 3 {
            output.push_str("[redacted]");
            rest = &after[length..];
        } else {
            output.push_str("sk-");
            rest = after;
        }
    }
    output.push_str(rest);
    output.chars().take(4096).collect()
}

pub fn redact(error: &mut Error, key: &str) {
    error.message = redact_text(&error.message, key);
}

pub fn message(body: &Value) -> String {
    let candidates = [
        body["error"]["message"].as_str(),
        body["message"].as_str(),
        body["error"].as_str(),
        body["error"]["msg"].as_str(),
        body.as_str(),
    ];
    for candidate in candidates.into_iter().flatten() {
        let trimmed = candidate.trim();
        if !trimmed.is_empty() {
            return trimmed.chars().take(8192).collect();
        }
    }
    DEFAULT_MESSAGE.to_string()
}

pub fn code(body: &Value) -> String {
    [
        body["error"]["code"].as_str(),
        body["code"].as_str(),
        body["error"]["type"].as_str(),
        body["type"].as_str(),
    ]
    .into_iter()
    .flatten()
    .map(|value| value.trim().to_ascii_lowercase())
    .find(|value| !value.is_empty())
    .unwrap_or_default()
}

pub fn upstream_code(body: &Value) -> Option<i64> {
    [
        body.get("upstreamCode"),
        body.get("upstream_code"),
        body.get("code"),
        body["error"].get("code"),
    ]
    .into_iter()
    .flatten()
    .find_map(Value::as_i64)
}

pub fn authentication_failure(body: &Value) -> bool {
    let lower = message(body).to_ascii_lowercase();
    matches!(
        code(body).as_str(),
        "unauthorized" | "authentication_error" | "invalid_api_key" | "invalid_token"
    ) || [
        "invalid 'authorization' header",
        "invalid authorization header",
        "invalid api key",
        "invalid token",
        "api key has expired",
        "not signed in",
    ]
    .iter()
    .any(|pattern| lower.contains(pattern))
}

fn numeric(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| {
            value
                .as_str()
                .and_then(|text| text.trim().parse::<f64>().ok())
        })
        .filter(|number| number.is_finite())
}

fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// 解析 RFC 3339 时间（支持 `Z` 与 `±HH:MM` 偏移）为毫秒时间戳。
pub fn parse_rfc3339_ms(raw: &str) -> Option<i64> {
    let text = raw.trim();
    if !text.is_ascii() || text.len() < 20 {
        return None;
    }
    let bytes = text.as_bytes();
    if bytes[4] != b'-'
        || bytes[7] != b'-'
        || !matches!(bytes[10], b'T' | b't' | b' ')
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    let year: i64 = text[0..4].parse().ok()?;
    let month: i64 = text[5..7].parse().ok()?;
    let day: i64 = text[8..10].parse().ok()?;
    let hour: i64 = text[11..13].parse().ok()?;
    let minute: i64 = text[14..16].parse().ok()?;
    let second: i64 = text[17..19].parse().ok()?;
    if !(1..=12).contains(&month)
        || day < 1
        || day > days_in_month(year, month)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let mut index = 19usize;
    let mut millis = 0i64;
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        let start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index == start {
            return None;
        }
        let fraction = &text[start..index];
        let mut digits: String = fraction.chars().take(3).collect();
        while digits.len() < 3 {
            digits.push('0');
        }
        millis = digits.parse().ok()?;
    }
    let offset_seconds = match bytes.get(index).copied() {
        Some(b'Z' | b'z') => {
            index += 1;
            0i64
        }
        Some(b'+' | b'-') => {
            let sign = if bytes[index] == b'-' { -1i64 } else { 1i64 };
            index += 1;
            if index + 5 > bytes.len() || bytes[index + 2] != b':' {
                return None;
            }
            let offset_hour: i64 = text[index..index + 2].parse().ok()?;
            let offset_minute: i64 = text[index + 3..index + 5].parse().ok()?;
            if offset_hour > 23 || offset_minute > 59 {
                return None;
            }
            index += 5;
            sign * (offset_hour * 3600 + offset_minute * 60)
        }
        _ => return None,
    };
    if index != bytes.len() {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let seconds = days * 86_400 + hour * 3600 + minute * 60 + second - offset_seconds;
    Some(seconds * 1000 + millis)
}

/// 解析 HTTP-date（IMF-fixdate，如 `Wed, 21 Oct 2015 07:28:00 GMT`）为毫秒时间戳。
pub fn parse_http_date_ms(raw: &str) -> Option<i64> {
    let text = raw.trim();
    if !text.is_ascii() {
        return None;
    }
    let parts: Vec<&str> = text.split_whitespace().collect();
    if parts.len() != 6 || !parts[0].ends_with(',') || parts[5] != "GMT" {
        return None;
    }
    let day: i64 = parts[1].parse().ok()?;
    let month = match parts[2] {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    };
    let year: i64 = parts[3].parse().ok()?;
    let time: Vec<&str> = parts[4].split(':').collect();
    if time.len() != 3 {
        return None;
    }
    let hour: i64 = time[0].parse().ok()?;
    let minute: i64 = time[1].parse().ok()?;
    let second: i64 = time[2].parse().ok()?;
    if day < 1
        || day > days_in_month(year, month)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=60).contains(&second)
    {
        return None;
    }
    let days = days_from_civil(year, month, day);
    Some((days * 86_400 + hour * 3600 + minute * 60 + second) * 1000)
}

/// 解析 Retry-After（秒数或 HTTP-date）为相对当前时间的毫秒延迟。
pub fn retry_after_delay_ms(raw: &str, now: i64) -> Option<i64> {
    let text = raw.trim();
    if text.is_empty() {
        return None;
    }
    if text.bytes().all(|byte| byte.is_ascii_digit()) {
        let seconds: i64 = text.parse().ok()?;
        if seconds > 31_536_000 {
            return None;
        }
        return Some(seconds * 1000);
    }
    parse_http_date_ms(text).map(|at| at.saturating_sub(now).max(0))
}

pub fn timestamp(value: &Value) -> Option<i64> {
    if let Some(raw) = value.as_str() {
        return parse_rfc3339_ms(raw).filter(|at| *at > 0);
    }
    numeric(value)
        .filter(|at| *at > 0.0 && *at <= 8.64e15)
        .map(|at| {
            if at < 1e12 {
                (at * 1000.0) as i64
            } else {
                at as i64
            }
        })
}

fn reset_at(body: &Value, retry_after: Option<&str>, now: i64) -> Option<i64> {
    for value in [
        body.get("reset_at"),
        body.get("resetAt"),
        body["error"].get("reset_at"),
        body["error"].get("resetAt"),
    ] {
        if let Some(at) = value.and_then(timestamp) {
            return Some(at);
        }
    }
    let seconds = [
        body.get("retry_after"),
        body.get("retryAfter"),
        body["error"].get("retry_after"),
        body["error"].get("retryAfter"),
    ]
    .into_iter()
    .flatten()
    .find_map(numeric)
    .filter(|seconds| *seconds > 0.0 && *seconds <= 31_536_000.0);
    if let Some(seconds) = seconds {
        return Some(now.saturating_add((seconds * 1000.0) as i64));
    }
    if let Some(raw) = retry_after {
        let trimmed = raw.trim();
        if let Ok(seconds) = trimmed.parse::<i64>() {
            if (1..=31_536_000).contains(&seconds) {
                return Some(now.saturating_add(seconds * 1000));
            }
        }
        if let Some(at) = parse_http_date_ms(trimmed)
            .or_else(|| parse_rfc3339_ms(trimmed))
            .filter(|at| *at > 0)
        {
            return Some(at);
        }
    }
    None
}

pub(crate) fn classify_at(status: u16, body: &Value, now: i64) -> Value {
    let raw = message(body);
    let lower = raw.to_ascii_lowercase();
    let reported = code(body);
    let blocked = matches!(
        reported.as_str(),
        "content_filter" | "content_policy_refused" | "content_blocked"
    ) || [
        "content_policy",
        "content policy",
        "content_filter",
        "content blocked",
        "blocked by security policy",
        "unapproved channel",
        "illegal api invocation",
    ]
    .iter()
    .any(|pattern| lower.contains(pattern));
    let plan_required = status == 403 && reported == "plan_required";
    // 宿主只接受这四种 kind；更细的上游语义保留在 HTTP status 与 Error.code 中。
    let (kind, mapped) = if blocked {
        ("content_blocked", 400u16)
    } else if plan_required {
        ("fatal", 403)
    } else if status == 401 || authentication_failure(body) {
        ("token_expired", 401)
    } else if status == 402 || status == 429 {
        ("quota_limited", status)
    } else {
        let mapped = if (400..600).contains(&status) {
            status
        } else {
            502
        };
        ("fatal", mapped)
    };
    let default_message = match kind {
        "token_expired" => "Invalid CCode key, sign in again / CCode 密钥无效，请重新登录",
        "quota_limited" if status == 429 => {
            "CCode rate limit exceeded / CCode 请求过于频繁，请稍后重试"
        }
        "quota_limited" => "CCode credits exhausted / CCode 额度或余额不足",
        "content_blocked" => "CCode content blocked / CCode 内容被安全策略拒绝",
        "fatal" if status == 403 => {
            "CCode permission denied / CCode 权限不足或当前套餐不支持该操作"
        }
        _ => DEFAULT_MESSAGE,
    };
    let text = if plan_required {
        plan_required_message()
    } else if raw == DEFAULT_MESSAGE {
        default_message.to_string()
    } else {
        raw
    };
    json!({
        "kind": kind,
        "status": mapped,
        "message": redact_text(&text, ""),
        "upstream_code": upstream_code(body),
        "reset_at": reset_at(body, None, now),
    })
}

pub fn classify(status: u16, body: &Value) -> Value {
    classify_at(status, body, sdk::now())
}

pub fn http_error(status: u16, body: &Value, key: &str, retry_after: Option<&str>) -> Error {
    let now = sdk::now();
    let class = classify_at(status, body, now);
    let kind = class["kind"].as_str().unwrap_or("fatal");
    let mapped = class["status"]
        .as_u64()
        .and_then(|value| u16::try_from(value).ok())
        .unwrap_or(502);
    let reported = code(body);
    let safe_reported = !reported.is_empty()
        && reported.len() <= 128
        && reported
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'));
    let plan_required = status == 403 && reported == "plan_required";
    let fallback = match kind {
        "content_blocked" => "content_filter",
        "token_expired" => "authentication_error",
        "quota_limited" if mapped == 429 => "rate_limit",
        "quota_limited" => "quota_limited",
        _ if mapped == 400 || mapped == 422 => "invalid_request_error",
        _ if mapped == 403 => "permission_denied",
        _ if mapped == 404 => "not_found",
        _ if mapped == 413 => "request_too_large",
        _ => "upstream_error",
    };
    let error_code = if plan_required {
        "plan_required".to_string()
    } else if safe_reported {
        reported
    } else {
        fallback.to_string()
    };
    let mut error = Error::http(
        mapped,
        redact_text(class["message"].as_str().unwrap_or(DEFAULT_MESSAGE), key),
    )
    .with_code(error_code);
    error.upstream_code = class["upstream_code"].as_i64();
    error.reset_at = reset_at(body, retry_after, now);
    error
}

fn status_of(value: &Value) -> Option<u16> {
    value
        .as_u64()
        .or_else(|| {
            value
                .as_str()
                .and_then(|text| text.trim().parse::<u64>().ok())
        })
        .and_then(|value| u16::try_from(value).ok())
        .filter(|status| (400..600).contains(status))
}

pub fn event_error(event: &Value) -> Error {
    let mut body = event.clone();
    let raw = message(event);
    let trimmed = raw.trim().trim_start_matches('<');
    let digits: String = trimmed.chars().take_while(char::is_ascii_digit).collect();
    let embedded = (digits.len() == 3)
        .then(|| digits.parse::<u16>().ok())
        .flatten()
        .filter(|status| (400..600).contains(status));
    if let Some(start) = raw.find('{') {
        if let Ok(parsed) = serde_json::from_str::<Value>(&raw[start..]) {
            if parsed.is_object() {
                body = parsed;
            }
        }
    }
    let mut status = embedded
        .or_else(|| status_of(&event["error"]["statusCode"]))
        .or_else(|| status_of(&event["statusCode"]))
        .or_else(|| status_of(&event["error"]["status"]))
        .or_else(|| status_of(&event["status"]))
        .or_else(|| status_of(&body["error"]["statusCode"]))
        .or_else(|| status_of(&body["error"]["status"]))
        .or_else(|| status_of(&body["statusCode"]))
        .or_else(|| status_of(&body["status"]))
        .unwrap_or(502);
    if code(&body) == "plan_required" {
        status = 403;
    }
    http_error(status, &body, "", None)
}

pub fn error_event(error: &Error) -> Value {
    let status = error.status.unwrap_or(502);
    let mut frame = json!({
        "error": {
            "message": error.message,
            "status": status,
            "type": error.code,
            "code": error.code,
            "upstreamCode": error.upstream_code,
            "resetAt": error.reset_at,
        }
    });
    if let Some(reset) = error.reset_at.filter(|at| *at > 0) {
        let now = sdk::now();
        if reset > now {
            frame["retry_after"] = json!((reset - now).saturating_add(999) / 1000);
        }
    }
    frame
}

/// 宿主控制面失败（账号变更、权限拒绝、取消等）必须原样传播；超时按普通失败处理。
pub fn propagate_host_failure(error: &Error) -> bool {
    matches!(
        error.code.as_deref(),
        Some(
            "forbidden"
                | "aborted"
                | "ABORT_ERR"
                | "cancelled"
                | "plugin_unavailable"
                | "plugin_resource_limit"
                | "plugin_protocol_error"
                | "account_changed"
        )
    ) || error.status == Some(499)
}

pub fn normalize_transport(mut error: Error, key: &str) -> Error {
    redact(&mut error, key);
    if error.status.is_none() {
        error.status = match error.code.as_deref() {
            Some("forbidden") => None,
            Some("timeout" | "network_timeout" | "upstream_timeout") => Some(504),
            Some("aborted" | "ABORT_ERR" | "cancelled") => Some(499),
            _ => Some(502),
        };
    }
    error
}

pub fn unreachable(mut error: Error, key: &str) -> Error {
    redact(&mut error, key);
    if error.status.is_none() {
        error.status = match error.code.as_deref() {
            Some("timeout" | "network_timeout" | "upstream_timeout") => Some(504),
            Some("aborted" | "ABORT_ERR" | "cancelled") => Some(499),
            _ => Some(502),
        };
    }
    if error.code.is_none() {
        error.code = Some("ccode_unreachable".to_string());
    }
    let message = error.message.clone();
    error.message = format!("CCode unreachable: {message} / CCode 不可达：{message}");
    error
}

pub fn status_param(params: &Value) -> u16 {
    params["status"]
        .as_u64()
        .or_else(|| {
            params["status"]
                .as_str()
                .and_then(|text| text.trim().parse::<u64>().ok())
        })
        .and_then(|value| u16::try_from(value).ok())
        .filter(|status| (100..600).contains(status))
        .unwrap_or(502)
}

pub fn is_error_response(status: u16, body: &Value) -> bool {
    status >= 400
        || body["type"] == "error"
        || body.get("error").is_some_and(|value| !value.is_null())
}
