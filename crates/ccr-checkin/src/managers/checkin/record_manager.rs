// 签到记录管理器
// 负责签到记录的存储和历史记录管理
// 使用 SQLite 统一存储（替代 JSON 文件）

use crate::account_manager::AccountIdentity;
use crate::core::error::DbError;
use crate::models::checkin::{
    CheckinRecord, CheckinRecordInfo, CheckinRecordsResponse, CheckinStatus,
};
use ccr_db::database::{
    self,
    repositories::{checkin_history::AttemptStatus, checkin_repo},
};
use chrono::Utc;

/// Keep unknown provider outcomes out of the failed and retryable buckets.
pub fn history_page(
    conn: &rusqlite::Connection,
    query: &database::repositories::checkin_history::RecordQuery,
) -> rusqlite::Result<database::repositories::checkin_history::Attempts> {
    let stats = TodayStats::read(conn, chrono::Local::now())?;
    let mut page = database::repositories::checkin_history::read_page(
        conn,
        query,
        database::repositories::checkin_history::DayCounts {
            enabled: stats.total,
            checked: stats.checked_in,
            failed: stats.failed,
            unknown: stats.pending_confirmation,
            skipped: stats.skipped,
        },
        crate::services::checkin_service::redact_provider_feedback,
    )?;
    // 旧版会把余额差推断写进 reward。只修改本次读取的投影，保留原始流水。
    for row in &mut page.rows {
        row.reward = row.reward.take().filter(|reward| {
            row.status == AttemptStatus::Success
                && !reward.trim().is_empty()
                && !reward.contains("余额差推断")
        });
    }
    Ok(page)
}

#[derive(Debug, thiserror::Error)]
#[allow(dead_code)]
pub enum RecordError {
    #[error("Record not found: {0}")]
    NotFound(String),
    #[error("Database error: {0}")]
    Database(#[from] DbError),
}

pub type Result<T> = std::result::Result<T, RecordError>;

#[derive(PartialEq, Eq)]
pub(crate) enum SubmissionGate {
    Ready,
    Completed,
    Pending {
        id: String,
        at: chrono::DateTime<Utc>,
    },
}

pub(crate) fn submission_gate(
    conn: &rusqlite::Connection,
    account: &str,
    start: chrono::DateTime<Utc>,
    now: chrono::DateTime<Utc>,
) -> rusqlite::Result<SubmissionGate> {
    let mut gate = SubmissionGate::Ready;
    for attempt in checkin_repo::account_attempts(conn, account, start, now)? {
        if matches!(
            attempt.status,
            CheckinStatus::Success | CheckinStatus::AlreadyCheckedIn
        ) {
            return Ok(SubmissionGate::Completed);
        }
        if gate == SubmissionGate::Ready
            && AccountDay::classify(attempt.status, attempt.error_code.as_deref())
                == AccountDay::PendingConfirmation
        {
            gate = SubmissionGate::Pending {
                id: attempt.id,
                at: attempt.checked_in_at,
            };
        }
    }
    Ok(gate)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum AccountDay {
    Unknown,
    NoRecord,
    Completed,
    Failed,
    PendingConfirmation,
    Temporary,
    Verification,
    Unsupported,
    Credentials,
    Skipped,
    Disabled,
}

/// An opaque reference to one actionable receipt, never a whole batch.
#[derive(Clone, PartialEq, Eq)]
pub struct Recovery {
    account: String,
    record: String,
    at: chrono::DateTime<Utc>,
    day: AccountDay,
    repaired: Option<Box<(AccountIdentity, AccountIdentity)>>,
    reviewed_user: Option<String>,
}

impl std::fmt::Debug for Recovery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Recovery")
            .field("day", &self.day)
            .finish_non_exhaustive()
    }
}

