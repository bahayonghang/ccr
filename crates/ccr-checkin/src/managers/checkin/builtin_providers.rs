// 内置中转站提供商配置
// 站点目录数据来源于 data/providers-catalog.json（仓库内单一事实源，前后端共享同一文件），
// 本模块负责编译期内嵌 + 解析 catalog，并投影为 BuiltinProvider 供签到链路使用

use crate::models::checkin::CheckinProvider;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

/// 构建期内嵌的 catalog JSON 原文（与前端 import 的是同一份文件）
const PROVIDERS_CATALOG_JSON: &str = include_str!("../../../data/providers-catalog.json");

/// 当前后端支持的 catalog schema 版本
const PROVIDERS_CATALOG_SCHEMA_VERSION: u32 = 1;

/// Catalog dialect for upstream New API v1 deployments.
pub const NEW_API_V1: &str = "newapi_v1";

/// Catalog dialect for legacy New API / One API deployments.
pub const NEW_API_LEGACY: &str = "newapi_legacy";

/// Catalog dialect for Veloera deployments (`check_in_status` / `check_in`).
pub const VELOERA: &str = "veloera";

/// Catalog dialect for Wong deployments (`GET`/`POST /api/user/checkin`).
pub const WONG: &str = "wong";

/// Catalog dialect for Sub2API deployments (`/api/v1/*`).
pub const SUB2API: &str = "sub2api";

/// Catalog dialect for deployments where querying `/api/user/self` triggers check-in.
pub const SELF_AUTO: &str = "self_auto";

/// Catalog dialect for CDK / lottery credit deployments.
pub const CDK: &str = "cdk";

/// All protocol dialects recognized by the catalog validator.
pub const KNOWN_DIALECTS: &[&str] = &[
    NEW_API_V1,
    NEW_API_LEGACY,
    VELOERA,
    WONG,
    SUB2API,
    SELF_AUTO,
    CDK,
];

/// All maintenance statuses recognized by the catalog validator.
pub const KNOWN_MAINTENANCE_STATUSES: &[&str] = &["active", "degraded", "maintenance", "migrated"];

/// Check-in path retired by New API v1 deployments (pre-upgrade AnyRouter rows).
const RETIRED_SIGN_IN_PATH: &str = "/api/user/sign_in";

/// Field names exempted from sensitive-keyword key rejection (schema metadata only, never values).
const ALLOWED_CATALOG_KEY_NAMES: &[&str] = &[
    "apiKeyUrl",
    "wafCookieNames",
    "requiresCdkCookies",
    "requiresAccessToken",
];

/// Substrings banned in catalog JSON keys to prevent accidental secret bundling.
const FORBIDDEN_CATALOG_KEY_SUBS: &[&str] =
    &["token", "secret", "password", "cookie", "credential"];

// 解析失败属于打包错误（数据文件随二进制内嵌），此处用 expect 直接给出明确诊断信息
static PROVIDERS_CATALOG: LazyLock<ProvidersCatalog> = LazyLock::new(|| {
    parse_and_validate_providers_catalog(PROVIDERS_CATALOG_JSON, false).expect(
        "providers-catalog.json is invalid: the bundled catalog must parse and match the \
         supported schemaVersion",
    )
});

/// Root structure of the bundled providers catalog.
///
/// The catalog file uses camelCase keys so the frontend can import the same
/// JSON file directly without a field-name adapter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProvidersCatalog {
    /// Schema version; parsing fails when it differs from the supported version.
    pub schema_version: u32,
    /// Optional catalog-level update timestamp (YYYY-MM-DD or RFC3339).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_updated_at: Option<String>,
    /// Optional catalog-level origin identifier (e.g. `bahayonghang/ccr`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_source: Option<String>,
    /// Catalog entries (one per site).
    pub providers: Vec<CatalogProviderEntry>,
}

/// A single site entry in the providers catalog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogProviderEntry {
    /// Stable identifier (keeps the `builtin-` prefix semantics).
    pub id: String,
    /// Display name.
    pub name: String,
    /// Display description.
    pub description: String,
    /// Primary domain (used for display and URL matching).
    pub domain: String,
    /// Optional website URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub website_url: Option<String>,
    /// Icon (emoji or URL).
    pub icon: String,
    /// Business-axis category (community / commercial / official / aggregator / local).
    pub biz_category: String,
    /// Check-in mechanism category
    /// (standard / waf_required / cf_required / special / balance_only / cdk).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkin_category: Option<String>,
    /// Optional search aliases.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aliases: Option<Vec<String>>,
    /// Optional tags.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    /// Optional originating public repository (`owner/repo`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_repo: Option<String>,
    /// Optional entry-level update timestamp (`YYYY-MM-DD` or RFC3339).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_updated_at: Option<String>,
    /// Optional maintenance status (`active` / `degraded` / `maintenance` / `migrated`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maintenance_status: Option<String>,
    /// Optional check-in capability block (field set equivalent to BuiltinProvider).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkin: Option<CatalogCheckinCapability>,
    /// Optional platform override block shaped like the frontend
    /// `ProviderTemplate.platforms`; the backend treats it as opaque data.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platforms: Option<serde_json::Value>,
}

/// Check-in capability block of a catalog entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogCheckinCapability {
    /// API base URL.
    pub base_url: String,
    /// Check-in API path (`null` means querying user info performs the check-in,
    /// or the site does not support check-in when `supportsCheckin` is false).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkin_path: Option<String>,
    /// Protocol dialect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dialect: Option<String>,
    /// Optional site sign-in path (for example `"/sign-in"` on New API v1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login_path: Option<String>,
    /// Optional public status endpoint path (for example `"/api/status"` or `"/api/v1/settings/public"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_path: Option<String>,
    /// Optional daily check-in status endpoint path (for example `"/api/user/check_in_status"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkin_status_path: Option<String>,
    /// Balance query API path.
    pub balance_path: String,
    /// User info API path.
    pub user_info_path: String,
    /// Auth header name.
    pub auth_header: String,
    /// Auth value prefix.
    pub auth_prefix: String,
    /// Whether the site supports check-in.
    pub supports_checkin: bool,
    /// Whether WAF bypass is required.
    pub requires_waf_bypass: bool,
    /// Whether Cloudflare cf_clearance is required.
    pub requires_cf_clearance: bool,
    /// Whether the check-in flow is bugged (for example auto check-in on query).
    pub checkin_bugged: bool,
    /// Required WAF cookie names (backend WAF policy data).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waf_cookie_names: Option<Vec<String>>,
    /// Optional CDK top-up configuration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cdk: Option<CatalogCdkConfig>,
    /// Optional OAuth login metadata (public client ids only, not secrets).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth: Option<CatalogOauthConfig>,
}

/// CDK top-up configuration in the catalog (camelCase wire format).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogCdkConfig {
    /// CDK type: "runawaytime" | "b4u" | "x666".
    pub cdk_type: String,
    /// URL of the CDK source site.
    pub cdk_source_url: String,
    /// Top-up path; `null` means the reward is credited directly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topup_path: Option<String>,
    /// Whether extra CDK-site cookies are required.
    pub requires_cdk_cookies: bool,
    /// Whether an access token (JWT) is required.
    pub requires_access_token: bool,
}

/// OAuth login metadata in the catalog (camelCase wire format).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogOauthConfig {
    /// GitHub OAuth client id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_client_id: Option<String>,
    /// LinuxDo OAuth client id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linuxdo_client_id: Option<String>,
    /// OAuth state path (usually "/api/oauth/state").
    pub oauth_state_path: String,
}

