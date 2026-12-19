use super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};

#[path = "schedule_tests.rs"]
mod schedule_tests;

#[test]
fn checkin_notifications_daily_requires_the_original_attempt_identity() {
    use ccr_checkin::notifications::{Kind, Settings};
    for changed in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let runtime = RuntimeOwner::new().unwrap();
        let network = tokio::runtime::Runtime::new().unwrap();
        let services =
            Services::new(runtime.handle(), source(root.path())).with_checkin_loopback_fixture();
        let mut calls = queued_sites(&services, &network, 1, 1);
        let initial = data(&services).accounts.remove(0);
        let prefs = Settings {
            daily: true,
            ..Default::default()
        };
        assert_eq!(
            run(
                &services,
                Operation::Notifications(Settings::default(), prefs),
                10
            )
            .result,
            Some(Ok(Outcome::Saved))
        );
        let job = plan(&services, JobAction::Checkin, JobScope::AllEnabled);
        services
            .start_checkin(key(11), Operation::Job(job))
            .unwrap();
        network.block_on(async {
            for (method, body) in [
                ("GET ", r#"{"success":true,"data":{"id":1}}"#),
                ("POST ", r#"{"success":true,"data":{"reward":"1 USD"}}"#),
                ("GET ", r#"{"success":true,"data":{"id":1,"balance":5}}"#),
            ] {
                let (_, headers, stream) = request(&mut calls).await;
                assert!(headers.starts_with(method));
                reply(stream, body).await;
            }
            terminal(&services).await;
        });
        if changed {
            let edit = UpdateAccountRequest {
                name: None,
                cookies_json: Some(Secret::new(r#"{"session":"other-user"}"#)),
                api_user: Some("42".into()),
                enabled: None,
                extra_config: None,
            };
            services
                .checkin_operations
                .storage(&services.source)
                .unwrap()
                .accounts()
                .update(&initial.id, edit)
                .unwrap();
        }
        let day = data(&services).inbox.unwrap().events[0]
            .at
            .with_timezone(&chrono::Local);
        services.set_checkin_at(day + chrono::Days::new(1));
        network.block_on(services.daily_tick(key(13))).unwrap();
        let current = data(&services);
        let daily = &current.inbox.as_ref().unwrap().events[0];
        assert_eq!(daily.kind, Kind::Daily);
        assert_eq!(daily.summary.as_ref().unwrap().completed, 1);
        assert_eq!(
            daily.items[0].matches(&current.accounts[0].version.identity),
            !changed
        );
        runtime.shutdown();
    }
}

#[test]
fn checkin_notifications_rechecking_the_same_submission_keeps_receipts_but_never_realerts() {
    use ccr_checkin::notifications::{Message, ResultKind, Settings};
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let network = tokio::runtime::Runtime::new().unwrap();
    let session =
        || Services::new(runtime.handle(), source(root.path())).with_checkin_loopback_fixture();
    let services = session();
    let mut calls = queued_sites(&services, &network, 1, 1);
    let prefs = Settings {
        system: true,
        exceptions: true,
        ..Default::default()
    };
    assert_eq!(
        run(
            &services,
            Operation::Notifications(Settings::default(), prefs),
            10
        )
        .result,
        Some(Ok(Outcome::Saved))
    );
    for n in 0..3 {
        let current = session();
        let mut sent = current.subscribe_notifications();
        let job = plan(&current, JobAction::Checkin, JobScope::AllEnabled);
        current
            .start_checkin(key(20 + n), Operation::Job(job))
            .unwrap();
        network.block_on(async {
            let (_, method, probe) = request(&mut calls).await;
            assert!(method.starts_with("GET "));
            reply(probe, r#"{"success":true,"data":{"id":1}}"#).await;
            if n == 0 {
                let (_, method, post) = request(&mut calls).await;
                assert!(method.starts_with("POST "));
                reply(post, r#"{"unexpected":"unknown result"}"#).await;
            }
            assert_eq!(terminal(&current).await.counts().pending, 1);
        });
        if n == 0 {
            assert_eq!(sent.try_recv().unwrap().message, Message::Unconfirmed);
        }
        assert!(
            sent.try_recv().is_err(),
            "duplicate alert at verification {n}"
        );
        assert!(calls.try_recv().is_err());
    }
    let inbox = data(&session()).inbox.unwrap();
    assert_eq!(inbox.events.len(), 3);
    assert!(
        inbox
            .events
            .iter()
            .all(|e| e.items[0].result == ResultKind::Unconfirmed)
    );
    runtime.shutdown();
}

#[test]
fn checkin_notifications_midnight_closes_the_prior_local_day_once_across_restart() {
    use ccr_checkin::notifications::{Kind, Message, Settings};
    use chrono::{Local, TimeZone};
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services =
        Services::new(runtime.handle(), source(root.path())).with_checkin_loopback_fixture();
    let network = tokio::runtime::Runtime::new().unwrap();
    let mut calls = queued_sites(&services, &network, 1, 2);
    let accounts = data(&services).accounts;
    let today = Local
        .with_ymd_and_hms(2099, 1, 5, 0, 0, 0)
        .earliest()
        .unwrap();
    let before = today - chrono::Duration::seconds(1);
    services.set_checkin_at(before);
    let mut sent = services.subscribe_notifications();
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    for (index, at, amount, already) in [
        (0, before, "4 USD", false),
        (0, before, "8 USD", true),
        (1, before, "7 CNY", false),
        (1, today, "11 CNY", false),
    ] {
        let mut record =
            CheckinRecord::success(accounts[index].id.clone(), None, Some(amount.into()));
        if already {
            record.status = CheckinStatus::AlreadyCheckedIn;
        }
        record.checked_in_at = at.to_utc();
        checkin_repo::insert_record(&db, &record).unwrap();
    }
    let next = Settings {
        system: true,
        daily: true,
        ..Default::default()
    };
    assert_eq!(
        run(
            &services,
            Operation::Notifications(Settings::default(), next),
            41
        )
        .result,
        Some(Ok(Outcome::Saved))
    );
    network.block_on(services.daily_tick(key(42))).unwrap();
    assert!(sent.try_recv().is_err());
    services.set_checkin_at(today);
    network.block_on(services.daily_tick(key(43))).unwrap();
    let message = sent.try_recv().unwrap();
    assert_eq!(message.message, Message::Daily);
    let restart =
        Services::new(runtime.handle(), source(root.path())).with_checkin_loopback_fixture();
    restart.set_checkin_at(today);
    let mut again = restart.subscribe_notifications();
    network.block_on(restart.daily_tick(key(44))).unwrap();
    assert!(again.try_recv().is_err());
    let inbox = data(&restart).inbox.unwrap();
    assert_eq!(inbox.events.len(), 1);
    let summary = &inbox.events[0];
    assert_eq!(summary.kind, Kind::Daily);
    assert_eq!(summary.id, message.id);
    let day = summary.summary.as_ref().unwrap();
    assert_eq!(day.date, before.date_naive());
    assert_eq!((day.completed, day.targets), (2, 2));
    assert_eq!(day.rewards["USD"], 4.);
    assert_eq!(day.rewards["CNY"], 7.);
    assert!(calls.try_recv().is_err());
    runtime.shutdown();
}

#[test]
fn checkin_notifications_retain_a_single_redacted_manual_receipt_across_restart() {
    use ccr_checkin::notifications::{Kind, ResultKind};
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services =
        Services::new(runtime.handle(), source(root.path())).with_checkin_loopback_fixture();
    let network = tokio::runtime::Runtime::new().unwrap();
    let mut calls = queued_sites(&services, &network, 1, 1);
    let initial = data(&services);
    let job = plan(&services, JobAction::Balance, JobScope::AllEnabled);
    services
        .start_checkin(key(10), Operation::Job(job))
        .unwrap();
    network.block_on(async {
        let (_, _, socket) = request(&mut calls).await;
        reply(
            socket,
            r#"{"success":false,"message":"Cookie: session=leaked-marker"}"#,
        )
        .await;
        assert_eq!(terminal(&services).await.counts().failed, 1);
    });
    let reopened = Services::new(runtime.handle(), source(root.path()));
    let inbox = data(&reopened).inbox.unwrap();
    assert!(!inbox.settings.system);
    assert_eq!(inbox.events.len(), 1);
    let event = &inbox.events[0];
    assert_eq!(event.kind, Kind::ManualBalance);
    assert_eq!(event.items[0].result, ResultKind::Failed);
    assert!(event.items[0].matches(&initial.accounts[0].version.identity));
    assert!(!format!("{event:?}").contains("leaked-marker"));
    runtime.shutdown();
}

fn data(services: &Services) -> CheckinData {
    let CheckinSnapshot::Accounts(data) = read_source(&services.source).unwrap() else {
        panic!("expected accounts");
    };
    data
}

fn plan(services: &Services, action: JobAction, scope: JobScope) -> AccountJob {
    AccountJob::prepare(&data(services), action, scope).unwrap()
}

type Request = (usize, String, tokio::net::TcpStream);

fn queued_sites(
    services: &Services,
    network: &tokio::runtime::Runtime,
    site_count: usize,
    accounts_per_site: usize,
) -> tokio::sync::mpsc::UnboundedReceiver<Request> {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    for index in 0..site_count {
        let listener = network
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let mut site = provider(&format!("http://{}", listener.local_addr().unwrap()));
        site.name = format!("Site {index}");
        let saved = run(services, Operation::AddProvider(site.clone()), index as u64);
        let id = &saved
            .snapshot
            .as_ref()
            .unwrap()
            .providers
            .iter()
            .find(|p| p.name == site.name)
            .unwrap()
            .id;
        for n in 0..accounts_per_site {
            let mut row = account(id.clone());
            row.name = format!("Account {index}-{n}");
            row.api_user = format!("{}", index * 100 + n + 1);
            run(
                services,
                enroll(services, row),
                (100 + index * 100 + n) as u64,
            );
        }
        let calls = tx.clone();
        network.spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let headers = read_headers(&mut stream).await;
                if calls.send((index, headers, stream)).is_err() {
                    break;
                }
            }
        });
    }
    rx
}

async fn request(rx: &mut tokio::sync::mpsc::UnboundedReceiver<Request>) -> Request {
    match tokio::time::timeout(Duration::from_secs(4), rx.recv()).await {
        Ok(Some(request)) => request,
        Ok(None) => panic!("provider request channel closed"),
        Err(_) => panic!("expected a provider request"),
    }
}

async fn reply(mut stream: tokio::net::TcpStream, body: &str) {
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).await.unwrap();
}

async fn terminal(services: &Services) -> Arc<JobReport> {
    let mut watch = services.observe_checkin();
    while watch.borrow_and_update().busy {
        tokio::time::timeout(Duration::from_secs(5), watch.changed())
            .await
            .unwrap()
            .unwrap();
    }
    let state = watch.borrow().clone();
    assert_eq!(state.result, Some(Ok(Outcome::JobFinished)));
    state.last_job.clone().unwrap()
}

#[test]
fn checkin_batch_fills_three_distinct_sites_and_revalidates_the_queue() {
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services =
        Services::new(runtime.handle(), source(root.path())).with_checkin_loopback_fixture();
    let network = tokio::runtime::Runtime::new().unwrap();
    let mut calls = queued_sites(&services, &network, 4, 2);
    let job = plan(&services, JobAction::Checkin, JobScope::AllEnabled);
    services
        .start_checkin(key(999), Operation::Job(job))
        .unwrap();
    network.block_on(async {
        let mut held = BTreeMap::new();
        for _ in 0..3 {
            let (site, request, stream) = request(&mut calls).await;
            assert!(request.starts_with("GET "));
            assert!(held.insert(site, stream).is_none());
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(150), calls.recv())
                .await
                .is_err()
        );
        let queued = (0..4).find(|i| !held.contains_key(i)).unwrap();
        let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
        db.execute(
            "UPDATE checkin_accounts SET enabled=0 WHERE name=?1",
            [format!("Account {queued}-0")],
        )
        .unwrap();
        for (_, stream) in held {
            reply(
                stream,
                r#"{"success":false,"message":"Unauthorized request"}"#,
            )
            .await;
        }
        for _ in 0..4 {
            let (_, headers, stream) = request(&mut calls).await;
            assert!(headers.starts_with("GET "));
            reply(
                stream,
                r#"{"success":false,"message":"Unauthorized request"}"#,
            )
            .await;
        }
        let report = terminal(&services).await;
        assert_eq!(report.items.len(), 8);
        assert!(calls.try_recv().is_err());
        let stale = report
            .items
            .iter()
            .find(|item| item.target.name == format!("Account {queued}-0"))
            .unwrap();
        assert_eq!(stale.admission_error, Some(OperationError::TargetsChanged));
        assert_eq!(
            report
                .items
                .iter()
                .filter(|i| i.error_code.as_deref() == Some("cookie_expired"))
                .count(),
            7
        );
    });
}

#[test]
fn checkin_batch_stop_prevents_unsubmitted_posts_but_keeps_the_inflight_receipt() {
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services =
        Services::new(runtime.handle(), source(root.path())).with_checkin_loopback_fixture();
    let network = tokio::runtime::Runtime::new().unwrap();
    let mut calls = queued_sites(&services, &network, 2, 2);
    let job = plan(&services, JobAction::Checkin, JobScope::AllEnabled);
    services
        .start_checkin(key(999), Operation::Job(job))
        .unwrap();
    network.block_on(async {
        let (one, _, first) = request(&mut calls).await;
        let (two, _, second) = request(&mut calls).await;
        assert_ne!(one, two);
        reply(first, r#"{"success":true}"#).await;
        let (site, headers, post) = request(&mut calls).await;
        assert_eq!(site, one);
        assert!(headers.starts_with("POST "));
        let mut progress = services.observe_checkin();
        let state = tokio::time::timeout(
            Duration::from_secs(3),
            progress.wait_for(|s| {
                s.last_job.as_ref().is_some_and(|job| {
                    job.items
                        .iter()
                        .any(|item| item.status == JobStatus::Submitted)
                })
            }),
        )
        .await
        .unwrap()
        .unwrap()
        .clone();
        let active = state.last_job.as_ref().unwrap();
        assert_eq!(
            active
                .items
                .iter()
                .filter(|i| i.status == JobStatus::Queued)
                .count(),
            2
        );
        assert_eq!(
            active
                .items
                .iter()
                .filter(|i| i.status == JobStatus::Checking)
                .count(),
            1
        );
        active.stop();
        drop(progress);
        reply(second, r#"{"success":true}"#).await;
        reply(post, r#"{"unexpected":"unknown result"}"#).await;
        let report = terminal(&services).await;
        assert_eq!(report.counts().pending, 1);
        assert_eq!(report.counts().not_run, 3);
        assert_eq!(report.counts().failed, 0);
        assert!(calls.try_recv().is_err());
        let rows = services
            .checkin_records(&RecordQuery::default())
            .unwrap()
            .unwrap();
        assert_eq!(rows.rows.len(), 1);
        assert_eq!(rows.rows[0].error_code.as_deref(), Some("result_unknown"));
    });
}

#[test]
fn checkin_batch_timer_reuses_the_post_checkin_sample_and_keeps_one_alert() {
    use ccr_checkin::notifications::{Kind, Message, Settings};
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services =
        Services::new(runtime.handle(), source(root.path())).with_checkin_loopback_fixture();
    let network = tokio::runtime::Runtime::new().unwrap();
    let mut calls = queued_sites(&services, &network, 1, 1);
    let initial = data(&services);
    let row = &initial.accounts[0];
    let mut sent = services.subscribe_notifications();
    let enabled = Settings {
        system: true,
        exceptions: true,
        ..Default::default()
    };
    assert_eq!(
        run(
            &services,
            Operation::Notifications(Settings::default(), enabled),
            101
        )
        .result,
        Some(Ok(Outcome::Saved))
    );
    assert_eq!(
        run(
            &services,
            Operation::Notifications(Settings::default(), Settings::default()),
            102
        )
        .result,
        Some(Err(OperationError::TargetsChanged))
    );
    let limit = initial
        .balance_policy
        .as_ref()
        .unwrap()
        .threshold(&row.id, &row.version.identity, "USD", Some(5.))
        .unwrap();
    assert_eq!(
        run(&services, Operation::BalancePolicy(limit), 1).result,
        Some(Ok(Outcome::Saved))
    );
    let schedule = initial.balance_schedule(Some(6)).unwrap();
    *services.checkin_operations.balance_at.lock().unwrap() =
        Some(chrono::Utc::now() - chrono::Duration::hours(6));
    assert_eq!(
        run(&services, Operation::BalancePlan(schedule), 2).result,
        Some(Ok(Outcome::Saved))
    );
    *services.checkin_operations.balance_at.lock().unwrap() = None;
    let job = plan(&services, JobAction::Checkin, JobScope::AllEnabled);
    services.start_checkin(key(3), Operation::Job(job)).unwrap();
    network.block_on(async {
        for (method, body) in [
            ("GET ", r#"{"success":true,"data":{"id":1}}"#),
            ("POST ", r#"{"success":true,"data":{"reward":"1 USD"}}"#),
            ("GET ", r#"{"success":true,"data":{"id":1,"balance":0}}"#),
        ] {
            let (_, headers, stream) = request(&mut calls).await;
            assert!(headers.starts_with(method));
            reply(stream, body).await;
        }
        let checkin = terminal(&services).await;
        assert_eq!(checkin.items[0].balance, Some(BalanceRefresh::Updated));
        let since = data(&services)
            .balance_policy
            .unwrap()
            .low_since(&row.id)
            .unwrap();
        *services.checkin_operations.balance_at.lock().unwrap() =
            Some(since + chrono::Duration::seconds(1));
        tokio::select! {
            result = services.balance_tick(key(4)) => {
                assert_eq!(result, Ok(Some(Duration::from_secs(6 * 3600))));
            }
            _ = calls.recv() => panic!("periodic refresh repeated the post-check-in query"),
        }
        let state = services.checkin_operation_state();
        assert!(Arc::ptr_eq(state.last_job.as_ref().unwrap(), &checkin));
        let report = state.background_job.as_ref().unwrap();
        assert_eq!(report.items[0].status, JobStatus::Recent);
        assert_eq!(report.counts().recent, 1);
        assert_eq!(report.counts().completed, 1);
        assert_eq!(report.counts().not_run, 0);
        let notification = sent.try_recv().unwrap();
        assert_eq!(notification.message, Message::Low);
        assert!(sent.try_recv().is_err());
        let inbox = data(&services).inbox.unwrap();
        assert_eq!(inbox.settings, enabled);
        assert_eq!(inbox.events.len(), 2);
        assert_eq!(inbox.events[0].kind, Kind::Periodic);
        assert_eq!(inbox.events[1].kind, Kind::ManualCheckin);
        assert_eq!(inbox.events[1].id, notification.id);
        assert!(inbox.events[1].items[0].low_since.is_some());
        assert!(inbox.events[0].items[0].low_since.is_none());
        assert_eq!(
            data(&services).balance_policy.unwrap().low_since(&row.id),
            Some(since)
        );
        assert!(calls.try_recv().is_err());
    });
    runtime.shutdown();
}

#[test]
fn checkin_batch_balance_failure_keeps_reward_and_does_not_submit_again() {
    for response in [
        r#"{"success":false,"message":"Unauthorized request"}"#,
        r#"{"success":true,"data":{"id":8,"balance":999}}"#,
        r#"{"success":true,"data":{"id":8,"balance":0}}"#,
        r#"{"success":true,"message":"Unauthorized","data":{"id":1,"balance":0}}"#,
        r#"{"success":true,"message":"Unauthorized","data":{"id":1,"balance":999}}"#,
        r#"{"success":true,"data":{"id":1,"message":"Unauthorized","balance":999}}"#,
    ] {
        assert_eq!(
            rejected_balance(response, false),
            OperationError::Credentials
        );
    }
    assert_eq!(
        rejected_balance(r#"{"success":true,"data":{"id":8,"balance":999}}"#, true),
        OperationError::Credentials
    );
}

#[test]
fn checkin_batch_balance_unit_error_does_not_advise_network_or_credential_repair() {
    use ccr_checkin::BalanceUnitError::*;
    for (body, issue) in [
        (
            r#"{"success":true,"data":{"id":1,"balance":0,"currency":"?"}}"#,
            Unrecognized,
        ),
        (
            r#"{"success":true,"currency":"CNY","data":{"id":1,"balance":0,"currency":"USD"}}"#,
            Conflicting,
        ),
        (
            r#"{"success":true,"data":{"id":1,"quota":6000,"used_quota":700,"currency":"CNY"}}"#,
            Conversion,
        ),
    ] {
        assert_eq!(
            rejected_balance(body, false),
            OperationError::BalanceUnit(issue)
        );
    }
}

fn rejected_balance(response: &str, cookie_only: bool) -> OperationError {
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services =
        Services::new(runtime.handle(), source(root.path())).with_checkin_loopback_fixture();
    let network = tokio::runtime::Runtime::new().unwrap();
    let mut calls = queued_sites(&services, &network, 1, 1);
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    if cookie_only {
        db.execute("UPDATE checkin_accounts SET api_user=''", [])
            .unwrap();
    }
    let job = plan(&services, JobAction::Checkin, JobScope::AllEnabled);
    let mut old = BalanceSnapshot::new(job.targets[0].id.clone(), 10., 2., 8., "USD".into());
    let target = &job.targets[0];
    let limit = data(&services)
        .balance_policy
        .unwrap()
        .threshold(&target.id, &target.identity, "USD", Some(5.))
        .unwrap();
    assert_eq!(
        run(&services, Operation::BalancePolicy(limit), 7).result,
        Some(Ok(Outcome::Saved))
    );
    old.recorded_at -= chrono::Duration::minutes(10);
    checkin_repo::insert_balance(&db, &old).unwrap();
    services
        .start_checkin(key(999), Operation::Job(job))
        .unwrap();
    network.block_on(async {
        for (verb, response) in [
            ("GET ", r#"{"success":true,"data":{"id":1}}"#),
            (
                "POST ",
                r#"{"success":true,"message":"done","data":{"reward":"1 USD"}}"#,
            ),
            ("GET ", response),
        ] {
            let (_, headers, stream) = request(&mut calls).await;
            assert!(headers.starts_with(verb));
            reply(stream, response).await;
        }
        let report = terminal(&services).await;
        let item = &report.items[0];
        assert_eq!(item.status, JobStatus::Checked(CheckinStatus::Success));
        assert_eq!(item.reward.as_deref(), Some("1 USD"));
        let Some(BalanceRefresh::Failed(error)) = item.balance else {
            panic!("expected a failed balance refresh");
        };
        if matches!(error, OperationError::BalanceUnit(_)) {
            let site = item.target.provider_revision.as_ref().unwrap();
            let caps = services.checkin_operation_state().provider_status(site);
            assert_eq!(caps.balance, ccr_checkin::protocol::Capability::Failed);
            assert_eq!(caps.checkin, ccr_checkin::protocol::Capability::Verified);
        }
        assert_eq!(report.counts().success, 1);
        let rows = services
            .checkin_records(&RecordQuery::default())
            .unwrap()
            .unwrap();
        assert_eq!(rows.rows.len(), 1);
        assert_eq!(rows.rows[0].reward.as_deref(), Some("1 USD"));
        let stored = checkin_repo::get_latest_balance(&db, &old.account_id)
            .unwrap()
            .unwrap();
        assert_eq!(stored.id, old.id);
        assert_eq!(stored.remaining_quota, 8.);
        assert_eq!(
            data(&services)
                .balance_policy
                .unwrap()
                .low_since(&old.account_id),
            None
        );
        assert!(data(&services).accounts[0].last_balance_check_at.is_none());
        assert!(calls.try_recv().is_err());
        error
    })
}

impl Services {
    pub(crate) fn publish_pending_checkin_for_test(&self, id: &str) {
        let mut job = plan(self, JobAction::Checkin, JobScope::Single(id.into()));
        let report = JobReport {
            receipt: ccr_checkin::notifications::new_receipt(),
            periodic: false,
            scheduled: false,
            action: JobAction::Checkin,
            stop: Default::default(),
            items: vec![Arc::new(JobItem {
                recovery: None,
                submitted_here: true,
                balance: None,
                reward: None,
                target: job.targets.remove(0),
                status: JobStatus::Checked(CheckinStatus::Failed),
                error_code: Some("result_unknown".into()),
                skip_reason: None,
                message: None,
                admission_error: None,
            })],
        };
        self.checkin_operations.state.lock().unwrap().last_job = Some(Arc::new(report));
        self.checkin_operations
            .finish(Ok(Outcome::JobFinished), None);
    }
}

#[test]
fn checkin_batch_future_balance_timestamp_does_not_prevent_a_fresh_query() {
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services =
        Services::new(runtime.handle(), source(root.path())).with_checkin_loopback_fixture();
    let network = tokio::runtime::Runtime::new().unwrap();
    let mut calls = queued_sites(&services, &network, 1, 1);
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute(
        "UPDATE checkin_accounts SET last_balance_check_at=?1",
        [(chrono::Utc::now() + chrono::Duration::days(2)).to_rfc3339()],
    )
    .unwrap();
    let job = plan(&services, JobAction::Checkin, JobScope::AllEnabled);
    services
        .start_checkin(key(999), Operation::Job(job))
        .unwrap();
    network.block_on(async {
        for response in [
            r#"{"success":true,"data":{"id":1,"is_checked_in":true}}"#,
            r#"{"success":true,"data":{"id":1,"balance":16}}"#,
        ] {
            let (_, headers, stream) = request(&mut calls).await;
            assert!(headers.starts_with("GET "));
            reply(stream, response).await;
        }
        let report = terminal(&services).await;
        assert_eq!(report.counts().already, 1);
        assert_eq!(report.items[0].balance, Some(BalanceRefresh::Updated));
        assert!(calls.try_recv().is_err());
    });
}

#[test]
fn mixed_jobs_confirm_identity_retain_results_throttle_and_preserve_failed_samples() {
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let services =
        Services::new(owner.handle(), source(root.path())).with_checkin_loopback_fixture();
    let network = tokio::runtime::Runtime::new().unwrap();
    let listener = network
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let addr = listener.local_addr().unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let calls = requests.clone();
    let force_failure = Arc::new(AtomicBool::new(false));
    let fail_good = force_failure.clone();
    let server = network.spawn(async move {
        loop {
            let (mut stream,_) = listener.accept().await.unwrap();
            let request = read_headers(&mut stream).await.to_ascii_lowercase();
            let user = request.lines().find_map(|line|line.strip_prefix("new-api-user: ")).unwrap();
            let method = request.split_whitespace().next().unwrap();
            calls.lock().unwrap().push((method.to_string(),user.to_string()));
            tokio::time::sleep(Duration::from_millis(50)).await;
            let (status, body) = if user == "bad" || (user == "good" && fail_good.load(Ordering::SeqCst)) {
                ("401 Unauthorized", r#"{"success":false,"message":"denied"}"#)
            } else if method == "post" {
                ("200 OK",r#"{"success":true,"message":"Fixture saved 1 record; consent=1; session=private-echo; opaque fixture-secret; ticket xy7; other r7z; scope USD","data":{"reward":"1 USD"}}"#)
            } else if user == "today" {
                ("200 OK",r#"{"success":true,"data":{"check_in_today":true,"quota":500000,"used_quota":100000}}"#)
            } else {
                ("200 OK",r#"{"success":true,"data":{"quota":500000,"used_quota":100000}}"#)
            };
            let header = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len());
            stream.write_all(header.as_bytes()).await.unwrap();
        }
    });
    let created = run(
        &services,
        Operation::AddProvider(provider(&format!("http://{addr}"))),
        1,
    );
    let provider_id = created.snapshot.as_ref().unwrap().providers[0].id.clone();
    let mut ids = BTreeMap::new();
    for (index, user) in ["good", "today", "bad", "off"].into_iter().enumerate() {
        let mut a = account(provider_id.clone());
        a.cookies_json = Secret::new(if user == "bad" {
            r#"{"consent":"1","session":"401"}"#
        } else {
            r#"{"consent":"1","session":"fixture-secret","token":"xy7","custom":"r7z","sid":"USD"}"#
        });
        a.name = user.into();
        a.api_user = user.into();
        let added = run(&services, enroll(&services, a), index as u64 + 2);
        ids.insert(user, added.created_account.clone().unwrap());
    }
    let stale = plan(&services, JobAction::Checkin, JobScope::AllEnabled);
    let toggle = UpdateAccountRequest {
        name: None,
        cookies_json: None,
        api_user: None,
        enabled: Some(false),
        extra_config: None,
    };
    run(
        &services,
        reviewed_edit(&services.source, &ids["off"], toggle, None),
        7,
    );
    assert_eq!(
        run(&services, Operation::Job(stale.clone()), 8).result,
        Some(Err(OperationError::TargetsChanged))
    );
    assert!(requests.lock().unwrap().is_empty());
    let selected = JobScope::Selected(ids.values().cloned().collect());
    let job = plan(&services, JobAction::Checkin, selected);
    services
        .start_checkin(key(9), Operation::Job(job.clone()))
        .unwrap();
    assert_eq!(
        services.start_checkin(key(10), Operation::Job(job)),
        Err(OperationError::Busy)
    );
    let mut watch = services.observe_checkin();
    network.block_on(async {
        while watch.borrow_and_update().busy {
            tokio::time::timeout(Duration::from_secs(10), watch.changed())
                .await
                .unwrap()
                .unwrap();
        }
    });
    drop(watch);
    let late = services.observe_checkin();
    let retained = late.borrow().last_job.clone().unwrap();
    let items: BTreeMap<_, _> = retained
        .items
        .iter()
        .map(|i| (i.target.name.as_str(), i))
        .collect();
    assert_eq!(
        items["good"].status,
        JobStatus::Checked(CheckinStatus::Success)
    );
    let message = items["good"].message.as_deref().unwrap();
    let bad_message = items["bad"].message.as_deref().unwrap();
    assert!(bad_message.contains("HTTP 401: denied"));
    assert_eq!(items["bad"].error_code.as_deref(), Some("cookie_expired"));
    assert!(message.contains("Fixture saved 1 record"));
    assert!(!message.contains("consent=1") && !message.contains("xy7"));
    assert!(!message.contains("r7z") && !message.contains("USD"));
    assert!(!message.contains("private-echo") && !message.contains("fixture-secret"));
    let stored = services
        .checkin_records(&RecordQuery {
            account: Some(record_target(&services, &ids["good"])),
            ..Default::default()
        })
        .unwrap()
        .unwrap();
    let record = &stored.rows[0];
    assert_eq!(record.reward.as_deref(), Some("1 USD"));
    assert_eq!(record.reason.as_deref(), Some(message));
    assert_eq!(
        items["today"].status,
        JobStatus::Checked(CheckinStatus::AlreadyCheckedIn)
    );
    assert_eq!(
        items["off"].skip_reason.as_deref(),
        Some("account_disabled")
    );
    assert_eq!(
        items["bad"].status,
        JobStatus::Checked(CheckinStatus::Failed)
    );
    assert_eq!(items["bad"].target.id, ids["bad"]);
    let calls = requests.lock().unwrap().clone();
    assert_eq!(calls.len(), 6);
    assert_eq!(items["good"].balance, Some(BalanceRefresh::Updated));
    assert_eq!(items["today"].balance, Some(BalanceRefresh::Updated));
    assert_eq!(retained.counts().disabled, 1);
    assert_eq!(retained.counts().already, 1);
    assert_eq!(retained.counts().failed, 1);
    let refused = run(&services, Operation::Job(stale), 10);
    assert_eq!(refused.result, Some(Err(OperationError::TargetsChanged)));
    assert_eq!(refused.last_job.as_ref().unwrap().items.len(), 4);
    assert_eq!(refused.last_job.as_ref().unwrap().counts().success, 1);
    assert_eq!(requests.lock().unwrap().len(), 6);
    assert_eq!(
        calls
            .iter()
            .filter(|(_, user)| user == "bad")
            .map(|(verb, _)| verb.as_str())
            .collect::<Vec<_>>(),
        ["get"]
    );
    let all = run(
        &services,
        Operation::Job(plan(&services, JobAction::Balance, JobScope::AllEnabled)),
        11,
    );
    let all = all.last_job.as_ref().unwrap();
    assert_eq!(all.items.len(), 3);
    assert_eq!(
        all.items
            .iter()
            .filter(|i| i.status == JobStatus::Recent)
            .count(),
        2
    );
    assert_eq!(requests.lock().unwrap().len(), 7);
    let before = data(&services);
    assert_eq!(before.balances.groups["USD"].accounts, 2);
    let prior = before
        .accounts
        .iter()
        .find(|r| r.id == ids["good"])
        .unwrap();
    assert!(prior.last_balance_check_at.is_some());
    let selected = BTreeSet::from([ids["good"].clone(), ids["off"].clone()]);
    let fresh = run(
        &services,
        Operation::Job(plan(
            &services,
            JobAction::Balance,
            JobScope::Selected(selected),
        )),
        12,
    );
    let fresh = fresh.last_job.as_ref().unwrap();
    assert_eq!(fresh.items.len(), 1);
    assert_eq!(fresh.items[0].status, JobStatus::Recent);
    assert_eq!(requests.lock().unwrap().len(), 7);
    force_failure.store(true, Ordering::SeqCst);
    let single = || {
        Operation::Job(plan(
            &services,
            JobAction::Balance,
            JobScope::Single(ids["good"].clone()),
        ))
    };
    let saved =
        chrono::DateTime::parse_from_rfc3339(prior.last_balance_check_at.as_deref().unwrap())
            .unwrap()
            .to_utc();
    let clock = |delta| {
        *services.checkin_operations.balance_at.lock().unwrap() =
            Some(saved + chrono::Duration::milliseconds(delta))
    };
    clock(29_999);
    let skipped = run(&services, single(), 13);
    assert_eq!(
        skipped.last_job.as_ref().unwrap().items[0].status,
        JobStatus::Recent
    );
    assert_eq!(
        run(&services, Operation::Balance(ids["good"].clone()), 13).result,
        Some(Ok(Outcome::BalanceRecent))
    );
    assert_eq!(requests.lock().unwrap().len(), 7);
    clock(30_000);
    let failed = run(&services, single(), 13);
    let feedback = failed.last_job.as_ref().unwrap().items[0]
        .message
        .as_deref()
        .unwrap();
    assert!(feedback.contains("HTTP 401"), "{feedback}");
    assert!(!feedback.contains("非 JSON"), "{feedback}");
    assert_eq!(
        failed.last_job.as_ref().unwrap().items[0]
            .error_code
            .as_deref(),
        Some("cookie_expired")
    );
    let after = data(&services);
    assert_eq!(
        after.accounts.iter().find(|r| r.id == ids["good"]).unwrap(),
        prior
    );
    assert_eq!(requests.lock().unwrap().len(), 8);
    force_failure.store(false, Ordering::SeqCst);
    clock(-1);
    let conn = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    conn.execute_batch("CREATE TRIGGER reject_refresh BEFORE UPDATE OF last_balance_check_at ON checkin_accounts BEGIN SELECT RAISE(ABORT, 'fixture persistence failure'); END;").unwrap();
    let failed = run(&services, single(), 14);
    assert_eq!(
        failed.last_job.as_ref().unwrap().items[0].status,
        JobStatus::Failed
    );
    let after = data(&services);
    assert_eq!(
        after.accounts.iter().find(|r| r.id == ids["good"]).unwrap(),
        prior
    );
    assert_eq!(requests.lock().unwrap().len(), 9);
    server.abort();
    owner.shutdown();
}

// Validate the same synthetic import that is handed to native acceptance.
#[cfg(feature = "native-checkin-fixture")]
#[test]
fn documented_fixture_imports_via_preview_and_runs_the_marked_custom_provider() {
    use crate::runtime::LaunchMode;
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};
    struct Server(Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/checkin_fixture.py");
    let python = if cfg!(windows) { "python" } else { "python3" };
    let mut server = Server(
        Command::new(python)
            .arg("-B")
            .arg(script)
            .args(["--delay-ms", "0"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut output = BufReader::new(server.0.stdout.take().unwrap());
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    assert!(line.contains("--fixture-checkin-loopback"));
    line.clear();
    output.read_line(&mut line).unwrap();
    let file = PathBuf::from(line.trim().strip_prefix("Import: ").unwrap());
    let root = file.parent().unwrap();
    let outputs = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../outputs/desktop")
        .canonicalize()
        .unwrap();
    assert_eq!(
        root.canonicalize().unwrap().parent(),
        Some(outputs.as_path())
    );
    assert!(
        root.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("checkin-")
    );
    let args = vec![
        "--fixture-checkin-loopback".into(),
        "--fixture-profiles".into(),
        root.join("profiles.toml").into_os_string(),
        "--fixture-registry".into(),
        root.join("config.toml").into_os_string(),
    ];
    let LaunchMode::CheckinFixture(source) = LaunchMode::parse(args).unwrap() else {
        panic!("expected check-in fixture");
    };
    let runtime = RuntimeOwner::new().unwrap();
    let services = Services::new(runtime.handle(), source).with_checkin_loopback_fixture();
    let mut preview = services
        .checkin_import_preview(key(1), file.clone())
        .unwrap();
    let session = tokio::runtime::Runtime::new().unwrap().block_on(async {
        loop {
            if let Some(ccr_app::runtime::TaskEvent::Terminal(result)) = preview.next().await {
                if let Completion::Success(session) = result.as_ref() {
                    break session.clone();
                }
                panic!("fixture import preview failed");
            }
        }
    });
    assert!(!root.join("checkin.db").exists());
    let imported = run(
        &services,
        Operation::Extended(ExtendedCommand::Import {
            session: session.clone(),
            overwrite: false,
        }),
        2,
    );
    assert_eq!(imported.result, Some(Ok(Outcome::Extended)));
    assert_eq!(data(&services).accounts.len(), 5);
    let job = plan(&services, JobAction::Checkin, JobScope::AllEnabled);
    let state = run(&services, Operation::Job(job), 3);
    let items = &state.last_job.as_ref().unwrap().items;
    assert_eq!(items.len(), 4);
    for status in [
        CheckinStatus::Success,
        CheckinStatus::AlreadyCheckedIn,
        CheckinStatus::Skipped,
        CheckinStatus::Failed,
    ] {
        assert_eq!(
            items
                .iter()
                .filter(|item| item.status == JobStatus::Checked(status))
                .count(),
            1
        );
    }
    drop(server);
    let journal: Vec<_> = output.lines().collect::<Result<_, _>>().unwrap();
    assert_eq!(journal.len(), 6);
    let requests = |name: &str| {
        journal
            .iter()
            .filter(|line| line.contains(name))
            .filter_map(|line| line.split_whitespace().nth(1))
            .collect::<Vec<_>>()
    };
    assert_eq!(requests("Ready"), ["GET", "POST", "GET"]);
    assert_eq!(requests("Today"), ["GET", "GET"]);
    assert_eq!(requests("Expired"), ["GET"]);
    assert!(journal.iter().any(|line| line.ends_with("GET Expired 401")));
    drop(services);
    runtime.shutdown();
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(feature = "native-checkin-fixture")]
#[test]
fn documented_fixture_tracks_checked_in_state_and_repairs_expired_account() {
    use crate::runtime::LaunchMode;
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};
    struct Server(Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    #[derive(Default)]
    struct CleanupDirs(std::cell::RefCell<Vec<PathBuf>>);
    impl Drop for CleanupDirs {
        fn drop(&mut self) {
            for dir in self.0.get_mut().iter().rev() {
                let _ = std::fs::remove_dir_all(dir);
            }
        }
    }
    let cleanup = CleanupDirs::default();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/checkin_fixture.py");
    let python = if cfg!(windows) { "python" } else { "python3" };
    let mut server = Server(
        Command::new(python)
            .arg("-B")
            .arg(script)
            .args(["--delay-ms", "0"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let mut output = BufReader::new(server.0.stdout.take().unwrap());
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    assert!(line.contains("--fixture-checkin-loopback"));
    line.clear();
    output.read_line(&mut line).unwrap();
    let file = PathBuf::from(line.trim().strip_prefix("Import: ").unwrap());
    let root = file.parent().unwrap().to_path_buf();
    cleanup.0.borrow_mut().push(root.clone());

    let import_accounts = |services: &Services, import_file: &PathBuf, base_key: u64| {
        let mut preview = services
            .checkin_import_preview(key(base_key), import_file.clone())
            .unwrap();
        let session = tokio::runtime::Runtime::new().unwrap().block_on(async {
            loop {
                if let Some(ccr_app::runtime::TaskEvent::Terminal(result)) = preview.next().await {
                    if let Completion::Success(session) = result.as_ref() {
                        break session.clone();
                    }
                    panic!("fixture import preview failed");
                }
            }
        });
        let imported = run(
            services,
            Operation::Extended(ExtendedCommand::Import {
                session,
                overwrite: false,
            }),
            base_key + 1,
        );
        assert_eq!(imported.result, Some(Ok(Outcome::Extended)));
    };
    let status_by_id = |state: &Arc<OperationState>| -> BTreeMap<String, JobStatus> {
        state
            .last_job
            .as_ref()
            .unwrap()
            .items
            .iter()
            .map(|item| (item.target.id.clone(), item.status))
            .collect()
    };

    let args = vec![
        "--fixture-checkin-loopback".into(),
        "--fixture-profiles".into(),
        root.join("profiles.toml").into_os_string(),
        "--fixture-registry".into(),
        root.join("config.toml").into_os_string(),
    ];
    let LaunchMode::CheckinFixture(fixture_source) = LaunchMode::parse(args).unwrap() else {
        panic!("expected check-in fixture");
    };
    let runtime = RuntimeOwner::new().unwrap();
    let services = Services::new(runtime.handle(), fixture_source).with_checkin_loopback_fixture();
    import_accounts(&services, &file, 1);

    // 1. 首次批量签到：Ready 成功、Today 已签、Expired 401 失败、Paused 跳过。
    let first = run(
        &services,
        Operation::Job(plan(&services, JobAction::Checkin, JobScope::AllEnabled)),
        3,
    );
    let first_statuses = status_by_id(&first);
    assert_eq!(
        first_statuses.get("fixture-101"),
        Some(&JobStatus::Checked(CheckinStatus::Success))
    );
    assert_eq!(
        first_statuses.get("fixture-102"),
        Some(&JobStatus::Checked(CheckinStatus::AlreadyCheckedIn))
    );
    assert_eq!(
        first_statuses.get("fixture-103"),
        Some(&JobStatus::Checked(CheckinStatus::Failed))
    );
    assert_eq!(
        first_statuses.get("fixture-105"),
        Some(&JobStatus::Checked(CheckinStatus::Skipped))
    );

    let repair_expired = |services: &Services, key_id: u64| {
        let storage = services
            .checkin_operations
            .storage(&services.source)
            .unwrap();
        let account = storage.accounts().get("fixture-103").unwrap();
        let provider = storage.providers().get(&account.provider_id).unwrap();
        let edit = UpdateAccountRequest {
            name: None,
            cookies_json: Some(Secret::new(r#"{"session":"synthetic-103-repaired"}"#)),
            api_user: None,
            enabled: None,
            extra_config: None,
        };
        assert_eq!(
            run(
                services,
                reviewed_edit(
                    &services.source,
                    "fixture-103",
                    edit,
                    Some(credentials::revision(&account, &provider)),
                ),
                key_id,
            )
            .result,
            Some(Ok(Outcome::Saved))
        );
    };

    // 2. 修复 Expired 凭据为受控替换值，并仅重试 Expired。
    repair_expired(&services, 4);
    let retry_expired = run(
        &services,
        Operation::Job(plan(
            &services,
            JobAction::Checkin,
            JobScope::Selected(BTreeSet::from(["fixture-103".to_string()])),
        )),
        5,
    );
    let retry_statuses = status_by_id(&retry_expired);
    assert_eq!(retry_statuses.len(), 1);
    assert_eq!(
        retry_statuses.get("fixture-103"),
        Some(&JobStatus::Checked(CheckinStatus::Success))
    );

    // 3. 使用全新本地库连接同一运行中的夹具服务，核对服务端状态记忆避免重复 POST。
    let second_root = root.parent().unwrap().join(format!(
        "{}-second",
        root.file_name().unwrap().to_string_lossy()
    ));
    std::fs::create_dir(&second_root).unwrap();
    cleanup.0.borrow_mut().push(second_root.clone());
    std::fs::write(second_root.join("config.toml"), "").unwrap();
    std::fs::write(second_root.join("profiles.toml"), "").unwrap();
    std::fs::write(
        second_root.join(".ccr-gpui-checkin-fixture"),
        b"ccr-gpui-checkin-fixture-v1",
    )
    .unwrap();
    let second_file = second_root.join("accounts.json");
    std::fs::copy(&file, &second_file).unwrap();
    let second_args = vec![
        "--fixture-checkin-loopback".into(),
        "--fixture-profiles".into(),
        second_root.join("profiles.toml").into_os_string(),
        "--fixture-registry".into(),
        second_root.join("config.toml").into_os_string(),
    ];
    let LaunchMode::CheckinFixture(second_source) = LaunchMode::parse(second_args).unwrap() else {
        panic!("expected second check-in fixture");
    };
    let second_services =
        Services::new(runtime.handle(), second_source).with_checkin_loopback_fixture();
    import_accounts(&second_services, &second_file, 10);
    let second_batch = run(
        &second_services,
        Operation::Job(plan(
            &second_services,
            JobAction::Checkin,
            JobScope::AllEnabled,
        )),
        12,
    );
    let second_statuses = status_by_id(&second_batch);
    assert_eq!(
        second_statuses.get("fixture-101"),
        Some(&JobStatus::Checked(CheckinStatus::AlreadyCheckedIn))
    );
    assert_eq!(
        second_statuses.get("fixture-102"),
        Some(&JobStatus::Checked(CheckinStatus::AlreadyCheckedIn))
    );
    assert_eq!(
        second_statuses.get("fixture-103"),
        Some(&JobStatus::Checked(CheckinStatus::Failed))
    );
    assert_eq!(
        second_statuses.get("fixture-105"),
        Some(&JobStatus::Checked(CheckinStatus::Skipped))
    );

    // 修复第二个会话里的 Expired，服务端应回报 check_in_today=true，不再触发第二次 POST。
    repair_expired(&second_services, 13);
    let second_expired = run(
        &second_services,
        Operation::Job(plan(
            &second_services,
            JobAction::Checkin,
            JobScope::Selected(BTreeSet::from(["fixture-103".to_string()])),
        )),
        14,
    );
    let second_expired_statuses = status_by_id(&second_expired);
    assert_eq!(second_expired_statuses.len(), 1);
    assert_eq!(
        second_expired_statuses.get("fixture-103"),
        Some(&JobStatus::Checked(CheckinStatus::AlreadyCheckedIn))
    );

    drop(server);
    let journal: Vec<_> = output.lines().collect::<Result<_, _>>().unwrap();
    let requests = |name: &str| {
        journal
            .iter()
            .filter(|line| line.contains(name))
            .filter_map(|line| line.split_whitespace().nth(1))
            .collect::<Vec<_>>()
    };
    assert_eq!(requests("Ready"), ["GET", "POST", "GET", "GET", "GET"]);
    assert_eq!(requests("Today"), ["GET", "GET", "GET", "GET"]);
    assert_eq!(
        requests("Expired"),
        ["GET", "GET", "POST", "GET", "GET", "GET", "GET"]
    );
    assert!(requests("Paused provider").is_empty());
    assert!(requests("Disabled").is_empty());
    assert_eq!(journal.len(), 16);
    assert_eq!(
        journal
            .iter()
            .filter(|line| line.ends_with("GET Expired 401"))
            .count(),
        2
    );
    assert_eq!(
        journal
            .iter()
            .filter(|line| line.ends_with("POST Expired 200"))
            .count(),
        1
    );
    drop(second_services);
    drop(services);
    runtime.shutdown();
}

#[test]
fn credentials_changed_after_service_admission_cannot_be_used_for_either_request() {
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services =
        Services::new(runtime.handle(), source(root.path())).with_checkin_loopback_fixture();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let added = run(&services, Operation::AddProvider(provider(&base)), 1);
    let site = &added.snapshot.as_ref().unwrap().providers[0].id;
    run(&services, enroll(&services, account(site.clone())), 2);
    let pending = plan(&services, JobAction::Checkin, JobScope::AllEnabled);
    let id = &pending.targets[0].id;
    let owner = &services.checkin_operations;
    let storage = owner.storage(&services.source).unwrap();
    let (account, provider) = network_target(&storage, &services.source, id).unwrap();
    let (service, _) =
        service_for_account(&storage, &services.source, owner, &account, provider).unwrap();
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute(
        "UPDATE checkin_accounts SET api_user='changed',cookies_json_encrypted='unreadable'",
        [],
    )
    .unwrap();
    assert_eq!(
        pending.revalidate(&services.source),
        Err(OperationError::TargetsChanged)
    );
    let network = tokio::runtime::Runtime::new().unwrap();
    network.block_on(async {
        assert!(matches!(
            service.checkin(id).await,
            Err(ccr_checkin::CheckinServiceError::Account(_))
        ));
        assert!(matches!(
            service.query_balance(id).await,
            Err(ccr_checkin::CheckinServiceError::Account(_))
        ));
        let connection = service.test_connection(id).await;
        let verification = service.validate_cached_waf_access(id).await;
        assert!(matches!(
            connection,
            Err(ccr_checkin::CheckinServiceError::Account(_))
        ));
        assert!(matches!(
            verification,
            Err(ccr_checkin::CheckinServiceError::Account(_))
        ));
    });
    assert!(matches!(listener.accept(),Err(e) if e.kind()==std::io::ErrorKind::WouldBlock));
    assert!(checkin_repo::get_all_records(&db, 1).unwrap().is_empty());
    runtime.shutdown();
}

#[test]
fn queued_balance_items_recheck_changes_from_another_client_before_sending() {
    let root = tempfile::tempdir().unwrap();
    let runtime = RuntimeOwner::new().unwrap();
    let services =
        Services::new(runtime.handle(), source(root.path())).with_checkin_loopback_fixture();
    let network = tokio::runtime::Runtime::new().unwrap();
    let listener = network
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (first, reached) = std::sync::mpsc::channel();
    let (release, wait) = tokio::sync::oneshot::channel();
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = calls.clone();
    let server = network.spawn(async move {
        let mut first_response = Some(wait);
        loop {
            let (mut socket,_) = listener.accept().await.unwrap();
            assert!(read_headers(&mut socket).await.starts_with("GET /api/user/self"));
            count.fetch_add(1, Ordering::SeqCst);
            if let Some(wait) = first_response.take() { first.send(()).unwrap(); wait.await.unwrap(); }
            let body = r#"{"success":true,"data":{"quota":500000,"used_quota":100000}}"#;
            let reply = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len());
            socket.write_all(reply.as_bytes()).await.unwrap();
        }
    });
    let added = run(&services, Operation::AddProvider(provider(&base)), 1);
    let provider_id = &added.snapshot.as_ref().unwrap().providers[0].id;
    for name in ["one", "two", "three", "four", "five"] {
        let mut request = account(provider_id.clone());
        request.name = name.into();
        assert_eq!(
            run(&services, enroll(&services, request), 2).result,
            Some(Ok(Outcome::Saved))
        );
    }
    let job = plan(&services, JobAction::Balance, JobScope::AllEnabled);
    let disabled = job.targets[1].id.clone();
    let refreshed = job.targets[2].id.clone();
    let changed_cookie = job.targets[3].id.clone();
    let changed_user = job.targets[4].id.clone();
    let in_flight = job.targets[0].id.clone();
    services.start_checkin(key(3), Operation::Job(job)).unwrap();
    reached.recv_timeout(Duration::from_secs(5)).unwrap();
    let connection = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    connection
        .execute(
            "UPDATE checkin_accounts SET enabled=0 WHERE id=?1",
            [&disabled],
        )
        .unwrap();
    let sample = BalanceSnapshot::new(refreshed.clone(), 10., 2., 8., "USD".into());
    connection
        .execute(
            "UPDATE checkin_accounts SET cookies_json_encrypted='changed' WHERE id=?1",
            [&changed_cookie],
        )
        .unwrap();
    connection
        .execute(
            "UPDATE checkin_accounts SET api_user='another' WHERE id IN (?1,?2)",
            [&changed_user, &in_flight],
        )
        .unwrap();
    let tx = connection.unchecked_transaction().unwrap();
    checkin_repo::insert_balance(&tx, &sample).unwrap();
    tx.execute(
        "UPDATE checkin_accounts SET last_balance_check_at=?1 WHERE id=?2",
        [sample.recorded_at.to_rfc3339(), refreshed.clone()],
    )
    .unwrap();
    tx.commit().unwrap();
    release.send(()).unwrap();
    let mut observer = services.observe_checkin();
    network.block_on(async {
        while observer.borrow_and_update().busy {
            tokio::time::timeout(Duration::from_secs(5), observer.changed())
                .await
                .unwrap()
                .unwrap();
        }
    });
    let results = observer.borrow().last_job.clone().unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        results.items[1].admission_error,
        Some(OperationError::TargetsChanged)
    );
    assert_eq!(results.items[2].status, JobStatus::Recent);
    for item in &results.items[3..] {
        assert_eq!(item.admission_error, Some(OperationError::TargetsChanged));
    }
    assert_eq!(results.items[0].status, JobStatus::Failed);
    assert!(
        checkin_repo::get_latest_balance(&connection, &in_flight)
            .unwrap()
            .is_none()
    );
    server.abort();
    runtime.shutdown();
}

#[test]
fn selected_balance_limit_counts_only_eligible_existing_accounts() {
    let mut data = CheckinData::default();
    for i in 0..1001 {
        let id = i.to_string();
        data.accounts.push(CheckinAccountRow {
            recovery: None,
            today: ccr_checkin::record_manager::AccountDay::Unknown,
            version: AccountVersion::capture(
                &CheckinAccount::new("p".into(), id.clone(), String::new(), String::new()),
                None,
            ),
            profile: Default::default(),
            created: Default::default(),
            provider_created: None,
            id: id.clone(),
            name: id,
            provider_id: "p".into(),
            provider_name: None,
            enabled: i < 1000,
            last_checkin_at: None,
            last_balance_check_at: None,
            session_renewed: false,
            balance: StoredBalance::Missing,
        });
    }
    let scope = JobScope::Selected(data.accounts.iter().map(|r| r.id.clone()).collect());
    assert_eq!(
        AccountJob::prepare(&data, JobAction::Balance, scope.clone())
            .unwrap()
            .targets
            .len(),
        1000
    );
    assert!(matches!(
        AccountJob::prepare(&data, JobAction::Checkin, scope.clone()),
        Err(OperationError::Invalid)
    ));
    data.accounts[1000].enabled = true;
    assert!(matches!(
        AccountJob::prepare(&data, JobAction::Balance, scope.clone()),
        Err(OperationError::Invalid)
    ));
    data.accounts.pop();
    assert!(matches!(
        AccountJob::prepare(&data, JobAction::Balance, scope),
        Err(OperationError::TargetsChanged)
    ));
}
