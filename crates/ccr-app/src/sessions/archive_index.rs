//! What a local session archive can prove about its last complete index.
//!
//! 概览与 Agent 会话页共用这一处判断。这里只读：缺少附加结构时按旧归档处理，
//! 不建表、不迁移、不启动索引。
use super::SessionError;
use crate::usage::{home::count_sessions, report_clock::ReportClock};
use ccr_db::database::{DbPool, repositories::usage_repo};
use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::Connection;

/// Index state of one readable local archive. A missing file is also `Unindexed`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveIndex {
    /// No index left any record: no summaries, source states or completion record.
    Unindexed,
    /// An index ran, even if every source failed, but no complete one can be confirmed.
    TimeUnknown,
    /// Finish time of the last complete index.
    CompletedAt(DateTime<Utc>),
}

/// How far the last complete index covers one report range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveCoverage {
    Unindexed,
    /// The last complete index precedes the range, or its time is unknown (`None`).
    Stale(Option<NaiveDate>),
    /// Complete up to this report date, which is inside the range but before its end.
    Through(NaiveDate),
    /// Complete up to the end of the range.
    Full,
}

/// Session readings for one report range, taken from a single archive version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionWindow {
    pub coverage: ArchiveCoverage,
    /// Sessions created in the whole range, including rows a partial index wrote
    /// after the last complete one.
    pub count: i64,
    /// The same count for the previous period; `None` when it could not be read.
    pub previous: Option<i64>,
}

/// Half-open UTC range `[start, end)`.
pub type UtcRange = (DateTime<Utc>, DateTime<Utc>);

/// Read the sessions of the report dates `since..=until`. The caller converts the dates
/// to UTC through the usage projection, so sessions and usage share one timezone.
pub fn read_session_window(
    pool: &DbPool,
    clock: ReportClock,
    (since, until): (NaiveDate, NaiveDate),
    range: UtcRange,
    previous: Option<UtcRange>,
) -> Result<SessionWindow, SessionError> {
    let conn = pool.get().map_err(|_| SessionError::Database)?;
    // 索引可能同时提交：完整时间与两次计数必须来自同一个版本。只读事务，结束即丢弃。
    let tx = conn
        .unchecked_transaction()
        .map_err(|_| SessionError::Database)?;
    let coverage = ArchiveIndex::read(&tx)?.coverage(clock, since, until);
    let count = count_sessions(&tx, range.0, range.1).map_err(|_| SessionError::Database)?;
    let previous = previous.and_then(|(start, end)| count_sessions(&tx, start, end).ok());
    Ok(SessionWindow {
        coverage,
        count,
        previous,
    })
}

impl ArchiveIndex {
    pub fn read(conn: &Connection) -> Result<Self, SessionError> {
        if let Some(completed) =
            usage_repo::session_index_completed_at(conn).map_err(|_| SessionError::Database)?
        {
            return Ok(Self::CompletedAt(completed));
        }
        Ok(
            if usage_repo::has_session_index_record(conn).map_err(|_| SessionError::Database)? {
                Self::TimeUnknown
            } else {
                Self::Unindexed
            },
        )
    }

    pub fn completed_at(self) -> Option<DateTime<Utc>> {
        match self {
            Self::CompletedAt(at) => Some(at),
            Self::Unindexed | Self::TimeUnknown => None,
        }
    }

    /// Judge the report dates `since..=until` in the report timezone.
    pub fn coverage(
        self,
        clock: ReportClock,
        since: NaiveDate,
        until: NaiveDate,
    ) -> ArchiveCoverage {
        let date = match self {
            Self::Unindexed => return ArchiveCoverage::Unindexed,
            Self::TimeUnknown => return ArchiveCoverage::Stale(None),
            Self::CompletedAt(at) => clock.local_time(at).date(),
        };
        if date < since {
            ArchiveCoverage::Stale(Some(date))
        } else if date < until {
            ArchiveCoverage::Through(date)
        } else {
            ArchiveCoverage::Full
        }
    }
}