/// 内置提供商定义
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuiltinProvider {
    /// 唯一标识符 (固定 ID，用于识别内置提供商)
    pub id: String,
    /// 显示名称
    pub name: String,
    /// 显示描述
    pub description: String,
    /// 域名 (主域名，用于显示)
    pub domain: String,
    /// 基础 URL (实际 API 地址)
    pub base_url: String,
    /// 签到 API 路径 (None 表示不支持签到)
    pub checkin_path: Option<String>,
    /// 协议方言（如 `newapi_v1`、`veloera`、`wong`、`sub2api`、`self_auto`、`cdk`），缺省为旧版兼容协议
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dialect: Option<String>,
    /// 登录页面相对路径（可选，如 `"/sign-in"`）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login_path: Option<String>,
    /// 公开状态接口相对路径（可选，如 `"/api/status"` 或 `"/api/v1/settings/public"`）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_path: Option<String>,
    /// 签到状态查询接口相对路径（可选，如 `"/api/user/check_in_status"`）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkin_status_path: Option<String>,
    /// 可选官网地址
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub website_url: Option<String>,
    /// 可选搜索别名
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aliases: Option<Vec<String>>,
    /// 可选标签
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    /// 可选来源仓库（`owner/repo`）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_repo: Option<String>,
    /// 可选目录更新时间
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_updated_at: Option<String>,
    /// 可选维护状态（`active` / `degraded` / `maintenance` / `migrated`）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maintenance_status: Option<String>,
    /// 余额查询 API 路径
    pub balance_path: String,
    /// 用户信息 API 路径
    pub user_info_path: String,
    /// 认证头名称
    pub auth_header: String,
    /// 认证前缀
    pub auth_prefix: String,
    /// 是否支持签到
    pub supports_checkin: bool,
    /// 是否需要 WAF 绕过
    pub requires_waf_bypass: bool,
    /// 是否需要 Cloudflare cf_clearance 绕过
    pub requires_cf_clearance: bool,
    /// 签到功能是否有 bug (如 AgentRouter 自动签到)
    pub checkin_bugged: bool,
    /// 图标 (emoji 或 URL)
    pub icon: String,
    /// 提供商分类 (standard / waf_required / cf_required / special / balance_only / cdk)
    pub category: String,
    /// CDK 充值配置 (可选，仅 CDK 站点需要)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cdk_config: Option<CdkProviderConfig>,
    /// OAuth 登录配置 (可选，支持 GitHub/LinuxDo OAuth 的站点)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oauth_config: Option<OAuthProviderConfig>,
}

/// CDK 充值配置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CdkProviderConfig {
    /// CDK 类型: "runawaytime" | "b4u" | "x666"
    pub cdk_type: String,
    /// CDK 来源站点 URL
    pub cdk_source_url: String,
    /// 充值路径 (如 "/api/user/topup")，x666 为 None (奖励直接到账)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub topup_path: Option<String>,
    /// 是否需要额外的 CDK 站 cookies (runawaytime/b4u 需要)
    pub requires_cdk_cookies: bool,
    /// 是否需要 access_token (x666 的 JWT)
    pub requires_access_token: bool,
}

/// OAuth 登录配置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OAuthProviderConfig {
    /// GitHub OAuth client_id (可选)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub github_client_id: Option<String>,
    /// LinuxDo OAuth client_id (可选)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linuxdo_client_id: Option<String>,
    /// OAuth state 获取路径 (默认 "/api/oauth/state")
    pub oauth_state_path: String,
}

impl BuiltinProvider {
    /// Whether the catalog declares upstream New API v1 routes for this site.
    pub fn is_new_api_v1(&self) -> bool {
        self.dialect.as_deref() == Some(NEW_API_V1)
    }

    /// 转换为 CheckinProvider
    #[allow(dead_code)]
    pub fn to_checkin_provider(&self) -> CheckinProvider {
        CheckinProvider {
            id: self.id.clone(),
            name: self.name.clone(),
            base_url: self.base_url.clone(),
            checkin_path: self
                .checkin_path
                .clone()
                .unwrap_or_else(|| "/api/user/sign_in".to_string()),
            balance_path: self.balance_path.clone(),
            user_info_path: self.user_info_path.clone(),
            auth_header: self.auth_header.clone(),
            auth_prefix: self.auth_prefix.clone(),
            enabled: true,
            builtin_id: Some(self.id.clone()),
            created_at: Utc::now(),
            updated_at: None,
        }
    }
}

impl CatalogProviderEntry {
    /// Return the declared platform override base URL (`"claude"`, `"codex"`, or `"opencode"`).
    pub fn platform_base_url(&self, platform: &str) -> Option<String> {
        let block = self.platforms.as_ref()?.get(platform)?;
        let raw = block
            .get("baseUrl")
            .or_else(|| block.get("baseURL"))
            .and_then(|v| v.as_str())?;
        let trimmed = raw.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    }

    /// Project this catalog entry into the legacy `BuiltinProvider` shape.
    ///
    /// Returns `None` when the entry has no check-in capability block.
    pub fn to_builtin_provider(&self) -> Option<BuiltinProvider> {
        let checkin = self.checkin.as_ref()?;
        Some(BuiltinProvider {
            id: self.id.clone(),
            name: self.name.clone(),
            description: self.description.clone(),
            domain: self.domain.clone(),
            base_url: checkin.base_url.clone(),
            checkin_path: checkin.checkin_path.clone(),
            dialect: checkin.dialect.clone(),
            login_path: checkin.login_path.clone(),
            status_path: checkin.status_path.clone(),
            checkin_status_path: checkin.checkin_status_path.clone(),
            website_url: self.website_url.clone(),
            aliases: self.aliases.clone(),
            tags: self.tags.clone(),
            source_repo: self.source_repo.clone(),
            catalog_updated_at: self.catalog_updated_at.clone(),
            maintenance_status: self.maintenance_status.clone(),
            balance_path: checkin.balance_path.clone(),
            user_info_path: checkin.user_info_path.clone(),
            auth_header: checkin.auth_header.clone(),
            auth_prefix: checkin.auth_prefix.clone(),
            supports_checkin: checkin.supports_checkin,
            requires_waf_bypass: checkin.requires_waf_bypass,
            requires_cf_clearance: checkin.requires_cf_clearance,
            checkin_bugged: checkin.checkin_bugged,
            icon: self.icon.clone(),
            category: self
                .checkin_category
                .clone()
                .unwrap_or_else(|| "standard".to_string()),
            cdk_config: checkin.cdk.as_ref().map(|cdk| CdkProviderConfig {
                cdk_type: cdk.cdk_type.clone(),
                cdk_source_url: cdk.cdk_source_url.clone(),
                topup_path: cdk.topup_path.clone(),
                requires_cdk_cookies: cdk.requires_cdk_cookies,
                requires_access_token: cdk.requires_access_token,
            }),
            oauth_config: checkin.oauth.as_ref().map(|oauth| OAuthProviderConfig {
                github_client_id: oauth.github_client_id.clone(),
                linuxdo_client_id: oauth.linuxdo_client_id.clone(),
                oauth_state_path: oauth.oauth_state_path.clone(),
            }),
        })
    }
}

/// 校验单个目录 URL：仅允许规范 HTTPS（无 userinfo、尾斜杠、query/fragment 与控制字符），
/// 或在 `allow_loopback` 为 true 时额外放行本地回环 HTTP。
fn validate_catalog_url(raw: &str, field: &str, allow_loopback: bool) -> Result<(), String> {
    if raw.is_empty()
        || raw.ends_with('/')
        || raw.contains('\\')
        || raw.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(format!("providers-catalog.json {field} 格式非法"));
    }
    let parsed = reqwest::Url::parse(raw)
        .map_err(|_| format!("providers-catalog.json {field} 不是有效 URL"))?;
    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(format!(
            "providers-catalog.json {field} 不允许包含 userinfo、query 或 fragment"
        ));
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| format!("providers-catalog.json {field} 缺少主机名"))?
        .trim_matches(['[', ']']);
    let is_loopback = host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    match parsed.scheme() {
        "https" => Ok(()),
        "http" if allow_loopback && is_loopback => Ok(()),
        _ => Err(format!(
            "providers-catalog.json {field} 必须使用 HTTPS 地址"
        )),
    }
}

/// 校验单个目录相对路径：必须以 `/` 开头且不含 `//`、`..`、`.`、`\`、`?`、`#`、`%` 或控制字符。
fn validate_catalog_path(raw: &str, field: &str) -> Result<(), String> {
    if !raw.starts_with('/')
        || raw.starts_with("//")
        || raw.contains(['\\', '?', '#', '%'])
        || raw.chars().any(|c| c.is_whitespace() || c.is_control())
        || raw.split('/').any(|seg| matches!(seg, "." | ".."))
    {
        return Err(format!("providers-catalog.json {field} 路径格式非法"));
    }
    Ok(())
}

