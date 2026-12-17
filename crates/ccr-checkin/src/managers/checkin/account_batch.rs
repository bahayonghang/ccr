//! Check each reviewed target under its own write lock. One verified backup per deletion batch.
use super::*;
use crate::managers::checkin::{export_manager::safe_target, with_writer};
use ccr_db::database::checkin_compat::CompatibilityError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountChange {
    Enabled(bool),
    Delete,
}

/// An opaque comparison token. Legacy clients may replace credentials without changing updated_at.
#[derive(Clone, PartialEq, Eq)]
pub struct AccountVersion(Option<String>);

impl std::fmt::Debug for AccountVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountVersion").finish_non_exhaustive()
    }
}

impl AccountVersion {
    pub fn capture(account: &CheckinAccount, provider: Option<&CheckinProvider>) -> Self {
        Self(
            serde_json::to_vec(&(account, provider))
                .ok()
                .map(|bytes| ccr_core::core::guarded_write::content_version_token(&bytes)),
        )
    }
}

pub struct AccountBatch<'a> {
    manager: &'a AccountManager,
    action: AccountChange,
    backup: Option<String>,
}

impl AccountManager {
    pub fn reviewed_batch(&self, action: AccountChange) -> AccountBatch<'_> {
        AccountBatch {
            manager: self,
            action,
            backup: None,
        }
    }
}

impl AccountBatch<'_> {
    pub fn backup_file(&self) -> Option<&str> {
        self.backup.as_deref()
    }

    pub fn apply(&mut self, id: &str, version: &AccountVersion) -> Result<()> {
        with_writer(&self.manager.db, |tx| {
            let mut account =
                checkin_repo::get_account_by_id(tx, id)?.ok_or(AccountError::Changed)?;
            let provider = checkin_repo::get_provider_by_id(tx, &account.provider_id)?;
            if version.0.is_none()
                || &AccountVersion::capture(&account, provider.as_ref()) != version
            {
                return Err(AccountError::Changed);
            }
            match self.action {
                AccountChange::Enabled(enabled) => {
                    if account.enabled != enabled {
                        account.enabled = enabled;
                        account.updated_at = Some(Utc::now());
                        if !checkin_repo::update_account(tx, &account)? {
                            return Err(AccountError::Changed);
                        }
                    }
                    Ok(())
                }
                AccountChange::Delete => {
                    if self.backup.is_none() {
                        self.backup = Some(
                            backup_locked(tx, &self.manager.checkin_dir)
                                .map_err(CompatibilityError::BackupFailed)?,
                        );
                    }
                    AccountManager::delete_locked(tx, id)
                }
            }
        })
    }
}

fn backup_locked(
    tx: &rusqlite::Transaction<'_>,
    root: &Path,
) -> std::result::Result<String, DbError> {
    let path = tx
        .path()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| DbError::Io("Missing check-in database".into()))?;
    let backups = root.join("backups");
    safe_target(&backups)?;
    std::fs::create_dir_all(&backups)?;
    let name = format!("pre-delete-{}.db", uuid::Uuid::new_v4());
    // 在写锁内另开只读连接，包含已提交 WAL；验证通过后才能删除第一项。
    let reader =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    database::backup::create_verified_backup(&reader, &backups.join(&name))?;
    Ok(name)
}
