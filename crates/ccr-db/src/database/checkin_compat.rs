//! Compatibility with the versioned SQLite database shared with Tauri.
use super::{backup, migrations};
use crate::core::error::{DbError, MigrationError};
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use std::path::Path;

/// Path-free display with the underlying failure available to the storage owner.
#[derive(Debug, thiserror::Error)]
pub enum CompatibilityError {
    #[error("Cannot access check-in storage")]
    Storage(#[from] DbError),
    #[error("Incompatible check-in schema")]
    Incompatible,
    #[error("Original device key required")]
    KeyUnavailable,
    #[error("Cannot verify the pre-upgrade snapshot")]
    BackupFailed(#[source] DbError),
    #[error("Check-in upgrade did not complete")]
    MigrationFailed(#[from] MigrationError),
    #[error("Check-in storage changed")]
    Conflict,
}

impl From<rusqlite::Error> for CompatibilityError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Storage(error.into())
    }
}

// 迁移表才是已发布版本的依据，旧 schema::SCHEMA_VERSION 没有随 v14 至 v18 更新。
const LAST_SUPPORTED: i64 = 18;
struct Addition {
    version: i32,
    table: &'static str,
    column: &'static str,
    default: &'static str,
    apply: fn(&Connection) -> migrations::MigrationResult<()>,
}

const ADDITIONS: &[Addition] = &[
    Addition {
        version: 2,
        table: "checkin_accounts",
        column: "extra_config",
        default: "'{}'",
        apply: migrations::run_migration_v2,
    },
    Addition {
        version: 8,
        table: "checkin_records",
        column: "error_code",
        default: "NULL",
        apply: migrations::run_migration_v8,
    },
    Addition {
        version: 15,
        table: "checkin_providers",
        column: "builtin_id",
        default: "NULL",
        apply: migrations::run_migration_v15,
    },
];

fn missing_columns(
    conn: &Connection,
    archive: bool,
) -> Result<Vec<&'static Addition>, CompatibilityError> {
    validate_writer_schema(conn)?;
    inspect_additions(conn, archive)
}

fn inspect_additions(
    conn: &Connection,
    archive: bool,
) -> Result<Vec<&'static Addition>, CompatibilityError> {
    // 仅用量归档库允许独立的旧数据导入标记。
    let version: i64 = conn.query_row(
        "SELECT coalesce(max(version),0) FROM main.migrations WHERE NOT ?1 OR version NOT IN (1001,1002)",
        [archive],
        |r| r.get(0),
    )?;
    if version > LAST_SUPPORTED {
        return Err(CompatibilityError::Incompatible);
    }
    let mut missing = Vec::new();
    for addition in ADDITIONS {
        // 读取按功能隔离。记录表损坏时账户仍可读，记录页的实际查询会返回错误。
        let (count, present): (i64, i64) = conn.query_row(
            "SELECT count(*), count(*) FILTER (WHERE name=?2) FROM pragma_table_info(?1,'main')",
            [addition.table, addition.column],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if count > 0 && present == 0 {
            let applied: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM main.migrations WHERE version=?1)",
                [addition.version],
                |r| r.get(0),
            )?;
            if applied {
                return Err(CompatibilityError::Incompatible);
            }
            missing.push(addition);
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
        return Err(
            DbError::Query("Check-in projection requires a read-only connection".into()).into(),
        );
    }
    // 预览已有读事务。其他入口也必须在同一个快照内核对列和迁移标记。
    let tx = conn
        .is_autocommit()
        .then(|| conn.unchecked_transaction())
        .transpose()?;
    for Addition {
        table,
        column,
        default,
        ..
    } in inspect_additions(conn, false)?
    {
        // 仅使用编译期白名单。临时视图只在本次只读连接存在，绝不挂到写池上。
        conn.execute_batch(&format!(
                "CREATE TEMP VIEW IF NOT EXISTS {table} AS SELECT *, {default} AS {column} FROM main.{table}"
            ))?;
    }
    if let Some(tx) = tx {
        tx.commit()?;
    }
    Ok(())
}

/// Publish an empty schema without replacing a concurrent first save.
pub fn publish_initial_schema(path: &Path) -> Result<(), CompatibilityError> {
    let parent = path
        .parent()
        .ok_or_else(|| DbError::Io("Missing database parent".into()))?;
    std::fs::create_dir_all(parent).map_err(DbError::from)?;
    let staged = tempfile::NamedTempFile::new_in(parent)
        .map_err(DbError::from)?
        .into_temp_path();
    {
        let conn = Connection::open(&staged)?;
        migrations::run_initial_migration(&conn)?;
    }
    staged
        .persist_noclobber(path)
        .map_err(|e| match e.error.kind() {
            std::io::ErrorKind::AlreadyExists => CompatibilityError::Conflict,
            _ => CompatibilityError::Storage(e.error.into()),
        })
}

/// Recheck the current schema after acquiring the import writer, before backup or mutation.
pub fn validate_import_writer(tx: &rusqlite::Transaction<'_>) -> Result<(), CompatibilityError> {
    if !missing_columns(tx, false)?.is_empty() {
        return Err(CompatibilityError::Incompatible);
    }
    Ok(())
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
    can_decrypt: impl FnMut(&str) -> bool,
) -> Result<(), CompatibilityError> {
    // 已兼容时只检查一致的读快照，不提前争抢业务写锁。
    {
        let reader = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let tx = reader.unchecked_transaction()?;
        if missing_columns(&tx, false)?.is_empty() {
            return Ok(());
        }
    }
    let writer = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    writer.busy_timeout(std::time::Duration::from_secs(5))?;
    upgrade_connection(&writer, Upgrade::Checkin(destination), can_decrypt)
}

