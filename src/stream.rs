//! 标准 OpenAI Chat SSE 校验与转发状态机。
//!
//! CCode 已返回 OpenAI 格式：用 `sdk::sse::SseDecoder` 分帧并校验每个事件，
//! 原样转发文本、reasoning、tool_calls、finish_reason、usage 与 `[DONE]`。
//! 首帧前失败不建立流；流中失败与上游断流由调用方补结构化 error_event，不伪造完成。

use agent2api_wasm_sdk::sse::SseDecoder;
use agent2api_wasm_sdk::{json, Error, Result, Value};

use super::errors;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Head,
    Data(String),
    Done,
}

#[derive(Debug)]
pub struct StreamStep {
    pub actions: Vec<Action>,
    pub error: Option<Error>,
}

impl StreamStep {
    fn new(actions: Vec<Action>, error: Option<Error>) -> Self {
        Self { actions, error }
    }
}

pub struct StreamState {
    decoder: SseDecoder,
    started: bool,
    complete: bool,
    meaningful: bool,
    saw_finish: bool,
    saw_usage: bool,
    saw_tool_calls: bool,
}

impl Default for StreamState {
    fn default() -> Self {
        Self::new()
    }
}

impl StreamState {
    pub fn new() -> Self {
        Self {
            decoder: SseDecoder::default(),
            started: false,
            complete: false,
            meaningful: false,
            saw_finish: false,
            saw_usage: false,
            saw_tool_calls: false,
        }
    }

    pub fn started(&self) -> bool {
        self.started
    }

    pub fn complete(&self) -> bool {
        self.complete
    }

    #[allow(dead_code)]
    pub fn saw_finish(&self) -> bool {
        self.saw_finish
    }

    #[allow(dead_code)]
    pub fn saw_usage(&self) -> bool {
        self.saw_usage
    }

    #[allow(dead_code)]
    pub fn saw_tool_calls(&self) -> bool {
        self.saw_tool_calls
    }

    pub fn push(&mut self, bytes: &[u8]) -> StreamStep {
        let events = match self.decoder.push(bytes) {
            Ok(events) => events,
            Err(error) => return StreamStep::new(Vec::new(), Some(protocol_error(error.message))),
        };
        self.process(events)
    }

    pub fn finish(&mut self) -> StreamStep {
        if self.complete {
            return StreamStep::new(Vec::new(), None);
        }
        let events = match self.decoder.push(b"\n\n") {
            Ok(events) => events,
            Err(error) => return StreamStep::new(Vec::new(), Some(protocol_error(error.message))),
        };
        let mut step = self.process(events);
        if step.error.is_none() && !self.complete {
            if self.saw_finish && self.meaningful {
                // 已收到 finish_reason，只补 [DONE]，不把缺少 [DONE] 当成断流。
                self.complete = true;
                if !self.started {
                    self.started = true;
                    step.actions.push(Action::Head);
                }
                step.actions.push(Action::Done);
            } else {
                step.error = Some(
                    Error::http(502, "CCode 上游流提前中断，未收到完整结束标记")
                        .with_code("runtime_stream_interrupted"),
                );
            }
        }
        step
    }

    fn process(&mut self, events: Vec<String>) -> StreamStep {
        let mut actions = Vec::new();
        for data in events {
            match self.event(&data) {
                Ok(produced) => {
                    for action in produced {
                        if matches!(action, Action::Head) {
                            self.started = true;
                        }
                        actions.push(action);
                    }
                }
                Err(error) => return StreamStep::new(actions, Some(error)),
            }
            if self.complete {
                break;
            }
        }
        StreamStep::new(actions, None)
    }

