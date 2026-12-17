#![allow(clippy::unwrap_used)]

use ccr_checkin::schedule::{Policy, Schedule};

#[test]
fn schedule_is_opt_in_and_rejects_ambiguous_windows_and_limits() {
    let mut plan = Schedule::default();
    assert!(!plan.enabled);
    assert_eq!((plan.parallel, plan.per_site), (3, 1));
    let policy = &plan.policy;
    assert_eq!((policy.start, policy.end), (480, 600));
    assert!(policy.catch_up && policy.refresh_balance);
    assert_eq!(policy.retry_minutes, [5, 15]);
    assert!(plan.validate().is_ok());
    for (start, end) in [(0, 0), (480, 470), (1450, 1460)] {
        plan.policy = Policy {
            start,
            end,
            ..Default::default()
        };
        assert!(plan.validate().is_err());
    }
    plan.policy = Policy::default();
    for retries in [vec![0], vec![15, 5], vec![1, 2, 3]] {
        plan.policy.retry_minutes = retries;
        assert!(plan.validate().is_err());
    }
    plan.policy = Policy::default();
    for (parallel, per_site) in [(0, 0), (3, 0), (1, 2)] {
        plan.parallel = parallel;
        plan.per_site = per_site;
        assert!(plan.validate().is_err());
    }
}

use ccr_checkin::{
    CheckinAccount, CheckinProvider,
    schedule::{Book, Edit, Rule},
};
use ccr_db::database::{self, DbAccess, repositories::checkin_repo as repo};
use chrono::{TimeZone, Utc};

fn fixture() -> (tempfile::TempDir, DbAccess) {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("local.db");
    let pool = database::create_app_pool_at(&path, home.path()).unwrap();
    let conn = pool.get().unwrap();
    let mut site = CheckinProvider::new("site".into(), "https://site.invalid".into());
    site.id = "site".into();
    site.created_at = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
    repo::insert_provider(&conn, &site).unwrap();
    for id in ["one", "two", "three"] {
        let mut a = CheckinAccount::new(
            site.id.clone(),
            "same".into(),
            "secret-sentinel".into(),
            String::new(),
        );
        a.created_at = site.created_at;
        a.id = id.into();
        repo::insert_account(&conn, &a).unwrap();
    }
    (home, DbAccess::Pool(pool))
}

fn read(db: &DbAccess) -> Book {
    db.with_connection(|conn| {
        Book::read(
            conn,
            &repo::get_all_accounts(conn)?,
            &repo::get_all_providers(conn)?,
        )
    })
    .unwrap()
}

#[test]
fn schedule_reopens_with_stable_overrides_and_rejects_stale_batch_edits() {
    let (home, db) = fixture();
    let first = read(&db);
    let ids = ["one".to_string(), "three".into()].into();
    let batch = Edit::Accounts(ids, Rule::Off);
    first.save(&db, &batch).unwrap();
    assert!(first.save(&db, &Edit::Global(Schedule::default())).is_err());
    drop(db);

    let db = DbAccess::Pool(database::create_pool(&home.path().join("local.db"), None).unwrap());
    let reviewed = read(&db);
    assert_eq!(reviewed.rule("one"), Rule::Off);
    assert_eq!(reviewed.rule("two"), Rule::Inherit);
    assert_eq!(reviewed.rule("three"), Rule::Off);
    db.with_connection(|conn| {
        conn.execute(
            "UPDATE checkin_accounts SET created_at='2026-02-01T00:00:00Z' WHERE id='three'",
            [],
        )
    })
    .unwrap();
    assert!(
        reviewed
            .save(
                &db,
                &Edit::Accounts(["one".to_string(), "three".into()].into(), Rule::Inherit)
            )
            .is_err()
    );
    let current = read(&db);
    assert_eq!(current.rule("one"), Rule::Off);
    assert_eq!(current.rule("three"), Rule::Inherit);
    assert!(!home.path().join("crypto.key").exists());
    assert!(!format!("{current:?}").contains("secret-sentinel"));
}

