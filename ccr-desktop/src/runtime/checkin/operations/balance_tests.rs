use super::*;

fn latest(services: &Services) -> CheckinData {
    let CheckinSnapshot::Accounts(data) = read_source(&services.source).unwrap() else {
        panic!("fixture");
    };
    data
}

#[test]
fn checkin_balance_broken_preferences_leave_accounts_and_schedule_readable() {
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services = Services::new(runtime.handle(), source(root.path()));
    let added = run(
        &services,
        Operation::AddProvider(provider("https://example.invalid")),
        1,
    );
    let site = &added.snapshot.as_ref().unwrap().providers[0].id;
    run(&services, enroll(&services, account(site.clone())), 2);
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute_batch("CREATE TABLE checkin_balance_schedule(other TEXT);")
        .unwrap();
    let data = latest(&services);
    assert_eq!(data.accounts.len(), 1);
    assert!(data.schedule.is_some());
    assert!(data.balance_schedule(Some(6)).is_none());
    assert!(data.balance_plan.is_none() && data.balance_policy.is_some());
    db.execute_batch(
        "DROP TABLE checkin_balance_schedule;
        CREATE TABLE checkin_balance_schedule(id INTEGER, plan TEXT);
        INSERT INTO checkin_balance_schedule VALUES(1,'bad plan');",
    )
    .unwrap();
    assert!(latest(&services).balance_plan.is_none());
    db.execute_batch(
        "DROP TABLE checkin_balance_schedule;
        CREATE TABLE checkin_balance_limits(other TEXT);",
    )
    .unwrap();
    let data = latest(&services);
    assert_eq!(data.accounts.len(), 1);
    assert!(data.schedule.is_some());
    assert!(data.balance_schedule(Some(6)).is_some());
    assert!(data.balance_policy.is_none());
    runtime.shutdown();
}

#[test]
fn checkin_balance_threshold_survives_disabling_the_account_and_site() {
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services = Services::new(runtime.handle(), source(root.path()));
    let added = run(
        &services,
        Operation::AddProvider(provider("https://example.invalid")),
        1,
    );
    let site = &added.snapshot.as_ref().unwrap().providers[0].id;
    let id = run(&services, enroll(&services, account(site.clone())), 2)
        .created_account
        .clone()
        .unwrap();
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let limit = |value| {
        let data = latest(&services);
        Operation::BalancePolicy(
            data.balance_policy
                .unwrap()
                .threshold(&id, &data.accounts[0].version.identity, "USD", Some(value))
                .unwrap(),
        )
    };
    let current = || {
        latest(&services)
            .balance_policy
            .unwrap()
            .limits(&id)
            .next()
            .map(|(_, n)| *n)
    };
    assert_eq!(
        run(&services, limit(5.), 3).result,
        Some(Ok(Outcome::Saved))
    );
    let stale = limit(7.);
    db.execute("UPDATE checkin_accounts SET enabled=0", [])
        .unwrap();
    assert_eq!(current(), Some(5.));
    assert_eq!(
        run(&services, stale, 4).result,
        Some(Err(OperationError::TargetsChanged))
    );
    assert_eq!(
        run(&services, limit(9.), 5).result,
        Some(Ok(Outcome::Saved))
    );
    db.execute("UPDATE checkin_accounts SET enabled=1", [])
        .unwrap();
    assert_eq!(current(), Some(9.));
    db.execute(
        "UPDATE checkin_providers SET enabled=0,updated_at=?1",
        [chrono::Utc::now().to_rfc3339()],
    )
    .unwrap();
    assert_eq!(current(), Some(9.));
    db.execute("UPDATE checkin_providers SET enabled=1", [])
        .unwrap();
    assert_eq!(current(), Some(9.));
    db.execute("UPDATE checkin_accounts SET api_user='42'", [])
        .unwrap();
    assert_eq!(current(), None);
    runtime.shutdown();
}

