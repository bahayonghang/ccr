//! Layered community provider catalog source management and manual sync.
//!
//! Constructing a store, reading saved sources, loading cached entries, or
//! merging catalogs never triggers network access. Network requests only happen
//! when a caller explicitly invokes `sync_source` or `sync_enabled_sources`.

use crate::builtin_providers::{
    CatalogProviderEntry, ProvidersCatalog, get_providers_catalog,
    parse_and_validate_providers_catalog,
};
use crate::models::checkin::CheckinProvider;
use crate::services::checkin_service::redact_provider_feedback;
use ccr_core::core::{AtomicWriter, FileLock};
use chrono::Utc;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use thiserror::Error;
use uuid::Uuid;

/// Official repository-hosted provider catalog URL (ADR-0001).
pub const DEFAULT_OFFICIAL_CATALOG_URL: &str = "https://raw.githubusercontent.com/bahayonghang/ccr/main/crates/ccr-checkin/data/providers-catalog.json";

/// Stable identifier of the built-in official catalog source.
pub const DEFAULT_OFFICIAL_SOURCE_ID: &str = "official";

/// Default display name for the official catalog source.
pub const DEFAULT_OFFICIAL_SOURCE_NAME: &str = "CCR 官方社区目录";

/// Default maximum accepted remote catalog payload size (2 MiB).
pub const MAX_CATALOG_BYTES: usize = 2 * 1024 * 1024;

/// Default timeout for manual catalog sync requests.
pub const DEFAULT_SYNC_TIMEOUT: Duration = Duration::from_secs(15);

const SOURCES_FILE_NAME: &str = "sources.json";
const CACHE_DIR_NAME: &str = "cache";
const LOCK_FILE_NAME: &str = "catalog.lock";
const LOCK_TIMEOUT: Duration = Duration::from_secs(5);
const USER_AGENT: &str = "ccr-catalog-sync/1.0";

/// Configured provider catalog source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogSource {
    pub id: String,
    pub name: String,
    pub url: String,
    pub enabled: bool,
    pub is_official: bool,
}

impl CatalogSource {
    /// Returns the default official catalog source definition.
    pub fn official() -> Self {
        Self {
            id: DEFAULT_OFFICIAL_SOURCE_ID.to_owned(),
            name: DEFAULT_OFFICIAL_SOURCE_NAME.to_owned(),
            url: DEFAULT_OFFICIAL_CATALOG_URL.to_owned(),
            enabled: true,
            is_official: true,
        }
    }
}

/// Metadata persisted alongside a validated remote catalog cache.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedCatalogMeta {
    pub source_id: String,
    pub url: String,
    pub updated_at: String,
    pub provider_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_updated_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_source: Option<String>,
}

/// Validated cached catalog payload paired with its sync metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedCatalog {
    pub meta: CachedCatalogMeta,
    pub is_official: bool,
    pub source_name: String,
    pub catalog: ProvidersCatalog,
}

/// Disk-backed catalog source snapshot (no network required).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogSourceSnapshot {
    pub sources: Vec<CatalogSource>,
    pub caches: Vec<CachedCatalogMeta>,
}

/// Origin layer for a merged catalog item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogEntryOrigin {
    Local,
    CustomCache,
    OfficialCache,
    Builtin,
}

/// Single item produced by layered catalog merging.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayeredCatalogEntry {
    pub id: String,
    pub origin: CatalogEntryOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<CatalogProviderEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_provider_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_provider_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_enabled: Option<bool>,
}

/// Per-source outcome returned by manual sync.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncSourceResult {
    pub source_id: String,
    pub source_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_count: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub kept_previous_cache: bool,
}

/// Summary report returned after manually syncing enabled catalog sources.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogSyncReport {
    pub synced_at: String,
    pub results: Vec<SyncSourceResult>,
}

/// Errors produced by catalog source management and manual sync.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum CatalogSyncError {
    #[error("{0}")]
    InvalidUrl(String),
    #[error("{0}")]
    InvalidInput(String),
    #[error("Official catalog source cannot be removed")]
    CannotRemoveOfficial,
    #[error("Catalog source not found: {0}")]
    SourceNotFound(String),
    #[error("Catalog source already exists: {0}")]
    DuplicateSource(String),
    #[error("Catalog payload rejected: {0}")]
    SchemaRejected(String),
    #[error("Catalog payload exceeds size limit ({max_bytes} bytes)")]
    PayloadTooLarge { max_bytes: usize },
    #[error("Catalog redirect blocked (HTTP {status})")]
    RedirectBlocked { status: u16 },
    #[error("Catalog request failed: {0}")]
    Network(String),
    #[error("Catalog storage failed: {0}")]
    Storage(String),
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedCacheEnvelope {
    meta: CachedCatalogMeta,
    raw_json: String,
}

fn sanitize_err(message: impl AsRef<str>) -> String {
    redact_provider_feedback(message.as_ref())
}

