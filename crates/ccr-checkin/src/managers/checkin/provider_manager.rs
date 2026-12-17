// 中转站提供商管理器
// 负责提供商配置的 CRUD 操作
// 使用 SQLite 统一存储（替代 JSON 文件）

use crate::core::error::DbError;
use crate::models::checkin::{
    CheckinProvider, CreateProviderRequest, ProvidersResponse, UpdateProviderRequest,
};
use ccr_db::database::{self, repositories::checkin_repo};

#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error("Provider not found: {0}")]
    NotFound(String),
    #[error("Provider already exists: {0}")]
    AlreadyExists(String),
    #[error("Database error: {0}")]
    Database(#[from] DbError),
    #[error(transparent)]
    Compatibility(#[from] database::checkin_compat::CompatibilityError),
    #[error("Remove associated accounts before deleting or changing a provider endpoint: {0}")]
    HasAccounts(String),
    #[error("Invalid provider configuration")]
    Invalid,
    #[error("Provider changed since review")]
    Changed,
}

pub type Result<T> = std::result::Result<T, ProviderError>;

impl From<rusqlite::Error> for ProviderError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error.into())
    }
}

fn conflicts(row: &CheckinProvider, proposed: &CheckinProvider) -> bool {
    use super::builtin_providers::{CatalogBinding, normalized_base_url};
    let address = normalized_base_url(&proposed.base_url);
    row.id == proposed.id
        || row.name.trim().eq_ignore_ascii_case(proposed.name.trim())
        || (address.is_some() && normalized_base_url(&row.base_url) == address)
        || CatalogBinding::inspect(proposed).overlaps(&CatalogBinding::inspect(row))
}

pub(super) fn clear_verification(conn: &rusqlite::Connection, id: &str) -> rusqlite::Result<()> {
    checkin_repo::delete_waf_cookies_by_provider(conn, id)?;
    checkin_repo::delete_waf_cookies_by_provider(conn, &crate::CheckinService::cf_cache_key(id))?;
    Ok(())
}

/// 提供商管理器
/// 使用 SQLite 统一存储
pub struct ProviderManager {
    db: database::DbAccess,
}

