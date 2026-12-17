use super::*;
use ccr_core::Secret;
use ccr_db::{
    database::{self, DbAccess},
    models::checkin::{CreateAccountRequest, CreateProviderRequest, UpdateAccountRequest},
};
fn apply(
    session: &ImportSession,
    db: &Path,
    crypto: &Path,
    overwrite: bool,
    open: impl FnOnce() -> Result<DbAccess>,
) -> Result<ImportReceipt> {
    ccr_core::core::LockManager::with_scoped_directory(&crypto.join("test-locks"), || {
        Ok(ExportManager::apply_file_at(
            session, db, crypto, overwrite, open,
        ))
    })
    .unwrap()
}

#[test]
fn preview_and_apply_report_target_and_backup_failures_separately() {
    use database::checkin_compat::CompatibilityError;
    let root = tempfile::tempdir().unwrap();
    let db = root.path().join("checkin.db");
    let crypto = root.path().join("crypto");
    let source = root.path().join("source.json");
    let data = ExportData::new(
        vec![CheckinProvider::new(
            "Test".into(),
            "https://site.invalid".into(),
        )],
        vec![],
    );
    std::fs::write(&source, serde_json::to_vec(&data).unwrap()).unwrap();
    assert!(matches!(
        ExportManager::preview_file_at(&source, root.path(), &crypto),
        Err(ExportError::Target(CompatibilityError::Storage(_)))
    ));
    let pool = database::create_pool(&db, None).unwrap();
    let conn = pool.get().unwrap();
    conn.execute_batch(database::schema::CREATE_TABLES_SQL)
        .unwrap();
    let session = ExportManager::preview_file_at(&source, &db, &crypto).unwrap();
    std::fs::create_dir(&crypto).unwrap();
    std::fs::write(crypto.join("backups"), b"occupied").unwrap();
    assert!(matches!(
        apply(&session, &db, &crypto, false, || Ok(DbAccess::Pool(
            pool.clone()
        ))),
        Err(ExportError::Target(CompatibilityError::BackupFailed(_)))
    ));
    assert!(
        database::repositories::checkin_repo::get_all_providers(&conn)
            .unwrap()
            .is_empty()
    );
    assert_eq!(std::fs::read(crypto.join("backups")).unwrap(), b"occupied");
    assert!(!crypto.join("crypto.key").exists());
}

#[test]
fn preview_without_database_leaves_target_absent_and_binds_its_identity() {
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("destination");
    let db = target.join("db/checkin.db");
    let crypto = target.join("crypto");
    let source = root.path().join("source.json");
    let provider = crate::models::checkin::CheckinProvider::new(
        "Example".into(),
        "https://example.invalid".into(),
    );
    let data = ExportData::new(vec![provider], vec![]);
    std::fs::write(&source, serde_json::to_vec(&data).unwrap()).unwrap();
    let session = ExportManager::preview_file_at(&source, &db, &crypto).unwrap();
    assert!(session.target_missing());
    assert_eq!(session.preview.new_providers, 1);
    drop(session);
    assert!(!target.exists());
}

#[test]
fn confirmed_import_checks_target_and_source_before_initializing_and_reports_backup() {
    let root = tempfile::tempdir().unwrap();
    let db = root.path().join("db/checkin.db");
    let crypto = root.path().join("crypto");
    let source = root.path().join("source.json");
    let data = ExportData::new(
        vec![CheckinProvider::new(
            "Example".into(),
            "https://example.invalid".into(),
        )],
        vec![],
    );
    let bytes = serde_json::to_vec(&data).unwrap();
    std::fs::write(&source, &bytes).unwrap();
    let session = ExportManager::preview_file_at(&source, &db, &crypto).unwrap();
    let never_open = || panic!("stale input cannot initialize a database");
    assert!(matches!(
        apply(&session, &db, &root.path().join("other"), false, never_open),
        Err(ExportError::Conflict)
    ));
    assert!(matches!(
        apply(
            &session,
            &root.path().join("other.db"),
            &crypto,
            false,
            never_open
        ),
        Err(ExportError::Conflict)
    ));
    std::fs::write(&source, b"{}").unwrap();
    assert!(matches!(
        apply(&session, &db, &crypto, false, never_open),
        Err(ExportError::Conflict)
    ));
    assert!(!db.exists());
    std::fs::write(&source, &bytes).unwrap();
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    std::fs::File::create_new(&db).unwrap();
    assert!(matches!(
        apply(&session, &db, &crypto, false, never_open),
        Err(ExportError::Conflict)
    ));
    std::fs::remove_file(&db).unwrap();
    let open = || {
        let pool = database::create_pool(&db, None).unwrap();
        pool.get()
            .unwrap()
            .execute_batch(database::schema::CREATE_TABLES_SQL)
            .unwrap();
        Ok(DbAccess::Pool(pool))
    };
    assert!(!crypto.join("crypto.key").exists());
    let result = apply(&session, &db, &crypto, false, open).unwrap();
    assert_eq!(result.counts.providers_imported, 1);
    assert!(crypto.join("crypto.key").is_file());
    assert!(!crypto.join("backups").exists());
    assert!(result.backup.is_none());
    let reviewed = ExportManager::preview_file_at(&source, &db, &crypto).unwrap();
    assert!(!reviewed.target_missing());
    assert_eq!(reviewed.preview.conflicting_providers, 1);
    assert_eq!(
        apply(&reviewed, &db, &crypto, false, open)
            .unwrap()
            .counts
            .providers_skipped,
        1
    );
    assert_eq!(
        apply(&reviewed, &db, &crypto, true, open)
            .unwrap()
            .counts
            .providers_imported,
        1
    );
}

#[test]
fn first_import_open_failure_can_be_previewed_and_retried() {
    let root = tempfile::tempdir().unwrap();
    let db = root.path().join("db/checkin.db");
    let crypto = root.path().join("crypto");
    let source = root.path().join("config.json");
    std::fs::write(
        &source,
        serde_json::to_vec(&ExportData::new(vec![], vec![])).unwrap(),
    )
    .unwrap();
    let preview = ExportManager::preview_file_at(&source, &db, &crypto).unwrap();
    assert!(
        apply(&preview, &db, &crypto, false, || Err(
            ExportError::ImportFailed("fixture open failure".into())
        ))
        .is_err()
    );
    let retry = ExportManager::preview_file_at(&source, &db, &crypto).unwrap();
    assert!(
        apply(&retry, &db, &crypto, false, || Ok(DbAccess::Pool(
            database::create_pool(&db, None).unwrap()
        )))
        .is_ok()
    );
}

fn two_provider_import(root: &Path) -> (database::DbPool, ImportSession) {
    let db = root.join("checkin.db");
    let crypto = root.join("crypto");
    let pool = database::create_pool(&db, None).unwrap();
    let conn = pool.get().unwrap();
    conn.execute_batch(database::schema::CREATE_TABLES_SQL)
        .unwrap();
    let providers = ["First", "Second"]
        .map(|name| CheckinProvider::new(name.into(), "https://example.invalid".into()));
    let source = root.join("source.json");
    std::fs::write(
        &source,
        serde_json::to_vec(&ExportData::new(providers.into(), vec![])).unwrap(),
    )
    .unwrap();
    let session = ExportManager::preview_file_at(&source, &db, &crypto).unwrap();
    (pool, session)
}

#[test]
fn malformed_existing_key_blocks_plain_import_before_opening_or_backing_up() {
    let root = tempfile::tempdir().unwrap();
    let db = root.path().join("empty.db");
    let crypto = root.path().join("crypto");
    let source = root.path().join("plain.json");
    let site = CheckinProvider::new("Site".into(), "https://site.invalid".into());
    let row = plain_account("new", &site.id, "7");
    std::fs::write(
        &source,
        serde_json::to_vec(&ExportData::new(vec![site], vec![row])).unwrap(),
    )
    .unwrap();
    let session = ExportManager::preview_file_at(&source, &db, &crypto).unwrap();
    std::fs::create_dir(&crypto).unwrap();
    let key = crypto.join("crypto.key");
    std::fs::write(&key, b"YWJj").unwrap();
    let rejected = || {
        assert!(matches!(
            ExportManager::preview_file_at(&source, &db, &crypto),
            Err(ExportError::ExistingKeyUnavailable)
        ))
    };
    rejected();
    assert!(matches!(
        apply(&session, &db, &crypto, false, || panic!(
            "must not initialize storage"
        )),
        Err(ExportError::ExistingKeyUnavailable)
    ));
    assert!(!db.exists());
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(database::schema::CREATE_TABLES_SQL)
        .unwrap();
    let original = std::fs::read(&db).unwrap();
    rejected();
    assert_eq!(std::fs::read(&db).unwrap(), original);
    assert_eq!(std::fs::read(key).unwrap(), b"YWJj");
    assert!(!crypto.join("backups").exists());
}

