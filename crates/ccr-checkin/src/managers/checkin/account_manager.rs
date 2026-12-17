// 签到账号管理器
// 负责账号的 CRUD 操作，包括 Cookies JSON 加密存储
// 使用 SQLite 统一存储（替代 JSON 文件）

use crate::core::crypto::CryptoManager;
use crate::core::error::DbError;
use crate::models::checkin::{
    AccountInfo, AccountsResponse, CheckinAccount, CheckinProvider, CreateAccountRequest,
    UpdateAccountRequest,
};
use ccr_core::Secret;
use ccr_db::database::{self, repositories::checkin_repo};
use chrono::Utc;
use std::path::{Path, PathBuf};
#[path = "account_batch.rs"]
mod batch;
pub use batch::{AccountBatch, AccountChange, AccountIdentity, AccountVersion};

#[derive(Debug, thiserror::Error)]
#[allow(dead_code)]
pub enum AccountError {
    #[error("Account not found: {0}")]
    NotFound(String),
    #[error("Account changed while editing")]
    Changed,
    #[error("Invalid stored account configuration")]
    InvalidConfig,
    #[error("{0}")]
    InvalidPatch(&'static str),
    #[error("Provider not found: {0}")]
    ProviderNotFound(String),
    #[error("The selected provider has changed")]
    ProviderChanged,
    #[error("Database error: {0}")]
    Database(#[from] DbError),
    #[error(transparent)]
    Compatibility(#[from] database::checkin_compat::CompatibilityError),
    #[error("Encryption error: {0}")]
    CryptoError(String),
    #[error("Cannot save device key. Check free space and directory permissions.")]
    KeyStorage,
}

pub type Result<T> = std::result::Result<T, AccountError>;

impl From<rusqlite::Error> for AccountError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error.into())
    }
}

pub(super) fn verified_key(root: &Path, accounts: &[CheckinAccount]) -> Result<CryptoManager> {
    let key = CryptoManager::load_existing(root)
        .map_err(|_| AccountError::CryptoError("Device key unavailable".into()))?;
    for account in accounts {
        crate::access::verify(&key, &account.cookies_json_encrypted)
            .map_err(|_| AccountError::CryptoError("Device key mismatch".into()))?;
    }
    Ok(key)
}

/// 账号管理器
/// 使用 SQLite 统一存储
pub struct AccountManager {
    /// 签到数据目录（用于加密密钥）
    checkin_dir: PathBuf,
    /// 数据库访问句柄（默认全局池；测试/嵌入场景可注入独立池）
    db: database::DbAccess,
}

impl AccountManager {
    /// 创建新的账号管理器
    /// 注意：checkin_dir 仅用于加密密钥存储
    pub fn new(checkin_dir: &Path) -> Self {
        Self::with_db(checkin_dir, database::DbAccess::Global)
    }

    /// 注入式构造：测试或嵌入场景使用独立连接池
    pub fn with_db(checkin_dir: &Path, db: database::DbAccess) -> Self {
        Self {
            checkin_dir: checkin_dir.to_path_buf(),
            db,
        }
    }

    /// 获取所有账号 (列表路径不解密 Cookies，掩码为占位符)
    pub fn list(&self) -> Result<AccountsResponse> {
        let accounts = self.db.with_connection(checkin_repo::get_all_accounts)?;

        let account_infos = Self::list_entries(&accounts);

        let total = account_infos.len();
        Ok(AccountsResponse {
            accounts: account_infos,
            total,
        })
    }

    /// 根据提供商 ID 获取账号列表
    pub fn list_by_provider(&self, provider_id: &str) -> Result<Vec<AccountInfo>> {
        let accounts = self
            .db
            .with_connection(|conn| checkin_repo::get_accounts_by_provider(conn, provider_id))?;

        Ok(Self::list_entries(&accounts))
    }

    fn list_entries(accounts: &[CheckinAccount]) -> Vec<AccountInfo> {
        // 列表中的 ID 仍用于后续操作，不能把掩码当另一个账户的查找键。
        accounts
            .iter()
            .filter(|account| {
                !crate::access::contains_token(&account.id)
                    && !crate::access::contains_token(&account.provider_id)
            })
            .map(Self::to_account_info)
            .collect()
    }

    /// 检查提供商是否有关联账号
    pub fn has_accounts_for_provider(&self, provider_id: &str) -> Result<bool> {
        let accounts = self
            .db
            .with_connection(|conn| checkin_repo::get_accounts_by_provider(conn, provider_id))?;
        Ok(!accounts.is_empty())
    }

    /// 转换为账号信息（列表路径专用：不解密 Cookies，掩码用占位符；
    /// 真实掩码通过 `get_info` 单账号惰性生成，避免列表逐账号解密）
    fn to_account_info(account: &CheckinAccount) -> AccountInfo {
        Self::build_account_info(account, "****".to_string())
    }

    /// 用给定掩码组装账号信息
    fn build_account_info(account: &CheckinAccount, cookies_masked: String) -> AccountInfo {
        use crate::access::display_label as visible;
        AccountInfo {
            id: visible(&account.id),
            provider_id: visible(&account.provider_id),
            provider_name: None, // 由 Service 层填充
            name: visible(&account.name),
            cookies_masked,
            api_user: visible(&account.api_user),
            enabled: account.enabled,
            created_at: account.created_at,
            last_checkin_at: account.last_checkin_at,
            last_balance_check_at: account.last_balance_check_at,
            latest_balance: None, // 由 Service 层填充
            balance_currency: None,
            total_quota: None,    // 由 Service 层填充
            total_consumed: None, // 由 Service 层填充
            extra_config: if crate::access::contains_token(&account.extra_config) {
                "{}".into()
            } else {
                account.extra_config.clone()
            },
        }
    }

