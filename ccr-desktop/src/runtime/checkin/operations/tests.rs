#![allow(clippy::unwrap_used)]
use super::*;
use ccr_app::runtime::{Platform, RuntimeOwner};
use ccr_checkin::BalanceManager;
use ccr_core::Secret;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
#[path = "balance_tests.rs"]
mod balance_tests;
#[path = "compat_tests.rs"]
mod compat_tests;
#[path = "job_tests.rs"]
mod job_tests;

pub(super) fn credential_target(services: &Services, id: &str) -> CredentialTarget {
    let CheckinSnapshot::Accounts(data) = read_source(&services.source).unwrap() else {
        panic!("expected the test account");
    };
    CredentialTarget::from(data.accounts.iter().find(|a| a.id == id).unwrap())
}

fn record_target(services: &Services, id: &str) -> RecordTarget {
    let CheckinSnapshot::Accounts(data) = read_source(&services.source).unwrap() else {
        panic!("expected the test account");
    };
    data.accounts
        .iter()
        .find(|a| a.id == id)
        .and_then(CheckinAccountRow::record_target)
        .unwrap()
}
async fn read_headers(socket: &mut tokio::net::TcpStream) -> String {
    let mut bytes = Vec::new();
    let mut buffer = [0; 2048];
    while !bytes.windows(4).any(|part| part == b"\r\n\r\n") {
        let count = socket.read(&mut buffer).await.unwrap();
        assert!(count > 0 && bytes.len() < 16 * 1024);
        bytes.extend_from_slice(&buffer[..count]);
    }
    String::from_utf8(bytes).unwrap()
}