/// 递归扫描整个目录 JSON 对象，拒绝敏感键名防止意外打包凭据。
fn validate_no_sensitive_keys(value: &serde_json::Value, path: &str) -> Result<(), String> {
    match value {
        serde_json::Value::Object(map) => {
            for (key, child) in map {
                if !ALLOWED_CATALOG_KEY_NAMES.contains(&key.as_str()) {
                    let lowered = key.to_ascii_lowercase();
                    for forbidden in FORBIDDEN_CATALOG_KEY_SUBS {
                        if lowered.contains(forbidden) {
                            return Err(format!(
                                "providers-catalog.json 检测到敏感键名 '{key}' (位于 {path})"
                            ));
                        }
                    }
                    if lowered.contains("key") {
                        return Err(format!(
                            "providers-catalog.json 检测到未授权的 key 类字段 '{key}' (位于 {path})"
                        ));
                    }
                }
                validate_no_sensitive_keys(child, &format!("{path}.{key}"))?;
            }
        }
        serde_json::Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                validate_no_sensitive_keys(child, &format!("{path}[{index}]"))?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn validate_no_sensitive_value(raw: &str, field: &str) -> Result<(), String> {
    if crate::access::contains_token(raw) {
        return Err(format!("providers-catalog.json {field} 检测到疑似令牌内容"));
    }
    let has_secret_prefix = raw
        .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
        .any(|tok| {
            (tok.starts_with("eyJ") && tok.len() >= 12)
                || (tok.starts_with("sk-") && tok.len() >= 8)
                || (tok.starts_with("nap_") && tok.len() >= 8)
        });
    if has_secret_prefix {
        return Err(format!(
            "providers-catalog.json {field} 检测到疑似凭据或密钥前缀"
        ));
    }
    Ok(())
}

fn validate_catalog_timestamp(raw: &str, field: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    let is_date = chrono::NaiveDate::parse_from_str(trimmed, "%Y-%m-%d").is_ok();
    let is_rfc3339 = chrono::DateTime::parse_from_rfc3339(trimmed).is_ok();
    if !is_date && !is_rfc3339 {
        return Err(format!(
            "providers-catalog.json {field} 必须为 YYYY-MM-DD 或 RFC3339 时间"
        ));
    }
    Ok(())
}

/// 解析 catalog JSON 并校验 schemaVersion（仅反序列化与版本检查，供向后兼容测试调用）。
#[cfg(test)]
fn parse_providers_catalog(json: &str) -> Result<ProvidersCatalog, String> {
    parse_and_validate_providers_catalog(json, false)
}

/// 解析并严格校验目录 JSON（供内置加载与远端/自定义目录源同步共用）。
///
/// 校验项：
/// - `schemaVersion == 1`
/// - 全对象无敏感键名（白名单仅限 schema 元数据字段）
/// - 条目 ID 非空、唯一且保持 `builtin-` 前缀
/// - URL 为规范 HTTPS（`allow_loopback` 仅限回环测试放行）、无 userinfo/尾斜杠/query/fragment
/// - 相对路径、已知 `dialect` 与 `maintenanceStatus` 枚举、时间戳格式
pub fn parse_and_validate_providers_catalog(
    json: &str,
    allow_loopback: bool,
) -> Result<ProvidersCatalog, String> {
    let raw: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("providers-catalog.json 解析失败: {e}"))?;
    validate_no_sensitive_keys(&raw, "root")?;

    let catalog: ProvidersCatalog =
        serde_json::from_value(raw).map_err(|e| format!("providers-catalog.json 解析失败: {e}"))?;

    if catalog.schema_version != PROVIDERS_CATALOG_SCHEMA_VERSION {
        return Err(format!(
            "providers-catalog.json schemaVersion 不兼容: 期望 {PROVIDERS_CATALOG_SCHEMA_VERSION}, 实际 {}",
            catalog.schema_version
        ));
    }
    if let Some(ts) = &catalog.catalog_updated_at {
        validate_catalog_timestamp(ts, "catalogUpdatedAt")?;
    }

    let mut seen_ids = std::collections::HashSet::new();
    for (idx, entry) in catalog.providers.iter().enumerate() {
        let prefix = format!("providers[{idx}]");
        if entry.id.trim().is_empty()
            || !entry.id.starts_with("builtin-")
            || entry.id.len() > 128
            || !entry
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(format!(
                "providers-catalog.json {prefix}.id 必须以 builtin- 开头、仅含安全 ASCII 字符且不超过 128 字节"
            ));
        }
        if !seen_ids.insert(entry.id.as_str()) {
            return Err(format!("providers-catalog.json 存在重复 ID: {}", entry.id));
        }
        if entry.name.trim().is_empty()
            || entry.description.trim().is_empty()
            || entry.domain.trim().is_empty()
            || entry.icon.trim().is_empty()
            || entry.biz_category.trim().is_empty()
        {
            return Err(format!("providers-catalog.json {prefix} 存在空的必填字段"));
        }
        validate_no_sensitive_value(&entry.name, &format!("{prefix}.name"))?;
        validate_no_sensitive_value(&entry.description, &format!("{prefix}.description"))?;
        validate_no_sensitive_value(&entry.domain, &format!("{prefix}.domain"))?;
        if let Some(aliases) = &entry.aliases {
            for (alias_idx, alias) in aliases.iter().enumerate() {
                validate_no_sensitive_value(alias, &format!("{prefix}.aliases[{alias_idx}]"))?;
            }
        }
        if let Some(tags) = &entry.tags {
            for (tag_idx, tag) in tags.iter().enumerate() {
                validate_no_sensitive_value(tag, &format!("{prefix}.tags[{tag_idx}]"))?;
            }
        }
        if let Some(website) = &entry.website_url {
            validate_catalog_url(website, &format!("{prefix}.websiteUrl"), allow_loopback)?;
        }
        if let Some(status) = &entry.maintenance_status
            && !KNOWN_MAINTENANCE_STATUSES.contains(&status.as_str())
        {
            return Err(format!(
                "providers-catalog.json {prefix}.maintenanceStatus 不受支持: {status}"
            ));
        }
        if let Some(ts) = &entry.catalog_updated_at {
            validate_catalog_timestamp(ts, &format!("{prefix}.catalogUpdatedAt"))?;
        }
        if let Some(repo) = &entry.source_repo {
            let valid_repo = repo.split_once('/').is_some_and(|(owner, name)| {
                !owner.is_empty()
                    && !name.is_empty()
                    && !name.contains('/')
                    && !repo.chars().any(char::is_whitespace)
            });
            if !valid_repo {
                return Err(format!(
                    "providers-catalog.json {prefix}.sourceRepo 必须为不含空白字符的 owner/repo 格式"
                ));
            }
        }
        if let Some(checkin) = &entry.checkin {
            validate_catalog_url(
                &checkin.base_url,
                &format!("{prefix}.checkin.baseUrl"),
                allow_loopback,
            )?;
            validate_catalog_path(
                &checkin.balance_path,
                &format!("{prefix}.checkin.balancePath"),
            )?;
            validate_catalog_path(
                &checkin.user_info_path,
                &format!("{prefix}.checkin.userInfoPath"),
            )?;
            if let Some(path) = &checkin.checkin_path {
                validate_catalog_path(path, &format!("{prefix}.checkin.checkinPath"))?;
            }
            if let Some(path) = &checkin.login_path {
                validate_catalog_path(path, &format!("{prefix}.checkin.loginPath"))?;
            }
            if let Some(path) = &checkin.status_path {
                validate_catalog_path(path, &format!("{prefix}.checkin.statusPath"))?;
            }
            if let Some(path) = &checkin.checkin_status_path {
                validate_catalog_path(path, &format!("{prefix}.checkin.checkinStatusPath"))?;
            }
            if let Some(dialect) = &checkin.dialect
                && !KNOWN_DIALECTS.contains(&dialect.as_str())
            {
                return Err(format!(
                    "providers-catalog.json {prefix}.checkin.dialect 不受支持: {dialect}"
                ));
            }
            if let Some(names) = &checkin.waf_cookie_names {
                for (name_idx, name) in names.iter().enumerate() {
                    validate_no_sensitive_value(
                        name,
                        &format!("{prefix}.checkin.wafCookieNames[{name_idx}]"),
                    )?;
                }
            }
            if let Some(cdk) = &checkin.cdk {
                validate_catalog_url(
                    &cdk.cdk_source_url,
                    &format!("{prefix}.checkin.cdk.cdkSourceUrl"),
                    allow_loopback,
                )?;
                if let Some(path) = &cdk.topup_path {
                    validate_catalog_path(path, &format!("{prefix}.checkin.cdk.topupPath"))?;
                }
            }
            if let Some(oauth) = &checkin.oauth {
                validate_catalog_path(
                    &oauth.oauth_state_path,
                    &format!("{prefix}.checkin.oauth.oauthStatePath"),
                )?;
            }
        }
        if let Some(platforms) = &entry.platforms {
            let map = platforms
                .as_object()
                .ok_or_else(|| format!("providers-catalog.json {prefix}.platforms 必须是对象"))?;
            for (platform_key, override_val) in map {
                if let Some(obj) = override_val.as_object() {
                    for url_key in ["baseUrl", "baseURL", "websiteUrl", "apiKeyUrl"] {
                        if let Some(url_str) = obj.get(url_key).and_then(|v| v.as_str()) {
                            validate_catalog_url(
                                url_str,
                                &format!("{prefix}.platforms.{platform_key}.{url_key}"),
                                allow_loopback,
                            )?;
                        }
                    }
                }
            }
        }
    }

    Ok(catalog)
}

