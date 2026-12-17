//! Optional local preferences. Readers leave older databases untouched.
use rusqlite::{Connection, OptionalExtension, Result, Transaction, params};

pub(super) fn exists(conn: &Connection, name: &str) -> Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM main.sqlite_schema WHERE name=?1 AND type='table')",
        [name],
        |row| row.get(0),
    )
}

/// Missing or unconfigured sampling has no implicit network permission.
pub fn schedule(conn: &Connection) -> Result<Option<String>> {
    if !exists(conn, "checkin_balance_schedule")? {
        return Ok(None);
    }
    conn.query_row(
        "SELECT plan FROM main.checkin_balance_schedule WHERE id=1",
        [],
        |row| row.get(0),
    )
    .optional()
}

/// Publish a complete replacement only after the caller has validated its revision.
pub fn set_schedule(tx: &Transaction<'_>, plan: &str) -> Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS main.checkin_balance_schedule(
            id INTEGER PRIMARY KEY CHECK(id=1), plan TEXT NOT NULL
        )",
    )?;
    tx.execute(
        "INSERT INTO main.checkin_balance_schedule(id,plan) VALUES(1,?1)
                ON CONFLICT(id) DO UPDATE SET plan=excluded.plan",
        [plan],
    )?;
    if schedule(tx)?.as_deref() != Some(plan) {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    Ok(())
}

#[derive(Clone, PartialEq)]
pub struct Limit {
    pub account: String,
    pub identity: String,
    pub unit: String,
    pub amount: f64,
    pub since: Option<String>,
    pub sample: Option<String>,
}

/// Read the saved limits and active episodes in the caller's snapshot.
pub fn limits(conn: &Connection, account: Option<&str>) -> Result<Vec<Limit>> {
    if !exists(conn, "checkin_balance_limits")? {
        return Ok(Vec::new());
    }
    conn.prepare(
        "SELECT account_id, identity, unit, amount, low_since, sample
         FROM main.checkin_balance_limits WHERE ?1 IS NULL OR account_id=?1
         ORDER BY account_id, unit",
    )?
    .query_map([account], |row| {
        Ok(Limit {
            account: row.get(0)?,
            identity: row.get(1)?,
            unit: row.get(2)?,
            amount: row.get(3)?,
            since: row.get(4)?,
            sample: row.get(5)?,
        })
    })?
    .collect()
}

/// Write only the selected unit under the caller's admitted transaction.
pub fn set_limit(tx: &Transaction<'_>, limit: &Limit, remove: bool) -> Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS main.checkin_balance_limits(
            account_id TEXT NOT NULL REFERENCES checkin_accounts(id) ON DELETE CASCADE,
            identity TEXT NOT NULL, unit TEXT NOT NULL, amount REAL NOT NULL CHECK(amount > 0),
            low_since TEXT, sample TEXT, PRIMARY KEY(account_id,unit)
        )",
    )?;
    let changed = if remove {
        tx.execute(
            "DELETE FROM main.checkin_balance_limits WHERE account_id=?1 AND unit=?2",
            params![limit.account, limit.unit],
        )?
    } else {
        tx.execute(
            "INSERT INTO main.checkin_balance_limits(account_id,identity,unit,amount,low_since,sample)
             VALUES(?1,?2,?3,?4,?5,?6)
             ON CONFLICT(account_id,unit) DO UPDATE SET identity=excluded.identity,
                amount=excluded.amount, low_since=excluded.low_since, sample=excluded.sample",
            params![limit.account, limit.identity, limit.unit, limit.amount, limit.since, limit.sample])?
    };
    let actual = limits(tx, Some(&limit.account))?;
    let stored = actual.iter().find(|row| row.unit == limit.unit);
    if changed != 1 || stored != (!remove).then_some(limit) {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    Ok(())
}
