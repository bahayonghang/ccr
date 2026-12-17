//! Compatibility with the versioned SQLite database shared with Tauri.
use super::{backup, migrations};
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use std::path::Path;

/// Safe, path-free failures for the native check-in adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompatibilityError {
    Storage,
    Incompatible,
    KeyUnavailable,
    BackupFailed,
    MigrationFailed,
    Conflict,
}

impl From<rusqlite::Error> for CompatibilityError {
    fn from(_: rusqlite::Error) -> Self {
        Self::Storage
    }
}

// 迁移表才是已发布版本的依据，旧 schema::SCHEMA_VERSION 没有随 v14 至 v18 更新。
const LAST_SUPPORTED: i64 = 18;
const ADDITIONS: [(i64, &str, &str, &str); 3] = [
    (2, "checkin_accounts", "extra_config", "'{}'"),
    (8, "checkin_records", "error_code", "NULL"),
    (15, "checkin_providers", "builtin_id", "NULL"),
];

fn missing_columns(conn: &Connection) -> Result<Vec<i64>, CompatibilityError> {
    validate_writer_schema(conn)?;
    inspect_additions(conn)
}

fn inspect_additions(conn: &Connection) -> Result<Vec<i64>, CompatibilityError> {
    let version: i64 = conn.query_row(
        "SELECT coalesce(max(version),0) FROM main.migrations",
        [],
        |r| r.get(0),
    )?;
    if version > LAST_SUPPORTED {
        return Err(CompatibilityError::Incompatible);
    }
    let mut missing = Vec::new();
    for (version, table, column, _) in ADDITIONS {
        // 读取按功能隔离。记录表损坏时账户仍可读，记录页的实际查询会返回错误。
        let (count, present): (i64, i64) = conn.query_row(
            "SELECT count(*), count(*) FILTER (WHERE name=?2) FROM pragma_table_info(?1,'main')",
            [table, column],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if count > 0 && present == 0 {
            let applied: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM main.migrations WHERE version=?1)",
                [version],
                |r| r.get(0),
            )?;
            if applied {
                return Err(CompatibilityError::Incompatible);
            }
            missing.push(version);
        }
    }
    Ok(missing)
}

fn validate_writer_schema(conn: &Connection) -> Result<(), CompatibilityError> {
    // 不接纳缺表、同名视图或无法识别的必需列，避免将损坏的库升级为“空库”。
    for table in [
        "checkin_accounts",
        "checkin_providers",
        "checkin_records",
        "checkin_balances",
        "checkin_waf_cookies",
        "migrations",
    ] {
        let valid: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM main.sqlite_schema WHERE type='table' AND name=?1)",
            [table],
            |r| r.get(0),
        )?;
        if !valid {
            return Err(CompatibilityError::Incompatible);
        }
    }
    conn.prepare("SELECT a.id,a.provider_id,a.name,a.cookies_json_encrypted,a.api_user,a.enabled,a.created_at,a.updated_at,a.last_checkin_at,a.last_balance_check_at,
        p.id,p.name,p.base_url,p.checkin_path,p.balance_path,p.user_info_path,p.auth_header,p.auth_prefix,p.enabled,p.created_at,p.updated_at,
        r.id,r.account_id,r.status,r.message,r.reward,r.balance_before,r.balance_after,r.checked_in_at,
        b.id,b.account_id,b.total_quota,b.used_quota,b.remaining_quota,b.currency,b.recorded_at,
        w.provider_id,w.cookies_json,w.fetched_at,w.expires_at
        FROM main.checkin_accounts a, main.checkin_providers p, main.checkin_records r, main.checkin_balances b, main.checkin_waf_cookies w LIMIT 0")
        .map_err(|_| CompatibilityError::Incompatible)?;
    Ok(())
}

/// Project additive columns on a short-lived read-only connection. Nothing is
/// written to the shared schema and legacy provider IDs remain absent.
pub fn prepare_reader(conn: &Connection) -> Result<(), CompatibilityError> {
    if !conn.is_readonly("main")? {
        return Err(CompatibilityError::Storage);
    }
    let missing = inspect_additions(conn)?;
    for (version, table, column, default) in ADDITIONS {
        if missing.contains(&version) {
            // 仅使用编译期白名单。临时视图只在本次只读连接存在，绝不挂到写池上。
            conn.execute_batch(&format!(
                "CREATE TEMP VIEW IF NOT EXISTS {table} AS SELECT *, {default} AS {column} FROM main.{table}"
            ))?;
        }
    }
    Ok(())
}

