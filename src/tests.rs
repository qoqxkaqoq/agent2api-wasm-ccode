//! 原 JS 单测移植与新增纯函数测试。

use agent2api_wasm_sdk::{json, Value};

use crate::account;
use crate::chat;
use crate::client;
use crate::errors;
use crate::fixtures;
use crate::models;
use crate::stream::{self, Action, StreamState};
use crate::usage;
use crate::{handle, metadata};

fn header_keys(headers: &Value) -> Vec<String> {
    let mut keys: Vec<String> = headers
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, _)| key.clone())
        .collect();
    keys.sort();
    keys
}

// ---------- platform / client ----------

#[test]
fn platform_constants_match_official_cli() {
    assert_eq!(client::API_BASE, "https://api.ccode.si/v1");
    assert_eq!(client::USER_AGENT, "agent2api-wasm-ccode/0.3.1");
    assert!(!client::USER_AGENT.contains("Bun"));
    assert_eq!(client::CHAT_USER_AGENT, "Bun/1.4.2");
    assert_eq!(client::CLIENT_TAG, "ccode/1.12.9");
}

#[test]
fn json_headers_keep_plugin_ua_and_client_tag() {
    let headers = client::json_headers(fixtures::TEST_KEY);
    assert_eq!(
        header_keys(&headers),
        vec!["accept", "authorization", "user-agent", "x-ccode-client"]
    );
    assert_eq!(headers["accept"], "application/json");
    assert_eq!(
        headers["authorization"],
        format!("Bearer {}", fixtures::TEST_KEY)
    );
    assert_eq!(headers["user-agent"], client::USER_AGENT);
    assert_eq!(headers["x-ccode-client"], "ccode/1.12.9");
}

#[test]
fn chat_headers_use_bun_ua_and_client_tag() {
    let headers = client::chat_headers(fixtures::TEST_KEY);
    assert_eq!(
        header_keys(&headers),
        vec![
            "accept",
            "authorization",
            "content-type",
            "user-agent",
            "x-ccode-client"
        ]
    );
    assert_eq!(headers["accept"], "text/event-stream");
    assert_eq!(headers["content-type"], "application/json");
    assert_eq!(
        headers["authorization"],
        format!("Bearer {}", fixtures::TEST_KEY)
    );
    assert_eq!(headers["user-agent"], "Bun/1.4.2");
    assert_eq!(headers["x-ccode-client"], "ccode/1.12.9");
}

#[test]
fn system_opening_is_the_official_first_sentence() {
    assert!(chat::SYSTEM_OPENING.starts_with("You are CCode, an interactive agent"));
}

#[test]
fn with_system_opening_prefixes_existing_first_system_message() {
    let mut messages = vec![
        json!({ "role": "system", "content": "Be concise." }),
        json!({ "role": "user", "content": "hi" }),
    ];
    chat::with_system_opening(&mut messages);
    assert_eq!(messages.len(), 2);
    let content = messages[0]["content"].as_str().unwrap().to_string();
    assert!(content.starts_with(chat::SYSTEM_OPENING));
    assert!(content.ends_with("Be concise."));
    // 幂等：再过一遍不重复注入。
    chat::with_system_opening(&mut messages);
    assert_eq!(messages[0]["content"].as_str().unwrap(), content);
}

#[test]
fn with_system_opening_unshifts_when_no_leading_system() {
    let mut messages = vec![
        json!({ "role": "user", "content": "a" }),
        json!({ "role": "system", "content": "Be concise." }),
    ];
    chat::with_system_opening(&mut messages);
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[0]["role"], "system");
    assert_eq!(messages[0]["content"], chat::SYSTEM_OPENING);
    assert_eq!(messages[1]["content"], "a");
    assert_eq!(messages[2]["content"], "Be concise.");
}

#[test]
fn with_system_opening_handles_empty_and_block_content() {
    let mut empty: Vec<Value> = vec![];
    chat::with_system_opening(&mut empty);
    assert!(empty.is_empty());

    let mut blocks = vec![json!({
        "role": "system",
        "content": [{ "type": "text", "text": "hi" }]
    })];
    chat::with_system_opening(&mut blocks);
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0]["content"], chat::SYSTEM_OPENING);
    assert_eq!(blocks[1]["content"][0]["text"], "hi");
}

// ---------- account ----------

#[test]
fn normalize_key_accepts_pasted_forms() {
    assert_eq!(
        account::normalize_key("  \"sk-fixture-1234\"  "),
        fixtures::TEST_KEY
    );
    assert_eq!(
        account::normalize_key("Bearer sk-fixture-1234"),
        fixtures::TEST_KEY
    );
    assert_eq!(
        account::normalize_key("token=sk-fixture-1234;"),
        fixtures::TEST_KEY
    );
    assert_eq!(
        account::normalize_key("sk-fixture-1234"),
        fixtures::TEST_KEY
    );
}

#[test]
fn shape_ok_requires_reasonable_sk_form() {
    assert!(account::shape_ok("sk-fixture-1234"));
    assert!(account::shape_ok("sk-abc"));
    assert!(!account::shape_ok("sk-a"));
    assert!(!account::shape_ok("sk-"));
    assert!(!account::shape_ok("user_abc"));
    assert!(!account::shape_ok("sk-has space"));
    assert!(!account::shape_ok(""));
}