    /// 根据 ID 获取账号
    pub fn get(&self, id: &str) -> Result<CheckinAccount> {
        self.db
            .with_connection(|conn| checkin_repo::get_account_by_id(conn, id))?
            .ok_or_else(|| AccountError::NotFound(id.to_string()))
    }

    /// 根据 ID 获取账号信息（单账号惰性路径：解密生成真实掩码）
    pub fn get_info(&self, id: &str) -> Result<AccountInfo> {
        let account = self.get(id)?;
        self.masked_info(&account)
    }

    fn masked_info(&self, account: &CheckinAccount) -> Result<AccountInfo> {
        let crypto = CryptoManager::load_existing(&self.checkin_dir)
            .map_err(|e| AccountError::CryptoError(e.to_string()))?;
        let cookies_masked = match crypto.decrypt(&account.cookies_json_encrypted) {
            Ok(plaintext) => Self::masked_cookies_display(&plaintext),
            Err(_) => "****".to_string(), // 解密失败时显示占位符
        };
        Ok(Self::build_account_info(account, cookies_masked))
    }

    /// Build a masked save receipt without returning CDK or OAuth configuration.
    pub fn saved_info(&self, account: &CheckinAccount) -> AccountInfo {
        let mut receipt = self
            .masked_info(account)
            .unwrap_or_else(|_| Self::to_account_info(account));
        receipt.extra_config = "{}".into();
        receipt
    }

    /// 生成 Cookies 的掩码展示串（如 "session=sess...alue; token=****"）
    ///
    /// 仅做 JSON map 迭代 + 格式化；掩码算法本身由 [`Secret`] 的 Display
    /// 提供（全仓唯一实现 ccr_core::mask_sensitive），此处不携带第二套规则
    fn masked_cookies_display(plaintext: &Secret) -> String {
        if crate::access::contains_token(plaintext.expose()) {
            return "****".into();
        }
        match serde_json::from_str::<std::collections::HashMap<String, String>>(plaintext.expose())
        {
            Ok(cookies) => cookies
                .iter()
                .map(|(k, v)| format!("{}={}", k, Secret::from(v.as_str())))
                .collect::<Vec<_>>()
                .join("; "),
            Err(_) => "****".to_string(),
        }
    }

    /// 获取解密后的 Cookies JSON 和 API User
    pub fn get_cookies_json(&self, id: &str) -> Result<(Secret, String)> {
        let account = self.get(id)?;
        let crypto = CryptoManager::load_existing(&self.checkin_dir)
            .map_err(|e| AccountError::CryptoError(e.to_string()))?;
        let cookies_json = crypto
            .decrypt(&account.cookies_json_encrypted)
            .map_err(|e| AccountError::CryptoError(e.to_string()))?;
        if crate::access::contains_token(cookies_json.expose())
            || crate::access::contains_token(&account.api_user)
            || crate::access::contains_token(&account.id)
        {
            return Err(AccountError::InvalidConfig);
        }
        Ok((cookies_json, account.api_user))
    }

    /// 创建账号
    pub fn create(&self, request: CreateAccountRequest) -> Result<CheckinAccount> {
        self.create_checked(request, |_| true)
    }

    /// Validate the reviewed provider under the same write lock as the insert.
    /// The predicate must not perform I/O or acquire another database connection.
    pub fn create_checked(
        &self,
        request: CreateAccountRequest,
        matches: impl FnOnce(&CheckinProvider) -> bool,
    ) -> Result<CheckinAccount> {
        if crate::access::contains_token(&request.name)
            || crate::access::contains_token(&request.api_user)
            || crate::access::contains_token(&request.extra_config)
            || crate::access::contains_token(request.cookies_json.expose())
        {
            return Err(AccountError::InvalidConfig);
        }
        let mut account = CheckinAccount::new(
            request.provider_id,
            request.name,
            String::new(),
            request.api_user,
        );
        account.extra_config = request.extra_config;
        self.insert_reviewed(account, matches, |key, _, _| {
            key.encrypt(request.cookies_json.expose())
                .map_err(|e| AccountError::CryptoError(e.to_string()))
        })
    }

    /// Store an explicitly selected New API user token under a locked deployment identity.
    pub fn create_token_checked(
        &self,
        request: crate::access::TokenEnrollment,
        matches: impl FnOnce(&CheckinProvider) -> bool,
    ) -> Result<CheckinAccount> {
        if !request.valid() {
            return Err(AccountError::InvalidConfig);
        }
        let mut account = CheckinAccount::new(
            request.provider_id,
            request.name,
            String::new(),
            request.user,
        );
        account.extra_config = request.profile;
        self.insert_reviewed(
            account,
            |p| matches(p) && crate::access::supported(p),
            |key, account, provider| {
                crate::access::seal(key, account, provider, Some(&request.token))
            },
        )
    }

    fn insert_reviewed(
        &self,
        mut account: CheckinAccount,
        matches: impl FnOnce(&CheckinProvider) -> bool,
        seal: impl FnOnce(&CryptoManager, &CheckinAccount, &CheckinProvider) -> Result<String>,
    ) -> Result<CheckinAccount> {
        super::with_writer(&self.db, |tx| {
            let provider = checkin_repo::get_provider_by_id(tx, &account.provider_id)?
                .ok_or_else(|| AccountError::ProviderNotFound(account.provider_id.clone()))?;
            if !matches(&provider) {
                return Err(AccountError::ProviderChanged);
            }
            let existing = checkin_repo::get_all_accounts(tx)?;
            let crypto = if existing.is_empty() {
                CryptoManager::new(&self.checkin_dir).map_err(|error| match error {
                    crate::CryptoError::DirectoryError(_)
                    | crate::CryptoError::KeyWriteError(_) => AccountError::KeyStorage,
                    _ => AccountError::CryptoError(error.to_string()),
                })?
            } else {
                verified_key(&self.checkin_dir, &existing)?
            };

            account.cookies_json_encrypted = seal(&crypto, &account, &provider)?;
            if !crypto.still_current() {
                return Err(AccountError::CryptoError("Device key changed".into()));
            }
            checkin_repo::insert_account(tx, &account)?;
            Ok(account)
        })
    }

