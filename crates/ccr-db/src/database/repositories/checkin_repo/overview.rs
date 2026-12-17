//! Read-only projections for the native check-in overview.
use crate::models::checkin::BalanceSnapshot;
use chrono::{DateTime, Utc};
use rusqlite::{Connection, Result};
use std::collections::HashMap;

pub struct Attempt {
    pub account: String,
    pub checked_at: DateTime<Utc>,
    pub status: String,
    pub error: Option<String>,
    pub reward: Option<String>,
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
                checked_at: super::saved_time(&r.get::<_, String>(1)?, 1)?,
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
pub fn samples(
    conn: &Connection,
    since: DateTime<Utc>,
) -> Result<HashMap<String, Option<Vec<BalanceSnapshot>>>> {
    let mut stmt = conn.prepare(
        "WITH observations AS (
           SELECT b.*, julianday(b.recorded_at) AS stamp
           FROM checkin_balances b JOIN checkin_accounts a ON a.id = b.account_id
         ), prior AS (
           SELECT account_id, MAX(stamp) AS last FROM observations WHERE stamp < julianday(?1)
           GROUP BY account_id
         )
         SELECT o.id, o.account_id, o.total_quota, o.used_quota,
                o.remaining_quota, o.currency, o.recorded_at
         FROM observations o LEFT JOIN prior p ON p.account_id = o.account_id
         WHERE o.stamp >= julianday(?1) OR o.stamp = p.last OR o.stamp IS NULL",
    )?;
    let mut rows = stmt.query([since.to_rfc3339()])?;
    let mut samples = HashMap::new();
    while let Some(row) = rows.next()? {
        let account = samples
            .entry(row.get::<_, String>(1)?)
            .or_insert_with(|| Some(Vec::new()));
        // 遇到无法排序的快照，不能改用旧值。其他账户和记录继续可读。
        if let Some(values) = account {
            match super::row_to_balance(row) {
                Ok(value) => values.push(value),
                Err(_) => *account = None,
            }
        }
    }
    Ok(samples)
}