#[test]
fn identity_uses_sha256_digest_without_leaking_key() {
    let identity = account::identity(&json!({ "apiKey": "sk-abc123" })).unwrap();
    assert_eq!(identity, "ccode-0a2f6ba7b3d49736");
    assert!(!identity.contains("sk-abc123"));
    let fixture_identity = account::identity(&json!({ "apiKey": fixtures::TEST_KEY })).unwrap();
    assert_eq!(fixture_identity, "ccode-7bcdc41b68ddaa32");
    let other = account::identity(&json!({ "apiKey": fixtures::TEST_KEY_OTHER })).unwrap();
    assert_ne!(identity, other);
}

#[test]
fn view_hides_full_key_and_keeps_tail() {
    let secret = json!({ "apiKey": fixtures::TEST_KEY, "name": "My Account" });
    let view = account::view(&secret);
    assert_eq!(view["name"], "My Account");
    assert_eq!(view["tokenTail"], "1234");
    assert_eq!(view["hasApiKey"], true);
    assert_eq!(view["hasSession"], true);
    assert_eq!(view["longLived"], true);
    assert_eq!(view["canRefresh"], false);
    assert!(!view.to_string().contains(fixtures::TEST_KEY));
}

#[test]
fn view_replaces_name_that_contains_full_key() {
    let secret = json!({
        "apiKey": fixtures::TEST_KEY,
        "name": format!("key {}", fixtures::TEST_KEY)
    });
    let view = account::view(&secret);
    assert_eq!(view["name"], "CCode 1234");
    assert!(!view.to_string().contains(fixtures::TEST_KEY));
}

#[test]
fn view_marks_invalid_key() {
    let view = account::view(&json!({ "apiKey": "user_abc" }));
    assert_eq!(view["hasApiKey"], false);
    assert_eq!(view["tokenTail"], "_abc");
}

#[test]
fn normalize_manual_accepts_api_key_input() {
    let params = json!({
        "name": "Work",
        "source": {
            "kind": "manual",
            "payload": { "methodIndex": 0, "inputs": { "apiKey": fixtures::TEST_KEY } }
        }
    });
    let result = account::normalize(&params).unwrap();
    assert_eq!(result["identity"], "ccode-7bcdc41b68ddaa32");
    assert_eq!(result["secret"]["apiKey"], fixtures::TEST_KEY);
    assert_eq!(result["public"]["name"], "Work");
    assert_eq!(result["desktop"], false);
}

#[test]
fn normalize_file_text_accepts_plain_key_and_json() {
    let plain = json!({
        "source": { "kind": "file_text", "content": "  sk-fixture-1234\n" }
    });
    let result = account::normalize(&plain).unwrap();
    assert_eq!(result["secret"]["apiKey"], fixtures::TEST_KEY);
    assert_eq!(result["public"]["name"], "CCode 1234");

    let content = json!({ "apiKey": fixtures::TEST_KEY, "name": "From File" }).to_string();
    let json_file = json!({ "source": { "kind": "file_text", "content": content } });
    let result = account::normalize(&json_file).unwrap();
    assert_eq!(result["public"]["name"], "From File");
}

#[test]
fn normalize_accepts_nested_credential_json() {
    let nested = json!({ "apiKey": fixtures::TEST_KEY }).to_string();
    let params = json!({
        "source": {
            "kind": "manual",
            "payload": { "methodIndex": 1, "inputs": { "credentialJson": nested } }
        }
    });
    let result = account::normalize(&params).unwrap();
    assert_eq!(result["secret"]["apiKey"], fixtures::TEST_KEY);
}

#[test]
fn normalize_rejects_desktop_binary_and_invalid_keys() {
    let desktop = json!({ "source": { "kind": "desktop" } });
    assert_eq!(account::normalize(&desktop).unwrap_err().status, Some(400));
    let binary = json!({ "source": { "kind": "file_base64" } });
    assert_eq!(account::normalize(&binary).unwrap_err().status, Some(400));
    let invalid = json!({
        "source": { "kind": "manual", "payload": { "apiKey": "user_abc" } }
    });
    assert_eq!(account::normalize(&invalid).unwrap_err().status, Some(400));
    let leaky_name = json!({
        "name": format!("my {}", fixtures::TEST_KEY),
        "source": { "kind": "manual", "payload": { "apiKey": fixtures::TEST_KEY } }
    });
    assert_eq!(
        account::normalize(&leaky_name).unwrap_err().status,
        Some(400)
    );
    let bad_method = json!({
        "source": { "kind": "manual", "payload": { "methodIndex": 9 } }
    });
    assert_eq!(
        account::normalize(&bad_method).unwrap_err().status,
        Some(400)
    );
}