use ccr_checkin::schedule::{Exclusion, Preview};

#[test]
fn a_preview_only_document_is_not_consent_to_automatic_requests() {
    use ccr_checkin::schedule::Trigger;
    let (_home, db) = fixture();
    let global = Schedule {
        enabled: true,
        ..Default::default()
    };
    let raw = serde_json::json!({"global":global,"overrides":{}}).to_string();
    db.transaction(|tx| repo::schedule::save(tx, &raw)).unwrap();
    let at = Utc.with_ymd_and_hms(2026, 4, 9, 13, 0, 0).unwrap();
    let before = preview(&db, at, None);
    assert!(!before.book.global().enabled);
    let enable = Edit::Global(global);
    assert!(
        before
            .edited(&enable)
            .unwrap()
            .permit("one", Trigger::Due)
            .is_none()
    );
    before.book.save(&db, &enable).unwrap();
    assert!(preview(&db, at, None).permit("one", Trigger::Due).is_some());
}
use chrono::{FixedOffset, NaiveTime, Timelike};

fn preview<T: TimeZone>(
    db: &DbAccess,
    now: chrono::DateTime<T>,
    reset: Option<NaiveTime>,
) -> Preview<T> {
    db.with_connection(|conn| {
        Preview::read(
            conn,
            now,
            &repo::get_all_accounts(conn)?,
            &repo::get_all_providers(conn)?,
            |_| reset,
        )
    })
    .unwrap()
}

#[test]
fn a_conflicting_client_only_schedules_three_readbacks_in_the_original_day() {
    use ccr_checkin::schedule::{DispatchHistory, Trigger};
    let (_home, db) = fixture();
    read(&db)
        .save(
            &db,
            &Edit::Global(Schedule {
                enabled: true,
                ..Default::default()
            }),
        )
        .unwrap();
    let at = Utc.with_ymd_and_hms(2026, 4, 9, 13, 0, 0).unwrap();
    let mut history = DispatchHistory::default();
    history.remember(
        preview(&db, at, None).permit("one", Trigger::Due).unwrap(),
        Some(at),
    );
    for (elapsed, next) in [
        (0, Some(5)),
        (1, Some(5)),
        (5, Some(30)),
        (30, Some(90)),
        (90, None),
        (3600, None),
    ] {
        let mut plan = preview(&db, at + chrono::Duration::seconds(elapsed), None);
        plan.apply_history(&mut history);
        assert_eq!(
            plan.recheck_at,
            next.map(|s| at + chrono::Duration::seconds(s))
        );
        assert_eq!(plan.slot("one"), Err(Exclusion::AnotherClient));
        assert!(plan.permit("one", Trigger::RunNow).is_none());
        assert!(plan.permit("one", Trigger::Due).is_none());
    }
    let mut next = preview(&db, at + chrono::Duration::days(1), None);
    next.apply_history(&mut history);
    assert!(next.permit("one", Trigger::Due).is_some());
}