#[test]
fn checkin_balance_threshold_follows_new_samples_in_one_unit_and_recovers() {
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services =
        Services::new(runtime.handle(), source(root.path())).with_checkin_loopback_fixture();
    let http = tokio::runtime::Runtime::new().unwrap();
    let listener = http
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = http.spawn(async move {
        for (value, unit) in [(0., "USD"), (1., "USD"), (0., "USD"), (5., "USD"), (2., "CNY"), (0., "???"), (3., "USD")] {
            let (mut socket, _) = listener.accept().await.unwrap();
            assert!(read_headers(&mut socket).await.starts_with("GET /api/user/self "));
            let body = serde_json::json!({"success":true,"data":{"id":7,"balance":value,"currency":unit}}).to_string();
            socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
        }
    });
    let added = run(&services, Operation::AddProvider(provider(&url)), 1);
    let site = &added.snapshot.as_ref().unwrap().providers[0].id;
    let id = run(&services, enroll(&services, account(site.clone())), 2)
        .created_account
        .clone()
        .unwrap();
    let refresh = || {
        let job = AccountJob::prepare(&latest(&services), JobAction::Balance, JobScope::AllEnabled)
            .unwrap();
        run(&services, Operation::Job(job), 3)
            .last_job
            .as_ref()
            .unwrap()
            .items[0]
            .status
    };
    assert_eq!(refresh(), JobStatus::Updated);
    let data = latest(&services);
    assert_eq!(data.balances.groups["USD"].remaining, 0.);
    let edit = data
        .balance_policy
        .unwrap()
        .threshold(&id, &data.accounts[0].version.identity, "USD", Some(5.))
        .unwrap();
    assert_eq!(
        run(&services, Operation::BalancePolicy(edit), 4).result,
        Some(Ok(Outcome::Saved))
    );
    let alert = || latest(&services).balance_policy.unwrap().low_since(&id);
    assert_eq!(alert(), None);
    *services.checkin_operations.balance_at.lock().unwrap() =
        Some(chrono::Utc::now() + chrono::Duration::hours(1));
    assert_eq!(refresh(), JobStatus::Updated);
    let low = alert().unwrap();
    assert_eq!(refresh(), JobStatus::Updated);
    assert_eq!(alert(), Some(low));
    assert_eq!(refresh(), JobStatus::Updated);
    assert_eq!(alert(), None);
    assert_eq!(refresh(), JobStatus::Updated);
    assert_eq!(latest(&services).balances.groups["CNY"].remaining, 2.);
    assert_eq!(alert(), None);
    let observed = || {
        services
            .checkin_operation_state()
            .provider_status(&data.providers[0].target)
            .balance
    };
    use ccr_checkin::protocol::Capability;
    assert_eq!(observed(), Capability::Verified);
    assert_eq!(refresh(), JobStatus::Failed);
    assert_eq!(observed(), Capability::Failed);
    assert_eq!(latest(&services).balances.groups["CNY"].remaining, 2.);
    assert_eq!(alert(), None);
    assert_eq!(refresh(), JobStatus::Updated);
    assert_eq!(observed(), Capability::Verified);
    assert!(alert().unwrap() > low);
    let future = chrono::Local::now() + chrono::Duration::hours(25);
    let CheckinSnapshot::Accounts(stale) = read_source_at(&services.source, future).unwrap() else {
        panic!()
    };
    assert_eq!(stale.balance_policy.unwrap().low_since(&id), None);
    http.block_on(server).unwrap();
    runtime.shutdown();
}

