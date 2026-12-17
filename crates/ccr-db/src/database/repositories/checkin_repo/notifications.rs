//! Durable local receipts. Reads never initialize storage.
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, Result, Transaction};
use std::collections::HashMap;

pub struct Attempt {
    pub id: String,
    pub at: DateTime<Utc>,
}

/// Return only the provenance needed to verify links for the closed local day.
pub fn day_attempts(
    conn: &Connection,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
) -> Result<HashMap<String, Vec<Attempt>>> {
    let mut stmt = conn.prepare(
        "SELECT r.account_id,r.id,r.checked_in_at,a.created_at,p.created_at
         FROM checkin_records r JOIN checkin_accounts a ON a.id=r.account_id
         JOIN checkin_providers p ON p.id=a.provider_id
         WHERE julianday(r.checked_in_at) BETWEEN julianday(?1) AND julianday(?2)",
    )?;
    let mut rows = stmt.query((start.to_rfc3339(), end.to_rfc3339()))?;
    let mut attempts = HashMap::new();
    while let Some(row) = rows.next()? {
        let at = super::saved_time(&row.get::<_, String>(2)?, 2)?;
        if (start..=end).contains(&at) && super::belongs_to_current_identity(row, 3, at)? {
            attempts
                .entry(row.get(0)?)
                .or_insert_with(Vec::new)
                .push(Attempt {
                    id: row.get(1)?,
                    at,
                });
        }
    }
    Ok(attempts)
}

fn exists(conn: &Connection) -> Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM main.sqlite_schema WHERE name='checkin_inbox' COLLATE NOCASE)",
        [],
        |r| r.get(0),
    )
}

/// Preserve unreadable rows as gaps so callers can report partial history.
pub fn recent(conn: &Connection) -> Result<Vec<Option<(String, String)>>> {
    if !exists(conn)? {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(
        "SELECT id,body FROM main.checkin_inbox
         WHERE id <> 'settings' AND id NOT GLOB 'low/*'
         ORDER BY rowid DESC LIMIT 100",
    )?;
    stmt.query_map([], |row| {
        let id = row.get_ref(0)?.as_str().ok();
        let body = row.get_ref(1)?.as_str().ok();
        Ok(id
            .zip(body)
            .map(|(id, body)| (id.to_owned(), body.to_owned())))
    })?
    .collect()
}

pub fn load(conn: &Connection, id: &str) -> Result<Option<String>> {
    if !exists(conn)? {
        return Ok(None);
    }
    conn.query_row(
        "SELECT body FROM main.checkin_inbox WHERE id=?1",
        [id],
        |row| row.get(0),
    )
    .optional()
}

/// A duplicate claim cannot cause another system request, even across processes.
pub fn claim(tx: &Transaction<'_>, id: &str, body: &str) -> Result<bool> {
    if load(tx, id)?.is_some() {
        return Ok(false);
    }
    put(tx, id, body)?;
    Ok(true)
}

pub fn put(tx: &Transaction<'_>, id: &str, body: &str) -> Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS main.checkin_inbox(
        id TEXT PRIMARY KEY NOT NULL, body TEXT NOT NULL
    )",
    )?;
    if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM main.sqlite_schema
         WHERE tbl_name='checkin_inbox' COLLATE NOCASE AND type='trigger')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let changed = tx.execute(
        "INSERT INTO main.checkin_inbox(id,body) VALUES(?1,?2)
         ON CONFLICT(id) DO UPDATE SET body=excluded.body",
        (id, body),
    )?;
    if changed != 1 || load(tx, id)?.as_deref() != Some(body) {
        return Err(rusqlite::Error::InvalidQuery);
    }
    Ok(())
}