#[test]
fn schedule_uses_the_same_daily_slot_across_previews_restart_and_catch_up() {
    let (home, db) = fixture();
    let morning = Utc.with_ymd_and_hms(2026, 4, 9, 7, 0, 0).unwrap();
    let off = preview(&db, morning, None);
    assert_eq!(off.slot("one"), Err(Exclusion::GlobalOff));
    let enable = Edit::Global(Schedule {
        enabled: true,
        ..Default::default()
    });
    let draft = off.edited(&enable).unwrap();
    let slot = draft.slot("one").unwrap();
    assert!((8..10).contains(&slot.hour()));
    assert_eq!(slot.date_naive(), morning.date_naive());
    off.book.save(&db, &enable).unwrap();
    drop(db);
    let db = DbAccess::Pool(database::create_pool(&home.path().join("local.db"), None).unwrap());
    let saved = preview(&db, morning + chrono::Duration::hours(6), None);
    assert_eq!(saved.slot("one"), Ok(slot));
    let tomorrow = preview(&db, morning + chrono::Duration::days(1), None);
    assert_eq!(
        tomorrow.slot("one").unwrap().date_naive(),
        morning.date_naive().succ_opt().unwrap()
    );
    let zone = FixedOffset::east_opt(5 * 3600).unwrap();
    let moved = preview(&db, morning.with_timezone(&zone), None);
    assert!((8..10).contains(&moved.slot("one").unwrap().with_timezone(&zone).hour()));
    let only = Policy {
        start: 480,
        end: 481,
        catch_up: false,
        ..Default::default()
    };
    let override_one = Edit::Accounts(["one".to_string()].into(), Rule::Custom(only));
    let changed = saved.edited(&override_one).unwrap();
    assert_eq!(
        changed.slot("one").unwrap(),
        Utc.with_ymd_and_hms(2026, 4, 10, 8, 0, 0).unwrap()
    );
    let reset = preview(
        &db,
        morning + chrono::Duration::hours(6),
        Some(NaiveTime::from_hms_opt(11, 0, 0).unwrap()),
    );
    assert_eq!(
        reset.slot("one").unwrap().date_naive(),
        morning.date_naive().succ_opt().unwrap()
    );
    assert_eq!(
        saved
            .edited(&Edit::Accounts(["one".to_string()].into(), Rule::Off))
            .unwrap()
            .slot("one"),
        Err(Exclusion::AccountOff)
    );
    assert!(saved.slot("two").is_ok());
}

use ccr_checkin::{CheckinRecord, record_manager::AccountDay};

#[test]
fn schedule_excludes_blocked_or_complete_accounts_and_only_retries_explicit_temporary_errors() {
    let (_home, db) = fixture();
    let now = Utc.with_ymd_and_hms(2026, 4, 9, 12, 0, 0).unwrap();
    read(&db)
        .save(
            &db,
            &Edit::Global(Schedule {
                enabled: true,
                ..Default::default()
            }),
        )
        .unwrap();
    let failed =
        |id: &str, code: &str| CheckinRecord::failed(id.into(), String::new(), Some(code.into()));
    let record = |mut r: CheckinRecord, ago: i64| {
        r.checked_in_at = now - chrono::Duration::minutes(ago);
        db.with_connection(|conn| repo::insert_record(conn, &r))
            .unwrap();
    };
    record(CheckinRecord::already_checked_in("one".into(), None), 2);
    record(failed("one", "temporary"), 1);
    record(failed("two", "result_unknown"), 2);
    record(failed("two", "temporary"), 1);
    record(failed("three", "temporary"), 1);
    let p = preview(&db, now, None);
    let excluded = |status| Err(Exclusion::Status(status));
    assert_eq!(p.slot("one"), excluded(AccountDay::Completed));
    assert_eq!(p.slot("two"), excluded(AccountDay::PendingConfirmation));
    assert_eq!(p.slot("three"), Ok(now + chrono::Duration::minutes(4)));
    record(failed("three", "temporary"), 0);
    assert_eq!(
        preview(&db, now, None).slot("three"),
        Ok(now + chrono::Duration::minutes(15))
    );
    record(failed("three", "temporary"), 0);
    assert!(preview(&db, now, None).slot("three").is_err());
    let reset = preview(&db, now, Some(now.time()));
    assert!(reset.slot("one").is_ok());
    let tomorrow = now + chrono::Duration::days(1);
    for (id, code) in [
        ("one", "cookie_expired"),
        ("two", "cf_blocked"),
        ("three", "api_error"),
    ] {
        record(failed(id, code), -1440);
    }
    let p = preview(&db, tomorrow, None);
    assert_eq!(p.slot("one"), excluded(AccountDay::Credentials));
    assert_eq!(p.slot("two"), excluded(AccountDay::Verification));
    assert_eq!(p.slot("three"), excluded(AccountDay::Failed));
    db.with_connection(|conn| conn.execute_batch("UPDATE checkin_accounts SET enabled=0 WHERE id='one'; UPDATE checkin_providers SET checkin_path=''")).unwrap();
    let p = preview(&db, tomorrow, None);
    assert_eq!(p.slot("one"), excluded(AccountDay::Disabled));
    assert_eq!(p.slot("two"), excluded(AccountDay::Unsupported));
}

