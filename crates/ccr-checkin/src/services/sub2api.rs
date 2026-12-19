//! Sub2API protocol dialect support (public probe markers, Bearer JWT auth, USD balance, and check-in variants).
//!
//! 仅使用 `Authorization: Bearer <jwt>` 访问 Sub2API 接口，绝不向站点发送登录 Cookie
//! 或 New API / Veloera 用户标识头，也绝不把 USD 余额除以 500,000。

use super::checkin_service::{
    UserInfoProbe, apply_browser_headers, is_already_checked_in_message, is_cf_challenge,
    is_waf_challenge_response, provider_client_builder, redact_provider_feedback, safe_reward,
};
use crate::CheckinProvider;
use crate::core::error::{BalanceUnitError, CheckinServiceError};
use crate::models::checkin::{BalanceSnapshot, CheckinStatus, CookieCredentials};
use ccr_core::Secret;
use reqwest::{Client, Proxy, StatusCode, Url};
use serde_json::Value;
use std::collections::HashMap;

/// Default public settings endpoint for Sub2API deployments.
const MAX_SUB2API_RESPONSE_BYTES: usize = 256 * 1024;

async fn read_response_text_limited(
    mut response: reqwest::Response,
    max_bytes: usize,
    is_submit: bool,
) -> Result<String> {
    let oversize = || {
        if is_submit {
            denied(
                "result_unknown",
                "Sub2API 签到响应体超出大小上限，请核对站点状态。",
            )
        } else {
            denied("api_error", "Sub2API 响应体超出大小上限。")
        }
    };
    if response
        .content_length()
        .is_some_and(|len| len > max_bytes as u64)
    {
        return Err(oversize());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| CheckinServiceError::Network("Sub2API response interrupted".into()))?
    {
        if bytes.len().saturating_add(chunk.len()) > max_bytes {
            return Err(oversize());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub const DEFAULT_STATUS_PATH: &str = "/api/v1/settings/public";

/// Default authenticated identity and USD balance endpoint for Sub2API deployments.
pub const DEFAULT_AUTH_ME_PATH: &str = "/api/v1/auth/me";

/// Sub2API Pro check-in submission endpoint.
pub const PRO_CHECKIN_PATH: &str = "/api/v1/redeem/checkin";

/// Sub2API Pro check-in status endpoint.
pub const PRO_CHECKIN_STATUS_PATH: &str = "/api/v1/redeem/checkin/status";

/// Sub2API check-in path variants declared across the catalog and ecosystem.
const SUB2API_UNIQUE_CHECKIN_PATHS: &[&str] = &[
    PRO_CHECKIN_PATH,
    "/api/v1/user/checkin",
    "/api/v1/check-in",
    "/api/v1/checkin",
    "/api/v1/user/check-in",
];

type Result<T> = std::result::Result<T, CheckinServiceError>;

/// Validated same-origin routes for a Sub2API provider deployment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sub2ApiRoutes {
    /// Normalized provider origin and optional base path.
    pub base_url: String,
    /// Public settings endpoint path.
    pub status_path: String,
    /// Authenticated user identity endpoint path.
    pub user_info_path: String,
    /// Authenticated USD balance endpoint path.
    pub balance_path: String,
    /// Check-in submission path when configured.
    pub checkin_path: Option<String>,
    /// Candidate GET paths for checking today's check-in status, ordered by preference.
    pub checkin_status_candidates: Vec<String>,
}

/// Authenticated Sub2API user profile parsed from `/api/v1/auth/me`.
#[derive(Clone, Debug, PartialEq)]
pub struct Sub2ApiProfile {
    /// Positive user identifier returned by the site.
    pub user_id: String,
    /// Remaining USD balance (never divided by 500,000).
    pub balance_usd: Option<f64>,
    /// Consumed USD balance when published by the site.
    pub used_usd: Option<f64>,
    /// Total USD balance when published by the site.
    pub total_usd: Option<f64>,
    /// Explicit verified currency unit (defaults to `"USD"`).
    pub currency: String,
}

impl Sub2ApiProfile {
    /// Return the numeric user ID when `user_id` is a positive base-10 integer.
    pub fn user_id_u64(&self) -> Option<u64> {
        self.user_id.parse::<u64>().ok().filter(|id| *id > 0)
    }
}

/// Return `true` when provider paths unmistakably identify a Sub2API deployment.
pub fn is_sub2api_route_hint(user_info_path: &str, balance_path: &str, checkin_path: &str) -> bool {
    user_info_path == DEFAULT_AUTH_ME_PATH
        || balance_path == DEFAULT_AUTH_ME_PATH
        || SUB2API_UNIQUE_CHECKIN_PATHS.contains(&checkin_path)
}

/// Return `true` when `provider` resolves to the Sub2API protocol dialect.
pub fn is_sub2api_provider(provider: &CheckinProvider) -> bool {
    if let Some(builtin) = crate::builtin_providers::resolve_builtin_for_provider(provider) {
        return builtin.dialect.as_deref() == Some(crate::builtin_providers::SUB2API);
    }
    let checkin = crate::builtin_providers::effective_checkin_path(provider);
    is_sub2api_route_hint(&provider.user_info_path, &provider.balance_path, &checkin)
}

/// Validate a relative Sub2API route path against traversal, absolute URLs, and injection.
pub fn validate_relative_path(raw: &str) -> Option<String> {
    if raw.is_empty()
        || !raw.starts_with('/')
        || raw.starts_with("//")
        || raw.contains(['\\', '?', '#', '%'])
        || raw.chars().any(|c| c.is_whitespace() || c.is_control())
        || raw.split('/').any(|seg| matches!(seg, "." | ".."))
        || crate::access::contains_token(raw)
    {
        return None;
    }
    Some(raw.to_owned())
}

/// Validate that `path` resolves to the exact same origin as `provider`.
pub fn validate_same_origin_url(provider: &CheckinProvider, path: &str) -> Result<String> {
    let invalid =
        || CheckinServiceError::Provider("Sub2API 端点路径非法或与站点不同源，已拒绝请求".into());
    let origin = crate::protocol::validated_origin(provider).ok_or_else(invalid)?;
    let clean = validate_relative_path(path).ok_or_else(invalid)?;
    let base = crate::protocol::normalized_address(&provider.base_url).ok_or_else(invalid)?;
    let actual = Url::parse(&provider.endpoint_url(&clean)).map_err(|_| invalid())?;
    let expected = Url::parse(&format!("{base}{clean}")).map_err(|_| invalid())?;
    if actual.origin().ascii_serialization() != origin || actual != expected {
        return Err(invalid());
    }
    Ok(actual.into())
}

/// Build a validated same-origin status URL with an optional safe `timezone` query parameter.
pub fn build_status_url_with_timezone(
    provider: &CheckinProvider,
    path: &str,
    timezone: Option<&str>,
) -> Result<String> {
    let base_url = validate_same_origin_url(provider, path)?;
    let Some(tz) = timezone.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(base_url);
    };
    if tz.len() > 64
        || tz.contains("..")
        || !tz
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-' | b'+'))
    {
        return Err(CheckinServiceError::Provider(
            "Sub2API 时区参数格式非法，已拒绝请求".into(),
        ));
    }
    let mut url = Url::parse(&base_url)
        .map_err(|_| CheckinServiceError::Provider("Sub2API 端点地址无效".into()))?;
    url.query_pairs_mut().append_pair("timezone", tz);
    Ok(url.into())
}

/// Resolve and validate all endpoints for a Sub2API provider deployment.
pub fn resolve_routes(provider: &CheckinProvider) -> Result<Sub2ApiRoutes> {
    let base_url = crate::protocol::normalized_address(&provider.base_url)
        .ok_or_else(|| CheckinServiceError::Provider("Sub2API 站点地址非法，已拒绝请求".into()))?;
    let _origin = crate::protocol::validated_origin(provider)
        .ok_or_else(|| CheckinServiceError::Provider("Sub2API 站点或路径未通过同源校验".into()))?;

    let user_info_raw = if provider.user_info_path.is_empty() {
        DEFAULT_AUTH_ME_PATH
    } else {
        provider.user_info_path.as_str()
    };
    let balance_raw = if provider.balance_path.is_empty() {
        DEFAULT_AUTH_ME_PATH
    } else {
        provider.balance_path.as_str()
    };
    let user_info_path = validate_relative_path(user_info_raw)
        .ok_or_else(|| CheckinServiceError::Provider("Sub2API 用户信息路径非法".into()))?;
    let balance_path = validate_relative_path(balance_raw)
        .ok_or_else(|| CheckinServiceError::Provider("Sub2API 余额路径非法".into()))?;
    validate_same_origin_url(provider, &user_info_path)?;
    validate_same_origin_url(provider, &balance_path)?;

    let effective_checkin = crate::builtin_providers::effective_checkin_path(provider);
    let checkin_path = if effective_checkin.is_empty() {
        None
    } else {
        let valid = validate_relative_path(&effective_checkin)
            .ok_or_else(|| CheckinServiceError::Provider("Sub2API 签到路径非法".into()))?;
        validate_same_origin_url(provider, &valid)?;
        Some(valid)
    };

    // 仅当保存地址与目录地址完全一致时采纳目录声明的状态接口路径，避免跨址篡改。
    let matched_builtin =
        crate::builtin_providers::resolve_builtin_for_provider(provider).filter(|bp| {
            crate::builtin_providers::normalized_base_url(&provider.base_url)
                == crate::builtin_providers::normalized_base_url(&bp.base_url)
        });
    let status_path = matched_builtin
        .as_ref()
        .and_then(|bp| bp.status_path.as_deref())
        .and_then(validate_relative_path)
        .unwrap_or_else(|| DEFAULT_STATUS_PATH.to_owned());
    validate_same_origin_url(provider, &status_path)?;

    let checkin_status_candidates = if let Some(declared) = matched_builtin
        .as_ref()
        .and_then(|bp| bp.checkin_status_path.as_deref())
    {
        let valid = validate_relative_path(declared)
            .ok_or_else(|| CheckinServiceError::Provider("Sub2API 签到状态路径非法".into()))?;
        validate_same_origin_url(provider, &valid)?;
        vec![valid]
    } else {
        derive_status_candidates(provider, checkin_path.as_deref())?
    };

    Ok(Sub2ApiRoutes {
        base_url,
        status_path,
        user_info_path,
        balance_path,
        checkin_path,
        checkin_status_candidates,
    })
}

fn derive_status_candidates(
    provider: &CheckinProvider,
    checkin_path: Option<&str>,
) -> Result<Vec<String>> {
    let Some(path) = checkin_path else {
        return Ok(Vec::new());
    };
    let trimmed = path.trim_end_matches('/');
    let raw_candidates = match trimmed {
        PRO_CHECKIN_PATH => vec![PRO_CHECKIN_STATUS_PATH.to_owned()],
        "/api/checkin" => vec!["/api/checkin/status".to_owned()],
        "/api/v1/check-in" => vec!["/api/v1/check-in/status".to_owned()],
        // `/api/v1/user/checkin` 同时存在 `/status` 变体（codexcli）与同路径 GET 变体（xingchiapi）。
        "/api/v1/user/checkin" | "/api/v1/checkin" | "/api/v1/user/check-in" => {
            vec![format!("{trimmed}/status"), trimmed.to_owned()]
        }
        other => vec![format!("{other}/status"), other.to_owned()],
    };
    let mut validated = Vec::with_capacity(raw_candidates.len());
    for candidate in raw_candidates {
        let valid = validate_relative_path(&candidate)
            .ok_or_else(|| CheckinServiceError::Provider("Sub2API 签到状态路径非法".into()))?;
        validate_same_origin_url(provider, &valid)?;
        if !validated.contains(&valid) {
            validated.push(valid);
        }
    }
    Ok(validated)
}

/// Redact JWT-shaped three-segment base64url tokens (`eyJ...`) from text.
pub fn redact_jwt_like(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    while cursor < bytes.len() {
        let Some(offset) = text[cursor..].find("eyJ") else {
            out.push_str(&text[cursor..]);
            break;
        };
        let start = cursor + offset;
        let boundary_ok = start == 0 || !is_jwt_char(bytes[start - 1]);
        let mut end = start;
        while end < bytes.len() && is_jwt_char(bytes[end]) {
            end += 1;
        }
        let candidate = &text[start..end];
        if boundary_ok && is_jwt_shaped(candidate) {
            out.push_str(&text[cursor..start]);
            out.push_str("****");
            cursor = end;
        } else {
            out.push_str(&text[cursor..start + 3]);
            cursor = start + 3;
        }
    }
    out
}

fn is_jwt_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')
}

