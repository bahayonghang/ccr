#![allow(clippy::unwrap_used)]
use ccr_checkin::{
    CheckinAccount, CheckinProvider,
    account_manager::AccountIdentity,
    notifications::{Event, Inbox, Item, Kind, Message, ResultKind, Settings, new_receipt},
};
use ccr_db::database::{self, DbAccess, repositories::checkin_repo as repo};
use chrono::Utc;

#[test]
fn daily_notifications_preserve_verified_quota_origins_and_reject_unsafe_units() {
    use ccr_checkin::{CheckinRecord, notifications::Summary};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fixture.db");
    let db = DbAccess::Pool(database::create_app_pool_at(&path, dir.path()).unwrap());
    let prefs = Settings {
        system: true,
        daily: true,
        ..Default::default()
    };
    Settings::default().save(&db, prefs).unwrap();
    let day = "2099-05-01T14:00:00Z"
        .parse::<chrono::DateTime<Utc>>()
        .unwrap();
    let first = "quota · https://example.invalid";
    let second = "quota · https://other.invalid";
    db.with_connection(|conn| {
        let a = CheckinProvider::new("A".into(), "https://example.invalid".into());
        let b = CheckinProvider::new("B".into(), "https://other.invalid/".into());
        repo::insert_provider(conn, &a)?;
        repo::insert_provider(conn, &b)?;
        for (site, amount, unit) in [
            (&a, 4, first),
            (&b, 7, second),
            (&a, 9, second),
            (&b, 3, "USD"),
        ] {
            let account = CheckinAccount::new(
                site.id.clone(),
                format!("test-{amount}"),
                "!new-api-pat-v1:fixture".into(),
                String::new(),
            );
            repo::insert_account(conn, &account)?;
            let mut record =
                CheckinRecord::success(account.id, None, Some(format!("{amount} {unit}")));
            record.checked_in_at = day;
            repo::insert_record(conn, &record)?;
        }
        Ok(())
    })
    .unwrap();
    let requested = Summary::close(&db, day + chrono::Days::new(1))
        .unwrap()
        .unwrap();
    assert_eq!(requested.message, Message::Daily);
    assert!(!format!("{requested:?}").contains(".invalid"));
    let reopen = DbAccess::Pool(database::create_pool(&path, None).unwrap());
    let inbox = reopen.with_connection(Inbox::read).unwrap();
    assert_eq!(inbox.settings, prefs);
    assert_eq!(inbox.events.len(), 1);
    let event = &inbox.events[0];
    assert!(!inbox.damaged);
    assert_eq!(event.id, requested.id);
    assert_eq!(
        event.summary.as_ref().unwrap().rewards,
        [(first.into(), 4.), (second.into(), 7.), ("USD".into(), 3.)].into()
    );
    let mut forged = event.clone();
    let summary = forged.summary.as_mut().unwrap();
    summary.date = summary.date.pred_opt().unwrap();
    forged.id = format!("day/{}", summary.date);
    summary.rewards.insert(
        "quota · https://example.invalid/?token=private-marker".into(),
        8.,
    );
    reopen
        .with_connection(|conn| {
            conn.execute(
                "INSERT INTO checkin_inbox(id,body) VALUES (?1,?2)",
                (&forged.id, serde_json::to_string(&forged).unwrap()),
            )
        })
        .unwrap();
    let safe = reopen.with_connection(Inbox::read).unwrap();
    assert!(safe.damaged);
    assert_eq!(safe.events, inbox.events);
    assert_eq!(safe.settings, prefs);
    assert!(!format!("{safe:?}").contains("private-marker"));
}

#[test]
fn notifications_quarantine_bad_rows_and_leave_system_opt_out_available() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fixture.db");
    let db = DbAccess::Pool(database::create_app_pool_at(&path, dir.path()).unwrap());
    let prefs = Settings {
        system: true,
        exceptions: true,
        ..Default::default()
    };
    Settings::default().save(&db, prefs).unwrap();
    let valid = Event {
        id: new_receipt(),
        at: Utc::now(),
        kind: Kind::ManualBalance,
        summary: None,
        items: vec![],
    };
    valid.clone().record(&db).unwrap();
    db.with_connection(|conn|conn.execute(
        "INSERT INTO checkin_inbox(id,body) VALUES (?1,'bad-private-marker'),(?2,X'FFFFFF'),(?3,?4)",
        (new_receipt(),new_receipt(),new_receipt(),serde_json::to_string(&valid).unwrap()),
    )).unwrap();
    let inbox = db.with_connection(Inbox::read).unwrap();
    assert!(inbox.damaged);
    assert_eq!(inbox.settings, prefs);
    assert_eq!(inbox.events, vec![valid]);
    assert!(!format!("{inbox:?}").contains("bad-private-marker"));
    inbox.settings.save(&db, Settings::default()).unwrap();
    assert!(!db.with_connection(Inbox::read).unwrap().settings.system);
}

