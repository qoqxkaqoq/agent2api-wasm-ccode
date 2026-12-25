//! CCode API 地址与 HTTP 头。
//!
//! 请求只携带 Bearer 鉴权、content-type / accept 与诚实 User-Agent
//! `agent2api-wasm-ccode/0.2.2`；不发送 x-ccode-client、Bun UA 或任何客户端伪装。

use agent2api_wasm_sdk::{http, json, Result, Value};

pub const API_BASE: &str = "https://api.ccode.si/v1";
pub const USER_AGENT: &str = concat!("agent2api-wasm-ccode/", env!("CARGO_PKG_VERSION"));

pub fn json_headers(key: &str) -> Value {
    json!({
        "accept": "application/json",
        "authorization": format!("Bearer {}", key.trim()),
        "user-agent": USER_AGENT,
    })
}

pub fn chat_headers(key: &str) -> Value {
    json!({
        "accept": "text/event-stream",
        "content-type": "application/json",
        "authorization": format!("Bearer {}", key.trim()),
        "user-agent": USER_AGENT,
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
