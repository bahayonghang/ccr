use super::*;
use crate::runtime::checkin::tests::public_read;
use ccr_checkin::core::crypto::CryptoManager;
use rusqlite::Connection;

fn fixture_key(root: &Path, directory: &str) -> CryptoManager {
    ccr_core::core::LockManager::with_scoped_directory(&root.join("checkin-locks"), || {
        Ok(CryptoManager::new(&root.join(directory)).unwrap())
    })
    .unwrap()
}

fn legacy(root: &Path) -> String {
    let crypto = fixture_key(root, "checkin-crypto");
    let encrypted = crypto.encrypt(r#"{"session":"synthetic"}"#).unwrap();
    let conn = Connection::open(root.join("checkin.db")).unwrap();
    database::migrations::run_initial_migration(&conn).unwrap();
    conn.execute_batch(
        "ALTER TABLE checkin_providers DROP COLUMN builtin_id;
         ALTER TABLE checkin_records DROP COLUMN error_code;
         CREATE TABLE unrelated (value TEXT);
         INSERT INTO unrelated VALUES ('keep');
         INSERT INTO checkin_providers VALUES ('p','Example','https://fixture.invalid','/in','/balance','/user','Cookie','',1,'2025-05-01T00:00:00Z',NULL);
         INSERT INTO checkin_balances VALUES ('b','a',10,4,6,'USD','2025-05-02T00:00:00Z');
         INSERT INTO checkin_records VALUES ('r','a','success',NULL,'2',4,6,'2025-05-02T00:00:00Z');",
    ).unwrap();
    conn.execute("INSERT INTO checkin_accounts VALUES ('a','p','Legacy',?1,'7',0,'2025-05-01T00:00:00Z',NULL,NULL,NULL,'{\"legacy\":true}')", [&encrypted]).unwrap();
    encrypted
}

#[test]
fn deleting_next_account_protects_balance_limits_added_or_changed_after_backup() {
    for existing in [false, true] {
        let root = tempfile::tempdir().unwrap();
        legacy(root.path());
        let source = source(root.path());
        let storage = CheckinOperations::default().storage(&source).unwrap();
        let manager = storage.accounts();
        let other = Connection::open(root.path().join("checkin.db")).unwrap();
        for id in ["b", "c"] {
            let mut row = manager.get("a").unwrap();
            row.id = id.into();
            checkin_repo::insert_account(&other, &row).unwrap();
        }
        let change = |amount| {
            let CheckinSnapshot::Accounts(data) = read_source(&source).unwrap() else {
                panic!()
            };
            let row = data.accounts.iter().find(|a| a.id == "b").unwrap();
            data.balance_policy
                .as_ref()
                .unwrap()
                .threshold("b", &row.version.identity, "USD", Some(amount))
                .unwrap()
                .save(&storage.db)
                .unwrap();
        };
        if existing {
            change(1.);
        }
        let CheckinSnapshot::Accounts(data) = read_source(&source).unwrap() else {
            panic!()
        };
        let mut batch = manager.reviewed_batch(AccountChange::Delete);
        let mut delete = |id: &str| {
            let target = data.accounts.iter().find(|r| r.id == id).unwrap();
            batch.apply(id, &target.version)
        };
        delete("a").unwrap();
        change(2.);
        assert!(
            matches!(delete("b"), Err(AccountError::Changed)),
            "existing = {existing}"
        );
        assert!(manager.get("b").is_ok());
        assert_eq!(
            checkin_repo::balance_policy::limits(&other, Some("b")).unwrap()[0].amount,
            2.
        );
        delete("c").unwrap();
    }
}

#[test]
fn deleting_next_account_refuses_history_not_in_the_verified_backup() {
    let root = tempfile::tempdir().unwrap();
    legacy(root.path());
    let source = source(root.path());
    let owner = CheckinOperations::default();
    let storage = owner.storage(&source).unwrap();
    let manager = storage.accounts();
    let other = Connection::open(root.path().join("checkin.db")).unwrap();
    for id in ["b", "c", "d"] {
        let mut row = manager.get("a").unwrap();
        row.id = id.into();
        checkin_repo::insert_account(&other, &row).unwrap();
    }
    let CheckinSnapshot::Accounts(data) = read_source(&source).unwrap() else {
        panic!()
    };
    let mut batch = manager.reviewed_batch(AccountChange::Delete);
    let mut delete = |id: &str| {
        let target = data.accounts.iter().find(|r| r.id == id).unwrap();
        batch.apply(id, &target.version)
    };
    delete("a").unwrap();
    other.execute("INSERT INTO checkin_records(id,account_id,status,checked_in_at) VALUES('new','b','skipped',CURRENT_TIMESTAMP)",[]).unwrap();
    let sample = BalanceSnapshot::new("c".into(), 10., 2., 8., "USD".into());
    checkin_repo::insert_balance(&other, &sample).unwrap();
    assert!(matches!(delete("b"), Err(AccountError::Changed)));
    assert!(matches!(delete("c"), Err(AccountError::Changed)));
    delete("d").unwrap();
    assert_eq!(manager.load_all().unwrap().len(), 2);
    assert!(
        checkin_repo::get_latest_balance(&other, "c")
            .unwrap()
            .is_some()
    );
    assert_eq!(
        other
            .query_row(
                "SELECT count(*) FROM checkin_records WHERE id='new'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        1
    );
}

#[test]
fn metadata_roundtrip_keeps_original_text_and_rejects_colliding_display_values() {
    let root = tempfile::tempdir().unwrap();
    legacy(root.path());
    let runtime = RuntimeOwner::new().unwrap();
    let services = Services::new(runtime.handle(), source(root.path()));
    let other = Connection::open(root.path().join("checkin.db")).unwrap();
    other
        .execute(
            "UPDATE checkin_accounts SET name='[1, 2]',extra_config=?1",
            [r#"{"ccr_account_profile":{"note":"[1, 2]","group":"A","tags":["[3, 4]"]}}"#],
        )
        .unwrap();
    let edit = |rename: bool| {
        let CheckinSnapshot::Accounts(data) = read_source(&services.source).unwrap() else {
            panic!()
        };
        let initial = data.accounts[0].clone();
        let mut profile = initial.profile.clone();
        profile.group = "B".into();
        Operation::EditAccount(
            UpdateAccountRequest {
                name: rename.then(|| "after".into()),
                cookies_json: None,
                api_user: None,
                enabled: None,
                extra_config: None,
            },
            Box::new(AccountReview {
                token: None,
                initial,
                revision: None,
                profile: (!rename).then_some(profile),
            }),
        )
    };
    assert_eq!(
        run(&services, edit(false), 1).result,
        Some(Ok(Outcome::Saved))
    );
    let account = checkin_repo::get_account_by_id(&other, "a")
        .unwrap()
        .unwrap();
    let extra: serde_json::Value = serde_json::from_str(&account.extra_config).unwrap();
    assert_eq!(extra["ccr_account_profile"]["note"], "[1, 2]");
    assert_eq!(extra["ccr_account_profile"]["tags"][0], "[3, 4]");
    let pending = edit(true);
    other
        .execute("UPDATE checkin_accounts SET name='[1,2]'", [])
        .unwrap();
    assert_eq!(
        run(&services, pending, 2).result,
        Some(Err(OperationError::TargetsChanged))
    );
    let mut pending = edit(false);
    let Operation::EditAccount(_, review) = &mut pending else {
        panic!()
    };
    review.profile.as_mut().unwrap().group = "new".into();
    other
        .execute(
            "UPDATE checkin_accounts SET extra_config=replace(extra_config, '[1, 2]','[1,2]')",
            [],
        )
        .unwrap();
    assert_eq!(
        run(&services, pending, 3).result,
        Some(Err(OperationError::TargetsChanged))
    );
    runtime.shutdown();
}

#[test]
fn old_accounts_and_history_are_readable_without_a_key_or_migration() {
    let root = tempfile::tempdir().unwrap();
    legacy(root.path());
    let path = root.path().join("checkin.db");
    let before = std::fs::read(&path).unwrap();
    std::fs::rename(
        root.path().join("checkin-crypto"),
        root.path().join("offline"),
    )
    .unwrap();
    for _ in 0..2 {
        let CheckinSnapshot::Accounts(data) = public_read(root.path()).unwrap() else {
            panic!("expected local accounts")
        };
        assert_eq!(data.accounts[0].id, "a");
        assert_eq!(data.accounts[0].provider_id, "p");
        assert_eq!(data.accounts[0].name, "Legacy");
        assert!(!data.accounts[0].enabled);
        assert_eq!(data.balances.groups["USD"].remaining, 6.0);
    }
    let runtime = RuntimeOwner::new().unwrap();
    let services = Services::new(runtime.handle(), source(root.path()));
    let page = services
        .checkin_records(&RecordQuery::default())
        .unwrap()
        .unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.rows[0].id, "r");
    assert_eq!(page.rows[0].provider.as_deref(), Some("Example"));
    assert_eq!(page.rows[0].error_code, None);
    assert_eq!(
        run(&services, Operation::Manage, 1)
            .snapshot
            .as_ref()
            .unwrap()
            .accounts[0]
            .id,
        "a"
    );
    runtime.shutdown();
    assert!(!root.path().join("checkin-crypto").exists());
    assert!(std::fs::read(path).unwrap() == before);
}

fn add_account(path: &Path) -> Operation {
    let conn = open_reader(path).unwrap();
    let provider = checkin_repo::get_provider_by_id(&conn, "p")
        .unwrap()
        .unwrap();
    Operation::AddAccount(account("p".into()), EnrollmentTarget::capture(&provider))
}

fn rename(root: &Path, name: &str) -> Operation {
    reviewed_edit(
        &source(root),
        "a",
        UpdateAccountRequest {
            name: Some(name.into()),
            cookies_json: None,
            api_user: None,
            enabled: None,
            extra_config: None,
        },
        None,
    )
}

#[test]
fn wrong_device_key_blocks_upgrade_and_later_credential_replacement() {
    let root = tempfile::tempdir().unwrap();
    let ciphertext = legacy(root.path());
    let path = root.path().join("checkin.db");
    let before = std::fs::read(&path).unwrap();
    let key = root.path().join("checkin-crypto/crypto.key");
    let original = std::fs::read(&key).unwrap();
    let wrong = fixture_key(root.path(), "other");
    let wrong_bytes = std::fs::read(wrong.key_path()).unwrap();
    std::fs::write(&key, &wrong_bytes).unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services = Services::new(runtime.handle(), source(root.path()));
    assert_eq!(
        run(&services, rename(root.path(), "blocked"), 1).result,
        Some(Err(OperationError::CryptoKeyUnavailable))
    );
    assert!(std::fs::read(&path).unwrap() == before);
    assert!(backups(root.path()).is_empty());
    std::fs::write(&key, original).unwrap();
    assert_eq!(
        run(&services, rename(root.path(), "migrated"), 2).result,
        Some(Ok(Outcome::Saved))
    );
    std::fs::write(&key, &wrong_bytes).unwrap();
    let Operation::EditAccount(mut request, mut review) = rename(root.path(), "blocked") else {
        panic!()
    };
    request.cookies_json = Some(Secret::new(r#"{"session":"new"}"#));
    let conn = Connection::open(&path).unwrap();
    review.revision = Some(credentials::revision(
        &checkin_repo::get_account_by_id(&conn, &review.initial.id)
            .unwrap()
            .unwrap(),
        &checkin_repo::get_provider_by_id(&conn, "p")
            .unwrap()
            .unwrap(),
    ));
    assert_eq!(
        run(&services, Operation::EditAccount(request, review), 3).result,
        Some(Err(OperationError::CryptoKeyUnavailable))
    );
    assert_eq!(
        run(&services, add_account(&path), 4).result,
        Some(Err(OperationError::CryptoKeyUnavailable))
    );
    assert_eq!(
        run(&services, rename(root.path(), "metadata only"), 5).result,
        Some(Ok(Outcome::Saved))
    );
    runtime.shutdown();
    assert!(std::fs::read(key).unwrap() == wrong_bytes);
    let rows = checkin_repo::get_all_accounts(&Connection::open(path).unwrap()).unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].cookies_json_encrypted == ciphertext);
}

#[test]
fn interrupted_upgrade_rolls_back_all_columns_and_markers() {
    let root = tempfile::tempdir().unwrap();
    legacy(root.path());
    let conn = Connection::open(root.path().join("checkin.db")).unwrap();
    conn.execute_batch("CREATE TRIGGER fail_midway BEFORE INSERT ON migrations WHEN NEW.version=15 BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services = Services::new(runtime.handle(), source(root.path()));
    assert_eq!(
        run(&services, rename(root.path(), "blocked"), 1).result,
        Some(Err(OperationError::MigrationFailed))
    );
    assert_eq!(backups(root.path()).len(), 1);
    assert!(
        conn.prepare("SELECT error_code FROM checkin_records")
            .is_err()
    );
    assert!(
        conn.prepare("SELECT builtin_id FROM checkin_providers")
            .is_err()
    );
    assert!(!database::migrations::is_migration_applied(&conn, 8).unwrap());
    assert_eq!(
        conn.query_row("SELECT name FROM checkin_accounts", [], |r| r
            .get::<_, String>(0))
            .unwrap(),
        "Legacy"
    );
    conn.execute_batch("DROP TRIGGER fail_midway").unwrap();
    assert_eq!(
        run(&services, rename(root.path(), "retry"), 2).result,
        Some(Ok(Outcome::Saved))
    );
    runtime.shutdown();
}

#[test]
fn concurrent_clients_upgrade_once_and_leave_unrelated_tables_alone() {
    let root = tempfile::tempdir().unwrap();
    legacy(root.path());
    let db = root.path().join("checkin.db");
    let crypto = root.path().join("checkin-crypto");
    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                barrier.wait();
                ccr_checkin::prepare_native_write(&db, &crypto).unwrap();
            });
        }
    });
    assert_eq!(backups(root.path()).len(), 1);
    let conn = Connection::open(db).unwrap();
    assert_eq!(
        conn.query_row(
            "SELECT group_concat(version) FROM (SELECT version FROM migrations ORDER BY version)",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "1,8,15"
    );
    assert_eq!(
        conn.query_row("SELECT value FROM unrelated", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "keep"
    );
}

#[test]
fn first_account_key_directory_failure_is_storage_not_a_request_to_restore() {
    let root = tempfile::tempdir().unwrap();
    let source = source(root.path());
    let owner = CheckinOperations::default();
    let mut storage = owner.storage(&source).unwrap();
    let provider = storage
        .providers()
        .create(provider("https://fixture.invalid"))
        .unwrap();
    let occupied = root.path().join("occupied");
    std::fs::write(&occupied, "fixture").unwrap();
    storage.crypto = occupied.join("directory");
    let operation = Operation::AddAccount(
        account(provider.id.clone()),
        EnrollmentTarget::capture(&provider),
    );
    let result = tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(execute(&storage, &source, &owner, operation));
    assert_eq!(result, Err(OperationError::Storage));
    assert!(storage.accounts().load_all().unwrap().is_empty());
}

fn advance_schema(root: &Path) -> Connection {
    let other = Connection::open(root.join("checkin.db")).unwrap();
    other
        .execute_batch(
            "INSERT INTO migrations(version,name,applied_at) VALUES(999,'future','2026-01-01')",
        )
        .unwrap();
    other
}

#[tokio::test]
async fn future_marker_after_admission_blocks_first_enrollment_before_key_creation() {
    let root = tempfile::tempdir().unwrap();
    let source = source(root.path());
    let owner = CheckinOperations::default();
    let storage = owner.storage(&source).unwrap();
    let site = storage
        .providers()
        .create(provider("https://fixture.invalid"))
        .unwrap();
    let enrollment =
        Operation::AddAccount(account(site.id.clone()), EnrollmentTarget::capture(&site));
    let _other = advance_schema(root.path());
    let result = execute(&storage, &source, &owner, enrollment).await;
    assert_eq!(result, Err(OperationError::Incompatible));
    assert!(!storage.crypto.join("crypto.key").exists());
    assert!(storage.accounts().load_all().unwrap().is_empty());
}

#[tokio::test]
async fn future_marker_after_admission_rejects_management_changes_without_writes() {
    let root = tempfile::tempdir().unwrap();
    legacy(root.path());
    let source = source(root.path());
    let owner = CheckinOperations::default();
    let storage = owner.storage(&source).unwrap();
    let CheckinSnapshot::Accounts(data) = read_source(&source).unwrap() else {
        panic!()
    };
    let account_target = ChangeTarget::from(&data.accounts[0]);
    let pending_rename = rename(root.path(), "changed");
    let target = EnrollmentTarget::capture(&storage.providers().get("p").unwrap());
    let other = advance_schema(root.path());
    let version = || {
        other
            .query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    let before = version();
    let commands = [
        Operation::AddProvider(provider("https://another.invalid")),
        Operation::AddBuiltin("builtin-anyrouter".into()),
        Operation::UpdateProvider(
            target.clone(),
            Box::new(serde_json::from_str(r#"{"name":"changed"}"#).unwrap()),
            1,
        ),
        Operation::DeleteProvider(target.clone()),
        pending_rename,
        Operation::Extended(ExtendedCommand::CdkCredentials {
            target: target.clone(),
            account: CredentialTarget::from(&data.accounts[0]),
            patch: Secret::from(r#"{"x666_access_token":"fixture"}"#),
        }),
        Operation::Extended(ExtendedCommand::WafSave {
            provider: target.clone(),
            cookies: Secret::from(r#"{"cookie":"fixture"}"#),
        }),
        Operation::Extended(ExtendedCommand::WafDelete(target)),
        Operation::Extended(ExtendedCommand::Change(
            AccountChange::Delete,
            vec![account_target.clone()],
        )),
        Operation::Extended(ExtendedCommand::Change(
            AccountChange::Enabled(false),
            vec![account_target],
        )),
    ];
    for (index, command) in commands.into_iter().enumerate() {
        assert_eq!(
            execute(&storage, &source, &owner, command).await,
            Err(OperationError::Incompatible),
            "management command {index}",
        );
    }
    assert_eq!(version(), before);
}

#[tokio::test]
async fn management_waf_cleanup_rollback_cannot_autocommit_a_new_cookie() {
    let root = tempfile::tempdir().unwrap();
    legacy(root.path());
    let source = source(root.path());
    let owner = CheckinOperations::default();
    let storage = owner.storage(&source).unwrap();
    let conn = Connection::open(root.path().join("checkin.db")).unwrap();
    conn.execute_batch(
        "INSERT INTO checkin_waf_cookies(provider_id,cookies_json,fetched_at,expires_at)
         VALUES('expired','{}','2000-01-01','2000-01-02');
         CREATE TRIGGER fail_cleanup BEFORE DELETE ON checkin_waf_cookies
         BEGIN SELECT RAISE(ROLLBACK, 'fixture rollback'); END;",
    )
    .unwrap();
    let command = Operation::Extended(ExtendedCommand::WafSave {
        provider: EnrollmentTarget::capture(&storage.providers().get("p").unwrap()),
        cookies: Secret::from(r#"{"cf_clearance":"fixture"}"#),
    });
    assert_eq!(
        execute(&storage, &source, &owner, command).await,
        Err(OperationError::Storage)
    );
    let cached: String = conn
        .query_row(
            "SELECT group_concat(provider_id) FROM checkin_waf_cookies",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(cached, "expired");
}

#[tokio::test]
async fn management_provider_reads_recognize_an_incompatible_renamed_column() {
    let root = tempfile::tempdir().unwrap();
    legacy(root.path());
    let source = source(root.path());
    let owner = CheckinOperations::default();
    let storage = owner.storage(&source).unwrap();
    let target = EnrollmentTarget::capture(&storage.providers().get("p").unwrap());
    let other = advance_schema(root.path());
    other
        .execute_batch("ALTER TABLE checkin_providers RENAME COLUMN builtin_id TO future_id")
        .unwrap();
    let mut errors = Vec::new();
    for command in [
        Operation::UpdateProvider(
            target.clone(),
            Box::new(serde_json::from_str(r#"{"name":"changed"}"#).unwrap()),
            1,
        ),
        Operation::Extended(ExtendedCommand::WafSave {
            provider: target.clone(),
            cookies: Secret::from(r#"{"cookie":"fixture"}"#),
        }),
        Operation::Extended(ExtendedCommand::WafDelete(target.clone())),
    ] {
        errors.push(execute(&storage, &source, &owner, command).await);
    }
    assert_eq!(errors, vec![Err(OperationError::Incompatible); 3]);
}

fn assert_preview_error(services: &Services, path: PathBuf, expected: OperationError) {
    let mut preview = services.checkin_import_preview(key(10), path).unwrap();
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        loop {
            if let ccr_app::runtime::TaskEvent::Terminal(result) = preview.next().await.unwrap() {
                let Completion::Failed(error) = result.as_ref() else {
                    panic!("expected preview failure")
                };
                assert_eq!(*error, expected);
                break;
            }
        }
    });
}

#[test]
fn malformed_key_blocks_import_preview_before_backup() {
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services = Services::new(runtime.handle(), source(root.path()));
    let path = root.path().join("source.json");
    let paths = transfer::TransferPaths::capture(&services.source).unwrap();
    let db = paths.database;
    let crypto = paths.crypto;
    Connection::open(&db)
        .unwrap()
        .execute_batch(database::schema::CREATE_TABLES_SQL)
        .unwrap();
    std::fs::create_dir(&crypto).unwrap();
    std::fs::write(crypto.join("crypto.key"), b"invalid-fixture").unwrap();
    std::fs::write(
        &path,
        serde_json::to_vec(&ExportData::new(vec![], vec![])).unwrap(),
    )
    .unwrap();
    let before = std::fs::read(&db).unwrap();
    assert_preview_error(&services, path, OperationError::CryptoKeyUnavailable);
    assert!(!crypto.join("backups").exists());
    assert_eq!(
        std::fs::read(crypto.join("crypto.key")).unwrap(),
        b"invalid-fixture"
    );
    assert_eq!(before, std::fs::read(&db).unwrap());
    runtime.shutdown();
}

#[test]
fn write_failure_after_import_backup_preserves_receipt_and_recovery_action() {
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services = Services::new(runtime.handle(), source(root.path()));
    let path = root.path().join("source.json");
    let paths = transfer::TransferPaths::capture(&services.source).unwrap();
    let db = paths.database;
    let crypto = paths.crypto;
    let conn = Connection::open(&db).unwrap();
    conn.execute_batch(database::schema::CREATE_TABLES_SQL)
        .unwrap();
    conn.execute_batch(
        "CREATE TRIGGER fail_insert BEFORE INSERT ON checkin_providers
         BEGIN SELECT RAISE(ABORT, 'blocked'); END;",
    )
    .unwrap();
    drop(conn);
    let site = CheckinProvider::new("Import".into(), "https://example.invalid".into());
    std::fs::write(
        &path,
        serde_json::to_vec(&ExportData::new(vec![site], vec![])).unwrap(),
    )
    .unwrap();
    let session = ccr_checkin::ExportManager::preview_file_at(&path, &db, &crypto).unwrap();
    let state = run(
        &services,
        Operation::Extended(ExtendedCommand::Import {
            session: Arc::new(session),
            overwrite: false,
        }),
        1,
    );
    assert_eq!(state.result, Some(Err(OperationError::Storage)));
    let Some(ExtendedReport::Imported(receipt)) = state.extended.as_deref() else {
        panic!("missing backup receipt");
    };
    assert!(
        crypto
            .join("backups")
            .join(&receipt.backup.as_ref().unwrap().file)
            .is_file()
    );
    assert!(!receipt.counts.success);
    assert_eq!(receipt.counts.providers_imported, 0);
    assert_eq!(receipt.counts.accounts_imported, 0);
    runtime.shutdown();
}

#[test]
fn future_database_cannot_be_mistaken_for_an_empty_or_writable_catalog() {
    let root = tempfile::tempdir().unwrap();
    legacy(root.path());
    let path = root.path().join("checkin.db");
    let pending = add_account(&path);
    let pending_rename = rename(root.path(), "blocked");
    Connection::open(&path)
        .unwrap()
        .execute(
            "INSERT INTO migrations(version,name,applied_at) VALUES(999,'future','2026-01-01')",
            [],
        )
        .unwrap();
    let before = std::fs::read(&path).unwrap();
    assert_eq!(public_read(root.path()), Err(CheckinError::Incompatible));
    let runtime = RuntimeOwner::new().unwrap();
    let services = Services::new(runtime.handle(), source(root.path()));
    let config = root.path().join("source.json");
    std::fs::write(
        &config,
        serde_json::to_vec(&ExportData::new(vec![], vec![])).unwrap(),
    )
    .unwrap();
    assert_preview_error(&services, config, OperationError::Incompatible);
    assert_eq!(
        run(&services, pending_rename, 1).result,
        Some(Err(OperationError::Incompatible))
    );
    assert_eq!(
        run(&services, pending, 2).result,
        Some(Err(OperationError::Incompatible))
    );
    runtime.shutdown();
    assert!(std::fs::read(path).unwrap() == before);
    assert!(backups(root.path()).is_empty());
}

fn backups(root: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(root)
        .unwrap()
        .map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "bak"))
        .collect()
}

#[test]
fn rename_keeps_concurrent_tauri_credentials_and_extra_config() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static WAITING: AtomicBool = AtomicBool::new(false);
    fn wait_for_lock(attempt: i32) -> bool {
        WAITING.store(true, Ordering::Release);
        std::thread::sleep(Duration::from_millis(1));
        attempt < 5000
    }
    fn commit_ahead_of(tx: rusqlite::Transaction<'_>, write: impl FnOnce() + Send) {
        WAITING.store(false, Ordering::Release);
        std::thread::scope(|scope| {
            let updating = scope.spawn(write);
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while !WAITING.load(Ordering::Acquire) {
                assert!(std::time::Instant::now() < deadline);
                std::thread::yield_now();
            }
            tx.commit().unwrap();
            updating.join().unwrap();
        });
    }
    let root = tempfile::tempdir().unwrap();
    legacy(root.path());
    let path = root.path().join("checkin.db");
    let crypto = root.path().join("checkin-crypto");
    ccr_checkin::prepare_native_write(&path, &crypto).unwrap();
    let pool = database::create_pool(
        &path,
        Some(database::PoolConfig {
            max_size: 1,
            min_idle: Some(1),
            ..Default::default()
        }),
    )
    .unwrap();
    pool.get()
        .unwrap()
        .busy_handler(Some(wait_for_lock))
        .unwrap();
    let providers = ProviderManager::with_db(DbAccess::Pool(pool.clone()));
    let manager = AccountManager::with_db(&crypto, DbAccess::Pool(pool.clone()));
    let mut other = Connection::open(&path).unwrap();
    let tx = other
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    let encrypted = CryptoManager::load_existing(&crypto)
        .unwrap()
        .encrypt(r#"{"session":"concurrent"}"#)
        .unwrap();
    tx.execute(
        "UPDATE checkin_accounts SET cookies_json_encrypted=?1, extra_config='{}' WHERE id='a'",
        [&encrypted],
    )
    .unwrap();
    let Operation::EditAccount(request, review) = rename(root.path(), "new name") else {
        panic!()
    };
    commit_ahead_of(tx, || {
        let storage = Storage {
            db: DbAccess::Pool(pool.clone()),
            crypto: crypto.clone(),
            locks: Some(root.path().join("checkin-locks")),
        };
        update_account(&storage, request, *review).unwrap();
    });
    let saved = manager.get("a").unwrap();
    assert_eq!(saved.name, "new name");
    assert_eq!(saved.extra_config, "{}");
    assert!(saved.cookies_json_encrypted == encrypted);

    let Operation::EditAccount(mut unchecked, review) = rename(root.path(), "unreviewed") else {
        panic!()
    };
    unchecked.api_user = Some("must stay out".into());
    let runtime = RuntimeOwner::new().unwrap();
    let services = Services::new(runtime.handle(), source(root.path()));
    assert_eq!(
        run(&services, Operation::EditAccount(unchecked, review), 3).result,
        Some(Err(OperationError::TargetsChanged))
    );
    assert!(manager.get("a").unwrap().api_user == "7");
    runtime.shutdown();

    let tx = other
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    tx.execute(
        r#"UPDATE checkin_accounts SET extra_config='{"extension":42}' WHERE id='a'"#,
        [],
    )
    .unwrap();
    commit_ahead_of(tx, || {
        ccr_checkin::services::cdk_recharge::update_credentials(
            &crypto,
            DbAccess::Pool(pool),
            "a",
            &Secret::new(r#"{"x666_access_token":"controlled"}"#),
        )
        .unwrap();
    });
    let extra: serde_json::Value =
        serde_json::from_str(&manager.get("a").unwrap().extra_config).unwrap();
    assert!(extra["extension"] == 42 && !extra.to_string().contains("controlled"));

    let tx = other
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    tx.execute(
        "UPDATE checkin_providers SET base_url='https://new.invalid', enabled=0 WHERE id='p'",
        [],
    )
    .unwrap();
    let request = serde_json::from_value(serde_json::json!({"name": "renamed"})).unwrap();
    commit_ahead_of(tx, || {
        providers.update("p", request).unwrap();
    });
    let provider = providers.get("p").unwrap();
    assert_eq!(provider.name, "renamed");
    assert_eq!(provider.base_url, "https://new.invalid");
    assert!(!provider.enabled);
}

#[test]
fn tauri_startup_and_legacy_inserts_survive_native_upgrade() {
    let root = tempfile::tempdir().unwrap();
    let encrypted = legacy(root.path());
    let path = root.path().join("checkin.db");
    let crypto = root.path().join("checkin-crypto");
    let runtime = RuntimeOwner::new().unwrap();
    let services = Services::new(runtime.handle(), source(root.path()));
    assert_eq!(
        run(&services, rename(root.path(), "GPUI"), 1).result,
        Some(Ok(Outcome::Saved))
    );
    let home = root.path().join("empty-home");
    let pool = database::create_app_pool_at(&path, &home).unwrap();
    let conn = pool.get().unwrap();
    assert!(database::migrations::is_migration_applied(&conn, 18).unwrap());
    conn.execute_batch("INSERT INTO checkin_providers
        (id,name,base_url,checkin_path,balance_path,user_info_path,auth_header,auth_prefix,enabled,created_at)
        VALUES ('second','Tauri','https://second.invalid','/in','/balance','/user','Cookie','',1,'2025-06-01T00:00:00Z');
        INSERT INTO checkin_records (id,account_id,status,message,reward,balance_before,balance_after,checked_in_at)
        VALUES ('second-record','a','success',NULL,'1',6,7,'2025-06-01T00:00:00Z');").unwrap();
    let old = AccountManager::with_db(&crypto, DbAccess::Pool(pool.clone()));
    assert_eq!(old.get("a").unwrap().name, "GPUI");
    let created = old.create(account("second".into())).unwrap();
    let snapshot = run(&services, Operation::Manage, 2);
    let rows = snapshot.snapshot.as_ref().unwrap();
    assert_eq!(rows.providers.len(), 2);
    assert_eq!(rows.accounts.len(), 2);
    assert!(
        rows.accounts
            .iter()
            .any(|a| a.id == created.id && a.provider_id == "second")
    );
    let page = services
        .checkin_records(&RecordQuery::default())
        .unwrap()
        .unwrap();
    assert_eq!(page.total, 2);
    assert!(
        page.rows
            .iter()
            .any(|row| row.id == "second-record" && row.error_code.is_none())
    );
    assert_eq!(
        run(&services, rename(root.path(), "After Tauri"), 3).result,
        Some(Ok(Outcome::Saved))
    );
    let original = old.get("a").unwrap();
    assert_eq!(original.name, "After Tauri");
    assert!(original.cookies_json_encrypted == encrypted);
    assert!(old.get_cookies_json("a").unwrap().0.expose() == r#"{"session":"synthetic"}"#);
    runtime.shutdown();
}

#[test]
fn first_write_preserves_the_old_client_and_one_verified_preimage() {
    let root = tempfile::tempdir().unwrap();
    let ciphertext = legacy(root.path());
    let conn = Connection::open(root.path().join("checkin.db")).unwrap();
    conn.execute_batch("PRAGMA journal_mode=WAL; INSERT INTO unrelated VALUES ('wal');")
        .unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    for (index, name) in ["GPUI", "Again"].into_iter().enumerate() {
        let services = Services::new(runtime.handle(), source(root.path()));
        assert_eq!(
            run(&services, rename(root.path(), name), index as u64).result,
            Some(Ok(Outcome::Saved))
        );
        let saved = checkin_repo::get_account_by_id(&conn, "a")
            .unwrap()
            .unwrap();
        assert_eq!(saved.name, name);
        assert!(!saved.enabled);
        assert_eq!(saved.provider_id, "p");
        assert!(saved.cookies_json_encrypted == ciphertext);
        assert_eq!(saved.extra_config, r#"{"legacy":true}"#);
        let crypto = CryptoManager::load_existing(&root.path().join("checkin-crypto")).unwrap();
        assert!(crypto.decrypt(&ciphertext).unwrap().expose() == r#"{"session":"synthetic"}"#);
        conn.execute("UPDATE checkin_accounts SET name='Tauri' WHERE id='a'", [])
            .unwrap();
        let CheckinSnapshot::Accounts(data) = public_read(root.path()).unwrap() else {
            panic!()
        };
        assert_eq!(data.accounts[0].name, "Tauri");
    }
    runtime.shutdown();
    let paths = backups(root.path());
    assert_eq!(paths.len(), 1);
    let snapshot =
        Connection::open_with_flags(&paths[0], OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(
        snapshot
            .query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "ok"
    );
    assert_eq!(
        snapshot
            .query_row("SELECT name FROM checkin_accounts", [], |r| r
                .get::<_, String>(0))
            .unwrap(),
        "Legacy"
    );
    assert!(
        snapshot
            .prepare("SELECT builtin_id FROM checkin_providers")
            .is_err()
    );
    for database in [&conn, &snapshot] {
        for (table, count) in [
            ("unrelated", 2),
            ("checkin_balances", 1),
            ("checkin_records", 1),
            ("checkin_providers", 1),
            ("checkin_accounts", 1),
        ] {
            assert_eq!(
                database
                    .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                        .get::<_, i64>(0))
                    .unwrap(),
                count
            );
        }
    }
}
