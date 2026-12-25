//! API Key 账号导入、视图与身份。
//!
//! 仅接受合理的 `sk-` API Key；支持手动粘贴与 credentialJson / file_text 导入，
//! 不支持桌面端登录态或二进制文件。identity 使用 SHA-256 摘要，view/name 不泄漏完整 Key。

use agent2api_wasm_sdk::{self as sdk, json, Error, Result, Value};
use sha2::{Digest, Sha256};

pub const KEY_FIELDS: &[&str] = &[
    "apiKey",
    "api_key",
    "accessToken",
    "access_token",
    "token",
    "key",
];

pub fn text(value: &Value, keys: &[&str]) -> String {
    keys.iter()
        .find_map(|key| {
            value
                .get(*key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
        })
        .unwrap_or("")
        .to_string()
}

/// 合理的 CCode API Key：`sk-` 前缀，长度有限，只含字母、数字与 `-_.`。
pub fn shape_ok(key: &str) -> bool {
    if key.len() < 6 || key.len() > 8192 {
        return false;
    }
    let Some(rest) = key.strip_prefix("sk-") else {
        return false;
    };
    rest.len() >= 3
        && rest
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
}

pub fn tail(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    chars[chars.len().saturating_sub(4)..].iter().collect()
}

pub fn api_key(secret: &Value) -> Result<String> {
    let key = text(secret, KEY_FIELDS);
    if key.is_empty() {
        return Err(Error::http(
            401,
            "CCode 账号缺少 API Key，请重新粘贴 sk- 开头的密钥",
        ));
    }
    if !shape_ok(&key) {
        return Err(Error::http(
            401,
            "CCode API Key 格式无效，请在 app.ccode.si/keys 重新获取",
        ));
    }
    Ok(key)
}

pub fn identity(secret: &Value) -> Result<String> {
    let key = api_key(secret)?;
    let digest = format!("{:x}", Sha256::digest(key.as_bytes()));
    Ok(format!("ccode-{}", &digest[..16]))
}

pub fn view(secret: &Value) -> Value {
    let key = text(secret, KEY_FIELDS);
    let valid = shape_ok(&key);
    let display = text(secret, &["name"]);
    let display = if display.is_empty() || (!key.is_empty() && display.contains(&key)) {
        format!("CCode {}", tail(&key))
    } else {
        display
    };
    json!({
        "name": display,
        "tokenTail": tail(&key),
        "hasApiKey": valid,
        "hasSession": valid,
        "longLived": true,
        "canRefresh": false
    })
}

pub fn normalize_key(raw: &str) -> String {
    let trimmed = raw.trim().trim_start_matches('\u{feff}').trim();
    let trimmed = trimmed
        .trim_matches(|ch| matches!(ch, '"' | '\'' | '`' | ',' | ';'))
        .trim();
    let trimmed = trimmed
        .strip_prefix("Bearer ")
        .or_else(|| trimmed.strip_prefix("bearer "))
        .unwrap_or(trimmed)
        .trim();
    if let Some(start) = trimmed.find("sk-") {
        let rest: String = trimmed[start + 3..]
            .chars()
            .take_while(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
            .collect();
        if !rest.is_empty() {
            return format!("sk-{rest}");
        }
    }
    trimmed.chars().filter(|ch| !ch.is_whitespace()).collect()
}

fn from_text(content: &str, depth: usize) -> Result<(String, String)> {
    let trimmed = content.trim().trim_start_matches('\u{feff}').trim();
    if trimmed.len() > 256 * 1024 {
        return Err(Error::http(400, "CCode 凭据文本超过大小限制"));
    }
    if trimmed.is_empty() {
        return Err(Error::http(
            400,
            "CCode 凭据文本为空，请粘贴 sk- 开头的 API Key",
        ));
    }
    match serde_json::from_str::<Value>(trimmed) {
        Ok(value) => credentials(&value, depth),
        Err(_) if trimmed.starts_with('{') || trimmed.starts_with('[') => {
            Err(Error::http(400, "CCode 凭据 JSON 格式无效"))
        }
        Err(_) => Ok((trimmed.to_string(), String::new())),
    }
}

fn credentials(value: &Value, depth: usize) -> Result<(String, String)> {
    if depth > 4 {
        return Err(Error::http(400, "CCode 凭据嵌套超过限制"));
    }
    if let Some(raw) = value.as_str() {
        return from_text(raw, depth + 1);
    }
    if !value.is_object() {
        return Err(Error::http(400, "CCode 凭据必须是 API Key 或 JSON 对象"));
    }
    let name = text(value, &["name"]);
    let key = text(value, KEY_FIELDS);
    if !key.is_empty() {
        return Ok((key, name));
    }
    for field in ["credentialJson", "credentialText"] {
        if let Some(raw) = value
            .get(field)
            .and_then(Value::as_str)
            .filter(|raw| !raw.trim().is_empty())
        {
            let (key, inner_name) = from_text(raw, depth + 1)?;
            return Ok((key, if name.is_empty() { inner_name } else { name }));
        }
    }
    for container in ["inputs", "pluginSecret", "secret", "auth"] {
        if value.get(container).is_some_and(Value::is_object) {
            let (key, inner_name) = credentials(&value[container], depth + 1)?;
            return Ok((key, if name.is_empty() { inner_name } else { name }));
        }
    }
    Err(Error::http(
        400,
        "CCode 凭据 JSON 缺少 apiKey、accessToken、token 或 key 字段",
    ))
}

pub fn normalize(params: &Value) -> Result<Value> {
    let source = &params["source"];
    let (raw, name) = match source["kind"].as_str() {
        Some("manual") => {
            let outer = &source["payload"];
            if outer
                .get("methodIndex")
                .is_some_and(|index| !matches!(index.as_u64(), Some(0 | 1)))
            {
                return Err(Error::http(400, "CCode 登录方式已变化，请重新选择"));
            }
            let payload = outer
                .get("inputs")
                .filter(|value| value.is_object())
                .unwrap_or(outer);
            credentials(payload, 0)?
        }
        Some("file_text") => from_text(source["content"].as_str().unwrap_or(""), 0)?,
        Some("file_base64") => {
            return Err(Error::http(
                400,
                "CCode 不支持二进制文件导入，请粘贴 sk- 开头的 API Key",
            ));
        }
        Some("desktop") => {
            return Err(Error::http(
                400,
                "CCode 不支持导入桌面端登录态，请粘贴 API Key 添加账号",
            ));
        }
        _ => {
            return Err(Error::http(
                400,
                "请粘贴 CCode 的 API Key（sk- 开头）或导入凭据文本",
            ));
        }
    };
    if raw.len() > 8192 {
        return Err(Error::http(
            400,
            "粘贴的内容过长，请确认复制的是 API Key 本身",
        ));
    }
    let key = normalize_key(&raw);
    if !shape_ok(&key) {
        return Err(Error::http(
            400,
            "CCode API Key 应以 sk- 开头且只含字母、数字、-、_ 和 .",
        ));
    }
    let explicit_name = text(params, &["name"]);
    let name = if explicit_name.is_empty() {
        name
    } else {
        explicit_name
    };
    let name = if name.is_empty() {
        format!("CCode {}", tail(&key))
    } else {
        name
    };
    if name.chars().count() > 256 || name.chars().any(char::is_control) || name.contains(&key) {
        return Err(Error::http(400, "账号备注过长、包含控制字符或完整 API Key"));
    }
    let secret = json!({ "apiKey": key, "name": name });
    Ok(json!({
        "identity": identity(&secret)?,
        "public": view(&secret),
        "secret": secret,
        "desktop": false
    }))
}

pub fn ensure() -> Result<String> {
    let record = sdk::account()?;
    api_key(&record["secret"])
}

#[derive(Clone)]
pub struct Snapshot {
    pub record: Value,
    pub key: String,
}

impl Snapshot {
    pub fn read() -> Result<Self> {
        let record = sdk::account()?;
        if record["id"].as_str().is_none_or(str::is_empty)
            || record["provider"].as_str() != Some("ccode")
        {
            return Err(
                Error::http(409, "CCode 当前账号不属于 ccode 提供商").with_code("account_changed")
            );
        }
        let key = api_key(&record["secret"])?;
        Ok(Self { record, key })
    }

    pub fn check(&self) -> Result<()> {
        let current = sdk::account()?;
        if ["id", "provider", "identity", "secret", "desktop"]
            .iter()
            .any(|field| current[*field] != self.record[*field])
        {
            return Err(Error::http(409, "CCode 账号或凭据已变化，未继续旧账号操作")
                .with_code("account_changed"));
        }
        Ok(())
    }

    /// 当前账号的稳定 identity（优先账号记录中的 identity 字段，绝不返回 API Key）。
    pub fn identity(&self) -> String {
        self.record["identity"]
            .as_str()
            .filter(|identity| !identity.is_empty())
            .map(str::to_string)
            .or_else(|| self::identity(&self.record["secret"]).ok())
            .unwrap_or_default()
    }
}

pub fn methods(locale: &str) -> Value {
    let (paste_label, paste_hint, import_label, import_field, import_hint) = match locale {
        "en" => (
            "Paste API Key",
            "Create an API key at app.ccode.si/keys and paste the sk- key.",
            "Import credentials text",
            "Credentials JSON or API Key",
            "Select or paste a CCode credential file or API Key to import the account.",
        ),
        "zh-Hant" => (
            "貼上 API Key",
            "在 app.ccode.si/keys 建立 API Key 後貼上 sk- 開頭的密鑰。",
            "匯入憑證文字",
            "憑證 JSON 或 API Key",
            "選擇或貼上 CCode 憑據檔案或 API Key 即可匯入帳號。",
        ),
        "ja" => (
            "API Key を貼り付け",
            "app.ccode.si/keys で API Key を作成し、sk- で始まるキーを貼り付けてください。",
            "認証情報テキストを取り込む",
            "認証情報 JSON または API Key",
            "CCode の認証ファイルまたは API Key を選択・貼り付けてアカウントを取り込めます。",
        ),
        "ko" => (
            "API Key 붙여넣기",
            "app.ccode.si/keys에서 API Key를 만든 뒤 sk-로 시작하는 키를 붙여넣으세요.",
            "인증 정보 텍스트 가져오기",
            "인증 정보 JSON 또는 API Key",
            "CCode 인증 파일 또는 API Key를 선택하거나 붙여넣어 계정을 가져올 수 있습니다.",
        ),
        "pt-BR" => (
            "Colar API Key",
            "Crie uma API Key em app.ccode.si/keys e cole a chave iniciada por sk-.",
            "Importar texto de credenciais",
            "JSON de credenciais ou API Key",
            "Selecione ou cole um arquivo de credenciais ou API Key do CCode para importar a conta.",
        ),
        _ => (
            "粘贴 API Key",
            "在 app.ccode.si/keys 创建 API Key 后粘贴 sk- 开头的密钥。",
            "导入凭证文本",
            "凭证 JSON 或 API Key",
            "选择或粘贴 CCode 凭据文件或 API Key 即可导入账号。",
        ),
    };
    json!({ "methods": [
        {
            "methodIndex": 0,
            "type": "api",
            "label": paste_label,
            "prompts": [
                { "key": "apiKey", "type": "text", "label": "API Key", "secret": true, "placeholder": "sk-…" }
            ],
            "instructions": paste_hint
        },
        {
            "methodIndex": 1,
            "type": "api",
            "label": import_label,
            "prompts": [
                { "key": "credentialJson", "type": "text", "label": import_field, "secret": true }
            ],
            "instructions": import_hint
        }
    ] })
}