    /// Replace the reviewed token or forget it locally and disable this account.
    pub fn change_token(
        &self,
        id: &str,
        expected: &AccountIdentity,
        replacement: Option<Secret>,
    ) -> Result<CheckinAccount> {
        self.edit(id, |tx, account| {
            let site = checkin_repo::get_provider_by_id(tx, &account.provider_id)?
                .ok_or(AccountError::Changed)?;
            if !expected.matches(account, &site) || !crate::access::uses_token(account) {
                return Err(AccountError::Changed);
            }
            self.replace_locked(tx, account, &site, replacement.as_ref())
        })
    }

    fn replace_locked(
        &self,
        tx: &rusqlite::Transaction<'_>,
        account: &mut CheckinAccount,
        site: &CheckinProvider,
        replacement: Option<&Secret>,
    ) -> Result<()> {
        if !crate::access::uses_token(account) {
            return Err(AccountError::Changed);
        }
        let key = verified_key(&self.checkin_dir, std::slice::from_ref(account))?;
        let sealed = crate::access::seal(&key, account, site, replacement)?;
        batch::backup_locked(tx, &self.checkin_dir, "token")
            .map_err(database::checkin_compat::CompatibilityError::BackupFailed)?;
        if !key.still_current() {
            return Err(AccountError::CryptoError("Device key changed".into()));
        }
        account.cookies_json_encrypted = sealed;
        account.enabled &= replacement.is_some();
        account.updated_at = Some(Utc::now());
        Ok(())
    }

    /// 更新账号
    pub fn update(&self, id: &str, request: UpdateAccountRequest) -> Result<CheckinAccount> {
        self.update_if(id, request, |_, _| Ok(()))
    }

    /// Check the edited fields against the locked row. The predicate must not perform I/O or acquire locks.
    pub fn update_checked(
        &self,
        id: &str,
        request: UpdateAccountRequest,
        is_current: impl FnOnce(&CheckinAccount, &crate::CheckinProvider) -> bool,
    ) -> Result<CheckinAccount> {
        self.update_with_profile(id, request, None, is_current)
    }

    /// Patch display fields and credentials atomically against the reviewed account.
    pub fn update_with_profile(
        &self,
        id: &str,
        request: UpdateAccountRequest,
        profile: Option<super::ProfileEdit>,
        is_current: impl FnOnce(&CheckinAccount, &crate::CheckinProvider) -> bool,
    ) -> Result<CheckinAccount> {
        self.update_with_token(id, request, profile, None, is_current)
    }

    /// Commit a verified replacement and metadata in the same transaction.
    pub fn update_with_token(
        &self,
        id: &str,
        request: UpdateAccountRequest,
        profile: Option<super::ProfileEdit>,
        token: Option<Secret>,
        is_current: impl FnOnce(&CheckinAccount, &crate::CheckinProvider) -> bool,
    ) -> Result<CheckinAccount> {
        if profile.is_some() && request.extra_config.is_some() {
            return Err(AccountError::InvalidConfig);
        }
        let api_only = request.api_user.is_some() && request.cookies_json.is_none();
        self.update_if(id, request, |tx, account| {
            let provider = checkin_repo::get_provider_by_id(tx, &account.provider_id)?
                .ok_or(AccountError::Changed)?;
            if !is_current(account, &provider) {
                return Err(AccountError::Changed);
            }
            if let Some(patch) = profile {
                account.extra_config = patch.apply(&account.extra_config)?;
            }
            if let Some(token) = &token {
                self.replace_locked(tx, account, &provider, Some(token))?;
            }
            if api_only {
                verified_key(&self.checkin_dir, std::slice::from_ref(account))?;
            }
            Ok(())
        })
    }

