//! Scoped New API user tokens. Only an explicit selection of the documented
//! custom deployment contract can create this credential.
use crate::account_manager::{AccountError, Result};
use crate::{CheckinAccount, CheckinProvider, CryptoError, CryptoManager};
use ccr_core::Secret;

const TAG: &str = "!new-api-pat-v1:";
const FORGOTTEN: &str = "-";

#[derive(Clone)]
pub struct TokenEnrollment {
    pub provider_id: String,
    pub name: String,
    pub user: String,
    pub token: Secret,
    pub profile: String,
}

impl TokenEnrollment {
    pub fn valid(&self) -> bool {
        !self.name.trim().is_empty()
            && !self.name.chars().any(char::is_control)
            && !contains_token(&self.name)
            && !contains_token(&self.profile)
            && valid_pair(&self.token, &self.user)
    }
}

fn raw_token(value: &str) -> bool {
    value.match_indices("nap_").any(|(index, _)| {
        value
            .as_bytes()
            .get(index + 4..index + 47)
            .is_some_and(|suffix| suffix.iter().copied().all(token_char))
    })
}

/// Reject a misplaced personal token even if its JSON key or value uses Unicode escapes.
pub fn contains_token(text: &str) -> bool {
    fn visit(value: &serde_json::Value) -> bool {
        match value {
            serde_json::Value::Object(map) => map.iter().any(|(key, v)| raw_token(key) || visit(v)),
            serde_json::Value::Array(items) => items.iter().any(visit),
            serde_json::Value::String(v) => raw_token(v),
            _ => false,
        }
    }
    raw_token(text)
        || (text.contains(r#"\u"#) && serde_json::from_str(text).is_ok_and(|value| visit(&value)))
}

pub(crate) fn provider_contains_token(site: &CheckinProvider) -> bool {
    [
        &site.id,
        &site.name,
        &site.base_url,
        &site.checkin_path,
        &site.balance_path,
        &site.user_info_path,
        &site.auth_header,
        &site.auth_prefix,
    ]
    .into_iter()
    .any(|value| contains_token(value))
        || site.builtin_id.as_deref().is_some_and(contains_token)
}

pub(crate) fn cookies_contain_token(cookies: &std::collections::HashMap<String, String>) -> bool {
    cookies
        .iter()
        .any(|(key, value)| contains_token(key) || contains_token(value))
}

fn token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')
}

pub fn valid_pair(token: &Secret, user: &str) -> bool {
    user.parse::<u64>()
        .is_ok_and(|id| id > 0 && id.to_string() == user)
        && token
            .expose()
            .strip_prefix("nap_")
            .is_some_and(|key| key.len() == 43 && key.bytes().all(token_char))
}

/// Eligibility for an explicit protocol choice, never proof of a grant.
/// Only canonical custom sites can opt in. Catalog declarations are insufficient.
pub fn supported(p: &CheckinProvider) -> bool {
    let Some(origin) = crate::protocol::validated_origin(p) else {
        return false;
    };
    let local = cfg!(any(test, feature = "test-support"))
        && reqwest::Url::parse(&origin)
            .ok()
            .and_then(|url| {
                url.host_str()?
                    .trim_matches(['[', ']'])
                    .parse::<std::net::IpAddr>()
                    .ok()
            })
            .is_some_and(|ip| ip.is_loopback());
    (origin.starts_with("https://") || local)
        && crate::services::checkin_service::redact_provider_feedback(&origin) == origin
        && p.base_url.trim_end_matches('/') == origin
        && p.builtin_id.is_none()
        && crate::builtin_providers::resolve_builtin_for_provider(p).is_none()
        && p.user_info_path == "/api/user/self"
        && p.balance_path == "/api/user/self"
        && matches!(p.checkin_path.as_str(), "/api/user/checkin" | "")
        && p.auth_header == "Authorization"
        && p.auth_prefix == "Bearer"
}

// 只能由已验证的 New API 根地址生成。站点上报的单位和用户字段不参与命名。
pub(crate) fn quota_unit(site: &CheckinProvider) -> String {
    format!("quota · {}", site.base_url.trim_end_matches('/'))
}

pub fn uses_token(account: &CheckinAccount) -> bool {
    account.cookies_json_encrypted.starts_with(TAG)
}

// 版本前缀不是 Base64，旧客户端直接拒绝。即使前缀被剥离，空 AAD 的 Cookie 解密仍然失败。
pub(crate) fn verify(key: &CryptoManager, value: &str) -> std::result::Result<(), CryptoError> {
    match value.strip_prefix(TAG) {
        Some(sealed) => key.open(sealed, TAG.as_bytes()),
        None => key.decrypt(value),
    }
    .map(drop)
}

fn binding(account: &CheckinAccount, site: &CheckinProvider) -> Result<String> {
    let bytes = serde_json::to_vec(&(
        &account.id,
        account.created_at,
        &account.api_user,
        &account.provider_id,
        &site.id,
        site.created_at,
        &site.base_url,
        &site.builtin_id,
        &site.user_info_path,
        &site.checkin_path,
        &site.balance_path,
        &site.auth_header,
        &site.auth_prefix,
    ))
    .map_err(|_| AccountError::InvalidConfig)?;
    Ok(ccr_core::core::guarded_write::content_version_token(&bytes))
}

pub(crate) fn seal(
    key: &CryptoManager,
    account: &CheckinAccount,
    site: &CheckinProvider,
    token: Option<&Secret>,
) -> Result<String> {
    if token.is_some_and(|secret| !valid_pair(secret, &account.api_user) || !supported(site)) {
        return Err(AccountError::InvalidConfig);
    }
    let payload = Secret::new(format!(
        "{}:{}",
        binding(account, site)?,
        token.map_or(FORGOTTEN, |s| s.expose())
    ));
    let encrypted = key
        .seal(payload.expose(), TAG.as_bytes())
        .map_err(|_| AccountError::CryptoError("Cannot encrypt access token".into()))?;
    Ok(format!("{TAG}{encrypted}"))
}

pub(crate) fn open(
    key: &CryptoManager,
    account: &CheckinAccount,
    site: &CheckinProvider,
) -> Result<Secret> {
    let sealed = account
        .cookies_json_encrypted
        .strip_prefix(TAG)
        .ok_or(AccountError::InvalidConfig)?;
    let payload = key
        .open(sealed, TAG.as_bytes())
        .map_err(|_| AccountError::CryptoError("Device key mismatch".into()))?;
    let (saved, token) = payload
        .expose()
        .split_once(':')
        .ok_or(AccountError::InvalidConfig)?;
    if saved != binding(account, site)? {
        return Err(AccountError::Changed);
    }
    Ok(Secret::from(token))
}