pub(crate) fn is_loopback_host(host: &str) -> bool {
    let normalized = host.trim_matches(['[', ']']);
    normalized.eq_ignore_ascii_case("localhost")
        || normalized
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// Validate a catalog source URL.
///
/// Only HTTPS URLs without userinfo, query, fragment, trailing slash, backslash,
/// whitespace, or control characters are accepted by default. Loopback HTTP is
/// permitted only when `allow_loopback` is explicitly enabled for local tests.
pub fn validate_catalog_source_url(
    raw: &str,
    allow_loopback: bool,
) -> Result<String, CatalogSyncError> {
    if raw.is_empty()
        || raw.ends_with('/')
        || raw.contains('\\')
        || raw.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(CatalogSyncError::InvalidUrl(
            "目录源 URL 格式非法，不能包含空白、控制字符、反斜杠或尾斜杠".to_owned(),
        ));
    }
    let Some((_, rest)) = raw.split_once("://") else {
        return Err(CatalogSyncError::InvalidUrl(
            "目录源 URL 必须包含协议头（https://）".to_owned(),
        ));
    };
    if rest.starts_with('/') {
        return Err(CatalogSyncError::InvalidUrl(
            "目录源 URL 缺少主机名".to_owned(),
        ));
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains('@') {
        return Err(CatalogSyncError::InvalidUrl(
            "目录源 URL 不允许包含 userinfo".to_owned(),
        ));
    }
    let parsed = reqwest::Url::parse(raw)
        .map_err(|_| CatalogSyncError::InvalidUrl("目录源 URL 无法解析".to_owned()))?;
    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(CatalogSyncError::InvalidUrl(
            "目录源 URL 不允许包含 userinfo、query 或 fragment".to_owned(),
        ));
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| CatalogSyncError::InvalidUrl("目录源 URL 缺少主机名".to_owned()))?;
    match parsed.scheme() {
        "https" => {}
        "http" if allow_loopback && is_loopback_host(host) => {}
        _ => {
            return Err(CatalogSyncError::InvalidUrl(
                "目录源仅允许 HTTPS 地址".to_owned(),
            ));
        }
    }
    Ok(parsed.as_str().to_owned())
}

fn is_safe_source_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Disk-backed manager for catalog sources and validated remote caches.
#[derive(Debug, Clone)]
pub struct CatalogSourceStore {
    root_dir: PathBuf,
    allow_loopback: bool,
    timeout: Duration,
    max_bytes: usize,
}

impl CatalogSourceStore {
    /// Creates a store rooted at `root_dir` without reading disk or contacting any host.
    pub fn new(root_dir: PathBuf) -> Self {
        Self {
            root_dir,
            allow_loopback: false,
            timeout: DEFAULT_SYNC_TIMEOUT,
            max_bytes: MAX_CATALOG_BYTES,
        }
    }

    /// Enables loopback HTTP URLs (intended for isolated loopback integration tests).
    #[must_use]
    pub fn with_loopback(mut self, allow: bool) -> Self {
        self.allow_loopback = allow;
        self
    }

    /// Overrides the per-source HTTP request timeout.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Overrides the maximum accepted response body size in bytes.
    #[must_use]
    pub fn with_max_bytes(mut self, max_bytes: usize) -> Self {
        self.max_bytes = max_bytes;
        self
    }

    /// Returns the root directory used for persisted sources and validated caches.
    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    /// Lists configured sources without performing network requests.
    pub fn list_sources(&self) -> Result<Vec<CatalogSource>, CatalogSyncError> {
        let path = self.sources_path();
        let mut sources = match std::fs::read_to_string(&path) {
            Ok(raw) => serde_json::from_str::<Vec<CatalogSource>>(&raw).map_err(|e| {
                CatalogSyncError::Storage(sanitize_err(format!("解析源配置失败: {e}")))
            })?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => {
                return Err(CatalogSyncError::Storage(sanitize_err(format!(
                    "读取源配置失败: {e}"
                ))));
            }
        };
        if !sources.iter().any(|s| s.is_official) {
            sources.insert(0, CatalogSource::official());
        }
        Ok(sources)
    }

    /// Adds a validated custom catalog source and persists it atomically.
    pub fn add_custom_source(
        &self,
        name: &str,
        url: &str,
    ) -> Result<CatalogSource, CatalogSyncError> {
        let trimmed_name = name.trim();
        if trimmed_name.is_empty() || trimmed_name.chars().any(char::is_control) {
            return Err(CatalogSyncError::InvalidInput(
                "目录源名称不能为空且不能包含控制字符".to_owned(),
            ));
        }
        let normalized_url = validate_catalog_source_url(url, self.allow_loopback)?;
        let _lock = self.acquire_lock()?;
        let mut sources = self.list_sources()?;
        if sources.iter().any(|s| s.url == normalized_url) {
            return Err(CatalogSyncError::DuplicateSource(sanitize_err(
                &normalized_url,
            )));
        }
        let source = CatalogSource {
            id: format!("custom-{}", Uuid::new_v4().simple()),
            name: trimmed_name.to_owned(),
            url: normalized_url,
            enabled: true,
            is_official: false,
        };
        sources.push(source.clone());
        self.write_sources_locked(&sources)?;
        Ok(source)
    }