pub(super) enum Upgrade<'a> {
    Checkin(&'a Path),
    Application,
    UsageArchive,
}

// 主库全量初始化另有 v10 删除旧余额列。原生签到单独写入时不执行它。
pub(super) fn upgrade_connection(
    writer: &Connection,
    scope: Upgrade<'_>,
    mut can_decrypt: impl FnMut(&str) -> bool,
) -> Result<(), CompatibilityError> {
    let tx = rusqlite::Transaction::new_unchecked(writer, TransactionBehavior::Immediate)?;
    // 取得跨进程写锁后重新判断。另一实例可能已经完成升级。
    let archive = matches!(scope, Upgrade::UsageArchive);
    let full = !matches!(scope, Upgrade::Checkin(_));
    if full {
        migrations::run_initial_migration(&tx)?;
    }
    let mut missing = missing_columns(&tx, archive)?;
    let rewrite_balance = full
        && !migrations::is_migration_applied(&tx, 10)?
        && migrations::table_has_column(&tx, "checkin_balances", "raw_response")?;
    if !missing.is_empty() || rewrite_balance {
        verify_and_backup(&tx, scope, &mut can_decrypt)?;
    }
    if full {
        // 旧版初始化还会为已有列补写版本号。与 DDL 共用事务并验证最终标记。
        missing = ADDITIONS.iter().collect();
        migrations::run_migration_v10(&tx)?;
    }
    if missing.is_empty() {
        return Ok(());
    }
    for addition in &missing {
        (addition.apply)(&tx)?;
    }
    for addition in missing {
        if !migrations::is_migration_applied(&tx, addition.version)? {
            return Err(MigrationError::Database(format!(
                "Missing check-in migration marker v{}",
                addition.version
            ))
            .into());
        }
    }
    if full
        && (!migrations::is_migration_applied(&tx, 10)?
            || migrations::table_has_column(&tx, "checkin_balances", "raw_response")?)
    {
        return Err(MigrationError::Database("Incomplete check-in migration v10".into()).into());
    }
    if !missing_columns(&tx, archive)?.is_empty() {
        return Err(
            MigrationError::Database("Missing check-in column after migration".into()).into(),
        );
    }
    tx.commit().map_err(MigrationError::from)?;
    Ok(())
}

fn verify_and_backup(
    tx: &Connection,
    scope: Upgrade<'_>,
    can_decrypt: &mut impl FnMut(&str) -> bool,
) -> Result<(), CompatibilityError> {
    let mut stmt = tx.prepare("SELECT cookies_json_encrypted FROM main.checkin_accounts")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        if !can_decrypt(&row.get::<_, String>(0)?) {
            return Err(CompatibilityError::KeyUnavailable);
        }
    }
    // VACUUM INTO 不可在事务内运行。写锁尚未执行 DDL，独立读连接快照包含已提交的 WAL。
    let path = Path::new(
        tx.path()
            .ok_or_else(|| DbError::Io("Missing database path".into()))?,
    );
    let destination = match scope {
        Upgrade::Checkin(backup) => backup.to_owned(),
        _ => path.with_file_name(format!("checkin-pre-{}.bak", uuid::Uuid::new_v4())),
    };
    let reader = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    backup::create_verified_backup(&reader, &destination).map_err(CompatibilityError::BackupFailed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skipped_marker_rolls_back_every_addition() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let db = root.path().join("main.db");
        let conn = Connection::open(&db)?;
        migrations::run_initial_migration(&conn)?;
        conn.execute_batch(
            "ALTER TABLE checkin_accounts DROP COLUMN extra_config;
            ALTER TABLE checkin_records DROP COLUMN error_code;
            CREATE TRIGGER skip_marker BEFORE INSERT ON migrations WHEN NEW.version=8
            BEGIN SELECT RAISE(IGNORE); END;",
        )?;
        assert!(prepare_write(&db, |_| false).is_err());
        assert!(
            conn.prepare("SELECT extra_config FROM checkin_accounts")
                .is_err()
        );
        assert!(
            conn.prepare("SELECT error_code FROM checkin_records")
                .is_err()
        );
        assert!(!migrations::is_migration_applied(&conn, 2)?);
        conn.execute_batch("DROP TRIGGER skip_marker")?;
        prepare_write(&db, |_| false)?;
        assert!(migrations::is_migration_applied(&conn, 8)?);
        Ok(())
    }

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
        assert!(matches!(
            upgrade(&db, &blocked.join("copy.bak"), |_| false),
            Err(CompatibilityError::BackupFailed(_))
        ));
        assert!(before == std::fs::read(&db)?);
        assert_eq!(std::fs::read(&blocked)?, b"untouched");
        assert!(!migrations::is_migration_applied(&conn, 2)?);
        prepare_write(&db, |_| false)?;
        assert!(migrations::is_migration_applied(&conn, 2)?);
        Ok(())
    }
}