fn is_jwt_shaped(value: &str) -> bool {
    let mut parts = value.split('.');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(h), Some(p), Some(s), None) => {
            value.len() >= 24 && h.len() >= 6 && p.len() >= 6 && s.len() >= 4
        }
        _ => false,
    }
}

fn sanitize_sub2api_text(raw: &str, token: &str) -> String {
    let stripped = if !token.is_empty() && raw.contains(token) {
        raw.replace(token, "****")
    } else {
        raw.to_owned()
    };
    let no_jwt = redact_jwt_like(&stripped);
    redact_provider_feedback(&no_jwt)
}

/// Map a Sub2API JWT / authentication rejection code to `(error_code, message)`.
pub fn map_jwt_error(code: &str) -> Option<(&'static str, &'static str)> {
    match code.trim().to_ascii_uppercase().as_str() {
        "UNAUTHORIZED" => Some((
            "token_invalid",
            "Sub2API 访问令牌缺失或未授权，请重新登录并粘贴 Bearer JWT。",
        )),
        "INVALID_AUTH_HEADER" => Some((
            "token_invalid",
            "Sub2API 认证头格式无效，请使用 Bearer JWT 访问令牌（而非 Cookie / Api-User）。",
        )),
        "EMPTY_TOKEN" => Some((
            "token_invalid",
            "Sub2API 访问令牌为空，请粘贴有效的 Bearer JWT。",
        )),
        "TOKEN_EXPIRED" => Some((
            "token_expired",
            "Sub2API 访问令牌已过期，请在站点重新登录后更新 Bearer JWT。",
        )),
        "INVALID_TOKEN" => Some((
            "token_invalid",
            "Sub2API 访问令牌无效，请重新获取 Bearer JWT。",
        )),
        "USER_NOT_FOUND" => Some((
            "token_invalid",
            "Sub2API 对应用户不存在，请核对站点与账号。",
        )),
        "USER_INACTIVE" => Some((
            "account_inactive",
            "Sub2API 账号已停用或未激活，请联系站点管理员。",
        )),
        "TOKEN_REVOKED" => Some((
            "token_expired",
            "Sub2API 访问令牌已撤销，请重新登录后更新 Bearer JWT。",
        )),
        _ => None,
    }
}

