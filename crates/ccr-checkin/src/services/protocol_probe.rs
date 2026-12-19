//! Read-only public endpoint probing for custom check-in providers.
//!
//! 仅向公开只读接口发起无凭据 GET 请求，禁用重定向与 Cookie 容器，
//! 诚实区分自动探测结果与实测验证状态。

use super::checkin_service::{
    apply_browser_headers, is_cf_challenge, is_waf_challenge_response, is_wong_checkin_payload,
    positive_finite, redact_provider_feedback,
};
use reqwest::{Client, StatusCode, Url};
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::time::Duration;

/// Detected panel family inferred from public read-only endpoints.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectedPanel {
    /// Upstream New API v1 (`GET`/`POST /api/user/checkin`).
    NewApiV1,
    /// Legacy New API / One API (`POST /api/user/sign_in`).
    NewApiLegacy,
    /// Veloera (`GET /api/user/check_in_status`, `POST /api/user/check_in`).
    Veloera,
    /// Wong (`GET`/`POST /api/user/checkin` with `{}` payload).
    Wong,
    /// Sub2API (`/api/v1/settings/public`, `/api/v1/auth/me`).
    Sub2Api,
    /// WAF / Cloudflare verification challenge page encountered.
    Challenge,
    /// Site did not match any known panel signature.
    Unknown,
}

/// Origin of provider capability or protocol metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeSource {
    /// Declared by a built-in or community catalog entry.
    CatalogDeclared,
    /// Inferred automatically from unauthenticated public GET endpoints.
    AutoProbed,
    /// Confirmed by an authenticated account operation.
    Verified,
}

/// Confidence level assigned to an automatic probe classification.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeConfidence {
    /// Explicit protocol markers matched.
    High,
    /// Probable match from partial route or brand evidence.
    Medium,
    /// Weak fallback hint requiring user review.
    Low,
    /// No reliable protocol signal was observed.
    None,
}

/// Structured failure classification for unsuccessful or partial probes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeFailure {
    /// Target URL was empty, malformed, or contained disallowed components.
    InvalidUrl,
    /// Plain HTTP URL was rejected because HTTPS is required.
    InsecureScheme,
    /// Redirect response was blocked without following `Location`.
    RedirectBlocked,
    /// Target host could not be reached or timed out.
    Unreachable,
    /// Target responded with a WAF or Cloudflare challenge page.
    ChallengeDetected,
    /// Public status endpoint returned malformed JSON.
    InvalidJson,
    /// Target responded without matching a known panel dialect.
    Unrecognized,
}

/// Options governing a read-only protocol probe.
#[derive(Clone, Debug)]
pub struct ProtocolProbeOptions {
    /// Permit plain HTTP only for loopback hosts (`localhost` / loopback IP).
    pub allow_loopback_http: bool,
    /// Per-request timeout.
    pub timeout: Duration,
}

impl Default for ProtocolProbeOptions {
    fn default() -> Self {
        Self {
            allow_loopback_http: false,
            timeout: Duration::from_secs(10),
        }
    }
}

/// Result returned by a read-only protocol probe.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProtocolProbeReport {
    /// Normalized target base URL (origin + optional deployment path).
    pub target_origin: String,
    /// Detected panel family.
    pub panel: DetectedPanel,
    /// Catalog dialect identifier (`newapi_v1`, `newapi_legacy`, `veloera`, `wong`, `sub2api`).
    pub dialect: Option<String>,
    /// Suggested browser login path when known and safe.
    pub login_path: Option<String>,
    /// Public status endpoint observed.
    pub status_path: Option<String>,
    /// Suggested check-in POST path when check-in is supported and enabled.
    pub checkin_path: Option<String>,
    /// Suggested check-in status GET path when applicable.
    pub checkin_status_path: Option<String>,
    /// Suggested balance query path.
    pub balance_path: Option<String>,
    /// Suggested user info query path.
    pub user_info_path: Option<String>,
    /// Suggested user identifier header override (e.g. `Veloera-User`).
    pub auth_header: Option<String>,
    /// Whether check-in is reported as supported/enabled (`None` if unknown).
    pub supports_checkin: Option<bool>,
    /// Positive finite `quota_per_unit` conversion factor when published.
    pub quota_per_unit: Option<f64>,
    /// Classification confidence.
    pub confidence: ProbeConfidence,
    /// Provenance (always [`ProbeSource::AutoProbed`] for live probes).
    pub source: ProbeSource,
    /// Failure classification when identification could not complete cleanly.
    pub failure: Option<ProbeFailure>,
    /// Sanitized human-readable summary or failure reason.
    pub reason: Option<String>,
}

impl ProtocolProbeReport {
    fn failed(target_origin: String, failure: ProbeFailure, reason: impl Into<String>) -> Self {
        let panel = if failure == ProbeFailure::ChallengeDetected {
            DetectedPanel::Challenge
        } else {
            DetectedPanel::Unknown
        };
        Self {
            target_origin,
            panel,
            dialect: None,
            login_path: None,
            status_path: None,
            checkin_path: None,
            checkin_status_path: None,
            balance_path: None,
            user_info_path: None,
            auth_header: None,
            supports_checkin: None,
            quota_per_unit: None,
            confidence: ProbeConfidence::None,
            source: ProbeSource::AutoProbed,
            failure: Some(failure),
            reason: Some(sanitize_reason(&reason.into())),
        }
    }
}

fn sanitize_reason(raw: &str) -> String {
    let redacted = redact_provider_feedback(raw);
    let trimmed = redacted.trim();
    if trimmed.chars().count() > 240 {
        let mut short: String = trimmed.chars().take(240).collect();
        short.push('…');
        short
    } else {
        trimmed.to_owned()
    }
}

