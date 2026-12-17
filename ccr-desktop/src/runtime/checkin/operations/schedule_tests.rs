use super::*;
use ccr_checkin::schedule::{Edit, Policy, Schedule};
use chrono::{Local, TimeZone};

async fn snapshot(services: &Services) -> CheckinData {
    let mut task = services.checkin_request(key(910)).unwrap();
    while let Some(event) = task.next().await {
        if let ccr_app::runtime::TaskEvent::Terminal(result) = event {
            let Completion::Success(CheckinSnapshot::Accounts(data)) = result.as_ref() else {
                panic!("expected saved accounts")
            };
            return data.clone();
        }
    }
    panic!("missing snapshot")
}

fn day() -> chrono::DateTime<Local> {
    Local
        .with_ymd_and_hms(2099, 1, 5, 8, 0, 0)
        .earliest()
        .unwrap()
}

fn schedule(services: &Services, policy: Schedule) {
    let plan = data(services).schedule.unwrap();
    let saved = run(
        services,
        Operation::Schedule(plan, Edit::Global(policy)),
        700,
    );
    assert_eq!(saved.result, Some(Ok(Outcome::Saved)));
}

fn eight() -> Schedule {
    Schedule {
        enabled: true,
        policy: Policy {
            start: 480,
            end: 481,
            ..Default::default()
        },
        ..Default::default()
    }
}

#[test]
fn run_now_rejects_oversize_while_automatic_batches_stay_bounded() {
    use ccr_checkin::schedule::Trigger;
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let network = tokio::runtime::Runtime::new().unwrap();
    let services =
        Services::new(owner.handle(), source(root.path())).with_checkin_loopback_fixture();
    let mut calls = queued_sites(&services, &network, 1, 1);
    let mut db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let mut row = checkin_repo::get_all_accounts(&db).unwrap().remove(0);
    let tx = db.transaction().unwrap();
    for i in 0..MAX_JOB_TARGETS {
        row.id = format!("bulk-{i:04}");
        row.name = row.id.clone();
        checkin_repo::insert_account(&tx, &row).unwrap();
    }
    tx.commit().unwrap();
    schedule(&services, eight());
    services.set_checkin_at(day());
    let plan = network.block_on(snapshot(&services));
    assert!(matches!(
        AccountJob::scheduled(&plan, Trigger::RunNow),
        Err(OperationError::TooManyTargets)
    ));
    assert_eq!(
        AccountJob::scheduled(&plan, Trigger::Due)
            .unwrap()
            .unwrap()
            .targets
            .len(),
        MAX_JOB_TARGETS
    );
    assert!(calls.try_recv().is_err());
    owner.shutdown();
}