    fn update_if(
        &self,
        id: &str,
        request: UpdateAccountRequest,
        validate: impl FnOnce(&rusqlite::Transaction<'_>, &mut CheckinAccount) -> Result<()>,
    ) -> Result<CheckinAccount> {
        if request
            .name
            .as_deref()
            .is_some_and(crate::access::contains_token)
            || request
                .api_user
                .as_deref()
                .is_some_and(crate::access::contains_token)
            || request
                .extra_config
                .as_deref()
                .is_some_and(crate::access::contains_token)
            || request
                .cookies_json
                .as_ref()
                .is_some_and(|v| crate::access::contains_token(v.expose()))
        {
            return Err(AccountError::InvalidConfig);
        }
        self.edit(id, |tx, account| {
            validate(tx, account)?;
            if crate::access::uses_token(account)
                && (request.cookies_json.is_some() || request.api_user.is_some())
            {
                return Err(AccountError::InvalidConfig);
            }
            if let Some(name) = request.name {
                account.name = name;
            }

            if let Some(cookies_json) = request.cookies_json {
                let crypto = verified_key(&self.checkin_dir, &checkin_repo::get_all_accounts(tx)?)?;
                account.cookies_json_encrypted = crypto
                    .encrypt(cookies_json.expose())
                    .map_err(|e| AccountError::CryptoError(e.to_string()))?;
            }

            if let Some(api_user) = request.api_user {
                account.api_user = api_user;
            }

            if let Some(enabled) = request.enabled {
                account.enabled = enabled;
            }

            if let Some(extra_config) = request.extra_config {
                account.extra_config = extra_config;
            }

            account.updated_at = Some(Utc::now());
            Ok(())
        })
    }

    fn edit(
        &self,
        id: &str,
        change: impl FnOnce(&rusqlite::Transaction<'_>, &mut CheckinAccount) -> Result<()>,
    ) -> Result<CheckinAccount> {
        super::with_writer(&self.db, |tx| {
            let mut account = checkin_repo::get_account_by_id(tx, id)?
                .ok_or_else(|| AccountError::NotFound(id.to_owned()))?;
            change(tx, &mut account)?;
            if !checkin_repo::update_account(tx, &account)? {
                return Err(AccountError::NotFound(id.to_owned()));
            }
            Ok(account)
        })
    }

    /// 更新账号签到时间
    pub fn update_checkin_time(&self, id: &str) -> Result<()> {
        self.edit(id, |_, account| {
            account.update_checkin_time();
            Ok(())
        })?;
        Ok(())
    }

    pub(crate) fn patch_extra_config(
        &self,
        id: &str,
        reviewed: impl FnOnce(&CheckinAccount, &CheckinProvider) -> bool,
        patch: impl FnOnce(&str, &CryptoManager) -> Result<String>,
    ) -> Result<()> {
        self.edit(id, |tx, account| {
            let site = checkin_repo::get_provider_by_id(tx, &account.provider_id)?
                .ok_or(AccountError::ProviderChanged)?;
            if !reviewed(account, &site) {
                return Err(AccountError::ProviderChanged);
            }
            let key = verified_key(&self.checkin_dir, std::slice::from_ref(account))?;
            account.extra_config = patch(&account.extra_config, &key)?;
            account.updated_at = Some(Utc::now());
            Ok(())
        })?;
        Ok(())
    }

    /// 更新账号余额检查时间
    pub fn update_balance_time(&self, id: &str) -> Result<()> {
        self.edit(id, |_, account| {
            account.update_balance_check_time();
            Ok(())
        })?;
        Ok(())
    }

    /// 删除账号
    pub fn delete(&self, id: &str) -> Result<()> {
        super::with_writer(&self.db, |transaction| Self::delete_locked(transaction, id))?;

        tracing::info!("Deleted account: {}", id);
        Ok(())
    }

    fn delete_locked(transaction: &rusqlite::Transaction<'_>, id: &str) -> Result<()> {
        if !checkin_repo::delete_account(transaction, id)? {
            return Err(AccountError::NotFound(id.to_string()));
        }
        checkin_repo::delete_records_by_account(transaction, id)?;
        checkin_repo::delete_balances_by_account(transaction, id)?;
        Ok(())
    }

    /// 获取所有启用的账号
    pub fn get_enabled_accounts(&self) -> Result<Vec<CheckinAccount>> {
        let accounts = self
            .db
            .with_connection(checkin_repo::get_enabled_accounts)?;
        Ok(accounts)
    }

    /// 加载所有账号（兼容旧 API）
    pub fn load_all(&self) -> Result<Vec<CheckinAccount>> {
        let accounts = self.db.with_connection(checkin_repo::get_all_accounts)?;
        Ok(accounts)
    }

    /// 批量导入账号
    pub fn import_batch(
        &self,
        accounts_to_import: Vec<CheckinAccount>,
        overwrite: bool,
    ) -> Result<(usize, usize)> {
        let mut imported = 0;
        let mut skipped = 0;
        self.import_batch_counted(accounts_to_import, overwrite, &mut imported, &mut skipped)?;
        Ok((imported, skipped))
    }

    pub(super) fn import_batch_counted(
        &self,
        accounts_to_import: Vec<CheckinAccount>,
        overwrite: bool,
        imported: &mut usize,
        skipped: &mut usize,
    ) -> Result<()> {
        for account in accounts_to_import {
            if super::with_writer(&self.db, |tx| Self::import_one(tx, account, overwrite))? {
                *imported += 1;
            } else {
                *skipped += 1;
            }
        }
        Ok(())
    }

    // 在同一写锁内检查导入冲突和提供商归属。
    pub(super) fn import_one(
        tx: &rusqlite::Connection,
        mut account: CheckinAccount,
        overwrite: bool,
    ) -> Result<bool> {
        if crate::access::uses_token(&account)
            || crate::access::contains_token(&account.name)
            || crate::access::contains_token(&account.api_user)
            || crate::access::contains_token(&account.extra_config)
        {
            return Err(AccountError::InvalidConfig);
        }
        let existing = checkin_repo::get_account_by_id(tx, &account.id)?;
        if existing.is_some() && !overwrite {
            return Ok(false);
        }
        if checkin_repo::get_provider_by_id(tx, &account.provider_id)?.is_none() {
            return Err(AccountError::ProviderNotFound(account.provider_id.clone()));
        }
        if let Some(existing) = existing {
            if crate::access::uses_token(&existing) {
                return Err(AccountError::InvalidConfig);
            }
            // 导出格式不包含本机扩展字段和历史时间，必须从锁内的当前行合并。
            account.extra_config = existing.extra_config;
            account.last_checkin_at = existing.last_checkin_at;
            account.last_balance_check_at = existing.last_balance_check_at;
            account.updated_at = existing.updated_at;
            if !checkin_repo::update_account(tx, &account)? {
                return Err(AccountError::NotFound(account.id.clone()));
            }
        } else {
            checkin_repo::insert_account(tx, &account)?;
        }
        Ok(true)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ccr_db::database::schema::CREATE_TABLES_SQL;
    use tempfile::TempDir;

    /// manager 级测试夹具：注入独立内存池（不触 GLOBAL_POOL），
    /// 加密密钥目录用临时目录。每个测试独立数据库，无跨测试清理。
    fn manager_with_memory_db() -> (TempDir, AccountManager) {
        let pool = database::create_memory_pool().unwrap();
        {
            let conn = pool.get().unwrap();
            conn.execute_batch(CREATE_TABLES_SQL).unwrap();
            let mut provider =
                crate::CheckinProvider::new("Fixture".into(), "https://fixture.invalid".into());
            provider.id = "provider-1".into();
            checkin_repo::insert_provider(&conn, &provider).unwrap();
        }
        let temp_dir = TempDir::new().unwrap();
        let manager = AccountManager::with_db(temp_dir.path(), database::DbAccess::Pool(pool));
        (temp_dir, manager)
    }

    fn create_request(name: &str, cookies_json: &str) -> CreateAccountRequest {
        CreateAccountRequest {
            provider_id: "provider-1".to_string(),
            name: name.to_string(),
            cookies_json: Secret::from(cookies_json),
            api_user: "12345".to_string(),
            extra_config: "{}".to_string(),
        }
    }

    #[tokio::test]
    async fn existing_ciphertext_never_regenerates_a_missing_key() {
        let (dir, manager) = manager_with_memory_db();
        let account = CheckinAccount::new(
            "provider-1".into(),
            "Fixture".into(),
            "unreadable".into(),
            "7".into(),
        );
        manager
            .db
            .with_connection(|conn| checkin_repo::insert_account(conn, &account))
            .unwrap();
        let key = dir.path().join("crypto.key");
        let service = crate::CheckinService::with_db(dir.path().to_owned(), manager.db.clone());
        let transfer = crate::ExportManager::with_db(dir.path(), manager.db.clone());
        // 旧端会直接显示服务错误，不应透露本机密钥路径。
        for error in [
            manager
                .get_cookies_json(&account.id)
                .unwrap_err()
                .to_string(),
            service.checkin(&account.id).await.unwrap_err().to_string(),
            service
                .query_balance(&account.id)
                .await
                .unwrap_err()
                .to_string(),
            service
                .test_connection(&account.id)
                .await
                .unwrap_err()
                .to_string(),
        ] {
            assert!(!error.contains(dir.path().to_string_lossy().as_ref()));
        }
        assert!(
            !service
                .validate_cached_waf_access(&account.id)
                .await
                .unwrap()
                .success
        );
        assert!(!key.exists());
        let encrypted = transfer.export(&crate::ExportOptions::default()).unwrap();
        assert!(encrypted.accounts[0].cookies_json_encrypted);
        assert!(!key.exists());
        assert!(
            transfer
                .import(encrypted, &crate::ImportOptions::default())
                .is_err()
        );
        assert!(!key.exists());
    }

    fn scoped_cookie_account(root: &TempDir, manager: &AccountManager) -> CheckinAccount {
        ccr_core::core::LockManager::with_scoped_directory(&root.path().join("locks"), || {
            Ok(manager.create(create_request("Fixture", "{}")).unwrap())
        })
        .unwrap()
    }

    #[test]
    fn new_api_tokens_cannot_enter_cookie_accounts_or_editable_fields() {
        let (dir, manager) = manager_with_memory_db();
        let raw = format!("nap_{}", "b".repeat(43));
        let escaped = format!(r#"{{"session":"{}"}}"#, raw.replace('_', r#"\u005f"#));
        assert!(manager.create(create_request(&raw, "{}")).is_err());
        assert!(manager.create(create_request("Fixture", &escaped)).is_err());
        let account = scoped_cookie_account(&dir, &manager);
        let update = || UpdateAccountRequest {
            name: None,
            cookies_json: None,
            api_user: None,
            enabled: None,
            extra_config: None,
        };
        for patch in [
            UpdateAccountRequest {
                name: Some(raw.clone()),
                ..update()
            },
            UpdateAccountRequest {
                api_user: Some(raw.clone()),
                ..update()
            },
            UpdateAccountRequest {
                cookies_json: Some(escaped.clone().into()),
                ..update()
            },
            UpdateAccountRequest {
                extra_config: Some(escaped),
                ..update()
            },
        ] {
            assert!(manager.update(&account.id, patch).is_err());
        }
        let next = crate::AccountProfile::from_fields(&raw, &raw, &raw);
        let previous = AccountVersion::capture(&account, None);
        assert!(
            manager
                .update_with_profile(
                    &account.id,
                    update(),
                    Some(crate::ProfileEdit { previous, next }),
                    |_, _| true
                )
                .is_err()
        );
        assert_eq!(manager.get(&account.id).unwrap().extra_config, "{}");
    }

    #[test]
    fn new_api_legacy_metadata_is_masked_and_kept_out_of_configuration_exports() {
        let (dir, manager) = manager_with_memory_db();
        let raw = format!("nap_{}", "b".repeat(43));
        let mut account = scoped_cookie_account(&dir, &manager);
        account.name = raw.clone();
        account.api_user = raw.clone();
        account.extra_config =
            crate::AccountProfile::from_fields(&raw, &raw, &raw).initial_config();
        manager
            .db
            .with_connection(|conn| checkin_repo::update_account(conn, &account))
            .unwrap();
        let shown = crate::AccountProfile::read(&account.extra_config);
        assert!(!shown.initial_config().contains(&raw));
        let info = manager.get_info(&account.id).unwrap();
        assert!(
            ![info.name, info.api_user, info.extra_config]
                .join(" ")
                .contains(&raw)
        );
        let transfer = crate::ExportManager::with_db(dir.path(), manager.db.clone());
        assert!(transfer.export(&crate::ExportOptions::default()).is_err());
    }

    #[test]
    fn invalid_profile_array_refuses_group_edit_without_overwriting_the_account() {
        let (_dir, manager) = manager_with_memory_db();
        let mut account = CheckinAccount::new(
            "provider-1".into(),
            "Fixture".into(),
            "encrypted".into(),
            "7".into(),
        );
        account.extra_config = r#"{"ccr_account_profile":["[1, 2]","G",[]],"extra":true}"#.into();
        let provider = manager
            .db
            .with_connection(|conn| {
                checkin_repo::insert_account(conn, &account)?;
                checkin_repo::get_provider_by_id(conn, &account.provider_id)
            })
            .unwrap()
            .unwrap();
        let previous = AccountVersion::capture(&account, Some(&provider));
        let identity = previous.identity.clone();
        let mut next = crate::AccountProfile::read(&account.extra_config);
        next.group = "changed".into();
        let result = manager.update_with_profile(
            &account.id,
            UpdateAccountRequest {
                name: Some("must-not-save".into()),
                cookies_json: None,
                api_user: None,
                enabled: None,
                extra_config: None,
            },
            Some(crate::ProfileEdit { previous, next }),
            |account, provider| identity.matches(account, provider),
        );
        assert!(matches!(result, Err(AccountError::InvalidConfig)));
        assert_eq!(
            crate::AccountProfile::read(&account.extra_config),
            crate::AccountProfile::default()
        );
        let saved = manager.get(&account.id).unwrap();
        assert_eq!(saved.extra_config, account.extra_config);
        assert_eq!(saved.name, account.name);
        assert_eq!(saved.updated_at, account.updated_at);
    }

    #[test]
    fn future_schema_after_balance_admission_preserves_previous_sample() {
        let (_dir, manager) = manager_with_memory_db();
        let account = CheckinAccount::new(
            "provider-1".into(),
            "Fixture".into(),
            "encrypted".into(),
            "7".into(),
        );
        let provider = manager
            .db
            .with_connection(|conn| {
                checkin_repo::insert_account(conn, &account)?;
                checkin_repo::get_provider_by_id(conn, &account.provider_id)
            })
            .unwrap()
            .unwrap();
        let identity = AccountIdentity::capture(&account, Some(&provider));
        let balances = crate::BalanceManager::with_db(manager.db.clone());
        let sample = |remaining| {
            crate::BalanceSnapshot::new(
                account.id.clone(),
                10.,
                10. - remaining,
                remaining,
                "USD".into(),
            )
        };
        let first = sample(6.);
        balances.save_refresh(&first, Some(&identity)).unwrap();
        manager
            .db
            .with_connection(|conn| {
                conn.execute_batch(
                    "INSERT INTO migrations(version,name,applied_at)
                     VALUES(999,'future',CURRENT_TIMESTAMP)",
                )
            })
            .unwrap();
        assert!(matches!(
            balances.save_refresh(&sample(5.), Some(&identity)),
            Err(database::checkin_compat::CompatibilityError::Incompatible)
        ));
        assert_eq!(
            manager.get(&account.id).unwrap().last_balance_check_at,
            Some(first.recorded_at)
        );
        assert_eq!(
            balances.get_latest(&account.id).unwrap().unwrap().id,
            first.id
        );
        assert_eq!(balances.list_by_account(&account.id).unwrap().len(), 1);
    }

    #[test]
    fn deleting_an_account_and_its_history_rolls_back_together() {
        use crate::models::checkin::{BalanceSnapshot, CheckinRecord};
        let (_directory, manager) = manager_with_memory_db();
        let account = manager
            .create(create_request("fixture", r#"{"session":"private"}"#))
            .unwrap();
        manager.db.with_connection(|connection| {
            checkin_repo::insert_record(connection, &CheckinRecord::success(account.id.clone(), None, None))?;
            checkin_repo::insert_balance(connection, &BalanceSnapshot::new(account.id.clone(), 10., 2., 8., "USD".into()))?;
            connection.execute_batch("CREATE TRIGGER reject_balance_delete BEFORE DELETE ON checkin_balances BEGIN SELECT RAISE(ABORT, 'fixture refusal'); END")
        }).unwrap();
        assert!(manager.delete(&account.id).is_err());
        assert!(manager.get(&account.id).is_ok());
        assert_eq!(
            crate::RecordManager::with_db(manager.db.clone())
                .get_by_account(&account.id, None)
                .unwrap()
                .total,
            1
        );
        assert!(
            crate::BalanceManager::with_db(manager.db.clone())
                .get_latest(&account.id)
                .unwrap()
                .is_some()
        );
        manager
            .db
            .with_connection(|connection| {
                connection.execute_batch("DROP TRIGGER reject_balance_delete")
            })
            .unwrap();
        manager.delete(&account.id).unwrap();
        assert_eq!(
            crate::RecordManager::with_db(manager.db.clone())
                .get_by_account(&account.id, None)
                .unwrap()
                .total,
            0
        );
        assert!(
            crate::BalanceManager::with_db(manager.db.clone())
                .get_latest(&account.id)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn test_create_and_get_roundtrip_encrypts_cookies() {
        let (_dir, manager) = manager_with_memory_db();

        let created = manager
            .create(create_request("Test Account", r#"{"session": "abc123"}"#))
            .unwrap();

        // 密文入库：存储字段不含明文片段
        assert!(!created.cookies_json_encrypted.contains("abc123"));

        let fetched = manager.get(&created.id).unwrap();
        assert_eq!(fetched.name, "Test Account");
        assert_eq!(fetched.api_user, "12345");
        assert!(fetched.enabled);

        // manager 解密路径可还原明文
        let (cookies, api_user) = manager.get_cookies_json(&created.id).unwrap();
        assert_eq!(cookies.expose(), r#"{"session": "abc123"}"#);
        assert_eq!(api_user, "12345");
    }

    #[test]
    fn test_get_info_masks_cookie_values() {
        let (_dir, manager) = manager_with_memory_db();
        let created = manager
            .create(create_request("Masked", r#"{"session": "abc123"}"#))
            .unwrap();

        let info = manager.get_info(&created.id).unwrap();

        // 惰性解密生成真实掩码：有键名、无明文值
        assert!(info.cookies_masked.contains("session="));
        assert!(!info.cookies_masked.contains("abc123"));
    }

    #[test]
    fn test_list_uses_placeholder_mask() {
        let (_dir, manager) = manager_with_memory_db();
        assert_eq!(manager.list().unwrap().total, 0);

        manager
            .create(create_request("Account 1", r#"{"session": "abc123"}"#))
            .unwrap();

        let response = manager.list().unwrap();
        assert_eq!(response.total, 1);
        // 列表路径不解密：掩码为占位符
        assert_eq!(response.accounts[0].cookies_masked, "****");
    }

    #[test]
    fn test_list_path_conversion_does_not_decrypt_cookies() {
        // 列表路径转换不接收 CryptoManager（签名级保证不解密），
        // 即使 cookies 密文是任意垃圾内容也能产出占位掩码。
        let account = CheckinAccount::new(
            "provider-1".to_string(),
            "Masked Account".to_string(),
            "not-a-valid-ciphertext".to_string(),
            "12345".to_string(),
        );

        let info = AccountManager::to_account_info(&account);

        assert_eq!(info.cookies_masked, "****");
        assert_eq!(info.name, "Masked Account");
        assert_eq!(info.api_user, "12345");
        // 占位掩码不应泄露任何密文片段
        assert!(!info.cookies_masked.contains("not-a-valid"));
    }

    #[test]
    fn ignored_account_insert_never_reports_creation_or_import() {
        let (directory, manager) = manager_with_memory_db();
        manager
            .db
            .with_connection(|conn| {
                conn.execute_batch(
                    "CREATE TRIGGER skip_insert BEFORE INSERT ON checkin_accounts
             BEGIN SELECT RAISE(IGNORE); END;",
                )
            })
            .unwrap();
        let result = ccr_core::core::LockManager::with_scoped_directory(
            &directory.path().join("locks"),
            || Ok(manager.create(create_request("New", "{}"))),
        )
        .unwrap();
        assert!(result.is_err());
        let row = CheckinAccount::new(
            "provider-1".into(),
            "Import".into(),
            "fixture".into(),
            "1".into(),
        );
        assert!(manager.import_batch(vec![row], false).is_err());
        assert_eq!(manager.list().unwrap().total, 0);
    }

    #[test]
    fn valid_but_unrelated_key_cannot_replace_or_append_credentials() {
        let (directory, manager) = manager_with_memory_db();
        ccr_core::core::LockManager::with_scoped_directory(&directory.path().join("locks"), || {
            let created = manager.create(create_request("Original", "{}")).unwrap();
            let wrong = CryptoManager::new(&directory.path().join("other")).unwrap();
            std::fs::copy(wrong.key_path(), directory.path().join("crypto.key")).unwrap();
            let updated = manager.update(
                &created.id,
                UpdateAccountRequest {
                    name: Some("Changed".into()),
                    cookies_json: Some("{}".into()),
                    api_user: None,
                    enabled: None,
                    extra_config: None,
                },
            );
            assert!(matches!(updated, Err(AccountError::CryptoError(_))));
            assert!(matches!(
                manager.create(create_request("New", "{}")),
                Err(AccountError::CryptoError(_))
            ));
            assert_eq!(manager.list().unwrap().total, 1);
            assert!(
                manager.get(&created.id).unwrap().cookies_json_encrypted
                    == created.cookies_json_encrypted
            );
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn update_without_key_preserves_metadata_and_refuses_cookie_replacement() {
        let (directory, manager) = manager_with_memory_db();
        ccr_core::core::LockManager::with_scoped_directory(&directory.path().join("locks"), || {
            let created = manager
                .create(create_request("Original", r#"{"session":"original"}"#))
                .unwrap();
            let key = directory.path().join("crypto.key");
            std::fs::remove_file(&key).unwrap();
            let updated = manager
                .update(
                    &created.id,
                    UpdateAccountRequest {
                        name: Some("Metadata".into()),
                        cookies_json: None,
                        api_user: None,
                        enabled: Some(false),
                        extra_config: None,
                    },
                )
                .unwrap();
            assert_eq!(updated.name, "Metadata");
            assert!(!updated.enabled);
            assert_eq!(
                updated.cookies_json_encrypted,
                created.cookies_json_encrypted
            );
            assert!(
                !key.exists(),
                "metadata updates must not generate a replacement key"
            );
            for damaged in [false, true] {
                if damaged {
                    std::fs::write(&key, b"damaged-original-key").unwrap();
                }
                let result = manager.update(
                    &created.id,
                    UpdateAccountRequest {
                        name: Some("Must not save".into()),
                        cookies_json: Some(r#"{"session":"replacement"}"#.into()),
                        api_user: None,
                        enabled: None,
                        extra_config: None,
                    },
                );
                assert!(matches!(result, Err(AccountError::CryptoError(_))));
                let unchanged = manager.get(&created.id).unwrap();
                assert_eq!(unchanged.name, "Metadata");
                assert_eq!(
                    unchanged.cookies_json_encrypted,
                    created.cookies_json_encrypted
                );
                if damaged {
                    assert_eq!(std::fs::read(&key).unwrap(), b"damaged-original-key");
                } else {
                    assert!(!key.exists());
                }
            }
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn metadata_receipt_does_not_depend_on_a_readable_device_key() {
        let (directory, manager) = manager_with_memory_db();
        let mut request = create_request("Before", "{}");
        let extra = r#"{"x666_access_token":"cdk-sentinel","oauth":{"secret":"oauth-sentinel"}}"#;
        request.extra_config = extra.into();
        let created = ccr_core::core::LockManager::with_scoped_directory(
            &directory.path().join("locks"),
            || Ok(manager.create(request).unwrap()),
        )
        .unwrap();
        let created_receipt = manager.saved_info(&created);
        std::fs::remove_file(directory.path().join("crypto.key")).unwrap();
        let saved = manager
            .update(
                &created.id,
                UpdateAccountRequest {
                    name: Some("After".into()),
                    cookies_json: None,
                    api_user: None,
                    enabled: None,
                    extra_config: None,
                },
            )
            .unwrap();
        let receipt = manager.saved_info(&saved);
        assert_eq!(receipt.name, "After");
        assert_eq!(receipt.cookies_masked, "****");
        for value in [receipt, created_receipt] {
            let serialized = serde_json::to_string(&value).unwrap();
            assert!(!serialized.contains("sentinel"));
            assert_eq!(value.extra_config, "{}");
        }
        assert!(manager.get(&created.id).unwrap().extra_config == extra);
        assert!(!directory.path().join("crypto.key").exists());
    }

    #[tokio::test]
    async fn decrypted_invalid_cookies_request_an_edit_instead_of_key_recovery() {
        let (directory, manager) = manager_with_memory_db();
        let account = ccr_core::core::LockManager::with_scoped_directory(
            &directory.path().join("locks"),
            || Ok(manager.create(create_request("Broken", "[]")).unwrap()),
        )
        .unwrap();
        let service =
            crate::CheckinService::with_db(directory.path().to_owned(), manager.db.clone());
        assert_eq!(
            service
                .test_connection(&account.id)
                .await
                .unwrap_err()
                .error_code(),
            "cookie_expired"
        );
    }

    #[test]
    fn failed_initialization_hides_the_device_path() {
        let directory = TempDir::new().unwrap();
        let occupied = directory.path().join("occupied");
        std::fs::write(&occupied, "fixture").unwrap();
        let error = ccr_core::core::LockManager::with_scoped_directory(
            &directory.path().join("locks"),
            || Ok(CryptoManager::new(&occupied.join("subdir")).err().unwrap()),
        )
        .unwrap();
        assert!(
            !error
                .to_string()
                .contains(directory.path().to_string_lossy().as_ref())
        );
    }

    #[test]
    fn credential_reads_never_initialize_a_missing_or_malformed_existing_key() {
        let (directory, manager) = manager_with_memory_db();
        ccr_core::core::LockManager::with_scoped_directory(&directory.path().join("locks"), || {
            let account = manager
                .create(create_request("Original", r#"{"session":"original-read"}"#))
                .unwrap();
            let key = directory.path().join("crypto.key");
            let original = std::fs::read(&key).unwrap();
            std::fs::remove_file(&key).unwrap();
            for damaged in [false, true] {
                if damaged {
                    std::fs::write(&key, b"damaged-reader-key").unwrap();
                }
                assert!(matches!(
                    manager.get_info(&account.id),
                    Err(AccountError::CryptoError(_))
                ));
                assert!(matches!(
                    manager.get_cookies_json(&account.id),
                    Err(AccountError::CryptoError(_))
                ));
                assert_eq!(
                    manager.get(&account.id).unwrap().cookies_json_encrypted,
                    account.cookies_json_encrypted
                );
                if damaged {
                    assert_eq!(std::fs::read(&key).unwrap(), b"damaged-reader-key");
                } else {
                    assert!(!key.exists());
                }
            }
            std::fs::write(&key, original).unwrap();
            assert_eq!(
                manager.get_cookies_json(&account.id).unwrap().0.expose(),
                r#"{"session":"original-read"}"#
            );
            assert!(manager.get_info(&account.id).is_ok());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn test_update_account_reencrypts_cookies() {
        let (_dir, manager) = manager_with_memory_db();
        let created = manager
            .create(create_request("Original", r#"{"session": "abc123"}"#))
            .unwrap();

        let updated = manager
            .update(
                &created.id,
                UpdateAccountRequest {
                    name: Some("Updated".to_string()),
                    cookies_json: Some(Secret::from(r#"{"session": "new456"}"#)),
                    api_user: None,
                    enabled: Some(false),
                    extra_config: None,
                },
            )
            .unwrap();

        assert_eq!(updated.name, "Updated");
        assert!(!updated.enabled);
        assert!(updated.updated_at.is_some());

        // 新 cookies 重加密后仍可解密
        let (cookies, _) = manager.get_cookies_json(&created.id).unwrap();
        assert_eq!(cookies.expose(), r#"{"session": "new456"}"#);
    }

    #[test]
    fn test_delete_account_then_not_found() {
        let (_dir, manager) = manager_with_memory_db();
        let created = manager
            .create(create_request("To Delete", r#"{"k": "v"}"#))
            .unwrap();

        manager.delete(&created.id).unwrap();

        assert!(matches!(
            manager.get(&created.id),
            Err(AccountError::NotFound(_))
        ));
        assert!(matches!(
            manager.delete(&created.id),
            Err(AccountError::NotFound(_))
        ));
    }

    #[test]
    fn test_list_by_provider_scopes_accounts() {
        let (_dir, manager) = manager_with_memory_db();
        manager
            .create(create_request("Account", r#"{"k": "v"}"#))
            .unwrap();

        assert_eq!(manager.list_by_provider("provider-1").unwrap().len(), 1);
        assert!(manager.list_by_provider("provider-2").unwrap().is_empty());
        assert!(manager.has_accounts_for_provider("provider-1").unwrap());
        assert!(!manager.has_accounts_for_provider("provider-2").unwrap());
    }
}
