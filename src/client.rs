//! CCode API 地址与 HTTP 头。
//!
//! chat 请求按官方 CLI 的运行时身份发送：`user-agent: Bun/1.4.2` 与
//! `x-ccode-client: ccode/1.12.9`。只读端点（models / limits / key）
//! 沿用插件自身的 `agent2api-wasm-ccode/<version>` UA，并同样带上
//! `x-ccode-client` 客户端标识头。

use agent2api_wasm_sdk::{http, json, Result, Value};

pub const API_BASE: &str = "https://api.ccode.si/v1";
pub const USER_AGENT: &str = concat!("agent2api-wasm-ccode/", env!("CARGO_PKG_VERSION"));

/// 官方 CLI 当前版本的客户端标识。
pub const CLIENT_TAG: &str = "ccode/1.12.9";

/// 官方 CLI（Bun 运行时）的默认 User-Agent；chat 端点对该值敏感。
pub const CHAT_USER_AGENT: &str = "Bun/1.4.2";

pub fn json_headers(key: &str) -> Value {
    json!({
        "accept": "application/json",
        "authorization": format!("Bearer {}", key.trim()),
        "user-agent": USER_AGENT,
        "x-ccode-client": CLIENT_TAG,
    })
}

pub fn chat_headers(key: &str) -> Value {
    json!({
        "accept": "text/event-stream",
        "content-type": "application/json",
        "authorization": format!("Bearer {}", key.trim()),
        "user-agent": CHAT_USER_AGENT,
        "x-ccode-client": CLIENT_TAG,
    })
}

pub struct JsonResponse {
    pub status: u16,
    pub data: Value,
    pub retry_after: Option<String>,
}

pub fn retry_after(response: &http::Response) -> Option<String> {
    response
        .header_values("retry-after")
        .first()
        .map(|value| (*value).to_string())
}

pub fn get_json(path: &str, key: &str, timeout_ms: u64, limit: usize) -> Result<JsonResponse> {
    let response = http::open_timeout(
        "GET",
        &format!("{API_BASE}{path}"),
        json_headers(key),
        None,
        timeout_ms,
    )?;
    let status = response.status;
    let retry = retry_after(&response);
    let bytes = response.bytes(limit)?;
    let data = serde_json::from_slice::<Value>(&bytes)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    Ok(JsonResponse {
        status,
        data,
        retry_after: retry,
    })
}
