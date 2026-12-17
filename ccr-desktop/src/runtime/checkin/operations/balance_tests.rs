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
    http.block_on(server).unwrap();
    runtime.shutdown();
}
