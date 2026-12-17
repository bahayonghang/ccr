use super::*;
use crate::runtime::checkin::history::{AttemptStatus, RecordProvider, RecordQuery, RecordTarget};

#[test]
fn calendar_accepts_only_the_first_verified_reward_per_local_day() {
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute_batch(
        "INSERT INTO checkin_records(id,account_id,status,reward,checked_in_at) VALUES
        ('a','measured','success','+$8.00（余额差推断）','2025-05-01T15:01:00Z'),
        ('b','measured','success','0 USD','2025-05-01T23:02:00+08:00'),
        ('c','measured','success','5 EUR','2025-05-01 15:03:00'),
        ('d','measured','already_checked_in','8 USD','2025-05-01T15:04:00Z'),
        ('e','measured','already_checked_in','2 USD','2025-05-02T15:04:00Z'),
        ('f','measured','success','+$8.00（余额差推断）','2025-05-03T15:04:00Z');",
    )
    .unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let date = at("2025-05-01T15:02:00Z")
        .with_timezone(&chrono::Local)
        .date_naive();
    let target = RecordTarget::read(&db, "measured").unwrap().unwrap();
    let history = services(&owner, root.path())
        .checkin_account_history(&target, date, 0)
        .unwrap()
        .unwrap();
    let rewards: Vec<_> = history
        .days
        .iter()
        .filter(|d| d.checked)
        .map(|d| d.attempts.reward.clone())
        .collect();
    assert_eq!(rewards, [Some(("USD".into(), 0.)), None, None]);
    owner.shutdown();
}

#[test]
fn calendar_balance_stops_at_the_captured_instant_and_uses_local_days() {
    use crate::runtime::checkin::history::DayBalance;
    use chrono::{Local, TimeZone};
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let through = Local
        .with_ymd_and_hms(2025, 5, 2, 12, 0, 0)
        .single()
        .unwrap();
    for (stamp, unit, amount) in [
        (
            Local
                .with_ymd_and_hms(2025, 4, 30, 23, 59, 59)
                .single()
                .unwrap(),
            "USD",
            9.,
        ),
        (through - chrono::Duration::hours(1), "CNY", 0.),
        (through + chrono::Duration::hours(1), "EUR", 4.),
    ] {
        let mut sample = BalanceSnapshot::new("unmeasured".into(), amount, 0., amount, unit.into());
        sample.recorded_at = stamp.to_utc();
        checkin_repo::insert_balance(&db, &sample).unwrap();
    }
    let target = RecordTarget::read(&db, "unmeasured").unwrap().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let read = services(&owner, root.path());
    let history = read
        .checkin_account_history_at(&target, through.date_naive(), 0, through)
        .unwrap()
        .unwrap();
    assert!(
        matches!(&history.days[1].balance, DayBalance::Measured(n) if n.remaining == 0. && n.unit == "CNY")
    );
    assert!(
        matches!(&history.days[0].balance, DayBalance::CarriedForward(n) if n.source.to_string() == "2025-04-30")
    );
    assert_eq!(history.samples.len(), 1);
    assert!(matches!(history.days[2].balance, DayBalance::Missing));
    owner.shutdown();
}

#[test]
fn sqlite_utc_dates_preserve_the_ledger_target_order_and_local_day() {
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute_batch(
        "UPDATE checkin_providers SET created_at='2023-12-01 00:00:00';
         UPDATE checkin_accounts SET created_at='2024-01-01 00:00:00.125' WHERE id='measured';
         INSERT INTO checkin_records(id,account_id,status,checked_in_at) VALUES
           ('legacy','measured','success','2025-01-02 00:01:00'),
           ('offset','measured','success','2025-01-02T08:00:59+08:00');",
    )
    .unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let day = at("2025-01-02T00:01:00Z")
        .with_timezone(&chrono::Local)
        .date_naive();
    let page = services(&owner, root.path())
        .checkin_records(&RecordQuery {
            from: Some(day),
            through: Some(day),
            provider: Some(RecordProvider::read(&db, "provider-1").unwrap().unwrap()),
            ..Default::default()
        })
        .unwrap()
        .unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.rows[0].id, "legacy");
    let target = page.rows[0].target.as_ref().unwrap();
    assert_eq!(target.created, at("2024-01-01T00:00:00.125Z"));
    assert_eq!(target.provider_created, at("2023-12-01T00:00:00Z"));
    let history = services(&owner, root.path())
        .checkin_account_history(target, day, 0)
        .unwrap()
        .unwrap();
    assert!(history.days.iter().any(|d| d.date == day && d.checked));
    owner.shutdown();
}