#[test]
fn interleaved_run_now_holds_both_timers_then_skips_repeated_submission() {
    use ccr_checkin::schedule::Trigger;
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let network = tokio::runtime::Runtime::new().unwrap();
    let services =
        Services::new(owner.handle(), source(root.path())).with_checkin_loopback_fixture();
    let mut calls = queued_sites(&services, &network, 1, 1);
    schedule(&services, eight());
    services.set_checkin_at(day());
    let sampling = data(&services).balance_schedule(Some(6)).unwrap();
    *services.checkin_operations.balance_at.lock().unwrap() =
        Some(chrono::Utc::now() - chrono::Duration::hours(7));
    assert_eq!(
        run(&services, Operation::BalancePlan(sampling), 770).result,
        Some(Ok(Outcome::Saved))
    );
    *services.checkin_operations.balance_at.lock().unwrap() = None;
    network.block_on(async {
        let job = AccountJob::scheduled(&snapshot(&services).await, Trigger::RunNow)
            .unwrap()
            .unwrap();
        services
            .start_checkin(key(771), Operation::Job(job))
            .unwrap();
        let (_, headers, stream) = request(&mut calls).await;
        assert!(headers.starts_with("GET "));
        assert_eq!(
            services.checkin_tick(key(772)).await,
            Err(OperationError::Busy)
        );
        assert_eq!(
            services.balance_tick(key(773)).await,
            Err(OperationError::Busy)
        );
        reply(stream, r#"{"success":true,"data":{"id":1}}"#).await;
        for (method, body) in [
            ("POST ", r#"{"success":true,"data":{"reward":"1 USD"}}"#),
            ("GET ", r#"{"success":true,"data":{"id":1,"balance":3}}"#),
        ] {
            let (_, headers, stream) = request(&mut calls).await;
            assert!(headers.starts_with(method));
            reply(stream, body).await;
        }
        let manual = terminal(&services).await;
        assert_eq!(manual.counts().success, 1);
        assert_eq!(
            services.checkin_tick(key(774)).await,
            Ok(Some(Duration::from_secs(16 * 3600)))
        );
        services.balance_tick(key(775)).await.unwrap();
        let state = services.checkin_operation_state();
        assert!(Arc::ptr_eq(state.last_job.as_ref().unwrap(), &manual));
        assert_eq!(state.background_job.as_ref().unwrap().counts().recent, 1);
        assert_eq!(state.result, Some(Ok(Outcome::JobFinished)));
        assert!(calls.try_recv().is_err());
    });
    owner.shutdown();
}

#[test]
fn competing_client_is_rechecked_without_replaying_its_preflight() {
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let network = tokio::runtime::Runtime::new().unwrap();
    let session =
        || Services::new(owner.handle(), source(root.path())).with_checkin_loopback_fixture();
    let first = session();
    let other = session();
    let mut calls = queued_sites(&first, &network, 1, 1);
    let mut policy = eight();
    policy.policy.refresh_balance = false;
    schedule(&first, policy);
    first.set_checkin_at(day());
    other.set_checkin_at(day());
    network.block_on(async {
        let (delay, ()) = tokio::join!(first.checkin_tick(key(750)), async {
            let (_, headers, mut probe) = request(&mut calls).await;
            assert!(headers.starts_with("GET"));
            let wait = other.checkin_tick(key(751)).await.unwrap().unwrap();
            let report = other
                .checkin_operation_state()
                .background_job
                .clone()
                .unwrap();
            assert_eq!(report.items[0].skip_reason.as_deref(), Some("in_progress"));
            assert!(
                wait >= Duration::from_secs(1) && wait < Duration::from_secs(60),
                "{wait:?}"
            );
            assert_eq!(
                snapshot(&other).await.schedule.unwrap().unrecorded_count(),
                0
            );
            other.set_checkin_at(day() + wait);
            let second = other.checkin_tick(key(752)).await.unwrap().unwrap();
            assert!(second >= Duration::from_secs(1) && second < Duration::from_secs(60));
            assert!(Arc::ptr_eq(
                other
                    .checkin_operation_state()
                    .background_job
                    .as_ref()
                    .unwrap(),
                &report
            ));
            assert!(calls.try_recv().is_err());
            probe
                .write_all(
                    b"HTTP/1.1 503 Unavailable\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
                )
                .await
                .unwrap();
            other.set_checkin_at(day() + wait + second);
        });
        assert_eq!(delay.unwrap(), Some(Duration::from_secs(300)));
        let next = other.checkin_tick(key(753)).await.unwrap().unwrap();
        assert_eq!(
            other.checkin_now() + next,
            day() + chrono::Duration::minutes(5)
        );
        assert!(calls.try_recv().is_err());
        other.set_checkin_at(day() + chrono::Duration::minutes(5));
        let (next, ()) = tokio::join!(other.checkin_tick(key(754)), async {
            for method in ["GET", "POST"] {
                let (_, headers, stream) = request(&mut calls).await;
                assert!(headers.starts_with(method));
                reply(stream, r#"{"success":true}"#).await;
            }
        });
        assert_eq!(next.unwrap(), Some(Duration::from_secs(16 * 3600 - 300)));
        assert!(calls.try_recv().is_err());
    });
    owner.shutdown();
}

#[test]
fn a_rejected_attempt_write_does_not_replay_or_delay_another_due_account() {
    use ccr_checkin::schedule::Rule;
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let network = tokio::runtime::Runtime::new().unwrap();
    let services =
        Services::new(owner.handle(), source(root.path())).with_checkin_loopback_fixture();
    let mut calls = queued_sites(&services, &network, 1, 2);
    let mut base = eight();
    base.policy.catch_up = false;
    schedule(&services, base);
    let rows = data(&services);
    let later = rows.accounts[1].id.clone();
    let custom = Policy {
        start: 481,
        end: 482,
        refresh_balance: false,
        ..Default::default()
    };
    let change = Edit::Accounts([later.clone()].into(), Rule::Custom(custom));
    let saved = run(
        &services,
        Operation::Schedule(rows.schedule.unwrap(), change),
        705,
    );
    assert_eq!(saved.result, Some(Ok(Outcome::Saved)));
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute_batch("CREATE TRIGGER reject_attempt BEFORE INSERT ON checkin_records BEGIN SELECT RAISE(IGNORE); END").unwrap();
    network.block_on(async {
        services.set_checkin_at(day());
        let (next, ()) = tokio::join!(services.checkin_tick(key(706)), async {
            let (_, headers, probe) = request(&mut calls).await;
            assert!(headers.starts_with("GET"));
            reply(probe, r#"{"success":true}"#).await;
        });
        assert_eq!(next.unwrap(), Some(Duration::from_secs(60)));
        db.execute_batch("DROP TRIGGER reject_attempt").unwrap();
        let saved = snapshot(&services).await;
        assert!(
            saved
                .schedule
                .as_ref()
                .unwrap()
                .slot(&rows.accounts[0].id)
                .is_err()
        );
        assert_eq!(
            AccountJob::scheduled(&saved, ccr_checkin::schedule::Trigger::RunNow)
                .unwrap()
                .unwrap()
                .targets
                .len(),
            1
        );
        assert_eq!(
            services.checkin_tick(key(707)).await.unwrap(),
            next.unwrap()
        );
        assert!(calls.try_recv().is_err());
        services.set_checkin_at(day() + chrono::Duration::minutes(1));
        let (next, ()) = tokio::join!(services.checkin_tick(key(708)), async {
            for method in ["GET", "POST"] {
                let (_, headers, stream) = request(&mut calls).await;
                assert!(headers.starts_with(method));
                reply(stream, r#"{"success":true}"#).await;
            }
        });
        assert_eq!(next.unwrap(), Some(Duration::from_secs(16 * 3600 - 60)));
        let state = services.checkin_operation_state();
        let report = state.background_job.as_ref().unwrap();
        assert_eq!(report.items.len(), 1);
        assert_eq!(report.items[0].target.id, later);
        assert_eq!(report.items[0].balance, None);
        let plan = snapshot(&services).await.schedule.unwrap();
        assert_eq!(plan.unrecorded_count(), 1);
        assert_eq!(
            plan.slot(&rows.accounts[0].id),
            Err(ccr_checkin::schedule::Exclusion::Unrecorded)
        );
        assert!(
            plan.permit(&rows.accounts[0].id, ccr_checkin::schedule::Trigger::RunNow)
                .is_none()
        );
        assert!(calls.try_recv().is_err());
    });
    owner.shutdown();
}

#[test]
fn scheduled_post_with_a_challenge_keeps_the_gate_without_a_balance_request() {
    use ccr_checkin::record_manager::AccountDay;
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let network = tokio::runtime::Runtime::new().unwrap();
    let services =
        Services::new(owner.handle(), source(root.path())).with_checkin_loopback_fixture();
    let mut calls = queued_sites(&services, &network, 1, 1);
    schedule(&services, eight());
    services.set_checkin_at(day());
    network.block_on(async {
        let cycle = services.checkin_tick(key(791));
        tokio::pin!(cycle);
        for (method, body) in [
            ("GET ", r#"{"success":true,"data":{"id":1}}"#),
            ("POST ", r#"{"code":200,"message":"Turnstile verification required","data":{"reward":"9 USD"}}"#),
        ] {
            let (_, headers, stream) = tokio::select! {
                result = &mut cycle => panic!("expected {method} before {result:?}"),
                request = request(&mut calls) => request,
            };
            assert!(headers.starts_with(method));
            reply(stream, body).await;
        }
        tokio::select! {
            result = &mut cycle => assert_eq!(result, Ok(Some(Duration::from_secs(16 * 3600)))),
            _ = calls.recv() => panic!("ambiguous check-in must not start a balance query"),
        }
        let state = services.checkin_operation_state();
        let report = state.background_job.as_ref().unwrap();
        assert_eq!(report.counts().pending, 1);
        assert!(report.items[0].balance.is_none() && report.items[0].reward.is_none());
        let plan = snapshot(&services).await.schedule.unwrap();
        assert_eq!(plan.recent[0].result, AccountDay::PendingConfirmation);
        assert!(plan.permit(&report.items[0].target.id, ccr_checkin::schedule::Trigger::RunNow).is_none());
        assert!(calls.try_recv().is_err());
    });
    owner.shutdown();
}

#[test]
fn scheduled_shutdown_preserves_ambiguity_without_verification_or_further_dispatch() {
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let network = tokio::runtime::Runtime::new().unwrap();
    let services =
        Services::new(owner.handle(), source(root.path())).with_checkin_loopback_fixture();
    let mut calls = queued_sites(&services, &network, 1, 2);
    schedule(&services, eight());
    services.set_checkin_at(day());
    network.block_on(async {
        let handle = owner.handle();
        let (_, ()) = tokio::join!(services.checkin_tick(key(202)), async {
            let (_, headers, probe) = request(&mut calls).await;
            assert!(headers.starts_with("GET"));
            reply(probe, r#"{"success":true,"data":{"check_in_today":false}}"#).await;
            let (_, headers, post) = request(&mut calls).await;
            assert!(headers.starts_with("POST"));
            let shutdown = handle.shutdown();
            tokio::pin!(shutdown);
            tokio::select! {biased;
                ()=&mut shutdown=>panic!("shutdown must join the submitted request"),
                _=tokio::task::yield_now()=>{}
            }
            reply(post, r#"{"unexpected":"unknown"}"#).await;
            tokio::select! {
                ()=&mut shutdown=>{},
                _=calls.recv()=>panic!("sent a request during shutdown"),
            }
        });
        let state = services.checkin_operation_state();
        let counts = state.background_job.as_ref().unwrap().counts();
        assert_eq!((counts.pending, counts.not_run), (1, 1));
        assert!(calls.try_recv().is_err());
    });
    owner.shutdown();
}

#[test]
fn scheduled_tick_honors_both_limits_and_pauses_unsent_items_only() {
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let network = tokio::runtime::Runtime::new().unwrap();
    let services =
        Services::new(owner.handle(), source(root.path())).with_checkin_loopback_fixture();
    let mut calls = queued_sites(&services, &network, 2, 3);
    let mut settings = eight();
    settings.parallel = 4;
    settings.per_site = 2;
    settings.policy.refresh_balance = false;
    schedule(&services, settings);
    services.set_checkin_at(day());
    network.block_on(async {
        let (delay, ()) = tokio::join!(services.checkin_tick(key(108)), async {
            let mut counts = [0, 0];
            let mut held = Vec::new();
            for _ in 0..4 {
                let (site, headers, stream) = request(&mut calls).await;
                assert!(headers.starts_with("GET"));
                counts[site] += 1;
                held.push(stream);
            }
            assert_eq!(counts, [2, 2]);
            assert!(calls.try_recv().is_err());
            reply(held.pop().unwrap(), r#"{"success":true}"#).await;
            let (_, headers, post) = request(&mut calls).await;
            assert!(headers.starts_with("POST"));
            services.pause_checkins(true);
            for stream in held {
                reply(stream, r#"{"success":true}"#).await;
            }
            reply(post, r#"{"success":true}"#).await;
        });
        assert_eq!(delay.unwrap(), None);
        let state = services.checkin_operation_state();
        let report = state.background_job.as_ref().unwrap();
        let counts = report.counts();
        assert_eq!((counts.success, counts.not_run), (1, 5));
        assert_eq!(services.checkin_tick(key(109)).await.unwrap(), None);
        assert!(calls.try_recv().is_err());
    });
    owner.shutdown();
}

#[test]
fn scheduled_tick_waits_then_catches_up_only_once_and_keeps_foreground_receipts() {
    use ccr_checkin::notifications::{Kind, Message, ResultKind, Settings};
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let network = tokio::runtime::Runtime::new().unwrap();
    let session =
        || Services::new(owner.handle(), source(root.path())).with_checkin_loopback_fixture();
    let services = session();
    let mut calls = queued_sites(&services, &network, 1, 1);
    services.set_checkin_at(day());
    assert_eq!(
        network.block_on(services.checkin_tick(key(102))).unwrap(),
        None
    );
    schedule(&services, eight());
    services.set_checkin_at(day() - chrono::Duration::minutes(2));
    let mut sent = services.subscribe_notifications();
    let settings = Settings {
        system: true,
        failures_only: true,
        ..Default::default()
    };
    assert_eq!(
        run(
            &services,
            Operation::Notifications(Settings::default(), settings),
            770
        )
        .result,
        Some(Ok(Outcome::Saved))
    );
    assert_eq!(
        network.block_on(services.checkin_tick(key(103))).unwrap(),
        Some(Duration::from_secs(120))
    );
    assert!(calls.try_recv().is_err());
    services.set_checkin_at(day() + chrono::Duration::hours(3));
    network.block_on(async {
        let (delay, ()) = tokio::join!(services.checkin_tick(key(104)), async {
            for (method, body) in [
                ("GET", r#"{"success":true}"#),
                ("POST", r#"{"success":true,"data":{"reward":"4"}}"#),
                ("GET", r#"{"success":false,"message":"denied"}"#),
            ] {
                let (_, headers, stream) = request(&mut calls).await;
                assert!(headers.starts_with(method));
                reply(stream, body).await;
            }
        });
        assert_eq!(delay.unwrap(), Some(Duration::from_secs(13 * 3600)));
        let state = services.checkin_operation_state();
        assert_eq!(state.result, Some(Ok(Outcome::Saved)));
        let report = state.background_job.as_ref().unwrap();
        assert_eq!(report.counts().success, 1);
        assert!(matches!(
            report.items[0].balance,
            Some(BalanceRefresh::Failed(_))
        ));
        let restarted = session();
        restarted.set_checkin_at(services.checkin_now());
        let mut repeated = restarted.subscribe_notifications();
        let message = sent.try_recv().unwrap();
        assert_eq!(message.message, Message::Failed);
        let inbox = snapshot(&restarted).await.inbox.unwrap();
        let receipt = &inbox.events[0];
        assert_eq!(receipt.id, message.id);
        assert_eq!(receipt.kind, Kind::Scheduled);
        assert_eq!(receipt.at, services.checkin_now().to_utc());
        assert_eq!(receipt.items[0].result, ResultKind::Completed);
        assert!(receipt.items[0].balance_failed);
        let history = snapshot(&restarted).await.schedule.unwrap();
        assert_eq!(history.recent.len(), 1);
        assert_eq!(
            history.recent[0].result,
            ccr_checkin::record_manager::AccountDay::Completed
        );
        assert_eq!(history.recent[0].reason, Some("balance_refresh_failed"));
        assert_eq!(
            restarted.checkin_tick(key(105)).await.unwrap(),
            delay.unwrap()
        );
        assert!(repeated.try_recv().is_err() && sent.try_recv().is_err());
        assert!(calls.try_recv().is_err());
    });
    owner.shutdown();
}
