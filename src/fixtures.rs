//! 单测 fixture。全部为合成数据，不含原仓库的真实账号 UUID 或 Key 前缀。

use agent2api_wasm_sdk::{json, Value};

pub const TEST_KEY: &str = "sk-fixture-1234";
pub const TEST_KEY_OTHER: &str = "sk-fixture-5678";

pub fn model_entry() -> Value {
    json!({
        "id": "glm-5.3",
        "object": "model",
        "created": 1_700_000_000,
        "owned_by": "gateway",
        "display_name": "GLM 5.3",
        "description": null,
        "context_window": 1_048_576,
        "max_output_tokens": 943_718,
        "pricing": {
            "unit": "credits per 1M tokens",
            "input": 1.4,
            "output": 4.4,
            "reasoning": 4.4,
            "cache_read": 0.26,
            "cache_write": null,
            "long_context": null
        },
        "capabilities": {
            "reasoning": { "modes": ["none", "effort"], "efforts": ["low", "max"], "default": null }
        }
    })
}

pub fn flash_entry() -> Value {
    json!({
        "id": "glm-5.3-flash",
        "object": "model",
        "display_name": "GLM 5.3 Flash",
        "context_window": 1_048_576,
        "max_output_tokens": 943_717,
        "pricing": { "input": 0.15, "output": 0.5, "cache_read": 0.03 },
        "capabilities": { "reasoning": null }
    })
}

pub fn free_twin() -> Value {
    json!({
        "id": "glm-5.3-flash-free",
        "object": "model",
        "display_name": "GLM 5.3 Flash Free",
        "context_window": 1_048_576,
        "max_output_tokens": 943_717,
        "pricing": { "input": 0.15, "output": 0.5, "cache_read": 0.03 },
        "capabilities": { "reasoning": null }
    })
}

pub fn limits_free() -> Value {
    json!({
        "plan": "free",
        "windows": {
            "five_hour": {
                "used": 0.000615,
                "limit": 2,
                "remaining": 1.999385,
                "percent": 0,
                "resets_at": "2026-11-28T17:09:08.800Z"
            },
            "weekly": {
                "used": 0.000615,
                "limit": 5,
                "remaining": 4.999385,
                "percent": 0,
                "resets_at": "2026-12-05T12:09:08.800Z"
            },
            "monthly": {
                "used": 0.000615,
                "limit": 10,
                "remaining": 9.999385,
                "percent": 0,
                "resets_at": "2026-12-28T12:09:08.800Z"
            }
        },
        "tiers": { "free": {}, "paid": null, "topup": {} }
    })
}

pub fn key_free() -> Value {
    json!({
        "id": "00000000-0000-4000-8000-000000000000",
        "prefix": "sk-test-0000",
        "plan": "free",
        "credits": { "limit": 0, "used": 0, "remaining": 0 },
        "topup_credits": { "remaining": 0 },
        "rate_limits": { "requests_per_minute": 30, "tokens_per_minute": null, "concurrent_requests": 4 },
        "expires_at": null
    })
}

pub fn key_paid() -> Value {
    json!({
        "id": "11111111-1111-4111-8111-111111111111",
        "prefix": "sk-test-1111",
        "plan": "starter",
        "credits": { "limit": 5, "used": 1.25, "remaining": 3.75 },
        "topup_credits": { "remaining": 0 },
        "rate_limits": { "requests_per_minute": 30, "tokens_per_minute": null, "concurrent_requests": 8 },
        "expires_at": null
    })
}

pub fn error_plan_required() -> Value {
    json!({
        "error": {
            "message": "Free usage works in the CCode app only",
            "type": "permission_error",
            "code": "plan_required"
        }
    })
}

pub fn error_401() -> Value {
    json!({ "error": { "message": "Invalid API key", "type": "authentication_error", "code": "invalid_api_key" } })
}

pub fn error_402() -> Value {
    json!({ "error": { "message": "Insufficient credits", "type": "payment_required", "code": "insufficient_credits" } })
}

pub fn error_429() -> Value {
    json!({ "error": { "message": "Rate limit exceeded", "type": "rate_limit_error", "code": "rate_limit_exceeded" }, "retry_after": 30 })
}

pub fn error_403_other() -> Value {
    json!({
        "error": {
            "message": "Your plan does not include this model",
            "type": "permission_error",
            "code": "model_not_allowed"
        }
    })
}

pub fn error_content() -> Value {
    json!({ "error": { "message": "Blocked by security policy", "code": "content_filter" } })
}
