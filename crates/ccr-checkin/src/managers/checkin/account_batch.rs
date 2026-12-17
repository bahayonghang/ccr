//! Check each reviewed target under its own write lock. One verified backup per deletion batch.
use super::*;
use crate::managers::checkin::{export_manager::safe_target, with_writer};
use ccr_core::core::guarded_write::content_version_token;
use ccr_db::database::checkin_compat::CompatibilityError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountChange {
    Enabled(bool),
    Delete,
}

/// An opaque comparison token. Legacy clients may replace credentials without changing updated_at.
#[derive(Clone, PartialEq, Eq)]
pub struct AccountVersion {
    pub uses_token: bool,
    stored: Option<String>,
    name: String,
    profile: Option<String>,
    pub identity: AccountIdentity,
}

/// Stable across new history and balance samples, but bound to the admitted user and site.
#[derive(Clone, PartialEq, Eq)]
pub struct AccountIdentity(Option<String>);

impl std::fmt::Debug for AccountIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountIdentity").finish_non_exhaustive()
    }
}

impl AccountIdentity {
    pub(crate) fn balance_binding(&self) -> Option<String> {
        self.0
            .as_ref()
            .map(|token| content_version_token(format!("balance-v1:{token}").as_bytes()))
    }

    // 仅 Cookie 登录时，把预查所得用户绑定到本次随机数；不保存站点用户明文。
    pub(crate) fn bind_user(&self, nonce: &str, user: &str) -> Option<String> {
        let bytes = serde_json::to_vec(&("site-user-v1", nonce, self.0.as_ref()?, user)).ok()?;
        Some(format!("{nonce}~{}", content_version_token(&bytes)))
    }

    pub(crate) fn owns_user(&self, attempt_id: &str, user: Option<&str>) -> bool {
        let Some((nonce, _)) = attempt_id.split_once('.') else {
            return false;
        };
        let Some((base, _)) = nonce.split_once('~') else {
            return false;
        };
        user.and_then(|user| self.bind_user(base, user)).as_deref() == Some(nonce)
    }

    pub(crate) fn matches_bound_user(&self, id: &str, user: Option<&str>) -> bool {
        !id.split_once('.')
            .is_some_and(|(nonce, _)| nonce.contains('~'))
            || self.owns_user(id, user)
    }

    // 使用随机记录 ID 和原始时间为本次执行生成独立摘要，避免暴露可跨记录关联的身份指纹。
    fn attempt_id(&self, nonce: &str, at: chrono::DateTime<Utc>) -> Option<String> {
        let bytes = serde_json::to_vec(&("checkin-v1", nonce, at, self.0.as_ref()?)).ok()?;
        Some(format!("{nonce}.{}", content_version_token(&bytes)))
    }

    pub(crate) fn owns_attempt(&self, id: &str, at: chrono::DateTime<Utc>) -> bool {
        id.split_once('.')
            .is_some_and(|(nonce, _)| self.attempt_id(nonce, at).as_deref() == Some(id))
    }

    /// Check the attempt digest when present. Legacy IDs still require a matching snapshot.
    pub fn matches_historical_attempt(&self, id: &str, at: chrono::DateTime<Utc>) -> bool {
        !id.contains('.') || self.owns_attempt(id, at)
    }

    pub fn capture(account: &CheckinAccount, provider: Option<&CheckinProvider>) -> Self {
        Self(
            serde_json::to_vec(&(
                &account.id,
                &account.provider_id,
                account.created_at,
                account.enabled,
                &account.cookies_json_encrypted,
                &account.api_user,
                provider,
            ))
            .ok()
            .map(|v| content_version_token(&v)),
        )
    }

    pub fn matches(&self, account: &CheckinAccount, provider: &CheckinProvider) -> bool {
        self.0.is_some() && *self == Self::capture(account, Some(provider))
    }

    pub(crate) fn checked(
        &self,
        conn: &rusqlite::Connection,
        id: &str,
    ) -> rusqlite::Result<CheckinAccount> {
        let account = checkin_repo::get_account_by_id(conn, id)?
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        let provider = checkin_repo::get_provider_by_id(conn, &account.provider_id)?
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        if !self.matches(&account, &provider) {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        Ok(account)
    }
}

impl std::fmt::Debug for AccountVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountVersion").finish_non_exhaustive()
    }
}

impl AccountVersion {
    pub fn capture(account: &CheckinAccount, provider: Option<&CheckinProvider>) -> Self {
        Self {
            uses_token: crate::access::uses_token(account),
            stored: serde_json::to_vec(&(account, provider))
                .ok()
                .map(|v| content_version_token(&v)),
            name: content_version_token(account.name.as_bytes()),
            profile: crate::AccountProfile::version(&account.extra_config),
            identity: AccountIdentity::capture(account, provider),
        }
    }

    pub fn matches_name(&self, name: &str) -> bool {
        self.name == content_version_token(name.as_bytes())
    }

    pub(crate) fn matches_profile(&self, extra: &str) -> bool {
        self.profile.is_some() && self.profile == crate::AccountProfile::version(extra)
    }
}

pub struct AccountBatch<'a> {
    manager: &'a AccountManager,
    action: AccountChange,
    backup: Option<(String, rusqlite::Connection)>,
}

