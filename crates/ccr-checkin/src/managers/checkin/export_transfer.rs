//! Native file transfer keeps the legacy schema and captured database/crypto owner.
use super::*;
use ccr_core::core::guarded_write;
use ccr_db::{core::error::DbError, database::checkin_compat::CompatibilityError};
use database::checkin_recovery::{self as recovery, RecoveryPoint};
use std::io::Write;
use std::sync::Arc;
#[path = "export_transfer/recovery.rs"]
mod restore;

impl From<rusqlite::Error> for ExportError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Target(error.into())
    }
}

// 同一写锁覆盖备份和全部写入。每行单独保存点，失败时只提交此前已成功的行。
fn import_rows<T>(
    tx: &mut rusqlite::Transaction<'_>,
    rows: Vec<T>,
    imported: &mut usize,
    skipped: &mut usize,
    mut write: impl FnMut(&rusqlite::Connection, T) -> Result<bool>,
) -> Result<()> {
    for row in rows {
        let savepoint = tx.savepoint()?;
        let changed = write(&savepoint, row)?;
        savepoint.commit()?;
        if changed {
            *imported += 1;
        } else {
            *skipped += 1;
        }
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub struct ImportReceipt {
    pub counts: ImportResult,
    /// No prior snapshot exists when the reviewed destination was absent.
    pub backup: Option<ImportBackup>,
}

#[derive(Clone, Debug)]
pub struct ImportBackup {
    /// Generated basename relative to the captured check-in backups directory.
    pub file: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

pub struct ImportSession {
    path: PathBuf,
    version: String,
    root: PathBuf,
    database_path: Option<PathBuf>,
    database_version: Option<String>,
    key_revision: Option<String>,
    pub preview: ImportPreviewResponse,
}
impl ImportSession {
    fn new(
        path: &Path,
        version: String,
        root: &Path,
        database: Option<&Path>,
        database_version: Option<String>,
        mut preview: ImportPreviewResponse,
    ) -> Result<Self> {
        if !preview.version_compatible {
            return Err(ExportError::VersionIncompatible(
                "Unsupported configuration version".into(),
            ));
        }
        // Imported names and IDs are user-controlled. The native panel only needs counts.
        preview.items.clear();
        Ok(Self {
            path: path.to_owned(),
            version,
            root: root.to_owned(),
            database_path: database.map(Path::to_owned),
            database_version,
            key_revision: CryptoManager::key_revision(root)
                .map_err(|_| ExportError::ExistingKeyUnavailable)?,
            preview,
        })
    }

    fn reviewed_bytes(&self) -> Result<Vec<u8>> {
        safe_file(&self.path)?;
        let bytes = read_source(&self.path).map_err(|_| ExportError::Conflict)?;
        if guarded_write::content_version_token(&bytes) != self.version {
            return Err(ExportError::Conflict);
        }
        Ok(bytes)
    }

    fn validated_source(
        &self,
        root: &Path,
        existing_accounts: &[CheckinAccount],
    ) -> Result<(ExportData, Option<CryptoManager>)> {
        let bytes = self.reviewed_bytes()?;
        let data = serde_json::from_slice(&bytes)
            .map_err(|_| ExportError::ImportFailed("Invalid configuration document".into()))?;
        let result = ExportManager::validated_native_data(root, &data, existing_accounts)?;
        self.recheck_key()?;
        Ok(result)
    }

    fn recheck_key(&self) -> Result<()> {
        if CryptoManager::key_revision(&self.root)
            .map_err(|_| ExportError::ExistingKeyUnavailable)?
            != self.key_revision
        {
            return Err(ExportError::Conflict);
        }
        Ok(())
    }

    pub fn target_missing(&self) -> bool {
        self.database_version.is_none()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}
fn read_rows(
    conn: &rusqlite::Connection,
    incoming: Option<&mut ExportData>,
) -> Result<(Vec<CheckinProvider>, Vec<CheckinAccount>)> {
    use ccr_db::database::repositories::checkin_repo;
    let tx = conn.unchecked_transaction()?;
    if tx.is_readonly("main")? {
        database::checkin_compat::prepare_reader(&tx)?;
    }
    let providers = checkin_repo::get_all_providers(&tx)?;
    let accounts = checkin_repo::get_all_accounts(&tx)?;
    if let Some(data) = incoming {
        bind_providers(data, &providers)?;
        check_links(&tx, data, &providers, &accounts)?;
    }
    tx.commit()?;
    Ok((providers, accounts))
}

fn read_target(
    path: &Path,
    data: Option<&mut ExportData>,
) -> Result<(Vec<CheckinProvider>, Vec<CheckinAccount>)> {
    let conn =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(database::checkin_compat::CompatibilityError::from)?;
    read_rows(&conn, data)
}

fn check_links(
    conn: &rusqlite::Connection,
    data: &ExportData,
    providers: &[CheckinProvider],
    accounts: &[CheckinAccount],
) -> Result<()> {
    for site in &data.providers {
        if let Some(saved) = providers.iter().find(|p| p.id == site.id) {
            if accounts
                .iter()
                .any(|a| a.provider_id == site.id && crate::access::uses_token(a))
                && !crate::access::preserves_token_site(saved, site)
            {
                return Err(ExportError::AssociationRisk);
            }
        } else if recovery::provider_linked(conn, &site.id)? {
            return Err(ExportError::AssociationRisk);
        }
    }
    for row in &data.accounts {
        // 冲突覆盖只能更新原账户，不能借用旧 ID 更换站点或用户身份。
        let unsafe_link = match accounts.iter().find(|a| a.id == row.id) {
            Some(saved) => {
                crate::access::uses_token(saved)
                    || saved.provider_id != row.provider_id
                    || saved.api_user != row.api_user
            }
            None => recovery::account_linked(conn, &row.id)?,
        };
        if unsafe_link {
            return Err(ExportError::AssociationRisk);
        }
    }
    Ok(())
}

// 先校验实际请求地址，再比较内置协议身份，避免把验证和 CDK 凭据交给不同站点。
fn validated_binding(site: &CheckinProvider) -> Result<Option<String>> {
    use crate::builtin_providers::{CatalogBinding, resolve_builtin_for_provider};
    let binding = resolve_builtin_for_provider(site);
    if CatalogBinding::inspect(site).requires_review()
        || (site.builtin_id.is_some() && binding.is_none())
        || crate::protocol::validated_origin(site).is_none()
    {
        return Err(ExportError::AssociationRisk);
    }
    Ok(binding.map(|site| site.id))
}

/// Map foreign IDs to the reviewed local provider before importing associated accounts.
fn bind_providers(data: &mut ExportData, existing: &[CheckinProvider]) -> Result<()> {
    use std::collections::{HashMap, HashSet};
    let mut aliases = HashMap::new();
    let mut targets = HashSet::new();
    let mut names = HashSet::new();
    let cache_keys = |id: &str| [id.to_owned(), crate::CheckinService::cf_cache_key(id)];
    let mut owners = HashMap::<String, usize>::new();
    for saved in existing {
        for key in cache_keys(&saved.id) {
            *owners.entry(key).or_default() += 1;
        }
    }
    for provider in &mut data.providers {
        let mut matching = existing
            .iter()
            .filter(|p| p.id == provider.id || p.name == provider.name);
        let binding = validated_binding(provider)?;
        let target = match matching.next() {
            Some(saved)
                if validated_binding(saved)? == binding
                    && crate::protocol::same_request_config(saved, provider)
                    && cache_keys(&saved.id)
                        .iter()
                        .all(|key| owners.get(key) == Some(&1)) =>
            {
                saved.id.clone()
            }
            Some(_) => return Err(ExportError::AssociationRisk),
            None => {
                // 导入前缓存可能尚为空，仍不能让两个站点共用同一个缓存键。
                if cache_keys(&provider.id)
                    .into_iter()
                    .any(|key| owners.insert(key, 1).is_some())
                {
                    return Err(ExportError::AssociationRisk);
                }
                provider.id.clone()
            }
        };
        if matching.next().is_some()
            || !targets.insert(target.clone())
            || !names.insert(provider.name.clone())
            || aliases
                .insert(provider.id.clone(), target.clone())
                .is_some()
        {
            return Err(ExportError::AssociationRisk);
        }
        provider.id = target;
    }
    let mut accounts = HashSet::new();
    for account in &mut data.accounts {
        if !accounts.insert(account.id.clone()) {
            return Err(ExportError::ImportFailed(
                "Duplicate account identity in configuration".into(),
            ));
        }
        let target = aliases
            .get(&account.provider_id)
            .ok_or(ExportError::AssociationRisk)?;
        account.provider_id.clone_from(target);
    }
    Ok(())
}

fn publish_initial_schema(database: &Path) -> Result<()> {
    database::checkin_compat::publish_initial_schema(database).map_err(|error| match error {
        database::checkin_compat::CompatibilityError::Conflict => ExportError::Conflict,
        error => error.into(),
    })?;
    Ok(())
}

fn row_version(providers: &[CheckinProvider], accounts: &[CheckinAccount]) -> Result<String> {
    let value = serde_json::to_vec(&(providers, accounts))
        .map_err(|error| CompatibilityError::Storage(error.into()))?;
    Ok(guarded_write::content_version_token(&value))
}

pub(crate) fn safe_target(path: &Path) -> std::result::Result<(), DbError> {
    safe_file(path).map_err(|_| DbError::Io("Unsupported destination path".into()))
}

fn target_io(error: std::io::Error) -> CompatibilityError {
    CompatibilityError::Storage(error.into())
}

fn safe_file(path: &Path) -> Result<()> {
    if !path.is_absolute() {
        return Err(ExportError::ImportFailed(
            "An absolute file path is required".into(),
        ));
    }
    if path.components().any(|part| {
        part == std::path::Component::ParentDir
            || matches!(part, std::path::Component::Normal(s) if s == "..")
    }) {
        return Err(ExportError::ImportFailed(
            "Parent-directory components are not supported".into(),
        ));
    }
    for component in path.ancestors() {
        if let Ok(meta) = std::fs::symlink_metadata(component) {
            let link = meta.file_type().is_symlink();
            #[cfg(windows)]
            let link = {
                use std::os::windows::fs::MetadataExt;
                link || meta.file_attributes() & 0x400 != 0
            };
            if link {
                return Err(ExportError::ImportFailed(
                    "Linked paths are not supported".into(),
                ));
            }
        }
    }
    Ok(())
}
fn read_source(path: &Path) -> Result<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|e| ExportError::ImportFailed(e.to_string()))?;
    if !file
        .metadata()
        .map_err(|e| ExportError::ImportFailed(e.to_string()))?
        .is_file()
    {
        return Err(ExportError::ImportFailed(
            "A regular configuration file is required".into(),
        ));
    }
    let mut bytes = Vec::new();
    file.take(10 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| ExportError::ImportFailed(e.to_string()))?;
    if bytes.len() > 10 * 1024 * 1024 {
        return Err(ExportError::ImportFailed("Import file is too large".into()));
    }
    Ok(bytes)
}
fn reject_unknown(raw: &serde_json::Value, known: &serde_json::Value) -> Result<()> {
    match (raw, known) {
        (serde_json::Value::Object(raw), serde_json::Value::Object(known)) => {
            for (key, value) in raw {
                if let Some(other) = known.get(key) {
                    reject_unknown(value, other)?;
                } else if !(value.is_null()
                    && known.contains_key("base_url")
                    && matches!(key.as_str(), "builtin_id" | "updated_at"))
                {
                    return Err(ExportError::ImportFailed(
                        "Unknown fields cannot be preserved by this configuration format".into(),
                    ));
                }
            }
        }
        (serde_json::Value::Array(raw), serde_json::Value::Array(known)) => {
            for (value, other) in raw.iter().zip(known) {
                reject_unknown(value, other)?;
            }
        }
        _ => {}
    }
    Ok(())
}
fn transfer_key(root: &Path, accounts: &[CheckinAccount]) -> Result<CryptoManager> {
    let key = crate::account_manager::verified_key(root, accounts)
        .map_err(|_| ExportError::ExistingKeyUnavailable)?;
    for account in accounts {
        crate::services::cdk_recharge::verify_sealed_credentials(&account.extra_config, &key)
            .map_err(|_| ExportError::ExistingKeyUnavailable)?;
    }
    Ok(key)
}

impl ExportManager {
    // 原生导入逐个验证凭据，不走旧端异机导入的重授权回退。
    fn validated_native_data(
        root: &Path,
        source: &ExportData,
        existing_accounts: &[CheckinAccount],
    ) -> Result<(ExportData, Option<CryptoManager>)> {
        Self::check_provider_fields(&source.providers)?;
        let crypto = if !existing_accounts.is_empty() {
            Some(transfer_key(root, existing_accounts)?)
        } else if source
            .accounts
            .iter()
            .any(|account| account.cookies_json_encrypted)
        {
            Some(CryptoManager::load_existing(root).map_err(|_| {
                ExportError::CryptoError(
                    "Encrypted configuration requires the matching existing crypto key".into(),
                )
            })?)
        } else {
            None
        };
        let mut data = source.clone();
        for account in &mut data.accounts {
            if account.cookies_json_encrypted {
                account.cookies_json = crypto
                    .as_ref()
                    .ok_or_else(|| ExportError::CryptoError("Matching key required".into()))?
                    .decrypt(account.cookies_json.expose())
                    .map_err(|_| {
                        ExportError::CryptoError(
                            "Configuration credentials cannot be decrypted with this device's key"
                                .into(),
                        )
                    })?;
                account.cookies_json_encrypted = false;
            }
            serde_json::from_str::<std::collections::HashMap<String, String>>(
                account.cookies_json.expose(),
            )
            .map_err(|_| {
                ExportError::ImportFailed("Each account requires a valid cookie JSON object".into())
            })?;
        }
        Self::check_account_fields(&data.accounts, None)?;
        Ok((data, crypto))
    }

    fn current_rows(
        &self,
        incoming: Option<&mut ExportData>,
    ) -> Result<(Vec<CheckinProvider>, Vec<CheckinAccount>)> {
        self.db
            .with_connection(|conn| Ok(read_rows(conn, incoming)))
            .map_err(CompatibilityError::from)?
    }

    pub fn export_file(&self, path: &Path) -> Result<()> {
        let (providers, accounts) = self.current_rows(None)?;
        Self::check_provider_fields(&providers)?;
        let key = (!accounts.is_empty())
            .then(|| transfer_key(&self.checkin_dir, &accounts))
            .transpose()?;
        let data = ExportData::new(
            providers,
            Self::encode_accounts(&accounts, &ExportOptions::default(), key.as_ref())?,
        );
        let bytes = serde_json::to_vec_pretty(&data)
            .map_err(|e| ExportError::ExportFailed(e.to_string()))?;
        self.write_new_export(path, &bytes)
    }
    pub fn export_stats_file(&self, path: &Path) -> Result<()> {
        let stats = crate::CheckinService::with_db(self.checkin_dir.clone(), self.db.clone())
            .get_today_stats()
            .map_err(|e| ExportError::ExportFailed(e.to_string()))?;
        let bytes = serde_json::to_vec_pretty(&stats)
            .map_err(|e| ExportError::ExportFailed(e.to_string()))?;
        self.write_new_export(path, &bytes)
    }
    /// Write a brand-new owner-only export file atomically without clobbering
    /// an existing destination or traversing parent-dir or linked ancestors.
    pub fn write_new_export_file(path: &Path, bytes: &[u8]) -> Result<()> {
        safe_file(path)
            .map_err(|_| ExportError::ExportFailed("Select a supported destination".into()))?;
        let parent = path
            .parent()
            .ok_or_else(|| ExportError::ExportFailed("Select a new file".into()))?;
        let mut staged = tempfile::NamedTempFile::new_in(parent)
            .map_err(|e| ExportError::ExportFailed(e.to_string()))?;
        guarded_write::restrict_owner_only(staged.path())
            .map_err(|e| ExportError::ExportFailed(e.to_string()))?;
        staged
            .write_all(bytes)
            .and_then(|_| staged.as_file().sync_all())
            .map_err(|e| ExportError::ExportFailed(e.to_string()))?;
        staged.persist_noclobber(path).map_err(|e| {
            if e.error.kind() == std::io::ErrorKind::AlreadyExists {
                ExportError::DestinationExists
            } else {
                ExportError::ExportFailed(e.error.to_string())
            }
        })?;
        Ok(())
    }
    fn write_new_export(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        Self::write_new_export_file(path, bytes)
    }
    fn read_import(path: &Path) -> Result<(ExportData, String)> {
        safe_file(path)?;
        let bytes = read_source(path)?;
        let raw: serde_json::Value = serde_json::from_slice(&bytes)
            .map_err(|_| ExportError::ImportFailed("Invalid configuration document".into()))?;
        let data: ExportData = serde_json::from_value(raw.clone())
            .map_err(|_| ExportError::ImportFailed("Invalid configuration fields".into()))?;
        let known =
            serde_json::to_value(&data).map_err(|e| ExportError::ImportFailed(e.to_string()))?;
        reject_unknown(&raw, &known)?;
        Ok((data, guarded_write::content_version_token(&bytes)))
    }

    /// Preview against the captured destination without acquiring a write pool or migrating.
    pub fn preview_file_at(path: &Path, database: &Path, root: &Path) -> Result<ImportSession> {
        safe_target(database).map_err(CompatibilityError::from)?;
        safe_target(root).map_err(CompatibilityError::from)?;
        let (mut data, version) = Self::read_import(path)?;
        let (providers, accounts, database_version) = match std::fs::metadata(database) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                bind_providers(&mut data, &[])?;
                (vec![], vec![], None)
            }
            Ok(meta) if meta.is_file() => {
                let (providers, accounts) = read_target(database, Some(&mut data))?;
                let version = row_version(&providers, &accounts)?;
                (providers, accounts, Some(version))
            }
            Ok(_) => {
                return Err(
                    CompatibilityError::Storage(DbError::Io("Not a database file".into())).into(),
                );
            }
            Err(error) => return Err(target_io(error).into()),
        };
        Self::validated_native_data(root, &data, &accounts)?;
        let preview = Self::preview_against(&data, &providers, &accounts);
        ImportSession::new(
            path,
            version,
            root,
            Some(database),
            database_version,
            preview,
        )
    }

    pub fn preview_file(&self, path: &Path) -> Result<ImportSession> {
        let (mut data, version) = Self::read_import(path)?;
        let (providers, accounts) = self.current_rows(Some(&mut data))?;
        Self::validated_native_data(&self.checkin_dir, &data, &accounts)?;
        let preview = Self::preview_against(&data, &providers, &accounts);
        ImportSession::new(
            path,
            version,
            &self.checkin_dir,
            None,
            Some(row_version(&providers, &accounts)?),
            preview,
        )
    }
    /// Admit the exact reviewed source and target before letting the caller initialize storage.
    pub fn apply_file_at(
        session: &ImportSession,
        database: &Path,
        root: &Path,
        overwrite: bool,
        open: impl FnOnce() -> Result<DbAccess>,
    ) -> Result<ImportReceipt> {
        if session.database_path.as_deref() != Some(database) || session.root != root {
            return Err(ExportError::Conflict);
        }
        safe_target(database).map_err(CompatibilityError::from)?;
        safe_target(root).map_err(CompatibilityError::from)?;
        let missing = !database.try_exists().map_err(target_io)?;
        if missing != session.target_missing() {
            return Err(ExportError::Conflict);
        }
        let expected = if missing {
            session.validated_source(root, &[])?;
            publish_initial_schema(database)?;
            row_version(&[], &[])?
        } else {
            let (providers, accounts) = read_target(database, None)?;
            session.validated_source(root, &accounts)?;
            let revision = row_version(&providers, &accounts)?;
            if Some(&revision) != session.database_version.as_ref() {
                return Err(ExportError::Conflict);
            }
            revision
        };
        Self::with_db(root, open()?).apply_reviewed(session, &expected, overwrite)
    }

    pub fn import_preview(
        &self,
        session: &Arc<ImportSession>,
        overwrite: bool,
    ) -> Result<ImportResult> {
        if session.database_path.is_some() || session.root != self.checkin_dir {
            return Err(ExportError::Conflict);
        }
        let expected = session
            .database_version
            .as_deref()
            .ok_or(ExportError::Conflict)?;
        Ok(self.apply_reviewed(session, expected, overwrite)?.counts)
    }

    fn apply_reviewed(
        &self,
        session: &ImportSession,
        expected: &str,
        overwrite: bool,
    ) -> Result<ImportReceipt> {
        self.db
            .with_connection(|conn| {
                let tx = rusqlite::Transaction::new_unchecked(
                    conn,
                    rusqlite::TransactionBehavior::Immediate,
                )?;
                Ok(self.apply_locked(
                    tx,
                    session,
                    expected,
                    overwrite,
                    database::backup::create_verified_backup,
                ))
            })
            .map_err(CompatibilityError::from)?
    }

    fn apply_locked(
        &self,
        mut tx: rusqlite::Transaction<'_>,
        session: &ImportSession,
        expected: &str,
        overwrite: bool,
        create_backup: impl FnOnce(&rusqlite::Connection, &Path) -> std::result::Result<(), DbError>,
    ) -> Result<ImportReceipt> {
        use ccr_db::database::repositories::checkin_repo;
        let path = PathBuf::from(tx.path().ok_or(ExportError::Conflict)?);
        if let Some(database) = &session.database_path
            && path.canonicalize().map_err(target_io)?
                != database.canonicalize().map_err(target_io)?
        {
            return Err(ExportError::Conflict);
        }
        database::checkin_compat::validate_writer(&tx)?;
        let providers = checkin_repo::get_all_providers(&tx)?;
        let accounts = checkin_repo::get_all_accounts(&tx)?;
        if row_version(&providers, &accounts)? != expected {
            return Err(ExportError::Conflict);
        }
        let (mut validated, key) = session.validated_source(&self.checkin_dir, &accounts)?;
        bind_providers(&mut validated, &providers)?;
        check_links(&tx, &validated, &providers, &accounts)?;
        let (backup, digest) = if session.target_missing() {
            (None, None)
        } else {
            let backups = self.checkin_dir.join("backups");
            safe_target(&backups).map_err(CompatibilityError::BackupFailed)?;
            std::fs::create_dir_all(&backups)
                .map_err(|error| CompatibilityError::BackupFailed(error.into()))?;
            let file = format!("pre-import-{}.db", uuid::Uuid::new_v4());
            // VACUUM INTO 需要独立读连接，写事务尚未改动目标库。
            let reader = rusqlite::Connection::open_with_flags(
                path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .map_err(|error| CompatibilityError::BackupFailed(error.into()))?;
            create_backup(&reader, &backups.join(&file))
                .map_err(CompatibilityError::BackupFailed)?;
            let digest = recovery::checksum(&backups.join(&file))
                .map_err(CompatibilityError::BackupFailed)?;
            (
                Some(ImportBackup {
                    file,
                    created_at: chrono::Utc::now(),
                }),
                Some(digest),
            )
        };
        // 没有成功提交的事务一律报告零行，保留已验证的备份和具体失败原因。
        let uncommitted = |source| ExportError::PartialImport {
            receipt: Box::new(ImportReceipt {
                counts: ImportResult::failure("Import stopped"),
                backup: backup.clone(),
            }),
            source: Box::new(source),
        };
        session.reviewed_bytes().map_err(&uncommitted)?;
        session.recheck_key().map_err(&uncommitted)?;
        let key = match key {
            Some(key) => key,
            None if session.key_revision.is_some() => {
                CryptoManager::load_existing(&self.checkin_dir)
                    .map_err(|_| uncommitted(ExportError::ExistingKeyUnavailable))?
            }
            None => CryptoManager::new(&self.checkin_dir)
                .map_err(|error| match error {
                    crate::CryptoError::DirectoryError(_)
                    | crate::CryptoError::KeyWriteError(_) => ExportError::Target(
                        CompatibilityError::Storage(DbError::Io("Cannot save device key".into())),
                    ),
                    _ => ExportError::ExistingKeyUnavailable,
                })
                .map_err(&uncommitted)?,
        };
        let mut counts = ImportResult::success("导入完成");
        let result = import_rows(
            &mut tx,
            validated.providers,
            &mut counts.providers_imported,
            &mut counts.providers_skipped,
            |conn, row| {
                ProviderManager::import_one(conn, &providers, row, overwrite)
                    .map_err(|error| ExportError::ProviderError(error.to_string()))
            },
        )
        .and_then(|_| {
            import_rows(
                &mut tx,
                validated.accounts,
                &mut counts.accounts_imported,
                &mut counts.accounts_skipped,
                |conn, row| {
                    let encrypted = key
                        .encrypt(row.cookies_json.expose())
                        .map_err(|error| ExportError::CryptoError(error.to_string()))?;
                    AccountManager::import_one(conn, Self::import_row(row, encrypted), overwrite)
                        .map_err(|error| ExportError::AccountError(error.to_string()))
                },
            )
        });
        if !key.still_current() {
            return Err(uncommitted(ExportError::ExistingKeyUnavailable));
        }
        if counts.providers_imported + counts.accounts_imported > 0
            && let (Some(snapshot), Some(digest)) = (&backup, &digest)
        {
            recovery::remember(&tx, &snapshot.file, snapshot.created_at, digest)
                .map_err(|error| uncommitted(error.into()))?;
        }
        tx.commit().map_err(|error| uncommitted(error.into()))?;
        let mut receipt = ImportReceipt { counts, backup };
        if let Err(source) = result {
            receipt.counts.success = false;
            receipt.counts.message = "Import stopped".into();
            return Err(ExportError::PartialImport {
                receipt: Box::new(receipt),
                source: Box::new(source),
            });
        }
        Ok(receipt)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
#[path = "export_transfer/tests.rs"]
mod tests;
