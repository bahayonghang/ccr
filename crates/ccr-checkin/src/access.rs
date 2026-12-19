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
    if raw_token(text) {
        return true;
    }
    if !text.contains(r#"\u"#) {
        return false;
    }
    // 旧库的单独字段可能保留转义序列，但没有 JSON 字符串的外层引号。
    if !text.contains('"') {
        return serde_json::from_str::<String>(&format!("\"{text}\""))
            .is_ok_and(|decoded| raw_token(&decoded));
    }
    // 原串可能被回填或导出。按出现顺序解码所有键和值，不能先转成会覆盖同名字段的 Map。
    let mut rest = text;
    while let Some(start) = rest.find('"') {
        let mut strings = serde_json::Deserializer::from_str(&rest[start..]).into_iter::<String>();
        if let Some(Ok(decoded)) = strings.next() {
            if raw_token(&decoded) {
                return true;
            }
            rest = &rest[start + strings.byte_offset()..];
        } else {
            rest = &rest[start + 1..];
        }
    }
    false
}

/// Hide a misplaced personal token in a display-only label.
pub fn display_label(value: &str) -> String {
    if contains_token(value) {
        "****".into()
    } else {
        value.to_owned()
    }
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
/// Canonical custom sites can opt in. Catalog sites qualify only when the catalog
/// declares New API v1 routes and the saved row still points at the catalog address.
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
    let catalog = crate::builtin_providers::resolve_builtin_for_provider(p);
    let site_allowed = match (&p.builtin_id, &catalog) {
        (None, None) => true,
        (Some(_), Some(_)) => crate::builtin_providers::new_api_v1_site(p).is_some(),
        _ => false,
    };
    (origin.starts_with("https://") || local)
        && crate::services::checkin_service::redact_provider_feedback(&origin) == origin
        && p.base_url.trim_end_matches('/') == origin
        && site_allowed
        && p.user_info_path == "/api/user/self"
        && p.balance_path == "/api/user/self"
        && matches!(
            crate::builtin_providers::effective_checkin_path(p).as_str(),
            "/api/user/checkin" | ""
        )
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

// 更新站点不改本地创建时间。密文还绑定原始地址，规范化后等价也不能替换。
pub(crate) fn preserves_token_site(saved: &CheckinProvider, next: &CheckinProvider) -> bool {
    saved.id == next.id
        && saved.base_url == next.base_url
        && saved.builtin_id == next.builtin_id
        && crate::protocol::same_request_config(saved, next)
        && supported(next)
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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn supported_allows_bound_v1_builtin_and_rejects_unbound_moved_or_legacy() {
        let builtin = crate::builtin_providers::get_builtin_provider_by_id("builtin-anyrouter")
            .unwrap();
        let bound = builtin.to_checkin_provider();
        assert!(supported(&bound));

        let mut legacy_path = bound.clone();
        legacy_path.checkin_path = "/api/user/sign_in".into();
        assert!(supported(&legacy_path));

        let mut unbound = bound.clone();
        unbound.builtin_id = None;
        assert!(!supported(&unbound));

        let mut moved = bound;
        moved.base_url = "https://other.invalid".into();
        assert!(!supported(&moved));

        let codex = crate::builtin_providers::get_builtin_provider_by_id("builtin-codex-cab")
            .unwrap()
            .to_checkin_provider();
        assert!(!supported(&codex));
    }
}