fn denied(code: &'static str, message: impl Into<String>) -> CheckinServiceError {
    CheckinServiceError::ProviderResponse {
        code,
        message: message.into(),
    }
}

fn role_forbidden_error() -> CheckinServiceError {
    denied(
        "permission_denied",
        "当前 Sub2API 账号角色无权执行每日签到（DAILY_CHECKIN_ROLE_FORBIDDEN）。",
    )
}

fn checkin_disabled_error() -> CheckinServiceError {
    denied(
        "checkin_disabled",
        "该 Sub2API 站点未开启每日签到（DAILY_CHECKIN_DISABLED）。",
    )
}

fn strip_bearer_prefix(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("bearer "))
    {
        trimmed[7..].trim()
    } else {
        trimmed
    }
}

fn validate_bearer_token(raw: &str) -> Result<Secret> {
    let token = strip_bearer_prefix(raw);
    if token.is_empty() {
        return Err(denied(
            "token_invalid",
            "Sub2API 访问令牌为空，请粘贴有效的 Bearer JWT。",
        ));
    }
    if token.starts_with("nap_") {
        return Err(denied(
            "token_invalid",
            "Sub2API 需要 Bearer JWT 访问令牌，不支持 New API 个人令牌（nap_）。",
        ));
    }
    if !token.bytes().all(|b| b.is_ascii_graphic() && b != b';') {
        return Err(denied(
            "token_invalid",
            "Sub2API Bearer JWT 格式无效（不能包含空格、控制字符或分号）。",
        ));
    }
    Ok(Secret::new(token.to_owned()))
}

/// Extract a Sub2API Bearer JWT from stored `CookieCredentials` without echoing secrets.
pub(crate) fn extract_bearer_jwt(credentials: &CookieCredentials) -> Result<Secret> {
    for candidate_key in [
        "authorization",
        "access_token",
        "auth_token",
        "token",
        "jwt",
        "session",
    ] {
        if let Some((_, value)) = credentials
            .cookies
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(candidate_key))
        {
            return validate_bearer_token(value);
        }
    }
    Err(denied(
        "token_invalid",
        "Sub2API 需要 Bearer 访问令牌（JWT），请粘贴 JWT 或含 access_token / auth_token / token 的 JSON。",
    ))
}

/// Parse unsaved Sub2API enrollment credentials, allowing `Authorization: Bearer <jwt>`.
pub(crate) fn enrollment_credentials(
    cookies: &Secret,
    api_user: &str,
) -> Result<CookieCredentials> {
    let trimmed_user = api_user.trim();
    if !trimmed_user.bytes().all(|b| b.is_ascii_graphic())
        || crate::access::contains_token(trimmed_user)
    {
        return Err(denied(
            "token_invalid",
            "Sub2API 可选用户标识不能包含空格或个人令牌。",
        ));
    }
    let creds =
        CookieCredentials::from_json(cookies.expose(), trimmed_user.to_owned()).map_err(|_| {
            denied(
                "token_invalid",
                "Sub2API 凭据格式无效，请粘贴 Bearer JWT 或 JSON 对象。",
            )
        })?;
    // 校验提取出的 JWT 合法性，防止误存 New API PAT 或空值。
    let _ = extract_bearer_jwt(&creds)?;
    Ok(creds)
}

fn json_error_code(json: &Value) -> Option<&str> {
    json.get("code")
        .and_then(Value::as_str)
        .or_else(|| json.get("error_code").and_then(Value::as_str))
        .or_else(|| {
            json.get("data")
                .and_then(|d| d.get("code"))
                .and_then(Value::as_str)
        })
        .or_else(|| {
            json.get("error")
                .and_then(|e| e.get("code"))
                .and_then(Value::as_str)
        })
}

fn json_message(json: &Value) -> Option<&str> {
    json.get("message")
        .or_else(|| json.get("msg"))
        .or_else(|| json.get("detail"))
        .or_else(|| json.get("error").and_then(|e| e.get("message")))
        .or_else(|| json.get("error"))
        .or_else(|| json.get("data").and_then(|d| d.get("message")))
        .and_then(Value::as_str)
}

fn envelope_is_ok(status: StatusCode, json: &Value) -> bool {
    if !status.is_success() {
        return false;
    }
    if json.get("success").and_then(Value::as_bool) == Some(false) {
        return false;
    }
    match json.get("code") {
        None | Some(Value::Null) => true,
        Some(Value::Number(n)) => matches!(n.as_i64(), Some(0 | 200)),
        Some(Value::String(s)) => matches!(s.as_str(), "0" | "200" | "OK" | "ok" | "SUCCESS"),
        Some(_) => false,
    }
}

fn map_error_code(code: &str) -> Option<CheckinServiceError> {
    let upper = code.trim().to_ascii_uppercase();
    if upper == "DAILY_CHECKIN_DISABLED" {
        return Some(checkin_disabled_error());
    }
    if upper == "DAILY_CHECKIN_ROLE_FORBIDDEN" {
        return Some(role_forbidden_error());
    }
    map_jwt_error(&upper).map(|(mapped, msg)| denied(mapped, msg))
}