/// Get the parsed bundled providers catalog (single source of truth).
pub fn get_providers_catalog() -> &'static ProvidersCatalog {
    &PROVIDERS_CATALOG
}

/// Look up a bundled catalog entry by its stable `builtin-*` ID.
pub fn get_catalog_entry_by_id(id: &str) -> Option<&'static CatalogProviderEntry> {
    get_providers_catalog()
        .providers
        .iter()
        .find(|entry| entry.id == id)
}

// 只预计算随程序发布的目录地址，保留原顺序和所有声明。每次匹配仍检查当前站点。
pub(super) fn bundled_checkin_entries()
-> impl Iterator<Item = (&'static CatalogProviderEntry, Option<&'static str>)> {
    static ENTRIES: LazyLock<Vec<(&CatalogProviderEntry, Option<String>)>> = LazyLock::new(|| {
        get_providers_catalog()
            .providers
            .iter()
            .filter_map(|entry| {
                let config = entry.checkin.as_ref()?;
                Some((entry, normalized_base_url(&config.base_url)))
            })
            .collect()
    });
    ENTRIES.iter().map(|(entry, url)| (*entry, url.as_deref()))
}

/// 获取所有内置提供商
pub fn get_builtin_providers() -> Vec<BuiltinProvider> {
    get_providers_catalog()
        .providers
        .iter()
        .filter_map(CatalogProviderEntry::to_builtin_provider)
        .collect()
}

/// 根据 ID 获取内置提供商
pub fn get_builtin_provider_by_id(id: &str) -> Option<BuiltinProvider> {
    get_providers_catalog()
        .providers
        .iter()
        .find(|entry| entry.id == id)
        .and_then(CatalogProviderEntry::to_builtin_provider)
}

/// Resolve the builtin provider behind a stored `CheckinProvider`.
///
/// A persisted identity is authoritative, even when its catalog entry is unknown.
/// Only legacy rows resolve by name and then by normalized base URL.
pub fn resolve_builtin_for_provider(provider: &CheckinProvider) -> Option<BuiltinProvider> {
    if let Some(id) = &provider.builtin_id {
        return get_builtin_provider_by_id(id);
    }
    let derived_id = format!("builtin-{}", provider.name.to_lowercase());
    bundled_checkin_entries()
        .find(|(entry, _)| entry.name == provider.name || entry.id == derived_id)
        .or_else(|| {
            let url = normalized_base_url(&provider.base_url)?;
            bundled_checkin_entries().find(|(_, base)| *base == Some(url.as_str()))
        })
        .and_then(|(entry, _)| entry.to_builtin_provider())
}

/// Catalog identities claimed by a saved row, independent of protocol resolution.
/// A legacy name or stored ID can disagree with the actual endpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogBinding {
    ids: Vec<String>,
    conflict: bool,
}

pub(crate) fn normalized_base_url(url: &str) -> Option<String> {
    let url = reqwest::Url::parse(url).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    // 先解析点路径，再去除末尾斜杠，保留同主机下不同部署的路径。
    Some(url.as_str().trim_end_matches('/').to_owned())
}

impl CatalogBinding {
    /// Inspect the saved identity and address without modifying the provider.
    pub fn inspect(provider: &CheckinProvider) -> Self {
        let mut ids = Vec::new();
        let mut conflict = false;
        let derived_id = format!("builtin-{}", provider.name.to_lowercase());
        let url = normalized_base_url(&provider.base_url);
        for (entry, base) in bundled_checkin_entries() {
            let same_address = url.is_some() && base == url.as_deref();
            if same_address
                || provider.id == entry.id
                || provider.builtin_id.as_ref() == Some(&entry.id)
                || provider.name == entry.name
                || derived_id == entry.id
            {
                conflict |= !same_address
                    || provider
                        .builtin_id
                        .as_ref()
                        .is_some_and(|id| *id != entry.id);
                ids.push(entry.id.clone());
            }
        }
        Self {
            conflict: conflict || ids.len() > 1,
            ids,
        }
    }

    /// Any claim prevents adding a second copy of that catalog site.
    pub fn claims(&self, id: &str) -> bool {
        self.ids.iter().any(|saved| saved == id)
    }

    pub(super) fn overlaps(&self, other: &Self) -> bool {
        self.ids.iter().any(|id| other.claims(id))
    }

    /// Conflicting identities or addresses require review before enrollment.
    pub fn requires_review(&self) -> bool {
        self.conflict
    }
}

/// 检查是否是内置提供商 ID
#[allow(dead_code)]
pub fn is_builtin_provider_id(id: &str) -> bool {
    id.starts_with("builtin-")
}

/// The catalog v1 site behind a saved row, only when its address is the catalog address.
pub fn new_api_v1_site(provider: &CheckinProvider) -> Option<BuiltinProvider> {
    let site = resolve_builtin_for_provider(provider)?;
    (site.is_new_api_v1()
        && provider.builtin_id.as_deref() == Some(site.id.as_str())
        && normalized_base_url(&provider.base_url).is_some()
        && normalized_base_url(&provider.base_url) == normalized_base_url(&site.base_url))
    .then_some(site)
}

/// Check-in path actually requested for a saved row.
///
/// 升级前加入的 v1 站点行仍保存已退役的 `/api/user/sign_in`。只在请求时换算为目录路径，
/// 不改写本地行，以免改变已绑定的账户身份。其余路径原样保留。
pub fn effective_checkin_path(provider: &CheckinProvider) -> String {
    if provider.checkin_path == RETIRED_SIGN_IN_PATH
        && let Some(path) = new_api_v1_site(provider).and_then(|site| site.checkin_path)
    {
        return path;
    }
    provider.checkin_path.clone()
}

/// Full check-in URL for a saved row; see [`effective_checkin_path`].
pub fn effective_checkin_url(provider: &CheckinProvider) -> String {
    format!(
        "{}{}",
        provider.base_url.trim_end_matches('/'),
        effective_checkin_path(provider)
    )
}

