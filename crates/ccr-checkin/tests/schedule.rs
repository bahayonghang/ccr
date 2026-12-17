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