fn parse_finite_number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
        .filter(|n| n.is_finite())
}

fn parse_user_id(data: &Value, root: &Value) -> Option<String> {
    let raw = data
        .get("id")
        .or_else(|| data.get("user_id"))
        .or_else(|| root.get("id"))
        .or_else(|| root.get("user_id"))?;
    match raw {
        Value::Number(n) => n.as_u64().filter(|id| *id > 0).map(|id| id.to_string()),
        Value::String(s) => {
            let trimmed = s.trim();
            (!trimmed.is_empty() && trimmed != "0").then(|| trimmed.to_owned())
        }
        _ => None,
    }
}

fn parse_currency(data: &Value, root: &Value) -> Result<String> {
    let mut currency = None;
    for raw in [data.get("currency"), root.get("currency")]
        .into_iter()
        .flatten()
    {
        let unit = raw
            .as_str()
            .and_then(crate::overview::known_unit)
            .ok_or(BalanceUnitError::Unrecognized)?;
        if currency
            .replace(unit)
            .is_some_and(|previous| previous != unit)
        {
            return Err(BalanceUnitError::Conflicting.into());
        }
    }
    Ok(currency.unwrap_or("USD").to_owned())
}

fn account_is_inactive(data: &Value) -> bool {
    match data.get("status") {
        Some(Value::String(s)) => matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "inactive" | "disabled" | "banned" | "suspended" | "deleted"
        ),
        Some(Value::Number(n)) => n.as_i64().is_some_and(|v| v != 1),
        Some(Value::Bool(active)) => !active,
        _ => false,
    }
}

fn format_usd_reward(value: &Value, token: &str) -> Option<String> {
    if let Some(amount) = parse_finite_number(value).filter(|v| *v >= 0.0) {
        if amount > 0.0 && amount < 0.01 {
            return Some(format!("+${amount}"));
        }
        let rounded = (amount * 100.0).round() / 100.0;
        return Some(format!("+${rounded:.2}"));
    }
    let raw = value.as_str()?.trim();
    if raw.is_empty() {
        return None;
    }
    let mut secrets = HashMap::new();
    secrets.insert("access_token".to_owned(), token.to_owned());
    let cleaned = redact_jwt_like(&safe_reward(raw.to_owned(), &secrets));
    Some(cleaned)
}

fn parse_checkin_status_payload(json: &Value, token: &str) -> Result<Option<bool>> {
    let data = json.get("data").unwrap_or(json);
    if !data.is_object() {
        return Err(denied("api_error", "Sub2API 签到状态响应格式异常。"));
    }
    for key in ["enabled", "checkin_enabled", "check_in_enabled"] {
        if data.get(key).and_then(Value::as_bool) == Some(false)
            || json.get(key).and_then(Value::as_bool) == Some(false)
        {
            return Err(checkin_disabled_error());
        }
    }
    if data.get("role_allowed").and_then(Value::as_bool) == Some(false) {
        return Err(role_forbidden_error());
    }
    let mut resolved: Option<bool> = None;
    let conflict = || denied("api_error", "Sub2API 签到状态响应字段冲突。");
    for (key, invert) in [
        ("checked_in_today", false),
        ("checked_in", false),
        ("has_checked_in", false),
        ("already_checked_in", false),
        ("is_checked_in", false),
        ("can_check_in", true),
    ] {
        let Some(raw) = data.get(key).or_else(|| json.get(key)) else {
            continue;
        };
        let Some(flag) = raw.as_bool() else {
            return Err(denied("api_error", "Sub2API 签到状态字段类型无效。"));
        };
        let checked = if invert { !flag } else { flag };
        if resolved
            .replace(checked)
            .is_some_and(|prev| prev != checked)
        {
            return Err(conflict());
        }
    }
    if resolved.is_none()
        && let Some(msg) = json_message(json)
        && is_already_checked_in_message(&sanitize_sub2api_text(msg, token))
    {
        return Ok(Some(true));
    }
    Ok(resolved)
}

fn check_challenge(
    status: StatusCode,
    headers: &reqwest::header::HeaderMap,
    body: &str,
) -> Result<()> {
    if is_waf_challenge_response(status, headers, body) {
        return Err(CheckinServiceError::Api("WAF verification required".into()));
    }
    if is_cf_challenge(status, body) {
        return Err(CheckinServiceError::Api(
            "Cloudflare verification required".into(),
        ));
    }
    Ok(())
}

/// Authenticated Sub2API HTTP session sending only `Authorization: Bearer <jwt>`.
pub(super) struct Sub2ApiSession {
    client: Client,
    provider: CheckinProvider,
    routes: Sub2ApiRoutes,
    token: Secret,
    api_user: String,
    challenge_cookie: Option<String>,
}

impl Sub2ApiSession {
    pub(super) fn from_credentials(
        provider: &CheckinProvider,
        credentials: &CookieCredentials,
        challenge_cookie: Option<String>,
        proxy_url: Option<&str>,
    ) -> Result<Self> {
        let routes = resolve_routes(provider)?;
        let token = extract_bearer_jwt(credentials)?;
        // 独立无 Cookie 容器客户端：禁重定向、禁自动重试，仅沿用显式代理。
        let mut builder = provider_client_builder()
            .no_proxy()
            .retry(reqwest::retry::never());
        if let Some(proxy) = proxy_url {
            builder = builder.proxy(
                Proxy::all(proxy)
                    .map_err(|_| CheckinServiceError::Network("Invalid proxy".into()))?,
            );
        }
        let client = builder
            .build()
            .map_err(|_| CheckinServiceError::Network("Sub2API connection failed".into()))?;
        Ok(Self {
            client,
            provider: provider.clone(),
            routes,
            token,
            api_user: credentials.api_user.trim().to_owned(),
            challenge_cookie,
        })
    }

    pub(super) fn has_api_user(&self) -> bool {
        !self.api_user.is_empty()
    }

    fn apply_auth(&self, builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        let origin = self.routes.base_url.as_str();
        let mut req = apply_browser_headers(builder, origin)
            .header("X-Requested-With", "XMLHttpRequest")
            .bearer_auth(self.token.expose());
        // 仅附带通过白名单校验的 WAF/CF 挑战 Cookie，从不附带登录 Cookie 或 New-Api-User。
        if let Some(cookie) = &self.challenge_cookie {
            req = req.header("Cookie", cookie);
        }
        req
    }

