// WAF Cookies 管理器
// 用于缓存通过浏览器获取的 WAF Cookies（如 acw_tc / cdn_sec_tc / acw_sc__v2）
// 使用 SQLite 统一存储（替代 JSON 文件）
// WAF 策略数据（required cookie 名单）来自 providers-catalog.json 的 wafCookieNames 字段

use super::builtin_providers::{CatalogProviderEntry, get_providers_catalog};
use crate::core::error::DbError;
use crate::models::checkin::CheckinProvider;
use ccr_db::database::{self, repositories::checkin_repo};
use chrono::{Duration, Utc};
use std::collections::HashMap;

const DEFAULT_CACHE_HOURS: i64 = 24;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WafCookiePolicy {
    pub required_cookie_names: Vec<String>,
    pub validation_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WafCookieSelection {
    pub cookies: HashMap<String, String>,
    pub found_cookie_names: Vec<String>,
    pub missing_cookie_names: Vec<String>,
}

impl WafCookieSelection {
    pub fn is_complete(&self) -> bool {
        self.missing_cookie_names.is_empty() && !self.cookies.is_empty()
    }
}

#[derive(Debug, thiserror::Error)]
#[allow(clippy::enum_variant_names)]
#[allow(dead_code)]
pub enum WafCookieError {
    #[error("Database error: {0}")]
    Database(#[from] DbError),
    #[error(transparent)]
    Compatibility(#[from] database::checkin_compat::CompatibilityError),
    #[error("Failed to parse WAF cookies: {0}")]
    ParseError(String),
}

pub type Result<T> = std::result::Result<T, WafCookieError>;

/// WAF Cookies 缓存管理器
/// 使用 SQLite 统一存储
pub struct WafCookieManager {
    db: database::DbAccess,
}

impl WafCookieManager {
    /// 创建新的 WAF Cookies 管理器
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self::with_db(database::DbAccess::Global)
    }

    /// Use the same explicit database as the caller.
    pub fn with_db(db: database::DbAccess) -> Self {
        Self { db }
    }

    /// 获取有效的 WAF cookies（未命中或已过期则返回 None）
    pub fn get_valid(&self, provider_id: &str) -> Result<Option<HashMap<String, String>>> {
        // 清理过期的 cookies
        let _ = self
            .db
            .with_connection(checkin_repo::delete_expired_waf_cookies);

        let cookies_json = self
            .db
            .with_connection(|conn| checkin_repo::get_valid_waf_cookies(conn, provider_id))?;

        match cookies_json {
            // 先检查原串，避免同名键覆盖误填的凭据。
            Some(json) if crate::access::contains_token(&json) => Ok(None),
            Some(json) => {
                let cookies: HashMap<String, String> = serde_json::from_str(&json)
                    .map_err(|e| WafCookieError::ParseError(e.to_string()))?;
                // 旧版本可能写入了误填的凭据，视为未命中，不能合并到其他账号。
                Ok((!crate::access::cookies_contain_token(&cookies)).then_some(cookies))
            }
            None => Ok(None),
        }
    }

    pub fn policy_for_provider(provider: &CheckinProvider) -> Option<WafCookiePolicy> {
        if super::builtin_providers::CatalogBinding::inspect(provider).requires_review() {
            return None;
        }

        Self::policy_for_provider_parts(&provider.id, Some(&provider.name), &provider.base_url)
    }

    /// 按内置站 ID 精确查找 WAF 策略
    pub fn policy_for_builtin_id(builtin_id: &str) -> Option<WafCookiePolicy> {
        get_providers_catalog()
            .providers
            .iter()
            .find(|entry| entry.id == builtin_id)
            .and_then(policy_from_catalog_entry)
    }

    pub fn policy_for_provider_parts(
        provider_id: &str,
        _provider_name: Option<&str>,
        base_url: &str,
    ) -> Option<WafCookiePolicy> {
        // Tauri 只查询策略时未传地址。已知地址时以规范化后的完整部署为准。
        if base_url.is_empty() {
            return Self::policy_for_builtin_id(provider_id);
        }
        let address = crate::protocol::normalized_address(base_url)?;
        get_providers_catalog().providers.iter().find_map(|entry| {
            let config = entry.checkin.as_ref()?;
            (super::builtin_providers::normalized_base_url(&config.base_url)? == address)
                .then(|| policy_from_catalog_entry(entry))?
        })
    }

    pub fn parse_cookie_pairs(cookie_str: &str) -> HashMap<String, String> {
        let mut cookies = HashMap::new();

        for pair in cookie_str.split(';') {
            let pair = pair.trim();
            if pair.is_empty() {
                continue;
            }

            if let Some((key, value)) = pair.split_once('=') {
                let key = key.trim();
                let value = value.trim();
                if !key.is_empty() && !value.is_empty() {
                    cookies.insert(key.to_string(), value.to_string());
                }
            }
        }

        cookies
    }

    pub fn select_required_cookies(
        cookies: &HashMap<String, String>,
        required_cookie_names: &[String],
    ) -> WafCookieSelection {
        if required_cookie_names.is_empty() {
            let mut found_cookie_names: Vec<String> = cookies.keys().cloned().collect();
            found_cookie_names.sort();
            return WafCookieSelection {
                cookies: cookies.clone(),
                found_cookie_names,
                missing_cookie_names: Vec::new(),
            };
        }

        let mut selected = HashMap::new();
        let mut found_cookie_names = Vec::new();
        let mut missing_cookie_names = Vec::new();

        for required_name in required_cookie_names {
            match cookies.get(required_name) {
                Some(value) if !value.trim().is_empty() => {
                    selected.insert(required_name.clone(), value.clone());
                    found_cookie_names.push(required_name.clone());
                }
                _ => missing_cookie_names.push(required_name.clone()),
            }
        }

        WafCookieSelection {
            cookies: selected,
            found_cookie_names,
            missing_cookie_names,
        }
    }

    fn persist(
        conn: &rusqlite::Connection,
        key: &str,
        cookies: &HashMap<String, String>,
    ) -> Result<()> {
        if crate::access::cookies_contain_token(cookies) {
            return Err(WafCookieError::ParseError(
                "Invalid verification cookies for this site".into(),
            ));
        }
        let json = serde_json::to_string(cookies)
            .map_err(|e| WafCookieError::ParseError(e.to_string()))?;
        let now = Utc::now();
        checkin_repo::delete_expired_waf_cookies(conn).map_err(DbError::from)?;
        checkin_repo::upsert_waf_cookies(
            conn,
            key,
            &json,
            now,
            now + Duration::hours(DEFAULT_CACHE_HOURS),
        )
        .map_err(DbError::from)?;
        Ok(())
    }

    /// Persist a caller-selected verification cache.
    pub fn save(&self, provider_id: &str, cookies: HashMap<String, String>) -> Result<()> {
        super::with_writer(&self.db, |tx| Self::persist(tx, provider_id, &cookies))
    }

    // 只允许挑战 Cookie，拒绝拼接其他 Cookie、控制字符和空值。
    pub(crate) fn safe_challenge(name: &str, value: &str) -> bool {
        !value.is_empty()
            && !crate::access::contains_token(value)
            && value
                .bytes()
                .all(|b| b.is_ascii_graphic() && !matches!(b, b';' | b',' | b'"' | b'\\'))
            && (name == "cf_clearance"
                || get_providers_catalog()
                    .providers
                    .iter()
                    .filter_map(|p| p.checkin.as_ref()?.waf_cookie_names.as_ref())
                    .flatten()
                    .any(|n| n == name))
    }

    pub(crate) fn matches_challenge(
        provider: &CheckinProvider,
        cookies: &HashMap<String, String>,
    ) -> bool {
        Self::policy_for_provider(provider).is_some_and(|policy| {
            policy.required_cookie_names.len() == cookies.len()
                && policy.required_cookie_names.iter().all(|key| {
                    cookies
                        .get(key)
                        .is_some_and(|value| Self::safe_challenge(key, value))
                })
        })
    }

    pub(crate) fn is_clearance(cookies: &HashMap<String, String>) -> bool {
        cookies.len() == 1
            && cookies
                .get("cf_clearance")
                .is_some_and(|value| Self::safe_challenge("cf_clearance", value))
    }

    /// Accept only complete challenge cookies for the reviewed site, never account sessions.
    pub fn save_checked(
        &self,
        provider_id: &str,
        cookies: HashMap<String, String>,
        reviewed: impl FnOnce(&CheckinProvider) -> bool,
    ) -> Result<bool> {
        super::with_writer(&self.db, |tx| {
            let Some(site) =
                checkin_repo::get_provider_by_id(tx, provider_id).map_err(DbError::from)?
            else {
                return Ok(false);
            };
            if !reviewed(&site) {
                return Ok(false);
            }
            let key = if Self::matches_challenge(&site, &cookies) {
                site.id
            } else if Self::policy_for_provider(&site).is_none() && Self::is_clearance(&cookies) {
                crate::CheckinService::cf_cache_key(provider_id)
            } else {
                return Err(WafCookieError::ParseError(
                    "Invalid verification cookies for this site".into(),
                ));
            };
            Self::persist(tx, &key, &cookies)?;
            Ok(true)
        })
    }

    /// Clear both challenge caches only if the reviewed deployment still matches.
    pub fn delete_checked(
        &self,
        provider_id: &str,
        reviewed: impl FnOnce(&CheckinProvider) -> bool,
    ) -> Result<bool> {
        super::with_writer(&self.db, |tx| {
            let site = checkin_repo::get_provider_by_id(tx, provider_id).map_err(DbError::from)?;
            if !site.as_ref().is_some_and(reviewed) {
                return Ok(false);
            }
            super::provider_manager::clear_verification(tx, provider_id).map_err(DbError::from)?;
            Ok(true)
        })
    }

    /// 删除某个 provider 的缓存
    #[allow(dead_code)]
    pub fn delete(&self, provider_id: &str) -> Result<bool> {
        super::with_writer(&self.db, |conn| {
            Ok(
                checkin_repo::delete_waf_cookies_by_provider(conn, provider_id)
                    .map_err(DbError::from)?,
            )
        })
    }

    /// 通过浏览器自动获取 WAF bypass cookies
    /// NOTE: Will be reimplemented with Tauri WebView
    #[allow(dead_code)]
    pub fn fetch_via_browser(
        &self,
        _provider_id: &str,
        _url: &str,
    ) -> Result<std::collections::HashMap<String, String>> {
        Err(WafCookieError::ParseError(
            "Browser WAF cookie fetch is not implemented in this build".to_string(),
        ))
    }
}

/// 从 catalog 条目构造 WAF 策略（仅 wafCookieNames 非空的条目构成策略）
fn policy_from_catalog_entry(entry: &CatalogProviderEntry) -> Option<WafCookiePolicy> {
    let checkin = entry.checkin.as_ref()?;
    let names = checkin.waf_cookie_names.as_ref()?;
    if names.is_empty() {
        return None;
    }

    Some(WafCookiePolicy {
        required_cookie_names: names.clone(),
        // 契约：验证 URL 优先使用 policy.validation_path，回退 provider 的 user_info_path
        validation_path: Some(checkin.user_info_path.clone()),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ccr_db::database::repositories::checkin_repo;
    use ccr_db::database::schema::CREATE_TABLES_SQL;
    use once_cell::sync::Lazy;
    use rusqlite::Connection;
    use std::sync::Mutex;

    static TEST_DB: Lazy<Mutex<Connection>> = Lazy::new(|| {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(CREATE_TABLES_SQL).unwrap();
        Mutex::new(conn)
    });

    fn with_test_db<F, R>(f: F) -> R
    where
        F: FnOnce(&Connection) -> R,
    {
        let conn = TEST_DB.lock().unwrap();
        conn.execute("DELETE FROM checkin_waf_cookies", []).unwrap();
        f(&conn)
    }

    #[test]
    fn manual_verification_accepts_only_safe_challenge_cookies_for_the_reviewed_site() {
        let pool = database::create_memory_pool().unwrap();
        let site = CheckinProvider::new("Fixture".into(), "https://fixture.invalid".into());
        {
            let conn = pool.get().unwrap();
            conn.execute_batch(CREATE_TABLES_SQL).unwrap();
            checkin_repo::insert_provider(&conn, &site).unwrap();
        }
        let cache = WafCookieManager::with_db(database::DbAccess::Pool(pool));
        let save = |key: &str, value: &str| {
            cache.save_checked(
                &site.id,
                [(key.to_owned(), value.to_owned())].into(),
                |_| true,
            )
        };
        for (key, value) in [
            ("session", "private"),
            ("cf_clearance", "v; session=private"),
            ("cf_clearance", ""),
        ] {
            assert!(save(key, value).is_err());
        }
        assert!(save("cf_clearance", "test").unwrap());
        assert!(cache.get_valid(&site.id).unwrap().is_none());
        let cf = crate::CheckinService::cf_cache_key(&site.id);
        assert_eq!(
            cache.get_valid(&cf).unwrap().unwrap()["cf_clearance"],
            "test"
        );
    }

    #[test]
    fn legacy_cache_ignores_an_escaped_token_before_a_duplicate_clearance() {
        let pool = database::create_memory_pool().unwrap();
        let cache = WafCookieManager::with_db(database::DbAccess::Pool(pool.clone()));
        let json = format!(
            r#"{{"cf_clearance":"\u006eap_{}","cf_clearance":"ordinary"}}"#,
            "x".repeat(43)
        );
        for key in ["site", "cf-site"] {
            {
                let conn = pool.get().unwrap();
                conn.execute_batch(CREATE_TABLES_SQL).unwrap();
                let now = Utc::now();
                checkin_repo::upsert_waf_cookies(&conn, key, &json, now, now + Duration::hours(1))
                    .unwrap();
            }
            assert!(cache.get_valid(key).unwrap().is_none());
        }
    }

    #[test]
    fn test_save_and_get_valid() {
        with_test_db(|conn| {
            let mut cookies = HashMap::new();
            cookies.insert("acw_tc".to_string(), "value".to_string());

            let cookies_json = serde_json::to_string(&cookies).unwrap();
            let now = Utc::now();
            let expires = now + Duration::hours(1);

            checkin_repo::upsert_waf_cookies(conn, "provider-1", &cookies_json, now, expires)
                .unwrap();

            let loaded = checkin_repo::get_valid_waf_cookies(conn, "provider-1")
                .unwrap()
                .unwrap();
            let loaded_cookies: HashMap<String, String> = serde_json::from_str(&loaded).unwrap();
            assert_eq!(loaded_cookies.get("acw_tc"), Some(&"value".to_string()));
        });
    }

    #[test]
    fn test_delete() {
        with_test_db(|conn| {
            let mut cookies = HashMap::new();
            cookies.insert("acw_tc".to_string(), "value".to_string());

            let cookies_json = serde_json::to_string(&cookies).unwrap();
            let now = Utc::now();
            let expires = now + Duration::hours(1);

            checkin_repo::upsert_waf_cookies(conn, "provider-1", &cookies_json, now, expires)
                .unwrap();

            assert!(checkin_repo::delete_waf_cookies_by_provider(conn, "provider-1").unwrap());
            assert!(
                checkin_repo::get_valid_waf_cookies(conn, "provider-1")
                    .unwrap()
                    .is_none()
            );
        });
    }

    #[test]
    fn test_fetch_via_browser_returns_error_until_implemented() {
        let manager = WafCookieManager::new();

        let err = manager
            .fetch_via_browser("provider-1", "https://example.com")
            .unwrap_err();

        assert!(
            err.to_string()
                .contains("Browser WAF cookie fetch is not implemented")
        );
    }

    #[test]
    fn test_anyrouter_policy_matches_builtin_and_domain() {
        let provider =
            CheckinProvider::new("AnyRouter".to_string(), "https://anyrouter.top".to_string());

        let policy = WafCookieManager::policy_for_provider(&provider).unwrap();

        assert_eq!(
            policy.required_cookie_names,
            vec![
                "acw_tc".to_string(),
                "cdn_sec_tc".to_string(),
                "acw_sc__v2".to_string()
            ]
        );
        assert_eq!(policy.validation_path.as_deref(), Some("/api/user/self"));
    }

    #[test]
    fn waf_requires_the_exact_catalog_site_even_for_names_and_old_ids() {
        for address in [
            "https://anyrouter.top.example",
            "https://unrelated.invalid/anyrouter.top",
            "https://anyrouter.top:444",
            "https://anyrouter.top@unrelated.invalid",
        ] {
            let mut site = CheckinProvider::new("AnyRouter".into(), address.into());
            site.builtin_id = Some("builtin-anyrouter".into());
            assert!(WafCookieManager::policy_for_provider(&site).is_none());
            assert!(
                WafCookieManager::policy_for_provider_parts(
                    "builtin-anyrouter",
                    Some("AnyRouter"),
                    address
                )
                .is_none()
            );
        }
    }

    #[test]
    fn test_renamed_provider_with_builtin_id_keeps_policy() {
        // 改名和等价地址仍能命中目录策略。
        let mut provider = CheckinProvider::new(
            "改名后的站".to_string(),
            "https://ANYROUTER.top:443/".to_string(),
        );
        provider.builtin_id = Some("builtin-anyrouter".to_string());

        let policy = WafCookieManager::policy_for_provider(&provider).unwrap();

        assert_eq!(
            policy.required_cookie_names,
            vec![
                "acw_tc".to_string(),
                "cdn_sec_tc".to_string(),
                "acw_sc__v2".to_string()
            ]
        );
        assert_eq!(policy.validation_path.as_deref(), Some("/api/user/self"));

        // 无 builtin_id 且 id/name/url 均不匹配的自定义站没有策略
        let unrelated =
            CheckinProvider::new("Custom".to_string(), "https://custom.example".to_string());
        assert!(WafCookieManager::policy_for_provider(&unrelated).is_none());

        // 非 WAF 内置站（无 wafCookieNames）即使带 builtin_id 也没有策略
        assert!(WafCookieManager::policy_for_builtin_id("builtin-hotaru").is_none());
    }

    #[test]
    fn test_parse_cookie_pairs_ignores_empty_segments() {
        let cookies = WafCookieManager::parse_cookie_pairs(
            "acw_tc=tc-value; ; cdn_sec_tc=cdn-value; no-value; acw_sc__v2=v2-value",
        );

        assert_eq!(cookies.get("acw_tc"), Some(&"tc-value".to_string()));
        assert_eq!(cookies.get("cdn_sec_tc"), Some(&"cdn-value".to_string()));
        assert_eq!(cookies.get("acw_sc__v2"), Some(&"v2-value".to_string()));
        assert!(!cookies.contains_key("no-value"));
    }

    #[test]
    fn test_select_required_cookies_reports_missing_names_without_values() {
        let mut cookies = HashMap::new();
        cookies.insert("acw_tc".to_string(), "secret-tc".to_string());
        cookies.insert("cdn_sec_tc".to_string(), "secret-cdn".to_string());
        cookies.insert("session".to_string(), "secret-session".to_string());
        // 必选名单来自 catalog 的 anyrouter 条目（wafCookieNames）
        let required = WafCookieManager::policy_for_builtin_id("builtin-anyrouter")
            .unwrap()
            .required_cookie_names;

        let selection = WafCookieManager::select_required_cookies(&cookies, &required);

        assert!(!selection.is_complete());
        assert_eq!(
            selection.found_cookie_names,
            vec!["acw_tc".to_string(), "cdn_sec_tc".to_string()]
        );
        assert_eq!(
            selection.missing_cookie_names,
            vec!["acw_sc__v2".to_string()]
        );
        assert!(!selection.cookies.contains_key("session"));
    }
}