impl AccountManager {
    /// Record a failed scheduled follow-up only for the admitted account and its own receipt.
    pub fn record_refresh_failure(
        &self,
        identity: &AccountIdentity,
        attempt: &crate::services::checkin_service::BalanceIdentity,
    ) -> Result<()> {
        let record = attempt.completion.as_ref().ok_or(AccountError::Changed)?;
        with_writer(&self.db, |tx| {
            identity.checked(tx, &record.account_id)?;
            checkin_repo::schedule::mark_refresh_failed(tx, record)?;
            identity.checked(tx, &record.account_id)?;
            Ok(())
        })
    }

    pub(crate) fn admitted_account(
        &self,
        id: &str,
        identity: &AccountIdentity,
    ) -> Result<CheckinAccount> {
        Ok(self.db.with_connection(|conn| {
            let tx = conn.unchecked_transaction()?;
            identity.checked(&tx, id)
        })?)
    }

    pub(crate) fn begin_submission(
        &self,
        identity: &AccountIdentity,
        site_user: Option<&str>,
        pending: &mut crate::CheckinRecord,
        start: chrono::DateTime<Utc>,
        current_in_day: impl FnOnce(&rusqlite::Connection) -> Option<chrono::DateTime<Utc>>,
    ) -> Result<()> {
        with_writer(&self.db, |tx| {
            let account = identity.checked(tx, &pending.account_id)?;
            verified_key(&self.checkin_dir, std::slice::from_ref(&account))?;
            let now = current_in_day(tx).ok_or(AccountError::Changed)?;
            if crate::record_manager::submission_gate(tx, &account.id, start, now)?
                != crate::record_manager::SubmissionGate::Ready
            {
                return Err(AccountError::Changed);
            }
            pending.checked_in_at = now;
            if let Some(user) = site_user {
                pending.id = identity
                    .bind_user(&pending.id, user)
                    .ok_or(AccountError::Changed)?;
            }
            pending.id = identity
                .attempt_id(&pending.id, now)
                .ok_or(AccountError::Changed)?;
            checkin_repo::insert_record(tx, pending)?;
            checkin_repo::verify_submission(tx, pending)?;
            identity.checked(tx, &pending.account_id)?;
            Ok(())
        })
    }

    pub(crate) fn save_attempt(
        &self,
        identity: &AccountIdentity,
        record: &mut crate::CheckinRecord,
        start: chrono::DateTime<chrono::Utc>,
        resolving: bool,
    ) -> Result<()> {
        with_writer(&self.db, |tx| {
            let mut current = identity.checked(tx, &record.account_id)?;
            if resolving {
                if !identity.owns_attempt(&record.id, record.checked_in_at)
                    || !checkin_repo::resolve_attempt(tx, record)?
                {
                    return Err(AccountError::Changed);
                }
            } else {
                if record.status != crate::CheckinStatus::Skipped
                    && crate::record_manager::submission_gate(
                        tx,
                        &record.account_id,
                        start,
                        record.checked_in_at,
                    )? != crate::record_manager::SubmissionGate::Ready
                {
                    return Err(AccountError::Changed);
                }
                // 只读预查得到的已签到、失败或跳过同样需要绑定原身份。
                record.id = identity
                    .attempt_id(&record.id, record.checked_in_at)
                    .ok_or(AccountError::Changed)?;
                checkin_repo::insert_record(tx, record)?;
            }
            if matches!(
                record.status,
                crate::CheckinStatus::Success | crate::CheckinStatus::AlreadyCheckedIn
            ) {
                current.last_checkin_at = Some(record.checked_in_at);
                current.updated_at = Some(chrono::Utc::now());
                if !checkin_repo::update_account(tx, &current)? {
                    return Err(AccountError::Changed);
                }
            }
            Ok(())
        })
    }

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
        self.backup.as_ref().map(|(name, _)| name.as_str())
    }

    pub fn apply(&mut self, id: &str, version: &AccountVersion) -> Result<()> {
        with_writer(&self.manager.db, |tx| {
            let mut account =
                checkin_repo::get_account_by_id(tx, id)?.ok_or(AccountError::Changed)?;
            let provider = checkin_repo::get_provider_by_id(tx, &account.provider_id)?;
            if version.stored.is_none()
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
                    if let Some((_, backup)) = &self.backup {
                        // 逐项提交之间可能有其他客户端添加跳过记录或写入余额。
                        if !checkin_repo::matches_delete_backup(tx, backup, id)? {
                            return Err(AccountError::Changed);
                        }
                    } else {
                        self.backup = Some(
                            backup_locked(tx, &self.manager.checkin_dir, "delete")
                                .map_err(CompatibilityError::BackupFailed)?,
                        );
                    }
                    AccountManager::delete_locked(tx, id)
                }
            }
        })
    }
}

pub(super) fn backup_locked(
    tx: &rusqlite::Transaction<'_>,
    root: &Path,
    reason: &str,
) -> std::result::Result<(String, rusqlite::Connection), DbError> {
    let path = tx
        .path()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| DbError::Io("Missing check-in database".into()))?;
    let backups = root.join("backups");
    safe_target(&backups)?;
    std::fs::create_dir_all(&backups)?;
    let name = format!("pre-{reason}-{}.db", uuid::Uuid::new_v4());
    // 在写锁内另开只读连接，包含已提交 WAL；验证通过后才能删除第一项。
    let reader =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let file = backups.join(&name);
    database::backup::create_verified_backup(&reader, &file)?;
    let snapshot =
        rusqlite::Connection::open_with_flags(file, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    Ok((name, snapshot))
}
