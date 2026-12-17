//! Read-only attempt ledger. The caller supplies the same status and redaction
//! policies for counting, searching and displaying a page.
use super::checkin_repo::saved_time;
use chrono::{DateTime, Local, NaiveDate, Utc};
use rusqlite::{Connection, OptionalExtension, Result, functions::FunctionFlags, params};

pub const RECORDS_PER_PAGE: usize = 20;

/// Read-only ledger outcomes. The persisted four-state model stays unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttemptStatus {
    Success,
    AlreadyCheckedIn,
    Skipped,
    Failed,
    Unconfirmed,
}

type Classify = fn(&str, Option<&str>) -> AttemptStatus;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecordQuery {
    pub account: Option<RecordTarget>,
    pub provider: Option<RecordProvider>,
    pub status: Option<AttemptStatus>,
    pub keyword: String,
    /// Inclusive calendar dates in the machine's local time zone.
    pub from: Option<NaiveDate>,
    pub through: Option<NaiveDate>,
    /// One-based. Out-of-range requests are clamped to an existing page.
    pub page: usize,
}

impl RecordQuery {
    fn current(&self, conn: &Connection) -> Result<bool> {
        if let Some(target) = &self.account
            && RecordTarget::read(conn, &target.account)?.as_ref() != Some(target)
        {
            return Ok(false);
        }
        if let Some(provider) = &self.provider
            && RecordProvider::read(conn, &provider.id)?.as_ref() != Some(provider)
        {
            return Ok(false);
        }
        Ok(true)
    }

    pub fn filtered(&self) -> bool {
        self.account.is_some()
            || self.provider.is_some()
            || self.status.is_some()
            || self.from.is_some()
            || self.through.is_some()
            || !self.keyword.trim().is_empty()
    }
}

/// Identity captured when choosing a provider filter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordProvider {
    pub id: String,
    pub created: DateTime<Utc>,
}

impl RecordProvider {
    pub fn read(conn: &Connection, id: &str) -> Result<Option<Self>> {
        conn.query_row(
            "SELECT created_at FROM checkin_providers WHERE id=?1",
            [id],
            |row| {
                Ok(Self {
                    id: id.to_owned(),
                    created: saved_time(&row.get::<_, String>(0)?, 0)?,
                })
            },
        )
        .optional()
    }
}

/// Identity at the time the ledger page was read. Names are mutable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordTarget {
    pub account: String,
    pub created: DateTime<Utc>,
    pub provider: String,
    pub provider_created: DateTime<Utc>,
}

impl RecordTarget {
    /// Resolve both identities in the same read transaction as the history.
    pub fn read(conn: &Connection, account: &str) -> Result<Option<Self>> {
        conn.query_row(
            "SELECT a.created_at, p.id, p.created_at FROM checkin_accounts a
             JOIN checkin_providers p ON p.id=a.provider_id WHERE a.id=?1",
            [account],
            |row| {
                Ok(Self {
                    account: account.to_owned(),
                    created: saved_time(&row.get::<_, String>(0)?, 0)?,
                    provider: row.get(1)?,
                    provider_created: saved_time(&row.get::<_, String>(2)?, 2)?,
                })
            },
        )
        .optional()
    }
}

pub struct Attempt {
    pub id: String,
    pub target: Option<RecordTarget>,
    pub account_id: String,
    pub account: Option<String>,
    pub provider: Option<String>,
    pub status: AttemptStatus,
    pub at: DateTime<Utc>,
    pub reason: Option<String>,
    pub error_code: Option<String>,
    pub reward: Option<String>,
    pub before: Option<f64>,
    pub after: Option<f64>,
}

pub struct Attempts {
    pub rows: Vec<Attempt>,
    pub filter_changed: bool,
    pub page: usize,
    pub total: usize,
    pub has_records: bool,
    pub today: DayCounts,
}

#[derive(Default)]
pub struct DayCounts {
    pub enabled: usize,
    pub checked: usize,
    pub failed: usize,
    pub unknown: usize,
    pub skipped: usize,
}

// 今日摘要按启用账户去重，成功或已签到优先。未完成的账户按最近一次尝试呈现。
fn today_counts(conn: &Connection, classify: Classify) -> Result<DayCounts> {
    let now = Local::now();
    let mut stmt = conn.prepare(
        "WITH daily AS (
           SELECT a.id, r.status, r.error_code,
                  row_number() OVER (PARTITION BY a.id
                    ORDER BY (r.status IN ('success','already_checked_in')) DESC,
                             ccr_instant(r.checked_in_at) DESC, r.id DESC) AS seq
           FROM checkin_accounts a JOIN checkin_records r ON r.account_id=a.id
           JOIN checkin_providers p ON p.id=a.provider_id
             AND ccr_instant(p.created_at)<=ccr_instant(r.checked_in_at)
           WHERE a.enabled=1 AND ccr_day(r.checked_in_at)=?1
             AND ccr_instant(r.checked_in_at) BETWEEN ccr_instant(a.created_at) AND ?2
         )
         SELECT d.status, d.error_code FROM checkin_accounts a
         LEFT JOIN daily d ON d.id=a.id AND d.seq=1 WHERE a.enabled=1",
    )?;
    let mut rows = stmt.query((
        now.date_naive().to_string(),
        now.with_timezone(&Utc)
            .to_rfc3339_opts(chrono::SecondsFormat::Nanos, true),
    ))?;
    let mut counts = DayCounts::default();
    while let Some(row) = rows.next()? {
        counts.enabled += 1;
        let Some(status) = row.get::<_, Option<String>>(0)? else {
            continue;
        };
        match classify(&status, row.get::<_, Option<String>>(1)?.as_deref()) {
            AttemptStatus::Success | AttemptStatus::AlreadyCheckedIn => counts.checked += 1,
            AttemptStatus::Failed => counts.failed += 1,
            AttemptStatus::Skipped => counts.skipped += 1,
            AttemptStatus::Unconfirmed => counts.unknown += 1,
        }
    }
    Ok(counts)
}

