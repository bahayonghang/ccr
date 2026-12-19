// 签到服务
// 负责签到业务逻辑，包括执行签到、查询余额等

use crate::core::crypto::CryptoManager;
use crate::core::error::{BalanceUnitError, CheckinServiceError};
use crate::managers::checkin::account_manager::AccountIdentity;
use crate::managers::checkin::{
    AccountManager, BalanceManager, ProviderManager, RecordManager, WafCookieManager,
};
use crate::models::checkin::{
    BalanceHistoryResponse, BalanceSnapshot, CheckinAccountDashboardResponse,
    CheckinDashboardAccount, CheckinDashboardCalendar, CheckinDashboardDay,
    CheckinDashboardMonthStats, CheckinDashboardStreak, CheckinDashboardTrend,
    CheckinDashboardTrendPoint, CheckinProvider, CheckinRecord, CheckinRecordInfo,
    CheckinRecordsResponse, CheckinStatus, CookieCredentials,
};
use chrono::{Datelike, Duration as ChronoDuration, Local, NaiveDate};
use reqwest::{Client, Proxy};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::Duration;

mod evidence;
mod execution;
mod refresh;
mod token;
use evidence::{Evidence, evidence, response_message, response_messages, response_user};
#[cfg(test)]
mod execution_tests;
#[cfg(any(test, feature = "test-support"))]
mod fixture;

pub type Result<T> = std::result::Result<T, CheckinServiceError>;

pub(super) fn credentials_for(
    checkin_dir: &std::path::Path,
    account: &crate::CheckinAccount,
) -> Result<CookieCredentials> {
    let cookies = CryptoManager::load_existing(checkin_dir)
        .and_then(|crypto| crypto.decrypt(&account.cookies_json_encrypted))
        .map_err(|_| CheckinServiceError::Crypto("Check the original device key".into()))?;
    let credentials = CookieCredentials::from_json(cookies.expose(), account.api_user.clone())
        .map_err(|_| CheckinServiceError::InvalidCredentials)?;
    // 独立奖励服务会先取码，必须在此之前排除本地账号请求头错误。
    let header = cookie_header_string(&credentials.cookies);
    if crate::access::contains_token(&credentials.api_user)
        || crate::access::cookies_contain_token(&credentials.cookies)
        || reqwest::header::HeaderValue::from_str(&credentials.api_user).is_err()
        || reqwest::header::HeaderValue::from_str(&header).is_err()
    {
        return Err(CheckinServiceError::InvalidCredentials);
    }
    Ok(credentials)
}

/// new-api 标准签到响应（保留用于参考，实际使用 serde_json::Value 解析）
#[derive(Debug, Deserialize)]
#[allow(dead_code)]
struct NewApiCheckinResponse {
    success: Option<bool>,
    message: Option<String>,
    data: Option<serde_json::Value>,
}

/// 签到执行结果
#[derive(Debug, Clone, Serialize)]
pub struct CheckinExecutionResult {
    pub account_id: String,
    pub account_name: String,
    pub provider_name: String,
    pub status: CheckinStatus,
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    /// 跳过原因（仅 status == Skipped 时有值：provider_unsupported / provider_disabled / account_disabled）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skip_reason: Option<String>,
    pub reward: Option<String>,
    pub balance: Option<f64>,
}

/// WAF Cookie 只读验证结果。
#[derive(Debug, Clone, Serialize)]
pub struct WafCookieValidationResult {
    pub account_id: String,
    pub provider_id: String,
    pub provider_name: String,
    pub success: bool,
    pub status_code: Option<u16>,
    pub challenge: String,
    pub message: String,
}

/// Opaque site user captured during check-in for its follow-up balance request.
#[derive(Default)]
pub struct BalanceIdentity {
    /// Local reference to the attempt, kept outside the shared check-in DTO.
    pub recovery: Option<crate::record_manager::Recovery>,
    user: Option<String>,
    pub(crate) completion: Option<CheckinRecord>,
}

/// 签到服务
pub struct CheckinService {
    schedule: Option<execution::ScheduleGate>,
    clock: execution::CheckinClock,
    db: ccr_db::database::DbAccess,
    /// 签到数据目录
    checkin_dir: PathBuf,
    pinned_provider: Option<std::sync::Arc<CheckinProvider>>,
    pinned_account: Option<AccountIdentity>,
    /// HTTP 客户端
    client: Client,
    /// 统一的代理配置（保证 HTTP 请求与浏览器出口一致）
    proxy_url: Option<String>,
}

#[derive(Debug, Clone)]
struct DailySummary {
    date: NaiveDate,
    total_quota: f64,
    used_quota: f64,
    remaining_quota: f64,
}

#[derive(Debug, Clone, Copy)]
enum ProxySource {
    Env,
    WindowsRegistry,
}

impl ProxySource {
    fn label(self) -> &'static str {
        match self {
            Self::Env => "env",
            Self::WindowsRegistry => "windows_registry",
        }
    }
}

fn response_body_chars(body: &str) -> usize {
    body.chars().count()
}

fn response_content_kind(body: &str) -> &'static str {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        "empty"
    } else if serde_json::from_str::<serde_json::Value>(trimmed).is_ok() {
        "json"
    } else if trimmed.starts_with('<') || trimmed.contains("<html") {
        "html"
    } else {
        "text"
    }
}

#[cfg(test)]
fn response_challenge_classification(status: reqwest::StatusCode, body: &str) -> &'static str {
    if is_waf_challenge(body) {
        "waf"
    } else if is_cf_challenge(status, body) {
        "cf"
    } else {
        "none"
    }
}

fn response_challenge_classification_with_headers(
    status: reqwest::StatusCode,
    headers: &reqwest::header::HeaderMap,
    body: &str,
) -> &'static str {
    if is_waf_challenge_response(status, headers, body) {
        "waf"
    } else if is_cf_challenge(status, body) {
        "cf"
    } else {
        "none"
    }
}

/// Captured HTTP response metadata used for header-aware challenge detection.
pub(super) struct HttpReply {
    pub(super) status: reqwest::StatusCode,
    pub(super) headers: reqwest::header::HeaderMap,
    pub(super) body: String,
}

/// Protocol dialect detected or declared for a provider deployment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiteDialect {
    /// Upstream New API v1 (`GET`/`POST /api/user/checkin`).
    NewApiV1,
    /// Legacy New API / One API (`POST /api/user/sign_in`).
    NewApiLegacy,
    /// Veloera (`GET /api/user/check_in_status`, `POST /api/user/check_in`).
    Veloera,
    /// Wong deployments (`GET`/`POST /api/user/checkin` with `{}` body).
    Wong,
    /// Sub2API deployments (`/api/v1/settings/public`, `/api/v1/auth/me`, Bearer JWT).
    Sub2Api,
    /// Deployments that check in when querying `/api/user/self`.
    SelfAuto,
}

/// Public `/api/status` metadata discovered without user credentials.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SiteStatusInfo {
    /// Conversion factor from raw quota units to USD when positive and finite.
    pub quota_per_unit: Option<f64>,
    /// Veloera-style `check_in_enabled` toggle.
    pub check_in_enabled: Option<bool>,
    /// New API / Wong-style `checkin_enabled` toggle.
    pub checkin_enabled: Option<bool>,
}

fn checkin_disabled_error() -> CheckinServiceError {
    CheckinServiceError::ProviderResponse {
        code: "checkin_disabled",
        message: "Check-in is not enabled on this site".into(),
    }
}

pub(super) fn resolve_site_dialect(provider: &CheckinProvider) -> Option<SiteDialect> {
    if let Some(builtin) = crate::builtin_providers::resolve_builtin_for_provider(provider) {
        if builtin.is_new_api_v1() && crate::builtin_providers::new_api_v1_site(provider).is_some()
        {
            return Some(SiteDialect::NewApiV1);
        }
        match builtin.dialect.as_deref() {
            Some(crate::builtin_providers::VELOERA) => return Some(SiteDialect::Veloera),
            Some(crate::builtin_providers::WONG) => return Some(SiteDialect::Wong),
            Some(crate::builtin_providers::SUB2API) => return Some(SiteDialect::Sub2Api),
            Some(crate::builtin_providers::SELF_AUTO) => return Some(SiteDialect::SelfAuto),
            _ => {}
        }
    }
    if crate::builtin_providers::effective_checkin_path(provider) == "/api/user/check_in"
        || provider.auth_header.eq_ignore_ascii_case("Veloera-User")
    {
        return Some(SiteDialect::Veloera);
    }
    if super::sub2api::is_sub2api_provider(provider) {
        return Some(SiteDialect::Sub2Api);
    }
    cached_site_dialect(&provider.base_url)
}

pub(super) fn is_veloera_provider(provider: &CheckinProvider) -> bool {
    resolve_site_dialect(provider) == Some(SiteDialect::Veloera)
}

fn user_header_name(provider: &CheckinProvider) -> &'static str {
    if is_veloera_provider(provider) {
        "Veloera-User"
    } else {
        "new-api-user"
    }
}

fn format_quota_reward(value: &serde_json::Value, quota_per_unit: f64) -> Option<String> {
    let quota = value.as_f64().filter(|q| q.is_finite() && *q >= 0.0)?;
    let rate = if quota_per_unit.is_finite() && quota_per_unit > 0.0 {
        quota_per_unit
    } else {
        QUOTA_TOKENS_PER_USD
    };
    let usd = (quota / rate * 100.0).round() / 100.0;
    Some(format!("+${usd:.2}"))
}

#[derive(Clone, Copy, Debug, Default)]
struct SiteStatusHint {
    quota_per_unit: Option<f64>,
    dialect: Option<SiteDialect>,
}

fn site_status_cache() -> &'static std::sync::RwLock<HashMap<String, SiteStatusHint>> {
    static CACHE: std::sync::OnceLock<std::sync::RwLock<HashMap<String, SiteStatusHint>>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::RwLock::new(HashMap::new()))
}

fn site_cache_key(base_url: &str) -> String {
    base_url.trim().trim_end_matches('/').to_ascii_lowercase()
}

pub(super) fn positive_finite(value: &serde_json::Value) -> Option<f64> {
    value
        .as_f64()
        .filter(|rate| rate.is_finite() && *rate > 0.0)
}

/// Return the cached `quota_per_unit` for `base_url` discovered via `/api/status`.
pub fn cached_quota_per_unit(base_url: &str) -> Option<f64> {
    let cache = site_status_cache()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache.get(&site_cache_key(base_url))?.quota_per_unit
}

fn cached_site_dialect(base_url: &str) -> Option<SiteDialect> {
    let cache = site_status_cache()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache.get(&site_cache_key(base_url))?.dialect
}

fn store_site_status_hint(base_url: &str, update: impl FnOnce(&mut SiteStatusHint)) {
    let mut cache = site_status_cache()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    update(cache.entry(site_cache_key(base_url)).or_default());
}

/// Compute a bounded exponential backoff delay for transient HTTP failures (429 / 5xx).
pub fn backoff_delay(attempt: u32, retry_after_secs: Option<u64>) -> Duration {
    const MAX_BACKOFF_SECS: u64 = 60;
    if let Some(secs) = retry_after_secs {
        return Duration::from_secs(secs.clamp(1, MAX_BACKOFF_SECS));
    }
    let exp = attempt.min(6);
    Duration::from_secs((1u64 << exp).min(MAX_BACKOFF_SECS))
}

/// 默认 User-Agent
pub(crate) const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/138.0.0.0 Safari/537.36";

fn get_proxy_url_from_env() -> Option<String> {
    for key in [
        "HTTPS_PROXY",
        "HTTP_PROXY",
        "ALL_PROXY",
        "https_proxy",
        "http_proxy",
        "all_proxy",
    ] {
        if let Ok(value) = std::env::var(key) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn get_proxy_settings_from_env() -> Option<(ProxySource, String)> {
    get_proxy_url_from_env().map(|url| (ProxySource::Env, url))
}

#[cfg(target_os = "windows")]
fn parse_windows_proxy_server(proxy_server: &str) -> Option<String> {
    fn normalize_http_proxy(value: &str) -> Option<String> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return None;
        }

        if trimmed.contains("://") {
            return Some(trimmed.to_string());
        }

        Some(format!("http://{}", trimmed))
    }

    let raw = proxy_server.trim();
    if raw.is_empty() {
        return None;
    }

    if !raw.contains(';') && !raw.contains('=') {
        return normalize_http_proxy(raw);
    }

    let mut https: Option<String> = None;
    let mut http: Option<String> = None;

    for segment in raw.split(';') {
        let segment = segment.trim();
        if segment.is_empty() {
            continue;
        }

        let (key, value) = match segment.split_once('=') {
            Some((k, v)) => (k.trim().to_lowercase(), v.trim()),
            None => ("".to_string(), segment),
        };

        match key.as_str() {
            "https" => https = Some(value.to_string()),
            "http" | "" => http = Some(value.to_string()),
            _ => {}
        }
    }

    https
        .as_deref()
        .and_then(normalize_http_proxy)
        .or_else(|| http.as_deref().and_then(normalize_http_proxy))
}

#[cfg(target_os = "windows")]
fn get_proxy_url_from_windows_registry() -> Option<String> {
    const KEY: &str =
        r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Internet Settings";

    fn query_reg_value(key: &str, name: &str) -> Option<String> {
        let mut cmd = std::process::Command::new("reg");
        cmd.args(["query", key, "/v", name]);

        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let output = cmd.output().ok()?;
        if !output.status.success() {
            return None;
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        for line in stdout.lines() {
            let line = line.trim();
            if !line.starts_with(name) {
                continue;
            }

            if let Some(rest) = line.split("REG_DWORD").nth(1) {
                return Some(rest.trim().to_string());
            }
            if let Some(rest) = line.split("REG_SZ").nth(1) {
                return Some(rest.trim().to_string());
            }
        }

        None
    }

    let enabled = query_reg_value(KEY, "ProxyEnable")?;
    let enabled = enabled.trim().to_lowercase();
    if enabled != "0x1" && enabled != "1" {
        return None;
    }

    let proxy_server = query_reg_value(KEY, "ProxyServer")?;
    parse_windows_proxy_server(&proxy_server)
}

#[cfg(not(target_os = "windows"))]
fn get_proxy_url_from_windows_registry() -> Option<String> {
    None
}

#[cfg(target_os = "windows")]
fn get_proxy_settings_from_windows_registry() -> Option<(ProxySource, String)> {
    get_proxy_url_from_windows_registry().map(|url| (ProxySource::WindowsRegistry, url))
}

#[cfg(not(target_os = "windows"))]
fn get_proxy_settings_from_windows_registry() -> Option<(ProxySource, String)> {
    get_proxy_url_from_windows_registry().map(|url| (ProxySource::WindowsRegistry, url))
}

fn get_proxy_settings() -> Option<(ProxySource, String)> {
    get_proxy_settings_from_env().or_else(get_proxy_settings_from_windows_registry)
}

/// 解析签到/WAF 统一出口代理 URL（env → Windows 注册表，与签到 HTTP 客户端同源）。
///
/// 供 ccr-ui 同时配置共享 reqwest client 与 WAF WebView，保证两端出口一致：
/// 阿里云 WAF cookie 与来源 IP 绑定，出口不一致会导致 WebView 取到的 cookie 重放失败。
pub fn resolve_checkin_proxy_url() -> Option<String> {
    get_proxy_settings().map(|(_, url)| url)
}

fn is_waf_challenge(text: &str) -> bool {
    // 阿里云 WAF 特征检测
    text.contains("acw_sc__v2")
        || text.contains("<script>var arg1=")
        || text.contains("anti_spider")
        || text.contains("acw_tc")
}

fn is_esa_server_header(headers: &reqwest::header::HeaderMap) -> bool {
    headers
        .get_all(reqwest::header::SERVER)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(|ch: char| !ch.is_ascii_alphanumeric()))
        .any(|token| token.eq_ignore_ascii_case("esa") || token.eq_ignore_ascii_case("aliyunesa"))
}

