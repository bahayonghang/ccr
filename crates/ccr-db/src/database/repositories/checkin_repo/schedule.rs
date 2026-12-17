//! One optional local preference document. Only an explicit edit creates storage.
use rusqlite::{Connection, Result, Transaction};

/// Namespace the random nonce before binding it to a provider submission.
pub const ATTEMPT_PREFIX: &str = "auto-v1-";

/// Latest scheduled attempts for existing identities, without provider messages or secrets.
pub fn recent(
    conn: &Connection,
    through: chrono::DateTime<chrono::Utc>,
) -> Result<Vec<super::overview::Attempt>> {
    let mut stmt = conn.prepare(
        "SELECT r.account_id,r.checked_in_at,r.status,r.error_code,a.created_at,p.created_at
         FROM checkin_records r JOIN checkin_accounts a ON a.id=r.account_id
         JOIN checkin_providers p ON p.id=a.provider_id
         WHERE r.id GLOB ?1 AND julianday(r.checked_in_at)<=julianday(?2)
         ORDER BY r.checked_in_at DESC, r.id DESC",
    )?;
    let mut rows = stmt.query((format!("{ATTEMPT_PREFIX}*"), through.to_rfc3339()))?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let checked_at = super::saved_time(&r.get::<_, String>(1)?, 1)?;
        if checked_at <= through && super::belongs_to_current_identity(r, 4, checked_at)? {
            out.push(super::overview::Attempt {
                account: r.get(0)?,
                checked_at,
                status: r.get(2)?,
                error: r.get(3)?,
                reward: None,
            });
            if out.len() == 20 {
                break;
            }
        }
    }
    Ok(out)
}

/// Absence means no opt-in. A broken or empty table must not silently reset preferences.
pub fn load(conn: &Connection) -> Result<Option<String>> {
    if !conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM main.sqlite_schema WHERE name='checkin_schedule' COLLATE NOCASE)",
        [],
        |row| row.get::<_, bool>(0),
    )? {
        return Ok(None);
    }
    conn.query_row(
        "SELECT policy FROM main.checkin_schedule WHERE singleton=1 AND (SELECT COUNT(*) FROM main.checkin_schedule)=1",
        [],
        |row| row.get(0),
    ).map(Some)
}

/// Use the caller's validated writer transaction and reject ignored or altered writes.
pub fn save(tx: &Transaction<'_>, policy: &str) -> Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS main.checkin_schedule(
            singleton INTEGER PRIMARY KEY CHECK(singleton=1),
            policy TEXT NOT NULL
        );",
    )?;
    if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM main.sqlite_schema WHERE tbl_name='checkin_schedule' COLLATE NOCASE AND type='trigger')",
        [],
        |row| row.get::<_, bool>(0),
    )? {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let changes = tx.execute(
        "INSERT INTO main.checkin_schedule(singleton,policy) VALUES(1,?1)
         ON CONFLICT(singleton) DO UPDATE SET policy=excluded.policy",
        [policy],
    )?;
    if changes != 1 || load(tx)?.as_deref() != Some(policy) {
        return Err(rusqlite::Error::InvalidQuery);
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn schedule_read_is_optional_and_uncommitted_edits_do_not_survive() -> rusqlite::Result<()> {
    let mut conn = Connection::open_in_memory()?;
    conn.pragma_update(None, "query_only", true)?;
    assert!(load(&conn)?.is_none());
    conn.pragma_update(None, "query_only", false)?;
    let tx = conn.transaction()?;
    save(&tx, "first")?;
    tx.commit()?;
    let tx = conn.transaction()?;
    save(&tx, "second")?;
    tx.rollback()?;
    assert_eq!(load(&conn)?.as_deref(), Some("first"));
    Ok(())
}
