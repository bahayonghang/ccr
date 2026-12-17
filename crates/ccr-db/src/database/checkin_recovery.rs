//! Recover only the configuration changed by the latest committed native import.

use super::checkin_compat::CompatibilityError as Error;
use crate::core::error::DbError;
use chrono::{DateTime, Utc};
use rusqlite::{
    Connection, OptionalExtension, Transaction, params, params_from_iter, types::Value,
};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, io::Read, path::Path};

/// Check links without loading credential values, including expired cache entries.
pub fn provider_linked(conn: &Connection, id: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM checkin_waf_cookies WHERE provider_id IN (?1, ?2))
                    OR EXISTS(SELECT 1 FROM checkin_accounts WHERE provider_id=?1)",
        params![id, super::repositories::checkin_repo::cf_cache_key(id)],
        |r| r.get(0),
    )
}

/// Account history belongs to its original identity, even when the account was deleted.
pub fn account_linked(conn: &Connection, id: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM checkin_records WHERE account_id=?1)
                    OR EXISTS(SELECT 1 FROM checkin_balances WHERE account_id=?1)",
        [id],
        |r| r.get(0),
    )
}

/// Opaque identity persisted in the same transaction as the successful import rows.
#[derive(Clone, PartialEq, Eq)]
pub struct RecoveryPoint {
    pub file: String,
    pub created_at: DateTime<Utc>,
    checksum: String,
    after: String,
}

/// Missing storage and databases without an import receipt need no initialization.
pub fn latest(conn: &Connection) -> Result<Option<RecoveryPoint>, Error> {
    let available: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM main.sqlite_schema WHERE type='table' AND name='checkin_import_recovery')",
        [], |r| r.get(0))?;
    if !available {
        return Ok(None);
    }
    let item = conn.query_row(
        "SELECT file,created_at,checksum,after_version FROM main.checkin_import_recovery WHERE slot=1",
        [],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get(2)?, r.get(3)?)),
    ).optional()?;
    let Some((file, time, checksum, after)) = item else {
        return Ok(None);
    };
    let id = file
        .strip_prefix("pre-import-")
        .and_then(|s| s.strip_suffix(".db"))
        .and_then(|s| uuid::Uuid::parse_str(s).ok())
        .ok_or(Error::Conflict)?;
    if file != format!("pre-import-{id}.db") {
        return Err(Error::Conflict);
    }
    let created_at = time.parse().map_err(|_| Error::Conflict)?;
    Ok(Some(RecoveryPoint {
        file,
        created_at,
        checksum,
        after,
    }))
}

/// Hash the complete verified SQLite file without loading the shared database into memory.
pub fn checksum(path: &Path) -> Result<String, DbError> {
    let mut file = std::fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buf = [0u8; 16384];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hex_digest(hash))
}

fn hex_digest(hash: Sha256) -> String {
    hash.finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Keep the receipt local to its database. Never copy the key or credentials into it.
pub fn remember(
    tx: &Transaction<'_>,
    file: &str,
    created: DateTime<Utc>,
    digest: &str,
) -> Result<(), Error> {
    let after = Config::read(tx)?.version();
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS main.checkin_import_recovery(
        slot INTEGER PRIMARY KEY CHECK(slot=1), file TEXT NOT NULL, created_at TEXT NOT NULL,
        checksum TEXT NOT NULL, after_version TEXT NOT NULL)",
    )?;
    let changed = tx.execute(
        "INSERT INTO main.checkin_import_recovery VALUES(1,?1,?2,?3,?4)
         ON CONFLICT(slot) DO UPDATE SET file=excluded.file,created_at=excluded.created_at,
         checksum=excluded.checksum,after_version=excluded.after_version",
        params![file, created.to_rfc3339(), digest, after],
    )?;
    if changed != 1 {
        return Err(Error::Conflict);
    }
    Ok(())
}

// 直接比较和恢复 SQLite 原值，避免旧时间戳格式和额外字段经过模型映射后丢失。
type Rows = BTreeMap<String, Vec<Value>>;
struct Config {
    providers: Rows,
    accounts: Rows,
}
const PROVIDERS: &str = "id,name,base_url,checkin_path,balance_path,user_info_path,auth_header,auth_prefix,enabled,created_at,updated_at,builtin_id";
const ACCOUNTS: &str = "id,provider_id,name,cookies_json_encrypted,api_user,enabled,created_at,updated_at,last_checkin_at,last_balance_check_at,extra_config";

