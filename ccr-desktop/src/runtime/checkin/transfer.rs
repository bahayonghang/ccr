//! A preview belongs to its reader. Only an explicit apply enters writable storage.
use super::*;
use ccr_checkin::ExportManager;
use ccr_checkin::managers::checkin::export_manager::{ExportError, ImportSession};
use database::checkin_recovery::RecoveryPoint;

pub(super) struct TransferPaths {
    pub(super) database: PathBuf,
    pub(super) crypto: PathBuf,
    pub(super) locks: Option<PathBuf>,
}

impl TransferPaths {
    pub(super) fn capture(source: &ConfigSource) -> Result<Self, OperationError> {
        Ok(match source {
            ConfigSource::Local => Self {
                database: database::ui_database_path().map_err(|_| OperationError::Storage)?,
                crypto: CheckinService::default_checkin_dir()
                    .map_err(|_| OperationError::Storage)?,
                locks: None,
            },
            ConfigSource::Benchmark(layout) => Self {
                database: layout.path("ui/ccr-ui.db"),
                crypto: layout.path("crypto/checkin"),
                locks: Some(layout.path("locks")),
            },
            ConfigSource::Fixture { registry, .. } => {
                if !registry.is_absolute() {
                    return Err(OperationError::FixturePath);
                }
                let root = registry
                    .parent()
                    .ok_or(OperationError::FixturePath)?
                    .canonicalize()
                    .map_err(|_| OperationError::Storage)?;
                let database = root.join("checkin.db");
                let crypto = root.join("checkin-crypto");
                let locks = root.join("checkin-locks");
                for path in [&database, &crypto, &locks] {
                    reject_links(path)?;
                }
                Self {
                    database,
                    crypto,
                    locks: Some(locks),
                }
            }
        })
    }
}

pub(super) fn existing_export_storage(source: &ConfigSource) -> Result<Storage, OperationError> {
    let paths = TransferPaths::capture(source)?;
    if !paths.database.is_file() {
        return Err(OperationError::Storage);
    }
    let pool = ccr_core::core::sqlite::open_read_only_sqlite_pool(&paths.database)
        .map_err(|_| OperationError::Storage)?;
    {
        let conn = pool.get().map_err(|_| OperationError::Storage)?;
        database::checkin_compat::prepare_reader(&conn).map_err(OperationError::from)?;
    }
    Ok(Storage {
        db: DbAccess::Pool(pool),
        crypto: paths.crypto,
        locks: paths.locks,
    })
}

pub(super) fn write_csv_export(
    source: &ConfigSource,
    path: &Path,
    csv: &str,
) -> Result<(), OperationError> {
    extended::validate_transfer_path(source, path)?;
    ExportManager::write_new_export_file(path, csv.as_bytes()).map_err(extended::import_error)
}

impl Services {
    fn read_transfer<T: Send + Sync + 'static>(
        &self,
        key: RequestKey,
        read: impl FnOnce(&ConfigSource, TransferPaths) -> Result<T, OperationError> + Send + 'static,
    ) -> Result<TaskSubscription<Arc<T>, OperationError>, AdmissionError> {
        let source = self.source.clone();
        let local = EnvironmentPolicy::Independent
            .admit(&key.environment)
            .is_ok();
        self.executor.read(key, move |cancel, _| {
            if !local {
                return Err(OperationError::Unsupported);
            }
            if cancel.is_cancelled() {
                return Err(OperationError::Interrupted);
            }
            let target = TransferPaths::capture(&source)?;
            read(&source, target).map(Arc::new)
        })
    }

    pub fn checkin_backup_preview(
        &self,
        key: RequestKey,
    ) -> Result<TaskSubscription<Arc<RecoveryPoint>, OperationError>, AdmissionError> {
        self.read_transfer(key, |_, target| {
            ExportManager::latest_backup(&target.database, &target.crypto)
                .map_err(extended::import_error)
        })
    }

    pub fn checkin_import_preview(
        &self,
        key: RequestKey,
        path: PathBuf,
    ) -> Result<TaskSubscription<Arc<ImportSession>, OperationError>, AdmissionError> {
        self.read_transfer(key, move |source, target| {
            extended::validate_transfer_path(source, &path)?;
            ExportManager::preview_file_at(&path, &target.database, &target.crypto)
                .map_err(extended::import_error)
        })
    }
}

pub(super) fn restore(
    source: &ConfigSource,
    point: &RecoveryPoint,
) -> Result<ExtendedReport, OperationError> {
    let target = TransferPaths::capture(source)?;
    let rollback = ExportManager::restore_file_at(point, &target.database, &target.crypto)
        .map_err(extended::import_error)?;
    Ok(ExtendedReport::Restored {
        source: point.file.clone(),
        rollback,
    })
}

impl CheckinOperations {
    pub(super) fn commit_transfer(
        &self,
        source: &ConfigSource,
        session: &ImportSession,
        overwrite: bool,
    ) -> Result<ExtendedReport, OperationError> {
        extended::validate_transfer_path(source, session.path())?;
        let target = TransferPaths::capture(source)?;
        let mut admission_error = None;
        let mut apply = || {
            ExportManager::apply_file_at(
                session,
                &target.database,
                &target.crypto,
                overwrite,
                || {
                    self.storage(source).map(|s| s.db).map_err(|error| {
                        admission_error = Some(error);
                        ExportError::ImportFailed("Cannot open captured storage".into())
                    })
                },
            )
        };
        let result = match target.locks {
            Some(ref locks) => {
                ccr_core::core::LockManager::with_scoped_directory(locks, || Ok(apply()))
                    .map_err(|_| OperationError::Storage)?
            }
            None => apply(),
        };
        match result {
            Ok(receipt) => Ok(ExtendedReport::Imported(receipt)),
            Err(ExportError::PartialImport { receipt, source }) => {
                self.state
                    .lock()
                    .map_err(|_| OperationError::Storage)?
                    .extended = Some(Arc::new(ExtendedReport::Imported(*receipt)));
                Err(extended::import_error(*source))
            }
            Err(error) => Err(admission_error.unwrap_or_else(|| extended::import_error(error))),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn write_csv_export_is_noclobber_and_rejects_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        let root = sub.canonicalize().unwrap();
        let source = ConfigSource::Fixture {
            profiles: root.join("profiles.toml"),
            registry: root.join("registry.toml"),
            delay: std::time::Duration::ZERO,
        };
        let target = root.join("records.csv");
        assert_eq!(write_csv_export(&source, &target, "a,b\n1,2\n"), Ok(()));
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "a,b\n1,2\n");
        assert_eq!(
            write_csv_export(&source, &target, "overwrite"),
            Err(OperationError::ExportDestinationExists)
        );
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "a,b\n1,2\n");
        assert!(write_csv_export(&source, &root.join("..").join("escape.csv"), "x").is_err());
        assert!(
            write_csv_export(
                &ConfigSource::Local,
                &sub.join("..").join("escape.csv"),
                "x"
            )
            .is_err()
        );
        let mut verbatim_parent = root.into_os_string();
        verbatim_parent.push(format!("{0}..{0}escape2.csv", std::path::MAIN_SEPARATOR));
        assert!(
            write_csv_export(&ConfigSource::Local, &PathBuf::from(verbatim_parent), "x").is_err()
        );
    }
}