fn source(root: &Path) -> ConfigSource {
    ConfigSource::Fixture {
        profiles: root.join("profiles.toml"),
        registry: root.join("registry.toml"),
        delay: Duration::ZERO,
    }
}
fn provider(url: &str) -> CreateProviderRequest {
    CreateProviderRequest {
        name: "Fixture".into(),
        base_url: url.into(),
        checkin_path: None,
        balance_path: None,
        user_info_path: None,
        auth_header: None,
        auth_prefix: None,
        builtin_id: None,
    }
}
fn account(provider_id: String) -> CreateAccountRequest {
    CreateAccountRequest {
        provider_id,
        name: "Fixture account".into(),
        cookies_json: Secret::new(r#"{"session":"fixture-secret"}"#),
        api_user: "7".into(),
        extra_config: "{}".into(),
    }
}
pub(super) fn reviewed_edit(
    source: &ConfigSource,
    id: &str,
    request: UpdateAccountRequest,
    revision: Option<String>,
) -> Operation {
    let CheckinSnapshot::Accounts(data) = read_source(source).unwrap() else {
        panic!()
    };
    let initial = data.accounts.into_iter().find(|row| row.id == id).unwrap();
    Operation::EditAccount(
        request,
        Box::new(AccountReview {
            token: None,
            initial,
            revision,
            profile: None,
        }),
    )
}

fn enroll(services: &Services, request: CreateAccountRequest) -> Operation {
    let state = services.checkin_operation_state();
    let provider = state
        .snapshot
        .as_ref()
        .unwrap()
        .providers
        .iter()
        .find(|p| p.id == request.provider_id)
        .unwrap();
    Operation::AddAccount(request, EnrollmentTarget::capture(provider))
}
fn key(n: u64) -> RequestKey {
    RequestKey {
        environment: EnvironmentId::Local("fixture".into()),
        platform: Platform::Claude,
        generation: n,
        request_id: n,
    }
}
fn run(services: &Services, operation: Operation, n: u64) -> Arc<OperationState> {
    services.start_checkin(key(n), operation).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    loop {
        let state = services.checkin_operation_state();
        if !state.busy {
            return state;
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
}
#[test]
fn detail_actions_refuse_a_same_site_replacement_before_credentials_or_http() {
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services =
        Services::new(runtime.handle(), source(root.path())).with_checkin_loopback_fixture();
    let destination = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    destination.set_nonblocking(true).unwrap();
    let url = format!("http://{}", destination.local_addr().unwrap());
    let created = run(&services, Operation::AddProvider(provider(&url)), 1);
    let site = &created.snapshot.as_ref().unwrap().providers[0];
    let target = EnrollmentTarget::capture(site);
    let id = run(&services, enroll(&services, account(site.id.clone())), 2)
        .created_account
        .clone()
        .unwrap();
    let commands = [
        ExtendedCommand::CdkCredentials {
            target: target.clone(),
            account: credential_target(&services, &id),
            patch: Secret::new(r#"{"x666_access_token":"test-only"}"#),
        },
        ExtendedCommand::Inspect(InspectionCommand::Connection(
            credential_target(&services, &id),
            target,
        )),
    ];
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let read = || {
        checkin_repo::get_account_by_id(&db, &id)
            .unwrap()
            .unwrap()
            .extra_config
    };
    let before = read();
    db.execute(
        "UPDATE checkin_accounts SET created_at='2025-01-01 00:00:00'",
        [],
    )
    .unwrap();
    for command in commands {
        assert_eq!(
            run(&services, Operation::Extended(command), 3).result,
            Some(Err(OperationError::TargetsChanged))
        );
    }
    assert_eq!(read(), before);
    assert!(matches!(destination.accept(), Err(e) if e.kind()==std::io::ErrorKind::WouldBlock));
    runtime.shutdown();
}

#[test]
fn stale_provider_selection_refuses_diagnostics_or_cookie_replay_to_another_address() {
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services =
        Services::new(runtime.handle(), source(root.path())).with_checkin_loopback_fixture();
    let destination = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    destination.set_nonblocking(true).unwrap();
    let created = run(
        &services,
        Operation::AddProvider(provider("http://127.0.0.1:1")),
        1,
    );
    let provider = &created.snapshot.as_ref().unwrap().providers[0];
    let target = EnrollmentTarget::capture(provider);
    let id = run(
        &services,
        enroll(&services, account(provider.id.clone())),
        2,
    )
    .created_account
    .clone()
    .unwrap();
    let storage = services
        .checkin_operations
        .storage(&services.source)
        .unwrap();
    let changed = format!("http://{}", destination.local_addr().unwrap());
    let toggle = serde_json::from_str(r#"{"enabled":false}"#).unwrap();
    assert_eq!(
        run(
            &services,
            Operation::UpdateProvider(target.clone(), Box::new(toggle), 0),
            3
        )
        .result,
        Some(Err(OperationError::TargetsChanged))
    );
    assert!(storage.providers().get(&target.id).unwrap().enabled);
    let before = storage.accounts().get(&id).unwrap().extra_config;
    let reviewed_account = credential_target(&services, &id);
    let conn = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    conn.execute("UPDATE checkin_providers SET base_url=?1", [changed])
        .unwrap();
    let cache = ccr_checkin::WafCookieManager::with_db(storage.db.clone());
    cache
        .save(&target.id, [("acw_tc".into(), "new".into())].into())
        .unwrap();
    for command in [
        ExtendedCommand::CdkCredentials {
            target: target.clone(),
            account: reviewed_account.clone(),
            patch: Secret::new(r#"{"x666_access_token":"stale"}"#),
        },
        ExtendedCommand::WafDelete(target.clone()),
        ExtendedCommand::WafSave {
            provider: target.clone(),
            cookies: Secret::new(r#"{"session":"test-only"}"#),
        },
        ExtendedCommand::Inspect(InspectionCommand::Connection(
            reviewed_account.clone(),
            target.clone(),
        )),
        ExtendedCommand::Inspect(InspectionCommand::Waf(reviewed_account, target.clone())),
    ] {
        assert_eq!(
            run(&services, Operation::Extended(command), 3).result,
            Some(Err(OperationError::TargetsChanged))
        );
    }
    assert_eq!(
        cache.get_valid(&target.id).unwrap().unwrap()["acw_tc"],
        "new"
    );
    assert!(storage.accounts().get(&id).unwrap().extra_config == before);
    assert!(matches!(destination.accept(),Err(e) if e.kind()==std::io::ErrorKind::WouldBlock));
    runtime.shutdown();
}

#[test]
fn provider_form_validates_before_initialization_and_normalizes_the_saved_site() {
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services = Services::new(runtime.handle(), source(root.path()));
    let mut invalid = provider("https://safe.invalid");
    invalid.balance_path = Some(".other.invalid/quota".into());
    let mut injected = provider("https://safe.invalid");
    injected.auth_header = Some("Header\r\nX-Injection".into());
    let mut token_name = provider("https://safe.invalid");
    token_name.name = format!("nap_{}", "k".repeat(43));
    let mut token_prefix = provider("https://safe.invalid");
    token_prefix.auth_prefix = Some(token_name.name.clone());
    for candidate in [
        invalid,
        injected,
        token_name,
        token_prefix,
        provider("http://untrusted.invalid"),
    ] {
        assert_eq!(
            run(&services, Operation::AddProvider(candidate), 1).result,
            Some(Err(OperationError::Invalid))
        );
        assert!(!root.path().join("checkin.db").exists());
    }
    let mut valid = provider(" https://SAFE.invalid:443/deployment/ ");
    valid.name = " Custom ".into();
    let saved = run(&services, Operation::AddProvider(valid), 2);
    let saved = &saved.snapshot.as_ref().unwrap().providers[0];
    assert_eq!(saved.name, "Custom");
    assert_eq!(saved.base_url, "https://safe.invalid/deployment");
    assert!(!root.path().join("checkin-crypto").exists());
    runtime.shutdown();
}

#[test]
fn invalid_first_save_and_vanished_provider_leave_empty_fixture_untouched() {
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services = Services::new(runtime.handle(), source(root.path()));
    for (n, op) in [
        Operation::AddProvider(provider("bad url")),
        Operation::AddAccount(
            account("vanished".into()),
            EnrollmentTarget::capture(&provider("https://fixture.invalid").into_provider()),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            run(&services, op, n as u64).result,
            Some(Err(OperationError::Invalid))
        );
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
    }
    runtime.shutdown();
}

#[test]
fn encrypted_crud_isolated_and_detached_results_survive() {
    let root = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services = Services::new(runtime.handle(), source(root.path()));
    let observer = services.observe_checkin();
    drop(observer);
    let result = run(
        &services,
        Operation::AddProvider(provider("https://fixture.invalid")),
        1,
    );
    assert_eq!(result.result, Some(Ok(Outcome::Saved)));
    let id = result.snapshot.as_ref().unwrap().providers[0].id.clone();
    let target = EnrollmentTarget::capture(&result.snapshot.as_ref().unwrap().providers[0]);
    let result = run(&services, enroll(&services, account(id.clone())), 2);
    let account_id = result.snapshot.as_ref().unwrap().accounts[0].id.clone();
    let storage = services
        .checkin_operations
        .storage(&services.source)
        .unwrap();
    let encrypted = storage
        .accounts()
        .get(&account_id)
        .unwrap()
        .cookies_json_encrypted;
    assert!(!encrypted.contains("fixture-secret"));
    assert_eq!(
        storage
            .accounts()
            .get_cookies_json(&account_id)
            .unwrap()
            .0
            .expose(),
        r#"{"session":"fixture-secret"}"#
    );
    assert_eq!(
        run(&services, Operation::Balance(account_id.clone()), 3).result,
        Some(Err(OperationError::FixtureNetwork))
    );
    let request = UpdateAccountRequest {
        name: Some("Renamed".into()),
        cookies_json: None,
        api_user: None,
        enabled: Some(false),
        extra_config: None,
    };
    assert_eq!(
        run(
            &services,
            reviewed_edit(&services.source, &account_id, request, None),
            3
        )
        .result,
        Some(Ok(Outcome::Saved))
    );
    assert_eq!(
        storage
            .accounts()
            .get(&account_id)
            .unwrap()
            .cookies_json_encrypted,
        encrypted
    );
    assert_eq!(
        run(&services, Operation::DeleteProvider(target.clone()), 4).result,
        Some(Err(OperationError::ProviderInUse))
    );
    assert_eq!(
        run(&services, Operation::Balance(account_id.clone()), 5).result,
        Some(Err(OperationError::ProviderUnavailable))
    );
    let service = CheckinService::with_db_and_client(
        storage.crypto.clone(),
        storage.db.clone(),
        reqwest::Client::new(),
    );
    let result = tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(service.checkin(&account_id))
        .unwrap();
    assert_eq!(result.status, CheckinStatus::Skipped);
    assert_eq!(
        services
            .checkin_records(&RecordQuery {
                account: Some(record_target(&services, &account_id)),
                ..Default::default()
            })
            .unwrap()
            .unwrap()
            .rows
            .len(),
        1
    );
    let second = Services::new(runtime.handle(), source(other.path()));
    assert!(
        run(&second, Operation::Manage, 7)
            .snapshot
            .as_ref()
            .unwrap()
            .accounts
            .is_empty()
    );
    let CheckinSnapshot::Accounts(data) = read_source(&services.source).unwrap() else {
        panic!()
    };
    let account_target = ChangeTarget::from(&data.accounts[0]);
    assert_eq!(account_target.id, account_id);
    assert_eq!(
        run(
            &services,
            Operation::Extended(ExtendedCommand::Change(
                AccountChange::Delete,
                vec![account_target],
            )),
            8
        )
        .result,
        Some(Ok(Outcome::Extended))
    );
    assert_eq!(
        run(&services, Operation::DeleteProvider(target), 9).result,
        Some(Ok(Outcome::Deleted))
    );
    let late = services.observe_checkin();
    assert_eq!(late.borrow().result, Some(Ok(Outcome::Deleted)));
    runtime.shutdown();
    let mut reviewed = Some(Operation::Manage);
    assert_eq!(
        services.try_start_checkin(key(10), &mut reviewed),
        Err(OperationError::Interrupted)
    );
    assert!(matches!(reviewed, Some(Operation::Manage)));
    assert_eq!(late.borrow().result, Some(Ok(Outcome::Deleted)));
}
#[test]
fn ignored_catalog_insert_is_not_reported_as_saved() {
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services = Services::new(runtime.handle(), source(root.path()));
    let added = run(
        &services,
        Operation::AddProvider(provider("https://fixture.invalid")),
        1,
    );
    assert_eq!(added.result, Some(Ok(Outcome::Saved)));
    let conn = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER ignore_provider BEFORE INSERT ON checkin_providers
         BEGIN SELECT RAISE(IGNORE); END",
    )
    .unwrap();
    let repeated = run(
        &services,
        Operation::AddBuiltin("builtin-anyrouter".into()),
        2,
    );
    assert_eq!(repeated.result, Some(Err(OperationError::Storage)));
    assert_eq!(checkin_repo::get_all_providers(&conn).unwrap().len(), 1);
    runtime.shutdown();
}

#[test]
fn custom_add_deduplicates_saved_urls_without_merging_distinct_deployments() {
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services = Services::new(runtime.handle(), source(root.path()));
    let first = run(
        &services,
        Operation::AddBuiltin("builtin-anyrouter".into()),
        1,
    );
    assert_eq!(first.result, Some(Ok(Outcome::Saved)));
    for (n, url, expected) in [
        (
            2,
            "https://ANYROUTER.top:443///",
            Err(OperationError::DuplicateProvider),
        ),
        (3, "https://anyrouter.top/tenant", Ok(Outcome::Saved)),
        (
            4,
            "https://anyrouter.top/tenant/",
            Err(OperationError::DuplicateProvider),
        ),
        (5, "https://anyrouter.top/other", Ok(Outcome::Saved)),
        (
            6,
            "https://anyrouter.top/tenant/.",
            Err(OperationError::DuplicateProvider),
        ),
    ] {
        let mut request = provider(url);
        request.name = format!("Tenant {n}");
        assert_eq!(
            run(&services, Operation::AddProvider(request), n).result,
            Some(expected)
        );
    }
    let conn = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    assert_eq!(checkin_repo::get_all_providers(&conn).unwrap().len(), 3);
    runtime.shutdown();
}

#[test]
fn normalized_legacy_site_uses_its_catalog_protocol_without_backfilling() {
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services = Services::new(runtime.handle(), source(root.path()));
    let mut renamed = provider("https://X666.ME:443/");
    renamed.name = "Renamed".into();
    let result = seed_legacy_site(&services, renamed);
    let saved = &result.snapshot.as_ref().unwrap().providers[0];
    let target = EnrollmentTarget::capture(saved);
    assert!(target.available() && target.catalog.claims("builtin-x666"));
    let site = ccr_checkin::builtin_providers::resolve_builtin_for_provider(saved).unwrap();
    assert_eq!(site.id, "builtin-x666");
    assert!(!site.supports_checkin);
    assert_eq!(site.cdk_config.unwrap().cdk_type, "x666");
    let conn = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let stored = checkin_repo::get_all_providers(&conn).unwrap();
    assert_eq!(stored[0].builtin_id, None);
    assert_eq!(stored[0].base_url, "https://X666.ME:443/");
    assert!(!root.path().join("checkin-crypto").exists());
    runtime.shutdown();
}

fn seed_legacy_site(services: &Services, request: CreateProviderRequest) -> Arc<OperationState> {
    let storage = services
        .checkin_operations
        .storage(&services.source)
        .unwrap();
    storage
        .db
        .with_connection(|db| checkin_repo::insert_provider(db, &request.into_provider()))
        .unwrap();
    run(services, Operation::Manage, 1)
}

#[test]
fn explicit_builtin_add_recognizes_saved_identity_and_legacy_aliases() {
    for (name, url, saved_id) in [
        (
            "Renamed",
            "https://alias.invalid",
            Some("builtin-anyrouter"),
        ),
        ("AnyRouter", "https://alias.invalid", None),
        ("Renamed", "https://anyrouter.top/", None),
        ("AgentRouter", "https://anyrouter.top/", None),
        (
            "Other",
            "https://ANYROUTER.top:443/",
            Some("builtin-hotaru"),
        ),
        ("AnyRouter", "https://alias.invalid", Some("builtin-hotaru")),
    ] {
        let root = tempfile::tempdir().unwrap();
        let runtime = RuntimeOwner::new().unwrap();
        let services = Services::new(runtime.handle(), source(root.path()));
        let mut row = provider(url);
        row.name = name.into();
        row.builtin_id = saved_id.map(str::to_owned);
        let first = seed_legacy_site(&services, row);
        assert_eq!(first.result, Some(Ok(Outcome::Loaded)));
        let repeated = run(
            &services,
            Operation::AddBuiltin("builtin-anyrouter".into()),
            2,
        );
        assert_eq!(
            repeated.result,
            Some(Err(OperationError::DuplicateProvider))
        );
        let rows = &repeated.snapshot.as_ref().unwrap().providers;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].builtin_id.as_deref(), saved_id);
        runtime.shutdown();
    }
}

#[test]
fn real_loopback_checkin_and_balance_use_captured_database_and_crypto() {
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let http = tokio::runtime::Runtime::new().unwrap();
    let listener = http
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let addr = listener.local_addr().unwrap();
    let server = http.spawn(async move {
        for expected in [
            "GET /tenant/api/user/self",
            "POST /tenant/api/user/checkin",
            "GET /tenant/api/balance",
            "GET /tenant/api/user/self",
            "GET /tenant/api/user/self",
        ] {
            let (mut stream, _) = listener.accept().await.unwrap();
            let request = read_headers(&mut stream).await;
            assert!(request.starts_with(&format!("{expected} HTTP/")));
            assert!(request.lines().any(|line| line.to_ascii_lowercase().starts_with("cookie:")
                && line.contains("session=fixture-secret")));
            let body = if expected.starts_with("POST") {
                r#"{"success":true,"message":"ok","data":{"reward":"1 USD"}}"#
            } else {
                r#"{"success":true,"data":{"id":7,"quota":500000,"used_quota":100000}}"#
            };
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).await.unwrap();
        }
    });
    let services =
        Services::new(runtime.handle(), source(root.path())).with_checkin_loopback_fixture();
    let mut deployment = provider(&format!("http://{addr}/tenant///"));
    deployment.balance_path = Some("/api/balance".into());
    let id = run(&services, Operation::AddProvider(deployment), 1)
        .snapshot
        .as_ref()
        .unwrap()
        .providers[0]
        .id
        .clone();
    let id = run(&services, enroll(&services, account(id)), 2)
        .snapshot
        .as_ref()
        .unwrap()
        .accounts[0]
        .id
        .clone();
    assert_eq!(
        run(&services, Operation::Checkin(id.clone()), 3).result,
        Some(Ok(Outcome::Checked(CheckinStatus::Success)))
    );
    assert_eq!(
        run(&services, Operation::Balance(id.clone()), 4).result,
        Some(Ok(Outcome::BalanceUpdated))
    );
    let reviewed = EnrollmentTarget::capture(
        &services
            .checkin_operation_state()
            .snapshot
            .as_ref()
            .unwrap()
            .providers[0],
    );
    let connection = run(
        &services,
        Operation::Extended(ExtendedCommand::Inspect(InspectionCommand::Connection(
            credential_target(&services, &id),
            reviewed.clone(),
        ))),
        5,
    );
    let ExtendedReport::Inspection(result) = connection.extended.as_deref().unwrap() else {
        panic!("expected connection result")
    };
    assert!(matches!(
        result.as_ref(),
        InspectionReport::Connection { success: true, .. }
    ));
    let storage = services
        .checkin_operations
        .storage(&services.source)
        .unwrap();
    let provider_id = storage.accounts().get(&id).unwrap().provider_id;
    use ccr_checkin::protocol::Capability;
    let mut site = storage.providers().get(&provider_id).unwrap();
    let verified = connection.provider_status(&EnrollmentTarget::capture(&site));
    assert_eq!(verified.identity, Capability::Verified);
    assert_eq!(verified.checkin, Capability::Verified);
    assert_eq!(verified.balance, Capability::Verified);
    assert_eq!(verified.verification, Capability::Unknown);
    site.updated_at = Some(chrono::Utc::now());
    assert_eq!(
        connection
            .provider_status(&EnrollmentTarget::capture(&site))
            .identity,
        Capability::Declared
    );
    site.updated_at = None;
    site.base_url = "https://changed.invalid".into();
    assert_eq!(
        connection
            .provider_status(&EnrollmentTarget::capture(&site))
            .checkin,
        Capability::Declared
    );
    run(
        &services,
        Operation::Extended(ExtendedCommand::WafSave {
            provider: reviewed.clone(),
            cookies: Secret::new(r#"{"cf_clearance":"fixture"}"#),
        }),
        6,
    );
    let validation = run(
        &services,
        Operation::Extended(ExtendedCommand::Inspect(InspectionCommand::Waf(
            credential_target(&services, &id),
            reviewed.clone(),
        ))),
        7,
    );
    let ExtendedReport::Inspection(result) = validation.extended.as_deref().unwrap() else {
        panic!("expected WAF result")
    };
    assert_eq!(
        validation
            .provider_status(&EnrollmentTarget::capture(
                &storage.providers().get(&site.id).unwrap()
            ))
            .verification,
        Capability::Verified
    );
    assert!(matches!(
        result.as_ref(),
        InspectionReport::Waf {
            success: true,
            status: Some(200),
            ..
        }
    ));
    let records = services
        .checkin_records(&RecordQuery {
            account: Some(record_target(&services, &id)),
            status: Some(AttemptStatus::Success),
            ..Default::default()
        })
        .unwrap()
        .unwrap();
    assert_eq!(records.total, 1);
    assert_eq!(records.rows[0].account_id, id);
    let dashboard = services
        .checkin_account_history(
            records.rows[0].target.as_ref().unwrap(),
            chrono::Local::now().date_naive(),
            30,
        )
        .unwrap()
        .unwrap();
    assert!(dashboard.days.iter().any(|day| day.checked));
    assert!(
        dashboard
            .days
            .iter()
            .any(|day| day.balance.numbers().is_some())
    );
    http.block_on(async {
        tokio::time::timeout(Duration::from_secs(5), server)
            .await
            .unwrap()
            .unwrap()
    });
    let failed = run(
        &services,
        Operation::Extended(ExtendedCommand::Inspect(InspectionCommand::Waf(
            credential_target(&services, &id),
            reviewed.clone(),
        ))),
        8,
    );
    assert_eq!(
        failed.provider_status(&reviewed).verification,
        Capability::Failed
    );
    let mut second = account(provider_id);
    second.name = "Interrupted".into();
    second.api_user = "8".into();
    let second = run(&services, enroll(&services, second), 9)
        .created_account
        .clone()
        .unwrap();
    let conn = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let attempt = ccr_checkin::CheckinRecord::failed(
        second.clone(),
        "Interrupted".into(),
        Some("result_unknown".into()),
    );
    checkin_repo::insert_record(&conn, &attempt).unwrap();
    let pending = run(&services, Operation::Checkin(second), 10);
    assert_eq!(
        pending.provider_status(&reviewed).checkin,
        Capability::Verified
    );
    assert_eq!(
        pending.result,
        Some(Err(OperationError::PendingConfirmation))
    );
    conn.execute(
        "UPDATE checkin_accounts SET cookies_json_encrypted='not-encrypted'",
        [],
    )
    .unwrap();
    let local = run(
        &services,
        Operation::Extended(ExtendedCommand::Inspect(InspectionCommand::Connection(
            credential_target(&services, &id),
            reviewed.clone(),
        ))),
        11,
    );
    assert_eq!(
        local.provider_status(&reviewed).identity,
        Capability::Verified
    );
    let local = run(&services, Operation::Balance(id.clone()), 12);
    assert_eq!(
        local.provider_status(&reviewed).balance,
        Capability::Verified
    );
    let storage = services
        .checkin_operations
        .storage(&services.source)
        .unwrap();
    assert!(
        BalanceManager::with_db(storage.db.clone())
            .get_latest(&id)
            .unwrap()
            .is_some()
    );
    assert_eq!(
        services
            .checkin_records(&RecordQuery {
                account: Some(record_target(&services, &id)),
                ..Default::default()
            })
            .unwrap()
            .unwrap()
            .rows[0]
            .status,
        AttemptStatus::Success
    );
    runtime.shutdown();
}

#[test]
fn extended_operations_preserve_secrets_and_report_each_batch_item_without_fixture_network() {
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services = Services::new(runtime.handle(), source(root.path()));
    let provider_id = run(
        &services,
        Operation::AddProvider(provider("https://fixture.invalid")),
        1,
    )
    .snapshot
    .as_ref()
    .unwrap()
    .providers[0]
        .id
        .clone();
    let mut request = account(provider_id.clone());
    request.extra_config = r#"{"future":{"keep":true},"fuli_cookies":{"old":"retained"}}"#.into();
    let id = run(&services, enroll(&services, request), 2)
        .snapshot
        .as_ref()
        .unwrap()
        .accounts[0]
        .id
        .clone();
    let storage = services
        .checkin_operations
        .storage(&services.source)
        .unwrap();
    let misplaced = format!(r#"nap\u005f{}"#, "k".repeat(43));
    let original = storage.accounts().get(&id).unwrap().extra_config;
    let site = storage.providers().get(&provider_id).unwrap();
    for command in [
        ExtendedCommand::WafSave {
            provider: EnrollmentTarget::capture(&site),
            cookies: Secret::new(format!(r#"{{"cf_clearance":"{misplaced}"}}"#)),
        },
        ExtendedCommand::WafSave {
            provider: EnrollmentTarget::capture(&site),
            cookies: Secret::new(format!(
                r#"{{"cf_clearance":"{misplaced}","cf_clearance":"safe"}}"#
            )),
        },
        ExtendedCommand::CdkCredentials {
            target: EnrollmentTarget::capture(&site),
            account: credential_target(&services, &id),
            patch: Secret::new(format!(r#"{{"fuli_cookies":{{"session":"{misplaced}"}}}}"#)),
        },
    ] {
        assert!(matches!(
            run(&services, Operation::Extended(command), 3).result,
            Some(Err(_))
        ));
        assert_eq!(storage.accounts().get(&id).unwrap().extra_config, original);
    }
    let result = run(
        &services,
        Operation::Extended(ExtendedCommand::CdkCredentials {
            target: EnrollmentTarget::capture(&storage.providers().get(&provider_id).unwrap()),
            account: credential_target(&services, &id),
            patch: Secret::new(r#"{"fuli_cookies":{"session":"new-fixture-secret"}}"#),
        }),
        3,
    );
    assert_eq!(result.result, Some(Ok(Outcome::Extended)));
    let config: serde_json::Value =
        serde_json::from_str(&storage.accounts().get(&id).unwrap().extra_config).unwrap();
    assert_eq!(config["future"]["keep"], true);
    assert!(!config.to_string().contains("new-fixture-secret"));
    assert!(!config.to_string().contains("retained"));
    let key = ccr_checkin::CryptoManager::load_existing(&storage.crypto).unwrap();
    let clear = key
        .decrypt(config["ccr_cdk_encrypted_v1"].as_str().unwrap())
        .unwrap();
    let saved: serde_json::Value = serde_json::from_str(clear.expose()).unwrap();
    assert!(saved["fuli_cookies"]["old"] == "retained");
    assert!(saved["fuli_cookies"]["session"] == "new-fixture-secret");
    let result = run(
        &services,
        Operation::Extended(ExtendedCommand::WafSave {
            provider: EnrollmentTarget::capture(&storage.providers().get(&provider_id).unwrap()),
            cookies: Secret::new(r#"{"cf_clearance":"waf-private"}"#),
        }),
        4,
    );
    assert_eq!(result.result, Some(Ok(Outcome::Extended)));
    let result = run(
        &services,
        Operation::Extended(ExtendedCommand::Checkin(vec![id.clone(), "missing".into()])),
        6,
    );
    let ExtendedReport::Batch(rows) = result.extended.as_deref().unwrap() else {
        panic!("expected batch results")
    };
    assert_eq!(rows[0].result, Err(OperationError::FixtureNetwork));
    assert_eq!(rows[1].result, Err(OperationError::Invalid));
    assert_eq!(
        run(
            &services,
            Operation::Extended(ExtendedCommand::Recharge {
                target: EnrollmentTarget::capture(&storage.providers().get(&provider_id).unwrap()),
                account: credential_target(&services, &id),
                code: Secret::new("fixture-code")
            }),
            7
        )
        .result,
        Some(Err(OperationError::FixtureNetwork))
    );
    let stats = root.path().join("today.json");
    assert_eq!(
        run(
            &services,
            Operation::Extended(ExtendedCommand::ExportStats(stats.clone())),
            9
        )
        .result,
        Some(Ok(Outcome::Extended))
    );
    let exported: serde_json::Value =
        serde_json::from_slice(&std::fs::read(stats).unwrap()).unwrap();
    assert_eq!(exported["total_accounts"], 1);
    let CheckinSnapshot::Accounts(data) = read_source(&services.source).unwrap() else {
        panic!()
    };
    let target = ChangeTarget::from(&data.accounts[0]);
    assert_eq!(target.id, id);
    let mut missing = target.clone();
    missing.id = "missing".into();
    let result = run(
        &services,
        Operation::Extended(ExtendedCommand::Change(
            AccountChange::Delete,
            vec![target, missing],
        )),
        10,
    );
    let ExtendedReport::Changed {
        completed,
        failed,
        skipped,
        ..
    } = result.extended.as_deref().unwrap()
    else {
        panic!("expected partial delete results")
    };
    assert_eq!(completed.len(), 1);
    assert!(matches!(failed.as_slice(),[label] if label.contains("missing")));
    assert!(skipped.is_empty());
    runtime.shutdown();
}

#[test]
fn enrollment_rejects_any_saved_endpoint_outside_the_selected_origin() {
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services = Services::new(runtime.handle(), source(root.path()));
    let added = run(
        &services,
        Operation::AddBuiltin("builtin-anyrouter".into()),
        1,
    );
    let provider = &added.snapshot.as_ref().unwrap().providers[0];
    let conn = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    for index in 0..3 {
        let mut altered = provider.clone();
        *[
            &mut altered.checkin_path,
            &mut altered.balance_path,
            &mut altered.user_info_path,
        ][index] = ".elsewhere.invalid/api".into();
        assert!(checkin_repo::update_provider(&conn, &altered).unwrap());
        let op = Operation::AddAccount(
            account(altered.id.clone()),
            EnrollmentTarget::capture(&altered),
        );
        assert_eq!(
            run(&services, op, index as u64 + 2).result,
            Some(Err(OperationError::TargetsChanged))
        );
        assert!(checkin_repo::get_all_accounts(&conn).unwrap().is_empty());
        assert!(!root.path().join("checkin-crypto").exists());
    }
    runtime.shutdown();
}

#[test]
fn fixture_refuses_legacy_catalog_identity_before_opening_a_socket() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let mut legacy = provider(&base);
    legacy.name = "AnyRouter".into();
    let mut builtin = provider(&base);
    builtin.builtin_id = Some("builtin-anyrouter".into());
    let mut invalid_path = provider(&base);
    invalid_path.balance_path = Some("balance".into());
    for (candidate, admitted) in [
        (legacy, true),
        (builtin, true),
        (invalid_path, true),
        (provider("http://localhost:1"), true),
        (provider("https://fixture.invalid"), true),
        (provider(&base), false),
    ] {
        let root = tempfile::tempdir().unwrap();
        let runtime = RuntimeOwner::new().unwrap();
        let mut services = Services::new(runtime.handle(), source(root.path()));
        if admitted {
            services = services.with_checkin_loopback_fixture();
        }
        let conflicts = candidate.name == "AnyRouter"
            || candidate.builtin_id.is_some()
            || candidate.balance_path.as_deref() == Some("balance");
        let added = seed_legacy_site(&services, candidate);
        let provider_id = added.snapshot.as_ref().unwrap().providers[0].id.clone();
        let enrollment = run(
            &services,
            enroll(&services, account(provider_id.clone())),
            2,
        );
        let id = if conflicts {
            assert_eq!(enrollment.result, Some(Err(OperationError::TargetsChanged)));
            assert!(!root.path().join("checkin-crypto").exists());
            // 旧库中可能已经存在无法通过新开户检查的账户，仍要验证网络边界。
            let storage = services
                .checkin_operations
                .storage(&services.source)
                .unwrap();
            storage
                .scoped(|| {
                    storage
                        .accounts()
                        .create(account(provider_id))
                        .map(|row| row.id)
                        .map_err(|_| OperationError::Storage)
                })
                .unwrap()
        } else {
            enrollment.created_account.clone().unwrap()
        };
        assert_eq!(
            run(&services, Operation::Balance(id), 3).result,
            Some(Err(OperationError::FixtureNetwork))
        );
        runtime.shutdown();
    }
    assert!(
        matches!(listener.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
    );
}

#[test]
fn fixture_does_not_follow_a_redirect_to_another_listener() {
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services =
        Services::new(runtime.handle(), source(root.path())).with_checkin_loopback_fixture();
    let http = tokio::runtime::Runtime::new().unwrap();
    let upstream = http
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let redirected = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    redirected.set_nonblocking(true).unwrap();
    let base = format!("http://{}", upstream.local_addr().unwrap());
    let target = redirected.local_addr().unwrap();
    let response = http.spawn(async move {
        let (mut socket, _) = upstream.accept().await.unwrap();
        assert!(read_headers(&mut socket).await.starts_with("GET /api/user/self"));
        socket.write_all(format!("HTTP/1.1 302 Found\r\nLocation: http://{target}/other\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
    });
    let added = run(&services, Operation::AddProvider(provider(&base)), 1);
    let provider_id = added.snapshot.as_ref().unwrap().providers[0].id.clone();
    let added = run(&services, enroll(&services, account(provider_id)), 2);
    let id = added.created_account.clone().unwrap();
    assert_eq!(
        run(&services, Operation::Balance(id), 3).result,
        Some(Err(OperationError::Network))
    );
    http.block_on(response).unwrap();
    assert!(matches!(redirected.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock));
    runtime.shutdown();
}

#[test]
fn concurrent_provider_changes_do_not_orphan_accounts_or_duplicate_sites() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static WRITER_WAITING: AtomicBool = AtomicBool::new(false);
    fn wait_for_writer(attempt: i32) -> bool {
        WRITER_WAITING.store(true, Ordering::Release);
        std::thread::sleep(Duration::from_millis(1));
        attempt < 5000
    }
    for expected in [
        OperationError::Invalid,
        OperationError::ProviderInUse,
        OperationError::DuplicateProvider,
        OperationError::TargetsChanged,
    ] {
        let root = tempfile::tempdir().unwrap();
        let db_path = root.path().join("checkin.db");
        let pool = database::create_pool(
            &db_path,
            Some(database::PoolConfig {
                max_size: 1,
                min_idle: Some(1),
                ..Default::default()
            }),
        )
        .unwrap();
        let mut external = rusqlite::Connection::open(&db_path).unwrap();
        database::migrations::run_all_migrations(&external, root.path()).unwrap();
        let provider = provider("https://fixture.invalid").into_provider();
        checkin_repo::insert_provider(&external, &provider).unwrap();
        let owner = RuntimeOwner::new().unwrap();
        let services = Services::new(owner.handle(), source(root.path()));
        pool.get()
            .unwrap()
            .busy_handler(Some(wait_for_writer))
            .unwrap();
        *services.checkin_operations.storage.lock().unwrap() = Some(Storage {
            db: DbAccess::Pool(pool),
            crypto: root.path().join("crypto"),
            locks: Some(root.path().join("locks")),
        });
        let tx = external
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .unwrap();
        let operation = if expected == OperationError::DuplicateProvider {
            let other = CheckinProvider::new("AnyRouter".into(), "https://agentrouter.org/".into());
            checkin_repo::insert_provider(&tx, &other).unwrap();
            Operation::AddBuiltin("builtin-agentrouter".into())
        } else if matches!(
            expected,
            OperationError::Invalid | OperationError::TargetsChanged
        ) {
            if expected == OperationError::Invalid {
                checkin_repo::delete_provider(&tx, &provider.id).unwrap();
            } else {
                tx.execute(
                    "UPDATE checkin_providers SET base_url='https://other.invalid' WHERE id=?1",
                    [&provider.id],
                )
                .unwrap();
            }
            Operation::AddAccount(
                account(provider.id.clone()),
                EnrollmentTarget::capture(&provider),
            )
        } else {
            let row = CheckinAccount::new(
                provider.id.clone(),
                "other client".into(),
                "synthetic".into(),
                String::new(),
            );
            checkin_repo::insert_account(&tx, &row).unwrap();
            Operation::DeleteProvider(EnrollmentTarget::capture(&provider))
        };
        WRITER_WAITING.store(false, Ordering::Release);
        services.start_checkin(key(1), operation).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !WRITER_WAITING.load(Ordering::Acquire) {
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        tx.commit().unwrap();
        while services.checkin_operation_state().busy {
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(
            services.checkin_operation_state().result,
            Some(Err(expected))
        );
        if expected == OperationError::DuplicateProvider {
            assert_eq!(checkin_repo::get_all_providers(&external).unwrap().len(), 2);
        }
        if expected == OperationError::TargetsChanged {
            assert!(
                checkin_repo::get_all_accounts(&external)
                    .unwrap()
                    .is_empty()
            );
        }
        let count:i64=external.query_row("SELECT count(*) FROM checkin_accounts a LEFT JOIN checkin_providers p ON p.id=a.provider_id WHERE p.id IS NULL",[],|r| r.get(0)).unwrap();
        assert_eq!(count, 0);
        owner.shutdown();
    }
}

#[test]
fn checkin_open_site_prefers_safe_catalog_login_path() {
    use ccr_app::runtime::{Completion, TaskEvent};
    let root = tempfile::tempdir().unwrap();
    let conn = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let migrations = tempfile::tempdir().unwrap();
    database::migrations::run_all_migrations(&conn, migrations.path()).unwrap();
    let anyrouter = ccr_checkin::builtin_providers::get_builtin_provider_by_id("builtin-anyrouter")
        .unwrap()
        .to_checkin_provider();
    let custom = CheckinProvider::new("Custom".into(), "https://example.invalid".into());
    checkin_repo::insert_provider(&conn, &anyrouter).unwrap();
    checkin_repo::insert_provider(&conn, &custom).unwrap();
    drop(conn);

    let opened = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = opened.clone();
    let runtime = RuntimeOwner::new().unwrap();
    let services = Services::new(runtime.handle(), source(root.path())).with_checkin_browser(
        move |url| {
            seen.lock().unwrap().push(url.to_owned());
            true
        },
    );
    let rt = tokio::runtime::Runtime::new().unwrap();
    for (idx, site) in [&anyrouter, &custom].into_iter().enumerate() {
        let mut sub = services
            .checkin_open_site(key(idx as u64 + 1), EnrollmentTarget::capture(site))
            .unwrap();
        let outcome = rt.block_on(async {
            loop {
                if let TaskEvent::Terminal(result) = sub.next().await.unwrap() {
                    break result;
                }
            }
        });
        assert!(matches!(outcome.as_ref(), Completion::Success(())));
    }
    assert_eq!(
        *opened.lock().unwrap(),
        vec![
            "https://anyrouter.top/sign-in".to_owned(),
            "https://example.invalid".to_owned()
        ]
    );
    runtime.shutdown();
}