    /// Enables or disables either the official source or a custom source.
    pub fn set_source_enabled(
        &self,
        id: &str,
        enabled: bool,
    ) -> Result<CatalogSource, CatalogSyncError> {
        let _lock = self.acquire_lock()?;
        let mut sources = self.list_sources()?;
        let source = sources
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or_else(|| CatalogSyncError::SourceNotFound(sanitize_err(id)))?;
        source.enabled = enabled;
        let updated = source.clone();
        self.write_sources_locked(&sources)?;
        Ok(updated)
    }

    /// Removes a custom source and its cache file without touching local providers or accounts.
    pub fn remove_custom_source(&self, id: &str) -> Result<(), CatalogSyncError> {
        let _lock = self.acquire_lock()?;
        let mut sources = self.list_sources()?;
        let idx = sources
            .iter()
            .position(|s| s.id == id)
            .ok_or_else(|| CatalogSyncError::SourceNotFound(sanitize_err(id)))?;
        if sources[idx].is_official {
            return Err(CatalogSyncError::CannotRemoveOfficial);
        }
        let removed = sources.remove(idx);
        self.write_sources_locked(&sources)?;
        if is_safe_source_id(&removed.id) {
            let cache_path = self.cache_path(&removed.id);
            if let Err(err) = std::fs::remove_file(&cache_path)
                && err.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!(error = %err, "删除已移除目录源缓存失败");
            }
        }
        Ok(())
    }

    /// Loads validated caches for currently enabled sources without making network requests.
    pub fn load_valid_caches(&self) -> Vec<CachedCatalog> {
        let Ok(sources) = self.list_sources() else {
            return Vec::new();
        };
        let mut caches = Vec::new();
        for source in sources.into_iter().filter(|s| s.enabled) {
            if let Some(cached) = self.read_valid_cache(&source) {
                caches.push(cached);
            }
        }
        caches
    }

    /// Loads the current local source configuration and valid cache metadata (zero network).
    pub fn load_snapshot(&self) -> Result<CatalogSourceSnapshot, CatalogSyncError> {
        let sources = self.list_sources()?;
        let mut caches = Vec::new();
        for source in &sources {
            if let Some(cached) = self.read_valid_cache(source) {
                caches.push(cached.meta);
            }
        }
        Ok(CatalogSourceSnapshot { sources, caches })
    }

    /// Manually fetches, validates, and atomically caches one configured source.
    pub async fn sync_source(&self, id: &str) -> Result<SyncSourceResult, CatalogSyncError> {
        let sources = self.list_sources()?;
        let source = sources
            .iter()
            .find(|s| s.id == id)
            .cloned()
            .ok_or_else(|| CatalogSyncError::SourceNotFound(sanitize_err(id)))?;
        let had_cache = self.read_valid_cache(&source).is_some();
        match self.fetch_and_store(&source).await {
            Ok(meta) => Ok(SyncSourceResult {
                source_id: source.id,
                source_name: source.name,
                updated_at: Some(meta.updated_at),
                provider_count: Some(meta.provider_count),
                error: None,
                kept_previous_cache: false,
            }),
            Err(err) => Ok(SyncSourceResult {
                source_id: source.id,
                source_name: source.name,
                updated_at: None,
                provider_count: None,
                error: Some(sanitize_err(err.to_string())),
                kept_previous_cache: had_cache,
            }),
        }
    }

    /// Manually syncs every enabled source, preserving previous valid caches on failure.
    pub async fn sync_enabled_sources(&self) -> Result<CatalogSyncReport, CatalogSyncError> {
        let sources = self.list_sources()?;
        let mut results = Vec::new();
        for source in sources.into_iter().filter(|s| s.enabled) {
            results.push(self.sync_source(&source.id).await?);
        }
        Ok(CatalogSyncReport {
            synced_at: Utc::now().to_rfc3339(),
            results,
        })
    }

    /// Merges bundled catalog, validated enabled caches, and local configured providers.
    pub fn merged_catalog(&self, local_providers: &[CheckinProvider]) -> Vec<LayeredCatalogEntry> {
        merge_layered_catalog(
            get_providers_catalog(),
            &self.load_valid_caches(),
            local_providers,
        )
    }

    async fn fetch_and_store(
        &self,
        source: &CatalogSource,
    ) -> Result<CachedCatalogMeta, CatalogSyncError> {
        let validated_url = validate_catalog_source_url(&source.url, self.allow_loopback)?;
        let parsed = reqwest::Url::parse(&validated_url)
            .map_err(|_| CatalogSyncError::InvalidUrl("目录源 URL 无法解析".to_owned()))?;
        let mut builder = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .cookie_store(false)
            .timeout(self.timeout)
            .user_agent(USER_AGENT);
        if parsed.host_str().is_some_and(is_loopback_host) {
            builder = builder.no_proxy();
        }
        let client = builder
            .build()
            .map_err(|e| CatalogSyncError::Network(sanitize_err(format!("构建客户端失败: {e}"))))?;

        let mut response = client
            .get(validated_url.as_str())
            .send()
            .await
            .map_err(|e| {
                let kind = if e.is_timeout() {
                    "请求超时"
                } else if e.is_connect() {
                    "连接失败"
                } else {
                    "网络异常"
                };
                CatalogSyncError::Network(kind.to_owned())
            })?;

        let status = response.status();
        if status.is_redirection() {
            return Err(CatalogSyncError::RedirectBlocked {
                status: status.as_u16(),
            });
        }
        if !status.is_success() {
            return Err(CatalogSyncError::Network(format!(
                "HTTP {}",
                status.as_u16()
            )));
        }
        if response
            .content_length()
            .is_some_and(|len| len > self.max_bytes as u64)
        {
            return Err(CatalogSyncError::PayloadTooLarge {
                max_bytes: self.max_bytes,
            });
        }

        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| CatalogSyncError::Network("读取响应体失败".to_owned()))?
        {
            if bytes.len().saturating_add(chunk.len()) > self.max_bytes {
                return Err(CatalogSyncError::PayloadTooLarge {
                    max_bytes: self.max_bytes,
                });
            }
            bytes.extend_from_slice(&chunk);
        }

        let raw_json = std::str::from_utf8(&bytes)
            .map_err(|_| CatalogSyncError::SchemaRejected("响应体不是有效 UTF-8".to_owned()))?
            .to_owned();
        let catalog = parse_and_validate_providers_catalog(&raw_json, self.allow_loopback)
            .map_err(|e| CatalogSyncError::SchemaRejected(sanitize_err(e)))?;

        let meta = CachedCatalogMeta {
            source_id: source.id.clone(),
            url: validated_url,
            updated_at: Utc::now().to_rfc3339(),
            provider_count: catalog.providers.len(),
            catalog_updated_at: catalog.catalog_updated_at,
            catalog_source: catalog.catalog_source,
        };
        let envelope = PersistedCacheEnvelope {
            meta: meta.clone(),
            raw_json,
        };
        let payload = serde_json::to_vec_pretty(&envelope)
            .map_err(|e| CatalogSyncError::Storage(sanitize_err(format!("序列化缓存失败: {e}"))))?;

        if !is_safe_source_id(&source.id) {
            return Err(CatalogSyncError::InvalidInput("目录源 ID 非法".to_owned()));
        }
        let _lock = self.acquire_lock()?;
        AtomicWriter::new(self.cache_path(&source.id))
            .write(&payload)
            .map_err(|e| CatalogSyncError::Storage(sanitize_err(format!("写入缓存失败: {e}"))))?;
        Ok(meta)
    }

    fn read_valid_cache(&self, source: &CatalogSource) -> Option<CachedCatalog> {
        if !is_safe_source_id(&source.id) {
            return None;
        }
        let raw = std::fs::read_to_string(self.cache_path(&source.id)).ok()?;
        let envelope = serde_json::from_str::<PersistedCacheEnvelope>(&raw).ok()?;
        if envelope.meta.source_id != source.id || envelope.meta.url != source.url {
            return None;
        }
        let catalog =
            parse_and_validate_providers_catalog(&envelope.raw_json, self.allow_loopback).ok()?;
        Some(CachedCatalog {
            meta: envelope.meta,
            is_official: source.is_official,
            source_name: source.name.clone(),
            catalog,
        })
    }

    fn write_sources_locked(&self, sources: &[CatalogSource]) -> Result<(), CatalogSyncError> {
        let payload = serde_json::to_vec_pretty(sources).map_err(|e| {
            CatalogSyncError::Storage(sanitize_err(format!("序列化源配置失败: {e}")))
        })?;
        AtomicWriter::new(self.sources_path())
            .write(&payload)
            .map_err(|e| CatalogSyncError::Storage(sanitize_err(format!("写入源配置失败: {e}"))))
    }

    fn acquire_lock(&self) -> Result<FileLock, CatalogSyncError> {
        FileLock::new(self.root_dir.join(LOCK_FILE_NAME), LOCK_TIMEOUT)
            .map_err(|e| CatalogSyncError::Storage(sanitize_err(format!("获取目录锁失败: {e}"))))
    }

    fn sources_path(&self) -> PathBuf {
        self.root_dir.join(SOURCES_FILE_NAME)
    }

    fn cache_path(&self, source_id: &str) -> PathBuf {
        self.root_dir
            .join(CACHE_DIR_NAME)
            .join(format!("{source_id}.json"))
    }
}