impl ProviderManager {
    /// 创建新的提供商管理器
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self::with_db(database::DbAccess::Global)
    }

    /// Use the same explicit database as the caller.
    pub fn with_db(db: database::DbAccess) -> Self {
        Self { db }
    }

    /// 获取所有提供商
    pub fn list(&self) -> Result<ProvidersResponse> {
        let mut providers = self.load_all()?;
        // 编辑入口会复用这些字段，不能用占位符替换请求配置。
        providers.retain(|site| !crate::access::provider_contains_token(site));
        let total = providers.len();
        Ok(ProvidersResponse { providers, total })
    }

    /// 根据 ID 获取提供商
    pub fn get(&self, id: &str) -> Result<CheckinProvider> {
        self.db
            .with_connection(|conn| checkin_repo::get_provider_by_id(conn, id))?
            .ok_or_else(|| ProviderError::NotFound(id.to_string()))
    }

    /// 根据名称获取提供商
    #[allow(dead_code)]
    pub fn get_by_name(&self, name: &str) -> Result<Option<CheckinProvider>> {
        let providers = self.db.with_connection(checkin_repo::get_all_providers)?;
        Ok(providers.into_iter().find(|p| p.name == name))
    }

    /// Add one catalog site, rechecking all legacy aliases under the write lock.
    pub fn add_builtin(&self, id: &str) -> Result<()> {
        let provider = super::builtin_providers::get_builtin_provider_by_id(id)
            .ok_or_else(|| ProviderError::NotFound(id.to_owned()))?
            .to_checkin_provider();
        self.add_distinct(&provider)
    }

    /// Add a site only if its identity and full base URL are both unclaimed.
    pub fn add_distinct(&self, provider: &CheckinProvider) -> Result<()> {
        if crate::access::provider_contains_token(provider) {
            return Err(ProviderError::Invalid);
        }
        super::with_writer(&self.db, |tx| {
            if checkin_repo::get_all_providers(tx)?
                .iter()
                .any(|row| conflicts(row, provider))
            {
                return Err(ProviderError::AlreadyExists(provider.id.clone()));
            }
            checkin_repo::insert_provider(tx, provider)?;
            Ok(())
        })
    }

    /// 创建提供商
    pub fn create(&self, request: CreateProviderRequest) -> Result<CheckinProvider> {
        let provider = request.into_provider();
        if crate::access::provider_contains_token(&provider) {
            return Err(ProviderError::Invalid);
        }
        let provider = super::with_writer(&self.db, |tx| {
            // 保持旧客户端仅按名称判重的创建规则。
            let existing = checkin_repo::get_all_providers(tx)?;
            if existing.iter().any(|p| p.name == provider.name) {
                return Err(ProviderError::AlreadyExists(provider.name));
            }
            checkin_repo::insert_provider(tx, &provider)?;
            Ok(provider)
        })?;

        tracing::info!("Created provider: {} ({})", provider.name, provider.id);
        Ok(provider)
    }

    /// 更新提供商
    pub fn update(&self, id: &str, request: UpdateProviderRequest) -> Result<CheckinProvider> {
        self.update_checked(id, request, |_| true)
    }

    /// Update a deployment after reviewing its linked account count.
    pub fn update_reviewed(
        &self,
        id: &str,
        request: UpdateProviderRequest,
        linked: usize,
        reviewed: impl FnOnce(&CheckinProvider) -> bool,
    ) -> Result<CheckinProvider> {
        self.update_inner(id, request, Some(linked), reviewed)
    }

    /// Reject stale edits and attempts to move saved credentials to another endpoint.
    pub fn update_checked(
        &self,
        id: &str,
        request: UpdateProviderRequest,
        reviewed: impl FnOnce(&CheckinProvider) -> bool,
    ) -> Result<CheckinProvider> {
        self.update_inner(id, request, None, reviewed)
    }

    fn update_inner(
        &self,
        id: &str,
        request: UpdateProviderRequest,
        linked: Option<usize>,
        reviewed: impl FnOnce(&CheckinProvider) -> bool,
    ) -> Result<CheckinProvider> {
        use crate::protocol::{normalized_address, validated_origin};
        super::with_writer(&self.db, |tx| {
            let Some(before) = checkin_repo::get_provider_by_id(tx, id)? else {
                return Err(ProviderError::NotFound(id.to_owned()));
            };
            if !reviewed(&before) {
                return Err(ProviderError::Changed);
            }
            let mut provider = before.clone();
            // 应用更新
            if let Some(name) = request.name {
                provider.name = name.trim().to_owned();
            }
            if let Some(base_url) = request.base_url {
                let Some(address) = normalized_address(&base_url) else {
                    return Err(ProviderError::Invalid);
                };
                provider.base_url = address;
            }
            if let Some(checkin_path) = request.checkin_path {
                provider.checkin_path = checkin_path;
            }
            if let Some(balance_path) = request.balance_path {
                provider.balance_path = balance_path;
            }
            if let Some(user_info_path) = request.user_info_path {
                provider.user_info_path = user_info_path;
            }
            if let Some(auth_header) = request.auth_header {
                provider.auth_header = auth_header;
            }
            if let Some(auth_prefix) = request.auth_prefix {
                provider.auth_prefix = auth_prefix;
            }
            if let Some(enabled) = request.enabled {
                provider.enabled = enabled;
            }

            if provider.enabled != before.enabled
                && let Some(expected) = linked
            {
                let current: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM checkin_accounts WHERE provider_id=?1",
                    [id],
                    |row| row.get(0),
                )?;
                if usize::try_from(current) != Ok(expected) {
                    return Err(ProviderError::Changed);
                }
            }

            if crate::access::provider_contains_token(&provider) {
                return Err(ProviderError::Invalid);
            }
            let changed = !crate::protocol::same_request_config(&provider, &before);
            Self::check_linked_site(tx, &before, &provider)?;
            if changed || provider.name != before.name {
                if provider.name.is_empty()
                    || validated_origin(&provider).is_none()
                    || crate::builtin_providers::CatalogBinding::inspect(&provider)
                        .requires_review()
                {
                    return Err(ProviderError::Invalid);
                }
                if checkin_repo::get_all_providers(tx)?
                    .iter()
                    .any(|row| row.id != id && conflicts(row, &provider))
                {
                    return Err(ProviderError::AlreadyExists(id.to_owned()));
                }
            }
            if !checkin_repo::update_provider(tx, &provider)? {
                return Err(ProviderError::NotFound(id.to_owned()));
            }
            if changed {
                clear_verification(tx, id)?;
            }
            let updated = checkin_repo::get_provider_by_id(tx, id)?;
            updated.ok_or_else(|| ProviderError::NotFound(id.to_owned()))
        })
    }

    /// 删除提供商 (需要检查是否有关联账号)
    pub fn delete(&self, id: &str, has_accounts: bool) -> Result<()> {
        if has_accounts {
            return Err(ProviderError::HasAccounts(id.to_string()));
        }
        self.delete_checked(id, |_| true)
    }

    /// Check the reviewed provider and its account references in one write transaction.
    pub fn delete_checked(
        &self,
        id: &str,
        reviewed: impl FnOnce(&CheckinProvider) -> bool,
    ) -> Result<()> {
        super::with_writer(&self.db, |tx| {
            let Some(current) = checkin_repo::get_provider_by_id(tx, id)? else {
                return Err(ProviderError::NotFound(id.to_owned()));
            };
            if !reviewed(&current) {
                return Err(ProviderError::Changed);
            }
            if checkin_repo::provider_has_accounts(tx, id)? {
                return Err(ProviderError::HasAccounts(id.to_owned()));
            }
            if !checkin_repo::delete_provider(tx, id)? {
                return Err(ProviderError::NotFound(id.to_owned()));
            }
            clear_verification(tx, id)?;
            Ok(())
        })
    }

    /// 批量导入提供商
    pub fn import_batch(
        &self,
        providers_to_import: Vec<CheckinProvider>,
        overwrite: bool,
    ) -> Result<(usize, usize)> {
        let mut imported = 0;
        let mut skipped = 0;
        self.import_batch_counted(providers_to_import, overwrite, &mut imported, &mut skipped)?;
        Ok((imported, skipped))
    }

    pub(super) fn import_batch_counted(
        &self,
        providers_to_import: Vec<CheckinProvider>,
        overwrite: bool,
        imported: &mut usize,
        skipped: &mut usize,
    ) -> Result<()> {
        // 旧端不经过原生导入预览。在同一写锁内先核对全批关联，再写第一条站点。
        if providers_to_import.is_empty() {
            return Ok(());
        }
        let total = providers_to_import.len();
        let count = super::with_writer(&self.db, |tx| -> Result<usize> {
            let existing = checkin_repo::get_all_providers(tx)?;
            if overwrite {
                for next in &providers_to_import {
                    if let Some(saved) = existing.iter().find(|site| site.id == next.id) {
                        Self::check_linked_site(tx, saved, next)?;
                    }
                }
            }
            let mut count = 0;
            for next in providers_to_import {
                count += usize::from(Self::import_one(tx, &existing, next, overwrite)?);
            }
            Ok(count)
        })?;
        *imported += count;
        *skipped += total - count;
        Ok(())
    }

    fn check_linked_site(
        conn: &rusqlite::Connection,
        saved: &CheckinProvider,
        next: &CheckinProvider,
    ) -> Result<()> {
        if crate::access::provider_contains_token(next) {
            return Err(ProviderError::Invalid);
        }
        if !crate::protocol::same_request_config(saved, next)
            && checkin_repo::provider_has_accounts(conn, &saved.id)?
        {
            return Err(ProviderError::HasAccounts(saved.id.clone()));
        }
        if (saved.name != next.name
            || saved.base_url != next.base_url
            || saved.builtin_id != next.builtin_id)
            && !crate::access::preserves_token_site(saved, next)
            && checkin_repo::get_accounts_by_provider(conn, &saved.id)?
                .iter()
                .any(crate::access::uses_token)
        {
            return Err(ProviderError::Invalid);
        }
        Ok(())
    }

    pub(super) fn import_one(
        conn: &rusqlite::Connection,
        existing: &[CheckinProvider],
        provider: CheckinProvider,
        overwrite: bool,
    ) -> Result<bool> {
        if crate::access::provider_contains_token(&provider) {
            return Err(ProviderError::Invalid);
        }
        if existing
            .iter()
            .any(|p| p.id == provider.id || p.name == provider.name)
        {
            if !overwrite {
                return Ok(false);
            }
            if !checkin_repo::update_provider(conn, &provider).map_err(DbError::from)? {
                return Err(ProviderError::NotFound(provider.id));
            }
        } else {
            checkin_repo::insert_provider(conn, &provider).map_err(DbError::from)?;
        }
        Ok(true)
    }

    /// 加载所有提供商（兼容旧 API）
    pub fn load_all(&self) -> Result<Vec<CheckinProvider>> {
        let providers = self.db.with_connection(checkin_repo::get_all_providers)?;
        Ok(providers)
    }

    /// 旧数据回填：为缺少 builtin_id 的提供商按 name/base_url 匹配内置目录并写回。
    /// 幂等操作（仅更新 builtin_id 为 NULL 的行），返回成功回填的数量。
    pub fn backfill_builtin_ids(&self) -> Result<usize> {
        use super::builtin_providers::get_builtin_providers;

        let providers = self.db.with_connection(checkin_repo::get_all_providers)?;
        let builtins = get_builtin_providers();
        let mut updated = 0;

        for provider in providers.iter().filter(|p| p.builtin_id.is_none()) {
            let matched = builtins.iter().find(|bp| {
                bp.name == provider.name
                    || bp.base_url.trim_end_matches('/') == provider.base_url.trim_end_matches('/')
            });

            if let Some(builtin) = matched {
                let written = self.db.with_connection(|conn| {
                    checkin_repo::set_provider_builtin_id_if_missing(
                        conn,
                        &provider.id,
                        &builtin.id,
                    )
                })?;
                if written {
                    updated += 1;
                }
            }
        }

        if updated > 0 {
            tracing::info!("Backfilled builtin_id for {} provider(s)", updated);
        }
        Ok(updated)
    }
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
        conn.execute("DELETE FROM checkin_providers", []).unwrap();
        f(&conn)
    }

    #[test]
    fn new_api_token_stays_out_of_provider_configuration_and_transfers() {
        let root = tempfile::tempdir().unwrap();
        let pool = database::create_memory_pool().unwrap();
        pool.get()
            .unwrap()
            .execute_batch(CREATE_TABLES_SQL)
            .unwrap();
        let db = database::DbAccess::Pool(pool.clone());
        let manager = ProviderManager::with_db(db.clone());
        let transfer = crate::ExportManager::with_db(root.path(), db);
        let token = format!("nap_{}", "k".repeat(43));
        let site = CheckinProvider::new("Site".into(), "https://first.invalid".into());
        let mut unsafe_site = site.clone();
        unsafe_site.auth_prefix = token.clone();
        assert!(crate::protocol::validated_origin(&unsafe_site).is_none());
        assert!(matches!(
            manager.add_distinct(&unsafe_site),
            Err(ProviderError::Invalid)
        ));
        let request = serde_json::from_value(
            serde_json::json!({"name":token,"base_url":"https://other.invalid"}),
        )
        .unwrap();
        assert!(matches!(
            manager.create(request),
            Err(ProviderError::Invalid)
        ));
        let data = crate::ExportData::new(vec![unsafe_site.clone()], vec![]);
        assert!(transfer.preview_import(&data).is_err());
        let source = root.path().join("incoming.json");
        std::fs::write(&source, serde_json::to_vec(&data).unwrap()).unwrap();
        assert!(transfer.preview_file(&source).is_err());
        assert!(
            transfer
                .import(data, &crate::ImportOptions::default())
                .is_err()
        );
        assert!(manager.load_all().unwrap().is_empty());
        manager.add_distinct(&site).unwrap();
        for patch in [
            serde_json::json!({"name":format!(r#"{{"x":"nap\u005f{}"}}"#, "k".repeat(43))}),
            serde_json::json!({"auth_prefix":token}),
            serde_json::json!({"checkin_path":format!("/{token}")}),
        ] {
            assert!(matches!(
                manager.update(&site.id, serde_json::from_value(patch).unwrap()),
                Err(ProviderError::Invalid)
            ));
        }
        assert_eq!(manager.get(&site.id).unwrap().name, site.name);
        checkin_repo::update_provider(&pool.get().unwrap(), &unsafe_site).unwrap();
        assert!(transfer.export(&crate::ExportOptions::default()).is_err());
        let target = root.path().join("outgoing.json");
        assert!(transfer.export_file(&target).is_err());
        assert!(!target.exists());
    }

    #[test]
    fn stale_edits_and_duplicate_addresses_do_not_replace_other_sites() {
        let pool = database::create_memory_pool().unwrap();
        pool.get()
            .unwrap()
            .execute_batch(CREATE_TABLES_SQL)
            .unwrap();
        let manager = ProviderManager::with_db(database::DbAccess::Pool(pool));
        let site = CheckinProvider::new("Site".into(), "https://first.invalid".into());
        manager.add_distinct(&site).unwrap();
        let second = CheckinProvider::new("Other".into(), "https://other.invalid".into());
        manager.add_distinct(&second).unwrap();
        for data in [
            r#"{"name":" other "}"#,
            r#"{"base_url":"https://OTHER.invalid:443/"}"#,
        ] {
            let patch = serde_json::from_str(data).unwrap();
            assert!(matches!(
                manager.update(&site.id, patch),
                Err(ProviderError::AlreadyExists(_))
            ));
        }
        manager
            .update(
                &site.id,
                serde_json::from_str(r#"{"enabled":false}"#).unwrap(),
            )
            .unwrap();
        let patch = serde_json::from_str(r#"{"name":"Outdated"}"#).unwrap();
        assert!(matches!(
            manager.update_checked(&site.id, patch, |row| row.enabled),
            Err(ProviderError::Changed)
        ));
        assert!(matches!(
            manager.delete_checked(&site.id, |row| row.enabled),
            Err(ProviderError::Changed)
        ));
        assert_eq!(manager.get(&site.id).unwrap().name, "Site");
    }

    #[test]
    fn linked_provider_keeps_its_address_and_credentials_until_unlinked() {
        let pool = database::create_memory_pool().unwrap();
        pool.get()
            .unwrap()
            .execute_batch(CREATE_TABLES_SQL)
            .unwrap();
        let db = database::DbAccess::Pool(pool);
        let manager = ProviderManager::with_db(db.clone());
        let site = CheckinProvider::new("Site".into(), "https://old.invalid".into());
        manager.add_distinct(&site).unwrap();
        let waf = crate::WafCookieManager::with_db(db.clone());
        let cf = crate::CheckinService::cf_cache_key(&site.id);
        for key in [&site.id, &cf] {
            waf.save(key, [("session".into(), "test".into())].into())
                .unwrap();
        }
        let account = crate::CheckinAccount::new(
            site.id.clone(),
            "Local".into(),
            "encrypted".into(),
            "1".into(),
        );
        db.with_connection(|conn| checkin_repo::insert_account(conn, &account))
            .unwrap();
        let toggle = || serde_json::from_str(r#"{"enabled":false}"#).unwrap();
        assert!(matches!(
            manager.update_reviewed(&site.id, toggle(), 0, |_| true),
            Err(ProviderError::Changed)
        ));
        assert!(manager.get(&site.id).unwrap().enabled);
        assert!(
            !manager
                .update_reviewed(&site.id, toggle(), 1, |_| true)
                .unwrap()
                .enabled
        );
        let change = || serde_json::from_str(r#"{"base_url":"https://NEW.invalid:443/"}"#).unwrap();
        assert!(matches!(
            manager.update(&site.id, change()),
            Err(ProviderError::HasAccounts(_))
        ));
        assert!(manager.delete(&site.id, false).is_err());
        assert_eq!(
            manager.get(&site.id).unwrap().base_url,
            "https://old.invalid"
        );
        assert!(waf.get_valid(&site.id).unwrap().is_some());
        db.with_connection(|conn| checkin_repo::delete_account(conn, &account.id))
            .unwrap();
        manager.update(&site.id, change()).unwrap();
        assert_eq!(
            manager.get(&site.id).unwrap().base_url,
            "https://new.invalid"
        );
        for key in [&site.id, &cf] {
            assert!(waf.get_valid(key).unwrap().is_none());
        }
    }

    #[test]
    fn test_create_and_get_provider() {
        with_test_db(|conn| {
            let request = CreateProviderRequest {
                name: "Test Provider".to_string(),
                base_url: "https://api.example.com".to_string(),
                checkin_path: None,
                balance_path: None,
                user_info_path: None,
                auth_header: None,
                auth_prefix: None,
                builtin_id: None,
            };

            let provider = request.into_provider();
            checkin_repo::insert_provider(conn, &provider).unwrap();

            let fetched = checkin_repo::get_provider_by_id(conn, &provider.id)
                .unwrap()
                .unwrap();
            assert_eq!(fetched.name, "Test Provider");
            assert!(fetched.enabled);
        });
    }

    #[test]
    fn test_list_providers() {
        with_test_db(|conn| {
            // 初始为空
            let providers = checkin_repo::get_all_providers(conn).unwrap();
            assert_eq!(providers.len(), 0);

            let p1 = CheckinProvider::new(
                "Provider 1".to_string(),
                "https://api1.example.com".to_string(),
            );
            let p2 = CheckinProvider::new(
                "Provider 2".to_string(),
                "https://api2.example.com".to_string(),
            );

            checkin_repo::insert_provider(conn, &p1).unwrap();
            checkin_repo::insert_provider(conn, &p2).unwrap();

            let providers = checkin_repo::get_all_providers(conn).unwrap();
            assert_eq!(providers.len(), 2);
        });
    }

    #[test]
    fn test_update_provider() {
        with_test_db(|conn| {
            let mut provider = CheckinProvider::new(
                "Original".to_string(),
                "https://api.example.com".to_string(),
            );
            checkin_repo::insert_provider(conn, &provider).unwrap();

            provider.name = "Updated".to_string();
            provider.base_url = "https://new-api.example.com".to_string();
            provider.enabled = false;
            provider.updated_at = Some(chrono::Utc::now());

            checkin_repo::update_provider(conn, &provider).unwrap();

            let fetched = checkin_repo::get_provider_by_id(conn, &provider.id)
                .unwrap()
                .unwrap();
            assert_eq!(fetched.name, "Updated");
            assert_eq!(fetched.base_url, "https://new-api.example.com");
            assert!(!fetched.enabled);
        });
    }

    #[test]
    fn test_delete_provider() {
        with_test_db(|conn| {
            let provider = CheckinProvider::new(
                "To Delete".to_string(),
                "https://api.example.com".to_string(),
            );
            checkin_repo::insert_provider(conn, &provider).unwrap();

            let deleted = checkin_repo::delete_provider(conn, &provider.id).unwrap();
            assert!(deleted);

            let fetched = checkin_repo::get_provider_by_id(conn, &provider.id).unwrap();
            assert!(fetched.is_none());
        });
    }

    #[test]
    fn test_backfill_builtin_ids_matches_by_name_and_base_url() {
        // 该测试覆盖「旧数据无 builtin_id 时一次性回填」路径，使用全局测试库
        database::initialize_for_test().unwrap();
        database::with_connection(|conn| {
            conn.execute("DELETE FROM checkin_providers", [])
                .map(|_| ())
        })
        .unwrap();

        // 旧行 1：按 name 匹配（base_url 已被用户改过）
        let by_name = CheckinProvider::new(
            "AnyRouter".to_string(),
            "https://renamed-url.example".to_string(),
        );
        // 旧行 2：按 base_url 匹配（name 已被用户改过，含尾部斜杠）
        let by_url = CheckinProvider::new("我的小站".to_string(), "https://codex.cab/".to_string());
        // 旧行 3：自定义站，不应被回填
        let custom =
            CheckinProvider::new("Custom".to_string(), "https://custom.example".to_string());
        // 旧行 4：已有 builtin_id，不应被覆盖
        let mut already =
            CheckinProvider::new("Hotaru".to_string(), "https://hotaruapi.com".to_string());
        already.builtin_id = Some("builtin-hotaru".to_string());

        for provider in [&by_name, &by_url, &custom, &already] {
            database::with_connection(|conn| checkin_repo::insert_provider(conn, provider))
                .unwrap();
        }

        let manager = ProviderManager::new();
        let updated = manager.backfill_builtin_ids().unwrap();
        assert_eq!(updated, 2);

        assert_eq!(
            manager.get(&by_name.id).unwrap().builtin_id.as_deref(),
            Some("builtin-anyrouter")
        );
        assert_eq!(
            manager.get(&by_url.id).unwrap().builtin_id.as_deref(),
            Some("builtin-codex-cab")
        );
        assert_eq!(manager.get(&custom.id).unwrap().builtin_id, None);
        assert_eq!(
            manager.get(&already.id).unwrap().builtin_id.as_deref(),
            Some("builtin-hotaru")
        );

        // 幂等：再跑一次不应有新的回填
        assert_eq!(manager.backfill_builtin_ids().unwrap(), 0);

        database::with_connection(|conn| {
            conn.execute("DELETE FROM checkin_providers", [])
                .map(|_| ())
        })
        .unwrap();
    }
}