impl Recovery {
    pub(crate) fn capture(
        account: &str,
        record: &str,
        at: chrono::DateTime<Utc>,
        day: AccountDay,
    ) -> Option<Self> {
        matches!(
            day,
            AccountDay::Temporary
                | AccountDay::Credentials
                | AccountDay::Verification
                | AccountDay::PendingConfirmation
        )
        .then(|| Self {
            account: account.to_owned(),
            record: record.to_owned(),
            at,
            day,
            repaired: None,
            reviewed_user: None,
        })
    }

    pub fn matches_record(&self, id: &str) -> bool {
        self.record == id
    }

    /// Whether saving credentials makes the original repair link unavailable.
    pub fn replaces_repair_link(&self) -> bool {
        self.repaired
            .as_ref()
            .is_some_and(|pair| !self.original(&pair.1))
    }

    pub fn day(&self) -> AccountDay {
        self.day
    }

    fn original(&self, identity: &AccountIdentity) -> bool {
        // 旧流水没有身份摘要，仍须匹配原先选中的账户版本、流水与业务日。
        identity.matches_historical_attempt(&self.record, self.at)
    }

    /// Bind a credential failure to the exact replacement saved by its editor.
    pub fn after_repair(&self, before: &AccountIdentity, after: AccountIdentity) -> Option<Self> {
        if self.day != AccountDay::Credentials || before == &after || !self.original(before) {
            return None;
        }
        Some(Self {
            repaired: Some(Box::new((before.clone(), after))),
            ..self.clone()
        })
    }

    /// Check the target snapshot, including a reviewed credential replacement if needed.
    pub fn permits(&self, identity: &AccountIdentity) -> bool {
        if self.day == AccountDay::Credentials {
            self.repaired
                .as_ref()
                .is_some_and(|pair| &pair.1 == identity)
        } else {
            self.original(identity)
        }
    }

    pub(crate) fn review_cookie_user(&mut self, identity: &AccountIdentity, user: &str) -> bool {
        if self.day != AccountDay::Verification
            || !self.original(identity)
            || !identity.matches_bound_user(&self.record, Some(user))
        {
            return false;
        }
        // 首次预查就遇到挑战时，复查是首次能确认用户的时刻。只留本次流水专用的摘要。
        let Some(binding) = identity.bind_user(&self.record, user) else {
            return false;
        };
        if let Some(previous) = &self.reviewed_user {
            return *previous == binding;
        }
        self.reviewed_user = Some(binding);
        true
    }

    pub(crate) fn permits_cookie_probe(
        &self,
        identity: &AccountIdentity,
        user: Option<&str>,
    ) -> bool {
        let original = self.repaired.as_ref().map_or(identity, |pair| &pair.0);
        if !original.matches_bound_user(&self.record, user) {
            return false;
        }
        match self.day {
            AccountDay::Verification => {
                self.reviewed_user.is_some()
                    && user.and_then(|u| identity.bind_user(&self.record, u)) == self.reviewed_user
            }
            AccountDay::Credentials => user.is_some(),
            _ => true,
        }
    }

    /// Compare the selected receipt with the latest one, independent of editing.
    pub fn same_attempt(&self, other: &Self) -> bool {
        self.account == other.account
            && self.record == other.record
            && self.at == other.at
            && self.day == other.day
    }

    pub(crate) fn current(
        &self,
        conn: &rusqlite::Connection,
        account: &str,
        start: chrono::DateTime<Utc>,
        now: chrono::DateTime<Utc>,
    ) -> rusqlite::Result<bool> {
        if account != self.account || self.at < start {
            return Ok(false);
        }
        let rows = checkin_repo::account_attempts(conn, account, start, now)?;
        // 与总览相同：完成、待确认优先，其他取最后一次，精确到同一条尝试。
        let latest = rows
            .iter()
            .rev()
            .max_by_key(|r| checkin_repo::attempt_status(r).day_priority());
        Ok(latest.is_some_and(|r| {
            r.id == self.record
                && r.checked_in_at == self.at
                && AccountDay::classify(r.status, r.error_code.as_deref()) == self.day
        }))
    }
}

