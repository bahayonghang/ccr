//! Read-only projections for the native check-in overview.
use crate::models::checkin::BalanceSnapshot;
use chrono::{DateTime, Utc};
use rusqlite::{Connection, Result};
use std::collections::HashMap;

pub struct Attempt {
    pub id: String,
    pub account: String,
    pub checked_at: DateTime<Utc>,
    pub status: String,
    pub error: Option<String>,
    pub reward: Option<String>,
}

/// Load only saved classifications and explicit award fields, never provider messages.
pub fn attempts(conn: &Connection, since: DateTime<Utc>) -> Result<Vec<Attempt>> {
    attempts_for(conn, since, None)
}

/// Optionally restrict the projection to a single account before decoding rows.
pub fn attempts_for(
    conn: &Connection,
    since: DateTime<Utc>,
    account: Option<&str>,
) -> Result<Vec<Attempt>> {
    let mut stmt = conn.prepare(
        "SELECT r.account_id, r.checked_in_at, r.status, r.error_code, r.reward, r.id
         FROM checkin_records r JOIN checkin_accounts a ON a.id = r.account_id
         WHERE (?2 IS NULL OR r.account_id = ?2)
           AND (julianday(r.checked_in_at) >= julianday(?1) OR julianday(r.checked_in_at) IS NULL)
         ORDER BY r.id",
    )?;
    let mut rows = stmt
        .query_map((since.to_rfc3339(), account), |r| {
            Ok(Attempt {
                id: r.get(5)?,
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

/// A damaged amount still has an observation time and can supersede an older value.
pub struct Observation {
    pub at: DateTime<Utc>,
    pub value: Option<BalanceSnapshot>,
}

/// Read the trend window and the last preceding observation in UTC and row ID order.
/// An account with an unorderable timestamp has no reliable series.
pub fn samples(
    conn: &Connection,
    since: DateTime<Utc>,
) -> Result<HashMap<String, Option<Vec<Observation>>>> {
    samples_for(conn, since, None)
}

/// Apply a detail scope before computing the previous snapshot and trend.
pub fn samples_for(
    conn: &Connection,
    since: DateTime<Utc>,
    account: Option<&str>,
) -> Result<HashMap<String, Option<Vec<Observation>>>> {
    let mut stmt = conn.prepare(
        "WITH observations AS (
           SELECT b.*, julianday(b.recorded_at) AS stamp
           FROM checkin_balances b JOIN checkin_accounts a ON a.id = b.account_id
           WHERE ?2 IS NULL OR b.account_id = ?2
         ), prior AS (
           SELECT account_id, MAX(stamp) AS last FROM observations WHERE stamp < julianday(?1)
           GROUP BY account_id
         )
         SELECT o.id, o.account_id, o.total_quota, o.used_quota,
                o.remaining_quota, o.currency, o.recorded_at
         FROM observations o LEFT JOIN prior p ON p.account_id = o.account_id
         WHERE o.stamp >= julianday(?1) OR o.stamp = p.last OR o.stamp IS NULL
         ORDER BY o.id",
    )?;
    let mut rows = stmt.query((since.to_rfc3339(), account))?;
    let mut samples = HashMap::new();
    while let Some(row) = rows.next()? {
        let account = samples
            .entry(row.get::<_, String>(1)?)
            .or_insert_with(|| Some(Vec::new()));
        // 遇到无法排序的快照，不能改用旧值。其他账户和记录继续可读。
        if let Some(values) = account {
            let at = row
                .get::<_, String>(6)
                .and_then(|s| super::saved_time(&s, 6));
            match at {
                Ok(at) => values.push(Observation {
                    at,
                    value: super::balance_at(row, at).ok(),
                }),
                Err(_) => *account = None,
            }
        }
    }
    // 按完整时间精度稳定排序，保留同刻各行的 ID 顺序。
    for rows in samples.values_mut().flatten() {
        rows.sort_by_key(|row| row.at);
    }
    Ok(samples)
}
