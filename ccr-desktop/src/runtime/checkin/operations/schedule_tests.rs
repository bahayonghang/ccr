use super::*;
use ccr_checkin::schedule::{Edit, Policy, Schedule};
use chrono::{Local, TimeZone};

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
fn a_rejected_attempt_write_does_not_replay_or_delay_another_due_account() {
    use ccr_checkin::schedule::Rule;
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let network = tokio::runtime::Runtime::new().unwrap();
    let mut services =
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
        services.checkin_at = Some(day());
        let (next, ()) = tokio::join!(services.checkin_tick(key(706)), async {
            let (_, headers, probe) = request(&mut calls).await;
            assert!(headers.starts_with("GET"));
            reply(probe, r#"{"success":true}"#).await;
        });
        assert_eq!(next.unwrap(), Some(Duration::from_secs(60)));
        db.execute_batch("DROP TRIGGER reject_attempt").unwrap();
        assert_eq!(
            services.checkin_tick(key(707)).await.unwrap(),
            next.unwrap()
        );
        assert!(calls.try_recv().is_err());
        services.checkin_at = Some(day() + chrono::Duration::minutes(1));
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
        assert!(calls.try_recv().is_err());
    });
    owner.shutdown();
}

#[test]
fn scheduled_shutdown_preserves_ambiguity_without_verification_or_further_dispatch() {
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let network = tokio::runtime::Runtime::new().unwrap();
    let mut services =
        Services::new(owner.handle(), source(root.path())).with_checkin_loopback_fixture();
    let mut calls = queued_sites(&services, &network, 1, 2);
    schedule(&services, eight());
    services.checkin_at = Some(day());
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
    let mut services =
        Services::new(owner.handle(), source(root.path())).with_checkin_loopback_fixture();
    let mut calls = queued_sites(&services, &network, 2, 3);
    let mut settings = eight();
    settings.parallel = 4;
    settings.per_site = 2;
    settings.policy.refresh_balance = false;
    schedule(&services, settings);
    services.checkin_at = Some(day());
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
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let network = tokio::runtime::Runtime::new().unwrap();
    let session =
        || Services::new(owner.handle(), source(root.path())).with_checkin_loopback_fixture();
    let mut services = session();
    let mut calls = queued_sites(&services, &network, 1, 1);
    services.checkin_at = Some(day());
    assert_eq!(
        network.block_on(services.checkin_tick(key(102))).unwrap(),
        None
    );
    schedule(&services, eight());
    services.checkin_at = Some(day() - chrono::Duration::minutes(2));
    assert_eq!(
        network.block_on(services.checkin_tick(key(103))).unwrap(),
        Some(Duration::from_secs(120))
    );
    assert!(calls.try_recv().is_err());
    services.checkin_at = Some(day() + chrono::Duration::hours(3));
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
        let mut restarted = session();
        restarted.checkin_at = services.checkin_at;
        assert_eq!(
            restarted.checkin_tick(key(105)).await.unwrap(),
            delay.unwrap()
        );
        assert!(calls.try_recv().is_err());
    });
    owner.shutdown();
}
