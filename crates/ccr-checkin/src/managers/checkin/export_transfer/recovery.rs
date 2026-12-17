//! Restore never initializes the shared store, upgrades it or creates a key.
use super::*;
use database::repositories::checkin_repo;
use rusqlite::{Connection, OpenFlags, TransactionBehavior};

fn check_credentials(conn: &Connection, root: &Path) -> Result<()> {
    let accounts = checkin_repo::get_all_accounts(conn)?;
    if !accounts.is_empty() {
        crate::account_manager::verified_key(root, &accounts)
            .map_err(|_| ExportError::ExistingKeyUnavailable)?;
    }
    Ok(())
}

fn verified_source(point: &RecoveryPoint, root: &Path) -> Result<Connection> {
    let path = root.join("backups").join(&point.file);
    safe_target(&path).map_err(|_| ExportError::RestoreConflict)?;
    point
        .verify_file(&path)
        .map_err(|_| ExportError::RestoreConflict)?;
    let source = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| ExportError::RestoreConflict)?;
    source.execute_batch("PRAGMA trusted_schema=OFF; BEGIN")?;
    let integrity: String = source.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if integrity != "ok" {
        return Err(ExportError::RestoreConflict);
    }
    check_credentials(&source, root)?;
    Ok(source)
}

impl ExportManager {
    /// Read the last committed import's verified recovery point without opening a writer.
    pub fn latest_backup(database: &Path, root: &Path) -> Result<RecoveryPoint> {
        safe_target(database).map_err(CompatibilityError::from)?;
        safe_target(root).map_err(CompatibilityError::from)?;
        if !database.try_exists().map_err(target_io)? {
            return Err(ExportError::NoBackup);
        }
        let conn = Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let tx = conn.unchecked_transaction()?;
        database::checkin_compat::prepare_reader(&tx)?;
        let point = recovery::latest(&tx)?.ok_or(ExportError::NoBackup)?;
        point
            .verify_target(&tx)
            .map_err(|_| ExportError::RestoreConflict)?;
        check_credentials(&tx, root)?;
        verified_source(&point, root)?;
        Ok(point)
    }

    /// Revalidate under the shared write lock and atomically undo configuration changes.
    pub fn restore_file_at(
        point: &RecoveryPoint,
        database: &Path,
        root: &Path,
    ) -> Result<ImportBackup> {
        safe_target(database).map_err(CompatibilityError::from)?;
        safe_target(root).map_err(CompatibilityError::from)?;
        let mut conn = Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF")?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        database::checkin_compat::validate_writer(&tx)?;
        point
            .verify_target(&tx)
            .map_err(|_| ExportError::RestoreConflict)?;
        check_credentials(&tx, root)?;
        let source = verified_source(point, root)?;
        let file = format!("pre-restore-{}.db", uuid::Uuid::new_v4());
        let backups = root.join("backups");
        let reader = Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        database::backup::create_verified_backup(&reader, &backups.join(&file))
            .map_err(CompatibilityError::BackupFailed)?;
        drop(reader);
        point
            .restore(&tx, &source)
            .map_err(|_| ExportError::RestoreConflict)?;
        point
            .verify_file(&backups.join(&point.file))
            .map_err(|_| ExportError::RestoreConflict)?;
        check_credentials(&tx, root)?;
        tx.commit()?;
        Ok(ImportBackup {
            file,
            created_at: chrono::Utc::now(),
        })
    }
}
