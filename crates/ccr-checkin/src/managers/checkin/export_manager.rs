// 导入/导出管理器
// 负责配置的导入和导出操作

use crate::core::crypto::CryptoManager;
use crate::managers::checkin::{AccountManager, ProviderManager};
use crate::models::checkin::{
    CheckinAccount, CheckinProvider, EXPORT_VERSION, ExportAccount, ExportData, ExportOptions,
    ImportConflictStrategy, ImportOptions, ImportPreviewItem, ImportPreviewResponse, ImportResult,
};
use ccr_db::database::{self, DbAccess};
use std::path::{Path, PathBuf};
#[path = "export_transfer.rs"]
mod transfer;
pub(crate) use transfer::safe_target;
pub use transfer::{ImportBackup, ImportReceipt, ImportSession};

#[derive(Debug, thiserror::Error)]
#[allow(dead_code)]
pub enum ExportError {
    #[error("Cannot access the local check-in database")]
    Target(#[from] database::checkin_compat::CompatibilityError),
    #[error("Import source or local data changed; preview again")]
    Conflict,
    #[error("Provider identity or credential destination requires review")]
    AssociationRisk,
    #[error("No committed import recovery point is available")]
    NoBackup,
    #[error("Cannot verify the backup or its target")]
    RestoreConflict,
    #[error("The original local credential key is missing or unreadable")]
    ExistingKeyUnavailable,
    #[error("Export requires a new destination file")]
    DestinationExists,
    #[error("Import stopped before completion")]
    PartialImport {
        receipt: Box<ImportReceipt>,
        source: Box<ExportError>,
    },
    #[error("Failed to export: {0}")]
    ExportFailed(String),
    #[error("Failed to import: {0}")]
    ImportFailed(String),
    #[error("Version incompatible: {0}")]
    VersionIncompatible(String),
    #[error("Crypto error: {0}")]
    CryptoError(String),
    #[error("Provider error: {0}")]
    ProviderError(String),
    #[error("Account error: {0}")]
    AccountError(String),
}

pub type Result<T> = std::result::Result<T, ExportError>;

/// 导入/导出管理器
pub struct ExportManager {
    /// 签到数据目录
    checkin_dir: PathBuf,
    db: DbAccess,
}

impl ExportManager {
    fn check_provider_fields(providers: &[CheckinProvider]) -> Result<()> {
        if providers.iter().any(crate::access::provider_contains_token) {
            return Err(ExportError::AssociationRisk);
        }
        Ok(())
    }

    fn check_account_fields(accounts: &[ExportAccount], key: Option<&CryptoManager>) -> Result<()> {
        for account in accounts {
            if [
                &account.id,
                &account.provider_id,
                &account.name,
                &account.api_user,
            ]
            .into_iter()
            .any(|s| crate::access::contains_token(s))
                || crate::access::contains_token(account.cookies_json.expose())
            {
                return Err(ExportError::AssociationRisk);
            }
            // 旧端无原密钥时仍可备份密文或提示重新授权，能解密时必须核对明文。
            if account.cookies_json_encrypted
                && let Some(key) = key
                && let Ok(clear) = key.decrypt(account.cookies_json.expose())
                && crate::access::contains_token(clear.expose())
            {
                return Err(ExportError::AssociationRisk);
            }
        }
        Ok(())
    }

    /// 创建新的导入/导出管理器
    pub fn new(checkin_dir: &Path) -> Self {
        Self::with_db(checkin_dir, database::DbAccess::Global)
    }

    /// Bind all import/export managers to the caller's captured database and crypto root.
    pub fn with_db(checkin_dir: &Path, db: DbAccess) -> Self {
        Self {
            checkin_dir: checkin_dir.to_path_buf(),
            db,
        }
    }

    /// 导出配置
    pub fn export(&self, options: &ExportOptions) -> Result<ExportData> {
        let provider_manager = ProviderManager::with_db(self.db.clone());
        let account_manager = AccountManager::with_db(&self.checkin_dir, self.db.clone());

        // 获取所有提供商
        let providers = provider_manager
            .load_all()
            .map_err(|e| ExportError::ProviderError(e.to_string()))?;
        Self::check_provider_fields(&providers)?;

        // 获取所有账号
        let accounts = if options.providers_only {
            Vec::new()
        } else {
            let raw_accounts = account_manager
                .load_all()
                .map_err(|e| ExportError::AccountError(e.to_string()))?;

            // 转换为导出格式
            self.convert_accounts_for_export(&raw_accounts, options)?
        };

        Ok(ExportData::new(providers, accounts))
    }

    /// 转换账号为导出格式
    fn convert_accounts_for_export(
        &self,
        accounts: &[CheckinAccount],
        options: &ExportOptions,
    ) -> Result<Vec<ExportAccount>> {
        let key = if accounts.is_empty() {
            None
        } else {
            CryptoManager::load_existing(&self.checkin_dir).ok()
        };
        Self::encode_accounts(accounts, options, key.as_ref())
    }