/// Merge layered catalog definitions without modifying local providers.
///
/// Priority order (highest to lowest):
/// 1. Local configured and custom providers
/// 2. Validated custom remote catalog caches
/// 3. Validated official remote catalog cache
/// 4. Bundled application catalog
pub fn merge_layered_catalog(
    builtin: &ProvidersCatalog,
    remote_caches: &[CachedCatalog],
    local_providers: &[CheckinProvider],
) -> Vec<LayeredCatalogEntry> {
    let mut items: Vec<LayeredCatalogEntry> = Vec::new();
    let mut index_by_id: HashMap<String, usize> = HashMap::new();

    // 1. 内置目录（最低优先级）
    for entry in &builtin.providers {
        let idx = items.len();
        index_by_id.insert(entry.id.clone(), idx);
        items.push(LayeredCatalogEntry {
            id: entry.id.clone(),
            origin: CatalogEntryOrigin::Builtin,
            source_id: Some("builtin".to_owned()),
            source_name: Some("应用内置目录".to_owned()),
            updated_at: entry
                .catalog_updated_at
                .clone()
                .or_else(|| builtin.catalog_updated_at.clone()),
            entry: Some(entry.clone()),
            local_provider_id: None,
            local_provider_name: None,
            local_enabled: None,
        });
    }

    // 2. 经校验的远端缓存：先官方后自定义，确保自定义源高于官方源
    for cache in remote_caches
        .iter()
        .filter(|c| c.is_official)
        .chain(remote_caches.iter().filter(|c| !c.is_official))
    {
        let origin = if cache.is_official {
            CatalogEntryOrigin::OfficialCache
        } else {
            CatalogEntryOrigin::CustomCache
        };
        for entry in &cache.catalog.providers {
            let updated_at = entry
                .catalog_updated_at
                .clone()
                .or_else(|| cache.catalog.catalog_updated_at.clone())
                .or_else(|| Some(cache.meta.updated_at.clone()));
            let next = LayeredCatalogEntry {
                id: entry.id.clone(),
                origin,
                source_id: Some(cache.meta.source_id.clone()),
                source_name: Some(cache.source_name.clone()),
                updated_at,
                entry: Some(entry.clone()),
                local_provider_id: None,
                local_provider_name: None,
                local_enabled: None,
            };
            if let Some(&idx) = index_by_id.get(&entry.id) {
                items[idx] = next;
            } else {
                let idx = items.len();
                index_by_id.insert(entry.id.clone(), idx);
                items.push(next);
            }
        }
    }

    // 3. 本地已配与自定义站点（最高优先级，永不被远端覆盖）
    for provider in local_providers {
        let matched_idx = provider
            .builtin_id
            .as_deref()
            .and_then(|bid| index_by_id.get(bid).copied())
            .or_else(|| index_by_id.get(&provider.id).copied());

        if let Some(idx) = matched_idx {
            let slot = &mut items[idx];
            slot.origin = CatalogEntryOrigin::Local;
            slot.local_provider_id = Some(provider.id.clone());
            slot.local_provider_name = Some(provider.name.clone());
            slot.local_enabled = Some(provider.enabled);
        } else {
            let idx = items.len();
            index_by_id.insert(provider.id.clone(), idx);
            items.push(LayeredCatalogEntry {
                id: provider.id.clone(),
                origin: CatalogEntryOrigin::Local,
                source_id: None,
                source_name: None,
                updated_at: provider.updated_at.map(|t| t.to_rfc3339()),
                entry: None,
                local_provider_id: Some(provider.id.clone()),
                local_provider_name: Some(provider.name.clone()),
                local_enabled: Some(provider.enabled),
            });
        }
    }

    items
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use tempfile::TempDir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    struct CapturedRequest {
        method: String,
        path: String,
        headers: HashMap<String, String>,
    }

    struct StubReply {
        status: u16,
        content_type: &'static str,
        body: String,
        extra_headers: Vec<(&'static str, String)>,
        delay: Duration,
    }

    impl StubReply {
        fn json(status: u16, body: impl Into<String>) -> Self {
            Self {
                status,
                content_type: "application/json",
                body: body.into(),
                extra_headers: Vec::new(),
                delay: Duration::ZERO,
            }
        }
    }

    async fn spawn_recording_server<F>(
        handler: F,
    ) -> (
        String,
        Arc<AtomicUsize>,
        Arc<tokio::sync::Mutex<Vec<CapturedRequest>>>,
    )
    where
        F: Fn(&str) -> StubReply + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let captured = Arc::new(tokio::sync::Mutex::new(Vec::new()));
        let hits_bg = Arc::clone(&hits);
        let captured_bg = Arc::clone(&captured);
        let handler = Arc::new(handler);

        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let hits = Arc::clone(&hits_bg);
                let captured = Arc::clone(&captured_bg);
                let handler = Arc::clone(&handler);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let Ok(n) = socket.read(&mut buf).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    hits.fetch_add(1, Ordering::SeqCst);
                    let raw = String::from_utf8_lossy(&buf[..n]);
                    let mut lines = raw.split("\r\n");
                    let request_line = lines.next().unwrap_or_default();
                    let mut parts = request_line.split_whitespace();
                    let method = parts.next().unwrap_or_default().to_owned();
                    let path = parts.next().unwrap_or_default().to_owned();
                    let mut headers = HashMap::new();
                    for line in lines {
                        if line.is_empty() {
                            break;
                        }
                        if let Some((k, v)) = line.split_once(':') {
                            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
                        }
                    }
                    captured.lock().await.push(CapturedRequest {
                        method,
                        path: path.clone(),
                        headers,
                    });
                    let reply = handler(&path);
                    if !reply.delay.is_zero() {
                        tokio::time::sleep(reply.delay).await;
                    }
                    let reason = match reply.status {
                        200 => "OK",
                        302 => "Found",
                        403 => "Forbidden",
                        500 => "Internal Server Error",
                        _ => "Status",
                    };
                    let mut head = format!(
                        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n",
                        reply.status,
                        reason,
                        reply.content_type,
                        reply.body.len()
                    );
                    for (k, v) in reply.extra_headers {
                        head.push_str(&format!("{k}: {v}\r\n"));
                    }
                    head.push_str("\r\n");
                    let _ = socket.write_all(head.as_bytes()).await;
                    let _ = socket.write_all(reply.body.as_bytes()).await;
                });
            }
        });

        (format!("http://{addr}"), hits, captured)
    }

    fn sample_catalog_json(id: &str, name: &str, base_url: &str, updated_at: &str) -> String {
        serde_json::json!({
            "schemaVersion": 1,
            "catalogUpdatedAt": updated_at,
            "catalogSource": "fixture/catalog",
            "providers": [{
                "id": id,
                "name": name,
                "description": format!("{name} description"),
                "domain": "example.invalid",
                "icon": "🌐",
                "bizCategory": "community",
                "checkin": {
                    "baseUrl": base_url,
                    "checkinPath": "/api/user/checkin",
                    "dialect": "newapi_v1",
                    "balancePath": "/api/user/self",
                    "userInfoPath": "/api/user/self",
                    "authHeader": "Authorization",
                    "authPrefix": "Bearer",
                    "supportsCheckin": true,
                    "requiresWafBypass": false,
                    "requiresCfClearance": false,
                    "checkinBugged": false
                }
            }]
        })
        .to_string()
    }

    #[test]
    fn official_default_url_and_source_rules_are_strict() {
        assert_eq!(
            DEFAULT_OFFICIAL_CATALOG_URL,
            "https://raw.githubusercontent.com/bahayonghang/ccr/main/crates/ccr-checkin/data/providers-catalog.json"
        );
        assert!(validate_catalog_source_url(DEFAULT_OFFICIAL_CATALOG_URL, false).is_ok());

        for bad in [
            "",
            "http://example.invalid/catalog.json",
            "http://127.0.0.1:8080/catalog.json",
            "https://user:pass@example.invalid/catalog.json",
            "https://user@example.invalid/catalog.json",
            "ftp://example.invalid/catalog.json",
            "file:///tmp/catalog.json",
            "https://example.invalid/catalog.json?token=secret",
            "https://example.invalid/catalog.json#frag",
            "https://example.invalid/catalog/",
            " https://example.invalid/catalog.json",
            "https://example.invalid/cat alog.json",
            "https://example.invalid/cat\nalog.json",
            "https://example.invalid\\catalog.json",
        ] {
            assert!(
                validate_catalog_source_url(bad, false).is_err(),
                "expected reject for {bad:?}"
            );
        }

        assert!(validate_catalog_source_url("http://127.0.0.1:8080/cat.json", true).is_ok());
        assert!(validate_catalog_source_url("http://localhost:8080/cat.json", true).is_ok());
        assert!(validate_catalog_source_url("http://[::1]:8080/cat.json", true).is_ok());
        assert!(
            validate_catalog_source_url("http://127.0.0.1.evil.invalid/cat.json", true).is_err()
        );

        let tmp = TempDir::new().unwrap();
        let store = CatalogSourceStore::new(tmp.path().to_path_buf());
        let sources = store.list_sources().unwrap();
        assert_eq!(sources.len(), 1);
        assert!(sources[0].is_official);
        assert!(!tmp.path().join(SOURCES_FILE_NAME).exists());

        assert_eq!(
            store.remove_custom_source(DEFAULT_OFFICIAL_SOURCE_ID),
            Err(CatalogSyncError::CannotRemoveOfficial)
        );
        let disabled = store
            .set_source_enabled(DEFAULT_OFFICIAL_SOURCE_ID, false)
            .unwrap();
        assert!(!disabled.enabled);

        let custom = store
            .add_custom_source("My Mirror", "https://mirror.example.invalid/catalog.json")
            .unwrap();
        assert!(!custom.is_official);
        assert_eq!(
            store
                .add_custom_source("Dup", "https://mirror.example.invalid/catalog.json")
                .unwrap_err(),
            CatalogSyncError::DuplicateSource("https://mirror.example.invalid/catalog.json".into())
        );
        assert!(
            store
                .add_custom_source("   ", "https://a.invalid/c.json")
                .is_err()
        );
        store.remove_custom_source(&custom.id).unwrap();
        assert_eq!(store.list_sources().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn constructing_and_reading_store_makes_zero_requests() {
        let (base, hits, _captured) = spawn_recording_server(|_| {
            StubReply::json(
                200,
                sample_catalog_json("builtin-zero", "Zero", "https://zero.invalid", "2026-12-19"),
            )
        })
        .await;
        let tmp = TempDir::new().unwrap();
        let store = CatalogSourceStore::new(tmp.path().to_path_buf()).with_loopback(true);
        store
            .set_source_enabled(DEFAULT_OFFICIAL_SOURCE_ID, false)
            .unwrap();
        store
            .add_custom_source("Loopback", &format!("{base}/catalog.json"))
            .unwrap();
        let _ = store.list_sources().unwrap();
        let _ = store.load_snapshot().unwrap();
        let _ = store.load_valid_caches();
        let _ = store.merged_catalog(&[]);
        assert_eq!(hits.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn manual_sync_writes_cache_with_zero_credentials_and_preserves_old_cache_on_failure() {
        let mode = Arc::new(AtomicUsize::new(0));
        let mode_srv = Arc::clone(&mode);
        let (base, hits, captured) = spawn_recording_server(move |path| {
            if path != "/catalog.json" {
                return StubReply::json(404, "not found");
            }
            match mode_srv.load(Ordering::SeqCst) {
                0 => StubReply::json(
                    200,
                    sample_catalog_json(
                        "builtin-sync-demo",
                        "Sync Demo v1",
                        "https://demo.invalid",
                        "2026-12-19",
                    ),
                ),
                1 => StubReply::json(500, "boom"),
                2 => StubReply::json(
                    200,
                    r#"{"schemaVersion":2,"providers":[]}"#,
                ),
                3 => StubReply::json(
                    200,
                    r#"{"schemaVersion":1,"providers":[{"id":"builtin-bad","name":"Bad","description":"d","domain":"x.invalid","icon":"x","bizCategory":"community","apiToken":"secret-sentinel-value"}]}"#,
                ),
                4 => StubReply::json(
                    200,
                    sample_catalog_json(
                        "builtin-http-bad",
                        "HTTP Bad",
                        "http://evil.invalid",
                        "2026-12-19",
                    ),
                ),
                5 => StubReply {
                    status: 302,
                    content_type: "text/plain",
                    body: String::new(),
                    extra_headers: vec![("Location", "https://other.invalid/evil.json".to_owned())],
                    delay: Duration::ZERO,
                },
                6 => StubReply {
                    status: 200,
                    content_type: "application/json",
                    body: sample_catalog_json(
                        "builtin-slow",
                        "Slow",
                        "https://slow.invalid",
                        "2026-12-19",
                    ),
                    extra_headers: Vec::new(),
                    delay: Duration::from_millis(500),
                },
                _ => StubReply::json(
                    200,
                    "x".repeat(4096),
                ),
            }
        })
        .await;

        let tmp = TempDir::new().unwrap();
        let store = CatalogSourceStore::new(tmp.path().to_path_buf())
            .with_loopback(true)
            .with_timeout(Duration::from_millis(150))
            .with_max_bytes(2048);
        store
            .set_source_enabled(DEFAULT_OFFICIAL_SOURCE_ID, false)
            .unwrap();
        let custom = store
            .add_custom_source("Custom Fixture", &format!("{base}/catalog.json"))
            .unwrap();

        // 1. 首次成功同步
        let report = store.sync_enabled_sources().await.unwrap();
        assert_eq!(report.results.len(), 1);
        assert!(report.results[0].error.is_none());
        assert_eq!(report.results[0].provider_count, Some(1));
        assert!(report.results[0].updated_at.is_some());
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        let reqs = captured.lock().await;
        assert_eq!(reqs[0].method, "GET");
        assert_eq!(reqs[0].path, "/catalog.json");
        assert!(!reqs[0].headers.contains_key("cookie"));
        assert!(!reqs[0].headers.contains_key("authorization"));
        assert!(!reqs[0].headers.contains_key("x-api-key"));
        drop(reqs);

        let cached_before = store.load_valid_caches();
        assert_eq!(cached_before.len(), 1);
        assert_eq!(cached_before[0].catalog.providers[0].name, "Sync Demo v1");
        let saved_updated_at = cached_before[0].meta.updated_at.clone();

        // 2. 依次触发 HTTP 500、schemaVersion 不兼容、敏感键名、非法 HTTP URL、重定向、超时、超大响应体
        for fail_mode in 1..=7 {
            mode.store(fail_mode, Ordering::SeqCst);
            let res = store.sync_source(&custom.id).await.unwrap();
            let err = res.error.expect("expected sync error");
            assert!(
                !err.contains("secret-sentinel-value"),
                "error leaked secret value: {err}"
            );
            assert!(
                res.kept_previous_cache,
                "mode {fail_mode} should keep cache"
            );
            let caches = store.load_valid_caches();
            assert_eq!(caches.len(), 1);
            assert_eq!(caches[0].catalog.providers[0].name, "Sync Demo v1");
            assert_eq!(caches[0].meta.updated_at, saved_updated_at);
        }

        // 3. 禁用源后 sync_enabled_sources 不再发请求
        let hits_before = hits.load(Ordering::SeqCst);
        store.set_source_enabled(&custom.id, false).unwrap();
        let report = store.sync_enabled_sources().await.unwrap();
        assert!(report.results.is_empty());
        assert_eq!(hits.load(Ordering::SeqCst), hits_before);
    }

    #[test]
    fn merge_layered_catalog_keeps_local_highest_and_survives_source_removal() {
        let builtin = parse_and_validate_providers_catalog(
            &sample_catalog_json("builtin-a", "Builtin A", "https://a.invalid", "2026-12-01"),
            false,
        )
        .unwrap();
        let official_cache = CachedCatalog {
            meta: CachedCatalogMeta {
                source_id: DEFAULT_OFFICIAL_SOURCE_ID.to_owned(),
                url: DEFAULT_OFFICIAL_CATALOG_URL.to_owned(),
                updated_at: "2026-12-10T00:00:00Z".to_owned(),
                provider_count: 1,
                catalog_updated_at: Some("2026-12-10".to_owned()),
                catalog_source: Some("official".to_owned()),
            },
            is_official: true,
            source_name: "Official".to_owned(),
            catalog: parse_and_validate_providers_catalog(
                &sample_catalog_json("builtin-a", "Official A", "https://a.invalid", "2026-12-10"),
                false,
            )
            .unwrap(),
        };
        let custom_cache = CachedCatalog {
            meta: CachedCatalogMeta {
                source_id: "custom-1".to_owned(),
                url: "https://mirror.invalid/cat.json".to_owned(),
                updated_at: "2026-12-15T00:00:00Z".to_owned(),
                provider_count: 2,
                catalog_updated_at: Some("2026-12-15".to_owned()),
                catalog_source: Some("custom".to_owned()),
            },
            is_official: false,
            source_name: "Custom".to_owned(),
            catalog: parse_and_validate_providers_catalog(
                &serde_json::json!({
                    "schemaVersion": 1,
                    "providers": [
                        {
                            "id": "builtin-a",
                            "name": "Custom A",
                            "description": "Custom A",
                            "domain": "a.invalid",
                            "icon": "🌐",
                            "bizCategory": "community"
                        },
                        {
                            "id": "builtin-b",
                            "name": "Custom B",
                            "description": "Custom B",
                            "domain": "b.invalid",
                            "icon": "🌐",
                            "bizCategory": "community"
                        }
                    ]
                })
                .to_string(),
                false,
            )
            .unwrap(),
        };

        let mut local_a = CheckinProvider::new("Local A".into(), "https://local-a.invalid".into());
        local_a.id = "prov-a".into();
        local_a.builtin_id = Some("builtin-a".into());
        let mut local_custom =
            CheckinProvider::new("Local Private".into(), "https://priv.invalid".into());
        local_custom.id = "prov-private".into();

        // 传入乱序（自定义在前、官方在后）仍须保证 Custom > Official > Builtin，Local 最高
        let merged = merge_layered_catalog(
            &builtin,
            &[custom_cache, official_cache.clone()],
            &[local_a.clone(), local_custom.clone()],
        );
        let item_a = merged.iter().find(|e| e.id == "builtin-a").unwrap();
        assert_eq!(item_a.origin, CatalogEntryOrigin::Local);
        assert_eq!(item_a.local_provider_id.as_deref(), Some("prov-a"));
        assert_eq!(item_a.local_provider_name.as_deref(), Some("Local A"));
        assert_eq!(item_a.entry.as_ref().unwrap().name, "Custom A");

        let item_b = merged.iter().find(|e| e.id == "builtin-b").unwrap();
        assert_eq!(item_b.origin, CatalogEntryOrigin::CustomCache);

        let item_priv = merged.iter().find(|e| e.id == "prov-private").unwrap();
        assert_eq!(item_priv.origin, CatalogEntryOrigin::Local);
        assert!(item_priv.entry.is_none());

        // 模拟移除自定义源且不修改 local_providers：builtin-b 消失，local_a 与 local_custom 完好保留
        let after_remove =
            merge_layered_catalog(&builtin, &[official_cache], &[local_a, local_custom]);
        assert!(after_remove.iter().all(|e| e.id != "builtin-b"));
        let item_a_after = after_remove.iter().find(|e| e.id == "builtin-a").unwrap();
        assert_eq!(item_a_after.origin, CatalogEntryOrigin::Local);
        assert_eq!(item_a_after.local_provider_id.as_deref(), Some("prov-a"));
        assert!(after_remove.iter().any(|e| e.id == "prov-private"));
    }
}