impl Config {
    fn read(conn: &Connection) -> Result<Self, Error> {
        let rows = |table: &str, fields: &str| -> Result<Rows, Error> {
            let mut stmt = conn.prepare(&format!("SELECT {fields} FROM main.{table}"))?;
            // 遇到未知列不能删除对应行。
            if conn
                .prepare(&format!("SELECT * FROM main.{table}"))?
                .column_count()
                != stmt.column_count()
            {
                return Err(Error::Incompatible);
            }
            let cols = stmt.column_count();
            let mut out = Rows::new();
            let mut cursor = stmt.query([])?;
            while let Some(row) = cursor.next()? {
                let id = row.get::<_, String>(0)?;
                let values = (0..cols)
                    .map(|i| row.get(i))
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                if out.insert(id, values).is_some() {
                    return Err(Error::Conflict);
                }
            }
            Ok(out)
        };
        Ok(Self {
            providers: rows("checkin_providers", PROVIDERS)?,
            accounts: rows("checkin_accounts", ACCOUNTS)?,
        })
    }

    fn version(&self) -> String {
        let mut hash = Sha256::new();
        for rows in [&self.providers, &self.accounts] {
            hash.update((rows.len() as u64).to_le_bytes());
            for value in rows.values().flatten() {
                hash.update([value.data_type() as u8]);
                match value {
                    Value::Null => {}
                    Value::Integer(v) => hash.update(v.to_le_bytes()),
                    Value::Real(v) => hash.update(v.to_le_bytes()),
                    Value::Text(s) => {
                        hash.update((s.len() as u64).to_le_bytes());
                        hash.update(s.as_bytes());
                    }
                    Value::Blob(b) => {
                        hash.update((b.len() as u64).to_le_bytes());
                        hash.update(b);
                    }
                }
            }
        }
        hex_digest(hash)
    }
}

impl RecoveryPoint {
    /// Reject modified snapshots including companion journals not covered by the receipt.
    pub fn verify_file(&self, path: &Path) -> Result<(), Error> {
        for suffix in ["-wal", "-journal", "-shm"] {
            if path
                .with_file_name(format!("{}{suffix}", self.file))
                .try_exists()
                .map_err(DbError::from)?
            {
                return Err(Error::Conflict);
            }
        }
        if checksum(path).map_err(Error::BackupFailed)? != self.checksum {
            return Err(Error::Conflict);
        }
        Ok(())
    }

    /// Recheck the marker and exact committed configuration inside the caller's snapshot.
    pub fn verify_target(&self, conn: &Connection) -> Result<(), Error> {
        if latest(conn)?.as_ref() != Some(self) || Config::read(conn)?.version() != self.after {
            return Err(Error::Conflict);
        }
        Ok(())
    }

    /// Restore changed configuration rows only, consuming the marker on commit.
    pub fn restore(&self, tx: &Transaction<'_>, source: &Connection) -> Result<(), Error> {
        self.verify_target(tx)?;
        let before = Config::read(source)?;
        let current = Config::read(tx)?;
        let start = tx.total_changes();
        let mut expected = 0;
        for (table, fields, prior, now) in [
            (
                "checkin_accounts",
                ACCOUNTS,
                &before.accounts,
                &current.accounts,
            ),
            (
                "checkin_providers",
                PROVIDERS,
                &before.providers,
                &current.providers,
            ),
        ] {
            let sets = fields
                .split(',')
                .enumerate()
                .skip(1)
                .map(|(i, name)| format!("{name}=?{}", i + 1))
                .collect::<Vec<_>>()
                .join(",");
            let mut update = tx.prepare(&format!("UPDATE main.{table} SET {sets} WHERE id=?1"))?;
            let mut delete = tx.prepare(&format!("DELETE FROM main.{table} WHERE id=?1"))?;
            for (id, row) in now {
                let changed = match prior.get(id) {
                    Some(old) if old == row => continue,
                    Some(old) => {
                        // 调整归属后新增的流水不能挪回原账户。
                        if table == "checkin_accounts"
                            && (old[1] != row[1] || old[4] != row[4])
                            && account_linked(tx, id)?
                        {
                            return Err(Error::Conflict);
                        }
                        update.execute(params_from_iter(old))?
                    }
                    None => {
                        let linked = if table == "checkin_accounts" {
                            account_linked(tx, id)?
                        } else {
                            provider_linked(tx, id)?
                        };
                        if linked {
                            return Err(Error::Conflict);
                        }
                        delete.execute([id])?
                    }
                };
                if changed != 1 {
                    return Err(Error::Conflict);
                }
                expected += 1;
            }
        }
        // 连带写入（触发器、外键级联）或结果不一致时，由外层事务整体回滚。
        if tx.execute("DELETE FROM main.checkin_import_recovery WHERE slot=1", [])? != 1
            || tx.total_changes() != start + expected + 1
            || Config::read(tx)?.version() != before.version()
        {
            return Err(Error::Conflict);
        }
        Ok(())
    }
}
