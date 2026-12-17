//! Read-only projections for the native check-in overview.
use crate::models::checkin::BalanceSnapshot;
use chrono::{DateTime, Utc};
use rusqlite::{Connection, Result, Row};

pub struct Attempt {
    pub account: String,
    pub checked_at: DateTime<Utc>,
    pub status: String,
    pub error: Option<String>,
    pub reward: Option<String>,
}

fn timestamp(row: &Row<'_>, index: usize) -> Result<DateTime<Utc>> {
    let stamp: String = row.get(index)?;
    DateTime::parse_from_rfc3339(&stamp)
        .map(|d| d.with_timezone(&Utc))
        .map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(
                index,
                rusqlite::types::Type::Text,
                Box::new(e),
            )
        })
}

/// Load only saved classifications and explicit award fields, never provider messages.
pub fn attempts(conn: &Connection, since: DateTime<Utc>) -> Result<Vec<Attempt>> {
    let mut stmt = conn.prepare(
        "SELECT r.account_id, r.checked_in_at, r.status, r.error_code, r.reward
         FROM checkin_records r JOIN checkin_accounts a ON a.id = r.account_id
         WHERE julianday(r.checked_in_at) >= julianday(?1) OR julianday(r.checked_in_at) IS NULL
         ORDER BY r.id",
    )?;
    let mut rows = stmt
        .query_map([since.to_rfc3339()], |r| {
            Ok(Attempt {
                account: r.get(0)?,
                checked_at: timestamp(r, 1)?,
                status: r.get(2)?,
                error: r.get(3)?,
                reward: r.get(4)?,
            })
        })?
        .collect::<Result<Vec<_>>>()?;
    // 保留同一毫秒内的时间精度，同刻按稳定 ID 排序。
    rows.sort_by_key(|r| r.checked_at);
    Ok(rows)
}

/// Read the trend window and the last preceding observation per existing account.
pub fn samples(conn: &Connection, since: DateTime<Utc>) -> Result<Vec<BalanceSnapshot>> {
    let mut stmt = conn.prepare(
        "WITH observations AS (
           SELECT b.*, julianday(b.recorded_at) AS stamp
           FROM checkin_balances b JOIN checkin_accounts a ON a.id = b.account_id
         ), prior AS (
           SELECT account_id, MAX(stamp) AS last FROM observations WHERE stamp < julianday(?1)
           GROUP BY account_id
         )
         SELECT o.id, o.account_id, o.recorded_at, o.total_quota, o.used_quota,
                o.remaining_quota, o.currency
         FROM observations o LEFT JOIN prior p ON p.account_id = o.account_id
         WHERE o.stamp >= julianday(?1) OR o.stamp = p.last OR o.stamp IS NULL",
    )?;
    stmt.query_map([since.to_rfc3339()], |r| {
        Ok(BalanceSnapshot {
            id: r.get(0)?,
            account_id: r.get(1)?,
            recorded_at: timestamp(r, 2)?,
            total_quota: r.get(3).unwrap_or(f64::INFINITY),
            used_quota: r.get(4).unwrap_or(f64::INFINITY),
            remaining_quota: r.get(5).unwrap_or(f64::INFINITY),
            currency: r.get(6)?,
        })
    })?
    .collect()
}