    async fn send_get(
        &self,
        url: &str,
        preflight: bool,
    ) -> Result<(StatusCode, reqwest::header::HeaderMap, String)> {
        let request = self
            .apply_auth(self.client.get(url))
            .build()
            .map_err(|_| denied("token_invalid", "Sub2API 请求构造失败，请检查访问令牌。"))?;
        let response = self.client.execute(request).await.map_err(|err| {
            if preflight && err.is_timeout() {
                denied("temporary", "Sub2API 站点暂时不可用，未提交签到。")
            } else {
                CheckinServiceError::Network("Sub2API connection failed".into())
            }
        })?;
        let status = response.status();
        let headers = response.headers().clone();
        let body = read_response_text_limited(response, MAX_SUB2API_RESPONSE_BYTES, false).await?;
        Ok((status, headers, body))
    }

    fn parse_error_reply(
        &self,
        status: StatusCode,
        headers: &reqwest::header::HeaderMap,
        body: &str,
        is_submit: bool,
    ) -> CheckinServiceError {
        if let Err(challenge) = check_challenge(status, headers, body) {
            return challenge;
        }
        if status.is_redirection() {
            return if is_submit {
                denied(
                    "result_unknown",
                    "Sub2API 签到响应发生重定向，请核对站点状态。",
                )
            } else {
                denied("api_error", "Sub2API 已拦截重定向响应，请检查站点地址。")
            };
        }
        if let Ok(json) = serde_json::from_str::<Value>(body) {
            if let Some(code) = json_error_code(&json)
                && let Some(err) = map_error_code(code)
            {
                return err;
            }
            if status == StatusCode::UNAUTHORIZED {
                return denied(
                    "token_invalid",
                    "Sub2API 访问令牌无效或已过期，请重新登录并更新 Bearer JWT。",
                );
            }
            if status == StatusCode::FORBIDDEN {
                if let Some(msg) = json_message(&json) {
                    let lower = msg.to_ascii_lowercase();
                    if lower.contains("disabled")
                        || lower.contains("not enabled")
                        || msg.contains("未开启")
                        || msg.contains("已关闭")
                    {
                        return checkin_disabled_error();
                    }
                    if lower.contains("role") || msg.contains("角色") {
                        return role_forbidden_error();
                    }
                }
                return denied(
                    "permission_denied",
                    "Sub2API 拒绝了该请求，请确认账号权限或签到是否已开启。",
                );
            }
            if is_submit && (status.is_server_error() || matches!(status.as_u16(), 408 | 429)) {
                return denied(
                    "result_unknown",
                    "Sub2API 签到响应超时或异常，请核对站点状态。",
                );
            }
            if status.is_server_error() || matches!(status.as_u16(), 408 | 429) {
                return denied("temporary", "Sub2API 站点正在限流或暂时不可用。");
            }
            if let Some(msg) = json_message(&json) {
                let safe = sanitize_sub2api_text(msg, self.token.expose());
                return denied(
                    if is_submit {
                        "result_unknown"
                    } else {
                        "api_error"
                    },
                    format!("HTTP {}: {safe}", status.as_u16()),
                );
            }
        }
        if status == StatusCode::UNAUTHORIZED {
            return denied(
                "token_invalid",
                "Sub2API 访问令牌无效或已过期，请重新登录并更新 Bearer JWT。",
            );
        }
        if status == StatusCode::FORBIDDEN {
            return denied(
                "permission_denied",
                "Sub2API 拒绝了该请求，请确认账号权限或站点防护状态。",
            );
        }
        if !is_submit && (status.is_server_error() || matches!(status.as_u16(), 408 | 429)) {
            return denied("temporary", "Sub2API 站点正在限流或暂时不可用。");
        }
        denied(
            if is_submit {
                "result_unknown"
            } else {
                "api_error"
            },
            format!("HTTP {}: Sub2API 响应格式异常。", status.as_u16()),
        )
    }

    /// Fetch and verify identity plus optional USD balance via `user_info_path`.
    pub(super) async fn profile(&self) -> Result<Sub2ApiProfile> {
        let url = validate_same_origin_url(&self.provider, &self.routes.user_info_path)?;
        let (status, headers, body) = self.send_get(&url, false).await?;
        check_challenge(status, &headers, &body)?;
        if status.is_redirection() {
            return Err(denied(
                "api_error",
                "Sub2API 已拦截重定向响应，请检查站点地址。",
            ));
        }
        if !status.is_success() {
            return Err(self.parse_error_reply(status, &headers, &body, false));
        }
        let json: Value = serde_json::from_str(&body)
            .map_err(|_| denied("api_error", "Sub2API 身份接口返回非 JSON 内容。"))?;
        if !envelope_is_ok(status, &json) {
            return Err(self.parse_error_reply(status, &headers, &body, false));
        }
        let data = json.get("data").unwrap_or(&json);
        if !data.is_object() {
            return Err(denied("api_error", "Sub2API 身份响应缺少用户对象。"));
        }
        if account_is_inactive(data) {
            return Err(map_jwt_error("USER_INACTIVE")
                .map(|(code, msg)| denied(code, msg))
                .unwrap_or_else(|| denied("account_inactive", "Sub2API 账号已停用。")));
        }
        let user_id = parse_user_id(data, &json)
            .ok_or_else(|| denied("api_error", "Sub2API 身份响应缺少有效用户 ID。"))?;
        if !self.api_user.is_empty() && self.api_user != user_id {
            return Err(denied(
                "token_invalid",
                "Sub2API 返回的用户与当前账号标识不匹配，请核对 Bearer JWT。",
            ));
        }
        let currency = parse_currency(data, &json)?;
        // Sub2API 余额单位直接为 USD，严禁除以 500,000。
        let balance_usd = data
            .get("balance")
            .or_else(|| json.get("balance"))
            .and_then(parse_finite_number);
        let used_usd = data
            .get("used_balance")
            .or_else(|| data.get("used"))
            .or_else(|| data.get("total_consumed"))
            .or_else(|| json.get("used_balance"))
            .and_then(parse_finite_number);
        let total_usd = data
            .get("total_balance")
            .or_else(|| data.get("total"))
            .or_else(|| json.get("total_balance"))
            .and_then(parse_finite_number);
        Ok(Sub2ApiProfile {
            user_id,
            balance_usd,
            used_usd,
            total_usd,
            currency,
        })
    }

    /// Fetch the account's USD balance snapshot directly from `/api/v1/auth/me`.
    pub(super) async fn balance(
        &self,
        account_id: &str,
        expected_user: Option<&str>,
    ) -> Result<BalanceSnapshot> {
        let profile = self.profile().await?;
        if let Some(expected) = expected_user
            && expected != profile.user_id
        {
            return Err(denied(
                "token_invalid",
                "Sub2API 返回的用户与签到核对用户不一致。",
            ));
        }
        let remaining = profile
            .balance_usd
            .ok_or_else(|| denied("api_error", "Sub2API 余额响应缺少有效的 USD balance 字段。"))?;
        let used = profile.used_usd.unwrap_or(0.0);
        let total = profile.total_usd.unwrap_or(remaining + used);
        Ok(BalanceSnapshot::new(
            account_id.to_owned(),
            total,
            used,
            remaining,
            profile.currency,
        ))
    }