/// Safe browser login URL for a saved row when its catalog entry declares a valid `login_path`.
///
/// 仅在地址与目录一致且 `login_path` 为不含 `..` / `?` / `#` / `\` 的 ASCII 绝对路径时拼接。
pub fn safe_login_url(provider: &CheckinProvider) -> Option<String> {
    let origin = crate::protocol::validated_origin(provider)?;
    let site = resolve_builtin_for_provider(provider)?;
    if normalized_base_url(&provider.base_url).is_none()
        || normalized_base_url(&provider.base_url) != normalized_base_url(&site.base_url)
    {
        return None;
    }
    let login_path = site.login_path.as_deref()?;
    if !login_path.starts_with('/')
        || login_path.len() < 2
        || !login_path.bytes().all(|b| b.is_ascii_graphic())
        || login_path.contains("..")
        || login_path.contains(['?', '#', '\\'])
    {
        return None;
    }
    Some(format!("{origin}{login_path}"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// 改造前硬编码 vec 的关键字段对照表（迁移期 golden 数据，顺序与原 vec 一致）:
    /// (id, name, domain, base_url, icon, category, github_client_id, linuxdo_client_id)
    type GoldenRow = (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        Option<&'static str>,
        Option<&'static str>,
    );

    const GOLDEN_PROVIDERS: &[GoldenRow] = &[
        (
            "builtin-anyrouter",
            "AnyRouter",
            "anyrouter.top",
            "https://anyrouter.top",
            "🌐",
            "waf_required",
            None,
            None,
        ),
        (
            "builtin-agentrouter",
            "AgentRouter",
            "agentrouter.org",
            "https://agentrouter.org",
            "🤖",
            "special",
            None,
            None,
        ),
        (
            "builtin-coderouter",
            "CodeRouter",
            "api.codemirror.codes",
            "https://api.codemirror.codes",
            "💻",
            "balance_only",
            None,
            None,
        ),
        (
            "builtin-runawaytime",
            "RunAnytime",
            "runanytime.hxi.me",
            "https://runanytime.hxi.me",
            "⏱️",
            "cf_required",
            None,
            None,
        ),
        (
            "builtin-elysiver",
            "Elysiver",
            "elysiver.h-e.top",
            "https://elysiver.h-e.top",
            "🌸",
            "cf_required",
            None,
            None,
        ),
        (
            "builtin-hotaru",
            "Hotaru",
            "hotaruapi.com",
            "https://hotaruapi.com",
            "🔥",
            "cf_required",
            None,
            None,
        ),
        (
            "builtin-b4u",
            "B4U",
            "b4u.qzz.io",
            "https://b4u.qzz.io",
            "🎲",
            "cf_required",
            None,
            None,
        ),
        (
            "builtin-x666",
            "x666",
            "x666.me",
            "https://x666.me",
            "🎰",
            "cdk",
            None,
            None,
        ),
        (
            "builtin-codex-cab",
            "Codex.cab",
            "codex.cab",
            "https://codex.cab",
            "📝",
            "standard",
            None,
            Some("nYxyCYi7VDrfjNn2rBM8VkPaKNKxWEx1"),
        ),
        (
            "builtin-clove",
            "Clove",
            "clove.cc.cd",
            "https://clove.cc.cd",
            "🍀",
            "standard",
            None,
            Some("Lr8C2Ny7JPr7c4YqysaDtVEqkO1a9eL7"),
        ),
        (
            "builtin-npcodex",
            "NPCodex",
            "npcodex.kiroxubei.tech",
            "https://npcodex.kiroxubei.tech",
            "🔮",
            "standard",
            None,
            Some("APUcB3LChvSGi3FmkODZx6Ij2038mkHY"),
        ),
        (
            "builtin-muapi",
            "MuAPI",
            "ai.muapi.cn",
            "https://ai.muapi.cn",
            "🎵",
            "standard",
            None,
            Some("WKD07GTaaAQcPi15BAfmIHMMCg1BG95t"),
        ),
        (
            "builtin-feisakura",
            "Feisakura",
            "api.feisakura.fun",
            "https://api.feisakura.fun",
            "🌸",
            "standard",
            None,
            Some("XPXmWksr3NcH2aiz0MgqK5jtEmfdfZ0Q"),
        ),
        (
            "builtin-xionger",
            "Xionger",
            "api.xionger.ccwu.cc",
            "https://api.xionger.ccwu.cc",
            "🐻",
            "standard",
            None,
            Some("SYU8YV8Dd0PHmBnNCcjmGIhYfDnmPtBc"),
        ),
        (
            "builtin-einzieg",
            "Einzieg",
            "api.einzieg.site",
            "https://api.einzieg.site",
            "⚡",
            "standard",
            None,
            Some("aBambSqvDqCgTW8fCarJBeQji8M5RATf"),
        ),
        (
            "builtin-2020111",
            "2020111",
            "api.2020111.xyz",
            "https://api.2020111.xyz",
            "🔢",
            "standard",
            None,
            Some("gnyvfmAfXrnYrt9ierq3Onj1ADvdVmmm"),
        ),
        (
            "builtin-361888",
            "361888",
            "api.361888.xyz",
            "https://api.361888.xyz",
            "🎰",
            "standard",
            None,
            Some("ze9QLEoERDgCdFnlBJeB0uASPwOTVyfM"),
        ),
        (
            "builtin-yyds",
            "YYDS",
            "yyds.215.im",
            "https://yyds.215.im",
            "🏆",
            "standard",
            None,
            Some("BvCzH7KoNBVpQIfdWCgUMIGaPMOpgbwI"),
        ),
        (
            "builtin-anthorpic",
            "Anthorpic",
            "anthorpic.us.ci",
            "https://anthorpic.us.ci",
            "🤖",
            "standard",
            None,
            Some("nNzrggkmAew2bJYxCgC2iaU6IYcaWt8S"),
        ),
        (
            "builtin-nanohajimi",
            "Nanohajimi",
            "free.nanohajimi.mom",
            "https://free.nanohajimi.mom",
            "🌟",
            "standard",
            None,
            Some("svkUqtRyhOJMULQ1Zfnfhvv9ALSnANhf"),
        ),
        (
            "builtin-zapi-aicc0",
            "ZAPI",
            "zapi.aicc0.com",
            "https://zapi.aicc0.com",
            "🧩",
            "standard",
            Some("Ov23linrAuNoCCMoztG7"),
            Some("Tm30iXRcGTM9oyVreW3edvCNGO5kPEWX"),
        ),
        (
            "builtin-llmapi-vhuds",
            "LLMAPI",
            "llmapi.vhuds.com",
            "https://llmapi.vhuds.com",
            "💡",
            "standard",
            None,
            Some("aiepRPewQgwTPbUIq8Z4muSYw76NFSUZ"),
        ),
        (
            "builtin-muyuan",
            "Muyuan",
            "muyuan.do",
            "https://muyuan.do",
            "🎌",
            "waf_required",
            None,
            None,
        ),
    ];

    #[test]
    fn test_get_builtin_providers() {
        let providers = get_builtin_providers();
        assert!(
            providers.len() >= 70,
            "expected expanded catalog >= 70, got {}",
            providers.len()
        );
        let sub2api_count = providers
            .iter()
            .filter(|p| p.dialect.as_deref() == Some(SUB2API))
            .count();
        assert!(
            sub2api_count >= 10,
            "expected >= 10 Sub2API entries, got {sub2api_count}"
        );
        assert_eq!(
            providers[..23]
                .iter()
                .filter(|p| p.category == "standard")
                .count(),
            14
        );

        let anyrouter = providers.iter().find(|p| p.name == "AnyRouter").unwrap();
        assert!(anyrouter.supports_checkin);
        assert!(anyrouter.requires_waf_bypass);
        assert!(!anyrouter.requires_cf_clearance);
        assert_eq!(anyrouter.category, "waf_required");

        let agentrouter = providers.iter().find(|p| p.name == "AgentRouter").unwrap();
        assert!(agentrouter.checkin_bugged);
        assert_eq!(agentrouter.category, "special");

        let coderouter = providers.iter().find(|p| p.name == "CodeRouter").unwrap();
        assert!(!coderouter.supports_checkin);
        assert_eq!(coderouter.category, "balance_only");

        let hotaru = providers.iter().find(|p| p.name == "Hotaru").unwrap();
        assert!(hotaru.requires_cf_clearance);
        assert!(!hotaru.requires_waf_bypass);
        assert_eq!(hotaru.category, "cf_required");

        let llmapi = providers.iter().find(|p| p.name == "LLMAPI").unwrap();
        assert!(llmapi.supports_checkin);
        assert!(!llmapi.requires_waf_bypass);
        assert_eq!(llmapi.category, "standard");
    }

    /// Golden test: 前 23 条内置站点投影结果与改造前硬编码 vec 的关键字段逐一等价（含顺序）
    #[test]
    fn test_golden_identity_matches_pre_migration_hardcode() {
        let providers = get_builtin_providers();
        assert!(providers.len() >= GOLDEN_PROVIDERS.len());

        for (provider, golden) in providers[..GOLDEN_PROVIDERS.len()]
            .iter()
            .zip(GOLDEN_PROVIDERS.iter())
        {
            let (id, name, domain, base_url, icon, category, github_id, linuxdo_id) = golden;
            assert_eq!(provider.id, *id, "id mismatch for {id}");
            assert_eq!(provider.name, *name, "name mismatch for {id}");
            assert_eq!(provider.domain, *domain, "domain mismatch for {id}");
            assert_eq!(provider.base_url, *base_url, "base_url mismatch for {id}");
            assert_eq!(provider.icon, *icon, "icon mismatch for {id}");
            assert_eq!(provider.category, *category, "category mismatch for {id}");
            assert_eq!(
                provider
                    .oauth_config
                    .as_ref()
                    .and_then(|o| o.github_client_id.as_deref()),
                *github_id,
                "github_client_id mismatch for {id}"
            );
            assert_eq!(
                provider
                    .oauth_config
                    .as_ref()
                    .and_then(|o| o.linuxdo_client_id.as_deref()),
                *linuxdo_id,
                "linuxdo_client_id mismatch for {id}"
            );
        }
    }

    /// Golden test: 既有 14 个标准 NewAPI 公益站的共享字段与改造前 standard_provider() 等价
    #[test]
    fn test_golden_standard_provider_invariants() {
        let providers = get_builtin_providers();
        let standard: Vec<_> = providers[..GOLDEN_PROVIDERS.len()]
            .iter()
            .filter(|p| p.category == "standard")
            .collect();
        assert_eq!(standard.len(), 14);

        for p in standard {
            assert_eq!(
                p.description,
                format!("{} 公益 AI 中转站", p.name),
                "description mismatch for {}",
                p.id
            );
            assert_eq!(p.checkin_path.as_deref(), Some("/api/user/checkin"));
            assert_eq!(p.balance_path, "/api/user/self");
            assert_eq!(p.user_info_path, "/api/user/self");
            assert_eq!(p.auth_header, "Authorization");
            assert_eq!(p.auth_prefix, "Bearer");
            assert!(p.supports_checkin);
            assert!(!p.requires_waf_bypass);
            assert!(!p.requires_cf_clearance);
            assert!(!p.checkin_bugged);
            assert!(p.cdk_config.is_none());
            let oauth = p.oauth_config.as_ref().unwrap();
            assert_eq!(oauth.oauth_state_path, "/api/oauth/state");
        }
    }

    /// Golden test: 8 个特殊机制站的全部关键字段与改造前硬编码等价
    #[test]
    fn test_golden_special_providers_match_pre_migration_hardcode() {
        let anyrouter = get_builtin_provider_by_id("builtin-anyrouter").unwrap();
        assert_eq!(
            anyrouter.description,
            "主流 AI 中转站（New API v1），支持多模型，需要 WAF 验证"
        );
        assert_eq!(anyrouter.checkin_path.as_deref(), Some("/api/user/checkin"));
        assert_eq!(anyrouter.dialect.as_deref(), Some(NEW_API_V1));
        assert_eq!(anyrouter.login_path.as_deref(), Some("/sign-in"));
        assert!(anyrouter.is_new_api_v1());
        assert_eq!(anyrouter.balance_path, "/api/user/self");
        assert_eq!(anyrouter.user_info_path, "/api/user/self");
        assert_eq!(anyrouter.auth_header, "Authorization");
        assert_eq!(anyrouter.auth_prefix, "Bearer");
        assert!(anyrouter.supports_checkin);
        assert!(anyrouter.requires_waf_bypass);
        assert!(!anyrouter.requires_cf_clearance);
        assert!(!anyrouter.checkin_bugged);
        assert!(anyrouter.cdk_config.is_none());
        let anyrouter_oauth = anyrouter.oauth_config.as_ref().unwrap();
        assert_eq!(anyrouter_oauth.github_client_id, None);
        assert_eq!(anyrouter_oauth.linuxdo_client_id, None);
        assert_eq!(anyrouter_oauth.oauth_state_path, "/api/oauth/state");

        let agentrouter = get_builtin_provider_by_id("builtin-agentrouter").unwrap();
        assert_eq!(
            agentrouter.description,
            "AI 代理路由站，查询用户信息时自动签到"
        );
        assert_eq!(agentrouter.checkin_path, None);
        assert_eq!(agentrouter.dialect.as_deref(), Some(SELF_AUTO));
        assert!(agentrouter.supports_checkin);
        assert!(!agentrouter.requires_waf_bypass);
        assert!(agentrouter.checkin_bugged);
        assert!(agentrouter.cdk_config.is_none());
        assert!(agentrouter.oauth_config.is_some());

        let coderouter = get_builtin_provider_by_id("builtin-coderouter").unwrap();
        assert_eq!(coderouter.description, "代码镜像 AI 中转站，仅支持余额查询");
        assert_eq!(coderouter.checkin_path, None);
        assert!(!coderouter.supports_checkin);
        assert!(coderouter.cdk_config.is_none());
        assert!(coderouter.oauth_config.is_none());

        let runawaytime = get_builtin_provider_by_id("builtin-runawaytime").unwrap();
        assert_eq!(
            runawaytime.description,
            "公益 AI 中转站，需要 Cloudflare 绕过，支持 CDK 充值"
        );
        assert_eq!(runawaytime.checkin_path, None);
        assert!(!runawaytime.supports_checkin);
        assert!(runawaytime.requires_cf_clearance);
        let runawaytime_cdk = runawaytime.cdk_config.as_ref().unwrap();
        assert_eq!(runawaytime_cdk.cdk_type, "runawaytime");
        assert_eq!(runawaytime_cdk.cdk_source_url, "https://fuli.hxi.me");
        assert_eq!(
            runawaytime_cdk.topup_path.as_deref(),
            Some("/api/user/topup")
        );
        assert!(runawaytime_cdk.requires_cdk_cookies);
        assert!(!runawaytime_cdk.requires_access_token);
        assert!(runawaytime.oauth_config.is_none());

        let elysiver = get_builtin_provider_by_id("builtin-elysiver").unwrap();
        assert_eq!(elysiver.description, "公益 AI 中转站，需要 Cloudflare 绕过");
        assert_eq!(elysiver.checkin_path.as_deref(), Some("/api/user/checkin"));
        assert!(elysiver.supports_checkin);
        assert!(elysiver.requires_cf_clearance);
        assert!(elysiver.cdk_config.is_none());

        let hotaru = get_builtin_provider_by_id("builtin-hotaru").unwrap();
        assert_eq!(hotaru.description, "公益 AI 中转站，需要 Cloudflare 绕过");
        assert_eq!(hotaru.checkin_path.as_deref(), Some("/api/user/checkin"));
        assert!(hotaru.supports_checkin);
        assert!(hotaru.requires_cf_clearance);

        let b4u = get_builtin_provider_by_id("builtin-b4u").unwrap();
        assert_eq!(
            b4u.description,
            "公益 AI 中转站，需要 Cloudflare 绕过，支持 CDK 充值"
        );
        assert_eq!(b4u.checkin_path, None);
        assert!(!b4u.supports_checkin);
        assert!(b4u.requires_cf_clearance);
        let b4u_cdk = b4u.cdk_config.as_ref().unwrap();
        assert_eq!(b4u_cdk.cdk_type, "b4u");
        assert_eq!(b4u_cdk.cdk_source_url, "https://tw.b4u.qzz.io");
        assert_eq!(b4u_cdk.topup_path.as_deref(), Some("/api/user/topup"));
        assert!(b4u_cdk.requires_cdk_cookies);
        assert!(!b4u_cdk.requires_access_token);

        let x666 = get_builtin_provider_by_id("builtin-x666").unwrap();
        assert_eq!(
            x666.description,
            "公益 AI 中转站，通过 up.x666.me 抽奖获取额度"
        );
        assert_eq!(x666.checkin_path, None);
        assert!(!x666.supports_checkin);
        assert!(!x666.requires_waf_bypass);
        assert!(!x666.requires_cf_clearance);
        let x666_cdk = x666.cdk_config.as_ref().unwrap();
        assert_eq!(x666_cdk.cdk_type, "x666");
        assert_eq!(x666_cdk.cdk_source_url, "https://up.x666.me");
        assert_eq!(x666_cdk.topup_path, None);
        assert!(!x666_cdk.requires_cdk_cookies);
        assert!(x666_cdk.requires_access_token);
    }

    #[test]
    fn test_standard_providers_include_oauth_metadata() {
        let providers = get_builtin_providers();
        assert!(
            providers[..GOLDEN_PROVIDERS.len()]
                .iter()
                .filter(|p| p.category == "standard")
                .all(|p| p.oauth_config.is_some())
        );

        let codex_cab = get_builtin_provider_by_id("builtin-codex-cab").unwrap();
        let codex_cab_oauth = codex_cab.oauth_config.as_ref().unwrap();
        assert_eq!(codex_cab_oauth.github_client_id, None);
        assert_eq!(
            codex_cab_oauth.linuxdo_client_id.as_deref(),
            Some("nYxyCYi7VDrfjNn2rBM8VkPaKNKxWEx1")
        );
        assert_eq!(codex_cab_oauth.oauth_state_path, "/api/oauth/state");

        let zapi = get_builtin_provider_by_id("builtin-zapi-aicc0").unwrap();
        let zapi_oauth = zapi.oauth_config.as_ref().unwrap();
        assert_eq!(
            zapi_oauth.github_client_id.as_deref(),
            Some("Ov23linrAuNoCCMoztG7")
        );
        assert_eq!(
            zapi_oauth.linuxdo_client_id.as_deref(),
            Some("Tm30iXRcGTM9oyVreW3edvCNGO5kPEWX")
        );
        assert_eq!(zapi_oauth.oauth_state_path, "/api/oauth/state");
    }

    #[test]
    fn test_all_providers_have_unique_ids() {
        let providers = get_builtin_providers();
        let mut ids: Vec<&str> = providers.iter().map(|p| p.id.as_str()).collect();
        let total = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), total, "Duplicate provider IDs detected");
    }

    #[test]
    fn test_all_providers_have_valid_urls() {
        let providers = get_builtin_providers();
        for p in &providers {
            assert!(
                p.base_url.starts_with("https://"),
                "Provider {} base_url must start with https://",
                p.name
            );
            assert!(
                !p.base_url.ends_with('/'),
                "Provider {} base_url should not end with /",
                p.name
            );
        }
    }

    #[test]
    fn test_is_builtin_provider_id() {
        assert!(is_builtin_provider_id("builtin-anyrouter"));
        assert!(!is_builtin_provider_id("custom-provider-123"));
    }

    #[test]
    fn test_get_builtin_provider_by_id() {
        assert!(get_builtin_provider_by_id("builtin-anyrouter").is_some());
        assert!(get_builtin_provider_by_id("builtin-zapi-aicc0").is_some());
        assert!(get_builtin_provider_by_id("builtin-nonexistent").is_none());
    }

    #[test]
    fn test_to_checkin_provider_sets_builtin_id() {
        let anyrouter = get_builtin_provider_by_id("builtin-anyrouter").unwrap();
        let provider = anyrouter.to_checkin_provider();
        assert_eq!(provider.builtin_id.as_deref(), Some("builtin-anyrouter"));
    }

    #[test]
    fn test_resolve_builtin_prefers_builtin_id_after_rename() {
        // 改名后的 provider：name/base_url 都对不上，builtin_id 仍能精确反查
        let mut renamed =
            CheckinProvider::new("我的中转站".to_string(), "https://example.com".to_string());
        renamed.builtin_id = Some("builtin-runawaytime".to_string());

        let resolved = resolve_builtin_for_provider(&renamed).unwrap();
        assert_eq!(resolved.id, "builtin-runawaytime");
        assert!(resolved.cdk_config.is_some());

        // 旧数据（无 builtin_id）按 name 回退匹配
        let legacy =
            CheckinProvider::new("AnyRouter".to_string(), "https://anyrouter.top".to_string());
        let resolved = resolve_builtin_for_provider(&legacy).unwrap();
        assert_eq!(resolved.id, "builtin-anyrouter");

        // 既无 builtin_id 又对不上 name 的自定义站返回 None
        let custom = CheckinProvider::new(
            "My Custom".to_string(),
            "https://custom.example".to_string(),
        );
        assert!(resolve_builtin_for_provider(&custom).is_none());
    }

    #[test]
    fn legacy_resolution_and_claims_follow_changes_to_the_same_saved_site() {
        let mut site =
            CheckinProvider::new("Custom".into(), "https://ANYROUTER.top:443/old/../".into());
        assert_eq!(
            resolve_builtin_for_provider(&site).unwrap().id,
            "builtin-anyrouter"
        );
        let binding = CatalogBinding::inspect(&site);
        assert!(binding.claims("builtin-anyrouter"));
        assert!(!binding.requires_review());

        site.base_url = "https://anyrouter.top/other".into();
        assert!(resolve_builtin_for_provider(&site).is_none());
        assert!(!CatalogBinding::inspect(&site).claims("builtin-anyrouter"));

        site.name = "AnyRouter".into();
        site.base_url = "https://codex.cab".into();
        assert_eq!(
            resolve_builtin_for_provider(&site).unwrap().id,
            "builtin-anyrouter"
        );
        let binding = CatalogBinding::inspect(&site);
        assert!(binding.claims("builtin-anyrouter"));
        assert!(binding.claims("builtin-codex-cab"));
        assert!(binding.requires_review());

        site.builtin_id = Some("builtin-unknown".into());
        assert!(resolve_builtin_for_provider(&site).is_none());
        assert!(CatalogBinding::inspect(&site).requires_review());
    }

    #[test]
    fn test_catalog_rejects_wrong_schema_version() {
        let mut value: serde_json::Value = serde_json::from_str(PROVIDERS_CATALOG_JSON).unwrap();
        value["schemaVersion"] = serde_json::json!(999);
        let tampered = serde_json::to_string(&value).unwrap();

        let err = parse_providers_catalog(&tampered).unwrap_err();
        assert!(err.contains("schemaVersion"), "unexpected error: {err}");
        assert!(err.contains("999"), "unexpected error: {err}");
    }

    #[test]
    fn test_catalog_rejects_invalid_json() {
        let err = parse_providers_catalog("{ not json").unwrap_err();
        assert!(err.contains("解析失败"), "unexpected error: {err}");
    }

    #[test]
    fn test_catalog_serde_roundtrip() {
        let catalog = parse_providers_catalog(PROVIDERS_CATALOG_JSON).unwrap();
        let serialized = serde_json::to_string(&catalog).unwrap();
        let reparsed = parse_providers_catalog(&serialized).unwrap();
        assert_eq!(catalog, reparsed);
    }

    /// platforms 块只允许出现非敏感字段（绝不能携带任何密钥/凭证）
    #[test]
    fn test_platforms_blocks_contain_no_sensitive_fields() {
        fn assert_keys_safe(value: &serde_json::Value, path: &str) {
            const FORBIDDEN: &[&str] = &["token", "secret", "password", "cookie", "credential"];
            if let serde_json::Value::Object(map) = value {
                for (key, child) in map {
                    let lowered = key.to_lowercase();
                    for forbidden in FORBIDDEN {
                        assert!(
                            !lowered.contains(forbidden),
                            "sensitive key '{key}' found at {path}"
                        );
                    }
                    // apiKeyUrl（取 key 的文档地址）是模板契约允许的字段，其余含 key 的字段一律拒绝
                    if lowered.contains("key") {
                        assert_eq!(
                            key, "apiKeyUrl",
                            "unexpected key-like field '{key}' at {path}"
                        );
                    }
                    assert_keys_safe(child, &format!("{path}.{key}"));
                }
            }
        }

        for entry in &get_providers_catalog().providers {
            if let Some(platforms) = &entry.platforms {
                assert_keys_safe(platforms, &entry.id);
            }
        }
    }

    /// 标准 NewAPI 公益站必须带 claude/codex override，且 baseUrl 与签到 baseUrl 一致
    #[test]
    fn test_standard_providers_have_platform_overrides() {
        for entry in &get_providers_catalog().providers {
            if entry.checkin_category.as_deref() != Some("standard") {
                continue;
            }

            let checkin = entry.checkin.as_ref().unwrap();
            let platforms = entry
                .platforms
                .as_ref()
                .unwrap_or_else(|| panic!("standard provider {} missing platforms", entry.id));

            for platform in ["claude", "codex"] {
                let base_url = platforms
                    .get(platform)
                    .and_then(|p| p.get("baseUrl"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_else(|| {
                        panic!("standard provider {} missing {platform}.baseUrl", entry.id)
                    });
                assert_eq!(
                    base_url, checkin.base_url,
                    "baseUrl mismatch for {}",
                    entry.id
                );
            }
        }
    }

    #[test]
    fn test_catalog_validator_rejects_unsafe_entries() {
        let base =
            |override_json: &str| format!(r#"{{"schemaVersion":1,"providers":[{override_json}]}}"#);
        let valid_entry = r#"{"id":"builtin-demo","name":"Demo","description":"Desc","domain":"demo.invalid","icon":"G","bizCategory":"community","sourceRepo":"owner/repo","catalogUpdatedAt":"2026-12-18","maintenanceStatus":"active","checkin":{"baseUrl":"https://demo.invalid","dialect":"sub2api","statusPath":"/api/v1/settings/public","checkinStatusPath":"/api/v1/redeem/checkin/status","checkinPath":"/api/v1/redeem/checkin","balancePath":"/api/v1/auth/me","userInfoPath":"/api/v1/auth/me","authHeader":"Authorization","authPrefix":"Bearer","supportsCheckin":true,"requiresWafBypass":false,"requiresCfClearance":false,"checkinBugged":false}}"#;
        assert!(parse_and_validate_providers_catalog(&base(valid_entry), false).is_ok());

        // 非 HTTPS
        let http_entry = valid_entry.replace("https://demo.invalid", "http://demo.invalid");
        assert!(parse_and_validate_providers_catalog(&base(&http_entry), false).is_err());
        // userinfo
        let userinfo_entry =
            valid_entry.replace("https://demo.invalid", "https://user:pass@demo.invalid");
        assert!(parse_and_validate_providers_catalog(&base(&userinfo_entry), false).is_err());
        // 非法路径 traversal
        let bad_path = valid_entry.replace("/api/v1/redeem/checkin", "/api/../evil");
        assert!(parse_and_validate_providers_catalog(&base(&bad_path), false).is_err());
        // 未知方言
        let bad_dialect = valid_entry.replace("sub2api", "unknown_proto");
        assert!(parse_and_validate_providers_catalog(&base(&bad_dialect), false).is_err());
        // 敏感键名
        let secret_entry = valid_entry.replace(
            r#""name":"Demo""#,
            r#""name":"Demo","apiKey":"should-reject""#,
        );
        assert!(parse_and_validate_providers_catalog(&base(&secret_entry), false).is_err());
        // 重复 ID
        let dup = format!(r#"{{"schemaVersion":1,"providers":[{valid_entry},{valid_entry}]}}"#);
        assert!(parse_and_validate_providers_catalog(&dup, false).is_err());
        // 仅在 allow_loopback=true 时放行回环 HTTP（主机名大小写不敏感）
        let loopback = valid_entry.replace("https://demo.invalid", "http://127.0.0.1:9999");
        assert!(parse_and_validate_providers_catalog(&base(&loopback), false).is_err());
        assert!(parse_and_validate_providers_catalog(&base(&loopback), true).is_ok());
        let upper_loopback = valid_entry.replace("https://demo.invalid", "http://LOCALHOST:9999");
        assert!(parse_and_validate_providers_catalog(&base(&upper_loopback), false).is_err());
        assert!(parse_and_validate_providers_catalog(&base(&upper_loopback), true).is_ok());
        // sourceRepo 拒绝空白字符
        let spaced_repo = valid_entry.replace("owner/repo", "owner /repo");
        assert!(parse_and_validate_providers_catalog(&base(&spaced_repo), false).is_err());
        // entry.id 拒绝非法字符与超长 ID
        let bad_id = valid_entry.replace("builtin-demo", "builtin-bad/id");
        assert!(parse_and_validate_providers_catalog(&base(&bad_id), false).is_err());
        let long_id = format!("builtin-{}", "a".repeat(125));
        let long_id_entry = valid_entry.replace("builtin-demo", &long_id);
        assert!(parse_and_validate_providers_catalog(&base(&long_id_entry), false).is_err());
        // 非敏感值扫描：拒绝 nap_、eyJ JWT 前缀、sk- 密钥前缀
        let nap_desc = valid_entry.replace("Desc", "leak nap_1234567890");
        assert!(parse_and_validate_providers_catalog(&base(&nap_desc), false).is_err());
        let jwt_tag = valid_entry.replace(
            r#""name":"Demo""#,
            r#""name":"Demo","tags":["eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig"]"#,
        );
        assert!(parse_and_validate_providers_catalog(&base(&jwt_tag), false).is_err());
        let sk_alias = valid_entry.replace(
            r#""name":"Demo""#,
            r#""name":"Demo","aliases":["sk-proj-123456"]"#,
        );
        assert!(parse_and_validate_providers_catalog(&base(&sk_alias), false).is_err());
        let sk_waf = valid_entry.replace(
            r#""requiresWafBypass":false"#,
            r#""requiresWafBypass":false,"wafCookieNames":["sk-secret999"]"#,
        );
        assert!(parse_and_validate_providers_catalog(&base(&sk_waf), false).is_err());
        // 普通英文词如 task-runner 不误报
        let safe_desc = valid_entry.replace("Desc", "A task-runner relay");
        assert!(parse_and_validate_providers_catalog(&base(&safe_desc), false).is_ok());
    }

    #[test]
    fn test_new_api_v1_effective_path_and_safe_login_url() {
        let builtin = get_builtin_provider_by_id("builtin-anyrouter").unwrap();
        let mut bound = builtin.to_checkin_provider();
        assert!(new_api_v1_site(&bound).is_some());
        assert_eq!(
            safe_login_url(&bound).as_deref(),
            Some("https://anyrouter.top/sign-in")
        );

        // 旧库行仍保存 /api/user/sign_in，只在请求时换算，不改原字段。
        bound.checkin_path = "/api/user/sign_in".into();
        assert_eq!(effective_checkin_path(&bound), "/api/user/checkin");
        assert_eq!(
            effective_checkin_url(&bound),
            "https://anyrouter.top/api/user/checkin"
        );

        // 自定义签到路径保持原样。
        bound.checkin_path = "/api/custom/sign_in".into();
        assert_eq!(effective_checkin_path(&bound), "/api/custom/sign_in");

        // 未绑定 builtin_id 或地址被改动时拒绝映射到目录 v1。
        let mut unbound = builtin.to_checkin_provider();
        unbound.builtin_id = None;
        unbound.checkin_path = "/api/user/sign_in".into();
        assert!(new_api_v1_site(&unbound).is_none());
        assert_eq!(effective_checkin_path(&unbound), "/api/user/sign_in");

        let mut moved = builtin.to_checkin_provider();
        moved.base_url = "https://other.invalid".into();
        moved.checkin_path = "/api/user/sign_in".into();
        assert!(new_api_v1_site(&moved).is_none());
        assert_eq!(effective_checkin_path(&moved), "/api/user/sign_in");
        assert_eq!(safe_login_url(&moved), None);

        // 无 login_path 的内置站点返回 None。
        let codex = get_builtin_provider_by_id("builtin-codex-cab")
            .unwrap()
            .to_checkin_provider();
        assert_eq!(safe_login_url(&codex), None);
    }
}