#[test]
fn account_filter_accepts_renames_but_rejects_replaced_providers() {
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let services = services(&owner, root.path());
    let q = RecordQuery {
        account: Some(RecordTarget::read(&db, "measured").unwrap().unwrap()),
        ..Default::default()
    };
    db.execute_batch(
        "UPDATE checkin_accounts SET name='Renamed';
        UPDATE checkin_providers SET name='Renamed site';
        INSERT INTO checkin_records(id,account_id,status,checked_in_at)
        VALUES('new','measured','success','2025-04-03T06:00:00Z')",
    )
    .unwrap();
    let page = services.checkin_records(&q).unwrap().unwrap();
    assert!(!page.filter_changed);
    assert_eq!(page.rows[0].account.as_deref(), Some("Renamed"));
    assert_eq!(page.rows[0].provider.as_deref(), Some("Renamed site"));
    db.execute_batch("UPDATE checkin_providers SET created_at='2025-01-01 00:00:00'")
        .unwrap();
    let stale = services.checkin_records(&q).unwrap().unwrap();
    assert!(stale.filter_changed && stale.rows.is_empty() && stale.total == 0);
    owner.shutdown();
}

#[test]
fn a_recreated_site_cannot_claim_an_older_attempt_or_offer_repair() {
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute_batch(
        "UPDATE checkin_providers SET created_at='2025-06-01T00:00:00Z', name='Replacement';
         INSERT INTO checkin_records(id,account_id,status,error_code,checked_in_at) VALUES
          ('old','measured','failed','cookie_expired','2025-04-03T06:00:00Z'),
          ('new','measured','success',NULL,'2025-06-02T06:00:00Z');",
    )
    .unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let services = services(&owner, root.path());
    let mut query = RecordQuery::default();
    let page = services.checkin_records(&query).unwrap().unwrap();
    assert_eq!(page.total, 2);
    let old = &page.rows[1];
    assert!(old.provider.is_none() && old.target.is_none() && !old.needs_credentials());
    query.provider = Some(RecordProvider::read(&db, "provider-1").unwrap().unwrap());
    let page = services.checkin_records(&query).unwrap().unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.rows[0].id, "new");
    owner.shutdown();
}

#[test]
fn multiline_provider_json_never_exposes_session_values_or_search_hits() {
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let response = r#"{"reason":"needs verification","nested":[{"session":
        "fixture-session-needle","cf_clearance": {"value":"fixture-clearance-needle"}}]}"#;
    for (id, message) in [
        ("json", response.to_string()),
        ("http", format!("HTTP 403 Denied: {response} Check again")),
        (
            "nested",
            "verification: [ { \"cf_clearance\" :\r\n [ {\"value\":\"nested-needle\"} ] } ]"
                .to_owned(),
        ),
    ] {
        db.execute(
            "INSERT INTO checkin_records(id,account_id,status,message,error_code,reward,checked_in_at)
             VALUES(?1,'measured','success',?2,?2,?2,'2025-04-03T06:00:00Z')",
            (id, message),
        ).unwrap();
    }
    let owner = RuntimeOwner::new().unwrap();
    let services = services(&owner, root.path());
    let mut query = RecordQuery {
        keyword: "verification".into(),
        ..Default::default()
    };
    let page = services.checkin_records(&query).unwrap().unwrap();
    assert_eq!(page.total, 3);
    assert!(format!("{page:?}").contains("HTTP 403"));
    assert!(!format!("{page:?}").contains("-needle"));
    query.keyword = "-needle".into();
    assert_eq!(services.checkin_records(&query).unwrap().unwrap().total, 0);
    owner.shutdown();
}