impl AccountDay {
    pub(crate) fn from_attempt(status: AttemptStatus, code: Option<&str>) -> Self {
        match status {
            AttemptStatus::Success | AttemptStatus::AlreadyCheckedIn => Self::Completed,
            AttemptStatus::Skipped => Self::Skipped,
            AttemptStatus::Failed => Self::classify(CheckinStatus::Failed, code),
            AttemptStatus::Unconfirmed => Self::PendingConfirmation,
        }
    }

    /// Project a check-in receipt or a historical row through the same status mapping.
    pub fn classify(status: CheckinStatus, code: Option<&str>) -> Self {
        match status {
            CheckinStatus::Success | CheckinStatus::AlreadyCheckedIn => Self::Completed,
            CheckinStatus::Skipped => match code {
                Some("account_disabled" | "provider_disabled") => Self::Disabled,
                Some("provider_unsupported") => Self::Unsupported,
                _ => Self::Skipped,
            },
            CheckinStatus::Failed => match code {
                Some("result_unknown" | "unknown" | "unconfirmed") => Self::PendingConfirmation,
                Some("cookie_expired" | "token_invalid") => Self::Credentials,
                Some("temporary") => Self::Temporary,
                Some("waf_blocked" | "cf_blocked") => Self::Verification,
                _ => Self::Failed,
            },
        }
    }
}

/// Start of the business day. The default follows the local calendar, including DST.
pub fn day_start<T: chrono::TimeZone>(
    now: &chrono::DateTime<T>,
    reset_utc: Option<chrono::NaiveTime>,
) -> rusqlite::Result<chrono::DateTime<Utc>> {
    if let Some(reset) = reset_utc {
        let utc = now.with_timezone(&Utc);
        let date = if utc.time() < reset {
            utc.date_naive()
                .pred_opt()
                .ok_or(rusqlite::Error::InvalidQuery)?
        } else {
            utc.date_naive()
        };
        return Ok(date.and_time(reset).and_utc());
    }
    let midnight = now.date_naive().and_time(chrono::NaiveTime::MIN);
    now.timezone()
        .from_local_datetime(&midnight)
        .earliest()
        .map(|start| start.with_timezone(&Utc))
        .ok_or(rusqlite::Error::InvalidQuery)
}

/// A completed day stays complete even when followed by a failed attempt.
pub fn account_day_statuses<T: chrono::TimeZone>(
    conn: &rusqlite::Connection,
    now: chrono::DateTime<T>,
) -> rusqlite::Result<std::collections::HashMap<String, AccountDay>> {
    statuses_in(conn, day_start(&now, None)?, now.with_timezone(&Utc))
}

pub(crate) fn statuses_in(
    conn: &rusqlite::Connection,
    start: chrono::DateTime<Utc>,
    now: chrono::DateTime<Utc>,
) -> rusqlite::Result<std::collections::HashMap<String, AccountDay>> {
    let attempts = checkin_repo::attempt_states(conn, start, now)?;
    let mut today = std::collections::HashMap::new();
    for attempt in attempts {
        let day = AccountDay::from_attempt(attempt.status, attempt.error_code.as_deref());
        today.insert(attempt.account, day);
    }
    Ok(today)
}

impl TodayStats {
    /// Summarize the current eligible set without opening another database connection.
    pub fn read(
        conn: &rusqlite::Connection,
        now: chrono::DateTime<chrono::Local>,
    ) -> rusqlite::Result<Self> {
        Self::read_for_site(conn, now, None)
    }