/// Read a consistent count and bounded page within a short-lived reader transaction.
pub fn read_page(
    conn: &Connection,
    query: &RecordQuery,
    classify: Classify,
    redact: fn(&str) -> String,
) -> Result<Attempts> {
    let flags = FunctionFlags::SQLITE_UTF8
        | FunctionFlags::SQLITE_DIRECTONLY
        | FunctionFlags::SQLITE_DETERMINISTIC;
    // 枚举只在当前查询的 WHERE 中以整数比较，不写入数据库。
    conn.create_scalar_function("ccr_result", 2, flags, move |ctx| {
        Ok(classify(
            &ctx.get::<String>(0)?,
            ctx.get::<Option<String>>(1)?.as_deref(),
        ) as i64)
    })?;
    conn.create_scalar_function("ccr_search", 1, flags, move |ctx| {
        Ok(ctx
            .get::<Option<String>>(0)?
            .map(|s| redact(&s).to_lowercase()))
    })?;
    // 统一偏移量和亚秒精度，再以记录 ID 打破同一时刻的并列。
    conn.create_scalar_function("ccr_instant", 1, flags, |ctx| {
        Ok(saved_time(&ctx.get::<String>(0)?, 0)?
            .to_rfc3339_opts(chrono::SecondsFormat::Nanos, true))
    })?;
    conn.create_scalar_function("ccr_day", 1, flags, |ctx| {
        Ok(saved_time(&ctx.get::<String>(0)?, 0)?
            .with_timezone(&Local)
            .date_naive()
            .to_string())
    })?;
    // 身份复核与计数、分页在同一快照完成。失效时保留条件，不自动改查新账户。
    let current = query.current(conn)?;
    let from = "FROM checkin_records r
        LEFT JOIN checkin_accounts a ON a.id=r.account_id
          AND ccr_instant(a.created_at)<=ccr_instant(r.checked_in_at)
        LEFT JOIN checkin_providers p ON p.id=a.provider_id
          AND ccr_instant(p.created_at)<=ccr_instant(r.checked_in_at)
        WHERE ?7 AND (?1 IS NULL OR (a.id=?1 AND p.id IS NOT NULL))
          AND (?2 IS NULL OR p.id=?2)
          AND (?3 IS NULL OR ccr_result(r.status,r.error_code)=?3)
          AND (?4='' OR instr(ccr_search(a.name),?4)>0
                     OR instr(ccr_search(p.name),?4)>0
                     OR instr(ccr_search(r.message),?4)>0)
          AND (?5 IS NULL OR ccr_day(r.checked_in_at)>=?5)
          AND (?6 IS NULL OR ccr_day(r.checked_in_at)<=?6)";
    let keyword = query.keyword.trim().to_lowercase();
    let args = params![
        query.account.as_ref().map(|a| &a.account),
        query.provider.as_ref().map(|p| &p.id),
        query.status.map(|s| s as i64),
        keyword,
        query.from.map(|d| d.to_string()),
        query.through.map(|d| d.to_string()),
        current
    ];
    let count: i64 = conn.query_row(&format!("SELECT count(*) {from}"), args, |r| r.get(0))?;
    let total = usize::try_from(count).map_err(|_| rusqlite::Error::InvalidQuery)?;
    let page = query.page.clamp(1, total.div_ceil(RECORDS_PER_PAGE).max(1));
    let offset = (page - 1) * RECORDS_PER_PAGE;
    let mut stmt = conn.prepare(&format!(
        "SELECT r.id, r.account_id, a.name, p.name, r.status,
                r.checked_in_at, r.message, r.error_code, r.reward, r.balance_before, r.balance_after,
                a.created_at, p.id, p.created_at
         {from} ORDER BY ccr_instant(r.checked_in_at) DESC, r.id DESC
         LIMIT {RECORDS_PER_PAGE} OFFSET {offset}"
    ))?;
    let rows = stmt
        .query_map(args, |r| {
            let safe = |index| {
                Ok::<_, rusqlite::Error>(r.get::<_, Option<String>>(index)?.as_deref().map(redact))
            };
            let target = match r.get::<_, Option<String>>(12)? {
                Some(provider) => Some(RecordTarget {
                    account: r.get(1)?,
                    created: saved_time(&r.get::<_, String>(11)?, 11)?,
                    provider,
                    provider_created: saved_time(&r.get::<_, String>(13)?, 13)?,
                }),
                None => None,
            };
            Ok(Attempt {
                target,
                id: r.get(0)?,
                account_id: r.get(1)?,
                account: safe(2)?,
                provider: safe(3)?,
                status: classify(
                    &r.get::<_, String>(4)?,
                    r.get::<_, Option<String>>(7)?.as_deref(),
                ),
                at: saved_time(&r.get::<_, String>(5)?, 5)?,
                reason: safe(6)?,
                error_code: safe(7)?,
                reward: safe(8)?,
                before: r.get(9)?,
                after: r.get(10)?,
            })
        })?
        .collect::<Result<Vec<_>>>()?;
    let has_records = total > 0
        || conn.query_row("SELECT EXISTS(SELECT 1 FROM checkin_records)", [], |r| {
            r.get(0)
        })?;
    Ok(Attempts {
        rows,
        filter_changed: !current,
        page,
        total,
        has_records,
        today: today_counts(conn, classify)?,
    })
}
