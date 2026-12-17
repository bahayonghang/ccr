//! Local history queries never acquire a writer, run migrations or load a key.
use super::*;
mod days;
use ccr_db::database::repositories::checkin_history::Attempt;
pub use ccr_db::database::repositories::checkin_history::{
    AttemptStatus, RECORDS_PER_PAGE, RecordProvider, RecordQuery, RecordTarget,
};
pub use days::*;

impl CheckinAccountRow {
    pub fn record_target(&self) -> Option<RecordTarget> {
        Some(RecordTarget {
            account: self.id.clone(),
            created: self.created,
            provider: self.provider_id.clone(),
            provider_created: self.provider_created?,
        })
    }
}

#[derive(Clone, Debug)]
pub struct HistoryRecord {
    recorded_at: chrono::DateTime<chrono::Utc>,
    pub target: Option<RecordTarget>,
    pub id: String,
    pub account_id: String,
    pub account: Option<String>,
    pub provider: Option<String>,
    pub status: AttemptStatus,
    pub at: String,
    pub reason: Option<String>,
    pub error_code: Option<String>,
    pub reward: Option<String>,
    pub before: Option<String>,
    pub after: Option<String>,
}

pub fn credential_error_code(code: Option<&str>) -> bool {
    matches!(
        code,
        Some(
            "cookie_expired"
                | "crypto_error"
                | "token_invalid"
                | "profile_denied"
                | "wallet_read_denied"
                | "wallet_write_denied"
        )
    )
}

impl HistoryRecord {
    pub fn matches_identity(&self, row: &CheckinAccountRow) -> bool {
        self.target.is_some()
            && self.target == row.record_target()
            && row
                .version
                .identity
                .matches_historical_attempt(&self.id, self.recorded_at)
    }

    pub fn needs_credentials(&self) -> bool {
        self.target.is_some()
            && self.status == AttemptStatus::Failed
            && credential_error_code(self.error_code.as_deref())
    }

    fn from_record(row: Attempt) -> Self {
        Self {
            recorded_at: row.at,
            target: row.target,
            id: row.id,
            account_id: row.account_id,
            account: row.account,
            provider: row.provider,
            status: row.status,
            at: row
                .at
                .with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S %:z")
                .to_string(),
            reason: row.reason,
            error_code: row.error_code,
            reward: row.reward,
            before: row.before.and_then(finite_number),
            after: row.after.and_then(finite_number),
        }
    }
}

#[derive(Clone, Debug)]
pub struct RecordPage {
    pub rows: Vec<HistoryRecord>,
    pub filter_changed: bool,
    pub total: usize,
    pub has_records: bool,
    pub page: usize,
    pub enabled: usize,
    pub checked: usize,
    pub failed: usize,
    pub unknown: usize,
    pub skipped: usize,
}

impl Services {
    fn read_checkin_history<T>(
        &self,
        read: impl FnOnce(&rusqlite::Connection) -> rusqlite::Result<T>,
    ) -> Result<Option<T>, CheckinError> {
        let Some(path) = database_path(&self.source)? else {
            return Ok(None);
        };
        let mut conn = open_reader(&path)?;
        let tx = conn.transaction().map_err(|_| CheckinError::Storage)?;
        let result = read(&tx).map_err(|_| CheckinError::Storage)?;
        tx.commit().map_err(|_| CheckinError::Storage)?;
        Ok(Some(result))
    }

    pub fn checkin_records(&self, query: &RecordQuery) -> Result<Option<RecordPage>, CheckinError> {
        self.read_checkin_history(|conn| {
            let page = ccr_checkin::record_manager::history_page(conn, query)?;
            Ok(RecordPage {
                filter_changed: page.filter_changed,
                rows: page
                    .rows
                    .into_iter()
                    .map(HistoryRecord::from_record)
                    .collect(),
                total: page.total,
                has_records: page.has_records,
                page: page.page,
                enabled: page.today.enabled,
                checked: page.today.checked,
                failed: page.today.failed,
                unknown: page.today.unknown,
                skipped: page.today.skipped,
            })
        })
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum HistoryQuery {
    Records(RecordQuery),
    Account {
        target: RecordTarget,
        through: chrono::DateTime<chrono::Utc>,
        month: chrono::NaiveDate,
        trend_days: u32,
    },
}
#[derive(Clone)]
pub enum HistoryResult {
    Records(Option<RecordPage>),
    Account(Option<AccountHistory>),
}
impl Services {
    pub fn checkin_history_request(
        &self,
        key: RequestKey,
        query: HistoryQuery,
    ) -> Result<TaskSubscription<HistoryResult, CheckinError>, AdmissionError> {
        let local = EnvironmentPolicy::Independent
            .admit(&key.environment)
            .is_ok();
        let services = self.clone();
        self.executor.read(key, move |_, _| {
            if !local {
                return Err(CheckinError::Unsupported);
            }
            match query {
                HistoryQuery::Records(q) => {
                    services.checkin_records(&q).map(HistoryResult::Records)
                }
                HistoryQuery::Account {
                    target,
                    through,
                    month,
                    trend_days,
                } => services
                    .checkin_account_history_at(
                        &target,
                        month,
                        trend_days,
                        through.with_timezone(&chrono::Local),
                    )
                    .map(HistoryResult::Account),
            }
        })
    }
}