#[test]
fn methods_offer_paste_and_credential_import_without_desktop() {
    let methods = account::methods("zh-CN");
    let list = methods["methods"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert!(list.iter().all(|method| method["type"] == "api"));
    assert_eq!(list[1]["prompts"][0]["key"], "credentialJson");
    assert!(!methods.to_string().contains("desktop"));
    let english = account::methods("en");
    assert_eq!(english["methods"][0]["label"], "Paste API Key");
}

// ---------- catalog / models ----------

#[test]
fn entry_to_model_maps_limits_and_reasoning() {
    let model = models::entry_to_model(&fixtures::model_entry(), None);
    assert_eq!(model["id"], "glm-5.3");
    assert_eq!(model["name"], "GLM 5.3");
    assert_eq!(model["supportsToolCall"], true);
    assert_eq!(model["supportsReasoning"], true);
    assert_eq!(model["maxInputTokens"], 1_048_576);
    assert_eq!(model["maxOutputTokens"], 943_718);
}

#[test]
fn entry_to_model_falls_back_to_base_for_capability_less_entries() {
    let base = models::fallback_models();
    let flash_base = base
        .iter()
        .find(|model| model["id"] == "glm-5.3-flash")
        .unwrap();
    let model = models::entry_to_model(&fixtures::flash_entry(), Some(flash_base));
    assert_eq!(model["maxInputTokens"], 1_048_576);
    assert_eq!(model["maxOutputTokens"], 943_717);
    assert_eq!(model["supportsReasoning"], false);

    let mut entry = fixtures::flash_entry();
    entry["id"] = json!("glm-5.3");
    let reasoning_base = base.iter().find(|model| model["id"] == "glm-5.3").unwrap();
    let model = models::entry_to_model(&entry, Some(reasoning_base));
    assert_eq!(model["supportsReasoning"], true);
}

#[test]
fn is_chat_model_filters_free_twins() {
    assert!(models::is_chat_model(&fixtures::model_entry()));
    assert!(!models::is_chat_model(&fixtures::free_twin()));
}

#[test]
fn catalog_to_models_keeps_named_and_drops_free_twins() {
    let payload = json!({
        "data": [fixtures::model_entry(), fixtures::flash_entry(), fixtures::free_twin()]
    });
    let list = models::catalog_to_models(&payload, &models::fallback_models()).unwrap();
    let mut ids: Vec<&str> = list
        .iter()
        .filter_map(|model| model["id"].as_str())
        .collect();
    ids.sort();
    assert_eq!(ids, vec!["glm-5.3", "glm-5.3-flash"]);
}

#[test]
fn catalog_to_models_rejects_empty_and_free_only() {
    let empty = json!({ "data": [] });
    let error = models::catalog_to_models(&empty, &[]).unwrap_err();
    assert!(error.message.contains("no chat models"));
    assert!(error.message.contains("Free"));
    assert!(error.message.contains("未启用外部模型"));
    assert!(error.message.contains("Starter 或 Pro"));
    let free_only = json!({ "data": [fixtures::free_twin()] });
    assert!(models::catalog_to_models(&free_only, &[]).is_err());
}

#[test]
fn static_fallback_has_original_six_models() {
    let list = models::fallback_models();
    let mut ids: Vec<&str> = list
        .iter()
        .filter_map(|model| model["id"].as_str())
        .collect();
    ids.sort();
    assert_eq!(
        ids,
        vec![
            "deepseek-v4.1-flash",
            "glm-5.3",
            "glm-5.3-flash",
            "kimi-k3.1-pro",
            "qwen-3.8-max",
            "qwen-4-max",
        ]
    );
}

#[test]
fn within_ttl_uses_sixty_seconds() {
    let previous = json!({ "models": [], "meta": { "remote": true, "refreshed_at": 1_000 } });
    assert!(models::within_ttl(&previous, 1_000 + 59_999, false));
    assert!(!models::within_ttl(&previous, 1_000 + 60_000, false));
    assert!(!models::within_ttl(&previous, 1_000 + 1, true));
    let local = json!({ "models": [], "meta": { "remote": false, "refreshed_at": 1_000 } });
    assert!(!models::within_ttl(&local, 1_001, false));
}

#[test]
fn models_backoff_uses_at_least_ttl() {
    let now = 1_000_000;
    assert_eq!(models::backoff_until(now, None), now + models::TTL_MS);
    assert_eq!(models::backoff_until(now, Some("30")), now + models::TTL_MS);
    assert_eq!(models::backoff_until(now, Some("120")), now + 120_000);
    assert_eq!(
        models::backoff_until(now, Some("garbage")),
        now + models::TTL_MS
    );
}

#[test]
fn refresh_without_account_keeps_catalog_and_skips_account_read() {
    // 宿主全局刷新可能不带账号：不能调用 account.get（主程序会以 forbidden 拒绝），
    // 直接保留当前清单并说明原因。
    for params in [
        json!({}),
        json!({ "account": "" }),
        json!({ "account": "", "force": true }),
    ] {
        let result = models::refresh(&params).unwrap();
        assert_eq!(result["refreshed"], false);
        assert_eq!(result["count"], 6);
        assert_eq!(result["models"], json!(models::fallback_models()));
        assert_eq!(result["message"], models::NO_ACCOUNT_MESSAGE);
        assert!(result["message"]
            .as_str()
            .unwrap()
            .contains("未指定 CCode 账号"));
    }
}

#[test]
fn empty_catalog_does_not_overwrite_last_success() {
    let mut fallback = models::fallback_models();
    let previous = json!({
        "models": [fallback.remove(0)],
        "meta": { "remote": true, "refreshed_at": 500 }
    });
    let empty = json!({ "data": [] });
    assert!(models::build_refreshed(&empty, &models::fallback_models(), 9_000).is_err());
    let kept = models::outcome(
        previous.clone(),
        false,
        Some("CCode 模型目录为空".to_string()),
    );
    assert_eq!(kept["refreshed"], false);
    assert_eq!(kept["count"], 1);
    assert_eq!(kept["models"], previous["models"]);
    assert_eq!(kept["meta"]["refreshed_at"], 500);
    assert!(kept["message"].as_str().unwrap().contains("目录为空"));

    let payload = json!({ "data": [fixtures::model_entry(), fixtures::flash_entry()] });
    let refreshed = models::build_refreshed(&payload, &models::fallback_models(), 9_000).unwrap();
    assert_eq!(refreshed["refreshed"], true);
    assert_eq!(refreshed["count"], 2);
    assert_eq!(refreshed["meta"]["remote"], true);
    assert_eq!(refreshed["meta"]["refreshed_at"], 9_000);
}

// ---------- usage ----------

#[test]
fn limits_to_windows_maps_three_dollar_windows() {
    let windows = usage::limits_to_windows(&fixtures::limits_free()).unwrap();
    assert_eq!(windows.len(), 3);
    let h5 = &windows[0];
    assert_eq!(h5["window"], "five_hour");
    assert_eq!(h5["key"], "five_hour");
    assert!(h5["label"].as_str().unwrap().contains("5 小时池"));
    assert_eq!(h5["unit"], "USD");
    assert_eq!(h5["amount"].as_f64().unwrap(), 0.000615);
    assert_eq!(h5["limit"].as_f64().unwrap(), 2.0);
    assert_eq!(h5["remaining"].as_f64().unwrap(), 1.999385);
    assert_eq!(h5["remainingPercent"].as_f64().unwrap(), 100.0);
    assert_eq!(h5["resetsAt"], 1_795_885_748_800i64);
    assert_eq!(h5["span"], 5 * 3600);
    assert_eq!(h5["display"], "$0.00062 / $2");

    let week = &windows[1];
    assert!(week["label"].as_str().unwrap().contains("周池"));
    assert_eq!(week["span"], 7 * 86_400);
    assert_eq!(week["limit"].as_f64().unwrap(), 5.0);
    assert_eq!(week["resetsAt"], 1_796_472_548_800i64);

    let month = &windows[2];
    assert!(month["label"].as_str().unwrap().contains("月池"));
    assert_eq!(month["limit"].as_f64().unwrap(), 10.0);
    assert_eq!(month["span"], 30 * 86_400);
    assert_eq!(month["resetsAt"], 1_798_459_748_800i64);
}

#[test]
fn limits_to_windows_skips_zero_or_missing_windows() {
    let partial = json!({
        "plan": "free",
        "windows": {
            "five_hour": { "used": 1, "limit": 2 },
            "weekly": { "used": 0, "limit": 0 },
            "monthly": null
        }
    });
    let windows = usage::limits_to_windows(&partial).unwrap();
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0]["limit"].as_f64().unwrap(), 2.0);
    assert_eq!(windows[0]["remaining"].as_f64().unwrap(), 1.0);
    assert_eq!(windows[0]["remainingPercent"].as_f64().unwrap(), 50.0);
    assert!(windows[0]["resetsAt"].is_null());

    let error = usage::limits_to_windows(&Value::Null).unwrap_err();
    assert!(error.message.contains("为空"));
}