#[test]
fn checkin_balance_timer_advances_an_empty_cycle_and_reports_failed_claims() {
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services =
        Services::new(runtime.handle(), source(root.path())).with_checkin_loopback_fixture();
    let network = tokio::runtime::Runtime::new().unwrap();
    let tick = || network.block_on(services.balance_tick(key(10)));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let added = run(&services, Operation::AddProvider(provider(&url)), 1);
    let site = &added.snapshot.as_ref().unwrap().providers[0].id;
    run(&services, enroll(&services, account(site.clone())), 2);
    let now = chrono::Utc::now();
    let hours = chrono::Duration::hours;
    let clock = |h| *services.checkin_operations.balance_at.lock().unwrap() = Some(now + hours(h));
    clock(0);
    let edit = latest(&services).balance_schedule(Some(2)).unwrap();
    assert_eq!(
        run(&services, Operation::BalancePlan(edit), 3).result,
        Some(Ok(Outcome::Saved))
    );
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    // 前台观察者直到下一轮后台任务完成后才读取最新值。
    let mut observer = services.observe_checkin();
    let mut next = account(site.clone());
    next.name = "Just saved".into();
    next.api_user = "8".into();
    let saved = run(&services, enroll(&services, next), 4);
    assert!(saved.created_identity.is_some());
    db.execute("UPDATE checkin_providers SET enabled=0", [])
        .unwrap();
    clock(3);
    assert_eq!(tick(), Ok(Some(Duration::from_secs(7200))));
    assert_eq!(
        latest(&services).balance_plan.unwrap().due(),
        Some(now + hours(5))
    );
    let retained = observer.borrow_and_update().clone();
    assert_eq!(retained.result, Some(Ok(Outcome::Saved)));
    assert_eq!(retained.created_account, saved.created_account);
    assert!(retained.created_identity == saved.created_identity);
    let paths = transfer::TransferPaths::capture(&services.source).unwrap();
    let input = root.path().join("import.json");
    let imported = CheckinProvider::new("Imported".into(), "https://example.invalid".into());
    std::fs::write(
        &input,
        serde_json::to_vec(&ExportData::new(vec![imported], vec![])).unwrap(),
    )
    .unwrap();
    let session =
        ccr_checkin::ExportManager::preview_file_at(&input, &paths.database, &paths.crypto)
            .unwrap();
    let receipt = run(
        &services,
        Operation::Extended(ExtendedCommand::Import {
            session: Arc::new(session),
            overwrite: false,
        }),
        5,
    );
    assert!(matches!(
        receipt.extended.as_deref(),
        Some(ExtendedReport::Imported(_))
    ));
    clock(5);
    assert_eq!(tick(), Ok(Some(Duration::from_secs(7200))));
    let retained = observer.borrow_and_update().clone();
    assert_eq!(retained.result, Some(Ok(Outcome::Extended)));
    assert!(Arc::ptr_eq(
        receipt.extended.as_ref().unwrap(),
        retained.extended.as_ref().unwrap()
    ));
    db.execute_batch(
        "UPDATE checkin_providers SET enabled=1;
        CREATE TRIGGER refuse_claim BEFORE UPDATE OF plan ON checkin_balance_schedule
        BEGIN SELECT RAISE(ABORT, 'fixture'); END;",
    )
    .unwrap();
    clock(7);
    assert_eq!(tick(), Err(OperationError::Storage));
    assert_eq!(
        latest(&services).balance_plan.unwrap().due(),
        Some(now + hours(7))
    );
    assert_eq!(observer.borrow().result, Some(Ok(Outcome::Extended)));
    assert!(matches!(listener.accept(), Err(e) if e.kind()==std::io::ErrorKind::WouldBlock));
    runtime.shutdown();
}