    pub(crate) fn read_for_site(
        conn: &rusqlite::Connection,
        now: chrono::DateTime<chrono::Local>,
        reset: Option<&(String, chrono::NaiveTime)>,
    ) -> rusqlite::Result<Self> {
        let providers = checkin_repo::get_all_providers(conn)?;
        let eligible: std::collections::HashSet<_> = providers
            .iter()
            .filter(|p| {
                p.enabled
                    && crate::protocol::ProviderCapabilities::inspect(p)
                        .checkin
                        .available()
            })
            .map(|p| &p.id)
            .collect();
        let accounts = checkin_repo::get_enabled_accounts(conn)?;
        let mut states = account_day_statuses(conn, now)?;
        if let Some((provider, time)) = reset {
            let start = day_start(&now, Some(*time))?;
            let custom = statuses_in(conn, start, now.to_utc())?;
            for a in accounts.iter().filter(|a| &a.provider_id == provider) {
                states.insert(
                    a.id.clone(),
                    custom.get(&a.id).copied().unwrap_or(AccountDay::NoRecord),
                );
            }
        }
        Ok(Self::from_days(
            accounts
                .iter()
                .filter(|a| eligible.contains(&a.provider_id))
                .map(|a| states.get(&a.id).copied().unwrap_or(AccountDay::NoRecord)),
        ))
    }

    pub(crate) fn from_states(
        ids: &[String],
        states: &std::collections::HashMap<String, AccountDay>,
    ) -> Self {
        Self::from_days(
            ids.iter()
                .map(|id| states.get(id).copied().unwrap_or(AccountDay::NoRecord)),
        )
    }

    /// Count each eligible account once, separating uncertain submissions from failures.
    pub fn from_days(days: impl IntoIterator<Item = AccountDay>) -> Self {
        let mut stats = Self {
            total: 0,
            checked_in: 0,
            failed: 0,
            not_checked_in: 0,
            skipped: 0,
            pending_confirmation: 0,
        };
        for day in days {
            match day {
                AccountDay::Disabled | AccountDay::Unsupported => continue,
                AccountDay::Completed => stats.checked_in += 1,
                AccountDay::Failed
                | AccountDay::Credentials
                | AccountDay::Temporary
                | AccountDay::Verification => stats.failed += 1,
                AccountDay::PendingConfirmation => stats.pending_confirmation += 1,
                AccountDay::Skipped => stats.skipped += 1,
                _ => stats.not_checked_in += 1,
            }
            stats.total += 1;
        }
        stats
    }
}

/// 签到记录管理器
/// 使用 SQLite 统一存储
pub struct RecordManager {
    db: database::DbAccess,
}