#[test]
fn key_to_balance_only_for_paid_plans() {
    assert!(usage::key_to_balance(&fixtures::key_free()).is_none());
    let balance = usage::key_to_balance(&fixtures::key_paid()).unwrap();
    assert!(balance["label"].as_str().unwrap().contains("余额"));
    assert_eq!(balance["display"], "$3.75 left of $5");
    assert_eq!(balance["amount"].as_f64().unwrap(), 1.25);
    assert_eq!(balance["remaining"].as_f64().unwrap(), 3.75);
    assert_eq!(balance["limit"].as_f64().unwrap(), 5.0);
    assert_eq!(balance["remainingPercent"].as_f64().unwrap(), 75.0);
    assert_eq!(balance["unit"], "USD");

    let fresh =
        usage::key_to_balance(&json!({ "credits": { "limit": 70, "used": 5, "remaining": 65 } }))
            .unwrap();
    assert_eq!(fresh["amount"].as_f64().unwrap(), 5.0);
    assert_eq!(fresh["remainingPercent"].as_f64().unwrap(), 92.9);
}

#[test]
fn fmt_usd_matches_original_precision() {
    assert_eq!(usage::fmt_usd(0.000615), "0.00062");
    assert_eq!(usage::fmt_usd(2.0), "2");
    assert_eq!(usage::fmt_usd(3.75), "3.75");
    assert_eq!(usage::fmt_usd(100.0), "100");
}

// ---------- errors ----------

