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

const RECORDS_CSV_HEADER: &str =
    "checked_in_at,account,provider,status,reward,balance_before,balance_after,error_code,reason";

fn csv_status_label(status: AttemptStatus) -> &'static str {
    match status {
        AttemptStatus::Success => "success",
        AttemptStatus::AlreadyCheckedIn => "already_checked_in",
        AttemptStatus::Skipped => "skipped",
        AttemptStatus::Failed => "failed",
        AttemptStatus::Unconfirmed => "unconfirmed",
    }
}

fn csv_cell(raw: &str, numeric: bool) -> String {
    // 仅当数值列确实为有限数字时免前缀；否则对前导空格后的公式符号同样中和，防表格公式注入。
    let is_safe_number = numeric && raw.trim().parse::<f64>().is_ok_and(f64::is_finite);
    let leading = raw.trim_start_matches(' ');
    let neutralized = if !is_safe_number
        && (raw.starts_with(['=', '+', '-', '@', '\t', '\r'])
            || leading.starts_with(['=', '+', '-', '@', '\t', '\r']))
    {
        format!("'{raw}")
    } else {
        raw.to_owned()
    };
    if neutralized.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", neutralized.replace('"', "\"\""))
    } else {
        neutralized
    }
}

fn redact_csv_field(raw: &str) -> String {
    ccr_checkin::access::display_label(&redact_provider_feedback(raw))
}

/// Format check-in history records as RFC 4180 CSV with secret redaction and
/// spreadsheet formula-injection neutralization on non-numeric string cells.
pub fn format_records_csv(rows: &[HistoryRecord]) -> String {
    let mut out = String::from(RECORDS_CSV_HEADER);
    out.push('\n');
    for row in rows {
        let account = redact_csv_field(row.account.as_deref().unwrap_or(&row.account_id));
        let provider = row
            .provider
            .as_deref()
            .map(redact_csv_field)
            .unwrap_or_default();
        let reward = row
            .reward
            .as_deref()
            .map(redact_csv_field)
            .unwrap_or_default();
        let error_code = row
            .error_code
            .as_deref()
            .map(redact_csv_field)
            .unwrap_or_default();
        let reason = row
            .reason
            .as_deref()
            .map(redact_csv_field)
            .unwrap_or_default();
        let fields = [
            csv_cell(&row.at, false),
            csv_cell(&account, false),
            csv_cell(&provider, false),
            csv_cell(csv_status_label(row.status), false),
            csv_cell(&reward, false),
            csv_cell(row.before.as_deref().unwrap_or(""), true),
            csv_cell(row.after.as_deref().unwrap_or(""), true),
            csv_cell(&error_code, false),
            csv_cell(&reason, false),
        ];
        out.push_str(&fields.join(","));
        out.push('\n');
    }
    out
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

#[cfg(test)]
mod csv_tests {
    use super::*;

    fn sample_row() -> HistoryRecord {
        HistoryRecord {
            recorded_at: chrono::Utc::now(),
            target: None,
            id: "r1".into(),
            account_id: "a1".into(),
            account: Some("alice".into()),
            provider: Some("Acme, \"Inc\"".into()),
            status: AttemptStatus::Failed,
            at: "2026-01-02 03:04:05 +00:00".into(),
            reason: Some("=CMD|'/C calc'!A0\nline2".into()),
            error_code: Some("cookie_expired".into()),
            reward: Some("+1.5".into()),
            before: Some("-2.5".into()),
            after: Some("10.0".into()),
        }
    }

    #[test]
    fn formats_csv_with_redaction_quoting_and_formula_neutralization() {
        let mut row = sample_row();
        row.account = Some("Desk session=secret-val".into());
        let csv = format_records_csv(&[row]);
        assert!(csv.starts_with(RECORDS_CSV_HEADER));
        assert!(!csv.contains("secret-val"));
        assert!(csv.contains("\"Acme, \"\"Inc\"\"\""));
        assert!(csv.contains("'+1.5"));
        assert!(csv.contains(",-2.5,10.0,"));
        assert!(csv.contains("\"'=CMD|'/C calc'!A0\nline2\""));
    }

    #[test]
    fn empty_rows_emit_header_only() {
        assert_eq!(format_records_csv(&[]), format!("{RECORDS_CSV_HEADER}\n"));
    }

    #[test]
    fn neutralizes_leading_space_and_non_numeric_balance_formulas() {
        let mut row = sample_row();
        row.reason = Some(" =1+1".into());
        row.before = Some("=SUM(A1)".into());
        let csv = format_records_csv(&[row]);
        assert!(csv.contains("' =1+1"));
        assert!(csv.contains(",'=SUM(A1),"));
    }
}