const MAX_PROBE_RESPONSE_BYTES: usize = 64 * 1024;

fn is_loopback_host(host: &str) -> bool {
    let normalized = host.trim_matches(['[', ']']);
    normalized.eq_ignore_ascii_case("localhost")
        || normalized
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn should_bypass_proxy(target: &str, allow_loopback_http: bool) -> bool {
    allow_loopback_http
        && Url::parse(target)
            .ok()
            .and_then(|url| url.host_str().map(is_loopback_host))
            .unwrap_or(false)
}

/// Validate and normalize a target base URL for unauthenticated probing.
pub fn validate_probe_url(
    raw: &str,
    allow_loopback_http: bool,
) -> Result<String, (ProbeFailure, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err((ProbeFailure::InvalidUrl, "站址为空，无法探测协议".into()));
    }
    let Some((_, authority)) = trimmed.split_once("://") else {
        return Err((
            ProbeFailure::InvalidUrl,
            "站址格式无效，请填写完整 URL（如 https://example.com）".into(),
        ));
    };
    if authority.starts_with('/')
        || authority.split('/').next().is_some_and(|h| h.contains('@'))
        || trimmed.contains(['\\', '?', '#'])
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
        || crate::access::contains_token(trimmed)
    {
        return Err((
            ProbeFailure::InvalidUrl,
            "站址包含不支持的组件（用户信息、查询参数、片段或凭据）".into(),
        ));
    }
    let url = Url::parse(trimmed).map_err(|_| {
        (
            ProbeFailure::InvalidUrl,
            "站址格式无效，请检查协议与域名".into(),
        )
    })?;
    let host = url
        .host_str()
        .map(|h| h.trim_matches(['[', ']']))
        .filter(|h| !h.is_empty())
        .ok_or_else(|| (ProbeFailure::InvalidUrl, "站址缺少有效主机名".into()))?;
    let is_loopback = is_loopback_host(host);
    match url.scheme() {
        "https" => {}
        "http" if allow_loopback_http && is_loopback => {}
        "http" => {
            return Err((
                ProbeFailure::InsecureScheme,
                "协议探测默认仅允许 HTTPS 站址".into(),
            ));
        }
        _ => {
            return Err((ProbeFailure::InvalidUrl, "仅支持 HTTPS 站址协议".into()));
        }
    }
    let mut normalized = url.origin().ascii_serialization();
    let path = url.path().trim_end_matches('/');
    if !path.is_empty() && path != "/" {
        normalized.push_str(path);
    }
    Ok(normalized)
}

/// Probe a site using default options (HTTPS only, no credentials, no redirects).
pub async fn probe_site_protocol(base_url: &str) -> ProtocolProbeReport {
    probe_site_protocol_with_options(base_url, &ProtocolProbeOptions::default()).await
}

/// Probe a site with explicit options using a dedicated cookie-free, redirect-disabled client.
pub async fn probe_site_protocol_with_options(
    base_url: &str,
    options: &ProtocolProbeOptions,
) -> ProtocolProbeReport {
    let target = match validate_probe_url(base_url, options.allow_loopback_http) {
        Ok(url) => url,
        Err((failure, reason)) => {
            return ProtocolProbeReport::failed(String::new(), failure, reason);
        }
    };
    let mut builder = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .cookie_store(false)
        .timeout(options.timeout);
    if should_bypass_proxy(&target, options.allow_loopback_http) {
        builder = builder.no_proxy();
    }
    let Ok(client) = builder.build() else {
        return ProtocolProbeReport::failed(
            target,
            ProbeFailure::Unreachable,
            "无法创建只读探测客户端",
        );
    };
    probe_site_protocol_with_client(&target, &client, options).await
}

fn is_safe_relative_path(path: &str) -> bool {
    !path.is_empty()
        && path.starts_with('/')
        && !path.starts_with("//")
        && !path.contains(['\\', '?', '#', '%'])
        && !path.chars().any(|c| c.is_whitespace() || c.is_control())
        && !path.split('/').any(|seg| matches!(seg, "." | ".."))
        && !crate::access::contains_token(path)
}

fn safe_path_field(value: &serde_json::Value) -> Option<String> {
    let raw = value.as_str()?.trim();
    is_safe_relative_path(raw).then(|| raw.to_owned())
}

fn contains_brand_token(text: &str, brand: &str) -> bool {
    text.to_ascii_lowercase()
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .any(|token| token == brand)
}

enum FetchOutcome {
    Reply { status: StatusCode, body: String },
    Stop(Box<ProtocolProbeReport>),
}