impl RecordManager {
    /// 创建新的签到记录管理器
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self::with_db(database::DbAccess::Global)
    }

    /// Use the same explicit database as the caller.
    pub fn with_db(db: database::DbAccess) -> Self {
        Self { db }
    }

    /// 添加签到记录
    pub fn add(&self, record: CheckinRecord) -> Result<CheckinRecord> {
        self.db
            .with_connection(|conn| checkin_repo::insert_record(conn, &record))?;
        tracing::debug!("Added checkin record for account: {}", record.account_id);
        Ok(record)
    }

    /// 获取所有签到记录（原始数据）
    #[allow(dead_code)]
    pub fn get_all_raw(&self) -> Result<Vec<CheckinRecord>> {
        let records = self
            .db
            .with_connection(|conn| checkin_repo::get_all_records(conn, 1000))?;
        Ok(records)
    }

    /// 获取分页签到记录（SQL 级分页）
    /// 返回 (records, total_count)
    #[allow(dead_code)]
    pub fn get_paginated(
        &self,
        status: Option<&str>,
        account_id: Option<&str>,
        page: usize,
        page_size: usize,
    ) -> Result<(Vec<CheckinRecord>, usize)> {
        let (records, total) = self.db.with_connection(|conn| {
            checkin_repo::get_records_paginated(conn, status, account_id, page, page_size)
        })?;
        Ok((records, total))
    }

    /// Read a display page and its total from one snapshot, omitting unsafe IDs.
    pub fn get_paginated_advanced(
        &self,
        status: Option<&str>,
        account_id: Option<&str>,
        provider_id: Option<&str>,
        keyword: Option<&str>,
        page: usize,
        page_size: usize,
    ) -> Result<(Vec<CheckinRecord>, usize)> {
        let (records, total) = self.db.with_connection(|conn| {
            let tx = conn.unchecked_transaction()?;
            checkin_repo::get_records_page(
                &tx,
                status,
                account_id,
                provider_id,
                keyword,
                (page, page_size),
                Some(|id| !crate::access::contains_token(id)),
            )
        })?;
        Ok((records, total))
    }

    /// 获取全部签到记录（高级 SQL 过滤，无分页）
    pub fn get_filtered_advanced(
        &self,
        status: Option<&str>,
        account_id: Option<&str>,
        provider_id: Option<&str>,
        keyword: Option<&str>,
    ) -> Result<Vec<CheckinRecord>> {
        let records = self.db.with_connection(|conn| {
            checkin_repo::get_records_filtered_advanced(
                conn,
                status,
                account_id,
                provider_id,
                keyword,
            )
        })?;
        Ok(records)
    }

    /// 获取账号今日签到记录
    #[allow(dead_code)]
    pub fn get_today_record(&self, account_id: &str) -> Result<Option<CheckinRecord>> {
        let records = self
            .db
            .with_connection(|conn| checkin_repo::get_today_records(conn, account_id))?;
        Ok(records.into_iter().next())
    }

    /// 检查账号今日是否已成功签到
    pub fn has_checked_in_today(&self, account_id: &str) -> Result<bool> {
        let records = self
            .db
            .with_connection(|conn| checkin_repo::get_today_records(conn, account_id))?;

        Ok(records.iter().any(|r| {
            r.status == CheckinStatus::Success || r.status == CheckinStatus::AlreadyCheckedIn
        }))
    }

    /// 获取账号的签到记录
    #[allow(dead_code)]
    pub fn get_by_account(
        &self,
        account_id: &str,
        limit: Option<usize>,
    ) -> Result<CheckinRecordsResponse> {
        let limit = limit.unwrap_or(100);
        let records = self.db.with_connection(|conn| {
            checkin_repo::get_records_by_account(conn, account_id, limit)
        })?;

        let total = records.len();
        let record_infos: Vec<CheckinRecordInfo> = records.into_iter().map(|r| r.into()).collect();

        Ok(CheckinRecordsResponse {
            records: record_infos,
            total,
        })
    }

    /// 获取所有签到记录
    #[allow(dead_code)]
    pub fn get_all(&self, limit: Option<usize>) -> Result<CheckinRecordsResponse> {
        let limit = limit.unwrap_or(100);
        let records = self
            .db
            .with_connection(|conn| checkin_repo::get_all_records(conn, limit))?;

        let total = records.len();
        let record_infos: Vec<CheckinRecordInfo> = records.into_iter().map(|r| r.into()).collect();

        Ok(CheckinRecordsResponse {
            records: record_infos,
            total,
        })
    }

    /// 获取今日签到统计
    pub fn get_today_stats(&self, account_ids: &[String]) -> Result<TodayStats> {
        let states = self
            .db
            .with_connection(|conn| account_day_statuses(conn, chrono::Local::now()))?;
        Ok(TodayStats::from_states(account_ids, &states))
    }
    /// 删除账号的所有签到记录
    pub fn delete_by_account(&self, account_id: &str) -> Result<usize> {
        let deleted = self
            .db
            .with_connection(|conn| checkin_repo::delete_records_by_account(conn, account_id))?;

        if deleted > 0 {
            tracing::info!(
                "Deleted {} checkin records for account: {}",
                deleted,
                account_id
            );
        }

        Ok(deleted)
    }

    /// 手动触发数据清理（90 天前的记录）
    #[allow(dead_code)]
    pub fn cleanup_old_data(&self) -> Result<usize> {
        use chrono::Duration;

        let cutoff = Utc::now() - Duration::days(90);
        let cutoff_str = cutoff.to_rfc3339();

        let deleted = self.db.with_connection(|conn| {
            conn.execute(
                "DELETE FROM checkin_records WHERE checked_in_at < ?1",
                rusqlite::params![cutoff_str],
            )
        })?;

        if deleted > 0 {
            tracing::info!("Manual cleanup: removed {} old checkin records", deleted);
        }

        Ok(deleted)
    }
}