#[test]
fn only_explicit_success_rewards_are_presented_as_earned() {
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute_batch(
        "INSERT INTO checkin_records(id,account_id,status,reward,checked_in_at) VALUES
        ('a','measured','already_checked_in','1 USD','2025-05-01T00:00:00Z'),
        ('b','measured','success','+$8.00（余额差推断）','2025-05-01T00:00:00Z'),
        ('c','measured','success','0 USD','2025-05-01T00:00:00Z');",
    )
    .unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let page = services(&owner, root.path())
        .checkin_records(&RecordQuery::default())
        .unwrap()
        .unwrap();
    assert_eq!(page.total, 3);
    let rewards: Vec<_> = page
        .rows
        .iter()
        .map(|r| (r.id.as_str(), r.reward.as_deref()))
        .collect();
    assert_eq!(rewards, [("c", Some("0 USD")), ("b", None), ("a", None)]);
    let original: String = db
        .query_row("SELECT reward FROM checkin_records WHERE id='b'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(original, "+$8.00（余额差推断）");
    owner.shutdown();
}

#[test]
fn records_filter_unknown_attempts_without_searching_secrets() {
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute_batch(
        "INSERT INTO checkin_records (id, account_id, status, message, error_code, reward, checked_in_at) VALUES
        ('a','measured','indeterminate','recheck session=hidden-message','session=hidden-code','session=hidden-reward','2025-04-03T16:00:00Z'),
        ('b','measured','failed','recheck','result_unknown',NULL,'2025-04-03T16:00:00Z'),
        ('c','measured','failed','expired','cookie_expired',NULL,'2025-04-03T16:00:00Z');",
    ).unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let service = services(&owner, root.path());
    let mut q = RecordQuery {
        status: Some(AttemptStatus::Unconfirmed),
        ..Default::default()
    };
    let page = service.checkin_records(&q).unwrap().unwrap();
    assert_eq!(page.total, 2);
    assert!(page.rows.iter().all(|row| !row.needs_credentials()));
    assert!(!format!("{page:?}").contains("hidden-"));
    q.status = Some(AttemptStatus::Failed);
    assert_eq!(service.checkin_records(&q).unwrap().unwrap().total, 1);
    q.status = None;
    for (keyword, count) in [("hidden-message", 0), ("%", 0), ("RECHECK", 2)] {
        q.keyword = keyword.into();
        assert_eq!(service.checkin_records(&q).unwrap().unwrap().total, count);
    }
    owner.shutdown();
}

#[test]
fn today_does_not_count_an_uncertain_submission_as_a_failure() {
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute(
        "INSERT INTO checkin_records(id,account_id,status,message,error_code,checked_in_at)
        VALUES('unknown','measured','failed','Check first','result_unknown',?1)",
        [chrono::Utc::now().to_rfc3339()],
    )
    .unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let page = services(&owner, root.path())
        .checkin_records(&RecordQuery::default())
        .unwrap()
        .unwrap();
    assert_eq!((page.enabled, page.checked, page.failed), (2, 0, 0));
    assert_eq!(page.unknown, 1);
    owner.shutdown();
}

#[test]
fn read_history_without_storage_never_creates_it() {
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let service = services(&owner, root.path());
    assert!(
        service
            .checkin_records(&RecordQuery::default())
            .unwrap()
            .is_none()
    );
    assert!(std::fs::read_dir(root.path()).unwrap().next().is_none());
    std::fs::write(root.path().join("checkin.db"), b"unreadable fixture").unwrap();
    assert!(service.checkin_records(&RecordQuery::default()).is_err());
    owner.shutdown();
}

#[test]
fn account_history_preserves_evidence_across_units_and_gaps() {
    use crate::runtime::checkin::history::DayBalance;
    use ccr_db::models::checkin::CheckinRecord;
    use chrono::{Datelike, NaiveDate};
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let conn = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    for (day, unit, value) in [
        (2, " USD ", 0.),
        (5, "EUR", 3.),
        (7, "EUR", f64::INFINITY),
        (9, "", 20.),
        (11, "USD", 4.),
    ] {
        let mut row = BalanceSnapshot::new("unmeasured".into(), value, 0., value, unit.into());
        row.recorded_at = at(&format!("2024-04-{day:02}T12:00:00Z"));
        checkin_repo::insert_balance(&conn, &row).unwrap();
    }
    let mut r = CheckinRecord::success("unmeasured".into(), None, None);
    r.checked_in_at = at("2024-04-01T18:00:00Z");
    checkin_repo::insert_record(&conn, &r).unwrap();
    let mut repeat = CheckinRecord::already_checked_in("unmeasured".into(), None);
    repeat.checked_in_at = r.checked_in_at + chrono::Duration::seconds(1);
    repeat.reward = Some("42 USD".into());
    checkin_repo::insert_record(&conn, &repeat).unwrap();
    // These newer records and snapshots used to hide history beyond manager caps.
    for index in 0..1100 {
        let mut later = BalanceSnapshot::new("unmeasured".into(), 99., 0., 99., "CNY".into());
        later.recorded_at = at("2024-06-01T12:00:00Z") + chrono::Duration::seconds(index);
        checkin_repo::insert_balance(&conn, &later).unwrap();
        let mut rec = CheckinRecord::success("unmeasured".into(), None, None);
        rec.checked_in_at = later.recorded_at;
        checkin_repo::insert_record(&conn, &rec).unwrap();
    }
    let owner = RuntimeOwner::new().unwrap();
    let s = services(&owner, root.path());
    let april = NaiveDate::from_ymd_opt(2024, 4, 1).unwrap();
    let target = RecordTarget::read(&conn, "unmeasured").unwrap().unwrap();
    let history = s
        .checkin_account_history(&target, april, 30)
        .unwrap()
        .unwrap();
    assert_eq!(history.days.len(), 30);
    assert!(history.days[0].checked);
    assert!(history.days[0].attempts.reward.is_none());
    assert!(matches!(history.days[0].balance, DayBalance::Missing));
    assert!(
        matches!(&history.days[1].balance, DayBalance::Measured(n) if n.unit=="USD" && n.remaining==0.)
    );
    assert!(
        matches!(&history.days[3].balance, DayBalance::CarriedForward(n) if n.unit=="USD" && n.source.day()==2)
    );
    assert!(
        matches!(&history.days[4].balance, DayBalance::Measured(n) if n.unit=="EUR" && n.remaining==3.)
    );
    assert!(matches!(
        history.days[6].balance,
        DayBalance::Unusable { .. }
    ));
    assert!(matches!(history.days[7].balance, DayBalance::Missing));
    assert!(matches!(
        history.days[8].balance,
        DayBalance::Unusable { .. }
    ));
    assert!(matches!(history.days[9].balance, DayBalance::Missing));
    let may = NaiveDate::from_ymd_opt(2024, 5, 1).unwrap();
    let next = s.checkin_account_history(&target, may, 7).unwrap().unwrap();
    assert!(
        matches!(&next.days[0].balance, DayBalance::CarriedForward(n) if n.unit=="USD" && n.source==april+chrono::Duration::days(10))
    );
    assert!(!root.path().join("checkin-crypto").exists());
    owner.shutdown();
}

#[test]
fn filtered_records_retain_saved_fields_and_enabled_today_counts() {
    use ccr_db::models::checkin::CheckinRecord;
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute(
        "UPDATE checkin_accounts SET enabled=0 WHERE id='unmeasured'",
        [],
    )
    .unwrap();
    let failure = CheckinRecord::failed(
        "measured".into(),
        "access refused session=legacy-session-value token=controlled-private-token-value".into(),
        Some("cookie_expired".into()),
    );
    checkin_repo::insert_record(&db, &failure).unwrap();
    let success = CheckinRecord::success(
        "measured".into(),
        Some("credited".into()),
        Some("bonus-voucher".into()),
    )
    .with_balance(None, Some(0.));
    checkin_repo::insert_record(&db, &success).unwrap();
    checkin_repo::insert_record(
        &db,
        &CheckinRecord::failed("unmeasured".into(), "refused".into(), None),
    )
    .unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let s = services(&owner, root.path());
    let mut q = RecordQuery {
        account: Some(RecordTarget::read(&db, "measured").unwrap().unwrap()),
        provider: Some(RecordProvider::read(&db, "provider-1").unwrap().unwrap()),
        status: Some(AttemptStatus::Success),
        keyword: "fixture provider".into(),
        page: 7,
        ..Default::default()
    };
    let page = s.checkin_records(&q).unwrap().unwrap();
    assert_eq!(
        (
            page.total,
            page.page,
            page.enabled,
            page.checked,
            page.failed
        ),
        (1, 1, 1, 1, 0)
    );
    let row = &page.rows[0];
    assert_eq!(row.account.as_deref(), Some("Desk account"));
    assert_eq!(row.provider.as_deref(), Some("Fixture provider"));
    assert_eq!(row.reward.as_deref(), Some("bonus-voucher"));
    assert_eq!(row.before, None);
    assert_eq!(row.after.as_deref(), Some("0"));
    for keyword in ["bonus-voucher", "cookie_expired"] {
        q.keyword = keyword.into();
        q.status = None;
        assert_eq!(s.checkin_records(&q).unwrap().unwrap().total, 0);
    }
    q.keyword = "refused".into();
    q.status = Some(AttemptStatus::Failed);
    let failed = s.checkin_records(&q).unwrap().unwrap();
    assert!(failed.rows[0].needs_credentials());
    let message = failed.rows[0].reason.as_deref().unwrap();
    assert!(message.contains("access refused"));
    assert!(!message.contains("controlled-private-token-value"));
    assert!(!message.contains("legacy-session-value"));
    assert!(!root.path().join("checkin-crypto").exists());
    owner.shutdown();
}