#[test]
fn notifications_ignore_balance_samples_without_checkin_attempts() {
    use ccr_checkin::{BalanceSnapshot, notifications::Summary};
    let dir = tempfile::tempdir().unwrap();
    let db = DbAccess::Pool(
        database::create_app_pool_at(&dir.path().join("fixture.db"), dir.path()).unwrap(),
    );
    let provider = CheckinProvider::new("Fixture".into(), "https://test.invalid".into());
    let mut account = CheckinAccount::new(
        provider.id.clone(),
        "Fixture".into(),
        "fixture".into(),
        String::new(),
    );
    account.enabled = false;
    let sample = BalanceSnapshot::new(account.id.clone(), 10., 5., 5., "USD".into());
    db.with_connection(|conn| {
        repo::insert_provider(conn, &provider)?;
        repo::insert_account(conn, &account)?;
        repo::insert_balance(conn, &sample)
    })
    .unwrap();
    Settings::default()
        .save(
            &db,
            Settings {
                system: true,
                daily: true,
                ..Default::default()
            },
        )
        .unwrap();
    let tomorrow = sample.recorded_at + chrono::Days::new(1);
    assert!(Summary::close(&db, tomorrow).unwrap().is_none());
    assert!(db.with_connection(Inbox::read).unwrap().events.is_empty());
}

#[test]
fn notifications_off_and_failures_only_are_checked_once_per_durable_event() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fixture.db");
    let db = DbAccess::Pool(database::create_app_pool_at(&path, dir.path()).unwrap());
    let provider = CheckinProvider::new("Fixture".into(), "https://test.invalid".into());
    let account = CheckinAccount::new(
        provider.id.clone(),
        "secret-account".into(),
        "cookie-marker".into(),
        String::new(),
    );
    db.with_connection(|conn| {
        repo::insert_provider(conn, &provider)?;
        repo::insert_account(conn, &account)
    })
    .unwrap();
    let identity = AccountIdentity::capture(&account, Some(&provider));
    let receipt = |result, balance_failed| Event {
        id: new_receipt(),
        at: Utc::now(),
        kind: Kind::Scheduled,
        summary: None,
        items: vec![Item::new(&identity, result, balance_failed)],
    };
    let off = receipt(ResultKind::Failed, false);
    assert!(off.clone().record(&db).unwrap().is_none());
    let prefs = Settings {
        system: true,
        exceptions: true,
        failures_only: true,
        daily: true,
    };
    Settings::default().save(&db, prefs).unwrap();
    assert!(off.record(&db).unwrap().is_none());
    for result in [
        ResultKind::Skipped,
        ResultKind::Completed,
        ResultKind::Already,
        ResultKind::Unconfirmed,
    ] {
        assert!(receipt(result, false).record(&db).unwrap().is_none());
    }
    let failed = receipt(ResultKind::Failed, false);
    let failed_refresh = receipt(ResultKind::Completed, true);
    for event in [failed, failed_refresh] {
        let copy = event.clone();
        let restart = DbAccess::Pool(database::create_pool(&path, None).unwrap());
        let responses = std::thread::scope(|scope| {
            let other = scope.spawn(|| copy.record(&restart).unwrap());
            [event.clone().record(&db).unwrap(), other.join().unwrap()]
        });
        let requests = responses.iter().flatten().collect::<Vec<_>>();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].message, Message::Failed);
        assert_eq!(requests[0].id, event.id);
        assert!(event.record(&restart).unwrap().is_none());
    }
    prefs
        .save(
            &db,
            Settings {
                failures_only: false,
                ..prefs
            },
        )
        .unwrap();
    assert_eq!(
        receipt(ResultKind::Unconfirmed, false)
            .record(&db)
            .unwrap()
            .unwrap()
            .message,
        Message::Unconfirmed
    );
    let inbox = db.with_connection(Inbox::read).unwrap();
    assert_eq!(inbox.events.len(), 8);
    let log = format!("{inbox:?}");
    assert!(!log.contains("secret-account") && !log.contains("cookie-marker"));
}