#[test]
fn rfc3339_parser_handles_utc_offsets_and_invalid_input() {
    assert_eq!(
        errors::parse_rfc3339_ms("2026-11-28T17:09:08.800Z"),
        Some(1_795_885_748_800)
    );
    assert_eq!(errors::parse_rfc3339_ms("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(
        errors::parse_rfc3339_ms("2026-11-28T17:09:08+08:00"),
        Some(1_795_856_948_000)
    );
    assert_eq!(
        errors::parse_rfc3339_ms("2026-11-28T17:09:08.5Z"),
        Some(1_795_885_748_500)
    );
    assert_eq!(errors::parse_rfc3339_ms("2026-13-01T00:00:00Z"), None);
    assert_eq!(errors::parse_rfc3339_ms("not a timestamp"), None);
    assert_eq!(errors::parse_rfc3339_ms("2026-11-28T17:09:08"), None);
}

#[test]
fn classify_separates_401_402_429_403_and_plan_required() {
    let plan = errors::classify(403, &fixtures::error_plan_required());
    assert_eq!(plan["kind"], "fatal");
    assert_eq!(plan["status"], 403);
    let message = plan["message"].as_str().unwrap();
    assert!(message.contains("Starter 或 Pro"));
    assert!(message.contains("free plan"));
    assert!(message.contains("app.ccode.si/plans"));

    let auth = errors::classify(401, &fixtures::error_401());
    assert_eq!(auth["kind"], "token_expired");
    assert_eq!(auth["status"], 401);

    let quota = errors::classify(402, &fixtures::error_402());
    assert_eq!(quota["kind"], "quota_limited");
    assert_eq!(quota["status"], 402);

    let rate = errors::classify_at(429, &fixtures::error_429(), 1_000_000);
    assert_eq!(rate["kind"], "quota_limited");
    assert_eq!(rate["status"], 429);
    assert_eq!(rate["reset_at"], 1_030_000);

    let other = errors::classify(403, &fixtures::error_403_other());
    assert_eq!(other["kind"], "fatal");
    assert_eq!(other["status"], 403);
    assert!(!other["message"]
        .as_str()
        .unwrap()
        .contains("Starter 或 Pro"));

    let content = errors::classify(400, &fixtures::error_content());
    assert_eq!(content["kind"], "content_blocked");
    assert_eq!(content["status"], 400);

    let fatal = errors::classify(500, &json!({ "message": "boom" }));
    assert_eq!(fatal["kind"], "fatal");
    assert_eq!(fatal["status"], 500);

    for class in [&plan, &auth, &quota, &rate, &other, &content, &fatal] {
        assert!(matches!(
            class["kind"].as_str(),
            Some("quota_limited" | "token_expired" | "content_blocked" | "fatal")
        ));
    }
}

#[test]
fn http_error_redacts_key_and_keeps_status_and_reset() {
    let body = json!({
        "error": {
            "message": "bad key sk-fixture-1234 and sk-other-999",
            "code": "invalid_api_key"
        }
    });
    let error = errors::http_error(401, &body, fixtures::TEST_KEY, None);
    assert_eq!(error.status, Some(401));
    assert_eq!(error.code.as_deref(), Some("invalid_api_key"));
    assert!(!error.message.contains(fixtures::TEST_KEY));
    assert!(!error.message.contains("sk-other-999"));
    assert!(error.message.contains("[redacted]"));

    let rate_body = json!({
        "error": { "message": "slow down", "code": "rate_limit_exceeded" }
    });
    let rate = errors::http_error(429, &rate_body, fixtures::TEST_KEY, Some("45"));
    assert_eq!(rate.status, Some(429));
    assert_eq!(rate.code.as_deref(), Some("rate_limit_exceeded"));
    assert_eq!(rate.reset_at, Some(45_000));
    let rate_class = errors::classify(429, &rate_body);
    assert_eq!(rate_class["kind"], "quota_limited");
    assert_eq!(rate_class["status"], 429);

    let plan = errors::http_error(
        403,
        &fixtures::error_plan_required(),
        fixtures::TEST_KEY,
        None,
    );
    assert_eq!(plan.status, Some(403));
    assert_eq!(plan.code.as_deref(), Some("plan_required"));
    assert!(plan.message.contains("Starter 或 Pro"));
}

#[test]
fn http_error_accepts_http_date_and_rfc3339_retry_after() {
    let body = json!({
        "error": { "message": "slow down", "code": "rate_limit_exceeded" }
    });
    let http_date = errors::http_error(
        429,
        &body,
        fixtures::TEST_KEY,
        Some("Wed, 21 Oct 2015 07:28:00 GMT"),
    );
    assert_eq!(http_date.status, Some(429));
    assert_eq!(http_date.reset_at, Some(1_445_412_480_000));

    let rfc3339 = errors::http_error(
        429,
        &body,
        fixtures::TEST_KEY,
        Some("2026-11-28T17:09:08.800Z"),
    );
    assert_eq!(rfc3339.reset_at, Some(1_795_885_748_800));
}

#[test]
fn redact_text_preserves_ordinary_hyphenated_words() {
    assert_eq!(
        errors::redact_text("risk-free task-force", ""),
        "risk-free task-force"
    );
    assert_eq!(
        errors::redact_text("key sk-abcdef123 leaked", ""),
        "key [redacted] leaked"
    );
    assert_eq!(
        errors::redact_text("bad sk-fixture-1234", fixtures::TEST_KEY),
        "bad [redacted]"
    );
}

#[test]
fn event_error_classifies_stream_errors() {
    let plan = errors::event_error(&json!({
        "error": { "message": "free only", "code": "plan_required" }
    }));
    assert_eq!(plan.status, Some(403));
    assert_eq!(plan.code.as_deref(), Some("plan_required"));
    assert!(plan.message.contains("Starter 或 Pro"));

    let embedded = errors::event_error(&json!({
        "error": {
            "message": "402 {\"error\":{\"message\":\"no credits\",\"code\":\"insufficient_credits\"}}"
        }
    }));
    assert_eq!(embedded.status, Some(402));
    assert_eq!(embedded.code.as_deref(), Some("insufficient_credits"));

    let rate_body = json!({
        "error": { "message": "slow", "status": 429, "code": "rate_limit_exceeded" }
    });
    let rate = errors::event_error(&rate_body);
    assert_eq!(rate.status, Some(429));
    assert_eq!(rate.code.as_deref(), Some("rate_limit_exceeded"));
    let rate_class = errors::classify(429, &rate_body);
    assert_eq!(rate_class["kind"], "quota_limited");
    assert_eq!(rate_class["status"], 429);
}

#[test]
fn retry_after_parses_seconds_and_http_dates() {
    assert_eq!(errors::retry_after_delay_ms("120", 1_000), Some(120_000));
    assert_eq!(errors::retry_after_delay_ms("0", 1_000), Some(0));
    assert_eq!(
        errors::parse_http_date_ms("Wed, 21 Oct 2015 07:28:00 GMT"),
        Some(1_445_412_480_000)
    );
    let before = 1_445_412_420_000;
    assert_eq!(
        errors::retry_after_delay_ms("Wed, 21 Oct 2015 07:28:00 GMT", before),
        Some(60_000)
    );
    assert_eq!(
        errors::retry_after_delay_ms("Wed, 21 Oct 2015 07:28:00 GMT", 1_445_412_500_000),
        Some(0)
    );
    assert_eq!(errors::retry_after_delay_ms("not-a-date", 1_000), None);
    assert_eq!(errors::retry_after_delay_ms("-5", 1_000), None);
    assert_eq!(
        errors::parse_http_date_ms("Wed, 32 Oct 2015 07:28:00 GMT"),
        None
    );
}

#[test]
fn error_event_builds_structured_frame() {
    let mut error = agent2api_wasm_sdk::Error::http(429, "slow down").with_code("rate_limit");
    error.reset_at = Some(5_000);
    let frame = errors::error_event(&error);
    assert_eq!(frame["error"]["status"], 429);
    assert_eq!(frame["error"]["code"], "rate_limit");
    assert_eq!(frame["error"]["type"], "rate_limit");
    assert_eq!(frame["retry_after"], 5);
}

#[test]
fn is_error_response_detects_http_and_body_errors() {
    assert!(errors::is_error_response(500, &json!({})));
    assert!(errors::is_error_response(
        200,
        &json!({ "error": { "message": "x" } })
    ));
    assert!(errors::is_error_response(200, &json!({ "type": "error" })));
    assert!(!errors::is_error_response(200, &json!({ "choices": [] })));
}

// ---------- SSE stream ----------

#[test]
fn sse_single_chunk_forwards_text_finish_and_done() {
    let mut state = StreamState::new();
    let chunk = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"hi\"},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n"
    );
    let step = state.push(chunk.as_bytes());
    assert!(step.error.is_none());
    assert_eq!(step.actions.len(), 4);
    assert_eq!(step.actions[0], Action::Head);
    assert!(matches!(&step.actions[1], Action::Data(data) if data.contains("\"content\":\"hi\"")));
    assert!(
        matches!(&step.actions[2], Action::Data(data) if data.contains("\"finish_reason\":\"stop\""))
    );
    assert_eq!(step.actions[3], Action::Done);
    assert!(state.started());
    assert!(state.complete());
    assert!(state.saw_finish());
}