/// 今日签到统计
#[derive(Debug, Clone)]
pub struct TodayStats {
    pub skipped: usize,
    pub pending_confirmation: usize,
    /// 总账号数
    pub total: usize,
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
        conn.execute("DELETE FROM checkin_records", []).unwrap();
        f(&conn)
    }

    #[test]
    fn account_states_use_local_midnight_and_keep_completion() {
        with_test_db(|conn| {
            let now = chrono::DateTime::parse_from_rfc3339("2026-04-03T01:00:00+08:00").unwrap();
            for (id, minutes, success) in [
                ("a", 60, true),
                ("a", 10, false),
                ("b", 61, true),
                ("c", -1, true),
                ("d", 5, false),
            ] {
                let mut record = if success {
                    CheckinRecord::success(id.into(), None, None)
                } else {
                    CheckinRecord::failed(id.into(), String::new(), Some("cookie_expired".into()))
                };
                record.checked_in_at = now.with_timezone(&Utc) - chrono::Duration::minutes(minutes);
                checkin_repo::insert_record(conn, &record).unwrap();
            }
            let statuses = account_day_statuses(conn, now).unwrap();
            assert_eq!(statuses.len(), 2);
            assert_eq!(statuses["a"], AccountDay::Completed);
            assert_eq!(statuses["d"], AccountDay::Credentials);
        });
    }

    #[test]
    fn test_add_and_get_today_record() {
        with_test_db(|conn| {
            let record = CheckinRecord::success(
                "account-1".to_string(),
                Some("签到成功".to_string()),
                Some("+10 积分".to_string()),
            );

            checkin_repo::insert_record(conn, &record).unwrap();

            let records = checkin_repo::get_today_records(conn, "account-1").unwrap();
            assert!(!records.is_empty());
            assert_eq!(records[0].status, CheckinStatus::Success);
        });
    }

    #[test]
    fn test_get_by_account() {
        with_test_db(|conn| {
            let r1 = CheckinRecord::success("account-1".to_string(), None, None);
            let r2 = CheckinRecord::failed("account-1".to_string(), "Error".to_string(), None);
            let r3 = CheckinRecord::success("account-2".to_string(), None, None);

            checkin_repo::insert_record(conn, &r1).unwrap();
            checkin_repo::insert_record(conn, &r2).unwrap();
            checkin_repo::insert_record(conn, &r3).unwrap();

            let records = checkin_repo::get_records_by_account(conn, "account-1", 100).unwrap();
            assert_eq!(records.len(), 2);
        });
    }

    #[test]
    fn test_get_all_with_limit() {
        with_test_db(|conn| {
            for i in 0..10 {
                let r = CheckinRecord::success(format!("account-{}", i), None, None);
                checkin_repo::insert_record(conn, &r).unwrap();
            }

            let records = checkin_repo::get_all_records(conn, 5).unwrap();
            assert_eq!(records.len(), 5);
        });
    }

    #[test]
    fn test_delete_by_account() {
        with_test_db(|conn| {
            let r1 = CheckinRecord::success("account-1".to_string(), None, None);
            let r2 = CheckinRecord::success("account-2".to_string(), None, None);

            checkin_repo::insert_record(conn, &r1).unwrap();
            checkin_repo::insert_record(conn, &r2).unwrap();

            let deleted = checkin_repo::delete_records_by_account(conn, "account-1").unwrap();
            assert_eq!(deleted, 1);

            let records = checkin_repo::get_all_records(conn, 100).unwrap();
            assert_eq!(records.len(), 1);
            assert_eq!(records[0].account_id, "account-2");
        });
    }
}
