//! 对话转发：`POST /v1/chat/completions`。
//!
//! messages 原样保留，只强制 `stream=true`。CCode 已是 OpenAI SSE 格式，
//! 校验后转发标准事件；首帧前失败返回 Err，流中失败发结构化 error_event，
//! 上游中断不伪造完成。

use agent2api_wasm_sdk::{self as sdk, http, json, Error, Result, Value};

use super::{
    account, client, errors,
    stream::{self, Action, StreamState},
};

pub fn forward(mut params: Value) -> Result<()> {
    let snapshot = account::Snapshot::read()?;
    let mut body = sdk::take_body(&mut params).unwrap_or(Value::Null);
    drop(params);
    let object = body
        .as_object_mut()
        .ok_or_else(|| Error::http(400, "CCode 请求体必须是 JSON 对象"))?;
    let has_messages = object
        .get("messages")
        .and_then(Value::as_array)
        .is_some_and(|messages| !messages.is_empty());
    if !has_messages {
        return Err(Error::http(400, "CCode 请求必须包含有效消息数组"));
    }
    // messages 原样保留，只强制 OpenAI stream=true。
    object.insert("stream".to_string(), json!(true));
    snapshot.check()?;
    let mut response = match http::open(
        "POST",
        &format!("{}/chat/completions", client::API_BASE),
        client::chat_headers(&snapshot.key),
        Some(&body),
    ) {
        Ok(response) => response,
        Err(error) => return Err(errors::normalize_transport(error, &snapshot.key)),
    };
    snapshot.check()?;
    if !(200..300).contains(&response.status) {
        let status = response.status;
        let retry = client::retry_after(&response);
        let bytes = response.bytes(1024 * 1024)?;
        let body: Value = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
        let mut error = errors::http_error(status, &body, &snapshot.key, retry.as_deref());
        errors::redact(&mut error, &snapshot.key);
        return Err(error);
    }
    let content_type = response
        .header_values("content-type")
        .first()
        .map(|value| (*value).to_ascii_lowercase())
        .or_else(|| {
            response.headers["content-type"]
                .as_str()
                .map(str::to_ascii_lowercase)
        })
        .unwrap_or_default();
    if content_type.contains("text/html") {
        return Err(Error::http(502, "CCode 返回了网页而不是模型回答").with_code("protocol_error"));
    }
    if content_type.contains("application/json") {
        let bytes = response.bytes(4 * 1024 * 1024)?;
        snapshot.check()?;
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| {
            Error::http(502, "CCode 未返回有效的模型响应").with_code("protocol_error")
        })?;
        let frames = stream::json_completion_to_sse(value).map_err(|mut error| {
            errors::redact(&mut error, &snapshot.key);
            error
        })?;
        sdk::stream_head(200)?;
        for frame in frames {
            sdk::stream_bytes(format!("data: {frame}\n\n").as_bytes())?;
        }
        snapshot.check()?;
        return Ok(());
    }
    let mut state = StreamState::new();
    let result = (|| -> Result<()> {
        loop {
            let next = response.read()?;
            snapshot.check()?;
            let Some(bytes) = next else {
                break;
            };
            let step = state.push(&bytes);
            for action in step.actions {
                emit(action)?;
            }
            if let Some(error) = step.error {
                return Err(error);
            }
            if state.complete() {
                return Ok(());
            }
        }
        snapshot.check()?;
        let step = state.finish();
        for action in step.actions {
            emit(action)?;
        }
        if let Some(error) = step.error {
            return Err(error);
        }
        if state.complete() {
            Ok(())
        } else {
            Err(Error::http(502, "CCode 上游流提前中断，未收到完整结束标记")
                .with_code("runtime_stream_interrupted"))
        }
    })();
    match result {
        Ok(()) => snapshot.check(),
        Err(mut error) => {
            errors::redact(&mut error, &snapshot.key);
            if error.status.is_none() {
                error.status = match error.code.as_deref() {
                    Some("forbidden") => None,
                    Some("timeout" | "network_timeout" | "upstream_timeout") => Some(504),
                    Some("aborted" | "ABORT_ERR" | "cancelled") => Some(499),
                    _ => Some(502),
                };
            }
            if state.started() && !state.complete() {
                let _ = sdk::stream_event(&errors::error_event(&error));
            }
            Err(error)
        }
    }
}

fn emit(action: Action) -> Result<()> {
    match action {
        Action::Head => sdk::stream_head(200),
        Action::Data(data) => sdk::stream_bytes(format!("data: {data}\n\n").as_bytes()),
        Action::Done => sdk::stream_bytes(b"data: [DONE]\n\n"),
    }
}