    /// Query today's check-in status across the resolved Sub2API status route candidates.
    pub(super) async fn checked_status(
        &self,
        preflight: bool,
        timezone: Option<&str>,
    ) -> Result<Option<bool>> {
        let candidates = &self.routes.checkin_status_candidates;
        if candidates.is_empty() {
            return Ok(None);
        }
        for (idx, path) in candidates.iter().enumerate() {
            let tz = (path == "/api/v1/user/checkin")
                .then_some(timezone)
                .flatten();
            let url = build_status_url_with_timezone(&self.provider, path, tz)?;
            let (status, headers, body) = self.send_get(&url, preflight).await?;
            check_challenge(status, &headers, &body)?;
            if status.is_redirection() {
                return Err(denied(
                    "api_error",
                    "Sub2API 已拦截重定向响应，请检查站点地址。",
                ));
            }
            if matches!(
                status,
                StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED
            ) && idx + 1 < candidates.len()
            {
                // 若存在显式已知回退路由（如 `/api/v1/user/checkin/status` 不存在时回退同路径 GET）。
                if let Ok(json) = serde_json::from_str::<Value>(&body)
                    && let Some(code) = json_error_code(&json)
                    && let Some(err) = map_error_code(code)
                {
                    return Err(err);
                }
                continue;
            }
            if !status.is_success() {
                return Err(self.parse_error_reply(status, &headers, &body, false));
            }
            let json: Value = serde_json::from_str(&body)
                .map_err(|_| denied("api_error", "Sub2API 签到状态接口返回非 JSON 内容。"))?;
            if !envelope_is_ok(status, &json) {
                return Err(self.parse_error_reply(status, &headers, &body, false));
            }
            return parse_checkin_status_payload(&json, self.token.expose());
        }
        Ok(None)
    }

    /// Execute the pre-check probe (identity + balance + check-in status).
    pub(super) async fn probe(&self, follow_up: bool) -> Result<UserInfoProbe> {
        let profile = self.profile().await?;
        let checked_in_today = self.checked_status(!follow_up, None).await?;
        Ok(UserInfoProbe {
            site_user: Some(profile.user_id),
            checked_in_today,
            quota: None,
            balance_usd: profile.balance_usd,
        })
    }