async fn get_public_endpoint(
    client: &Client,
    target: &str,
    path: &str,
    options: &ProtocolProbeOptions,
) -> FetchOutcome {
    let url = format!("{}{path}", target.trim_end_matches('/'));
    let request = match apply_browser_headers(client.get(&url), target.trim_end_matches('/'))
        .header("X-Requested-With", "XMLHttpRequest")
        .timeout(options.timeout)
        .build()
    {
        Ok(req) => req,
        Err(_) => {
            return FetchOutcome::Stop(Box::new(ProtocolProbeReport::failed(
                target.to_owned(),
                ProbeFailure::InvalidUrl,
                "无法构造只读探测请求",
            )));
        }
    };
    let response = match client.execute(request).await {
        Ok(resp) => resp,
        Err(err) => {
            let reason = if err.is_timeout() {
                "站点探测超时，请检查网络或稍后重试"
            } else {
                "站点不可达，请检查站址与网络连通性"
            };
            return FetchOutcome::Stop(Box::new(ProtocolProbeReport::failed(
                target.to_owned(),
                ProbeFailure::Unreachable,
                reason,
            )));
        }
    };
    let status = response.status();
    let headers = response.headers().clone();
    if status.is_redirection() {
        let base_origin = Url::parse(target).ok().map(|u| u.origin());
        let cross_origin = headers
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|loc| Url::parse(target).ok().and_then(|base| base.join(loc).ok()))
            .zip(base_origin)
            .is_some_and(|(next, base)| next.origin() != base);
        let msg = if cross_origin {
            "已拦截跨域重定向，未转发任何请求头"
        } else {
            "已拦截重定向响应，请填写最终站址"
        };
        return FetchOutcome::Stop(Box::new(ProtocolProbeReport::failed(
            target.to_owned(),
            ProbeFailure::RedirectBlocked,
            msg,
        )));
    }
    let mut response = response;
    if response
        .content_length()
        .is_some_and(|len| len > MAX_PROBE_RESPONSE_BYTES as u64)
    {
        return FetchOutcome::Stop(Box::new(ProtocolProbeReport::failed(
            target.to_owned(),
            ProbeFailure::InvalidJson,
            "公开状态响应体超出大小上限",
        )));
    }
    let mut bytes = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if bytes.len().saturating_add(chunk.len()) > MAX_PROBE_RESPONSE_BYTES {
                    return FetchOutcome::Stop(Box::new(ProtocolProbeReport::failed(
                        target.to_owned(),
                        ProbeFailure::InvalidJson,
                        "公开状态响应体超出大小上限",
                    )));
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(_) => {
                return FetchOutcome::Stop(Box::new(ProtocolProbeReport::failed(
                    target.to_owned(),
                    ProbeFailure::Unreachable,
                    "读取公开状态响应中断",
                )));
            }
        }
    }
    let body = String::from_utf8_lossy(&bytes).into_owned();
    if is_waf_challenge_response(status, &headers, &body) {
        return FetchOutcome::Stop(Box::new(ProtocolProbeReport::failed(
            target.to_owned(),
            ProbeFailure::ChallengeDetected,
            "检测到 WAF 挑战页面，请手动配置或在浏览器核实站点",
        )));
    }
    if is_cf_challenge(status, &body) {
        return FetchOutcome::Stop(Box::new(ProtocolProbeReport::failed(
            target.to_owned(),
            ProbeFailure::ChallengeDetected,
            "检测到 Cloudflare 挑战页面，请手动配置或在浏览器核实站点",
        )));
    }
    FetchOutcome::Reply { status, body }
}

fn is_sub2api_public_settings(json: &serde_json::Value) -> bool {
    let data = json.get("data").unwrap_or(json);
    let Some(obj) = data.as_object() else {
        return false;
    };
    let has_marker = [
        "site_name",
        "site_subtitle",
        "registration_enabled",
        "turnstile_enabled",
        "default_currency",
        "contact_info",
        "api_base_url",
        "linuxdo_oauth_enabled",
        "oidc_oauth_enabled",
        "balance_low_notify_enabled",
        "checkin_enabled",
    ]
    .iter()
    .any(|k| obj.contains_key(*k));
    if !has_marker {
        return false;
    }
    json.get("code").is_none_or(|c| c.as_i64() == Some(0))
        && json
            .get("success")
            .is_none_or(|s| s.as_bool() == Some(true))
}