    fn encode_accounts(
        accounts: &[CheckinAccount],
        options: &ExportOptions,
        crypto: Option<&CryptoManager>,
    ) -> Result<Vec<ExportAccount>> {
        let mut export_accounts = Vec::with_capacity(accounts.len());

        for account in accounts {
            // 旧配置格式只支持 Cookie，令牌仅保留在本机和已验证的完整库备份中。
            if crate::access::uses_token(account) {
                continue;
            }
            let (cookies_json, encrypted) = if options.include_plaintext_keys {
                // 导出明文 Cookies JSON（用户显式选择 include_plaintext_keys，
                // 明文导出是合法消费点）
                let plaintext = crypto
                    .ok_or(ExportError::ExistingKeyUnavailable)?
                    .decrypt(&account.cookies_json_encrypted)
                    .map_err(|e| ExportError::CryptoError(e.to_string()))?;
                (plaintext, false)
            } else {
                // 保持加密状态
                (
                    ccr_core::Secret::new(account.cookies_json_encrypted.clone()),
                    true,
                )
            };

            export_accounts.push(ExportAccount {
                id: account.id.clone(),
                provider_id: account.provider_id.clone(),
                name: account.name.clone(),
                cookies_json,
                cookies_json_encrypted: encrypted,
                api_user: account.api_user.clone(),
                enabled: account.enabled,
                created_at: account.created_at,
            });
        }

        Self::check_account_fields(&export_accounts, crypto)?;
        Ok(export_accounts)
    }

    /// 预览导入
    pub fn preview_import(&self, data: &ExportData) -> Result<ImportPreviewResponse> {
        Self::check_provider_fields(&data.providers)?;
        let key = CryptoManager::load_existing(&self.checkin_dir).ok();
        Self::check_account_fields(&data.accounts, key.as_ref())?;
        let provider_manager = ProviderManager::with_db(self.db.clone());
        let account_manager = AccountManager::with_db(&self.checkin_dir, self.db.clone());

        // 获取现有数据
        let existing_providers = provider_manager
            .load_all()
            .map_err(|e| ExportError::ProviderError(e.to_string()))?;
        let existing_accounts = account_manager
            .load_all()
            .map_err(|e| ExportError::AccountError(e.to_string()))?;

        Ok(Self::preview_against(
            data,
            &existing_providers,
            &existing_accounts,
        ))
    }

    fn preview_against(
        data: &ExportData,
        existing_providers: &[CheckinProvider],
        existing_accounts: &[CheckinAccount],
    ) -> ImportPreviewResponse {
        let version_compatible = data.version == EXPORT_VERSION;
        let export_version = crate::access::display_label(&data.version);
        let mut items = Vec::new();
        let mut new_providers = 0;
        let mut conflicting_providers = 0;
        let mut new_accounts = 0;
        let mut conflicting_accounts = 0;
        let mut warnings = Vec::new();

        // 检查提供商
        for provider in &data.providers {
            let conflict = existing_providers
                .iter()
                .find(|p| p.id == provider.id || p.name == provider.name);

            if conflict.is_some() {
                conflicting_providers += 1;
                items.push(ImportPreviewItem {
                    item_type: "provider".to_string(),
                    name: provider.name.clone(),
                    id: provider.id.clone(),
                    has_conflict: true,
                    conflict_with: conflict.map(|c| crate::access::display_label(&c.name)),
                });
            } else {
                new_providers += 1;
                items.push(ImportPreviewItem {
                    item_type: "provider".to_string(),
                    name: provider.name.clone(),
                    id: provider.id.clone(),
                    has_conflict: false,
                    conflict_with: None,
                });
            }
        }

        // 检查账号
        let keys_encrypted = data.accounts.iter().all(|a| a.cookies_json_encrypted);

        for account in &data.accounts {
            let conflict = existing_accounts.iter().find(|a| a.id == account.id);

            if conflict.is_some() {
                conflicting_accounts += 1;
                items.push(ImportPreviewItem {
                    item_type: "account".to_string(),
                    name: account.name.clone(),
                    id: account.id.clone(),
                    has_conflict: true,
                    conflict_with: conflict.map(|c| crate::access::display_label(&c.name)),
                });
            } else {
                new_accounts += 1;
                items.push(ImportPreviewItem {
                    item_type: "account".to_string(),
                    name: account.name.clone(),
                    id: account.id.clone(),
                    has_conflict: false,
                    conflict_with: None,
                });
            }
        }

        // 添加警告
        if keys_encrypted {
            warnings.push(
                "Cookies 已加密。如果在不同设备上导入，可能无法解密，需要重新输入 Cookies。"
                    .to_string(),
            );
        }

        if !version_compatible {
            warnings.push(format!(
                "导出版本 ({}) 与当前版本 ({}) 不匹配，可能存在兼容性问题。",
                export_version, EXPORT_VERSION
            ));
        }

        ImportPreviewResponse {
            version_compatible,
            export_version,
            items,
            new_providers,
            conflicting_providers,
            new_accounts,
            conflicting_accounts,
            keys_encrypted,
            warnings,
        }
    }