#[test]
fn provider_only_export_never_creates_a_key() {
    let root = tempfile::tempdir().unwrap();
    let (pool, session) = two_provider_import(root.path());
    let export = root.path().join("providers.json");
    ccr_core::core::LockManager::with_scoped_directory(&root.path().join("locks"), || {
        ExportManager::with_db(&session.root, DbAccess::Pool(pool))
            .export_file(&export)
            .unwrap();
        Ok(())
    })
    .unwrap();
    assert!(export.is_file());
    assert!(!session.root.exists());
}

#[test]
fn exported_stats_follow_the_local_day_and_only_count_each_enabled_account_once() {
    use chrono::{Duration, Local, Utc};
    use database::repositories::checkin_repo;
    let root = tempfile::tempdir().unwrap();
    let pool = database::create_pool(&root.path().join("stats.db"), None).unwrap();
    let conn = pool.get().unwrap();
    conn.execute_batch(database::schema::CREATE_TABLES_SQL)
        .unwrap();
    let mut site = CheckinProvider::new("Stats".into(), "https://stats.invalid".into());
    site.created_at = chrono::DateTime::UNIX_EPOCH;
    checkin_repo::insert_provider(&conn, &site).unwrap();
    let account = |name: &str, enabled| {
        let mut row =
            CheckinAccount::new(site.id.clone(), name.into(), "unused".into(), name.into());
        row.enabled = enabled;
        row.created_at = site.created_at;
        checkin_repo::insert_account(&conn, &row).unwrap();
        row.id
    };
    let today = Local::now().date_naive();
    let midnight = |date: chrono::NaiveDate| {
        date.and_time(chrono::NaiveTime::MIN)
            .and_local_timezone(Local)
            .earliest()
            .unwrap()
            .with_timezone(&Utc)
    };
    let start = midnight(today);
    let end = midnight(today.succ_opt().unwrap());
    let confirmed = account("confirmed", true);
    let success = |id: String, instant| {
        let mut record = crate::CheckinRecord::success(id, None, None);
        record.checked_in_at = instant;
        checkin_repo::insert_record(&conn, &record).unwrap();
    };
    success(confirmed.clone(), start);
    // 旧客户端按 SQLite UTC 文本落库，后续尝试可混用 RFC 3339 时间。
    conn.execute(
        "UPDATE checkin_records SET checked_in_at=?1 WHERE account_id=?2",
        [
            start.format("%Y-%m-%d %H:%M:%S").to_string(),
            confirmed.clone(),
        ],
    )
    .unwrap();
    success(account("disabled", false), start);
    success(account("yesterday", true), start - Duration::nanoseconds(1));
    success(account("tomorrow", true), end);
    for id in [confirmed, account("failed", true)] {
        let mut record = crate::CheckinRecord::failed(id, "failed".into(), None);
        record.checked_in_at = Utc::now();
        checkin_repo::insert_record(&conn, &record).unwrap();
    }
    let crypto = root.path().join("crypto");
    let export = root.path().join("stats.json");
    let manager = ExportManager::with_db(&crypto, DbAccess::Pool(pool));
    manager.export_stats_file(&export).unwrap();
    let stats: serde_json::Value = serde_json::from_slice(&std::fs::read(export).unwrap()).unwrap();
    assert_eq!(
        stats,
        serde_json::json!({
            "total_accounts": 4, "checked_in": 1, "failed": 1, "not_checked_in": 2
        })
    );
    // 旧导出格式在没有待确认记录时保持不变。提交中断另计，不能被误认为失败。
    let pending = crate::CheckinRecord::failed(
        account("interrupted", true),
        "Interrupted".into(),
        Some("result_unknown".into()),
    );
    checkin_repo::insert_record(&conn, &pending).unwrap();
    let export = root.path().join("pending.json");
    manager.export_stats_file(&export).unwrap();
    let stats: serde_json::Value = serde_json::from_slice(&std::fs::read(export).unwrap()).unwrap();
    assert_eq!(
        stats,
        serde_json::json!({
            "total_accounts": 5, "checked_in": 1, "failed": 1, "not_checked_in": 2,
            "pending_confirmation": 1
        })
    );
    assert!(!crypto.exists());
}