#[test]
fn sse_cross_chunk_and_split_utf8_preserve_event() {
    let mut state = StreamState::new();
    let payload = "data: {\"choices\":[{\"delta\":{\"content\":\"你好\"}}]}\n\n";
    let bytes = payload.as_bytes();
    let split = payload.find('你').unwrap() + 1;
    let first = state.push(&bytes[..split]);
    assert!(first.error.is_none());
    assert!(first.actions.is_empty());
    assert!(!state.started());
    let second = state.push(&bytes[split..]);
    assert!(second.error.is_none());
    assert_eq!(second.actions[0], Action::Head);
    assert!(matches!(&second.actions[1], Action::Data(data) if data.contains("你好")));
    let done = state.push(b"data: [DONE]\n\n");
    assert_eq!(done.actions, vec![Action::Done]);
    assert!(state.complete());
}

#[test]
fn sse_crlf_framing_works() {
    let mut state = StreamState::new();
    let step = state
        .push(b"data: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\r\n\r\ndata: [DONE]\r\n\r\n");
    assert!(step.error.is_none());
    assert_eq!(step.actions[0], Action::Head);
    assert!(matches!(&step.actions[1], Action::Data(data) if data.contains("\"content\":\"a\"")));
    assert_eq!(step.actions[2], Action::Done);
    assert!(state.complete());
}