    /// Submit a daily check-in POST request with `{}` body and `Authorization: Bearer <jwt>`.
    pub(super) async fn submit(
        &self,
        expected_user: Option<&str>,
        before_post: impl FnOnce() -> Result<()>,
    ) -> Result<super::checkin_service::CheckinSuccessOutcome> {
        let Some(checkin_path) = self.routes.checkin_path.as_deref() else {
            return Err(checkin_disabled_error());
        };
        let url = validate_same_origin_url(&self.provider, checkin_path)?;
        let request = self
            .apply_auth(self.client.post(&url))
            .header("Content-Type", "application/json")
            .body("{}")
            .build()
            .map_err(|_| denied("token_invalid", "Sub2API 签到请求构造失败。"))?;
        before_post()?;
        let response = self
            .client
            .execute(request)
            .await
            .map_err(|_| CheckinServiceError::Network("Sub2API connection failed".into()))?;
        let status = response.status();
        let headers = response.headers().clone();
        let body = read_response_text_limited(response, MAX_SUB2API_RESPONSE_BYTES, true).await?;

        if status.is_redirection() {
            return Err(denied(
                "result_unknown",
                "Sub2API 签到响应发生重定向，未转发凭据，请核对站点状态。",
            ));
        }

        let unknown = || {
            denied(
                "result_unknown",
                "Sub2API 签到响应格式异常，请核对站点状态。",
            )
        };
        let Ok(json) = serde_json::from_str::<Value>(&body) else {
            check_challenge(status, &headers, &body)?;
            return Err(match status.as_u16() {
                401 => denied(
                    "token_invalid",
                    "Sub2API 访问令牌无效或已过期，请重新登录并更新 Bearer JWT。",
                ),
                403 => denied(
                    "permission_denied",
                    "Sub2API 拒绝了签到请求，请确认账号权限或站点防护状态。",
                ),
                _ => unknown(),
            });
        };

        let data = json.get("data").unwrap_or(&json);
        let expected = (!self.api_user.is_empty())
            .then_some(self.api_user.as_str())
            .or(expected_user);
        if let Some(actual_user) = parse_user_id(data, &json)
            && expected.is_some_and(|id| id != actual_user)
        {
            return Err(unknown());
        }

        if let Some(code) = json_error_code(&json) {
            let upper = code.trim().to_ascii_uppercase();
            if upper == "DAILY_CHECKIN_ALREADY_DONE"
                && matches!(status.as_u16(), 200..=299 | 400 | 409)
                && data.get("checked_in").and_then(Value::as_bool) != Some(false)
                && data.get("checked_in_today").and_then(Value::as_bool) != Some(false)
            {
                let msg = json_message(&json)
                    .map(|m| sanitize_sub2api_text(m, self.token.expose()))
                    .unwrap_or_else(|| "今日已签到".to_owned());
                return Ok(super::checkin_service::CheckinSuccessOutcome {
                    status: CheckinStatus::AlreadyCheckedIn,
                    message: msg,
                    reward: None,
                });
            }
            if let Some(err) = map_error_code(&upper) {
                return Err(err);
            }
        }

        if status == StatusCode::CONFLICT {
            let msg = json_message(&json)
                .map(|m| sanitize_sub2api_text(m, self.token.expose()))
                .unwrap_or_default();
            if data.get("already_checked_in").and_then(Value::as_bool) == Some(true)
                || data.get("checked_in").and_then(Value::as_bool) == Some(true)
                || is_already_checked_in_message(&msg)
            {
                return Ok(super::checkin_service::CheckinSuccessOutcome {
                    status: CheckinStatus::AlreadyCheckedIn,
                    message: if msg.is_empty() {
                        "今日已签到".to_owned()
                    } else {
                        msg
                    },
                    reward: None,
                });
            }
            return Err(unknown());
        }

        if !status.is_success() || !envelope_is_ok(status, &json) {
            let msg = json_message(&json)
                .map(|m| sanitize_sub2api_text(m, self.token.expose()))
                .unwrap_or_default();
            if matches!(status.as_u16(), 200..=299 | 400)
                && (data.get("already_checked_in").and_then(Value::as_bool) == Some(true)
                    || is_already_checked_in_message(&msg))
            {
                return Ok(super::checkin_service::CheckinSuccessOutcome {
                    status: CheckinStatus::AlreadyCheckedIn,
                    message: if msg.is_empty() {
                        "今日已签到".to_owned()
                    } else {
                        msg
                    },
                    reward: None,
                });
            }
            return Err(self.parse_error_reply(status, &headers, &body, true));
        }

        if data.get("enabled").and_then(Value::as_bool) == Some(false)
            || data.get("checkin_enabled").and_then(Value::as_bool) == Some(false)
        {
            return Err(checkin_disabled_error());
        }
        let msg = json_message(&json)
            .map(|m| sanitize_sub2api_text(m, self.token.expose()))
            .unwrap_or_default();
        if data.get("already_checked_in").and_then(Value::as_bool) == Some(true)
            || is_already_checked_in_message(&msg)
        {
            return Ok(super::checkin_service::CheckinSuccessOutcome {
                status: CheckinStatus::AlreadyCheckedIn,
                message: if msg.is_empty() {
                    "今日已签到".to_owned()
                } else {
                    msg
                },
                reward: None,
            });
        }
        if data.get("checked_in").and_then(Value::as_bool) == Some(false)
            || data.get("checked_in_today").and_then(Value::as_bool) == Some(false)
        {
            return Err(unknown());
        }
        let has_positive_signal = json.get("success").and_then(Value::as_bool) == Some(true)
            || json.get("code").is_some()
            || data.get("checked_in").and_then(Value::as_bool) == Some(true)
            || data.get("checked_in_today").and_then(Value::as_bool) == Some(true);
        if !has_positive_signal {
            return Err(unknown());
        }

        let reward = [
            data.get("reward"),
            data.get("reward_amount"),
            data.get("amount"),
            data.get("credit"),
            data.get("bonus"),
            json.get("reward"),
            json.get("reward_amount"),
        ]
        .into_iter()
        .flatten()
        .find_map(|value| format_usd_reward(value, self.token.expose()));
        Ok(super::checkin_service::CheckinSuccessOutcome {
            status: CheckinStatus::Success,
            message: if msg.is_empty() {
                "签到成功".to_owned()
            } else {
                msg
            },
            reward,
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn resolves_all_eleven_catalog_sub2api_entries_and_path_variants() {
        let entries: Vec<_> = crate::builtin_providers::get_builtin_providers()
            .into_iter()
            .filter(|bp| bp.dialect.as_deref() == Some(crate::builtin_providers::SUB2API))
            .collect();
        assert_eq!(entries.len(), 11);

        let mut variant_pairs = std::collections::BTreeSet::new();
        for bp in entries {
            let provider = bp.to_checkin_provider();
            assert!(is_sub2api_provider(&provider), "{}", bp.id);
            let routes = resolve_routes(&provider).unwrap();
            assert_eq!(routes.status_path, DEFAULT_STATUS_PATH, "{}", bp.id);
            assert_eq!(routes.user_info_path, DEFAULT_AUTH_ME_PATH, "{}", bp.id);
            assert_eq!(routes.balance_path, DEFAULT_AUTH_ME_PATH, "{}", bp.id);
            assert_eq!(routes.checkin_status_candidates.len(), 1, "{}", bp.id);
            variant_pairs.insert((
                routes.checkin_path.unwrap(),
                routes.checkin_status_candidates[0].clone(),
            ));
        }

        assert_eq!(
            variant_pairs,
            std::collections::BTreeSet::from([
                (
                    "/api/v1/redeem/checkin".to_owned(),
                    "/api/v1/redeem/checkin/status".to_owned()
                ),
                (
                    "/api/v1/user/checkin".to_owned(),
                    "/api/v1/user/checkin/status".to_owned()
                ),
                (
                    "/api/v1/user/checkin".to_owned(),
                    "/api/v1/user/checkin".to_owned()
                ),
                ("/api/checkin".to_owned(), "/api/checkin/status".to_owned()),
                (
                    "/api/v1/check-in".to_owned(),
                    "/api/v1/check-in/status".to_owned()
                ),
            ])
        );
    }

    #[test]
    fn non_sub2api_sites_and_generic_api_checkin_do_not_misclassify() {
        for id in [
            "builtin-anyrouter",
            "builtin-wzw",
            "builtin-b4u",
            "builtin-x666",
        ] {
            let site = crate::builtin_providers::get_builtin_provider_by_id(id)
                .unwrap()
                .to_checkin_provider();
            assert!(!is_sub2api_provider(&site), "{id}");
        }
        let mut custom_cookie =
            CheckinProvider::new("Custom".into(), "https://site.invalid".into());
        custom_cookie.checkin_path = "/api/checkin".into();
        assert!(!is_sub2api_provider(&custom_cookie));

        let mut custom_sub2 = custom_cookie;
        custom_sub2.user_info_path = DEFAULT_AUTH_ME_PATH.into();
        custom_sub2.balance_path = DEFAULT_AUTH_ME_PATH.into();
        assert!(is_sub2api_provider(&custom_sub2));
    }

    #[test]
    fn rejects_unsafe_paths_and_validates_timezone_query() {
        let mut provider = CheckinProvider::new("Sub2".into(), "http://127.0.0.1:18080".into());
        provider.balance_path = DEFAULT_AUTH_ME_PATH.into();
        provider.user_info_path = DEFAULT_AUTH_ME_PATH.into();
        provider.checkin_path = PRO_CHECKIN_PATH.into();
        provider.auth_header = "Authorization".into();
        provider.auth_prefix = "Bearer".into();

        for bad in [
            "",
            "api/v1/redeem/checkin",
            "//evil.invalid/api/v1/redeem/checkin",
            "https://evil.invalid/api/v1/redeem/checkin",
            "/api/v1/../redeem/checkin",
            "/api/v1/./redeem/checkin",
            "/api/v1\\redeem/checkin",
            "/api/v1/redeem/checkin?foo=bar",
            "/api/v1/redeem/checkin#frag",
            "/api/v1/%2e%2e/checkin",
            "/api/v1/redeem/checkin\r\nX-Injected: 1",
        ] {
            assert_eq!(validate_relative_path(bad), None, "should reject {bad:?}");
            assert!(validate_same_origin_url(&provider, bad).is_err(), "{bad:?}");
        }

        let ok = build_status_url_with_timezone(
            &provider,
            "/api/v1/user/checkin",
            Some("Asia/Shanghai"),
        )
        .unwrap();
        assert_eq!(
            ok,
            "http://127.0.0.1:18080/api/v1/user/checkin?timezone=Asia%2FShanghai"
        );
        assert!(
            build_status_url_with_timezone(&provider, "/api/v1/user/checkin", Some("UTC&evil=1"),)
                .is_err()
        );
        assert!(
            build_status_url_with_timezone(&provider, "/api/v1/user/checkin", Some("../UTC"),)
                .is_err()
        );
    }

    #[test]
    fn extracts_bearer_jwt_rejects_new_api_pat_and_redacts_jwt() {
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiI0MiJ9.c2lnbmF0dXJl";
        for key in [
            "authorization",
            "Authorization",
            "access_token",
            "auth_token",
            "token",
            "jwt",
            "session",
        ] {
            let mut map = HashMap::new();
            let value = if key.eq_ignore_ascii_case("authorization") {
                format!("Bearer {jwt}")
            } else {
                jwt.to_owned()
            };
            map.insert(key.to_owned(), value);
            let creds = CookieCredentials {
                cookies: map,
                api_user: String::new(),
            };
            assert_eq!(extract_bearer_jwt(&creds).unwrap().expose(), jwt, "{key}");
        }

        let pat = format!("nap_{}", "a".repeat(43));
        let mut pat_map = HashMap::new();
        pat_map.insert("access_token".to_owned(), pat.clone());
        let pat_creds = CookieCredentials {
            cookies: pat_map,
            api_user: String::new(),
        };
        let err = extract_bearer_jwt(&pat_creds).unwrap_err();
        assert_eq!(err.error_code(), "token_invalid");
        assert!(!err.to_string().contains(&pat));

        let redacted = sanitize_sub2api_text(&format!("echoed {jwt} and header"), jwt);
        assert!(!redacted.contains(jwt));
        assert!(redacted.contains("****"));
        let auto_redacted = redact_jwt_like(&format!("token={jwt}; ok"));
        assert!(!auto_redacted.contains(jwt));
        assert!(auto_redacted.contains("token=****; ok"));
    }

    #[test]
    fn maps_all_eight_sub2api_jwt_rejection_codes() {
        let expected = [
            ("UNAUTHORIZED", "token_invalid"),
            ("INVALID_AUTH_HEADER", "token_invalid"),
            ("EMPTY_TOKEN", "token_invalid"),
            ("TOKEN_EXPIRED", "token_expired"),
            ("INVALID_TOKEN", "token_invalid"),
            ("USER_NOT_FOUND", "token_invalid"),
            ("USER_INACTIVE", "account_inactive"),
            ("TOKEN_REVOKED", "token_expired"),
        ];
        for (raw_code, mapped_code) in expected {
            let (code, message) = map_jwt_error(raw_code).unwrap();
            assert_eq!(code, mapped_code, "{raw_code}");
            assert!(message.contains("Sub2API"), "{raw_code}: {message}");
        }
        assert_eq!(map_jwt_error("OTHER"), None);
    }

    #[test]
    fn derives_candidates_for_all_custom_sub2api_paths() {
        let mut provider = CheckinProvider::new("Sub2".into(), "http://127.0.0.1:18080".into());
        provider.balance_path = DEFAULT_AUTH_ME_PATH.into();
        provider.user_info_path = DEFAULT_AUTH_ME_PATH.into();
        provider.auth_header = "Authorization".into();
        provider.auth_prefix = "Bearer".into();

        for (checkin, expected) in [
            (
                "/api/v1/redeem/checkin",
                vec!["/api/v1/redeem/checkin/status"],
            ),
            (
                "/api/v1/user/checkin",
                vec!["/api/v1/user/checkin/status", "/api/v1/user/checkin"],
            ),
            ("/api/checkin", vec!["/api/checkin/status"]),
            ("/api/v1/check-in", vec!["/api/v1/check-in/status"]),
            (
                "/api/v1/checkin",
                vec!["/api/v1/checkin/status", "/api/v1/checkin"],
            ),
            (
                "/api/v1/user/check-in",
                vec!["/api/v1/user/check-in/status", "/api/v1/user/check-in"],
            ),
        ] {
            provider.checkin_path = checkin.into();
            let routes = resolve_routes(&provider).unwrap();
            assert_eq!(routes.checkin_status_candidates, expected, "{checkin}");
        }
    }

    #[tokio::test]
    async fn rejects_oversized_sub2api_get_and_submit_responses() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let spawn_reply = |raw_response: String| async move {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let task = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut req = Vec::new();
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    req.push(stream.read_u8().await.unwrap());
                }
                let header_text = String::from_utf8_lossy(&req);
                if let Some(len) = header_text
                    .lines()
                    .find_map(|line| {
                        let (k, v) = line.split_once(':')?;
                        k.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .filter(|len| *len > 0)
                {
                    let mut body_buf = vec![0u8; len];
                    let _ = stream.read_exact(&mut body_buf).await;
                }
                let _ = stream.write_all(raw_response.as_bytes()).await;
                let _ = stream.shutdown().await;
            });
            (base, task)
        };

        let make_client = |base: String| {
            let mut provider = CheckinProvider::new("Sub2".into(), base);
            provider.balance_path = DEFAULT_AUTH_ME_PATH.into();
            provider.user_info_path = DEFAULT_AUTH_ME_PATH.into();
            provider.checkin_path = PRO_CHECKIN_PATH.into();
            provider.auth_header = "Authorization".into();
            provider.auth_prefix = "Bearer".into();
            let routes = resolve_routes(&provider).unwrap();
            let client = Client::builder().no_proxy().build().unwrap();
            Sub2ApiSession {
                client,
                provider,
                routes,
                token: Secret::new("eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig"),
                api_user: "1".into(),
                challenge_cookie: None,
            }
        };

        // 1. send_get 拦截 Content-Length 超限响应
        let oversized = "x".repeat(MAX_SUB2API_RESPONSE_BYTES + 1);
        let (base, task) = spawn_reply(format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{oversized}",
            oversized.len()
        ))
        .await;
        let client = make_client(base.clone());
        let err = client
            .send_get(&format!("{base}{DEFAULT_AUTH_ME_PATH}"), false)
            .await
            .unwrap_err();
        let _ = task.await;
        assert_eq!(err.error_code(), "api_error");

        // 2. submit 拦截分块超限响应并返回 result_unknown
        let chunk = "y".repeat(MAX_SUB2API_RESPONSE_BYTES + 16);
        let (base, task) = spawn_reply(format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{chunk}\r\n0\r\n\r\n",
            chunk.len()
        ))
        .await;
        let client = make_client(base);
        let err = client.submit(Some("1"), || Ok(())).await.unwrap_err();
        let _ = task.await;
        assert_eq!(err.error_code(), "result_unknown");
    }
}