#[test]
fn overdue_retry_respects_catch_up_without_a_second_draw_today() {
    let (_home, db) = fixture();
    let at = Utc.with_ymd_and_hms(2026, 4, 9, 8, 0, 0).unwrap();
    let mut failed = CheckinRecord::failed("one".into(), String::new(), Some("temporary".into()));
    failed.checked_in_at = at;
    db.with_connection(|conn| repo::insert_record(conn, &failed))
        .unwrap();
    let plan = |when, catch_up| {
        preview(&db, when, None)
            .edited(&Edit::Global(Schedule {
                enabled: true,
                policy: Policy {
                    start: 570,
                    end: 571,
                    catch_up,
                    ..Default::default()
                },
                ..Default::default()
            }))
            .unwrap()
    };
    let retry = at + chrono::Duration::minutes(5);
    let late = at + chrono::Duration::hours(1);
    assert_eq!(plan(retry, false).slot("one"), Ok(retry));
    assert_eq!(plan(late, true).slot("one"), Ok(retry));
    assert_eq!(
        plan(late, false).slot("one"),
        Ok(Utc.with_ymd_and_hms(2026, 4, 10, 9, 30, 0).unwrap())
    );
}

#[test]
fn reenabled_accounts_recover_their_plan_and_keep_prior_attempt_evidence() {
    let (_home, db) = fixture();
    let now = Utc.with_ymd_and_hms(2026, 4, 9, 7, 0, 0).unwrap();
    read(&db)
        .save(
            &db,
            &Edit::Global(Schedule {
                enabled: true,
                ..Default::default()
            }),
        )
        .unwrap();
    let original = preview(&db, now, None).slot("one").unwrap();
    let record = |mut r: CheckinRecord, ago: i64| {
        r.checked_in_at = now - chrono::Duration::minutes(ago);
        db.with_connection(|conn| repo::insert_record(conn, &r))
            .unwrap();
    };
    for (id, code, ago) in [
        ("two", "temporary", 10),
        ("two", "temporary", 2),
        ("three", "result_unknown", 3),
    ] {
        record(
            CheckinRecord::failed(id.into(), String::new(), Some(code.into())),
            ago,
        );
    }
    let toggle = |enabled| {
        db.with_connection(|conn| {
            conn.execute(
                "UPDATE checkin_accounts SET enabled=?1 WHERE id='one'",
                [enabled],
            )
        })
        .unwrap()
    };
    toggle(false);
    for (id, code) in [
        ("one", "account_disabled"),
        ("two", "provider_disabled"),
        ("three", "provider_unsupported"),
    ] {
        record(CheckinRecord::skipped(id.into(), None, code.into()), 1);
    }
    assert_eq!(
        preview(&db, now, None).slot("one"),
        Err(Exclusion::Status(AccountDay::Disabled))
    );
    toggle(true);
    let updated = preview(&db, now, None);
    assert_eq!(updated.slot("one"), Ok(original));
    assert_eq!(updated.slot("two"), Ok(now + chrono::Duration::minutes(13)));
    assert_eq!(
        updated.slot("three"),
        Err(Exclusion::Status(AccountDay::PendingConfirmation))
    );
    record(
        CheckinRecord::skipped("one".into(), None, "other".into()),
        0,
    );
    assert_eq!(
        preview(&db, now, None).slot("one"),
        Err(Exclusion::Status(AccountDay::Skipped))
    );
}
