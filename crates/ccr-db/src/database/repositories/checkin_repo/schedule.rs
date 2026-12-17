//! One optional local preference document. Only an explicit edit creates storage.
use rusqlite::{Connection, Result, Transaction};

/// Namespace the random nonce before binding it to a provider submission.
pub const ATTEMPT_PREFIX: &str = "auto-v1-";
pub const REFRESH_FAILED: &str = "balance_refresh_failed";

/// Attach a follow-up failure to its exact scheduled completion, preserving its result.
pub fn mark_refresh_failed(tx: &Transaction<'_>, row: &super::CheckinRecord) -> Result<()> {
    if !row.id.starts_with(ATTEMPT_PREFIX)
        || !matches!(
            row.status,
            super::CheckinStatus::Success | super::CheckinStatus::AlreadyCheckedIn
        )
    {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let at = row.checked_in_at.to_rfc3339();
    let key = (
        &row.id,
        &row.account_id,
        &at,
        super::status_text(row.status),
        REFRESH_FAILED,
        &row.reward,
        &row.message,
        row.balance_before,
        row.balance_after,
    );
    if tx.execute(
        "UPDATE checkin_records SET error_code=?5
        WHERE id=?1 AND account_id=?2 AND checked_in_at=?3 AND status=?4 AND error_code IS NULL
          AND reward IS ?6 AND message IS ?7 AND balance_before IS ?8 AND balance_after IS ?9",
        key,
    )? != 1
    {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    // 触发器可能吞掉更新或改写原签到内容。NULL 值也必须与收到的回执一致。
    tx.query_row(
        "SELECT 1 FROM checkin_records
        WHERE id=?1 AND account_id=?2 AND checked_in_at=?3 AND status=?4 AND error_code=?5
          AND reward IS ?6 AND message IS ?7 AND balance_before IS ?8 AND balance_after IS ?9",
        key,
        |_| Ok(()),
    )
}

/// Latest scheduled attempts for existing identities, without provider messages or secrets.
pub fn recent(
    conn: &Connection,
    through: chrono::DateTime<chrono::Utc>,
) -> Result<Vec<super::overview::Attempt>> {
    let mut stmt = conn.prepare(
        "SELECT r.account_id,r.checked_in_at,r.status,r.error_code,a.created_at,p.created_at,r.id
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
                id: r.get(6)?,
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
fn follow_up_marker_rolls_back_any_receipt_mutation() -> Result<()> {
    let mut conn = Connection::open_in_memory()?;
    conn.execute_batch("PRAGMA foreign_keys=OFF")?;
    conn.execute_batch(crate::database::schema::CREATE_TABLES_SQL)?;
    let mut row = super::CheckinRecord::success("fixture".into(), None, Some("4".into()));
    row.id.insert_str(0, ATTEMPT_PREFIX);
    super::insert_record(&conn, &row)?;
    for change in [
        "reward=NULL",
        "message='rewritten'",
        "balance_before=8",
        "balance_after=9",
    ] {
        let tx = conn.transaction()?;
        tx.execute_batch(&format!(
            "CREATE TRIGGER mutate AFTER UPDATE OF error_code ON checkin_records
            BEGIN UPDATE checkin_records SET {change} WHERE id=NEW.id; END"
        ))?;
        assert!(mark_refresh_failed(&tx, &row).is_err(), "{change}");
        tx.rollback()?;
        conn.query_row(
            "SELECT 1 FROM checkin_records WHERE id=?1 AND reward='4' AND message IS NULL
            AND balance_before IS NULL AND balance_after IS NULL AND error_code IS NULL",
            [&row.id],
            |_| Ok(()),
        )?;
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn follow_up_marker_is_limited_to_the_original_automatic_completion() -> Result<()> {
    let mut conn = Connection::open_in_memory()?;
    conn.execute_batch("PRAGMA foreign_keys=OFF")?;
    conn.execute_batch(crate::database::schema::CREATE_TABLES_SQL)?;
    let mut row = super::CheckinRecord::success("fixture".into(), None, Some("4".into()));
    let tx = conn.transaction()?;
    super::insert_record(&tx, &row)?;
    assert!(mark_refresh_failed(&tx, &row).is_err());
    row.id.insert_str(0, ATTEMPT_PREFIX);
    super::insert_record(&tx, &row)?;
    let mut stale = row.clone();
    stale.checked_in_at += chrono::Duration::seconds(1);
    assert!(mark_refresh_failed(&tx, &stale).is_err());
    mark_refresh_failed(&tx, &row)?;
    assert!(mark_refresh_failed(&tx, &row).is_err());
    tx.query_row("SELECT 1 FROM checkin_records WHERE id=?1 AND reward='4' AND status='success' AND error_code=?2",(&row.id,REFRESH_FAILED), |_| Ok(()))?;
    tx.rollback()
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