#[test]
fn sse_preserves_reasoning_tools_finish_and_usage() {
    let mut state = StreamState::new();
    let chunk = concat!(
        "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"think\"},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"type\":\"function\",\"function\":{\"name\":\"f\",\"arguments\":\"{}\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":1,\"completion_tokens\":2,\"total_tokens\":3}}\n\n",
        "data: [DONE]\n\n"
    );
    let step = state.push(chunk.as_bytes());
    assert!(step.error.is_none());
    assert_eq!(step.actions.len(), 6);
    assert!(matches!(&step.actions[1], Action::Data(data) if data.contains("reasoning_content")));
    assert!(matches!(&step.actions[2], Action::Data(data) if data.contains("tool_calls")));
    assert!(matches!(&step.actions[3], Action::Data(data) if data.contains("finish_reason")));
    assert!(matches!(&step.actions[4], Action::Data(data) if data.contains("usage")));
    assert_eq!(step.actions[5], Action::Done);
    assert!(state.saw_tool_calls());
    assert!(state.saw_finish());
    assert!(state.saw_usage());
}

#[test]
fn sse_interruption_without_done_is_error_after_start() {
    let mut state = StreamState::new();
    let step = state.push(b"data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\n");
    assert!(step.error.is_none());
    assert!(state.started());
    let finish = state.finish();
    assert!(finish.actions.is_empty());
    let error = finish.error.unwrap();
    assert_eq!(error.code.as_deref(), Some("runtime_stream_interrupted"));
    assert!(!state.complete());
}

#[test]
fn sse_finish_reason_without_done_is_completed_by_appending_done() {
    let mut state = StreamState::new();
    let step = state.push(
        b"data: {\"choices\":[{\"delta\":{\"content\":\"hi\"},\"finish_reason\":\"stop\"}]}\n\n",
    );
    assert!(step.error.is_none());
    assert!(state.started());
    assert!(state.saw_finish());
    assert!(!state.complete());
    let finish = state.finish();
    assert!(finish.error.is_none());
    assert_eq!(finish.actions, vec![Action::Done]);
    assert!(state.complete());
}

#[test]
fn sse_finish_reason_only_without_done_is_completed() {
    let mut state = StreamState::new();
    let step =
        state.push(b"data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n");
    assert!(step.error.is_none());
    let finish = state.finish();
    assert!(finish.error.is_none());
    assert_eq!(finish.actions, vec![Action::Done]);
    assert!(state.complete());
}

#[test]
fn sse_error_before_first_frame_returns_error_without_head() {
    let mut state = StreamState::new();
    let step =
        state.push(b"data: {\"error\":{\"message\":\"free only\",\"code\":\"plan_required\"}}\n\n");
    assert!(step.actions.is_empty());
    let error = step.error.unwrap();
    assert_eq!(error.status, Some(403));
    assert_eq!(error.code.as_deref(), Some("plan_required"));
    assert!(error.message.contains("Starter 或 Pro"));
    assert!(!state.started());
}

#[test]
fn sse_error_after_start_keeps_started_flag_for_error_frame() {
    let mut state = StreamState::new();
    let first = state.push(b"data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\n");
    assert!(first.error.is_none());
    assert!(state.started());
    let step = state.push(
        b"data: {\"error\":{\"message\":\"boom\",\"status\":429,\"code\":\"rate_limit_exceeded\"}}\n\n",
    );
    assert!(step.actions.is_empty());
    let error = step.error.unwrap();
    assert_eq!(error.status, Some(429));
    assert!(state.started());
}

#[test]
fn sse_invalid_json_is_protocol_error() {
    let mut state = StreamState::new();
    let step = state.push(b"data: not-json\n\n");
    let error = step.error.unwrap();
    assert_eq!(error.status, Some(502));
    assert_eq!(error.code.as_deref(), Some("protocol_error"));
}

#[test]
fn sse_done_without_content_is_error() {
    let mut state = StreamState::new();
    let step = state.push(b"data: [DONE]\n\n");
    assert!(step.actions.is_empty());
    assert!(step.error.is_some());
    assert!(!state.complete());
}

#[test]
fn sse_event_without_choices_or_usage_is_protocol_error() {
    let mut state = StreamState::new();
    let step = state.push(b"data: {\"id\":\"x\"}\n\n");
    assert!(step.error.is_some());
}

#[test]
fn sse_usage_only_with_done_is_error() {
    let mut state = StreamState::new();
    let step = state.push(
        b"data: {\"choices\":[],\"usage\":{\"prompt_tokens\":1,\"completion_tokens\":2,\"total_tokens\":3}}\n\n",
    );
    assert!(step.error.is_none());
    assert_eq!(step.actions.len(), 2);
    assert_eq!(step.actions[0], Action::Head);
    assert!(!state.complete());
    let done = state.push(b"data: [DONE]\n\n");
    assert!(done.actions.is_empty());
    assert!(done.error.is_some());
    assert!(!state.complete());
}