/// Publish an empty schema without replacing a concurrent first save.
pub fn publish_initial_schema(path: &Path) -> Result<(), CompatibilityError> {
    let parent = path.parent().ok_or(CompatibilityError::Storage)?;
    std::fs::create_dir_all(parent).map_err(|_| CompatibilityError::Storage)?;
    let staged = tempfile::NamedTempFile::new_in(parent)
        .map_err(|_| CompatibilityError::Storage)?
        .into_temp_path();
    {
        let conn = Connection::open(&staged)?;
        migrations::run_initial_migration(&conn).map_err(|_| CompatibilityError::Storage)?;
    }
    staged
        .persist_noclobber(path)
        .map_err(|e| match e.error.kind() {
            std::io::ErrorKind::AlreadyExists => CompatibilityError::Conflict,
            _ => CompatibilityError::Storage,
        })
}

/// Upgrade only the additive check-in columns. Never run unrelated application
/// migrations or remove legacy fields. The verifier must not initialize keys.
pub fn prepare_write(
    path: &Path,
    can_decrypt: impl FnMut(&str) -> bool,
) -> Result<(), CompatibilityError> {
    let destination = path.with_file_name(format!("checkin-pre-{}.bak", uuid::Uuid::new_v4()));
    upgrade(path, &destination, can_decrypt)
}

fn upgrade(
    path: &Path,
    destination: &Path,
    mut can_decrypt: impl FnMut(&str) -> bool,
) -> Result<(), CompatibilityError> {
    let reader = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    if missing_columns(&reader)?.is_empty() {
        return Ok(());
    }
    let mut writer = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    writer.busy_timeout(std::time::Duration::from_secs(5))?;
    let tx = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // 取得跨进程写锁后重新判断。另一实例可能已经完成升级。
    let missing = missing_columns(&tx)?;
    if missing.is_empty() {
        return Ok(());
    }
    {
        let mut stmt = tx.prepare("SELECT cookies_json_encrypted FROM main.checkin_accounts")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            if !can_decrypt(&row.get::<_, String>(0)?) {
                return Err(CompatibilityError::KeyUnavailable);
            }
        }
    }
    // VACUUM INTO 不可在事务内运行。写锁尚未执行 DDL，独立读连接快照包含已提交的 WAL。
    backup::create_verified_backup(&reader, destination)
        .map_err(|_| CompatibilityError::BackupFailed)?;
    for version in missing {
        match version {
            2 => migrations::run_migration_v2(&tx),
            8 => migrations::run_migration_v8(&tx),
            15 => migrations::run_migration_v15(&tx),
            _ => return Err(CompatibilityError::Incompatible),
        }
        .map_err(|_| CompatibilityError::MigrationFailed)?;
    }
    if !missing_columns(&tx)
        .map_err(|_| CompatibilityError::MigrationFailed)?
        .is_empty()
    {
        return Err(CompatibilityError::MigrationFailed);
    }
    tx.commit().map_err(|_| CompatibilityError::MigrationFailed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_io_failure_stops_before_the_first_alter() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let db = root.path().join("main.db");
        let conn = Connection::open(&db)?;
        migrations::run_initial_migration(&conn)?;
        conn.execute_batch("ALTER TABLE checkin_accounts DROP COLUMN extra_config")?;
        let before = std::fs::read(&db)?;
        let blocked = root.path().join("not-a-directory");
        std::fs::write(&blocked, b"untouched")?;
        assert_eq!(
            upgrade(&db, &blocked.join("copy.bak"), |_| false),
            Err(CompatibilityError::BackupFailed)
        );
        assert!(before == std::fs::read(&db)?);
        assert_eq!(std::fs::read(&blocked)?, b"untouched");
        assert!(!migrations::is_migration_applied(&conn, 2)?);
        assert_eq!(prepare_write(&db, |_| false), Ok(()));
        assert!(migrations::is_migration_applied(&conn, 2)?);
        Ok(())
    }
}