    fn event(&mut self, data: &str) -> Result<Vec<Action>> {
        let trimmed = data.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        if trimmed == "[DONE]" {
            if !self.meaningful {
                return Err(protocol_error(
                    "CCode 上游返回空响应（没有任何内容或结束事件）",
                ));
            }
            if self.complete {
                return Ok(Vec::new());
            }
            self.complete = true;
            let mut actions = Vec::new();
            if !self.started {
                actions.push(Action::Head);
            }
            actions.push(Action::Done);
            return Ok(actions);
        }
        let value: Value = serde_json::from_str(trimmed)
            .map_err(|_| protocol_error("CCode 流式事件不是有效 JSON"))?;
        if !value.is_object() {
            return Err(protocol_error("CCode 流式事件缺少对象结构"));
        }
        if value.get("error").is_some_and(|error| !error.is_null()) || value["type"] == "error" {
            return Err(errors::event_error(&value));
        }
        match value.get("choices") {
            Some(Value::Array(choices)) => {
                for choice in choices {
                    if !choice.is_object() {
                        return Err(protocol_error("CCode 流式 choice 格式无效"));
                    }
                    if choice.get("error").is_some_and(|error| !error.is_null()) {
                        return Err(errors::event_error(choice));
                    }
                    let delta = &choice["delta"];
                    if delta
                        .get("tool_calls")
                        .is_some_and(|calls| !calls.is_null() && !calls.is_array())
                    {
                        return Err(protocol_error("CCode 流式工具调用格式无效"));
                    }
                    if delta["tool_calls"]
                        .as_array()
                        .is_some_and(|calls| !calls.is_empty())
                    {
                        self.saw_tool_calls = true;
                        self.meaningful = true;
                    }
                    if delta["content"]
                        .as_str()
                        .is_some_and(|text| !text.is_empty())
                        || delta["reasoning_content"]
                            .as_str()
                            .is_some_and(|text| !text.is_empty())
                        || delta["reasoning"]
                            .as_str()
                            .is_some_and(|text| !text.is_empty())
                        || delta["function_call"].is_object()
                    {
                        self.meaningful = true;
                    }
                    if choice["finish_reason"].as_str().is_some() {
                        self.saw_finish = true;
                        self.meaningful = true;
                    }
                }
            }
            None => {
                if value.get("usage").is_none_or(Value::is_null) {
                    return Err(protocol_error("CCode 流式事件缺少 choices"));
                }
            }
            Some(_) => return Err(protocol_error("CCode 流式事件 choices 格式无效")),
        }
        if value.get("usage").is_some_and(Value::is_object) {
            self.saw_usage = true;
        }
        if self.complete {
            return Ok(Vec::new());
        }
        let mut actions = Vec::new();
        if !self.started {
            actions.push(Action::Head);
        }
        actions.push(Action::Data(trimmed.to_string()));
        Ok(actions)
    }
}

fn protocol_error(message: impl Into<String>) -> Error {
    Error::http(502, message).with_code("protocol_error")
}

/// 上游忽略 `stream=true` 而返回整段 JSON 时，把 OpenAI completion 转成单个 chunk 与 `[DONE]`。
pub fn json_completion_to_sse(value: Value) -> Result<Vec<String>> {
    if value.get("error").is_some_and(|error| !error.is_null()) || value["type"] == "error" {
        return Err(errors::event_error(&value));
    }
    let choices = value["choices"]
        .as_array()
        .ok_or_else(|| protocol_error("CCode 模型响应缺少 choices"))?;
    if choices.is_empty() {
        return Err(protocol_error("CCode 模型响应 choices 为空"));
    }
    let mut converted = Vec::with_capacity(choices.len());
    for (index, choice) in choices.iter().enumerate() {
        if !choice.is_object() || !choice["message"].is_object() {
            return Err(protocol_error("CCode 模型响应缺少 message"));
        }
        let mut choice = choice.clone();
        let mut delta = choice["message"].clone();
        if let Some(calls) = delta["tool_calls"].as_array_mut() {
            for (call_index, call) in calls.iter_mut().enumerate() {
                if call.is_object() {
                    call["index"] = json!(call_index);
                }
            }
        }
        choice["delta"] = delta;
        if choice["index"].is_null() {
            choice["index"] = json!(index);
        }
        if let Some(object) = choice.as_object_mut() {
            object.remove("message");
        }
        converted.push(choice);
    }
    let mut chunk = value;
    chunk["object"] = json!("chat.completion.chunk");
    chunk["choices"] = json!(converted);
    Ok(vec![chunk.to_string(), "[DONE]".to_string()])
}