fn is_sub2api_unauthorized(status: StatusCode, json: &serde_json::Value) -> bool {
    if status != StatusCode::UNAUTHORIZED || json.get("success") == Some(&serde_json::json!(false))
    {
        return false;
    }
    let code_401 = json.get("code").and_then(serde_json::Value::as_i64) == Some(401);
    let code_str = json
        .get("code")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|code| {
            matches!(
                code.trim().to_ascii_uppercase().as_str(),
                "UNAUTHORIZED"
                    | "INVALID_AUTH_HEADER"
                    | "EMPTY_TOKEN"
                    | "TOKEN_EXPIRED"
                    | "INVALID_TOKEN"
                    | "TOKEN_REVOKED"
            )
        });
    let text = json
        .get("message")
        .or_else(|| json.get("detail"))
        .or_else(|| json.get("error"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    code_401 || code_str || text.contains("unauthorized") || text.contains("missing authorization")
}

fn sub2api_report(
    target: String,
    confidence: ProbeConfidence,
    settings: Option<&serde_json::Value>,
) -> ProtocolProbeReport {
    let data = settings.map(|json| json.get("data").unwrap_or(json));
    let checkin_enabled = data
        .and_then(|d| d.get("checkin_enabled"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let checkin_path = checkin_enabled
        .then(|| data.and_then(|d| safe_path_field(&d["checkin_path"])))
        .flatten();
    let checkin_status_path = checkin_enabled
        .then(|| data.and_then(|d| safe_path_field(&d["checkin_status_path"])))
        .flatten();
    let reason = if checkin_enabled {
        "识别为 Sub2API 站点（需 Bearer JWT 访问令牌，已开启签到）"
    } else {
        "识别为 Sub2API 站点（需 Bearer JWT 访问令牌，无公开签到声明）"
    };
    ProtocolProbeReport {
        target_origin: target,
        panel: DetectedPanel::Sub2Api,
        dialect: Some(crate::builtin_providers::SUB2API.to_owned()),
        login_path: Some("/login".to_owned()),
        status_path: Some("/api/v1/settings/public".to_owned()),
        checkin_path,
        checkin_status_path,
        balance_path: Some("/api/v1/auth/me".to_owned()),
        user_info_path: Some("/api/v1/auth/me".to_owned()),
        auth_header: None,
        supports_checkin: Some(checkin_enabled),
        quota_per_unit: None,
        confidence,
        source: ProbeSource::AutoProbed,
        failure: None,
        reason: Some(reason.into()),
    }
}

/// Probe a site using a caller-supplied HTTP client (callers must keep redirects disabled).
pub async fn probe_site_protocol_with_client(
    base_url: &str,
    client: &Client,
    options: &ProtocolProbeOptions,
) -> ProtocolProbeReport {
    let target = match validate_probe_url(base_url, options.allow_loopback_http) {
        Ok(url) => url,
        Err((failure, reason)) => {
            return ProtocolProbeReport::failed(String::new(), failure, reason);
        }
    };
    let mut saw_invalid_json = false;

    // 1. 公开 /api/status：覆盖 Veloera / Wong / New API v1 / New API 兼容版
    match get_public_endpoint(client, &target, "/api/status", options).await {
        FetchOutcome::Stop(report) => return *report,
        FetchOutcome::Reply { status, body, .. } if status.is_success() => {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&body) {
                if let Some(report) = classify_new_api_status(client, &target, &json, options).await
                {
                    return report;
                }
            } else {
                saw_invalid_json = true;
            }
        }
        FetchOutcome::Reply { .. } => {}
    }

    // 2. 公开 /api/v1/settings/public：Sub2API 公开设置
    match get_public_endpoint(client, &target, "/api/v1/settings/public", options).await {
        FetchOutcome::Stop(report) => return *report,
        FetchOutcome::Reply { status, body, .. } if status.is_success() => {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&body) {
                if is_sub2api_public_settings(&json) {
                    return sub2api_report(target, ProbeConfidence::High, Some(&json));
                }
            } else {
                saw_invalid_json = true;
            }
        }
        FetchOutcome::Reply { .. } => {}
    }

    // 3. 无凭据 /api/v1/auth/me：仅用于识别 Sub2API 的 401 JSON 特征
    match get_public_endpoint(client, &target, "/api/v1/auth/me", options).await {
        FetchOutcome::Stop(report) => return *report,
        FetchOutcome::Reply { status, body, .. } => {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&body)
                && is_sub2api_unauthorized(status, &json)
            {
                return sub2api_report(target, ProbeConfidence::Medium, None);
            }
        }
    }

    if saw_invalid_json {
        ProtocolProbeReport::failed(
            target,
            ProbeFailure::InvalidJson,
            "公开状态接口返回非 JSON 或损坏内容",
        )
    } else {
        ProtocolProbeReport::failed(
            target,
            ProbeFailure::Unrecognized,
            "未识别出已知面板协议，请手动选择模板或填写路径",
        )
    }
}