#[test]
fn checkin_balance_timer_uses_saved_consent_pauses_and_coordinates_with_manual_jobs() {
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services =
        Services::new(runtime.handle(), source(root.path())).with_checkin_loopback_fixture();
    let http = tokio::runtime::Runtime::new().unwrap();
    let tick = || http.block_on(services.balance_tick(key(20)));
    assert_eq!(tick(), Ok(None));
    assert!(!root.path().join("checkin.db").exists());
    let listener = http
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (sent, reached) = std::sync::mpsc::channel();
    let (resume, release) = tokio::sync::oneshot::channel();
    let server = http.spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        assert!(read_headers(&mut socket).await.starts_with("GET /api/user/self "));
        sent.send(()).unwrap();
        release.await.unwrap();
        let body = r#"{"success":true,"data":{"id":7,"balance":0,"currency":"USD"}}"#;
        socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
        listener
    });
    let added = run(&services, Operation::AddProvider(provider(&url)), 1);
    let site = &added.snapshot.as_ref().unwrap().providers[0].id;
    for name in ["first", "second", "third"] {
        let mut row = account(site.clone());
        row.name = name.into();
        run(&services, enroll(&services, row), 2);
    }
    let data = latest(&services);
    assert_eq!(data.balance_plan.unwrap().hours(), 6);
    assert_eq!(tick(), Ok(None));
    let now = chrono::Utc::now();
    let set_clock = |hours| {
        *services.checkin_operations.balance_at.lock().unwrap() =
            Some(now + chrono::Duration::hours(hours))
    };
    set_clock(0);
    let change = |hours| Operation::BalancePlan(latest(&services).balance_schedule(hours).unwrap());
    let old = change(Some(6));
    assert_eq!(
        run(&services, change(Some(6)), 4).result,
        Some(Ok(Outcome::Saved))
    );
    assert_eq!(tick(), Ok(Some(Duration::from_secs(6 * 3600))));
    assert_eq!(
        run(&services, old, 5).result,
        Some(Err(OperationError::TargetsChanged))
    );
    assert_eq!(
        run(&services, change(Some(2)), 6).result,
        Some(Ok(Outcome::Saved))
    );
    set_clock(1);
    assert_eq!(tick(), Ok(Some(Duration::from_secs(3600))));
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute(
        "UPDATE checkin_accounts SET enabled=0 WHERE id=?1",
        [&data.accounts[1].id],
    )
    .unwrap();
    db.execute(
        "UPDATE checkin_accounts SET api_user='changed' WHERE id=?1",
        [&data.accounts[2].id],
    )
    .unwrap();
    set_clock(2);
    let waking = services.clone();
    let cycle = http.spawn(async move { waking.balance_tick(key(20)).await });
    reached.recv_timeout(Duration::from_secs(5)).unwrap();
    let single = || {
        Operation::Job(
            AccountJob::prepare(
                &latest(&services),
                JobAction::Balance,
                JobScope::Single(data.accounts[0].id.clone()),
            )
            .unwrap(),
        )
    };
    assert_eq!(
        services.start_checkin(key(7), single()),
        Err(OperationError::Busy)
    );
    resume.send(()).unwrap();
    assert_eq!(
        http.block_on(cycle).unwrap(),
        Ok(Some(Duration::from_secs(7200)))
    );
    let listener = http.block_on(server).unwrap();
    let mut watch = services.observe_checkin();
    http.block_on(async {
        while watch.borrow_and_update().busy {
            tokio::time::timeout(Duration::from_secs(5), watch.changed())
                .await
                .unwrap()
                .unwrap();
        }
    });
    let background = watch.borrow().background_job.clone().unwrap();
    assert_eq!(background.items.len(), 1);
    assert_eq!(latest(&services).balances.groups["USD"].remaining, 0.);
    assert_eq!(tick(), Ok(Some(Duration::from_secs(7200))));
    *services.checkin_operations.balance_at.lock().unwrap() = None;
    assert_eq!(
        run(&services, single(), 8).last_job.as_ref().unwrap().items[0].status,
        JobStatus::Recent
    );
    assert!(Arc::ptr_eq(
        watch.borrow().background_job.as_ref().unwrap(),
        &background
    ));
    assert_eq!(
        run(&services, change(None), 9).result,
        Some(Ok(Outcome::Saved))
    );
    set_clock(24);
    assert_eq!(tick(), Ok(None));
    assert!(http.block_on(async {
        tokio::time::timeout(Duration::from_millis(50), listener.accept())
            .await
            .is_err()
    }));
    runtime.shutdown();
    assert!(tick().is_err());
}
