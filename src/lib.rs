//! CCode (ccode.si) 原生 Agent2API WASM 提供商。
//!
//! 支持 sk- API Key 手动粘贴与凭据文本导入、OpenAI 兼容的流式对话、实时模型目录与
//! 美元额度查询。chat 请求按官方 CLI 身份发送（Bun/1.4.2 UA、`x-ccode-client:
//! ccode/1.12.9`，并在 `messages[0]` 注入官方 system 开头句），
//! 不读取或保存桌面端登录态。

mod account;
mod chat;
mod client;
mod errors;
mod models;
mod stream;
mod usage;

#[cfg(test)]
mod fixtures;
#[cfg(test)]
mod tests;

use agent2api_wasm_sdk::{self as sdk, json, Error, Result, Value};

sdk::export_provider!(handle);

const PROVIDER_ID: &str = "ccode";
const PROVIDER_LABEL: &str = "CCode";
const PROVIDER_ORDER: i64 = 100;

fn metadata() -> Value {
    use sdk::error_rules::{attach, class};
    let meta = json!({
        "id": PROVIDER_ID,
        "label": PROVIDER_LABEL,
        "order": PROVIDER_ORDER,
        "capabilities": {
            "chat": true,
            "stateful": false,
            "refresh": false,
            "model_refresh": true,
            "usage": true,
            "checkin": false,
            "claims": false,
            "web_login": false,
            "sse_model_rewrite": false,
            "sse_strip_newline_chunks": false,
            "anonymous_default_session": false,
            "system_proxy_when_unset": false,
            "refresh_uses_account": false,
            "supports_default_model": false,
            "env_credentials": false
        },
        "login_methods": [{
            "kind": "token",
            "label": "CCode API Key",
            "placeholder": "粘贴 sk- 开头的 API Key",
            "extra_fields": []
        }],
        "account_features": {
            "identifier": ["id"],
            "long_lived": true,
            "usage": true
        },
        "default_models": models::fallback_models()
    });
    attach(
        meta,
        vec![
            class(
                "auth",
                &[401],
                &[
                    "unauthorized",
                    "invalid_api_key",
                    "authentication_error",
                    "invalid_token",
                ],
            ),
            class(
                "quota",
                &[402],
                &["insufficient_credits", "insufficient_balance"],
            ),
            class(
                "rate_limit",
                &[429],
                &["rate_limited", "rate_limit_exceeded"],
            ),
            class(
                "unsupported",
                &[403],
                &["plan_required", "model_not_allowed", "forbidden"],
            ),
        ],
        vec![],
    )
}

fn manifest() -> Value {
    json!({
        "id": PROVIDER_ID,
        "label": PROVIDER_LABEL,
        "supports_chat": true,
        "supports_models": true,
        "supports_refresh": false,
        "supports_usage": true,
        "supports_checkin": false,
        "supports_claims": false
    })
}

fn handle(method: &str, params: Value) -> Result<Value> {
    match method {
        "init" => Ok(json!([metadata()])),
        "ping" => Ok(json!(true)),
        "provider.info" => Ok(metadata()),
        "provider.manifest" => Ok(manifest()),
        "admin.action" if params["action"] == "auth.methods" => Ok(account::methods(
            params["payload"]["locale"].as_str().unwrap_or("zh-CN"),
        )),
        "admin.action" if params["action"] == "quota.sources" => Ok(json!([])),
        "account.normalize" => account::normalize(&params),
        "account.view" => Ok(account::view(&params["secret"])),
        "account.identity" => Ok(json!(account::identity(&params["secret"])?)),
        "token.ensure" | "token.refresh" => Ok(json!(account::ensure()?)),
        "token.expiring" => Ok(json!(false)),
        "models.list" => models::list(&params),
        "models.refresh" => models::refresh(&params),
        "usage.query" => usage::query(),
        "conversation" => {
            chat::forward(params)?;
            Ok(Value::Null)
        }
        "classify" => Ok(errors::classify(
            errors::status_param(&params),
            &params["body"],
        )),
        "is_error_response" => Ok(json!(errors::is_error_response(
            errors::status_param(&params),
            &params["body"],
        ))),
        "error.policy" => Ok(json!({ "stop": false })),
        "retry.decision" => Ok(json!({ "action": "default" })),
        "retry_advice" => Ok(Value::Null),
        "cooldown_models" => Ok(json!({ "models": [] })),
        "reasoning_patch" => Ok(json!({
            "action": "skip",
            "reason": "保留 CCode 的思考参数与历史思考块"
        })),
        "images.capabilities" => Ok(json!({ "generation": false, "editing": false })),
        _ => Err(Error::unsupported()),
    }
}