#[test]
fn json_completion_converts_to_chunk_and_done() {
    let value = json!({
        "id": "chatcmpl-test",
        "object": "chat.completion",
        "model": "glm-5.3",
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": "hi",
                "reasoning_content": "think",
                "tool_calls": [{
                    "id": "call_1",
                    "type": "function",
                    "function": { "name": "f", "arguments": "{}" }
                }]
            },
            "finish_reason": "tool_calls"
        }]
    });
    let frames = stream::json_completion_to_sse(value).unwrap();
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[1], "[DONE]");
    let chunk: Value = serde_json::from_str(&frames[0]).unwrap();
    assert_eq!(chunk["object"], "chat.completion.chunk");
    assert_eq!(chunk["choices"][0]["delta"]["content"], "hi");
    assert_eq!(chunk["choices"][0]["delta"]["reasoning_content"], "think");
    assert_eq!(chunk["choices"][0]["delta"]["tool_calls"][0]["index"], 0);
    assert_eq!(chunk["choices"][0]["finish_reason"], "tool_calls");
    assert!(chunk["choices"][0].get("message").is_none());
}

#[test]
fn json_completion_error_is_rejected() {
    let value = json!({ "error": { "message": "nope", "code": "insufficient_credits" } });
    assert!(stream::json_completion_to_sse(value).is_err());
}

#[test]
fn json_completion_empty_choices_is_rejected() {
    let value = json!({
        "id": "chatcmpl-test",
        "object": "chat.completion",
        "choices": []
    });
    let error = stream::json_completion_to_sse(value).unwrap_err();
    assert_eq!(error.code.as_deref(), Some("protocol_error"));
}

// ---------- provider handle ----------

#[test]
fn provider_manifest_matches_docs_shape() {
    let manifest = handle("provider.manifest", json!({})).unwrap();
    assert_eq!(manifest["id"], "ccode");
    assert_eq!(manifest["label"], "CCode");
    assert_eq!(manifest["supports_chat"], true);
    assert_eq!(manifest["supports_models"], true);
    assert_eq!(manifest["supports_refresh"], false);
    assert_eq!(manifest["supports_usage"], true);
    assert_eq!(manifest["supports_checkin"], false);
    assert_eq!(manifest["supports_claims"], false);
}

#[test]
fn metadata_exposes_provider_capabilities_and_defaults() {
    let meta = metadata();
    assert_eq!(meta["id"], "ccode");
    assert_eq!(meta["label"], "CCode");
    assert_eq!(meta["capabilities"]["chat"], true);
    assert_eq!(meta["capabilities"]["refresh"], false);
    assert_eq!(meta["capabilities"]["model_refresh"], true);
    // 目录刷新需要账号凭据：声明后宿主在全局刷新时会自动选一个 CCode 账号。
    assert_eq!(meta["capabilities"]["refresh_uses_account"], true);
    assert_eq!(meta["capabilities"]["usage"], true);
    assert_eq!(meta["login_methods"][0]["kind"], "token");
    assert_eq!(meta["default_models"].as_array().unwrap().len(), 6);
    assert!(meta.get("settings_schema").is_none());
    assert!(meta["error_rules"]
        .as_array()
        .is_some_and(|rules| !rules.is_empty()));
    assert!(meta["error_classifications"]
        .as_array()
        .is_some_and(|classes| !classes.is_empty()));
}

#[test]
fn handle_dispatches_core_methods() {
    let init = handle("init", json!({})).unwrap();
    assert_eq!(init.as_array().unwrap().len(), 1);
    assert_eq!(init[0]["id"], "ccode");
    assert_eq!(handle("ping", json!({})).unwrap(), true);
    assert_eq!(handle("provider.info", json!({})).unwrap()["id"], "ccode");
    assert_eq!(handle("token.expiring", json!({})).unwrap(), false);
    assert_eq!(
        handle("admin.action", json!({ "action": "quota.sources" })).unwrap(),
        json!([])
    );
    let methods = handle(
        "admin.action",
        json!({ "action": "auth.methods", "payload": { "locale": "en" } }),
    )
    .unwrap();
    assert_eq!(methods["methods"].as_array().unwrap().len(), 2);
    assert_eq!(
        handle("images.capabilities", json!({})).unwrap(),
        json!({ "generation": false, "editing": false })
    );
    assert_eq!(
        handle("reasoning_patch", json!({})).unwrap()["action"],
        "skip"
    );
    assert_eq!(
        handle("retry.decision", json!({})).unwrap()["action"],
        "default"
    );
    assert_eq!(handle("error.policy", json!({})).unwrap()["stop"], false);
    assert_eq!(
        handle("cooldown_models", json!({})).unwrap(),
        json!({ "models": [] })
    );
    assert!(handle("retry_advice", json!({})).unwrap().is_null());
}

#[test]
fn handle_classify_and_is_error_response() {
    let classified = handle(
        "classify",
        json!({ "status": 402, "body": fixtures::error_402() }),
    )
    .unwrap();
    assert_eq!(classified["kind"], "quota_limited");
    assert_eq!(classified["status"], 402);
    assert_eq!(
        handle("is_error_response", json!({ "status": 500, "body": {} })).unwrap(),
        true
    );
    assert_eq!(
        handle(
            "is_error_response",
            json!({ "status": 200, "body": { "choices": [] } })
        )
        .unwrap(),
        false
    );
}

#[test]
fn unknown_method_is_unsupported() {
    let error = handle("does.not.exist", json!({})).unwrap_err();
    assert_eq!(error.code.as_deref(), Some("unsupported"));
}