fn is_html_reply(headers: &reqwest::header::HeaderMap, body: &str) -> bool {
    headers
        .get_all(reqwest::header::CONTENT_TYPE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .any(|value| value.to_ascii_lowercase().contains("text/html"))
        || response_content_kind(body) == "html"
}

/// Detect Aliyun / ESA WAF challenges from either response body markers or headers.
pub(super) fn is_waf_challenge_response(
    status: reqwest::StatusCode,
    headers: &reqwest::header::HeaderMap,
    body: &str,
) -> bool {
    if is_waf_challenge(body) {
        return true;
    }
    serde_json::from_str::<serde_json::Value>(body.trim()).is_err()
        && (headers.contains_key("x-tengine-error")
            || (is_esa_server_header(headers)
                && (is_html_reply(headers, body) || !status.is_success())))
}

/// 检测 Cloudflare 挑战页面。
///
/// 综合 Newapi-checkin 四签名 + 既有标记，对所有站点的每个响应运行时生效
/// （catalog 的 requires_cf_clearance 静态标记仅作 UI 预期提示，不参与行为判定）：
/// 1. 403 + "Just a moment"
/// 2. 403 + DOCTYPE + "cloudflare"
/// 3. 503 + "cloudflare" + ("challenge" | "checking your browser")
/// 4. 非 JSON 响应 + DOCTYPE + ("just a moment" | "challenge-platform" | "cf-challenge")，任意状态码
pub(super) fn is_cf_challenge(status: reqwest::StatusCode, body: &str) -> bool {
    let lower = body.to_lowercase();
    let code = status.as_u16();

    if code == 403
        && (lower.contains("just a moment")
            || (lower.contains("<!doctype") && lower.contains("cloudflare")))
    {
        return true;
    }

    if code == 503
        && lower.contains("cloudflare")
        && (lower.contains("challenge") || lower.contains("checking your browser"))
    {
        return true;
    }

    let is_json = serde_json::from_str::<serde_json::Value>(body.trim()).is_ok();
    if !is_json
        && lower.contains("<!doctype")
        && (lower.contains("just a moment")
            || lower.contains("challenge-platform")
            || lower.contains("cf-challenge"))
    {
        return true;
    }

    // 既有标记（向后兼容）：非成功状态 + CF 特征字符串
    let has_cf_markers = body.contains("Just a moment")
        || body.contains("cf-browser-verification")
        || body.contains("_cf_chl")
        || body.contains("cf-challenge-running")
        || body.contains("cf_clearance");
    !status.is_success() && has_cf_markers
}

// 身份请求只采信明确挑战信号，昵称或设置中的同名字段不是验证要求。
fn identity_challenge_response(
    status: reqwest::StatusCode,
    headers: &reqwest::header::HeaderMap,
    body: &str,
) -> Result<()> {
    let cf = match serde_json::from_str::<serde_json::Value>(body) {
        // 即使带成功标志，明确的验证要求也只能提示人工处理，不能确认身份。
        Ok(json) => evidence::refusal(&json) == Some(evidence::Refusal::Verification),
        Err(_) if is_waf_challenge_response(status, headers, body) => {
            return Err(CheckinServiceError::Api("WAF challenge".into()));
        }
        Err(_) => {
            is_cf_challenge(status, body)
                || evidence::refusal(&serde_json::Value::String(body.into()))
                    == Some(evidence::Refusal::Verification)
        }
    };
    if cf {
        return Err(CheckinServiceError::Api("Cloudflare challenge".into()));
    }
    Ok(())
}

// 仅识别完整的肯定短语，不能把「尚未签到过」或条件句中的片段当作已签证据。
pub(super) fn is_already_checked_in_message(message: &str) -> bool {
    let lower = message
        .trim()
        .trim_end_matches(['!', '.', '！', '。'])
        .to_lowercase();
    let phrase = lower.as_str();
    let zh = phrase.trim_start_matches(['您', '你']);
    let zh = zh
        .strip_prefix("今天")
        .or_else(|| zh.strip_prefix("今日"))
        .unwrap_or(zh);
    let en = phrase
        .strip_prefix("you have ")
        .or_else(|| phrase.strip_prefix("you "))
        .unwrap_or(phrase);
    matches!(
        zh.trim_end_matches('了'),
        "已签到" | "已经签到" | "已签到过" | "已经签到过" | "重复签到" | "请勿重复签到" | "签到过"
    ) || matches!(
        en.strip_suffix(" today").unwrap_or(en),
        "already checked in" | "already signed in" | "already attended"
    )
}

/// 签到 JSON 响应的统一判定结果
#[derive(Debug, Clone, PartialEq, Eq)]
enum CheckinOutcome {
    /// 签到成功
    Success {
        message: String,
        reward: Option<String>,
    },
    /// 今日已签到（关键词归一，不计入失败）
    AlreadyCheckedIn {
        message: String,
    },
    /// 明确的业务拒绝，保留站点凭据错误类型。
    Failed {
        message: String,
        reason: Evidence,
    },
    Unconfirmed,
}

/// `do_checkin` 的成功侧结果（status 仅为 Success / AlreadyCheckedIn；
/// 失败经由 `Err(CheckinServiceError)` 返回以保留 error_code 分类）
#[derive(Debug, Clone)]
pub(super) struct CheckinSuccessOutcome {
    pub(super) status: CheckinStatus,
    pub(super) message: String,
    pub(super) reward: Option<String>,
}

/// 宽容解析签到 JSON 响应（统一出口，所有 JSON 路径都经过这里）。
///
/// 成功 = `success == true || status == "success" || ret == 1 || code == 0 || code == 200`；
/// 支持 message、msg、字符串 data 和 error，优先保留明确拒绝或重复提示；
/// 明确的重复签到提示兼容旧站点的 HTTP 400 响应，不能覆盖授权失败。
#[cfg(test)]
fn interpret_checkin_json(status: reqwest::StatusCode, data: &serde_json::Value) -> CheckinOutcome {
    interpret_checkin_json_with_rate(status, data, QUOTA_TOKENS_PER_USD)
}

pub(super) fn is_wong_checkin_payload(json: &serde_json::Value) -> bool {
    let Some(data) = json.get("data").and_then(serde_json::Value::as_object) else {
        return false;
    };
    if data.get("stats").is_some_and(serde_json::Value::is_object) {
        return false;
    }
    data.get("checked_in")
        .is_some_and(serde_json::Value::is_boolean)
        || data.contains_key("min_quota")
        || data.contains_key("max_quota")
        || data.contains_key("checked_at")
}

fn wong_checked_status(json: &serde_json::Value) -> Result<Option<bool>> {
    let invalid = || CheckinServiceError::Api("Inconsistent check-in status".into());
    for object in evidence::response_levels(json) {
        if object.get("enabled").and_then(serde_json::Value::as_bool) == Some(false) {
            return Err(checkin_disabled_error());
        }
    }
    let mut checked_in_today = checked_status(json)?;
    for object in evidence::response_levels(json) {
        let Some(checked_in) = object.get("checked_in") else {
            continue;
        };
        let checked = checked_in.as_bool().ok_or_else(invalid)?;
        if checked_in_today
            .replace(checked)
            .is_some_and(|old| old != checked)
        {
            return Err(invalid());
        }
    }
    Ok(checked_in_today)
}

fn interpret_checkin_json_for_dialect(
    status: reqwest::StatusCode,
    data: &serde_json::Value,
    quota_per_unit: f64,
    dialect: Option<SiteDialect>,
) -> CheckinOutcome {
    if dialect == Some(SiteDialect::Wong) {
        let message = response_message(data).map(str::to_owned);
        let Ok(probe) = parse_user_info_probe(data) else {
            return CheckinOutcome::Unconfirmed;
        };
        let duplicate = response_messages(data)
            .find(|text| is_already_checked_in_message(text))
            .filter(|_| matches!(status.as_u16(), 200..=299 | 400 | 409));
        let wong_checked = data["data"]["checked_in"].as_bool();
        if duplicate.is_none()
            && matches!(status.as_u16(), 200..=299 | 400 | 409)
            && data["success"] == false
            && wong_checked == Some(true)
            && probe.checked_in_today != Some(false)
            && evidence::refusal(data).is_none()
        {
            return CheckinOutcome::AlreadyCheckedIn {
                message: message.unwrap_or_else(|| "今日已签到".to_string()),
            };
        }
        let mut outcome = interpret_checkin_json_with_rate(status, data, quota_per_unit);
        if let CheckinOutcome::Success {
            reward: reward @ None,
            ..
        } = &mut outcome
        {
            *reward = data
                .get("data")
                .and_then(|d| d.get("quota"))
                .and_then(|v| format_quota_reward(v, quota_per_unit));
        }
        return outcome;
    }
    let mut outcome = interpret_checkin_json_with_rate(status, data, quota_per_unit);
    if dialect == Some(SiteDialect::Veloera)
        && let CheckinOutcome::Success {
            reward: reward @ None,
            ..
        } = &mut outcome
    {
        *reward = data
            .get("data")
            .and_then(|d| d.get("quota"))
            .and_then(|v| format_quota_reward(v, quota_per_unit));
    }
    outcome
}

fn interpret_checkin_json_with_rate(
    status: reqwest::StatusCode,
    data: &serde_json::Value,
    quota_per_unit: f64,
) -> CheckinOutcome {
    let message = response_message(data).map(str::to_owned);

    let Ok(probe) = parse_user_info_probe(data) else {
        return CheckinOutcome::Unconfirmed;
    };
    let duplicate = response_messages(data)
        .find(|text| is_already_checked_in_message(text))
        .filter(|_| matches!(status.as_u16(), 200..=299 | 400 | 409));
    let signals = evidence(status, data, duplicate.is_some());
    if let Some(message) = duplicate {
        return if signals == Evidence::Accepted && probe.checked_in_today != Some(false) {
            CheckinOutcome::AlreadyCheckedIn {
                message: message.to_owned(),
            }
        } else {
            CheckinOutcome::Unconfirmed
        };
    }
    if matches!(
        signals,
        Evidence::Denied | Evidence::Credentials | Evidence::Verification
    ) && probe.checked_in_today != Some(true)
    {
        return CheckinOutcome::Failed {
            message: message.unwrap_or_else(|| "签到失败".to_string()),
            reason: signals,
        };
    }
    if status.is_success() && signals == Evidence::Accepted && probe.checked_in_today != Some(false)
    {
        let reward = data["data"].as_object().and_then(|d| {
            if let Some(reward_str) = d.get("reward").and_then(|v| v.as_str()) {
                Some(reward_str.to_string())
            } else if let Some(serde_json::Value::Number(amount)) = d.get("reward") {
                Some(amount.to_string())
            } else if let Some(quota) = d.get("quota_awarded").and_then(|v| v.as_u64()) {
                let rate = if quota_per_unit.is_finite() && quota_per_unit > 0.0 {
                    quota_per_unit
                } else {
                    QUOTA_TOKENS_PER_USD
                };
                let usd = (quota as f64 / rate * 100.0).round() / 100.0;
                Some(format!("+${usd:.2}"))
            } else if let Some(points) = d.get("points_awarded").and_then(|v| v.as_i64()) {
                Some(format!("+{points} 积分"))
            } else {
                d.get("points")
                    .and_then(|v| v.as_i64())
                    .map(|points| format!("+{points} 积分"))
            }
        });
        CheckinOutcome::Success {
            message: message.unwrap_or_else(|| "签到成功".to_string()),
            reward,
        }
    } else {
        CheckinOutcome::Unconfirmed
    }
}

pub(super) fn explicitly_denied(data: &serde_json::Value) -> bool {
    data["success"] == false
        || data["status"] == false
        || matches!(
            data["status"].as_str(),
            Some("failed" | "failure" | "error" | "denied")
        )
        || data["code"]
            .as_i64()
            .is_some_and(|code| !(0..=299).contains(&code))
}

fn merge_cookies(
    base: &HashMap<String, String>,
    extra: &HashMap<String, String>,
) -> HashMap<String, String> {
    let mut merged = base.clone();
    for (k, v) in extra {
        if WafCookieManager::safe_challenge(k, v) {
            merged.insert(k.clone(), v.clone());
        }
    }
    merged
}

const CHECKIN_COOKIE_KEYS: &[&str] = &[
    "session",
    "sessionid",
    "cfclearance",
    "acwtc",
    "acwscv2",
    "cdnsectc",
];

/// Project current or historical provider feedback without consulting stored credentials.
pub fn redact_provider_feedback(message: &str) -> String {
    redact_feedback(message, CHECKIN_COOKIE_KEYS)
}

fn redact_feedback(message: &str, keys: &[&str]) -> String {
    // 旧库账户 ID 也可能包含个人令牌。完整遮蔽，避免前后缀进入控件和回执。
    if crate::access::contains_token(message) {
        return "****".into();
    }
    let safe = ccr_core::core::log_redact::redact_log_text_with_keys(message, keys);
    let safe = super::sub2api::redact_jwt_like(&safe);
    if crate::access::contains_token(&safe) {
        "****".into()
    } else {
        safe
    }
}

fn safe_response_text(message: &str, cookies: &HashMap<String, String>) -> String {
    use ccr_core::core::log_redact::normalize_log_key;

    let normalized: Vec<_> = cookies.keys().map(|key| normalize_log_key(key)).collect();
    let keys: Vec<_> = CHECKIN_COOKIE_KEYS
        .iter()
        .copied()
        .chain(normalized.iter().map(String::as_str))
        .collect();
    // Always redact named assignments, including ordinary preferences such as consent=1.
    let mut safe = redact_feedback(message, &keys);
    let mut values: Vec<_> = cookies
        .iter()
        .filter_map(|(name, value)| {
            // Only recognized, short preference values are ambiguous outside an
            // assignment. Unknown cookie names may still carry authentication.
            let preference = value.len() < 8
                && matches!(
                    normalize_log_key(name).as_str(),
                    "consent"
                        | "cookieconsent"
                        | "locale"
                        | "language"
                        | "lang"
                        | "theme"
                        | "timezone"
                );
            (!value.is_empty() && !preference && safe.contains(value.as_str()))
                .then_some(value.as_str())
        })
        .collect();
    values.sort_unstable_by_key(|s| std::cmp::Reverse(s.len()));
    values.dedup();
    for value in values {
        if value.len() >= 8 {
            safe = safe.replace(value, "****");
        } else {
            // A short session credential is recognizable as a token, not as
            // part of an ordinary word or a larger number.
            let original = safe;
            safe = String::with_capacity(original.len());
            let mut consumed = 0;
            for (start, _) in original.match_indices(value) {
                let end = start + value.len();
                if original[..start].ends_with(char::is_alphanumeric)
                    || original[end..].starts_with(char::is_alphanumeric)
                {
                    continue;
                }
                safe.push_str(&original[consumed..start]);
                safe.push_str("****");
                consumed = end;
            }
            safe.push_str(&original[consumed..]);
        }
    }
    safe
}

pub(super) fn safe_reward(reward: String, cookies: &HashMap<String, String>) -> String {
    // A number with a recognized unit is a measurement. A raw credential or
    // a recognizable long secret embedded in the reward still needs masking.
    let unsigned = reward
        .trim()
        .trim_start_matches(['+', '-'])
        .trim_start_matches(['$', '€', '¥']);
    let (amount, unit) = unsigned.split_at(
        unsigned
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(unsigned.len()),
    );
    let unit = unit.trim();
    let numeric = amount.parse::<f64>().is_ok_and(f64::is_finite)
        && (matches!(unit, "" | "积分" | "美元" | "天" | "points")
            || (unit.len() == 3 && unit.bytes().all(|c| c.is_ascii_uppercase())));
    if numeric
        && !cookies.values().any(|value| {
            !value.is_empty()
                && (reward.trim() == value || (value.len() >= 8 && reward.contains(value)))
        })
    {
        reward
    } else {
        safe_response_text(&reward, cookies)
    }
}

// 只读请求已经收到非临时的 4xx，正文中断不能覆盖拒绝状态或用来推断具体权限。
fn interrupted_read_denial(status: reqwest::StatusCode) -> Option<String> {
    (status.is_client_error() && !matches!(status.as_u16(), 408 | 429))
        .then(|| format!("HTTP {}: Incomplete response.", status.as_u16()))
}

fn provider_response_error(
    status: reqwest::StatusCode,
    message: &str,
    cookies: &HashMap<String, String>,
) -> CheckinServiceError {
    let safe = safe_response_text(message, cookies);
    let with_status = |text: &str| {
        if status.is_success() {
            text.to_owned()
        } else {
            format!("HTTP {}: {text}", status.as_u16())
        }
    };
    let code = CheckinServiceError::Api(with_status(message)).error_code();
    CheckinServiceError::ProviderResponse {
        message: with_status(&safe),
        code,
    }
}

fn cookie_header_string(cookies: &HashMap<String, String>) -> String {
    cookies
        .iter()
        .map(|(k, v)| format!("{}={}", k, v))
        .collect::<Vec<_>>()
        .join("; ")
}

/// 额度换算汇率：500000 tokens = $1（与余额查询逻辑一致）
const QUOTA_TOKENS_PER_USD: f64 = 500_000.0;

/// `/api/user/self` 或 `/api/v1/auth/me` 预查解析结果（签到状态和当时的余额取样）
#[derive(Default)]
pub(super) struct UserInfoProbe {
    pub(super) site_user: Option<String>,
    /// 远程已签到标记（站点未提供相关字段时为 None）
    pub(super) checked_in_today: Option<bool>,
    /// 剩余额度（token 数，New API / Veloera / Wong 使用）
    pub(super) quota: Option<f64>,
    /// 直接以 USD 计量的剩余余额（Sub2API 使用，严禁除以 500,000）
    pub(super) balance_usd: Option<f64>,
}

fn checked_status(json: &serde_json::Value) -> Result<Option<bool>> {
    let mut checked_in_today = None;
    let invalid = || CheckinServiceError::Api("Inconsistent check-in status".into());
    // 与拒绝、重复和身份信号检查同一组对象，矛盾或无效的状态不能确认签到。
    for object in evidence::response_levels(json) {
        for key in [
            "check_in_today",
            "is_checked_in",
            "checkin_status",
            "checked_in_today",
        ] {
            let Some(value) = object.get(key) else {
                continue;
            };
            let checked = match (key, value.as_str()) {
                ("checkin_status", Some("checked")) => true,
                ("checkin_status", Some("not_checked")) => false,
                _ => value.as_bool().ok_or_else(invalid)?,
            };
            if checked_in_today
                .replace(checked)
                .is_some_and(|old| old != checked)
            {
                return Err(invalid());
            }
        }
    }
    Ok(checked_in_today)
}

fn veloera_checked_status(json: &serde_json::Value) -> Result<Option<bool>> {
    let invalid = || CheckinServiceError::Api("Inconsistent check-in status".into());
    for object in evidence::response_levels(json) {
        if object.get("enabled").and_then(serde_json::Value::as_bool) == Some(false)
            || object
                .get("check_in_enabled")
                .and_then(serde_json::Value::as_bool)
                == Some(false)
        {
            return Err(checkin_disabled_error());
        }
    }
    let mut checked_in_today = checked_status(json)?;
    for object in evidence::response_levels(json) {
        let Some(can_check_in) = object.get("can_check_in") else {
            continue;
        };
        let checked = !can_check_in.as_bool().ok_or_else(invalid)?;
        if checked_in_today
            .replace(checked)
            .is_some_and(|old| old != checked)
        {
            return Err(invalid());
        }
    }
    Ok(checked_in_today)
}

fn parse_user_info_probe(json: &serde_json::Value) -> Result<UserInfoProbe> {
    let checked_in_today = checked_status(json)?;
    Ok(UserInfoProbe {
        site_user: response_user(json)?,
        checked_in_today,
        quota: json
            .get("data")
            .unwrap_or(json)
            .get("quota")
            .and_then(|v| v.as_f64()),
        balance_usd: None,
    })
}

/// 提取预查样本的剩余额度（USD；Sub2API 直接保留 USD，New API 按汇率换算）
fn probe_remaining_usd(probe: &UserInfoProbe) -> Option<f64> {
    probe.balance_usd.filter(|v| v.is_finite()).or_else(|| {
        probe
            .quota
            .map(|q| (q / QUOTA_TOKENS_PER_USD * 100.0).round() / 100.0)
    })
}

/// 评估账号/提供商是否应跳过签到，返回 `(skip_reason, 展示消息)`。
///
/// skip_reason 枚举值：`account_disabled` / `provider_disabled` / `provider_unsupported`。
pub(crate) fn evaluate_skip_reason(
    account: &crate::models::checkin::CheckinAccount,
    provider: &CheckinProvider,
) -> Option<(String, String)> {
    if !account.enabled {
        return Some((
            "account_disabled".to_string(),
            "账号已禁用，跳过签到".to_string(),
        ));
    }
    if !provider.enabled {
        return Some((
            "provider_disabled".to_string(),
            "提供商已禁用，跳过签到".to_string(),
        ));
    }

    if !crate::protocol::ProviderCapabilities::inspect(provider)
        .checkin
        .available()
    {
        return Some((
            "provider_unsupported".to_string(),
            "该站点不支持签到或协议需要核对，已跳过".to_string(),
        ));
    }

    None
}

/// 补齐浏览器指纹头：现代 Chrome UA / Accept / Accept-Language / Referer / Origin / Sec-Fetch-*。
///
/// 参考 anyrouter-check-in 的请求构造，降低被 WAF/CF 按 bot 特征拦截的概率；
/// 对共享 AppState 客户端与自建客户端两条路径统一生效（UA 按请求设置而非依赖 client 默认值）。
pub(super) fn apply_browser_headers(
    request: reqwest::RequestBuilder,
    origin: &str,
) -> reqwest::RequestBuilder {
    request
        .header("User-Agent", DEFAULT_USER_AGENT)
        .header("Accept", "application/json, text/plain, */*")
        .header("Accept-Language", "zh-CN,zh;q=0.9,en;q=0.8")
        .header("Referer", origin)
        .header("Origin", origin)
        .header("Sec-Fetch-Dest", "empty")
        .header("Sec-Fetch-Mode", "cors")
        .header("Sec-Fetch-Site", "same-origin")
}

/// 构造余额/用户信息 GET 请求（含完整浏览器指纹头）
#[cfg(test)]
fn build_balance_request(
    client: &Client,
    url: &str,
    origin: &str,
    credentials: &CookieCredentials,
    cookie_string: &str,
) -> reqwest::RequestBuilder {
    build_balance_request_with_user_header(
        client,
        url,
        origin,
        credentials,
        cookie_string,
        "new-api-user",
    )
}

fn build_balance_request_with_user_header(
    client: &Client,
    url: &str,
    origin: &str,
    credentials: &CookieCredentials,
    cookie_string: &str,
    user_header: &str,
) -> reqwest::RequestBuilder {
    let mut request =
        apply_browser_headers(client.get(url), origin).header("X-Requested-With", "XMLHttpRequest");

    if !cookie_string.is_empty() {
        request = request.header("Cookie", cookie_string);
    }
    if credentials.has_api_user() {
        request = request.header(user_header, &credentials.api_user);
    }
    request
}

/// 构造签到 POST 请求（含完整浏览器指纹头 + Content-Type + X-Requested-With）
#[cfg(test)]
fn build_checkin_request(
    client: &Client,
    url: &str,
    origin: &str,
    credentials: &CookieCredentials,
    cookie_string: &str,
) -> reqwest::RequestBuilder {
    build_checkin_request_with_user_header(
        client,
        url,
        origin,
        credentials,
        cookie_string,
        "new-api-user",
        None,
    )
}

fn build_checkin_request_with_user_header(
    client: &Client,
    url: &str,
    origin: &str,
    credentials: &CookieCredentials,
    cookie_string: &str,
    user_header: &str,
    body: Option<&'static str>,
) -> reqwest::RequestBuilder {
    let mut request = apply_browser_headers(client.post(url), origin)
        .header("Content-Type", "application/json")
        .header("X-Requested-With", "XMLHttpRequest");

    if !cookie_string.is_empty() {
        request = request.header("Cookie", cookie_string);
    }
    if credentials.has_api_user() {
        request = request.header(user_header, &credentials.api_user);
    }
    if let Some(payload) = body {
        request = request.body(payload);
    }
    request
}

/// Transport used for direct provider requests with explicit credentials.
pub fn provider_client_builder() -> reqwest::ClientBuilder {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
}

impl CheckinService {
    /// 创建新的签到服务（默认使用系统代理）
    #[allow(dead_code)]
    pub fn new(checkin_dir: PathBuf) -> Self {
        let proxy_settings = get_proxy_settings();
        let proxy_url = proxy_settings.as_ref().map(|(_, url)| url.clone());

        let mut client_builder = provider_client_builder()
            .cookie_store(true)
            .user_agent(DEFAULT_USER_AGENT)
            .no_proxy();

        match proxy_settings.as_ref() {
            Some((source, url)) => match Proxy::all(url) {
                Ok(proxy) => {
                    tracing::info!(source = source.label(), "签到服务已启用代理");
                    client_builder = client_builder.proxy(proxy);
                }
                Err(e) => tracing::warn!(
                    source = source.label(),
                    error = %e,
                    "代理配置无效，将忽略"
                ),
            },
            None => tracing::debug!("签到服务未检测到代理，直连模式"),
        }

        let client = client_builder
            .build()
            .expect("Failed to create HTTP client");

        Self {
            db: ccr_db::database::DbAccess::Global,
            schedule: None,
            clock: Default::default(),
            pinned_provider: None,
            pinned_account: None,
            checkin_dir,
            client,
            proxy_url,
        }
    }

    /// 使用共享的 HTTP 客户端创建签到服务
    pub fn with_client(checkin_dir: PathBuf, client: Client) -> Self {
        let proxy_url = get_proxy_settings().map(|(_, url)| url);
        Self {
            db: ccr_db::database::DbAccess::Global,
            schedule: None,
            clock: Default::default(),
            pinned_provider: None,
            pinned_account: None,
            checkin_dir,
            client,
            proxy_url,
        }
    }

    /// Retain the production HTTP policy while capturing an explicit database.
    pub fn with_db(checkin_dir: PathBuf, db: ccr_db::database::DbAccess) -> Self {
        let mut service = Self::new(checkin_dir);
        service.db = db;
        service
    }

    /// A confirmed account job pins the provider approved for this request.
    pub fn with_db_for_provider(
        checkin_dir: PathBuf,
        db: ccr_db::database::DbAccess,
        provider: CheckinProvider,
    ) -> Self {
        let mut service = Self::with_db(checkin_dir, db);
        service.pinned_provider = Some(std::sync::Arc::new(provider));
        service
    }

    /// Embedded callers supply both storage and their HTTP client. This constructor
    /// does not discover system proxy settings or initialize the global database.
    pub fn with_db_and_client(
        checkin_dir: PathBuf,
        db: ccr_db::database::DbAccess,
        client: Client,
    ) -> Self {
        Self {
            pinned_provider: None,
            schedule: None,
            clock: Default::default(),
            pinned_account: None,
            checkin_dir,
            db,
            client,
            proxy_url: None,
        }
    }

    /// Recheck the reviewed principal before decrypting credentials and persisting responses.
    pub fn with_account_identity(mut self, identity: AccountIdentity) -> Self {
        self.pinned_account = Some(identity);
        self
    }

    fn request_target(&self, id: &str) -> Result<(crate::CheckinAccount, CheckinProvider)> {
        let manager = AccountManager::with_db(&self.checkin_dir, self.db.clone());
        let account = match &self.pinned_account {
            Some(identity) => manager.admitted_account(id, identity),
            None => manager.get(id),
        }
        .map_err(|e| CheckinServiceError::Account(e.to_string()))?;
        let provider = self.provider(&account.provider_id)?;
        if let Some(identity) = &self.pinned_account
            && !identity.matches(&account, &provider)
        {
            return Err(CheckinServiceError::Account(
                "Confirmed account changed".into(),
            ));
        }
        Ok((account, provider))
    }

    fn provider(&self, id: &str) -> Result<CheckinProvider> {
        if let Some(provider) = &self.pinned_provider {
            return if provider.id == id {
                Ok(provider.as_ref().clone())
            } else {
                Err(CheckinServiceError::Provider(
                    "Confirmed provider changed".into(),
                ))
            };
        }
        ProviderManager::with_db(self.db.clone())
            .get(id)
            .map_err(|error| CheckinServiceError::Provider(error.to_string()))
    }

    /// 获取默认签到目录
    pub fn default_checkin_dir() -> Result<PathBuf> {
        let home = dirs::home_dir().ok_or_else(|| {
            CheckinServiceError::Provider("Cannot find home directory".to_string())
        })?;
        Ok(home.join(".ccr").join("checkin"))
    }

    fn get_cached_waf_cookies(
        &self,
        provider: &CheckinProvider,
    ) -> Result<Option<HashMap<String, String>>> {
        WafCookieManager::with_db(self.db.clone())
            .get_valid(&provider.id)
            // 旧版本将独立的 CF 凭据存入普通键。专用 CF 键在后续合并时优先。
            .map(|cache| {
                cache.filter(|values| {
                    WafCookieManager::matches_challenge(provider, values)
                        || WafCookieManager::is_clearance(values)
                })
            })
            .map_err(|e| CheckinServiceError::Balance(e.to_string()))
    }

    /// CF cookies 缓存 key：使用 `cf-` 前缀区分 WAF cookies
    /// SQLite cache identity used for Cloudflare cookies on this local provider.
    pub fn cf_cache_key(provider_id: &str) -> String {
        ccr_db::database::repositories::checkin_repo::cf_cache_key(provider_id)
    }

    fn get_cached_cf_cookies(&self, provider_id: &str) -> Result<Option<HashMap<String, String>>> {
        let manager = WafCookieManager::with_db(self.db.clone());
        manager
            .get_valid(&Self::cf_cache_key(provider_id))
            .map(|cache| cache.filter(WafCookieManager::is_clearance))
            .map_err(|e| CheckinServiceError::Balance(e.to_string()))
    }

    /// Whether a rotated `new_api_refresh` cookie bound to this account exists on disk.
    pub fn is_session_renewed(
        checkin_dir: &std::path::Path,
        account: &crate::CheckinAccount,
    ) -> bool {
        refresh::is_session_renewed(checkin_dir, account)
    }

    /// Fetch public `/api/status` once to cache the site's `quota_per_unit` conversion factor.
    pub async fn probe_site_status(&self, provider: &CheckinProvider) -> Result<Option<f64>> {
        Ok(self.probe_site_status_info(provider).await?.quota_per_unit)
    }

    /// Fetch public `/api/status` metadata without sending user credentials.
    pub async fn probe_site_status_info(
        &self,
        provider: &CheckinProvider,
    ) -> Result<SiteStatusInfo> {
        let url = provider.endpoint_url("/api/status");
        let domain = provider.base_url.trim_end_matches('/');
        let request = apply_browser_headers(self.client.get(&url), domain)
            .header("X-Requested-With", "XMLHttpRequest")
            .build()
            .map_err(|_| CheckinServiceError::InvalidCredentials)?;
        let response = self
            .client
            .execute(request)
            .await
            .map_err(|e| CheckinServiceError::Network(e.to_string()))?;
        let status = response.status();
        let headers = response.headers().clone();
        let body = response
            .text()
            .await
            .map_err(|e| CheckinServiceError::Network(e.to_string()))?;
        if is_waf_challenge_response(status, &headers, &body) {
            return Err(CheckinServiceError::Api("WAF verification required".into()));
        }
        if is_cf_challenge(status, &body) {
            return Err(CheckinServiceError::Api(
                "Cloudflare verification required".into(),
            ));
        }
        if !status.is_success() {
            return Ok(SiteStatusInfo::default());
        }
        let Ok(json) = serde_json::from_str::<serde_json::Value>(&body) else {
            return Ok(SiteStatusInfo::default());
        };
        let quota_per_unit = positive_finite(&json["data"]["quota_per_unit"])
            .or_else(|| positive_finite(&json["quota_per_unit"]));
        let check_in_enabled = json["data"]["check_in_enabled"]
            .as_bool()
            .or_else(|| json["check_in_enabled"].as_bool());
        let checkin_enabled = json["data"]["checkin_enabled"]
            .as_bool()
            .or_else(|| json["checkin_enabled"].as_bool());
        if let Some(rate) = quota_per_unit {
            store_site_status_hint(&provider.base_url, |hint| hint.quota_per_unit = Some(rate));
        }
        Ok(SiteStatusInfo {
            quota_per_unit,
            check_in_enabled,
            checkin_enabled,
        })
    }

    /// Read-only probe determining whether a deployment speaks New API v1 or legacy routes.
    pub async fn probe_site_dialect(
        &self,
        provider: &CheckinProvider,
        credentials: &CookieCredentials,
    ) -> Result<SiteDialect> {
        if let Some(dialect) = resolve_site_dialect(provider) {
            store_site_status_hint(&provider.base_url, |hint| {
                hint.dialect = Some(dialect);
            });
            return Ok(dialect);
        }
        let cookies = self.request_cookies(provider, credentials)?;
        let reply = self
            .send_balance_request(
                &provider.endpoint_url("/api/user/checkin"),
                provider.base_url.trim_end_matches('/'),
                credentials,
                &cookie_header_string(&cookies),
            )
            .await?;
        if is_waf_challenge_response(reply.status, &reply.headers, &reply.body) {
            return Err(CheckinServiceError::Api("WAF verification required".into()));
        }
        if is_cf_challenge(reply.status, &reply.body) {
            return Err(CheckinServiceError::Api(
                "Cloudflare verification required".into(),
            ));
        }
        let dialect = if matches!(reply.status.as_u16(), 404 | 405) {
            SiteDialect::NewApiLegacy
        } else if reply.status.is_success() {
            let Ok(json) = serde_json::from_str::<serde_json::Value>(&reply.body) else {
                return Err(CheckinServiceError::Api(format!(
                    "HTTP {}: Could not determine check-in dialect.",
                    reply.status.as_u16()
                )));
            };
            if json["data"]["stats"].is_object() {
                SiteDialect::NewApiV1
            } else if is_wong_checkin_payload(&json) {
                SiteDialect::Wong
            } else {
                return Err(CheckinServiceError::Api(format!(
                    "HTTP {}: Could not determine check-in dialect.",
                    reply.status.as_u16()
                )));
            }
        } else {
            return Err(CheckinServiceError::Api(format!(
                "HTTP {}: Could not determine check-in dialect.",
                reply.status.as_u16()
            )));
        };
        store_site_status_hint(&provider.base_url, |hint| hint.dialect = Some(dialect));
        Ok(dialect)
    }

    async fn fetch_veloera_status(
        &self,
        provider: &CheckinProvider,
        credentials: &CookieCredentials,
        cookies: &HashMap<String, String>,
    ) -> Result<Option<bool>> {
        let reply = self
            .send_balance_request_for(
                &provider.endpoint_url("/api/user/check_in_status"),
                provider.base_url.trim_end_matches('/'),
                credentials,
                &cookie_header_string(cookies),
                user_header_name(provider),
            )
            .await?;
        if is_waf_challenge_response(reply.status, &reply.headers, &reply.body) {
            return Err(CheckinServiceError::Api("WAF verification required".into()));
        }
        if is_cf_challenge(reply.status, &reply.body) {
            return Err(CheckinServiceError::Api(
                "Cloudflare verification required".into(),
            ));
        }
        if matches!(reply.status.as_u16(), 401 | 403) {
            return Err(provider_response_error(
                reply.status,
                "Authorization denied",
                cookies,
            ));
        }
        if reply.status.is_server_error() || matches!(reply.status.as_u16(), 408 | 429) {
            return Err(CheckinServiceError::ProviderResponse {
                code: "temporary",
                message: "Veloera check-in status temporarily unavailable.".into(),
            });
        }
        if !reply.status.is_success() {
            return Err(provider_response_error(
                reply.status,
                "Veloera check-in status request failed",
                cookies,
            ));
        }
        let json = serde_json::from_str::<serde_json::Value>(&reply.body).map_err(|_| {
            CheckinServiceError::Api("Invalid Veloera check-in status response".into())
        })?;
        if let Some(site_user) = response_user(&json)?
            && credentials.has_api_user()
            && site_user != credentials.api_user
        {
            return Err(CheckinServiceError::InvalidCredentials);
        }
        if json["success"] == false {
            return Err(provider_response_error(
                reply.status,
                response_message(&json).unwrap_or("Veloera check-in status denied"),
                cookies,
            ));
        }
        veloera_checked_status(&json)
    }

    async fn fetch_wong_status(
        &self,
        provider: &CheckinProvider,
        credentials: &CookieCredentials,
        cookies: &HashMap<String, String>,
    ) -> Result<Option<bool>> {
        let reply = self
            .send_balance_request_for(
                &crate::builtin_providers::effective_checkin_url(provider),
                provider.base_url.trim_end_matches('/'),
                credentials,
                &cookie_header_string(cookies),
                user_header_name(provider),
            )
            .await?;
        if is_waf_challenge_response(reply.status, &reply.headers, &reply.body) {
            return Err(CheckinServiceError::Api("WAF verification required".into()));
        }
        if is_cf_challenge(reply.status, &reply.body) {
            return Err(CheckinServiceError::Api(
                "Cloudflare verification required".into(),
            ));
        }
        if matches!(reply.status.as_u16(), 401 | 403) {
            return Err(provider_response_error(
                reply.status,
                "Authorization denied",
                cookies,
            ));
        }
        if reply.status.is_server_error() || matches!(reply.status.as_u16(), 408 | 429) {
            return Err(CheckinServiceError::ProviderResponse {
                code: "temporary",
                message: "Wong check-in status temporarily unavailable.".into(),
            });
        }
        if !reply.status.is_success() {
            return Err(provider_response_error(
                reply.status,
                "Wong check-in status request failed",
                cookies,
            ));
        }
        let json = serde_json::from_str::<serde_json::Value>(&reply.body).map_err(|_| {
            CheckinServiceError::Api("Invalid Wong check-in status response".into())
        })?;
        if !json.get("data").is_some_and(serde_json::Value::is_object) {
            return Err(CheckinServiceError::Api(
                "Invalid Wong check-in status response".into(),
            ));
        }
        if let Some(site_user) = response_user(&json)?
            && credentials.has_api_user()
            && site_user != credentials.api_user
        {
            return Err(CheckinServiceError::InvalidCredentials);
        }
        if json["success"] == false {
            return Err(provider_response_error(
                reply.status,
                response_message(&json).unwrap_or("Wong check-in status denied"),
                cookies,
            ));
        }
        wong_checked_status(&json)
    }

    async fn send_balance_request(
        &self,
        url: &str,
        domain: &str,
        credentials: &CookieCredentials,
        cookie_string: &str,
    ) -> Result<HttpReply> {
        self.send_balance_request_for(url, domain, credentials, cookie_string, "new-api-user")
            .await
    }

    async fn send_balance_request_for(
        &self,
        url: &str,
        domain: &str,
        credentials: &CookieCredentials,
        cookie_string: &str,
        user_header: &str,
    ) -> Result<HttpReply> {
        let request = build_balance_request_with_user_header(
            &self.client,
            url,
            domain,
            credentials,
            cookie_string,
            user_header,
        );

        let request = request
            .build()
            .map_err(|_| CheckinServiceError::InvalidCredentials)?;
        let response = self
            .client
            .execute(request)
            .await
            .map_err(|e| CheckinServiceError::Network(e.to_string()))?;

        let status = response.status();
        let headers = response.headers().clone();
        let body_bytes = response.bytes().await.map_err(|error| {
            interrupted_read_denial(status)
                .map(CheckinServiceError::Api)
                .unwrap_or_else(|| CheckinServiceError::Network(error.to_string()))
        })?;
        let body = String::from_utf8_lossy(&body_bytes).to_string();

        Ok(HttpReply {
            status,
            headers,
            body,
        })
    }

    #[cfg(test)]
    async fn send_checkin_request(
        &self,
        url: &str,
        domain: &str,
        credentials: &CookieCredentials,
        cookie_string: &str,
        before_post: impl FnOnce() -> Result<()>,
    ) -> Result<HttpReply> {
        self.send_checkin_request_for(
            url,
            domain,
            credentials,
            cookie_string,
            "new-api-user",
            None,
            before_post,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn send_checkin_request_for(
        &self,
        url: &str,
        domain: &str,
        credentials: &CookieCredentials,
        cookie_string: &str,
        user_header: &str,
        body: Option<&'static str>,
        before_post: impl FnOnce() -> Result<()>,
    ) -> Result<HttpReply> {
        let request = build_checkin_request_with_user_header(
            &self.client,
            url,
            domain,
            credentials,
            cookie_string,
            user_header,
            body,
        );

        let request = request
            .build()
            .map_err(|_| CheckinServiceError::InvalidCredentials)?;
        before_post()?;
        let response = self
            .client
            .execute(request)
            .await
            .map_err(|e| CheckinServiceError::Network(e.to_string()))?;

        let status = response.status();
        let headers = response.headers().clone();
        let body_bytes = response
            .bytes()
            .await
            .map_err(|e| CheckinServiceError::Network(e.to_string()))?;
        let body = String::from_utf8_lossy(&body_bytes).to_string();

        Ok(HttpReply {
            status,
            headers,
            body,
        })
    }

    async fn fetch_user_info_probe(
        &self,
        provider: &CheckinProvider,
        credentials: &CookieCredentials,
        follow_up: bool,
    ) -> Result<Option<UserInfoProbe>> {
        if !crate::protocol::ProviderCapabilities::inspect(provider)
            .identity
            .available()
        {
            return Ok(None);
        }
        let dialect = resolve_site_dialect(provider);
        let is_veloera = dialect == Some(SiteDialect::Veloera);
        if is_veloera && !follow_up {
            match self.probe_site_status_info(provider).await {
                Ok(info) if info.check_in_enabled == Some(false) => {
                    return Err(checkin_disabled_error());
                }
                Err(e @ CheckinServiceError::Api(_))
                    if matches!(e.error_code(), "waf_blocked" | "cf_blocked") =>
                {
                    return Err(e);
                }
                _ => {}
            }
        }
        let url = provider.user_info_url();
        let domain = provider.base_url.trim_end_matches('/');
        let cookies = self.request_cookies(provider, credentials)?;
        let temporary = || CheckinServiceError::ProviderResponse {
            code: "temporary",
            message: "Preflight unavailable. No check-in submitted.".into(),
        };
        let reply = self
            .send_balance_request_for(
                &url,
                domain,
                credentials,
                &cookie_header_string(&cookies),
                user_header_name(provider),
            )
            .await
            .map_err(|e| {
                if matches!(e, CheckinServiceError::Network(_)) {
                    temporary()
                } else {
                    e
                }
            })?;
        if is_waf_challenge_response(reply.status, &reply.headers, &reply.body) {
            return Err(CheckinServiceError::Api("WAF verification required".into()));
        }
        if is_cf_challenge(reply.status, &reply.body) {
            return Err(CheckinServiceError::Api(
                "Cloudflare verification required".into(),
            ));
        }
        let json = serde_json::from_str::<serde_json::Value>(&reply.body)
            .unwrap_or(serde_json::Value::String(reply.body));
        if reply.status.is_server_error() || matches!(reply.status.as_u16(), 408 | 429) {
            return Err(
                evidence::read_denial(reply.status, &json, &cookies).unwrap_or_else(temporary)
            );
        }
        let mut probe = Self::validated_user_info(reply.status, &json, credentials, &cookies)?;
        if probe.checked_in_today.is_none()
            && is_veloera
            && let Some(checked) = self
                .fetch_veloera_status(provider, credentials, &cookies)
                .await?
        {
            probe.checked_in_today = Some(checked);
        } else if probe.checked_in_today.is_none()
            && dialect == Some(SiteDialect::Wong)
            && let Some(checked) = self
                .fetch_wong_status(provider, credentials, &cookies)
                .await?
        {
            probe.checked_in_today = Some(checked);
        }
        Ok(Some(probe))
    }

    fn validated_user_info(
        status: reqwest::StatusCode,
        json: &serde_json::Value,
        credentials: &CookieCredentials,
        cookies: &HashMap<String, String>,
    ) -> Result<UserInfoProbe> {
        let decision = evidence(status, json, false);
        if decision != Evidence::Accepted {
            if let Some(refusal) = evidence::read_denial(status, json, cookies) {
                return Err(refusal);
            }
            let message = response_message(json).unwrap_or("User information denied");
            return Err(decision.failure(status, message, cookies));
        }
        let probe = parse_user_info_probe(json)?;
        if credentials.has_api_user()
            && probe
                .site_user
                .as_ref()
                .is_some_and(|user| user != &credentials.api_user)
        {
            return Err(CheckinServiceError::InvalidCredentials);
        }
        Ok(probe)
    }

    fn request_cookies(
        &self,
        provider: &CheckinProvider,
        credentials: &CookieCredentials,
    ) -> Result<HashMap<String, String>> {
        let mut cookies = credentials.cookies.clone();
        if let Some(waf_cookies) = self.get_cached_waf_cookies(provider)? {
            cookies = merge_cookies(&cookies, &waf_cookies);
        }
        if let Some(cf_cookies) = self.get_cached_cf_cookies(&provider.id)? {
            cookies = merge_cookies(&cookies, &cf_cookies);
        }
        Ok(cookies)
    }
    async fn do_checkin(
        &self,
        provider: &CheckinProvider,
        credentials: &CookieCredentials,
        site_user: Option<&str>,
        account_id: &str,
        account_name: &str,
        before_post: impl FnOnce() -> Result<()>,
    ) -> Result<CheckinSuccessOutcome> {
        let url = crate::builtin_providers::effective_checkin_url(provider);

        let domain = provider.base_url.trim_end_matches('/');

        let cookies = self.request_cookies(provider, credentials)?;
        let cookie_string = cookie_header_string(&cookies);

        let dialect = resolve_site_dialect(provider);
        let body = (dialect == Some(SiteDialect::Wong)).then_some("{}");
        let reply = self
            .send_checkin_request_for(
                &url,
                domain,
                credentials,
                &cookie_string,
                user_header_name(provider),
                body,
                before_post,
            )
            .await?;
        let status = reply.status;
        let body = reply.body;

        tracing::info!(
            provider_id = %redact_provider_feedback(&provider.id),
            account_id = %redact_provider_feedback(account_id),
            account_name = %redact_provider_feedback(account_name),
            status = %status.as_u16(),
            content_kind = response_content_kind(&body),
            challenge = response_challenge_classification_with_headers(status, &reply.headers, &body),
            body_chars = response_body_chars(&body),
            "签到响应已接收"
        );

        // 站点回执不明确时，不能据此断言写请求未生效。
        let unknown = || CheckinServiceError::ProviderResponse {
            code: "result_unknown",
            message: "Check-in outcome unknown".into(),
        };
        if let Ok(data) = serde_json::from_str::<serde_json::Value>(&body) {
            let expected = credentials
                .has_api_user()
                .then_some(credentials.api_user.as_str())
                .or(site_user);
            if response_user(&data)
                .map_err(|_| unknown())?
                .as_deref()
                .is_some_and(|id| Some(id) != expected)
            {
                return Err(unknown());
            }
            let rate = cached_quota_per_unit(&provider.base_url).unwrap_or(QUOTA_TOKENS_PER_USD);
            if matches!(dialect, Some(SiteDialect::Veloera | SiteDialect::Wong))
                && (data["data"]["check_in_enabled"] == false || data["data"]["enabled"] == false)
            {
                return Err(checkin_disabled_error());
            }
            return match interpret_checkin_json_for_dialect(status, &data, rate, dialect) {
                CheckinOutcome::Success { message, reward } => Ok(CheckinSuccessOutcome {
                    status: CheckinStatus::Success,
                    message: safe_response_text(&message, &cookies),
                    reward: reward.map(|s| safe_reward(s, &cookies)),
                }),
                CheckinOutcome::AlreadyCheckedIn { message } => Ok(CheckinSuccessOutcome {
                    status: CheckinStatus::AlreadyCheckedIn,
                    message: safe_response_text(&message, &cookies),
                    reward: None,
                }),
                CheckinOutcome::Failed { message, reason } => {
                    Err(reason.failure(status, &message, &cookies))
                }
                CheckinOutcome::Unconfirmed => Err(unknown()),
            };
        }
        if is_waf_challenge_response(status, &reply.headers, &body) {
            return Err(CheckinServiceError::Api("WAF verification required".into()));
        }
        if is_cf_challenge(status, &body) {
            return Err(CheckinServiceError::Api(
                "Cloudflare verification required".into(),
            ));
        }
        if matches!(status.as_u16(), 401 | 403) {
            return Err(provider_response_error(
                status,
                "Authorization denied",
                &cookies,
            ));
        }
        if status.is_success()
            && (body.trim().eq_ignore_ascii_case("success")
                || matches!(body.trim(), "成功" | "签到成功"))
        {
            Ok(CheckinSuccessOutcome {
                status: CheckinStatus::Success,
                message: "签到成功".to_string(),
                reward: None,
            })
        } else {
            Err(unknown())
        }
    }
    /// Fetch and persist an account balance.
    pub async fn query_balance(&self, account_id: &str) -> Result<BalanceSnapshot> {
        self.query_balance_after(account_id, &BalanceIdentity::default())
            .await
    }

    /// Also reject a conflicting user ID observed during check-in, even with cookie-only auth.
    pub async fn query_balance_after(
        &self,
        account_id: &str,
        identity: &BalanceIdentity,
    ) -> Result<BalanceSnapshot> {
        let balance_manager = BalanceManager::with_db(self.db.clone());
        let (account, provider) = self.request_target(account_id)?;
        if !self.authorized(account_id, true)?
            || !account.enabled
            || !provider.enabled
            || !crate::protocol::ProviderCapabilities::inspect(&provider)
                .balance
                .available()
        {
            return Err(CheckinServiceError::Provider(
                "Balance query unavailable".into(),
            ));
        }

        // Tauri 直接传入账户 ID。请求发出前也要固定本次读取的身份，响应落库时再核对。
        let admitted = match self.pinned_account.as_ref() {
            Some(identity) => identity.clone(),
            None => {
                let identity = AccountIdentity::capture(&account, Some(&provider));
                AccountManager::with_db(&self.checkin_dir, self.db.clone())
                    .admitted_account(account_id, &identity)
                    .map_err(|_| {
                        CheckinServiceError::Account("Confirmed account changed".into())
                    })?;
                identity
            }
        };
        let snapshot = if crate::access::uses_token(&account) {
            self.token_session(&account, &provider)?
                .balance(account_id)
                .await?
        } else if super::sub2api::is_sub2api_provider(&provider) {
            let credentials = credentials_for(&self.checkin_dir, &account)?;
            let challenge = self.challenge_cookie_header(&provider)?;
            super::sub2api::Sub2ApiSession::from_credentials(
                &provider,
                &credentials,
                challenge,
                self.proxy_url.as_deref(),
            )?
            .balance(account_id, identity.user.as_deref())
            .await?
        } else {
            let credentials = credentials_for(&self.checkin_dir, &account)?;
            match self
                .refresh_session(&account, &provider, &credentials)
                .await?
            {
                // New API v1 会话走 Bearer 路由，余额沿用令牌的原始额度单位。
                // 缓存 JWT 遇到 401 时仅驱逐并刷新重试这一次只读查询。
                Some(session) => match session.balance(account_id).await {
                    Err(error) if session.from_cache && error.error_code() == "token_invalid" => {
                        refresh::evict_cached_jwt(&self.checkin_dir, &account);
                        match self
                            .refresh_session(&account, &provider, &credentials)
                            .await?
                        {
                            Some(fresh) => fresh.balance(account_id).await?,
                            None => return Err(error),
                        }
                    }
                    result => result?,
                },
                None => {
                    self.do_query_balance(
                        &provider,
                        &credentials,
                        identity,
                        account_id,
                        &redact_provider_feedback(&account.name),
                    )
                    .await?
                }
            }
        };

        balance_manager
            .save_refresh(&snapshot, &admitted)
            .map_err(|e| CheckinServiceError::Balance(e.to_string()))?;

        Ok(snapshot)
    }

    /// 执行余额查询 HTTP 请求（使用 Cookie 认证）
    async fn do_query_balance(
        &self,
        provider: &CheckinProvider,
        credentials: &CookieCredentials,
        identity: &BalanceIdentity,
        account_id: &str,
        account_name: &str,
    ) -> Result<BalanceSnapshot> {
        let url = provider.balance_url();

        let domain = provider.base_url.trim_end_matches('/');

        let logged_provider = redact_provider_feedback(&provider.id);
        let logged_account = redact_provider_feedback(account_id);
        tracing::debug!(provider_id = %logged_provider, account_id = %logged_account, "正在查询余额");

        let mut cookies = credentials.cookies.clone();
        if let Some(waf_cookies) = self.get_cached_waf_cookies(provider)? {
            cookies = merge_cookies(&cookies, &waf_cookies);
        }
        if let Some(cf_cookies) = self.get_cached_cf_cookies(&provider.id)? {
            cookies = merge_cookies(&cookies, &cf_cookies);
        }
        let cookie_string = cookie_header_string(&cookies);

        let reply = self
            .send_balance_request(&url, domain, credentials, &cookie_string)
            .await?;
        let status = reply.status;
        let headers = reply.headers;
        let body = reply.body;

        tracing::info!(
            provider_id = %logged_provider,
            account_id = %logged_account,
            account_name,
            status = %status.as_u16(),
            content_kind = response_content_kind(&body),
            challenge = response_challenge_classification_with_headers(status, &headers, &body),
            body_chars = response_body_chars(&body),
            "余额响应已接收"
        );

        // WAF/CF cookie 的获取由前端 WebView 补救（open_waf_login）独占负责；
        // 此处仅复用已合并的缓存 cookie 直连，挑战仍在则下方映射为错误。

        if !status.is_success() {
            if is_waf_challenge_response(status, &headers, &body) {
                return Err(CheckinServiceError::Api(
                    "检测到 WAF 挑战页面，已尝试自动获取 WAF cookies 但仍失败。请检查代理/出口是否一致，或稍后重试。"
                        .to_string(),
                ));
            }

            if is_cf_challenge(status, &body) {
                return Err(CheckinServiceError::Api(
                    "检测到 Cloudflare 挑战页面，已尝试自动获取 cf_clearance 但仍失败。请检查网络环境，或在有 GUI 的环境中重试。"
                        .to_string(),
                ));
            }

            return Err(CheckinServiceError::Api(format!(
                "余额请求失败（HTTP {status}）"
            )));
        }

        if is_waf_challenge_response(status, &headers, &body) {
            return Err(CheckinServiceError::Api(
                "检测到 WAF 挑战页面，已尝试自动获取 WAF cookies 但仍失败。请检查代理/出口是否一致，或稍后重试。"
                    .to_string(),
            ));
        }

        // 运行时 CF 检测对成功状态码同样生效（200 + HTML 挑战页）
        if is_cf_challenge(status, &body) {
            return Err(CheckinServiceError::Api(
                "检测到 Cloudflare 挑战页面（响应为 HTML），已尝试自动获取 cf_clearance 但仍失败。请检查网络环境，或在有 GUI 的环境中重试。"
                    .to_string(),
            ));
        }

        let data: serde_json::Value = serde_json::from_str(&body).map_err(|e| {
            tracing::warn!(
                provider_id = %logged_provider,
                account_id = %logged_account,
                account_name,
                status = %status.as_u16(),
                content_kind = response_content_kind(&body),
                challenge = response_challenge_classification_with_headers(status, &headers, &body),
                body_chars = response_body_chars(&body),
                error = %e,
                "余额响应不是合法 JSON"
            );
            CheckinServiceError::Api(format!("无法解析余额响应: {}", e))
        })?;

        let probe = Self::validated_user_info(status, &data, credentials, &cookies)?;
        if let (Some(expected), Some(actual)) = (&identity.user, &probe.site_user)
            && expected != actual
        {
            return Err(CheckinServiceError::InvalidCredentials);
        }
        if data["data"].is_null() {
            let error_msg = data["message"]
                .as_str()
                .or_else(|| data["msg"].as_str())
                .unwrap_or("API 响应缺少 'data' 字段");
            return Err(provider_response_error(
                status,
                &format!("{error_msg}: API 响应缺少余额数据"),
                &cookies,
            ));
        }

        // 兼容协议默认以美元计。显式单位必须可识别且内外一致，不能把未知币种当美元。
        let mut currency = None;
        for raw in [data["data"].get("currency"), data.get("currency")]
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
        let currency = currency.unwrap_or("USD");
        let quota_bytes = data["data"]["quota"]
            .as_f64()
            .or_else(|| data["quota"].as_f64());

        let used_quota_bytes = data["data"]["used_quota"]
            .as_f64()
            .or_else(|| data["used_quota"].as_f64());

        if let (Some(quota), Some(used_quota)) = (quota_bytes, used_quota_bytes) {
            if currency != "USD" {
                return Err(BalanceUnitError::Conversion.into());
            }
            let rate = positive_finite(&data["data"]["quota_per_unit"])
                .or_else(|| positive_finite(&data["quota_per_unit"]))
                .or_else(|| cached_quota_per_unit(&provider.base_url))
                .unwrap_or(QUOTA_TOKENS_PER_USD);
            // 阈值比较和快照保留原始换算精度，仅展示时才按需舍入。
            let current_balance = quota / rate;
            let total_consumed = used_quota / rate;
            let total_quota = current_balance + total_consumed;

            tracing::debug!(
                provider_id = %logged_provider,
                account_id = %logged_account,
                account_name,
                total_quota,
                used_quota = total_consumed,
                remaining_quota = current_balance,
                currency = "USD",
                "余额响应已解析为 quota/used_quota 形式"
            );

            return Ok(BalanceSnapshot::new(
                account_id.to_string(),
                total_quota,
                total_consumed,
                current_balance,
                "USD".to_string(),
            ));
        }

        if let Some(balance) = data["data"]["balance"]
            .as_f64()
            .or(data["balance"].as_f64())
        {
            tracing::debug!(
                provider_id = %logged_provider,
                account_id = %logged_account,
                account_name,
                total_quota = balance,
                used_quota = 0.0,
                remaining_quota = balance,
                currency,
                "余额响应已解析为 balance 形式"
            );

            return Ok(BalanceSnapshot::new(
                account_id.to_string(),
                balance,
                0.0,
                balance,
                currency.to_owned(),
            ));
        }

        Err(CheckinServiceError::Api(
            "无法解析余额响应，缺少 quota/used_quota/balance 字段。".into(),
        ))
    }

    /// 批量签到（同站点串行，异站点并发，最多 5 个同时）
    pub async fn batch_checkin(&self, account_ids: &[String]) -> Vec<CheckinExecutionResult> {
        use std::sync::Arc;
        use tokio::sync::{Mutex, Semaphore};

        let semaphore = Arc::new(Semaphore::new(5));
        let account_manager = AccountManager::with_db(&self.checkin_dir, self.db.clone());
        let mut site_locks: HashMap<String, Arc<Mutex<()>>> = HashMap::new();
        let futures: Vec<_> = account_ids
            .iter()
            .map(|account_id| {
                let site_key = account_manager
                    .get(account_id)
                    .map(|account| account.provider_id)
                    .unwrap_or_else(|_| account_id.clone());
                let site_lock = site_locks
                    .entry(site_key)
                    .or_insert_with(|| Arc::new(Mutex::new(())))
                    .clone();
                let sem = semaphore.clone();
                let id = account_id.clone();
                let client = self.client.clone();
                let checkin_dir = self.checkin_dir.clone();
                let proxy_url = self.proxy_url.clone();
                let db = self.db.clone();
                async move {
                    // 先拿同站锁再占全局槽位，避免同站多账号堵死其他站点的并发度。
                    let _site_guard = site_lock.lock().await;
                    let _permit = sem.acquire().await.expect("semaphore closed");
                    let svc = CheckinService {
                        db,
                        schedule: self.schedule.clone(),
                        clock: self.clock.clone(),
                        pinned_provider: self.pinned_provider.clone(),
                        pinned_account: self.pinned_account.clone(),
                        checkin_dir,
                        client,
                        proxy_url,
                    };
                    match svc.checkin(&id).await {
                        Ok(r) => r,
                        Err(e) => CheckinExecutionResult {
                            account_id: id,
                            account_name: "Unknown".to_string(),
                            provider_name: "Unknown".to_string(),
                            status: CheckinStatus::Failed,
                            message: Some(e.to_string()),
                            error_code: Some(e.error_code().to_string()),
                            skip_reason: None,
                            reward: None,
                            balance: None,
                        },
                    }
                }
            })
            .collect();

        futures::future::join_all(futures).await
    }

    /// 签到所有启用的账号
    pub async fn checkin_all(&self) -> Vec<CheckinExecutionResult> {
        let account_manager = AccountManager::with_db(&self.checkin_dir, self.db.clone());

        let enabled_accounts = match account_manager.get_enabled_accounts() {
            Ok(accounts) => accounts,
            Err(e) => {
                tracing::error!("Failed to get enabled accounts: {}", e);
                return vec![];
            }
        };

        let account_ids: Vec<String> = enabled_accounts.iter().map(|a| a.id.clone()).collect();
        self.batch_checkin(&account_ids).await
    }

    /// 获取账号签到记录
    #[allow(dead_code)]
    pub fn get_checkin_records(
        &self,
        account_id: &str,
        limit: Option<usize>,
    ) -> Result<CheckinRecordsResponse> {
        let record_manager = RecordManager::with_db(self.db.clone());
        record_manager
            .get_by_account(account_id, limit)
            .map_err(|e| CheckinServiceError::Record(e.to_string()))
    }

    /// 获取所有签到记录
    #[allow(dead_code)]
    pub fn get_all_records(&self, limit: Option<usize>) -> Result<CheckinRecordsResponse> {
        let record_manager = RecordManager::with_db(self.db.clone());
        record_manager
            .get_all(limit)
            .map_err(|e| CheckinServiceError::Record(e.to_string()))
    }

    /// 获取账号余额历史
    pub fn get_balance_history(
        &self,
        account_id: &str,
        limit: Option<usize>,
    ) -> Result<BalanceHistoryResponse> {
        let balance_manager = BalanceManager::with_db(self.db.clone());
        balance_manager
            .get_history(account_id, limit)
            .map_err(|e| CheckinServiceError::Balance(e.to_string()))
    }

    /// 获取账号最新余额
    #[allow(dead_code)]
    pub fn get_latest_balance(&self, account_id: &str) -> Result<Option<BalanceSnapshot>> {
        let balance_manager = BalanceManager::with_db(self.db.clone());
        balance_manager
            .get_latest(account_id)
            .map_err(|e| CheckinServiceError::Balance(e.to_string()))
    }

    /// 获取账号 Dashboard 聚合数据
    pub fn get_account_dashboard(
        &self,
        account_id: &str,
        year: i32,
        month: u32,
        days: u32,
    ) -> Result<CheckinAccountDashboardResponse> {
        let account_manager = AccountManager::with_db(&self.checkin_dir, self.db.clone());
        let balance_manager = BalanceManager::with_db(self.db.clone());

        let account = account_manager
            .get(account_id)
            .map_err(|e| CheckinServiceError::Account(e.to_string()))?;

        let provider = self.provider(&account.provider_id)?;

        let latest_balance = balance_manager
            .get_latest(account_id)
            .map_err(|e| CheckinServiceError::Balance(e.to_string()))?;

        let dashboard_account = CheckinDashboardAccount {
            id: account.id.clone(),
            name: account.name.clone(),
            provider_id: account.provider_id.clone(),
            provider_name: provider.name.clone(),
            enabled: account.enabled,
            last_checkin_at: account.last_checkin_at,
            last_balance_check_at: account.last_balance_check_at,
            latest_balance: latest_balance.as_ref().map(|s| s.remaining_quota),
            balance_currency: latest_balance.as_ref().map(|s| s.currency.clone()),
            total_quota: latest_balance.as_ref().map(|s| s.total_quota),
            used_quota: latest_balance.as_ref().map(|s| s.used_quota),
            remaining_quota: latest_balance.as_ref().map(|s| s.remaining_quota),
        };

        let snapshots = balance_manager
            .list_by_account(account_id)
            .map_err(|e| CheckinServiceError::Balance(e.to_string()))?;

        // 签到和奖励只看回执，不能把充值或额度单位变更计作奖励。
        let record_manager = RecordManager::with_db(self.db.clone());
        let record_resp = record_manager
            .get_by_account(account_id, None)
            .map_err(|e| CheckinServiceError::Record(e.to_string()))?;

        let daily_summaries = build_daily_summaries(&snapshots);
        let daily_checkins = build_daily_checkins(&record_resp.records);
        let streak = compute_streak(&daily_checkins);
        let calendar = build_calendar(account_id, year, month, &daily_checkins, &daily_summaries)?;
        let trend = build_trend(account_id, days, &daily_checkins, &daily_summaries)?;

        Ok(CheckinAccountDashboardResponse {
            account: dashboard_account,
            streak,
            calendar,
            trend,
        })
    }

    /// Read enabled accounts and today's attempts in one snapshot.
    pub fn get_today_stats(&self) -> Result<TodayCheckinStats> {
        let stats = self.db.with_connection(|conn| {
            let tx = conn.unchecked_transaction()?;
            crate::TodayStats::read_for_site(&tx, self.clock.now(), self.clock.reset.as_ref())
        })?;
        Ok(TodayCheckinStats {
            total_accounts: stats.total,
            checked_in: stats.checked_in,
            not_checked_in: stats.not_checked_in,
            failed: stats.failed,
            pending_confirmation: stats.pending_confirmation,
            skipped: stats.skipped,
        })
    }

    fn enrollment_credentials(
        cookies: &ccr_core::Secret,
        api_user: &str,
    ) -> Result<CookieCredentials> {
        let values = CookieCredentials::from_json(cookies.expose(), api_user.to_owned())
            .map_err(|_| CheckinServiceError::InvalidCredentials)?;
        // 保留站点用户标识的可选字符串格式，每个字段只能组成一个请求头值。
        if !api_user.bytes().all(|b| b.is_ascii_graphic())
            || crate::access::contains_token(api_user)
            || values.cookies.is_empty()
            || crate::access::cookies_contain_token(&values.cookies)
            || values.cookies.iter().any(|(name, value)| {
                reqwest::header::HeaderName::from_bytes(name.as_bytes()).is_err()
                    || value.is_empty()
                    || !value.bytes().all(|b| b.is_ascii_graphic() && b != b';')
            })
        {
            return Err(CheckinServiceError::InvalidCredentials);
        }
        Ok(values)
    }

    /// Validate enrollment inputs locally, including when the user skips testing.
    pub fn validate_enrollment(cookies: &ccr_core::Secret, api_user: &str) -> Result<()> {
        Self::enrollment_credentials(cookies, api_user).map(|_| ())
    }

    /// Check an unsaved cookie against the pinned provider only. Never open storage,
    /// merge a prior session, or expose any other field of the provider response.
    pub async fn test_enrollment(
        &self,
        cookies: &ccr_core::Secret,
        api_user: &str,
    ) -> Result<Option<u64>> {
        let provider = self
            .pinned_provider
            .as_deref()
            .filter(|p| {
                p.enabled
                    && crate::protocol::ProviderCapabilities::inspect(p)
                        .identity
                        .available()
            })
            .ok_or_else(|| CheckinServiceError::Provider("Identity test unavailable".into()))?;
        if super::sub2api::is_sub2api_provider(provider) {
            let credentials = super::sub2api::enrollment_credentials(cookies, api_user)?;
            let profile = super::sub2api::Sub2ApiSession::from_credentials(
                provider,
                &credentials,
                None,
                self.proxy_url.as_deref(),
            )?
            .profile()
            .await?;
            return Ok(profile.user_id_u64());
        }
        let credentials = Self::enrollment_credentials(cookies, api_user)?;
        // 刷新 Cookie 每次使用都会轮换；未保存时测试会让待保存的值作废。
        if refresh::has_refresh(&credentials) {
            return Err(CheckinServiceError::Provider(
                "Identity test unavailable for refresh sessions".into(),
            ));
        }
        let reply = self
            .send_balance_request(
                &provider.user_info_url(),
                provider.base_url.trim_end_matches('/'),
                &credentials,
                &cookie_header_string(&credentials.cookies),
            )
            .await?;
        identity_challenge_response(reply.status, &reply.headers, &reply.body)?;
        if reply.status.is_server_error() || matches!(reply.status.as_u16(), 408 | 429) {
            return Err(CheckinServiceError::ProviderResponse {
                code: "temporary",
                message: "Identity test temporarily unavailable.".into(),
            });
        }
        Ok(Self::confirmed_user(
            reply.status,
            &reply.body,
            &credentials,
        ))
    }

    /// 测试账号连接
    pub async fn test_connection(&self, account_id: &str) -> Result<bool> {
        self.test_connection_for_recovery(account_id, None).await
    }

    /// Check the original site user and bind an explicit manual review to the next probe.
    pub async fn test_connection_for_recovery(
        &self,
        account_id: &str,
        recovery: Option<&mut crate::record_manager::Recovery>,
    ) -> Result<bool> {
        let (account, provider) = self.request_target(account_id)?;
        if !provider.enabled
            || !crate::protocol::ProviderCapabilities::inspect(&provider)
                .identity
                .available()
        {
            return Err(CheckinServiceError::Provider(
                "Identity test unavailable".into(),
            ));
        }

        if crate::access::uses_token(&account) {
            self.token_session(&account, &provider)?.profile().await?;
            self.request_target(account_id)?;
            return Ok(true);
        }
        if super::sub2api::is_sub2api_provider(&provider) {
            let credentials = credentials_for(&self.checkin_dir, &account)?;
            let challenge = self.challenge_cookie_header(&provider)?;
            let profile = super::sub2api::Sub2ApiSession::from_credentials(
                &provider,
                &credentials,
                challenge,
                self.proxy_url.as_deref(),
            )?
            .profile()
            .await?;
            self.request_target(account_id)?;
            return Ok(recovery.is_none_or(|attempt| {
                let identity = AccountIdentity::capture(&account, Some(&provider));
                attempt.review_cookie_user(&identity, &profile.user_id)
            }));
        }
        let credentials = credentials_for(&self.checkin_dir, &account)?;
        if let Some(session) = self
            .refresh_session(&account, &provider, &credentials)
            .await?
        {
            let user = match session.profile().await {
                Ok(_) => session.user.clone(),
                Err(error) if session.from_cache && error.error_code() == "token_invalid" => {
                    refresh::evict_cached_jwt(&self.checkin_dir, &account);
                    let fresh = self
                        .refresh_session(&account, &provider, &credentials)
                        .await?
                        .ok_or(error)?;
                    fresh.profile().await?;
                    fresh.user.clone()
                }
                Err(error) => return Err(error),
            };
            self.request_target(account_id)?;
            return Ok(recovery.is_none_or(|attempt| {
                let identity = AccountIdentity::capture(&account, Some(&provider));
                attempt.review_cookie_user(&identity, &user)
            }));
        }

        let url = provider.user_info_url();

        let domain = provider.base_url.trim_end_matches('/');

        let mut cookies = credentials.cookies.clone();
        if let Some(waf_cookies) = self.get_cached_waf_cookies(&provider)? {
            cookies = merge_cookies(&cookies, &waf_cookies);
        }
        if let Some(cf_cookies) = self.get_cached_cf_cookies(&provider.id)? {
            cookies = merge_cookies(&cookies, &cf_cookies);
        }
        let cookie_string = cookie_header_string(&cookies);

        let reply = self
            .send_balance_request(&url, domain, &credentials, &cookie_string)
            .await?;

        identity_challenge_response(reply.status, &reply.headers, &reply.body)?;
        let Some(user) = Self::confirmed_user(reply.status, &reply.body, &credentials) else {
            return Ok(false);
        };
        Ok(recovery.is_none_or(|attempt| {
            let identity = AccountIdentity::capture(&account, Some(&provider));
            attempt.review_cookie_user(&identity, &user.to_string())
        }))
    }

    /// 使用已缓存的 WAF cookies 访问用户信息接口，验证 cookie 是否真实可用。
    ///
    /// 该方法不刷新 cookies，不写入余额历史，也不更新账号时间戳；用于 UI 自动补救重试前的轻量验证。
    pub async fn validate_cached_waf_access(
        &self,
        account_id: &str,
    ) -> Result<WafCookieValidationResult> {
        let (account, provider) = self.request_target(account_id)?;
        if crate::access::uses_token(&account) {
            return Err(CheckinServiceError::Provider(
                "Cached WAF validation requires cookie credentials".into(),
            ));
        }

        if !provider.enabled
            || !crate::protocol::ProviderCapabilities::inspect(&provider)
                .identity
                .available()
        {
            return Err(CheckinServiceError::Provider(
                "Verification unavailable".into(),
            ));
        }
        let cached_waf_cookies = self.get_cached_waf_cookies(&provider)?;
        let cached_cf_cookies = self.get_cached_cf_cookies(&provider.id)?;
        if cached_waf_cookies.as_ref().is_none_or(HashMap::is_empty)
            && cached_cf_cookies.as_ref().is_none_or(HashMap::is_empty)
        {
            return Ok(WafCookieValidationResult {
                account_id: account.id,
                provider_id: provider.id,
                provider_name: provider.name,
                success: false,
                status_code: None,
                challenge: "none".to_string(),
                message: "没有可用的 WAF Cookie 缓存".to_string(),
            });
        }

        let credentials = credentials_for(&self.checkin_dir, &account)?;

        let validation_path = WafCookieManager::policy_for_provider(&provider)
            .and_then(|policy| policy.validation_path)
            .unwrap_or_else(|| provider.user_info_path.clone());
        let url = provider.endpoint_url(&validation_path);
        let domain = provider.base_url.trim_end_matches('/');

        let mut cookies = credentials.cookies.clone();
        if let Some(waf_cookies) = cached_waf_cookies {
            cookies = merge_cookies(&cookies, &waf_cookies);
        }
        if let Some(cf_cookies) = cached_cf_cookies {
            cookies = merge_cookies(&cookies, &cf_cookies);
        }
        let cookie_string = cookie_header_string(&cookies);

        let reply = self
            .send_balance_request(&url, domain, &credentials, &cookie_string)
            .await?;
        let status = reply.status;
        let headers = reply.headers;
        let body = reply.body;

        let challenge = response_challenge_classification_with_headers(status, &headers, &body);
        let success = status.is_success()
            && !is_waf_challenge_response(status, &headers, &body)
            && !is_cf_challenge(status, &body)
            && serde_json::from_str::<serde_json::Value>(&body)
                .is_ok_and(|json| json["success"] == true && !explicitly_denied(&json));
        let message = if success {
            "WAF Cookie 验证通过".to_string()
        } else if challenge == "waf" {
            "仍返回 WAF 挑战页，请确认网页登录与签到请求使用同一代理/出口".to_string()
        } else if challenge == "cf" {
            "仍返回 Cloudflare 挑战页，请在有 GUI 的环境中获取 cf_clearance".to_string()
        } else if !status.is_success() {
            format!("验证接口返回 HTTP {}", status.as_u16())
        } else {
            "验证接口返回非预期响应".to_string()
        };

        tracing::info!(
            provider_id = %redact_provider_feedback(&provider.id),
            account_id = %redact_provider_feedback(&account.id),
            status = %status.as_u16(),
            challenge,
            success,
            body_chars = response_body_chars(&body),
            "WAF Cookie 验证完成"
        );

        Ok(WafCookieValidationResult {
            account_id: account.id,
            provider_id: provider.id,
            provider_name: provider.name,
            success,
            status_code: Some(status.as_u16()),
            challenge: challenge.to_string(),
            message,
        })
    }
}

fn build_daily_summaries(snapshots: &[BalanceSnapshot]) -> Vec<DailySummary> {
    let mut latest_by_day: HashMap<NaiveDate, BalanceSnapshot> = HashMap::new();

    for snapshot in snapshots {
        let date = snapshot.recorded_at.date_naive();
        let replace = match latest_by_day.get(&date) {
            Some(existing) => snapshot.recorded_at > existing.recorded_at,
            None => true,
        };

        if replace {
            latest_by_day.insert(date, snapshot.clone());
        }
    }

    let mut daily: Vec<DailySummary> = latest_by_day
        .into_iter()
        .map(|(date, snapshot)| DailySummary {
            date,
            total_quota: snapshot.total_quota,
            used_quota: snapshot.used_quota,
            remaining_quota: snapshot.remaining_quota,
        })
        .collect();

    daily.sort_by_key(|entry| entry.date);
    daily
}

#[derive(Debug, Clone)]
struct DailyCheckin {
    /// 该日至少存在一条 success / already_checked_in 记录
    checked_in: bool,
    /// 旧版日历和趋势没有单位字段，站点原始额度只在带单位的历史记录里显示。
    reward_amount: Option<f64>,
}

/// 按本地日期聚合签到记录。
/// - `checked_in` = 任一条 `status == Success || AlreadyCheckedIn`
/// - `reward_amount` 只取成功回执的明确奖励，排除历史推断值与重复签到。
fn build_daily_checkins(records: &[CheckinRecordInfo]) -> BTreeMap<NaiveDate, DailyCheckin> {
    let mut result: BTreeMap<NaiveDate, DailyCheckin> = BTreeMap::new();

    for record in records {
        let is_checked_in = matches!(
            record.status,
            CheckinStatus::Success | CheckinStatus::AlreadyCheckedIn
        );
        if !is_checked_in {
            continue;
        }

        let date = record.checked_in_at.with_timezone(&Local).date_naive();

        let candidate = record
            .reward
            .as_deref()
            .filter(|reward| {
                record.status == CheckinStatus::Success
                    && !reward.contains("余额差推断")
                    && !reward.contains("quota · ")
            })
            .and_then(parse_reward_amount);
        let entry = result.entry(date).or_insert(DailyCheckin {
            checked_in: true,
            reward_amount: None,
        });
        entry.checked_in = true;
        entry.reward_amount = match (entry.reward_amount, candidate) {
            (Some(a), Some(b)) if b > a => Some(b),
            (Some(a), _) => Some(a),
            (None, other) => other,
        };
    }

    result
}

/// 解析 reward 字串中的带符号数字前缀。
/// 例如 `"+10 积分" → 10.0`、`"+$2.50" → 2.50`、`"+2美元" → 2.0`、`"+1天" → 1.0`。
fn parse_reward_amount(reward: &str) -> Option<f64> {
    let trimmed = reward.trim();
    // 旧库可能把令牌存进奖励。先排除整条，不能把其中数字提取到日历和趋势。
    if trimmed.is_empty() || crate::access::contains_token(trimmed) {
        return None;
    }

    let mut iter = trimmed.chars().peekable();
    let mut buf = String::new();

    if matches!(iter.peek(), Some('+') | Some('-')) {
        buf.push(iter.next()?);
    }
    // 跳过货币符号 / 空格等非数字前缀
    while let Some(&c) = iter.peek() {
        if c.is_ascii_digit() || c == '.' {
            break;
        }
        iter.next();
    }

    let mut saw_digit = false;
    let mut saw_dot = false;
    while let Some(&c) = iter.peek() {
        if c.is_ascii_digit() {
            buf.push(c);
            saw_digit = true;
            iter.next();
        } else if c == '.' && !saw_dot {
            buf.push(c);
            saw_dot = true;
            iter.next();
        } else {
            break;
        }
    }

    if !saw_digit {
        return None;
    }
    buf.parse::<f64>().ok()
}

fn compute_streak(daily_checkins: &BTreeMap<NaiveDate, DailyCheckin>) -> CheckinDashboardStreak {
    let mut longest_streak = 0u32;
    let mut total_check_in_days = 0u32;
    let mut last_check_in_date: Option<NaiveDate> = None;
    let mut running_streak = 0u32;

    for (date, day) in daily_checkins {
        if !day.checked_in {
            continue;
        }
        total_check_in_days += 1;
        running_streak = match last_check_in_date {
            Some(prev) if date.signed_duration_since(prev).num_days() == 1 => running_streak + 1,
            _ => 1,
        };
        longest_streak = longest_streak.max(running_streak);
        last_check_in_date = Some(*date);
    }

    // 当前连续仅当最后签到发生在今天或昨天（本地日）时延续
    let current_streak = match last_check_in_date {
        Some(last) => {
            let today = Local::now().date_naive();
            let gap = today.signed_duration_since(last).num_days();
            if (0..=1).contains(&gap) {
                running_streak
            } else {
                0
            }
        }
        None => 0,
    };

    CheckinDashboardStreak {
        current_streak,
        longest_streak,
        total_check_in_days,
        last_check_in_date: last_check_in_date.map(|d| d.format("%Y-%m-%d").to_string()),
    }
}

fn build_calendar(
    account_id: &str,
    year: i32,
    month: u32,
    daily_checkins: &BTreeMap<NaiveDate, DailyCheckin>,
    daily_summaries: &[DailySummary],
) -> Result<CheckinDashboardCalendar> {
    let _first_day = NaiveDate::from_ymd_opt(year, month, 1)
        .ok_or_else(|| CheckinServiceError::Api("Invalid month".to_string()))?;

    let first_day_next_month = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1)
    };

    let last_day = first_day_next_month
        .and_then(|d| d.pred_opt())
        .ok_or_else(|| CheckinServiceError::Api("Invalid month".to_string()))?;

    let total_days = last_day.day();

    let summary_map: HashMap<NaiveDate, &DailySummary> =
        daily_summaries.iter().map(|s| (s.date, s)).collect();

    let today = Local::now().date_naive();

    let mut days = Vec::with_capacity(total_days as usize);
    let mut checked_in_days = 0u32;
    let mut total_quota_increment = 0.0;
    let mut days_up_to_today = 0u32;

    for day in 1..=total_days {
        let date = NaiveDate::from_ymd_opt(year, month, day)
            .ok_or_else(|| CheckinServiceError::Api("Invalid date".to_string()))?;
        let date_str = date.format("%Y-%m-%d").to_string();

        let daily_checkin = daily_checkins.get(&date);
        let summary = summary_map.get(&date).copied();

        let is_checked_in = daily_checkin.map(|d| d.checked_in).unwrap_or(false);
        let reward_amount = daily_checkin.and_then(|d| d.reward_amount);

        if date <= today {
            days_up_to_today += 1;
        }
        if is_checked_in {
            checked_in_days += 1;
            if let Some(inc) = reward_amount {
                total_quota_increment += inc;
            }
        }

        let (current_balance, total_consumed, total_quota) = summary
            .map(|s| (s.remaining_quota, s.used_quota, s.total_quota))
            .unwrap_or((0.0, 0.0, 0.0));

        days.push(CheckinDashboardDay {
            date: date_str,
            is_checked_in,
            income_increment: reward_amount,
            reward_amount,
            current_balance,
            total_consumed,
            total_quota,
        });
    }

    // 签到率：当前月以 "本月已到今天为止的天数" 作分母，避免月底前未来日拉低分母；
    // 历史/未来月份仍按 total_days。
    let is_current_month = today.year() == year && today.month() == month;
    let rate_denominator = if is_current_month {
        days_up_to_today.max(1)
    } else {
        total_days
    };
    let check_in_rate = if rate_denominator > 0 {
        (checked_in_days as f64 / rate_denominator as f64) * 100.0
    } else {
        0.0
    };

    Ok(CheckinDashboardCalendar {
        account_id: account_id.to_string(),
        year,
        month,
        days,
        month_stats: CheckinDashboardMonthStats {
            total_days,
            checked_in_days,
            check_in_rate,
            total_quota_increment,
        },
    })
}

fn build_trend(
    account_id: &str,
    days: u32,
    daily_checkins: &BTreeMap<NaiveDate, DailyCheckin>,
    daily_summaries: &[DailySummary],
) -> Result<CheckinDashboardTrend> {
    if days == 0 || days > 365 {
        return Err(CheckinServiceError::Api(
            "Days must be between 1 and 365".to_string(),
        ));
    }

    let end_date = Local::now().date_naive();
    let start_date = end_date - ChronoDuration::days(days as i64 - 1);

    let summary_map: HashMap<NaiveDate, &DailySummary> =
        daily_summaries.iter().map(|s| (s.date, s)).collect();

    // 窗口内每一天都输出一个点，方便前端画固定列数的热力柱
    let mut data_points = Vec::with_capacity(days as usize);
    let mut last_known_quota = daily_summaries
        .iter()
        .rev()
        .find(|s| s.date < start_date)
        .map(|s| s.total_quota)
        .unwrap_or(0.0);
    let mut last_known_balance = daily_summaries
        .iter()
        .rev()
        .find(|s| s.date < start_date)
        .map(|s| s.remaining_quota)
        .unwrap_or(0.0);

    let mut date = start_date;
    while date <= end_date {
        if let Some(s) = summary_map.get(&date) {
            last_known_quota = s.total_quota;
            last_known_balance = s.remaining_quota;
        }

        let daily_checkin = daily_checkins.get(&date);
        let is_checked_in = daily_checkin.map(|d| d.checked_in).unwrap_or(false);
        let reward_amount = daily_checkin.and_then(|d| d.reward_amount).unwrap_or(0.0);

        data_points.push(CheckinDashboardTrendPoint {
            date: date.format("%Y-%m-%d").to_string(),
            total_quota: last_known_quota,
            income_increment: reward_amount,
            reward_amount,
            current_balance: last_known_balance,
            is_checked_in,
        });

        match date.succ_opt() {
            Some(next) => date = next,
            None => break,
        }
    }

    Ok(CheckinDashboardTrend {
        account_id: account_id.to_string(),
        start_date: start_date.format("%Y-%m-%d").to_string(),
        end_date: end_date.format("%Y-%m-%d").to_string(),
        data_points,
    })
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

/// Today's eligible account counts.
#[derive(Debug, Clone, Serialize)]
pub struct TodayCheckinStats {
    #[serde(skip_serializing_if = "is_zero")]
    pub skipped: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub pending_confirmation: usize,
    /// 总账号数
    pub total_accounts: usize,
    /// 今日已签到数
    pub checked_in: usize,
    /// 今日未签到数
    pub not_checked_in: usize,
    /// 今日签到失败数
    pub failed: usize,
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ccr_db::database;
    use std::sync::LazyLock;
    use tempfile::TempDir;

    static SHARED_DB_TEST_LOCK: LazyLock<tokio::sync::Mutex<()>> =
        LazyLock::new(|| tokio::sync::Mutex::new(()));

    #[test]
    fn provider_feedback_hides_legacy_token_ids() {
        let token = format!("nap_{}-_", "z".repeat(41));
        for message in [token.clone(), format!("账户 ID ({token})")] {
            assert_eq!(redact_provider_feedback(&message), "****");
        }
        assert_eq!(redact_provider_feedback("nap_schedule"), "nap_schedule");
    }

    fn setup() -> (TempDir, CheckinService) {
        // Initialize in-memory database for tests
        database::initialize_for_test().unwrap();
        let temp_dir = TempDir::new().unwrap();
        let service = CheckinService::new(temp_dir.path().to_path_buf());
        (temp_dir, service)
    }

    async fn user_fixture() -> (
        TempDir,
        tokio::net::TcpListener,
        CheckinProvider,
        crate::CheckinAccount,
        database::DbAccess,
    ) {
        use ccr_db::database::repositories::checkin_repo;
        let dir = TempDir::new().unwrap();
        let path = dir.path().to_path_buf();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let site = CheckinProvider::new(
            "Fixture".into(),
            format!("http://{}", listener.local_addr().unwrap()),
        );
        let encrypted = CryptoManager::new(&path)
            .unwrap()
            .encrypt(r#"{"session":"synthetic"}"#)
            .unwrap();
        let account =
            crate::CheckinAccount::new(site.id.clone(), "A".into(), encrypted, "7".into());
        let pool = database::create_memory_pool().unwrap();
        {
            let conn = pool.get().unwrap();
            conn.execute_batch(database::schema::CREATE_TABLES_SQL)
                .unwrap();
            checkin_repo::insert_provider(&conn, &site).unwrap();
            checkin_repo::insert_account(&conn, &account).unwrap();
        }
        (dir, listener, site, account, database::DbAccess::Pool(pool))
    }

    #[tokio::test]
    async fn malformed_local_headers_are_not_network_failures() {
        let (dir, _listener, site, account, db) = user_fixture().await;
        let mut malformed = account.clone();
        malformed.cookies_json_encrypted = CryptoManager::load_existing(dir.path())
            .unwrap()
            .encrypt(r#"{"session":"bad\nvalue"}"#)
            .unwrap();
        assert!(matches!(
            credentials_for(dir.path(), &malformed),
            Err(CheckinServiceError::InvalidCredentials)
        ));
        let credentials = credentials_for(dir.path(), &account).unwrap();
        let service =
            CheckinService::with_loopback_fixture(dir.path().to_path_buf(), db, site.clone())
                .unwrap();
        let url = &site.base_url;
        let cookie = "session=bad\nvalue";
        assert!(matches!(
            service
                .send_balance_request(url, url, &credentials, cookie)
                .await,
            Err(CheckinServiceError::InvalidCredentials)
        ));
        assert!(matches!(
            service
                .send_checkin_request(url, url, &credentials, cookie, || Ok(()))
                .await,
            Err(CheckinServiceError::InvalidCredentials)
        ));
    }

    #[tokio::test]
    async fn cached_challenges_require_the_site_policy_and_preserve_legacy_clearance() {
        let (dir, _listener, mut site, _, db) = user_fixture().await;
        let manager = WafCookieManager::with_db(db.clone());
        let service =
            CheckinService::with_loopback_fixture(dir.path().to_path_buf(), db, site.clone())
                .unwrap();
        let full: HashMap<String, String> = ["acw_tc", "cdn_sec_tc", "acw_sc__v2"]
            .into_iter()
            .map(|k| (k.into(), "fixture".into()))
            .collect();
        manager.save(&site.id, full.clone()).unwrap();
        assert_eq!(service.get_cached_waf_cookies(&site).unwrap(), None);
        site.base_url = "https://anyrouter.top".into();
        assert_eq!(service.get_cached_waf_cookies(&site).unwrap(), Some(full));
        manager
            .save(&site.id, [("acw_tc".into(), "partial".into())].into())
            .unwrap();
        assert_eq!(service.get_cached_waf_cookies(&site).unwrap(), None);
        let legacy: HashMap<String, String> = [("cf_clearance".into(), "fixture".into())].into();
        manager.save(&site.id, legacy.clone()).unwrap();
        assert_eq!(service.get_cached_waf_cookies(&site).unwrap(), Some(legacy));
    }

    #[tokio::test]
    async fn denied_responses_are_never_confirmed() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (dir, listener, site, account, db) = user_fixture().await;
        let path = dir.path().to_path_buf();
        let credentials = credentials_for(&path, &account).unwrap();
        WafCookieManager::with_db(db.clone())
            .save(
                &CheckinService::cf_cache_key(&site.id),
                [("cf_clearance".into(), "fixture".into())].into(),
            )
            .unwrap();
        let service = CheckinService::with_loopback_fixture(path, db, site.clone()).unwrap();
        let listener = &listener;
        let response = |body: &'static str| async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut headers = [0u8; 4096];
            assert!(stream.read(&mut headers).await.unwrap() > 0);
            stream
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
        };
        tokio::time::timeout(Duration::from_secs(5), async {
            let denied =
                r#"{"success":false,"code":200,"data":{"quota":10,"used_quota":1,"id":7}}"#;
            let ((), signed) = tokio::join!(
                response("unsuccessful"),
                service.do_checkin(
                    &site,
                    &credentials,
                    None,
                    &account.id,
                    &account.name,
                    || Ok(())
                )
            );
            let ((), balance) = tokio::join!(response(denied), service.query_balance(&account.id));
            assert!(signed.is_err(), "ambiguous check-in text");
            assert!(balance.is_err(), "denied balance");
            assert!(matches!(
                interpret_checkin_json(
                    reqwest::StatusCode::OK,
                    &serde_json::from_str(denied).unwrap()
                ),
                CheckinOutcome::Failed { .. }
            ));
            for (body, expected) in [
                (denied, false),
                ("denied", false),
                (r#"{"success":true,"data":{"id":7}}"#, true),
            ] {
                let ((), verification) = tokio::join!(
                    response(body),
                    service.validate_cached_waf_access(&account.id)
                );
                assert_eq!(verification.unwrap().success, expected);
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn enrollment_rejects_malformed_headers_before_contacting_the_provider() {
        let (dir, listener, site, _, db) = user_fixture().await;
        let service =
            CheckinService::with_loopback_fixture(dir.path().to_owned(), db, site).unwrap();
        for (raw, user) in [
            ("{}", ""),
            (r#"{"session":""}"#, ""),
            (r#"{"session":"a; token=b"}"#, ""),
            (r#"{"session":"a\nb"}"#, ""),
            (r#"{"bad name":"a"}"#, ""),
            (r#"{"session":"a"}"#, "bad user"),
        ] {
            let cookies = ccr_core::Secret::from(raw);
            let result = tokio::time::timeout(
                Duration::from_secs(1),
                service.test_enrollment(&cookies, user),
            )
            .await
            .unwrap();
            assert!(matches!(
                result,
                Err(CheckinServiceError::InvalidCredentials)
            ));
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(20), listener.accept())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn enrollment_rate_limit_and_service_outage_are_not_invalid_credentials() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let (dir, listener, site, _, db) = user_fixture().await;
        let service =
            CheckinService::with_loopback_fixture(dir.path().to_owned(), db, site).unwrap();
        let cookie = ccr_core::Secret::from(r#"{"session":"synthetic"}"#);
        for status in ["429 Too Many Requests", "503 Service Unavailable"] {
            let response = async {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut bytes = [0; 4096];
                let size = stream.read(&mut bytes).await.unwrap();
                assert!(bytes[..size].starts_with(b"GET /api/user/self "));
                stream
                    .write_all(
                        format!(
                            "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        )
                        .as_bytes(),
                    )
                    .await
                    .unwrap();
            };
            let ((), result) = tokio::time::timeout(Duration::from_secs(5), async {
                tokio::join!(response, service.test_enrollment(&cookie, "7"))
            })
            .await
            .unwrap();
            assert_eq!(result.unwrap_err().error_code(), "temporary");
        }
    }

    #[tokio::test]
    async fn enrollment_confirms_only_the_requested_cookie_identity_without_a_saved_account() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let dir = TempDir::new().unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let site = CheckinProvider::new(
            "Fixture".into(),
            format!("http://{}", listener.local_addr().unwrap()),
        );
        let service = CheckinService::with_loopback_fixture(
            dir.path().to_owned(),
            database::DbAccess::Pool(database::create_memory_pool().unwrap()),
            site,
        )
        .unwrap();
        let cookie = ccr_core::Secret::from(r#"{"session":"synthetic"}"#);
        for (body, expected) in [
            (
                r#"{"success":true,"data":{"id":7,"token":"private"}}"#,
                Some(7),
            ),
            (r#"{"success":false,"data":{"id":7}}"#, None),
            (r#"{"success":true,"data":{"id":8}}"#, None),
            (r#"{"success":true,"data":{"quota":10}}"#, None),
            (r#"{"success":true,"ret":0,"data":{"id":7}}"#, None),
            (r#"{"success":true,"code":"401","data":{"id":7}}"#, None),
            (
                r#"{"success":true,"error":"unauthorized","data":{"id":7}}"#,
                None,
            ),
            (r#"{"success":true,"id":8,"data":{"id":7}}"#, None),
            (r#"{"success":true,"data":{"id":7,"success":false}}"#, None),
            (
                r#"{"success":true,"data":{"id":7,"status":"DENIED"}}"#,
                None,
            ),
            (r#"{"success":true,"data":{"id":7,"code":503}}"#, None),
            (r#"{"success":true,"data":{"id":7,"ret":"0"}}"#, None),
            (
                r#"{"success":true,"data":{"id":7,"error":"Unauthorized"}}"#,
                None,
            ),
            (
                r#"{"success":true,"id":7,"ret":"1","data":{"id":"7","code":"200"}}"#,
                Some(7),
            ),
        ] {
            let respond = async {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut bytes = [0u8; 4096];
                let size = stream.read(&mut bytes).await.unwrap();
                let request = String::from_utf8_lossy(&bytes[..size]).to_ascii_lowercase();
                assert!(request.starts_with("get /api/user/self "));
                assert!(request.contains("cookie: session=synthetic\r\n"));
                assert!(request.contains("new-api-user: 7\r\n"));
                stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
            };
            let ((), reply) = tokio::time::timeout(Duration::from_secs(5), async {
                tokio::join!(respond, service.test_enrollment(&cookie, "7"))
            })
            .await
            .unwrap();
            assert_eq!(reply.unwrap(), expected);
        }
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }

    #[tokio::test]
    async fn identity_confirmation_requires_a_matching_user_not_just_http_success() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (dir, listener, site, account, db) = user_fixture().await;
        let service =
            CheckinService::with_loopback_fixture(dir.path().to_path_buf(), db, site).unwrap();
        for (body, expected) in [
            ("<html>Login</html>", false),
            (r#"{"success":true,"id":8,"data":{"id":7}}"#, false),
            (r#"{"success":true,"ret":0,"data":{"id":7}}"#, false),
            (
                r#"{"success":true,"message":"Unauthorized request","data":{"id":7}}"#,
                false,
            ),
            (
                r#"{"success":true,"code":200,"message":"Unauthorized","data":{"id":7}}"#,
                false,
            ),
            (
                r#"{"success":true,"data":{"id":7,"msg":"Unauthorized"}}"#,
                false,
            ),
            (r#"{"success":true,"code":1,"data":{"id":7}}"#, false),
            (r#"{"success":true,"data":{"code":504,"id":7}}"#, false),
            (
                r#"{"success":true,"data":{"id":7,"error":"denied"}}"#,
                false,
            ),
            (r#"{"success":true,"id":7,"data":{"id":"7"}}"#, true),
            (r#"{"success":false,"data":{"id":7}}"#, false),
            (r#"{"success":true,"data":{"quota":50}}"#, false),
            (r#"{"success":true,"data":{"id":9}}"#, false),
            (r#"{"success":true,"data":{"id":7}}"#, true),
        ] {
            let response = async {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut headers = [0u8; 4096];
                let size = stream.read(&mut headers).await.unwrap();
                assert!(headers[..size].starts_with(b"GET /api/user/self"));
                stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
            };
            let ((), confirmed) = tokio::time::timeout(Duration::from_secs(5), async {
                tokio::join!(response, service.test_connection(&account.id))
            })
            .await
            .unwrap();
            assert_eq!(confirmed.unwrap(), expected);
        }
    }

    #[test]
    fn old_cache_cannot_override_an_encrypted_session_or_add_authentication() {
        let base = [("session".into(), "account".into())].into();
        let extra = [
            ("session".into(), "legacy".into()),
            ("token".into(), "secret".into()),
            ("cf_clearance".into(), "clearance".into()),
        ]
        .into();
        let merged = merge_cookies(&base, &extra);
        assert_eq!(merged["session"], "account");
        assert!(!merged.contains_key("token"));
        assert_eq!(merged["cf_clearance"], "clearance");
    }

    #[test]
    fn provider_transport_never_replays_a_redirected_request() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let source = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/self", source.local_addr().unwrap());
        let destination = target.local_addr().unwrap();
        let responder = std::thread::spawn(move || {
            let (mut stream, _) = source.accept().unwrap();
            let mut headers = [0; 1024];
            assert!(stream.read(&mut headers).unwrap() > 0);
            write!(stream, "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://{destination}/steal\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        });
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let result = runtime.block_on(async {
            provider_client_builder()
                .no_proxy()
                .timeout(Duration::from_secs(2))
                .build()
                .unwrap()
                .post(url)
                .header("new-api-user", "fixture")
                .send()
                .await
        });
        responder.join().unwrap();
        target.set_nonblocking(true).unwrap();
        assert_eq!(
            target.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        assert_eq!(
            result.unwrap().status(),
            reqwest::StatusCode::TEMPORARY_REDIRECT
        );
    }

    #[test]
    fn test_default_checkin_dir() {
        let dir = CheckinService::default_checkin_dir();
        assert!(dir.is_ok());
        let path = dir.unwrap();
        assert!(path.ends_with("checkin"));
    }

    #[tokio::test]
    async fn test_get_today_stats_empty() {
        let _db_guard = SHARED_DB_TEST_LOCK.lock().await;
        let (_temp_dir, service) = setup();
        cleanup_checkin_tables();
        let stats = service.get_today_stats().unwrap();
        assert_eq!(stats.total_accounts, 0);
        assert_eq!(stats.checked_in, 0);
    }

    #[test]
    fn test_response_metadata_helpers() {
        assert_eq!(response_body_chars("余额"), 2);
        assert_eq!(response_content_kind(r#"{"ok":true}"#), "json");
        assert_eq!(response_content_kind("<html>challenge</html>"), "html");
        assert_eq!(response_content_kind("plain text"), "text");
        assert_eq!(
            response_challenge_classification(
                reqwest::StatusCode::OK,
                "<script>var arg1=abc</script>",
            ),
            "waf"
        );
        assert_eq!(
            response_challenge_classification(
                reqwest::StatusCode::FORBIDDEN,
                "<html>Just a moment _cf_chl</html>",
            ),
            "cf"
        );
    }

    use chrono::{TimeZone, Utc as ChronoUtc};

    fn record_info(
        account_id: &str,
        status: CheckinStatus,
        reward: Option<&str>,
        balance_before: Option<f64>,
        balance_after: Option<f64>,
        checked_in_at: chrono::DateTime<ChronoUtc>,
    ) -> CheckinRecordInfo {
        CheckinRecordInfo {
            id: "test-id".to_string(),
            account_id: account_id.to_string(),
            account_name: None,
            provider_name: None,
            status,
            message: None,
            error_code: None,
            reward: reward.map(|s| s.to_string()),
            balance_before,
            balance_after,
            balance_change: match (balance_before, balance_after) {
                (Some(b), Some(a)) => Some(a - b),
                _ => None,
            },
            checked_in_at,
        }
    }

    #[test]
    fn test_parse_reward_amount_variants() {
        assert_eq!(parse_reward_amount("+10 积分"), Some(10.0));
        assert_eq!(parse_reward_amount("+$2.50"), Some(2.50));
        assert_eq!(parse_reward_amount("+2美元"), Some(2.0));
        assert_eq!(parse_reward_amount("+1天"), Some(1.0));
        assert_eq!(parse_reward_amount("-3"), Some(-3.0));
        assert_eq!(parse_reward_amount(""), None);
        assert_eq!(parse_reward_amount("签到成功"), None);
    }

    #[test]
    fn test_build_daily_checkins_record_without_balance() {
        // 场景：有签到记录但没有余额快照字段 → is_checked_in=true, reward_amount=None
        let ts = ChronoUtc.with_ymd_and_hms(2026, 4, 19, 3, 0, 0).unwrap();
        let records = vec![record_info(
            "acc-1",
            CheckinStatus::Success,
            None,
            None,
            None,
            ts,
        )];

        let map = build_daily_checkins(&records);
        assert_eq!(map.len(), 1);
        let (_, day) = map.iter().next().unwrap();
        assert!(day.checked_in);
        assert_eq!(day.reward_amount, None);
    }

    #[test]
    fn test_build_daily_checkins_excludes_balance_deltas_and_already_signed_rewards() {
        let ts = ChronoUtc.with_ymd_and_hms(2026, 4, 19, 3, 0, 0).unwrap();
        let records = vec![
            record_info(
                "acc-1",
                CheckinStatus::Success,
                None,
                Some(10.0),
                Some(12.0),
                ts,
            ),
            record_info(
                "acc-1",
                CheckinStatus::AlreadyCheckedIn,
                Some("3 USD"),
                None,
                None,
                ts,
            ),
        ];

        let map = build_daily_checkins(&records);
        let (_, day) = map.iter().next().unwrap();
        assert!(day.checked_in);
        assert_eq!(day.reward_amount, None);
    }

    #[test]
    fn test_build_daily_checkins_falls_back_to_reward_string() {
        // balance 缺失时应从 reward 字串解析
        let ts = ChronoUtc.with_ymd_and_hms(2026, 4, 19, 3, 0, 0).unwrap();
        let records = vec![record_info(
            "acc-1",
            CheckinStatus::Success,
            Some("+5 积分"),
            None,
            None,
            ts,
        )];

        let map = build_daily_checkins(&records);
        let (_, day) = map.iter().next().unwrap();
        assert_eq!(day.reward_amount, Some(5.0));
    }

    #[test]
    fn test_build_daily_checkins_excludes_failed() {
        // 失败的记录不应计入签到
        let ts = ChronoUtc.with_ymd_and_hms(2026, 4, 19, 3, 0, 0).unwrap();
        let records = vec![record_info(
            "acc-1",
            CheckinStatus::Failed,
            None,
            None,
            None,
            ts,
        )];

        let map = build_daily_checkins(&records);
        assert!(map.is_empty());
    }

    #[test]
    fn test_compute_streak_from_records() {
        // 构造三条连续本地日签到（03:00 UTC ≈ 东八区 11:00）
        let day1 = ChronoUtc.with_ymd_and_hms(2026, 4, 17, 3, 0, 0).unwrap();
        let day2 = ChronoUtc.with_ymd_and_hms(2026, 4, 18, 3, 0, 0).unwrap();
        let day3 = ChronoUtc.with_ymd_and_hms(2026, 4, 19, 3, 0, 0).unwrap();
        let records = vec![
            record_info("acc-1", CheckinStatus::Success, None, None, None, day1),
            record_info("acc-1", CheckinStatus::Success, None, None, None, day2),
            record_info("acc-1", CheckinStatus::Success, None, None, None, day3),
        ];

        let map = build_daily_checkins(&records);
        let streak = compute_streak(&map);
        assert_eq!(streak.longest_streak, 3);
        assert_eq!(streak.total_check_in_days, 3);
        assert!(streak.last_check_in_date.is_some());
    }

    #[test]
    fn test_build_calendar_marks_day_even_without_balance_snapshot() {
        // 关键回归：只有 CheckinRecord 没有 BalanceSnapshot 时，日历仍应打点、签到率>0
        let ts = ChronoUtc.with_ymd_and_hms(2026, 4, 19, 3, 0, 0).unwrap();
        let records = vec![record_info(
            "acc-1",
            CheckinStatus::Success,
            None,
            Some(10.0),
            Some(12.0),
            ts,
        )];

        let daily_checkins = build_daily_checkins(&records);
        let daily_summaries: Vec<DailySummary> = Vec::new();

        let calendar = build_calendar("acc-1", 2026, 4, &daily_checkins, &daily_summaries).unwrap();

        let target_date = daily_checkins.keys().next().copied().unwrap();
        let target_day = calendar
            .days
            .iter()
            .find(|d| d.date == target_date.format("%Y-%m-%d").to_string())
            .unwrap();

        assert!(target_day.is_checked_in);
        assert_eq!(target_day.reward_amount, None);
        assert!(calendar.month_stats.checked_in_days >= 1);
        assert!(calendar.month_stats.check_in_rate > 0.0);
    }

    // ═══════════════════════════════════════════════════════════
    // 请求指纹（浏览器头 + HTTP/2）
    // ═══════════════════════════════════════════════════════════

    fn test_credentials(api_user: &str) -> CookieCredentials {
        CookieCredentials {
            cookies: HashMap::new(),
            api_user: api_user.to_string(),
        }
    }

    #[test]
    fn test_checkin_request_browser_fingerprint_headers() {
        let client = Client::new();
        let request = build_checkin_request(
            &client,
            "https://api.example.com/api/user/checkin",
            "https://api.example.com",
            &test_credentials("123"),
            "session=abc",
        )
        .build()
        .unwrap();

        assert_eq!(request.method(), &reqwest::Method::POST);
        let headers = request.headers();
        assert_eq!(headers.get("User-Agent").unwrap(), DEFAULT_USER_AGENT);
        assert_eq!(
            headers.get("Accept").unwrap(),
            "application/json, text/plain, */*"
        );
        assert_eq!(
            headers.get("Accept-Language").unwrap(),
            "zh-CN,zh;q=0.9,en;q=0.8"
        );
        assert_eq!(headers.get("Referer").unwrap(), "https://api.example.com");
        assert_eq!(headers.get("Origin").unwrap(), "https://api.example.com");
        assert_eq!(headers.get("Sec-Fetch-Dest").unwrap(), "empty");
        assert_eq!(headers.get("Sec-Fetch-Mode").unwrap(), "cors");
        assert_eq!(headers.get("Sec-Fetch-Site").unwrap(), "same-origin");
        assert_eq!(headers.get("Content-Type").unwrap(), "application/json");
        assert_eq!(headers.get("X-Requested-With").unwrap(), "XMLHttpRequest");
        assert_eq!(headers.get("Cookie").unwrap(), "session=abc");
        assert_eq!(headers.get("new-api-user").unwrap(), "123");
    }

    #[test]
    fn test_balance_request_browser_fingerprint_headers() {
        let client = Client::new();
        let request = build_balance_request(
            &client,
            "https://api.example.com/api/user/self",
            "https://api.example.com",
            &test_credentials(""),
            "",
        )
        .build()
        .unwrap();

        assert_eq!(request.method(), &reqwest::Method::GET);
        let headers = request.headers();
        assert_eq!(headers.get("User-Agent").unwrap(), DEFAULT_USER_AGENT);
        assert_eq!(headers.get("Sec-Fetch-Dest").unwrap(), "empty");
        assert_eq!(headers.get("Sec-Fetch-Mode").unwrap(), "cors");
        assert_eq!(headers.get("Sec-Fetch-Site").unwrap(), "same-origin");
        assert_eq!(headers.get("Referer").unwrap(), "https://api.example.com");
        assert_eq!(headers.get("Origin").unwrap(), "https://api.example.com");
        // 空 cookie / 空 api_user 不应产生对应请求头
        assert!(!headers.contains_key("Cookie"));
        assert!(!headers.contains_key("new-api-user"));
    }

    #[test]
    fn test_http2_feature_enabled() {
        // 编译期守卫：http2_prior_knowledge 仅在 reqwest "http2" feature 开启时存在；
        // 若依赖声明回退（default-features=false 且缺少 http2），此测试将无法编译。
        let client = Client::builder().http2_prior_knowledge().build();
        assert!(client.is_ok());
    }

    // ═══════════════════════════════════════════════════════════
    // 宽容响应判定矩阵（统一出口）
    // ═══════════════════════════════════════════════════════════

    #[test]
    fn test_interpret_checkin_json_success_styles() {
        let ok = reqwest::StatusCode::OK;
        let cases = [
            serde_json::json!({"success": true, "message": "签到成功"}),
            serde_json::json!({"status": "success", "msg": "done"}),
            serde_json::json!({"ret": 1, "msg": "签到成功"}),
            serde_json::json!({"code": 0, "message": "签到成功"}),
            serde_json::json!({"code": 200, "message": "签到成功"}),
            serde_json::json!({"code": 200, "data": "获得 10000 tokens"}),
            serde_json::json!({"code": 200, "data": "401 tokens"}),
        ];

        for data in &cases {
            match interpret_checkin_json(ok, data) {
                CheckinOutcome::Success { .. } => {}
                other => panic!("expected Success for {data}, got {other:?}"),
            }
        }
    }

    #[test]
    fn test_interpret_checkin_json_message_fallback_chain() {
        let ok = reqwest::StatusCode::OK;

        // message || msg || data（字符串）
        let data = serde_json::json!({"success": true, "data": "获得 10000 额度"});
        match interpret_checkin_json(ok, &data) {
            CheckinOutcome::Success { message, .. } => assert_eq!(message, "获得 10000 额度"),
            other => panic!("expected Success, got {other:?}"),
        }

        // 全部缺失时回落到默认文案
        let data = serde_json::json!({"ret": 1});
        match interpret_checkin_json(ok, &data) {
            CheckinOutcome::Success { message, .. } => assert_eq!(message, "签到成功"),
            other => panic!("expected Success, got {other:?}"),
        }
    }

    #[test]
    fn test_interpret_checkin_json_reward_extraction() {
        let ok = reqwest::StatusCode::OK;

        let data = serde_json::json!({"ret": 1, "msg": "ok", "data": {"reward": "+$2"}});
        match interpret_checkin_json(ok, &data) {
            CheckinOutcome::Success { reward, .. } => assert_eq!(reward.as_deref(), Some("+$2")),
            other => panic!("expected Success, got {other:?}"),
        }

        let data = serde_json::json!({"success": true, "data": {"points": 10}});
        match interpret_checkin_json(ok, &data) {
            CheckinOutcome::Success { reward, .. } => {
                assert_eq!(reward.as_deref(), Some("+10 积分"))
            }
            other => panic!("expected Success, got {other:?}"),
        }
    }

    #[test]
    fn test_interpret_checkin_json_already_checked_in_variants() {
        let ok = reqwest::StatusCode::OK;
        let variants = [
            "今日已签到",
            "已经签到了",
            "请勿重复签到",
            "今天签到过了",
            "Already checked in today",
            "already signed in",
            "You have already attended",
        ];

        for msg in variants {
            let data = serde_json::json!({"success": false, "message": msg});
            match interpret_checkin_json(ok, &data) {
                CheckinOutcome::AlreadyCheckedIn { message } => assert_eq!(message, msg),
                other => panic!("expected AlreadyCheckedIn for {msg}, got {other:?}"),
            }
        }

        // success=true 但消息表示已签到 → 同样归一
        let data = serde_json::json!({"success": true, "message": "今日已签到"});
        assert!(matches!(
            interpret_checkin_json(ok, &data),
            CheckinOutcome::AlreadyCheckedIn { .. }
        ));

        // HTTP 4xx + 已签到消息 → 仍归一（统一出口，不受状态码影响）
        let data = serde_json::json!({"success": false, "message": "已签到"});
        assert!(matches!(
            interpret_checkin_json(reqwest::StatusCode::BAD_REQUEST, &data),
            CheckinOutcome::AlreadyCheckedIn { .. }
        ));
    }

    #[test]
    fn test_interpret_checkin_json_failures() {
        // 业务失败：消息原样透传（供 error_code 关键词分类）
        let data = serde_json::json!({"success": false, "message": "cookie 无效"});
        match interpret_checkin_json(reqwest::StatusCode::OK, &data) {
            CheckinOutcome::Failed { message, .. } => assert_eq!(message, "cookie 无效"),
            other => panic!("expected Failed, got {other:?}"),
        }

        // HTTP 错误 + JSON 错误体：原文和状态分开，脱敏后再组合显示。
        let data = serde_json::json!({"message": "未登录"});
        match interpret_checkin_json(reqwest::StatusCode::UNAUTHORIZED, &data) {
            CheckinOutcome::Failed { message, .. } => assert_eq!(message, "未登录"),
            other => panic!("expected Failed, got {other:?}"),
        }

        // 空对象也不能证明请求未生效。
        assert_eq!(
            interpret_checkin_json(reqwest::StatusCode::OK, &serde_json::json!({})),
            CheckinOutcome::Unconfirmed
        );
    }

    #[test]
    fn test_is_already_checked_in_message_keywords() {
        for msg in [
            "已签到",
            "已经签到",
            "重复签到",
            "签到过",
            "ALREADY CHECKED IN",
            "Already Signed in",
            "already attended",
        ] {
            assert!(is_already_checked_in_message(msg), "message: {msg}");
        }

        for msg in [
            "签到成功",
            "余额不足",
            "checkin ok",
            "您已成功签到",
            "already",
            "token already expired",
        ] {
            assert!(!is_already_checked_in_message(msg), "message: {msg}");
        }
    }

    // ═══════════════════════════════════════════════════════════
    // 运行时 WAF/CF 检测（Newapi-checkin 四签名）
    // ═══════════════════════════════════════════════════════════

    #[test]
    fn test_is_cf_challenge_four_signatures() {
        use reqwest::StatusCode;

        // 签名 1：403 + Just a moment
        assert!(is_cf_challenge(
            StatusCode::FORBIDDEN,
            "<html>Just a moment...</html>"
        ));
        // 签名 2：403 + DOCTYPE + cloudflare
        assert!(is_cf_challenge(
            StatusCode::FORBIDDEN,
            "<!DOCTYPE html><body>cloudflare protection</body>"
        ));
        // 签名 3：503 + cloudflare + challenge / checking your browser
        assert!(is_cf_challenge(
            StatusCode::SERVICE_UNAVAILABLE,
            "cloudflare challenge in progress"
        ));
        assert!(is_cf_challenge(
            StatusCode::SERVICE_UNAVAILABLE,
            "cloudflare is checking your browser"
        ));
        // 签名 4：非 JSON HTML 拦截页（200 也要命中——运行时检测对所有响应生效）
        assert!(is_cf_challenge(
            StatusCode::OK,
            "<!DOCTYPE html><script src=\"/cdn-cgi/challenge-platform/x.js\"></script>"
        ));
        assert!(is_cf_challenge(
            StatusCode::OK,
            "<!doctype html>Just a moment"
        ));
        // 既有标记（向后兼容）：非成功状态 + _cf_chl
        assert!(is_cf_challenge(
            StatusCode::FORBIDDEN,
            "<html>_cf_chl test</html>"
        ));
    }

    #[test]
    fn test_is_cf_challenge_not_triggered_by_normal_responses() {
        use reqwest::StatusCode;

        // 正常 JSON 响应
        assert!(!is_cf_challenge(StatusCode::OK, r#"{"success":true}"#));
        // 200 JSON 中包含 cf_clearance 字样 → 不是挑战
        assert!(!is_cf_challenge(
            StatusCode::OK,
            r#"{"message":"cf_clearance ok"}"#
        ));
        // 200 普通 HTML，无 CF 标记
        assert!(!is_cf_challenge(
            StatusCode::OK,
            "<!DOCTYPE html><body>hello</body>"
        ));
        // 403 普通 JSON 错误（无 CF 标记）
        assert!(!is_cf_challenge(
            StatusCode::FORBIDDEN,
            r#"{"message":"forbidden"}"#
        ));
    }

    // ═══════════════════════════════════════════════════════════
    // 只读签到状态与余额预查
    // ═══════════════════════════════════════════════════════════

    #[test]
    fn test_parse_user_info_probe_variants() {
        // data 包裹 + check_in_today + quota/used_quota
        let probe = parse_user_info_probe(&serde_json::json!({
            "data": {"check_in_today": true, "quota": 5_000_000.0, "used_quota": 1_000_000.0}
        }))
        .unwrap();
        assert_eq!(probe.checked_in_today, Some(true));
        assert_eq!(probe.quota, Some(5_000_000.0));

        // 扁平结构 + is_checked_in
        let probe = parse_user_info_probe(&serde_json::json!({"is_checked_in": false})).unwrap();
        assert_eq!(probe.checked_in_today, Some(false));

        // checkin_status 字符串
        let probe =
            parse_user_info_probe(&serde_json::json!({"data": {"checkin_status": "not_checked"}}))
                .unwrap();
        assert_eq!(probe.checked_in_today, Some(false));
        let probe =
            parse_user_info_probe(&serde_json::json!({"data": {"checkin_status": "checked"}}))
                .unwrap();
        assert_eq!(probe.checked_in_today, Some(true));

        // 无相关字段
        let probe = parse_user_info_probe(&serde_json::json!({"data": {"id": 1}})).unwrap();
        assert_eq!(probe.checked_in_today, None);
        assert_eq!(probe.quota, None);
    }

    #[test]
    fn test_probe_remaining_usd() {
        let probe = UserInfoProbe {
            site_user: None,
            checked_in_today: None,
            quota: Some(2_500_000.0),
            balance_usd: None,
        };
        assert_eq!(probe_remaining_usd(&probe), Some(5.0));
        let sub2 = UserInfoProbe {
            balance_usd: Some(12.345),
            ..Default::default()
        };
        assert_eq!(probe_remaining_usd(&sub2), Some(12.345));
        assert_eq!(probe_remaining_usd(&UserInfoProbe::default()), None);
    }

    // ═══════════════════════════════════════════════════════════
    // 4 态契约：skip_reason 路径
    // ═══════════════════════════════════════════════════════════

    fn skip_test_provider(builtin_id: Option<&str>) -> CheckinProvider {
        let mut provider = CheckinProvider::new(
            "SkipTest".to_string(),
            "https://api.example.com".to_string(),
        );
        provider.builtin_id = builtin_id.map(|s| s.to_string());
        provider
    }

    fn skip_test_account(enabled: bool) -> crate::models::checkin::CheckinAccount {
        let mut account = crate::models::checkin::CheckinAccount::new(
            "provider-1".to_string(),
            "acct".to_string(),
            "encrypted".to_string(),
            String::new(),
        );
        account.enabled = enabled;
        account
    }

    #[test]
    fn test_evaluate_skip_reason_matrix() {
        // 账号禁用优先
        let (reason, _) =
            evaluate_skip_reason(&skip_test_account(false), &skip_test_provider(None)).unwrap();
        assert_eq!(reason, "account_disabled");

        // 提供商禁用
        let mut provider = skip_test_provider(None);
        provider.enabled = false;
        let (reason, _) = evaluate_skip_reason(&skip_test_account(true), &provider).unwrap();
        assert_eq!(reason, "provider_disabled");

        // balance_only 内置站（builtin-coderouter 不支持签到）
        let provider = skip_test_provider(Some("builtin-coderouter"));
        let (reason, message) = evaluate_skip_reason(&skip_test_account(true), &provider).unwrap();
        assert_eq!(reason, "provider_unsupported");
        assert!(message.contains("不支持签到"));

        // 自定义站清空签到路径
        let mut provider = skip_test_provider(None);
        provider.checkin_path = "  ".to_string();
        let (reason, _) = evaluate_skip_reason(&skip_test_account(true), &provider).unwrap();
        assert_eq!(reason, "provider_unsupported");

        // 正常启用站点 → 不跳过
        assert!(
            evaluate_skip_reason(&skip_test_account(true), &skip_test_provider(None)).is_none()
        );

        // 声明有已知异常且目录没有 POST 路径，不能用默认路径试探。
        let agent = crate::builtin_providers::get_builtin_provider_by_id("builtin-agentrouter")
            .unwrap()
            .to_checkin_provider();
        assert_eq!(
            evaluate_skip_reason(&skip_test_account(true), &agent)
                .unwrap()
                .0,
            "provider_unsupported"
        );
        // 旧内置标识与实际地址冲突，禁止发送旧凭据。
        assert!(
            evaluate_skip_reason(
                &skip_test_account(true),
                &skip_test_provider(Some("builtin-anyrouter"))
            )
            .is_some()
        );
        // 支持签到的内置站 → 不跳过
        assert!(
            evaluate_skip_reason(
                &skip_test_account(true),
                &crate::builtin_providers::get_builtin_provider_by_id("builtin-anyrouter")
                    .unwrap()
                    .to_checkin_provider()
            )
            .is_none()
        );
    }

    fn cleanup_checkin_tables() {
        database::with_connection(|conn| {
            conn.execute("DELETE FROM checkin_records", [])?;
            conn.execute("DELETE FROM checkin_accounts", [])?;
            conn.execute("DELETE FROM checkin_providers", [])?;
            Ok(())
        })
        .unwrap();
    }

    #[tokio::test]
    async fn test_checkin_skips_balance_only_builtin_provider() {
        use crate::managers::checkin::ProviderManager;
        use crate::models::checkin::{CreateAccountRequest, CreateProviderRequest};

        let _db_guard = SHARED_DB_TEST_LOCK.lock().await;
        let (_temp_dir, service) = {
            database::initialize_for_test().unwrap();
            let temp_dir = TempDir::new().unwrap();
            let service = CheckinService::new(temp_dir.path().to_path_buf());
            (temp_dir, service)
        };

        // These integration-style cases share ccr-db's process-global test pool.
        cleanup_checkin_tables();

        let provider_manager = ProviderManager::new();
        let provider = provider_manager
            .create(CreateProviderRequest {
                name: "CodeRouter".to_string(),
                base_url: "https://api.codemirror.codes".to_string(),
                checkin_path: None,
                balance_path: None,
                user_info_path: None,
                auth_header: None,
                auth_prefix: None,
                builtin_id: Some("builtin-coderouter".to_string()),
            })
            .unwrap();

        let account_manager = AccountManager::new(_temp_dir.path());
        let account = account_manager
            .create(CreateAccountRequest {
                provider_id: provider.id.clone(),
                name: "acct".to_string(),
                cookies_json: ccr_core::Secret::from(r#"{"session":"abc"}"#),
                api_user: String::new(),
                extra_config: "{}".to_string(),
            })
            .unwrap();

        // balance_only 站点：不发任何 HTTP 请求即返回 Skipped(provider_unsupported)
        let result = service.checkin(&account.id).await.unwrap();
        assert_eq!(result.status, CheckinStatus::Skipped);
        assert_eq!(result.skip_reason.as_deref(), Some("provider_unsupported"));
        assert!(result.error_code.is_none());

        // 跳过会落一条 skipped 记录（skip_reason 持久化在 error_code 字段）
        let records = RecordManager::new()
            .get_by_account(&account.id, None)
            .unwrap();
        assert_eq!(records.records.len(), 1);
        assert_eq!(records.records[0].status, CheckinStatus::Skipped);
        assert_eq!(
            records.records[0].error_code.as_deref(),
            Some("provider_unsupported")
        );

        cleanup_checkin_tables();
    }

    #[tokio::test]
    async fn test_checkin_skips_disabled_account() {
        use crate::managers::checkin::ProviderManager;
        use crate::models::checkin::{
            CreateAccountRequest, CreateProviderRequest, UpdateAccountRequest,
        };

        let _db_guard = SHARED_DB_TEST_LOCK.lock().await;
        database::initialize_for_test().unwrap();
        let temp_dir = TempDir::new().unwrap();
        let service = CheckinService::new(temp_dir.path().to_path_buf());

        cleanup_checkin_tables();

        let provider = ProviderManager::new()
            .create(CreateProviderRequest {
                name: "CustomSite".to_string(),
                base_url: "https://custom.example.com".to_string(),
                checkin_path: None,
                balance_path: None,
                user_info_path: None,
                auth_header: None,
                auth_prefix: None,
                builtin_id: None,
            })
            .unwrap();

        let account_manager = AccountManager::new(temp_dir.path());
        let account = account_manager
            .create(CreateAccountRequest {
                provider_id: provider.id.clone(),
                name: "disabled-acct".to_string(),
                cookies_json: ccr_core::Secret::from(r#"{"session":"abc"}"#),
                api_user: String::new(),
                extra_config: "{}".to_string(),
            })
            .unwrap();
        account_manager
            .update(
                &account.id,
                UpdateAccountRequest {
                    name: None,
                    cookies_json: None,
                    api_user: None,
                    enabled: Some(false),
                    extra_config: None,
                },
            )
            .unwrap();

        let result = service.checkin(&account.id).await.unwrap();
        assert_eq!(result.status, CheckinStatus::Skipped);
        assert_eq!(result.skip_reason.as_deref(), Some("account_disabled"));

        cleanup_checkin_tables();
    }

    #[test]
    fn interpret_checkin_json_extracts_quota_and_points_awarded() {
        let quota = serde_json::json!({"success": true, "data": {"quota_awarded": 250000}});
        assert_eq!(
            interpret_checkin_json(reqwest::StatusCode::OK, &quota),
            CheckinOutcome::Success {
                message: "签到成功".to_string(),
                reward: Some("+$0.50".to_string()),
            }
        );
        let custom_rate =
            interpret_checkin_json_with_rate(reqwest::StatusCode::OK, &quota, 1_000_000.0);
        assert_eq!(
            custom_rate,
            CheckinOutcome::Success {
                message: "签到成功".to_string(),
                reward: Some("+$0.25".to_string()),
            }
        );
        let points = serde_json::json!({"success": true, "data": {"points_awarded": 40}});
        assert_eq!(
            interpret_checkin_json(reqwest::StatusCode::OK, &points),
            CheckinOutcome::Success {
                message: "签到成功".to_string(),
                reward: Some("+40 积分".to_string()),
            }
        );
    }

    #[test]
    fn backoff_delay_bounds_exponential_and_retry_after() {
        assert_eq!(backoff_delay(0, None), Duration::from_secs(1));
        assert_eq!(backoff_delay(3, None), Duration::from_secs(8));
        assert_eq!(backoff_delay(20, None), Duration::from_secs(60));
        assert_eq!(backoff_delay(0, Some(0)), Duration::from_secs(1));
        assert_eq!(backoff_delay(0, Some(15)), Duration::from_secs(15));
        assert_eq!(backoff_delay(0, Some(999)), Duration::from_secs(60));
    }
}