#[test]
fn stale_key_and_unowned_provider_cache_cannot_be_adopted() {
    let dir = tempfile::tempdir().unwrap();
    let (pool, session) = two_provider_import(dir.path());
    let db = session.database_path.as_deref().unwrap();
    let crypto = &session.root;
    let conn = pool.get().unwrap();
    ccr_core::core::LockManager::with_scoped_directory(&dir.path().join("locks"), || {
        CryptoManager::new(crypto).unwrap();
        Ok(())
    })
    .unwrap();
    assert!(matches!(
        apply(&session, db, crypto, false, || Ok(DbAccess::Pool(
            pool.clone()
        ))),
        Err(ExportError::Conflict)
    ));
    let source = session.path();
    let data: ExportData = serde_json::from_slice(&std::fs::read(source).unwrap()).unwrap();
    let preview = ExportManager::preview_file_at(source, db, crypto).unwrap();
    let id = &data.providers[0].id;
    for cache in [id.clone(), crate::CheckinService::cf_cache_key(id)] {
        conn.execute(
            "INSERT INTO checkin_waf_cookies VALUES(?1,'{}','now','later')",
            [&cache],
        )
        .unwrap();
        assert!(matches!(
            ExportManager::preview_file_at(source, db, crypto),
            Err(ExportError::AssociationRisk)
        ));
        assert!(matches!(
            apply(&preview, db, crypto, false, || Ok(DbAccess::Pool(
                pool.clone()
            ))),
            Err(ExportError::AssociationRisk)
        ));
        assert_eq!(
            conn.execute(
                "DELETE FROM checkin_waf_cookies WHERE provider_id=?1",
                [&cache]
            )
            .unwrap(),
            1
        );
    }
    assert!(
        database::repositories::checkin_repo::get_all_providers(&conn)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn encrypted_overwrite_and_recovery_require_the_original_key_and_keep_history() {
    use database::repositories::checkin_repo;
    let root = tempfile::tempdir().unwrap();
    let crypto = root.path().join("crypto");
    let db = root.path().join("db.sqlite");
    let pool = database::create_pool(&db, None).unwrap();
    let conn = pool.get().unwrap();
    conn.execute_batch(database::schema::CREATE_TABLES_SQL)
        .unwrap();
    let provider = CheckinProvider::new("Local".into(), "https://example.invalid".into());
    checkin_repo::insert_provider(&conn, &provider).unwrap();
    let key =
        ccr_core::core::LockManager::with_scoped_directory(&root.path().join("locks"), || {
            Ok(CryptoManager::new(&crypto).unwrap())
        })
        .unwrap();
    let mut account = CheckinAccount::new(
        provider.id.clone(),
        "Original".into(),
        key.encrypt(r#"{"cookie":"private"}"#).unwrap(),
        "7".into(),
    );
    account.extra_config = serde_json::json!({
        "extension": true,
        "ccr_account_profile": {"group":"fixture", "tags":["saved"]},
        "ccr_cdk_encrypted_v1": key.encrypt(r#"{"x666_access_token":"synthetic"}"#).unwrap()
    })
    .to_string();
    checkin_repo::insert_account(&conn, &account).unwrap();
    conn.execute_batch(
        "UPDATE checkin_providers SET created_at='2026-01-01 00:00:00';
         UPDATE checkin_accounts SET created_at='2026-01-01 00:00:00.125';",
    )
    .unwrap();
    account.created_at = "2026-01-01T00:00:00.125Z".parse().unwrap();
    let record = crate::CheckinRecord::success(account.id.clone(), None, None);
    checkin_repo::insert_record(&conn, &record).unwrap();
    let manager = ExportManager::with_db(&crypto, DbAccess::Pool(pool.clone()));
    let source = root.path().join("device.json");
    manager.export_file(&source).unwrap();
    assert!(
        !std::fs::read_to_string(&source)
            .unwrap()
            .contains("ccr_cdk_encrypted_v1")
    );
    let mut file: ExportData = serde_json::from_slice(&std::fs::read(&source).unwrap()).unwrap();
    assert!(file.accounts[0].cookies_json_encrypted);
    assert_eq!(file.accounts[0].created_at, account.created_at);
    assert_eq!(
        file.providers[0].created_at,
        "2026-01-01T00:00:00Z"
            .parse::<chrono::DateTime<chrono::Utc>>()
            .unwrap()
    );
    conn.execute(
        "UPDATE checkin_accounts SET extra_config=?1",
        [r#"{"ccr_cdk_encrypted_v1":"damaged"}"#],
    )
    .unwrap();
    assert!(matches!(
        ExportManager::preview_file_at(&source, &db, &crypto),
        Err(ExportError::ExistingKeyUnavailable)
    ));
    conn.execute(
        "UPDATE checkin_accounts SET extra_config=?1",
        [&account.extra_config],
    )
    .unwrap();
    let mut changed = file.clone();
    changed.providers[0].checkin_path = "/other".into();
    std::fs::write(&source, serde_json::to_vec(&changed).unwrap()).unwrap();
    assert!(matches!(
        ExportManager::preview_file_at(&source, &db, &crypto),
        Err(ExportError::AssociationRisk)
    ));
    file.accounts[0].name = "Replaced".into();
    file.accounts[0].cookies_json =
        Secret::new(key.encrypt(r#"{"cookie":"replacement"}"#).unwrap());
    std::fs::write(&source, serde_json::to_vec(&file).unwrap()).unwrap();
    let apply_config = |overwrite| {
        let preview = ExportManager::preview_file_at(&source, &db, &crypto).unwrap();
        apply(&preview, &db, &crypto, overwrite, || {
            Ok(DbAccess::Pool(pool.clone()))
        })
        .unwrap()
    };
    assert_eq!(apply_config(false).counts.accounts_skipped, 1);
    let saved = || {
        checkin_repo::get_account_by_id(&conn, &account.id)
            .unwrap()
            .unwrap()
    };
    assert_eq!(saved().name, "Original");
    assert_eq!(apply_config(true).counts.accounts_imported, 1);
    assert_eq!(saved().name, "Replaced");
    assert_eq!(saved().extra_config, account.extra_config);
    let review = ExportManager::latest_backup(&db, &crypto).unwrap();
    // 预览后编辑的本机账户资料不能被恢复覆盖。
    conn.execute_batch(
        "UPDATE checkin_accounts SET extra_config=json_set(extra_config, '$.ccr_account_profile.group', 'later')",
    )
    .unwrap();
    assert!(matches!(
        ExportManager::restore_file_at(&review, &db, &crypto),
        Err(ExportError::RestoreConflict)
    ));
    assert!(saved().extra_config.contains("later"));
    conn.execute(
        "UPDATE checkin_accounts SET extra_config=?1",
        [&account.extra_config],
    )
    .unwrap();
    let original_key = std::fs::read(key.key_path()).unwrap();
    std::fs::write(key.key_path(), b"wrong").unwrap();
    assert!(matches!(
        ExportManager::restore_file_at(&review, &db, &crypto),
        Err(ExportError::ExistingKeyUnavailable)
    ));
    assert_eq!(saved().name, "Replaced");
    std::fs::write(key.key_path(), original_key).unwrap();
    ExportManager::restore_file_at(&review, &db, &crypto).unwrap();
    let original_dates: (String, String) = conn
        .query_row(
            "SELECT p.created_at, a.created_at FROM checkin_accounts a
             JOIN checkin_providers p ON a.provider_id=p.id",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        original_dates,
        (
            "2026-01-01 00:00:00".into(),
            "2026-01-01 00:00:00.125".into()
        )
    );
    assert_eq!(
        serde_json::to_vec(&saved()).unwrap(),
        serde_json::to_vec(&account).unwrap()
    );
    assert_eq!(
        checkin_repo::get_all_records(&conn, 10).unwrap()[0].id,
        record.id
    );
}

#[test]
fn verified_restore_is_atomic_and_preserves_unrelated_changes() {
    let root = tempfile::tempdir().unwrap();
    let (pool, session) = two_provider_import(root.path());
    let db = session.database_path.as_deref().unwrap();
    let crypto = &session.root;
    let conn = pool.get().unwrap();
    let receipt = apply(&session, db, crypto, false, || {
        Ok(DbAccess::Pool(pool.clone()))
    })
    .unwrap();
    let candidate = ExportManager::latest_backup(db, crypto).unwrap();
    assert_eq!(candidate.file, receipt.backup.as_ref().unwrap().file);
    let backup = crypto.join("backups").join(&candidate.file);
    let original = std::fs::read(&backup).unwrap();
    let restore = || ExportManager::restore_file_at(&candidate, db, crypto);
    let count = || {
        database::repositories::checkin_repo::get_all_providers(&conn)
            .unwrap()
            .len()
    };
    conn.execute_batch("CREATE TABLE other(data TEXT); INSERT INTO other VALUES('preserved')")
        .unwrap();
    std::fs::write(&backup, b"corrupt").unwrap();
    assert!(restore().is_err());
    assert_eq!(count(), 2);
    std::fs::write(&backup, &original).unwrap();
    conn.execute_batch("UPDATE checkin_providers SET enabled=0")
        .unwrap();
    assert!(restore().is_err());
    assert_eq!(count(), 2);
    conn.execute_batch(
        "UPDATE checkin_providers SET enabled=1;
        INSERT INTO checkin_waf_cookies SELECT id,'{}','now','later' FROM checkin_providers",
    )
    .unwrap();
    assert!(restore().is_err());
    conn.execute_batch("UPDATE checkin_waf_cookies SET provider_id='cf-' || provider_id")
        .unwrap();
    assert!(restore().is_err());
    assert_eq!(count(), 2);
    conn.execute_batch(
        "DELETE FROM checkin_waf_cookies;
        CREATE TRIGGER fail_restore AFTER DELETE ON checkin_providers
        BEGIN SELECT RAISE(ABORT, 'blocked'); END;",
    )
    .unwrap();
    assert!(restore().is_err());
    assert_eq!(count(), 2);
    conn.execute_batch("DROP TRIGGER fail_restore;").unwrap();
    let rollback = restore().unwrap();
    assert!(crypto.join("backups").join(rollback.file).is_file());
    assert_eq!(count(), 0);
    assert_eq!(
        conn.query_row("SELECT data FROM other", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "preserved"
    );
    assert!(restore().is_err());
    assert_eq!(std::fs::read(&backup).unwrap(), original);
}

#[test]
fn source_changed_during_backup_reports_conflict_with_the_verified_file() {
    let root = tempfile::tempdir().unwrap();
    let (pool, session) = two_provider_import(root.path());
    let mut conn = pool.get().unwrap();
    let crypto = &session.root;
    let manager = ExportManager::with_db(crypto, DbAccess::Pool(pool.clone()));
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    let result = manager.apply_locked(
        tx,
        &session,
        session.database_version.as_deref().unwrap(),
        false,
        |reader, backup| {
            database::backup::create_verified_backup(reader, backup)?;
            std::fs::write(session.path(), b"changed")?;
            Ok(())
        },
    );
    let Err(ExportError::PartialImport { receipt, source }) = result else {
        panic!("missing conflict receipt");
    };
    assert!(matches!(*source, ExportError::Conflict));
    assert!(
        crypto
            .join("backups")
            .join(receipt.backup.unwrap().file)
            .is_file()
    );
    assert!(!receipt.counts.success);
    assert_eq!(receipt.counts.accounts_imported, 0);
    assert_eq!(receipt.counts.providers_imported, 0);
    assert!(!crypto.join("crypto.key").exists());
}

#[test]
fn import_rechecks_schema_after_writer_admission() {
    let root = tempfile::tempdir().unwrap();
    let (pool, session) = two_provider_import(root.path());
    let db = session.database_path.as_deref().unwrap();
    let crypto = &session.root;
    let conn = pool.get().unwrap();
    let result = apply(&session, db, crypto, false, || {
        conn.execute_batch(
            "INSERT INTO migrations(version,name,applied_at) VALUES(999,'future','2026-01-01')",
        )?;
        Ok(DbAccess::Pool(pool.clone()))
    });
    assert!(matches!(
        result,
        Err(ExportError::Target(CompatibilityError::Incompatible))
    ));
    assert!(!crypto.join("backups").exists());
    assert!(!crypto.join("crypto.key").exists());
    assert!(
        database::repositories::checkin_repo::get_all_providers(&conn)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn failed_import_reports_exact_committed_counts_and_verified_recovery_file() {
    for (trigger, expected) in [("FAIL", 1), ("ROLLBACK", 0)] {
        let root = tempfile::tempdir().unwrap();
        let (pool, session) = two_provider_import(root.path());
        let db = session.database_path.as_deref().unwrap();
        let crypto = &session.root;
        let conn = pool.get().unwrap();
        conn.execute_batch(&format!(
            "CREATE TRIGGER reject_second BEFORE INSERT ON checkin_providers WHEN NEW.name='Second'
             BEGIN SELECT RAISE({trigger}, 'fixture rejection'); END;"
        ))
        .unwrap();
        let Err(ExportError::PartialImport { receipt, source }) =
            apply(&session, db, crypto, false, || {
                Ok(DbAccess::Pool(pool.clone()))
            })
        else {
            panic!("missing backup receipt");
        };
        if expected == 0 {
            assert!(matches!(
                *source,
                ExportError::Target(CompatibilityError::Storage(_))
            ));
        }
        assert!(!receipt.counts.success);
        assert_eq!(receipt.counts.providers_imported, expected);
        let backup = rusqlite::Connection::open_with_flags(
            crypto.join("backups").join(receipt.backup.unwrap().file),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let rows = ccr_db::database::repositories::checkin_repo::get_all_providers;
        assert_eq!(rows(&conn).unwrap().len(), expected);
        assert!(rows(&backup).unwrap().is_empty());
    }
}

#[test]
fn transfer_rejects_shared_waf_and_cf_cache_keys_even_before_the_cache_is_filled() {
    let site = CheckinProvider::new("A".into(), "https://a.invalid".into());
    let mut alias = CheckinProvider::new("B".into(), "https://b.invalid".into());
    alias.id = crate::CheckinService::cf_cache_key(&site.id);
    let both = vec![site.clone(), alias.clone()];
    let unrelated = CheckinProvider::new("C".into(), "https://c.invalid".into());
    bind_providers(&mut ExportData::new(vec![unrelated], vec![]), &both).unwrap();
    for (incoming, existing) in [
        (vec![site.clone(), alias.clone()], vec![]),
        (vec![site.clone()], both.clone()),
        (vec![alias.clone()], both),
        (vec![site.clone()], vec![alias.clone()]),
        (vec![alias], vec![site]),
    ] {
        assert!(matches!(
            bind_providers(&mut ExportData::new(incoming, vec![]), &existing),
            Err(ExportError::AssociationRisk)
        ));
    }
}

#[test]
fn ambiguous_deployment_stops_skip_and_overwrite_before_any_write() {
    use database::repositories::checkin_repo;
    let root = tempfile::tempdir().unwrap();
    let db = root.path().join("checkin.db");
    let crypto = root.path().join("crypto");
    let source = root.path().join("source.json");
    let pool = database::create_pool(&db, None).unwrap();
    let conn = pool.get().unwrap();
    conn.execute_batch(database::schema::CREATE_TABLES_SQL)
        .unwrap();
    let local = CheckinProvider::new("Shared".into(), "https://site.invalid/tenant".into());
    checkin_repo::insert_provider(&conn, &local).unwrap();
    let incoming = CheckinProvider::new(local.name.clone(), local.base_url.clone());
    let account = plain_account("new", &incoming.id, "7");
    let mut data = ExportData::new(vec![incoming], vec![account]);
    std::fs::write(&source, serde_json::to_vec(&data).unwrap()).unwrap();
    let mut session = ExportManager::preview_file_at(&source, &db, &crypto).unwrap();
    for suffix in ["//.", "//%2e"] {
        data.providers[0].base_url = format!("{}{suffix}", local.base_url);
        let bytes = serde_json::to_vec(&data).unwrap();
        std::fs::write(&source, &bytes).unwrap();
        assert!(matches!(
            ExportManager::preview_file_at(&source, &db, &crypto),
            Err(ExportError::AssociationRisk)
        ));
        // 模拟旧预览已接受同一份字节，验证两种提交模式在写锁内仍拒绝歧义部署。
        session.version = guarded_write::content_version_token(&bytes);
        for overwrite in [false, true] {
            assert!(matches!(
                apply(&session, &db, &crypto, overwrite, || Ok(DbAccess::Pool(
                    pool.clone()
                ))),
                Err(ExportError::AssociationRisk)
            ));
        }
    }
    assert_eq!(
        checkin_repo::get_all_providers(&conn).unwrap()[0].base_url,
        local.base_url
    );
    assert!(checkin_repo::get_all_accounts(&conn).unwrap().is_empty());
    assert!(!crypto.join("crypto.key").exists());
    assert!(!crypto.join("backups").exists());
}

#[test]
fn same_site_must_match_every_request_target_and_auth_field() {
    let local = CheckinProvider::new("Shared".into(), "https://site.invalid/tenant".into());
    let edits: [fn(&mut CheckinProvider); 6] = [
        |p| p.base_url.push(' '),
        |p| p.checkin_path = "/wrong".into(),
        |p| p.balance_path = "/wrong".into(),
        |p| p.user_info_path = "/wrong".into(),
        |p| p.auth_header = "X-Custom".into(),
        |p| p.auth_prefix = "Custom".into(),
    ];
    for edit in edits {
        let mut incoming = local.clone();
        incoming.id = "foreign".into();
        edit(&mut incoming);
        let mut data = ExportData::new(vec![incoming], vec![]);
        assert!(matches!(
            bind_providers(&mut data, std::slice::from_ref(&local)),
            Err(ExportError::AssociationRisk)
        ));
    }
    let mut unsafe_site = local.clone();
    unsafe_site.checkin_path = "/../outside".into();
    assert!(matches!(
        bind_providers(&mut ExportData::new(vec![unsafe_site], vec![]), &[]),
        Err(ExportError::AssociationRisk)
    ));
}

fn plain_account(id: &str, provider: &str, user: &str) -> ExportAccount {
    ExportAccount {
        id: id.into(),
        provider_id: provider.into(),
        name: "Imported".into(),
        cookies_json: Secret::new("{}"),
        cookies_json_encrypted: false,
        api_user: user.into(),
        enabled: true,
        created_at: chrono::Utc::now(),
    }
}

#[test]
fn new_api_legacy_cookie_token_cannot_be_exported_to_old_clients_or_prefilled() {
    use database::repositories::checkin_repo;
    let root = tempfile::tempdir().unwrap();
    let (pool, session) = two_provider_import(root.path());
    let key =
        ccr_core::core::LockManager::with_scoped_directory(&root.path().join("locks"), || {
            Ok(CryptoManager::new(&session.root).unwrap())
        })
        .unwrap();
    let conn = pool.get().unwrap();
    let db = DbAccess::Pool(pool.clone());
    let accounts = AccountManager::with_db(&session.root, db.clone());
    let transfer = ExportManager::with_db(&session.root, db);
    let provider = CheckinProvider::new("Local".into(), "https://local.invalid".into());
    checkin_repo::insert_provider(&conn, &provider).unwrap();
    let original = CheckinAccount::new(
        provider.id,
        "Original".into(),
        key.encrypt(r#"{"session":"synthetic-credential"}"#)
            .unwrap(),
        "7".into(),
    );
    checkin_repo::insert_account(&conn, &original).unwrap();
    let target = root.path().join("device.json");
    let mut unsafe_row = original.clone();
    let token = format!(r#"nap\u005f{}"#, "s".repeat(43));
    for cookies in [
        format!(r#"{{"session":"{token}","session":"ok"}}"#),
        format!(r#"{{"session":"{token}","\u0073ession":"ok"}}"#),
        format!(r#"{{"session":"{token}"}}"#),
        format!(r#"{{"{token}":"fixture"}}"#),
    ] {
        unsafe_row.cookies_json_encrypted = key.encrypt(&cookies).unwrap();
        checkin_repo::update_account(&conn, &unsafe_row).unwrap();
        assert!(transfer.export_file(&target).is_err());
        assert!(!target.exists());
        for include_plaintext_keys in [false, true] {
            assert!(
                transfer
                    .export(&crate::ExportOptions {
                        include_plaintext_keys,
                        providers_only: false
                    })
                    .is_err()
            );
        }
        assert!(accounts.get_cookies_json(&original.id).is_err());
        assert_eq!(
            accounts.get_info(&original.id).unwrap().cookies_masked,
            "****"
        );
        assert!(key.still_current());
    }
    let mut misplaced_user = original.clone();
    misplaced_user.api_user = format!("nap_{}", "s".repeat(43));
    checkin_repo::update_account(&conn, &misplaced_user).unwrap();
    assert!(accounts.get_cookies_json(&original.id).is_err());
    checkin_repo::update_account(&conn, &original).unwrap();
    transfer.export_file(&target).unwrap();
    assert!(transfer.preview_file(&target).is_ok());
    assert!(
        accounts.get_cookies_json(&original.id).unwrap().0.expose()
            == r#"{"session":"synthetic-credential"}"#
    );

    // 恢复完整旧库时保留原始密文，恢复后的回填和配置导出仍须执行同一检查。
    checkin_repo::update_account(&conn, &unsafe_row).unwrap();
    let path = session.database_path.as_deref().unwrap();
    let preview = ExportManager::preview_file_at(&target, path, &session.root).unwrap();
    let receipt = apply(&preview, path, &session.root, true, || {
        Ok(DbAccess::Pool(pool.clone()))
    })
    .unwrap();
    assert_eq!(receipt.counts.accounts_imported, 1);
    assert!(accounts.get_cookies_json(&original.id).is_ok());
    let backup = ExportManager::latest_backup(path, &session.root).unwrap();
    ExportManager::restore_file_at(&backup, path, &session.root).unwrap();
    assert_eq!(
        accounts.get(&original.id).unwrap().cookies_json_encrypted,
        unsafe_row.cookies_json_encrypted
    );
    assert!(accounts.get_cookies_json(&original.id).is_err());
    assert!(
        transfer
            .export_file(&root.path().join("restored.json"))
            .is_err()
    );
    assert!(key.still_current());
}

#[test]
fn new_api_legacy_lists_and_conflict_preview_do_not_disclose_misplaced_tokens() {
    use database::repositories::checkin_repo;
    let root = tempfile::tempdir().unwrap();
    let (pool, session) = two_provider_import(root.path());
    let conn = pool.get().unwrap();
    let db = DbAccess::Pool(pool);
    let accounts = AccountManager::with_db(&session.root, db.clone());
    let transfer = ExportManager::with_db(&session.root, db.clone());
    let providers = ProviderManager::with_db(db);
    let token = format!("nap_{}", "f".repeat(43));
    let mut site = CheckinProvider::new(token.clone(), "https://local.invalid".into());
    checkin_repo::insert_provider(&conn, &site).unwrap();
    let saved = CheckinAccount::new(site.id.clone(), token.clone(), "unused".into(), "7".into());
    checkin_repo::insert_account(&conn, &saved).unwrap();
    let mut unsafe_id =
        CheckinAccount::new(site.id.clone(), "Other".into(), "unused".into(), "8".into());
    unsafe_id.id = token.clone();
    checkin_repo::insert_account(&conn, &unsafe_id).unwrap();

    site.name = "Ordinary incoming name".into();
    let row = plain_account(&saved.id, &site.id, "7");
    let mut data = ExportData::new(vec![site.clone()], vec![row]);
    data.version = token.clone();
    let preview = transfer.preview_import(&data).unwrap();
    assert_eq!(
        (preview.conflicting_accounts, preview.conflicting_providers),
        (1, 1)
    );
    assert!(!serde_json::to_string(&preview).unwrap().contains(&token));
    assert!(
        !serde_json::to_string(&providers.list().unwrap())
            .unwrap()
            .contains(&token)
    );
    let list = accounts.list().unwrap();
    assert!(!serde_json::to_string(&list).unwrap().contains(&token));
    assert_eq!(list.total, 1);
    assert_eq!(accounts.list_by_provider(&site.id).unwrap()[0].id, saved.id);
    assert_eq!(accounts.list_by_provider(&site.id).unwrap().len(), 1);
    assert_eq!(accounts.load_all().unwrap().len(), 2);
    assert_eq!(providers.load_all().unwrap()[0].name, token);
    assert!(transfer.export(&crate::ExportOptions::default()).is_err());
}

#[test]
fn new_api_legacy_import_cannot_overwrite_a_bound_site_or_token_account() {
    use database::repositories::checkin_repo;
    let root = tempfile::tempdir().unwrap();
    let (pool, session) = two_provider_import(root.path());
    let conn = pool.get().unwrap();
    let db = DbAccess::Pool(pool);
    let accounts = AccountManager::with_db(&session.root, db.clone());
    let transfer = ExportManager::with_db(&session.root, db.clone());
    let provider = CheckinProvider::new("Local".into(), "https://local.invalid".into());
    checkin_repo::insert_provider(&conn, &provider).unwrap();
    let token =
        ccr_core::core::LockManager::with_scoped_directory(&root.path().join("locks"), || {
            Ok(accounts
                .create_token_checked(
                    crate::access::TokenEnrollment {
                        provider_id: provider.id.clone(),
                        name: "Private".into(),
                        user: "7".into(),
                        token: format!("nap_{}", "h".repeat(43)).into(),
                        profile: "{}".into(),
                    },
                    |_| true,
                )
                .unwrap())
        })
        .unwrap();
    let overwrite = ImportOptions {
        conflict_strategy: ImportConflictStrategy::Overwrite,
        ..Default::default()
    };
    let other = CheckinProvider::new("Other".into(), "https://other.invalid".into());
    let mut moved = provider.clone();
    moved.base_url = "https://moved.invalid".into();
    let mut renamed = provider.clone();
    renamed.name = "Renamed".into();
    let cookie = plain_account(&token.id, &provider.id, "7");
    let providers = ProviderManager::with_db(db);
    let original = providers.get(&provider.id).unwrap();
    for (target, rows) in [
        (moved.clone(), vec![cookie.clone()]),
        (renamed.clone(), vec![cookie.clone()]),
        (moved.clone(), vec![]),
        (
            CheckinProvider {
                base_url: format!("{}/", provider.base_url),
                ..provider.clone()
            },
            vec![],
        ),
        (
            CheckinProvider {
                builtin_id: Some("foreign".into()),
                ..provider.clone()
            },
            vec![],
        ),
    ] {
        let data = ExportData::new(vec![other.clone(), target], rows);
        assert!(transfer.import(data, &overwrite).is_err());
        assert!(providers.get(&other.id).is_err());
        let current = providers.get(&provider.id).unwrap();
        assert_eq!(current.base_url, original.base_url);
        assert_eq!(current.name, original.name);
        assert_eq!(current.updated_at, original.updated_at);
        assert_eq!(
            accounts.get(&token.id).unwrap().cookies_json_encrypted,
            token.cookies_json_encrypted
        );
    }
    assert!(
        providers
            .import_batch(vec![other.clone(), moved.clone()], true)
            .is_err()
    );
    assert!(providers.get(&other.id).is_err());
    let skipped = transfer
        .import(
            ExportData::new(vec![moved], vec![cookie]),
            &ImportOptions::default(),
        )
        .unwrap();
    assert_eq!(
        (skipped.providers_skipped, skipped.accounts_skipped),
        (1, 1)
    );
    transfer
        .import(ExportData::new(vec![renamed], vec![]), &overwrite)
        .unwrap();
    let saved = providers.get(&provider.id).unwrap();
    assert_eq!(saved.name, "Renamed");
    let key = CryptoManager::load_existing(&session.root).unwrap();
    assert!(crate::access::open(&key, &accounts.get(&token.id).unwrap(), &saved).is_ok());
}

#[test]
fn new_api_duplicate_json_keys_cannot_hide_tokens_in_cookie_imports() {
    let root = tempfile::tempdir().unwrap();
    let (pool, session) = two_provider_import(root.path());
    let manager = ExportManager::with_db(&session.root, DbAccess::Pool(pool.clone()));
    let provider = CheckinProvider::new("New site".into(), "https://fixture.invalid".into());
    let mut account = plain_account("unsafe", &provider.id, "8");
    let json = format!(
        r#"{{"session":"n\u0061p\u005f{}","session":"ok"}}"#,
        "q".repeat(43)
    );
    account.cookies_json = Secret::new(json);
    let source = root.path().join("duplicate.json");
    let data = ExportData::new(vec![provider], vec![account]);
    std::fs::write(&source, serde_json::to_vec(&data).unwrap()).unwrap();
    assert!(manager.preview_file(&source).is_err());
    assert!(manager.preview_import(&data).is_err());
    assert!(manager.import(data, &ImportOptions::default()).is_err());
    assert!(!session.root.exists());
    assert!(
        database::repositories::checkin_repo::get_all_providers(&pool.get().unwrap())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn new_api_legacy_cookie_ciphertext_is_checked_before_any_provider_write() {
    use database::repositories::checkin_repo;
    let root = tempfile::tempdir().unwrap();
    let (pool, session) = two_provider_import(root.path());
    let key =
        ccr_core::core::LockManager::with_scoped_directory(&root.path().join("locks"), || {
            Ok(CryptoManager::new(&session.root).unwrap())
        })
        .unwrap();
    let conn = pool.get().unwrap();
    let db = DbAccess::Pool(pool.clone());
    let manager = ExportManager::with_db(&session.root, db.clone());
    let accounts = AccountManager::with_db(&session.root, db);
    let original_key = std::fs::read(session.root.join("crypto.key")).unwrap();
    let provider = CheckinProvider::new("New site".into(), "https://fixture.invalid".into());
    let mut clean = plain_account("clean", &provider.id, "7");
    clean.cookies_json = Secret::new(key.encrypt(r#"{"session":"original"}"#).unwrap());
    clean.cookies_json_encrypted = true;
    let mut unsafe_row = plain_account("unsafe", &provider.id, "8");
    unsafe_row.cookies_json = Secret::new(
        key.encrypt(&format!(
            r#"{{"session":"nap\u005f{}","session":"ok"}}"#,
            "q".repeat(43)
        ))
        .unwrap(),
    );
    unsafe_row.cookies_json_encrypted = true;
    let incoming = ExportData::new(vec![provider.clone()], vec![clean.clone(), unsafe_row]);
    for existing in [false, true] {
        let rejected = manager.import(incoming.clone(), &ImportOptions::default());
        assert!(matches!(rejected, Err(ExportError::AssociationRisk)));
        assert!(
            checkin_repo::get_provider_by_id(&conn, &provider.id)
                .unwrap()
                .is_none()
        );
        assert!(
            checkin_repo::get_account_by_id(&conn, "clean")
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            manager.preview_import(&incoming),
            Err(ExportError::AssociationRisk)
        ));
        assert_eq!(
            std::fs::read(session.root.join("crypto.key")).unwrap(),
            original_key
        );
        if !existing {
            let old =
                CheckinProvider::new("Existing site".into(), "https://existing.invalid".into());
            checkin_repo::insert_provider(&conn, &old).unwrap();
            let account = CheckinAccount::new(
                old.id,
                "Existing".into(),
                key.encrypt("{}").unwrap(),
                "1".into(),
            );
            checkin_repo::insert_account(&conn, &account).unwrap();
        }
    }
    let safe = ExportData::new(vec![provider], vec![clean]);
    let result = manager.import(safe, &ImportOptions::default()).unwrap();
    assert_eq!(result.accounts_imported, 1);
    assert!(accounts.get_cookies_json("clean").unwrap().0.expose() == r#"{"session":"original"}"#);
}

#[test]
fn new_api_legacy_preview_and_provider_only_mode_leave_key_initialization_to_confirmed_import() {
    let root = tempfile::tempdir().unwrap();
    let (pool, session) = two_provider_import(root.path());
    let manager = ExportManager::with_db(&session.root, DbAccess::Pool(pool));
    let provider = CheckinProvider::new("New site".into(), "https://fixture.invalid".into());
    let data = ExportData::new(vec![provider], vec![]);
    ccr_core::core::LockManager::with_scoped_directory(&root.path().join("locks"), || {
        assert!(manager.preview_import(&data).is_ok());
        assert!(!session.root.exists());
        let result = manager
            .import(
                data.clone(),
                &ImportOptions {
                    providers_only: true,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(result.providers_imported, 1);
        assert!(!session.root.exists());
        let result = manager.import(data, &ImportOptions::default()).unwrap();
        assert_eq!(result.providers_skipped, 1);
        Ok(())
    })
    .unwrap();
    assert!(session.root.join("crypto.key").is_file());
}

#[test]
fn new_api_import_rejects_tokens_in_cookie_fields_and_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let raw = format!("nap_{}", "x".repeat(43));
    let cookie = format!(r#"{{"session":"{}"}}"#, raw.replace('_', r#"\u005f"#));
    let clean = || plain_account("account", "site", "1");
    for account in [
        ExportAccount {
            name: raw.clone(),
            ..clean()
        },
        ExportAccount {
            api_user: raw.clone(),
            ..clean()
        },
        ExportAccount {
            cookies_json: cookie.into(),
            ..clean()
        },
    ] {
        let source = ExportData::new(vec![], vec![account]);
        assert!(ExportManager::validated_native_data(dir.path(), &source, &[]).is_err());
    }
}

#[test]
fn import_conflict_cannot_rebind_an_account_even_without_history_or_extensions() {
    use database::repositories::checkin_repo;
    let dir = tempfile::tempdir().unwrap();
    let (pool, session) = two_provider_import(dir.path());
    let db = session.database_path.as_deref().unwrap();
    let key = ccr_core::core::LockManager::with_scoped_directory(&dir.path().join("locks"), || {
        Ok(CryptoManager::new(&session.root).unwrap())
    })
    .unwrap();
    let local = CheckinProvider::new("Local".into(), "https://site.invalid".into());
    let other = CheckinProvider::new("Other".into(), "https://other.invalid".into());
    let account = CheckinAccount::new(
        local.id.clone(),
        "Local".into(),
        key.encrypt("{}").unwrap(),
        "7".into(),
    );
    let conn = pool.get().unwrap();
    checkin_repo::insert_provider(&conn, &local).unwrap();
    checkin_repo::insert_account(&conn, &account).unwrap();
    for (site, user) in [(other, "7"), (local.clone(), "8")] {
        let row = plain_account(&account.id, &site.id, user);
        let data = ExportData::new(vec![site], vec![row]);
        std::fs::write(session.path(), serde_json::to_vec(&data).unwrap()).unwrap();
        assert!(matches!(
            ExportManager::preview_file_at(session.path(), db, &session.root),
            Err(ExportError::AssociationRisk)
        ));
    }
    let prior = checkin_repo::get_account_by_id(&conn, &account.id)
        .unwrap()
        .unwrap();
    assert_eq!(
        (prior.provider_id, prior.api_user),
        (local.id, account.api_user)
    );
    assert!(!session.root.join("backups").exists());
}

#[test]
fn name_conflicts_keep_local_provider_identity_for_skip_and_overwrite() {
    let root = tempfile::tempdir().unwrap();
    let db = root.path().join("checkin.db");
    let crypto = root.path().join("crypto");
    let pool = database::create_pool(&db, None).unwrap();
    let conn = pool.get().unwrap();
    conn.execute_batch(database::schema::CREATE_TABLES_SQL)
        .unwrap();
    let local = CheckinProvider::new("Shared".into(), "https://old.invalid".into());
    let mut foreign = CheckinProvider::new("Shared".into(), "https://new.invalid".into());
    let repo = ProviderManager::with_db(DbAccess::Pool(pool.clone()));
    ccr_db::database::repositories::checkin_repo::insert_provider(&conn, &local).unwrap();
    let account = ExportAccount {
        id: "a".into(),
        provider_id: foreign.id.clone(),
        name: "Imported".into(),
        cookies_json: Secret::from(r#"{"cookie":"synthetic"}"#),
        cookies_json_encrypted: false,
        api_user: "1".into(),
        enabled: true,
        created_at: chrono::Utc::now(),
    };
    let source = root.path().join("source.json");
    std::fs::write(
        &source,
        serde_json::to_vec(&ExportData::new(
            vec![foreign.clone()],
            vec![account.clone()],
        ))
        .unwrap(),
    )
    .unwrap();
    assert!(matches!(
        ExportManager::preview_file_at(&source, &db, &crypto),
        Err(ExportError::AssociationRisk)
    ));
    assert!(!crypto.exists());
    let mut no_source = account.clone();
    no_source.provider_id.clone_from(&local.id);
    std::fs::write(
        &source,
        serde_json::to_vec(&ExportData::new(vec![], vec![no_source])).unwrap(),
    )
    .unwrap();
    assert!(matches!(
        ExportManager::preview_file_at(&source, &db, &crypto),
        Err(ExportError::AssociationRisk)
    ));
    foreign.base_url.clone_from(&local.base_url);
    std::fs::write(
        &source,
        serde_json::to_vec(&ExportData::new(vec![foreign], vec![account])).unwrap(),
    )
    .unwrap();
    for overwrite in [false, true] {
        if overwrite {
            conn.execute_batch(
                r#"CREATE TRIGGER preserve_local AFTER UPDATE ON checkin_providers
                BEGIN UPDATE checkin_accounts SET extra_config='{"concurrent":true}',
                last_checkin_at='2026-01-01T05:00:00Z' WHERE id='a'; END;"#,
            )
            .unwrap();
        }
        let session = ExportManager::preview_file_at(&source, &db, &crypto).unwrap();
        let result = apply(&session, &db, &crypto, overwrite, || {
            Ok(DbAccess::Pool(pool.clone()))
        })
        .unwrap()
        .counts;
        assert_eq!(result.providers_imported, usize::from(overwrite));
        assert_eq!(result.providers_skipped, usize::from(!overwrite));
        assert_eq!(result.accounts_imported, 1);
        if overwrite {
            let saved = AccountManager::with_db(&crypto, DbAccess::Pool(pool.clone()))
                .get("a")
                .unwrap();
            assert!(saved.extra_config.contains("concurrent"));
            assert!(saved.last_checkin_at.is_some());
        }
        assert_eq!(repo.get(&local.id).unwrap().base_url, "https://old.invalid");
        assert_eq!(
            AccountManager::with_db(&crypto, DbAccess::Pool(pool.clone()))
                .get("a")
                .unwrap()
                .provider_id,
            local.id
        );
    }
}

#[test]
fn transfer_uses_scoped_database_preserves_extensions_and_refuses_stale_preview() {
    let root = tempfile::tempdir().unwrap();
    ccr_core::core::LockManager::with_scoped_directory(
        &root.path().join("crypto/test-locks"),
        || {
            transfer_in_fixture(&root);
            Ok(())
        },
    )
    .unwrap();
}

fn transfer_in_fixture(root: &tempfile::TempDir) {
    let crypto = root.path().join("crypto");
    let pool = database::create_pool(&root.path().join("source.db"), None).unwrap();
    {
        let conn = pool.get().unwrap();
        conn.execute_batch(database::schema::CREATE_TABLES_SQL)
            .unwrap();
    }
    let db = DbAccess::Pool(pool.clone());
    let provider = ProviderManager::with_db(db.clone())
        .create(CreateProviderRequest {
            name: "Fixture".into(),
            base_url: "https://fixture.invalid".into(),
            checkin_path: None,
            balance_path: None,
            user_info_path: None,
            auth_header: None,
            auth_prefix: None,
            builtin_id: None,
        })
        .unwrap();
    let accounts = AccountManager::with_db(&crypto, db.clone());
    let account = accounts
        .create(CreateAccountRequest {
            provider_id: provider.id,
            name: "Fixture account".into(),
            cookies_json: Secret::new(r#"{"session":"fixture-sensitive"}"#),
            api_user: "7".into(),
            extra_config: r#"{"future":"keep"}"#.into(),
        })
        .unwrap();
    let manager = ExportManager::with_db(&crypto, db);
    let export = root.path().join("config.json");
    manager.export_file(&export).unwrap();
    assert!(
        !std::fs::read_to_string(&export)
            .unwrap()
            .contains("fixture-sensitive")
    );
    let original = std::fs::read(&export).unwrap();
    assert!(matches!(
        manager.export_file(&export),
        Err(ExportError::DestinationExists)
    ));
    assert!(matches!(
        manager.export_stats_file(&export),
        Err(ExportError::DestinationExists)
    ));
    assert_eq!(std::fs::read(&export).unwrap(), original);
    let stats = root.path().join("today.json");
    manager.export_stats_file(&stats).unwrap();
    let stats: serde_json::Value = serde_json::from_slice(&std::fs::read(stats).unwrap()).unwrap();
    assert_eq!(stats["total_accounts"], 1);
    assert!(stats.get("accounts").is_none());
    let database_file = root.path().join("source.db");
    let captured = ExportManager::preview_file_at(&export, &database_file, &crypto).unwrap();
    let original_key = std::fs::read(crypto.join("crypto.key")).unwrap();
    // Plaintext input still requires proof that the target's existing credentials
    // can be recovered with the selected device key, both before and after preview.
    let plain = root.path().join("plain.json");
    let mut config: ExportData = serde_json::from_slice(&original).unwrap();
    config.accounts[0].cookies_json = Secret::new(r#"{"session":"synthetic-new"}"#);
    config.accounts[0].cookies_json_encrypted = false;
    config.accounts[0].id = "new-account".into();
    std::fs::write(&plain, serde_json::to_vec(&config).unwrap()).unwrap();
    let plain_session = ExportManager::preview_file_at(&plain, &database_file, &crypto).unwrap();
    let other = root.path().join("other-device");
    CryptoManager::new(&other).unwrap();
    let other_key = std::fs::read(other.join("crypto.key")).unwrap();
    std::fs::write(crypto.join("crypto.key"), &other_key).unwrap();
    let preview_result = ExportManager::preview_file_at(&plain, &database_file, &crypto);
    let commit_result = apply(&plain_session, &database_file, &crypto, false, || {
        Ok(DbAccess::Pool(pool.clone()))
    });
    assert!(matches!(
        commit_result,
        Err(ExportError::ExistingKeyUnavailable)
    ));
    assert!(matches!(
        preview_result,
        Err(ExportError::ExistingKeyUnavailable)
    ));
    assert_eq!(accounts.load_all().unwrap().len(), 1);
    assert_eq!(
        accounts.get(&account.id).unwrap().cookies_json_encrypted,
        account.cookies_json_encrypted
    );
    assert_eq!(std::fs::read(crypto.join("crypto.key")).unwrap(), other_key);
    assert!(!crypto.join("backups").exists());
    std::fs::write(crypto.join("crypto.key"), &original_key).unwrap();
    let swapped_during_open = apply(&plain_session, &database_file, &crypto, false, || {
        std::fs::write(crypto.join("crypto.key"), &other_key).unwrap();
        Ok(DbAccess::Pool(pool.clone()))
    });
    assert!(matches!(
        swapped_during_open,
        Err(ExportError::ExistingKeyUnavailable)
    ));
    assert!(!crypto.join("backups").exists());
    assert_eq!(accounts.load_all().unwrap().len(), 1);
    std::fs::write(crypto.join("crypto.key"), &original_key).unwrap();
    let lost_during_open = apply(&captured, &database_file, &crypto, true, || {
        std::fs::remove_file(crypto.join("crypto.key")).unwrap();
        Ok(DbAccess::Pool(pool.clone()))
    });
    assert!(matches!(
        lost_during_open,
        Err(ExportError::ExistingKeyUnavailable | ExportError::CryptoError(_))
    ));
    assert!(!crypto.join("crypto.key").exists());
    assert!(!crypto.join("backups").exists());
    std::fs::write(crypto.join("crypto.key"), original_key).unwrap();
    let preview = Arc::new(manager.preview_file(&export).unwrap());
    accounts
        .update(
            &account.id,
            UpdateAccountRequest {
                name: Some("external winner".into()),
                cookies_json: None,
                api_user: None,
                enabled: None,
                extra_config: None,
            },
        )
        .unwrap();
    assert!(manager.import_preview(&preview, true).is_err());
    let preview = Arc::new(manager.preview_file(&export).unwrap());
    let result = manager.import_preview(&preview, true).unwrap();
    assert_eq!(result.accounts_imported, 1);
    assert_eq!(
        accounts.get(&account.id).unwrap().extra_config,
        r#"{"future":"keep"}"#
    );
    let backups: Vec<_> = std::fs::read_dir(crypto.join("backups")).unwrap().collect();
    assert_eq!(backups.len(), 1);
    let mut raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&export).unwrap()).unwrap();
    raw["unknown"] = serde_json::Value::Null;
    std::fs::write(&export, serde_json::to_vec(&raw).unwrap()).unwrap();
    assert!(manager.preview_file(&export).is_err());
    // A source readable at preview must still be decryptable before commit.
    let fresh = root.path().join("fresh.json");
    manager.export_file(&fresh).unwrap();
    let preview = Arc::new(manager.preview_file(&fresh).unwrap());
    let original_account = accounts.get(&account.id).unwrap();
    let foreign = root.path().join("foreign-crypto");
    CryptoManager::new(&foreign).unwrap();
    std::fs::copy(foreign.join("crypto.key"), crypto.join("crypto.key")).unwrap();
    assert!(manager.import_preview(&preview, true).is_err());
    assert!(manager.preview_file(&fresh).is_err());
    assert_eq!(
        accounts.get(&account.id).unwrap().cookies_json_encrypted,
        original_account.cookies_json_encrypted
    );
    assert_eq!(
        std::fs::read_dir(crypto.join("backups")).unwrap().count(),
        1
    );
}

#[derive(Clone, Copy, PartialEq)]
enum ConcurrentWrite {
    Manual,
    ImportNew,
    ImportOverwrite,
}

#[test]
fn deleted_provider_blocks_manual_enrollment() {
    concurrent_provider_deletion(ConcurrentWrite::Manual);
}
#[test]
fn concurrent_provider_removal_rejects_insert_before_any_import_write() {
    concurrent_provider_deletion(ConcurrentWrite::ImportNew);
}
#[test]
fn concurrent_provider_removal_rejects_overwrite_before_any_import_write() {
    concurrent_provider_deletion(ConcurrentWrite::ImportOverwrite);
}

fn concurrent_provider_deletion(write: ConcurrentWrite) {
    use ccr_db::database::repositories::checkin_repo;
    use std::sync::atomic::{AtomicBool, Ordering};
    static MANUAL: AtomicBool = AtomicBool::new(false);
    static INSERT: AtomicBool = AtomicBool::new(false);
    static OVERWRITE: AtomicBool = AtomicBool::new(false);
    fn waiting(signal: &AtomicBool, attempt: i32) -> bool {
        signal.store(true, Ordering::Release);
        std::thread::sleep(std::time::Duration::from_millis(1));
        attempt < 10000
    }
    let (signal, busy): (&AtomicBool, fn(i32) -> bool) = match write {
        ConcurrentWrite::Manual => (&MANUAL, |i| waiting(&MANUAL, i)),
        ConcurrentWrite::ImportNew => (&INSERT, |i| waiting(&INSERT, i)),
        ConcurrentWrite::ImportOverwrite => (&OVERWRITE, |i| waiting(&OVERWRITE, i)),
    };
    let root = tempfile::tempdir().unwrap();
    let db = root.path().join("checkin.db");
    let crypto = root.path().join("crypto");
    let pool = database::create_pool(
        &db,
        Some(database::PoolConfig {
            max_size: 1,
            min_idle: Some(1),
            ..Default::default()
        }),
    )
    .unwrap();
    let mut other = rusqlite::Connection::open(&db).unwrap();
    other
        .execute_batch(database::schema::CREATE_TABLES_SQL)
        .unwrap();
    let target = CheckinProvider::new("Removed".into(), "https://removed.invalid".into());
    let retained = CheckinProvider::new("Retained".into(), "https://retained.invalid".into());
    checkin_repo::insert_provider(&other, &target).unwrap();
    checkin_repo::insert_provider(&other, &retained).unwrap();
    let db_access = DbAccess::Pool(pool.clone());
    let accounts = AccountManager::with_db(&crypto, db_access.clone());
    let req = |id: &str| CreateAccountRequest {
        provider_id: id.into(),
        name: "Manual".into(),
        cookies_json: Secret::new("{}"),
        api_user: "7".into(),
        extra_config: "{}".into(),
    };
    let prior =
        ccr_core::core::LockManager::with_scoped_directory(&crypto.join("test-locks"), || {
            Ok(accounts.create(req(&retained.id)).unwrap())
        })
        .unwrap();
    let first = if write == ConcurrentWrite::ImportOverwrite {
        plain_account(&prior.id, &retained.id, "7")
    } else {
        plain_account("first-row", &retained.id, "8")
    };
    let source = root.path().join("import.json");
    let config = ExportData::new(
        vec![retained.clone(), target.clone()],
        vec![first, plain_account("new-account", &target.id, "8")],
    );
    std::fs::write(&source, serde_json::to_vec(&config).unwrap()).unwrap();
    let session = ExportManager::preview_file_at(&source, &db, &crypto).unwrap();
    let tx = other
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    assert!(checkin_repo::delete_provider(&tx, &target.id).unwrap());
    pool.get().unwrap().busy_handler(Some(busy)).unwrap();
    signal.store(false, Ordering::Release);
    std::thread::scope(|scope| {
        let job = scope.spawn(|| {
            if write == ConcurrentWrite::Manual {
                assert!(matches!(
                    accounts.create(req(&target.id)),
                    Err(crate::account_manager::AccountError::ProviderNotFound(_))
                ));
            } else {
                let Err(ExportError::Conflict) =
                    apply(&session, &db, &crypto, true, || Ok(db_access.clone()))
                else {
                    panic!("a changed target must be rejected before the first import write")
                };
                assert!(!crypto.join("backups").exists());
            }
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !signal.load(Ordering::Acquire) {
            assert!(
                std::time::Instant::now() < deadline,
                "account writer did not reach SQLite"
            );
            std::thread::yield_now();
        }
        tx.commit().unwrap();
        job.join().unwrap();
    });
    let saved = accounts.load_all().unwrap();
    assert_eq!(saved.len(), 1);
    assert!(saved.iter().all(|a| a.provider_id == retained.id));
    assert_eq!(accounts.get(&prior.id).unwrap().name, prior.name);
    if write != ConcurrentWrite::Manual {
        assert!(accounts.get("first-row").is_err());
        assert!(accounts.get("new-account").is_err());
        checkin_repo::insert_provider(&other, &target).unwrap();
        let retry = ExportManager::preview_file_at(&source, &db, &crypto).unwrap();
        let receipt = apply(&retry, &db, &crypto, true, || Ok(db_access.clone())).unwrap();
        assert_eq!(
            (
                receipt.counts.accounts_imported,
                receipt.counts.accounts_skipped
            ),
            (2, 0)
        );
        assert_eq!(accounts.get("new-account").unwrap().provider_id, target.id);
        if write == ConcurrentWrite::ImportOverwrite {
            assert_eq!(accounts.get(&prior.id).unwrap().name, "Imported");
        }
    }
}