async fn classify_new_api_status(
    client: &Client,
    target: &str,
    json: &serde_json::Value,
    options: &ProtocolProbeOptions,
) -> Option<ProtocolProbeReport> {
    let data = json.get("data").unwrap_or(json);
    if !data.is_object() {
        return None;
    }
    let quota_per_unit = positive_finite(&data["quota_per_unit"])
        .or_else(|| positive_finite(&json["quota_per_unit"]));
    let login_path = safe_path_field(&data["login_path"]).or_else(|| Some("/login".to_owned()));
    let system_name = data["system_name"].as_str().unwrap_or_default();
    let version = data["version"].as_str().unwrap_or_default();
    let footer_html = data["footer_html"].as_str().unwrap_or_default();
    let declared_dialect = data["dialect"]
        .as_str()
        .or_else(|| data["checkin_dialect"].as_str())
        .or_else(|| data["panel_type"].as_str())
        .map(str::to_ascii_lowercase);

    // Veloera：公开状态字段为 check_in_enabled（下划线）
    let veloera_toggle = data["check_in_enabled"]
        .as_bool()
        .or_else(|| json["check_in_enabled"].as_bool());
    if veloera_toggle.is_some()
        || declared_dialect.as_deref() == Some("veloera")
        || contains_brand_token(system_name, "veloera")
        || contains_brand_token(version, "veloera")
    {
        let confidence =
            if veloera_toggle.is_some() || declared_dialect.as_deref() == Some("veloera") {
                ProbeConfidence::High
            } else {
                ProbeConfidence::Medium
            };
        let checkin_path = (veloera_toggle != Some(false)).then(|| "/api/user/check_in".to_owned());
        return Some(ProtocolProbeReport {
            target_origin: target.to_owned(),
            panel: DetectedPanel::Veloera,
            dialect: Some(crate::builtin_providers::VELOERA.to_owned()),
            login_path,
            status_path: Some("/api/status".to_owned()),
            checkin_path,
            checkin_status_path: Some("/api/user/check_in_status".to_owned()),
            balance_path: Some("/api/user/self".to_owned()),
            user_info_path: Some("/api/user/self".to_owned()),
            auth_header: Some("Veloera-User".to_owned()),
            supports_checkin: veloera_toggle.or(Some(true)),
            quota_per_unit,
            confidence,
            source: ProbeSource::AutoProbed,
            failure: None,
            reason: Some(if veloera_toggle == Some(false) {
                "识别为 Veloera（公开状态显示签到未开启）".into()
            } else {
                "识别为 Veloera 协议方言".into()
            }),
        });
    }

    // Wong：显式方言标识或品牌标记
    let checkin_toggle = data["checkin_enabled"]
        .as_bool()
        .or_else(|| json["checkin_enabled"].as_bool());
    if declared_dialect.as_deref() == Some("wong")
        || contains_brand_token(system_name, "wong")
        || contains_brand_token(footer_html, "wong")
    {
        let confidence = if declared_dialect.as_deref() == Some("wong") {
            ProbeConfidence::High
        } else {
            ProbeConfidence::Medium
        };
        let checkin_path = (checkin_toggle != Some(false)).then(|| "/api/user/checkin".to_owned());
        return Some(ProtocolProbeReport {
            target_origin: target.to_owned(),
            panel: DetectedPanel::Wong,
            dialect: Some(crate::builtin_providers::WONG.to_owned()),
            login_path,
            status_path: Some("/api/status".to_owned()),
            checkin_path,
            checkin_status_path: Some("/api/user/checkin".to_owned()),
            balance_path: Some("/api/user/self".to_owned()),
            user_info_path: Some("/api/user/self".to_owned()),
            auth_header: None,
            supports_checkin: checkin_toggle.or(Some(true)),
            quota_per_unit,
            confidence,
            source: ProbeSource::AutoProbed,
            failure: None,
            reason: Some(if checkin_toggle == Some(false) {
                "识别为 Wong（公开状态显示签到未开启）".into()
            } else {
                "识别为 Wong 协议方言".into()
            }),
        });
    }

    // 确认具备 New API 家族公开特征后再只读探测 /api/user/checkin 区分 v1 / Wong / Legacy
    let looks_like_new_api = checkin_toggle.is_some()
        || quota_per_unit.is_some()
        || data.get("system_name").is_some()
        || data.get("api_info").is_some()
        || data.get("version").is_some()
        || json.get("success").and_then(serde_json::Value::as_bool) == Some(true);
    if !looks_like_new_api {
        return None;
    }

    let declared_v1 = declared_dialect.as_deref() == Some("newapi_v1")
        || data["api_version"]
            .as_str()
            .is_some_and(|v| v.eq_ignore_ascii_case("v1"))
        || safe_path_field(&data["checkin_path"]).as_deref() == Some("/api/user/checkin");
    if declared_v1 {
        let checkin_path = (checkin_toggle != Some(false)).then(|| "/api/user/checkin".to_owned());
        return Some(ProtocolProbeReport {
            target_origin: target.to_owned(),
            panel: DetectedPanel::NewApiV1,
            dialect: Some(crate::builtin_providers::NEW_API_V1.to_owned()),
            login_path,
            status_path: Some("/api/status".to_owned()),
            checkin_path,
            checkin_status_path: Some("/api/user/checkin".to_owned()),
            balance_path: Some("/api/user/self".to_owned()),
            user_info_path: Some("/api/user/self".to_owned()),
            auth_header: None,
            supports_checkin: checkin_toggle.or(Some(true)),
            quota_per_unit,
            confidence: ProbeConfidence::High,
            source: ProbeSource::AutoProbed,
            failure: None,
            reason: Some("识别为 New API v1 协议方言".into()),
        });
    }

    let (panel, dialect, checkin_path, checkin_status_path, confidence, reason) =
        match get_public_endpoint(client, target, "/api/user/checkin", options).await {
            FetchOutcome::Stop(report) => return Some(*report),
            FetchOutcome::Reply { status, body, .. } if status.is_success() => {
                if let Ok(body_json) = serde_json::from_str::<serde_json::Value>(&body) {
                    if body_json["data"]["stats"].is_object() {
                        (
                            DetectedPanel::NewApiV1,
                            crate::builtin_providers::NEW_API_V1,
                            (checkin_toggle != Some(false)).then(|| "/api/user/checkin".to_owned()),
                            Some("/api/user/checkin".to_owned()),
                            ProbeConfidence::High,
                            "识别为 New API v1 协议方言",
                        )
                    } else if is_wong_checkin_payload(&body_json) {
                        (
                            DetectedPanel::Wong,
                            crate::builtin_providers::WONG,
                            (checkin_toggle != Some(false)).then(|| "/api/user/checkin".to_owned()),
                            Some("/api/user/checkin".to_owned()),
                            ProbeConfidence::High,
                            "识别为 Wong 协议方言",
                        )
                    } else {
                        (
                            DetectedPanel::NewApiLegacy,
                            crate::builtin_providers::NEW_API_LEGACY,
                            (checkin_toggle != Some(false)).then(|| "/api/user/sign_in".to_owned()),
                            None,
                            ProbeConfidence::Low,
                            "公开状态匹配 New API，签到路由需登录核实",
                        )
                    }
                } else {
                    (
                        DetectedPanel::NewApiLegacy,
                        crate::builtin_providers::NEW_API_LEGACY,
                        (checkin_toggle != Some(false)).then(|| "/api/user/sign_in".to_owned()),
                        None,
                        ProbeConfidence::Low,
                        "公开状态匹配 New API，签到路由返回非 JSON",
                    )
                }
            }
            FetchOutcome::Reply { status, .. } if status == StatusCode::UNAUTHORIZED => (
                DetectedPanel::NewApiV1,
                crate::builtin_providers::NEW_API_V1,
                (checkin_toggle != Some(false)).then(|| "/api/user/checkin".to_owned()),
                Some("/api/user/checkin".to_owned()),
                ProbeConfidence::Medium,
                "检测到 /api/user/checkin 需鉴权路由（推断为 New API v1）",
            ),
            FetchOutcome::Reply {
                status: StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED,
                ..
            } => (
                DetectedPanel::NewApiLegacy,
                crate::builtin_providers::NEW_API_LEGACY,
                (checkin_toggle != Some(false)).then(|| "/api/user/sign_in".to_owned()),
                None,
                ProbeConfidence::Medium,
                "未发现 v1 签到路由，推断为 New API 兼容版",
            ),
            FetchOutcome::Reply { .. } => (
                DetectedPanel::NewApiLegacy,
                crate::builtin_providers::NEW_API_LEGACY,
                (checkin_toggle != Some(false)).then(|| "/api/user/sign_in".to_owned()),
                None,
                ProbeConfidence::Low,
                "公开状态匹配 New API，建议核对签到路径",
            ),
        };

    Some(ProtocolProbeReport {
        target_origin: target.to_owned(),
        panel,
        dialect: Some(dialect.to_owned()),
        login_path,
        status_path: Some("/api/status".to_owned()),
        checkin_path,
        checkin_status_path,
        balance_path: Some("/api/user/self".to_owned()),
        user_info_path: Some("/api/user/self".to_owned()),
        auth_header: None,
        supports_checkin: checkin_toggle,
        quota_per_unit,
        confidence,
        source: ProbeSource::AutoProbed,
        failure: None,
        reason: Some(reason.into()),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    struct StubServer {
        listener: TcpListener,
        base_url: String,
    }

    impl StubServer {
        async fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base_url = format!("http://{}", listener.local_addr().unwrap());
            Self { listener, base_url }
        }

        async fn serve_map(
            self,
            routes: Vec<(&'static str, &'static str, &'static str, &'static str)>,
        ) {
            loop {
                let Ok((mut stream, _)) = self.listener.accept().await else {
                    break;
                };
                let mut raw = Vec::new();
                while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
                    if let Ok(byte) = stream.read_u8().await {
                        raw.push(byte);
                    } else {
                        return;
                    }
                }
                let req = String::from_utf8_lossy(&raw);
                let first = req.lines().next().unwrap_or_default();
                // 守卫：所有探测请求必须是无凭据只读 GET
                assert!(first.starts_with("GET "), "unexpected method: {first}");
                let lower = req.to_ascii_lowercase();
                for forbidden in [
                    "\r\ncookie:",
                    "\r\nauthorization:",
                    "\r\nnew-api-user:",
                    "\r\nveloera-user:",
                ] {
                    assert!(
                        !lower.contains(forbidden),
                        "forbidden header leaked: {forbidden}\n{req}"
                    );
                }
                let path = first.split_whitespace().nth(1).unwrap_or("/");
                let (_, status, content_type, body) = routes
                    .iter()
                    .find(|(p, _, _, _)| *p == path)
                    .copied()
                    .unwrap_or((
                        path,
                        "404 Not Found",
                        "application/json",
                        r#"{"error":"not found"}"#,
                    ));
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes()).await;
            }
        }
    }

    fn loopback_opts() -> ProtocolProbeOptions {
        ProtocolProbeOptions {
            allow_loopback_http: true,
            timeout: Duration::from_secs(3),
        }
    }

    #[tokio::test]
    async fn enforces_https_only_by_default_and_blocks_insecure_remote_http() {
        let report = probe_site_protocol("http://127.0.0.1:9").await;
        assert_eq!(report.failure, Some(ProbeFailure::InsecureScheme));
        assert_eq!(report.source, ProbeSource::AutoProbed);

        let remote =
            probe_site_protocol_with_options("http://example.invalid", &loopback_opts()).await;
        assert_eq!(remote.failure, Some(ProbeFailure::InsecureScheme));

        let with_query = probe_site_protocol("https://example.invalid/?token=secret").await;
        assert_eq!(with_query.failure, Some(ProbeFailure::InvalidUrl));
    }

    #[tokio::test]
    async fn detects_new_api_v1_and_legacy_without_credentials() {
        let v1 = StubServer::start().await;
        let url = v1.base_url.clone();
        let server = tokio::spawn(v1.serve_map(vec![
            (
                "/api/status",
                "200 OK",
                "application/json",
                r#"{"success":true,"data":{"checkin_enabled":true,"quota_per_unit":500000}}"#,
            ),
            (
                "/api/user/checkin",
                "401 Unauthorized",
                "application/json",
                r#"{"success":false,"message":"Unauthorized"}"#,
            ),
        ]));
        let report = probe_site_protocol_with_options(&url, &loopback_opts()).await;
        server.abort();
        assert_eq!(report.panel, DetectedPanel::NewApiV1);
        assert_eq!(report.dialect.as_deref(), Some("newapi_v1"));
        assert_eq!(report.checkin_path.as_deref(), Some("/api/user/checkin"));
        assert_eq!(report.supports_checkin, Some(true));
        assert_eq!(report.quota_per_unit, Some(500_000.0));
        assert_eq!(report.source, ProbeSource::AutoProbed);

        let legacy = StubServer::start().await;
        let url = legacy.base_url.clone();
        let server = tokio::spawn(legacy.serve_map(vec![
            (
                "/api/status",
                "200 OK",
                "application/json",
                r#"{"success":true,"data":{"checkin_enabled":true,"quota_per_unit":1000000}}"#,
            ),
            (
                "/api/user/checkin",
                "404 Not Found",
                "application/json",
                r#"{"message":"Invalid URL"}"#,
            ),
        ]));
        let report = probe_site_protocol_with_options(&url, &loopback_opts()).await;
        server.abort();
        assert_eq!(report.panel, DetectedPanel::NewApiLegacy);
        assert_eq!(report.dialect.as_deref(), Some("newapi_legacy"));
        assert_eq!(report.checkin_path.as_deref(), Some("/api/user/sign_in"));
        assert_eq!(report.quota_per_unit, Some(1_000_000.0));
    }

    #[tokio::test]
    async fn detects_veloera_wong_and_sub2api() {
        let veloera = StubServer::start().await;
        let url = veloera.base_url.clone();
        let server = tokio::spawn(veloera.serve_map(vec![(
            "/api/status",
            "200 OK",
            "application/json",
            r#"{"success":true,"data":{"check_in_enabled":true,"quota_per_unit":500000}}"#,
        )]));
        let report = probe_site_protocol_with_options(&url, &loopback_opts()).await;
        server.abort();
        assert_eq!(report.panel, DetectedPanel::Veloera);
        assert_eq!(report.dialect.as_deref(), Some("veloera"));
        assert_eq!(report.checkin_path.as_deref(), Some("/api/user/check_in"));
        assert_eq!(
            report.checkin_status_path.as_deref(),
            Some("/api/user/check_in_status")
        );
        assert_eq!(report.auth_header.as_deref(), Some("Veloera-User"));
        assert_eq!(report.supports_checkin, Some(true));

        let veloera_off = StubServer::start().await;
        let url = veloera_off.base_url.clone();
        let server = tokio::spawn(veloera_off.serve_map(vec![(
            "/api/status",
            "200 OK",
            "application/json",
            r#"{"success":true,"data":{"check_in_enabled":false,"quota_per_unit":500000}}"#,
        )]));
        let report = probe_site_protocol_with_options(&url, &loopback_opts()).await;
        server.abort();
        assert_eq!(report.panel, DetectedPanel::Veloera);
        assert_eq!(report.supports_checkin, Some(false));
        assert_eq!(report.checkin_path, None);

        let wong = StubServer::start().await;
        let url = wong.base_url.clone();
        let server = tokio::spawn(wong.serve_map(vec![(
            "/api/status",
            "200 OK",
            "application/json",
            r#"{"success":true,"data":{"checkin_enabled":true,"system_name":"Wong Public API","quota_per_unit":500000}}"#,
        )]));
        let report = probe_site_protocol_with_options(&url, &loopback_opts()).await;
        server.abort();
        assert_eq!(report.panel, DetectedPanel::Wong);
        assert_eq!(report.dialect.as_deref(), Some("wong"));
        assert_eq!(report.checkin_path.as_deref(), Some("/api/user/checkin"));
        assert_eq!(report.supports_checkin, Some(true));

        let sub2 = StubServer::start().await;
        let url = sub2.base_url.clone();
        let server = tokio::spawn(sub2.serve_map(vec![(
            "/api/v1/settings/public",
            "200 OK",
            "application/json",
            r#"{"code":0,"data":{"site_name":"Demo Sub2","registration_enabled":true}}"#,
        )]));
        let report = probe_site_protocol_with_options(&url, &loopback_opts()).await;
        server.abort();
        assert_eq!(report.panel, DetectedPanel::Sub2Api);
        assert_eq!(report.dialect.as_deref(), Some("sub2api"));
        assert_eq!(report.supports_checkin, Some(false));
        assert_eq!(report.checkin_path, None);
        assert_eq!(report.balance_path.as_deref(), Some("/api/v1/auth/me"));

        // 无公开 settings，但 /api/v1/auth/me 返回 401 Sub2API JSON
        let sub2_401 = StubServer::start().await;
        let url = sub2_401.base_url.clone();
        let server = tokio::spawn(sub2_401.serve_map(vec![(
            "/api/v1/auth/me",
            "401 Unauthorized",
            "application/json",
            r#"{"code":401,"message":"UNAUTHORIZED"}"#,
        )]));
        let report = probe_site_protocol_with_options(&url, &loopback_opts()).await;
        server.abort();
        assert_eq!(report.panel, DetectedPanel::Sub2Api);
        assert_eq!(report.confidence, ProbeConfidence::Medium);
    }

    #[tokio::test]
    async fn sub2api_unauthorized_string_code_distinguishes_from_new_api_and_reads_checkin_flag() {
        // 标准 Sub2API 401 字符串错误码（message 不含 unauthorized）
        let sub2_code = StubServer::start().await;
        let url = sub2_code.base_url.clone();
        let server = tokio::spawn(sub2_code.serve_map(vec![(
            "/api/v1/auth/me",
            "401 Unauthorized",
            "application/json",
            r#"{"code":"UNAUTHORIZED","message":"Authentication required"}"#,
        )]));
        let report = probe_site_protocol_with_options(&url, &loopback_opts()).await;
        server.abort();
        assert_eq!(report.panel, DetectedPanel::Sub2Api);
        assert_eq!(report.dialect.as_deref(), Some("sub2api"));
        assert_eq!(report.confidence, ProbeConfidence::Medium);

        // New API / Veloera 风格 401（success: false）绝不能误判为 Sub2API
        let newapi_401 = StubServer::start().await;
        let url = newapi_401.base_url.clone();
        let server = tokio::spawn(newapi_401.serve_map(vec![(
            "/api/v1/auth/me",
            "401 Unauthorized",
            "application/json",
            r#"{"success":false,"message":"Unauthorized"}"#,
        )]));
        let report = probe_site_protocol_with_options(&url, &loopback_opts()).await;
        server.abort();
        assert_eq!(report.panel, DetectedPanel::Unknown);
        assert_eq!(report.dialect, None);

        // 公开设置显式声明 checkin_enabled: true 时回报支持签到
        let sub2_checkin = StubServer::start().await;
        let url = sub2_checkin.base_url.clone();
        let server = tokio::spawn(sub2_checkin.serve_map(vec![(
            "/api/v1/settings/public",
            "200 OK",
            "application/json",
            r#"{"code":0,"data":{"site_name":"Demo Sub2 Pro","checkin_enabled":true,"checkin_path":"/api/v1/redeem/checkin"}}"#,
        )]));
        let report = probe_site_protocol_with_options(&url, &loopback_opts()).await;
        server.abort();
        assert_eq!(report.panel, DetectedPanel::Sub2Api);
        assert_eq!(report.dialect.as_deref(), Some("sub2api"));
        assert_eq!(report.supports_checkin, Some(true));
        assert_eq!(
            report.checkin_path.as_deref(),
            Some("/api/v1/redeem/checkin")
        );
    }

    #[tokio::test]
    async fn handles_challenge_invalid_json_unreachable_and_blocks_cross_origin_redirect() {
        let cf = StubServer::start().await;
        let url = cf.base_url.clone();
        let server = tokio::spawn(cf.serve_map(vec![(
            "/api/status",
            "403 Forbidden",
            "text/html",
            "<!DOCTYPE html><html><title>Just a moment...</title>cloudflare</html>",
        )]));
        let report = probe_site_protocol_with_options(&url, &loopback_opts()).await;
        server.abort();
        assert_eq!(report.panel, DetectedPanel::Challenge);
        assert_eq!(report.failure, Some(ProbeFailure::ChallengeDetected));

        // 阿里云 ESA 挑战响应头（无标准正文特征）同样识别为 Challenge
        let esa_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let esa_url = format!("http://{}", esa_listener.local_addr().unwrap());
        let esa_task = tokio::spawn(async move {
            let (mut stream, _) = esa_listener.accept().await.unwrap();
            let mut raw = Vec::new();
            while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
                raw.push(stream.read_u8().await.unwrap());
            }
            let body = "<html>blocked</html>";
            let resp = format!(
                "HTTP/1.1 403 Forbidden\r\nServer: ESA\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes()).await;
        });
        let report = probe_site_protocol_with_options(&esa_url, &loopback_opts()).await;
        esa_task.await.unwrap();
        assert_eq!(report.panel, DetectedPanel::Challenge);
        assert_eq!(report.failure, Some(ProbeFailure::ChallengeDetected));

        let bad_json = StubServer::start().await;
        let url = bad_json.base_url.clone();
        let server = tokio::spawn(bad_json.serve_map(vec![(
            "/api/status",
            "200 OK",
            "application/json",
            "{not valid json",
        )]));
        let report = probe_site_protocol_with_options(&url, &loopback_opts()).await;
        server.abort();
        assert_eq!(report.panel, DetectedPanel::Unknown);
        assert_eq!(report.failure, Some(ProbeFailure::InvalidJson));

        // 关闭端口 -> Unreachable
        let closed = StubServer::start().await;
        let closed_url = closed.base_url.clone();
        drop(closed);
        let report = probe_site_protocol_with_options(&closed_url, &loopback_opts()).await;
        assert_eq!(report.panel, DetectedPanel::Unknown);
        assert_eq!(report.failure, Some(ProbeFailure::Unreachable));

        // 跨域重定向拦截：目标服务器必须收到 0 请求
        let sink = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let sink_url = format!("http://{}", sink.local_addr().unwrap());
        let sink_hits = Arc::new(AtomicUsize::new(0));
        let sink_hits_bg = sink_hits.clone();
        let sink_task = tokio::spawn(async move {
            if sink.accept().await.is_ok() {
                sink_hits_bg.fetch_add(1, Ordering::SeqCst);
            }
        });
        let redir_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let redir_url = format!("http://{}", redir_listener.local_addr().unwrap());
        let redir_task = tokio::spawn(async move {
            let (mut stream, _) = redir_listener.accept().await.unwrap();
            let mut raw = Vec::new();
            while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
                raw.push(stream.read_u8().await.unwrap());
            }
            let resp = format!(
                "HTTP/1.1 302 Found\r\nLocation: {sink_url}/api/status?leak=1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(resp.as_bytes()).await;
        });
        let report = probe_site_protocol_with_options(&redir_url, &loopback_opts()).await;
        redir_task.await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        sink_task.abort();
        assert_eq!(report.failure, Some(ProbeFailure::RedirectBlocked));
        assert_eq!(sink_hits.load(Ordering::SeqCst), 0);
        assert!(
            !report
                .reason
                .as_deref()
                .unwrap_or_default()
                .contains("leak=1")
        );
    }

    #[test]
    fn no_proxy_only_applies_to_loopback_targets() {
        assert!(should_bypass_proxy("http://127.0.0.1:8080", true));
        assert!(should_bypass_proxy("http://localhost:8080", true));
        assert!(should_bypass_proxy("http://LOCALHOST:8080", true));
        assert!(should_bypass_proxy("http://[::1]:8080", true));
        assert!(!should_bypass_proxy("http://127.0.0.1:8080", false));
        assert!(!should_bypass_proxy("https://example.com", true));
        assert!(!should_bypass_proxy("https://127.0.0.1.example.com", true));
    }

    #[tokio::test]
    async fn oversized_probe_responses_are_rejected() {
        let oversized = "x".repeat(MAX_PROBE_RESPONSE_BYTES + 1);
        let server = StubServer::start().await;
        let url = server.base_url.clone();
        let body = oversized.clone();
        let task = tokio::spawn(server.serve_map(vec![(
            "/api/status",
            "200 OK",
            "application/json",
            Box::leak(body.into_boxed_str()),
        )]));
        let report = probe_site_protocol_with_options(&url, &loopback_opts()).await;
        task.abort();
        assert_eq!(report.failure, Some(ProbeFailure::InvalidJson));

        // 无 Content-Length 的分块超限响应同样中止并拒绝
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let chunked_url = format!("http://{}", listener.local_addr().unwrap());
        let chunked_task = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut raw = Vec::new();
            while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
                raw.push(stream.read_u8().await.unwrap());
            }
            let payload = "a".repeat(MAX_PROBE_RESPONSE_BYTES + 64);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{payload}\r\n0\r\n\r\n",
                payload.len()
            );
            let _ = stream.write_all(resp.as_bytes()).await;
        });
        let report = probe_site_protocol_with_options(&chunked_url, &loopback_opts()).await;
        let _ = chunked_task.await;
        assert_eq!(report.failure, Some(ProbeFailure::InvalidJson));
    }
}
