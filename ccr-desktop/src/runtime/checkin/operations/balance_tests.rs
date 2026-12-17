use super::*;

fn latest(services: &Services) -> CheckinData {
    let CheckinSnapshot::Accounts(data) = read_source(&services.source).unwrap() else {
        panic!("fixture");
    };
    data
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
        .threshold(&id, &data.accounts[0].version.identity, "USD", Some(5.))
        .unwrap();
    assert_eq!(
        run(&services, Operation::BalancePolicy(edit), 4).result,
        Some(Ok(Outcome::Saved))
    );
    let alert = || latest(&services).balance_policy.low_since(&id);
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
    assert_eq!(refresh(), JobStatus::Failed);
    assert_eq!(latest(&services).balances.groups["CNY"].remaining, 2.);
    assert_eq!(alert(), None);
    assert_eq!(refresh(), JobStatus::Updated);
    assert!(alert().unwrap() > low);
    let future = chrono::Local::now() + chrono::Duration::hours(25);
    let CheckinSnapshot::Accounts(stale) = read_source_at(&services.source, future).unwrap() else {
        panic!()
    };
    assert_eq!(stale.balance_policy.low_since(&id), None);
    http.block_on(server).unwrap();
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
    assert_eq!(data.balance_plan.hours(), 6);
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
    assert!(tick().is_ok());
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
    assert_eq!(watch.borrow().last_job.as_ref().unwrap().items.len(), 1);
    assert_eq!(latest(&services).balances.groups["USD"].remaining, 0.);
    assert_eq!(tick(), Ok(Some(Duration::from_secs(7200))));
    *services.checkin_operations.balance_at.lock().unwrap() = None;
    assert_eq!(
        run(&services, single(), 8).last_job.as_ref().unwrap().items[0].status,
        JobStatus::Recent
    );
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