    /// 执行导入
    pub fn import(&self, data: ExportData, options: &ImportOptions) -> Result<ImportResult> {
        Self::check_provider_fields(&data.providers)?;
        let mut result = ImportResult::success("导入完成");
        let provider_manager = ProviderManager::with_db(self.db.clone());
        let account_manager = AccountManager::with_db(&self.checkin_dir, self.db.clone());

        let existing_accounts = account_manager
            .load_all()
            .map_err(|error| ExportError::AccountError(error.to_string()))?;

        let overwrite = options.conflict_strategy == ImportConflictStrategy::Overwrite;
        if overwrite && !options.providers_only {
            let token_accounts: std::collections::HashSet<_> = existing_accounts
                .iter()
                .filter(|account| crate::access::uses_token(account))
                .map(|account| &account.id)
                .collect();
            if data
                .accounts
                .iter()
                .any(|account| token_accounts.contains(&account.id))
            {
                return Err(ExportError::AssociationRisk);
            }
        }

        // 旧客户端也必须先验证本地密文，避免写入提供商后才发现密钥已丢失。
        let existing_key = if !options.providers_only
            && !data.accounts.is_empty()
            && !existing_accounts.is_empty()
        {
            Some(
                crate::account_manager::verified_key(&self.checkin_dir, &existing_accounts)
                    .map_err(|_| ExportError::ExistingKeyUnavailable)?,
            )
        } else {
            CryptoManager::load_existing(&self.checkin_dir).ok()
        };
        // 导入账户时在下方转换循环中核对明文，不重复解密。
        Self::check_account_fields(
            &data.accounts,
            existing_key.as_ref().filter(|_| options.providers_only),
        )?;

        // 在首笔站点写入前完成全部凭据核对和转换。空库确认完整导入时保留原初始化行为。
        let mut accounts_to_import = Vec::new();
        let mut need_reauth = 0;
        if !options.providers_only && (!data.accounts.is_empty() || existing_accounts.is_empty()) {
            let crypto = match existing_key {
                Some(key) => key,
                None => CryptoManager::new(&self.checkin_dir)
                    .map_err(|e| ExportError::CryptoError(e.to_string()))?,
            };

            for export_account in data.accounts {
                let cookies_json_encrypted = if export_account.cookies_json_encrypted {
                    // 尝试解密并重新加密（验证密钥是否匹配）
                    match crypto.decrypt(export_account.cookies_json.expose()) {
                        Ok(plaintext) if crate::access::contains_token(plaintext.expose()) => {
                            return Err(ExportError::AssociationRisk);
                        }
                        Ok(plaintext) => crypto
                            .encrypt(plaintext.expose())
                            .map_err(|e| ExportError::CryptoError(e.to_string()))?,
                        Err(_) => {
                            // 无法解密，可能是不同设备
                            need_reauth += 1;
                            crypto
                                .encrypt("{}")
                                .map_err(|e| ExportError::CryptoError(e.to_string()))?
                        }
                    }
                } else {
                    // 明文 Cookies JSON，直接加密
                    crypto
                        .encrypt(export_account.cookies_json.expose())
                        .map_err(|e| ExportError::CryptoError(e.to_string()))?
                };

                accounts_to_import.push(Self::import_row(export_account, cookies_json_encrypted));
            }
            if !crypto.still_current() {
                return Err(ExportError::ExistingKeyUnavailable);
            }
        }
        if !options.accounts_only {
            provider_manager
                .import_batch_counted(
                    data.providers,
                    overwrite,
                    &mut result.providers_imported,
                    &mut result.providers_skipped,
                )
                .map_err(|e| ExportError::ProviderError(e.to_string()))?;
        }
        if !accounts_to_import.is_empty() {
            account_manager
                .import_batch_counted(
                    accounts_to_import,
                    overwrite,
                    &mut result.accounts_imported,
                    &mut result.accounts_skipped,
                )
                .map_err(|e| ExportError::AccountError(e.to_string()))?;

            result.accounts_need_reauth = need_reauth;

            if need_reauth > 0 {
                result.add_warning(format!(
                    "{} 个账号的 Cookies 无法解密，需要重新输入。",
                    need_reauth
                ));
            }
        }

        Ok(result)
    }

    fn import_row(account: ExportAccount, cookies_json_encrypted: String) -> CheckinAccount {
        CheckinAccount {
            id: account.id,
            provider_id: account.provider_id,
            name: account.name,
            cookies_json_encrypted,
            api_user: account.api_user,
            enabled: account.enabled,
            created_at: account.created_at,
            updated_at: None,
            last_checkin_at: None,
            last_balance_check_at: None,
            extra_config: "{}".into(),
        }
    }
}
