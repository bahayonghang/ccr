#![allow(clippy::unwrap_used)]
use ccr_checkin::{
    CheckinAccount, CheckinProvider, CheckinRecord,
    overview::{Filter, Outcome, Overview},
};
use ccr_db::database::{repositories::checkin_repo as repo, schema::CREATE_TABLES_SQL};
use chrono::{DateTime, Duration, Utc};
use rusqlite::Connection;

fn fixture() -> (Connection, Vec<CheckinAccount>, Vec<CheckinProvider>) {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(CREATE_TABLES_SQL).unwrap();
    let mut provider = CheckinProvider::new("Example".into(), "https://example.invalid".into());
    provider.id = "p".into();
    provider.created_at = "2024-01-01T00:00:00Z".parse().unwrap();
    repo::insert_provider(&conn, &provider).unwrap();
    let accounts = ["a", "b", "c", "d"]
        .into_iter()
        .map(|id| {
            let mut a =
                CheckinAccount::new("p".into(), "Duplicate".into(), String::new(), String::new());
            a.id = id.into();
            a.created_at = provider.created_at;
            a.enabled = id != "d";
            repo::insert_account(&conn, &a).unwrap();
            a
        })
        .collect();
    (conn, accounts, vec![provider])
}

#[test]
fn temporary_preflight_failure_stays_distinct_in_attention_and_recent_attempts() {
    use ccr_checkin::record_manager::AccountDay;
    let (db, accounts, providers) = fixture();
    let now = DateTime::parse_from_rfc3339("2026-05-01T00:20:00+08:00").unwrap();
    db.execute_batch(
        "INSERT INTO checkin_records(id,account_id,status,error_code,checked_in_at) VALUES
        ('a1','a','failed','temporary','2026-04-30 16:03:00'),
        ('b1','b','failed','api_error','2026-04-30 16:02:00');",
    )
    .unwrap();
    let overview = Overview::read(&db, now, &accounts, &providers).unwrap();
    assert_eq!(overview.account_day("a"), AccountDay::Temporary);
    assert_eq!(overview.account_day("b"), AccountDay::Failed);
    let report = overview.report(&Filter::default());
    assert_eq!(report.failed, 2);
    assert_eq!(report.attention[0], ("a".into(), Outcome::Temporary));
    assert_eq!(report.attention[1], ("b".into(), Outcome::Failed));
    assert_eq!(report.recent[0].outcome, report.attention[0].1);
    assert_eq!(report.recent[1].outcome, Outcome::Failed);
}

#[test]
fn overview_matches_current_day_when_a_later_skip_follows_an_unknown_result() {
    use ccr_checkin::record_manager::{AccountDay, account_day_statuses};
    let (db, accounts, providers) = fixture();
    let now = DateTime::parse_from_rfc3339("2026-05-01T00:20:00+08:00").unwrap();
    db.execute_batch(
        "INSERT INTO checkin_records(id,account_id,status,error_code,checked_in_at) VALUES
        ('prev','a','success',NULL,'2026-04-30 15:59:59'),
        ('a1','a','failed','result_unknown','2026-04-30 16:00:00'),
        ('a2','a','skipped','account_disabled','2026-04-30 16:05:00'),
        ('b1','b','already_checked_in',NULL,'2026-04-30 16:01:00'),
        ('b2','b','failed','unknown','2026-04-30 16:02:00'),
        ('c1','c','failed','cookie_expired','2026-04-30 16:00:00'),
        ('c2','c','skipped','provider_disabled','2026-04-30 16:03:00');",
    )
    .unwrap();
    let states = account_day_statuses(&db, now).unwrap();
    assert_eq!(states["a"], AccountDay::PendingConfirmation);
    assert_eq!(states["b"], AccountDay::Completed);
    assert_eq!(states["c"], AccountDay::Skipped);
    let report = Overview::read(&db, now, &accounts, &providers)
        .unwrap()
        .report(&Filter::default());
    assert_eq!(report.completed, 1);
    assert_eq!(
        report.attention,
        [
            ("a".into(), Outcome::Unconfirmed),
            ("c".into(), Outcome::Skipped)
        ]
    );
}

#[test]
fn new_api_quota_is_shared_only_by_token_accounts_on_the_same_origin() {
    use ccr_db::database::repositories::checkin_history::RecordTarget;
    let (db, mut accounts, mut providers) = fixture();
    let mut other = CheckinProvider::new("Other".into(), "https://other.invalid/".into());
    other.id = "other".into();
    other.created_at = providers[0].created_at;
    repo::insert_provider(&db, &other).unwrap();
    accounts[2].provider_id = other.id.clone();
    providers.push(other);
    for account in &mut accounts[..3] {
        account.cookies_json_encrypted = "!new-api-pat-v1:fixture".into();
        repo::update_account(&db, account).unwrap();
    }
    let first = "quota · https://example.invalid";
    let second = "quota · https://other.invalid";
    let now = DateTime::parse_from_rfc3339("2026-03-31T15:00:00Z").unwrap();
    for (id, unit) in [("a", first), ("b", first), ("c", second), ("d", first)] {
        db.execute(
            "INSERT INTO checkin_records(id,account_id,status,reward,checked_in_at) VALUES
          (?1,?1,'success',?2,'2026-03-31 12:00:00')",
            rusqlite::params![id, format!("2 {unit}")],
        )
        .unwrap();
        db.execute(
            "INSERT INTO checkin_balances VALUES
          (?1,?1,50,0,50,?2,'2026-03-31 11:00:00')",
            rusqlite::params![id, unit],
        )
        .unwrap();
    }
    let report = Overview::read(&db, now, &accounts, &providers)
        .unwrap()
        .report(&Filter::default());
    assert_eq!(report.balances.groups[first].remaining, 100.);
    assert_eq!(report.balances.groups[second].remaining, 50.);
    assert_eq!(report.balances.unknown_unit, 1);
    assert_eq!(
        report.rewards(1),
        [(first.to_string(), 4.), (second.to_string(), 2.)].into()
    );
    let target = RecordTarget::read(&db, "c").unwrap().unwrap();
    let calendar = ccr_checkin::overview::calendar::read(&db, &target, now.date_naive(), 1, now)
        .unwrap()
        .unwrap();
    let day = calendar.days.last().unwrap();
    assert_eq!(day.balance.numbers().unwrap().unit, second);
    assert_eq!(day.attempts.reward, Some((second.to_string(), 2.)));
    providers[1].base_url = "https://example.invalid".into();
    let moved = Overview::read(&db, now, &accounts, &providers)
        .unwrap()
        .report(&Filter::default());
    assert_eq!(moved.balances.groups.len(), 1);
    assert_eq!(moved.balances.groups[first].remaining, 100.);
    assert_eq!(moved.rewards(1), [(first.to_string(), 4.)].into());
}

#[test]
fn only_verified_units_contribute_and_excluded_checks_do_not_inflate_the_calendar() {
    let (db, accounts, providers) = fixture();
    let now = DateTime::parse_from_rfc3339("2026-03-31T15:00:00Z").unwrap();
    db.execute_batch(
        "INSERT INTO checkin_records(id,account_id,status,reward,checked_in_at) VALUES
        ('a','a','success','2 ERR','2026-03-31 12:00:00'),
        ('b','b','success','1 USDT','2026-03-31 12:00:00'),
        ('c','c','other',NULL,'2026-03-31 12:00:00'),
        ('d','d','success','30 USD','2026-03-31 12:00:00');
        INSERT INTO checkin_balances VALUES
        ('a','a',50,0,50,'ZZZ','2026-03-31 11:00:00'),
        ('b','b',4,0,4,' USDT ','2026-03-31 12:00:00'),
        ('c','c',3,0,3,'EUR','2026-03-01 17:00:00');",
    )
    .unwrap();
    let report = Overview::read(&db, now, &accounts, &providers)
        .unwrap()
        .report(&Filter::default());
    assert_eq!((report.targets, report.completed), (3, 2));
    assert_eq!(report.days[&report.today].completed, 2);
    assert_eq!(report.rewards(1), [("USDT".into(), 1.)].into());
    assert_eq!(report.balances.unknown_unit, 1);
    assert_eq!(report.balances.groups["USDT"].remaining, 4.);
    assert_eq!(
        report.days[&"2026-03-01".parse().unwrap()].trend["EUR"].remaining,
        3.
    );
    assert_eq!(report.attention, [("c".into(), Outcome::Unconfirmed)]);
}

#[test]
fn damaged_amount_only_invalidates_the_date_where_it_was_last() {
    let (db, mut accounts, providers) = fixture();
    let now = DateTime::parse_from_rfc3339("2026-03-01T14:00:00Z").unwrap();
    accounts[0].created_at = "2026-03-01T08:00:00Z".parse().unwrap();
    db.execute_batch(
        "INSERT INTO checkin_balances VALUES
        ('prior-owner','a',10,0,'bad','USD','2026-02-28 10:00:00'),
        ('current','a',12,0,12,'USD','2026-03-01 12:00:00'),
        ('earlier','b',10,0,'bad','USD','2026-03-01T10:00:00.000001Z'),
        ('newer','b',4,0,4,'USD','2026-03-01T10:00:00.000002Z'),
        ('yesterday','c',3,0,3,'USD','2026-02-28 16:00:00'),
        ('valid','c',8,0,8,'USD','2026-03-01 08:00:00'),
        ('broken','c',12,'bad',12,'USD','2026-03-01 10:00:00');",
    )
    .unwrap();
    let report = Overview::read(&db, now, &accounts, &providers)
        .unwrap()
        .report(&Filter::default());
    assert_eq!(report.balances.unusable, 1);
    assert_eq!(report.balances.groups["USD"].remaining, 16.);
    assert_eq!(report.days[&report.today].trend["USD"].remaining, 16.);
    let yesterday = report.today.pred_opt().unwrap();
    assert_eq!(report.days[&yesterday].trend["USD"].remaining, 3.);
}

#[test]
fn legacy_times_and_bad_sample_only_affect_the_owning_account() {
    let (db, mut accounts, providers) = fixture();
    let now = DateTime::parse_from_rfc3339("2026-03-01T14:00:00Z").unwrap();
    accounts[2].created_at = now.to_utc();
    db.execute_batch(
        "INSERT INTO checkin_records(id, account_id, status, checked_in_at) VALUES
        ('ok','a','success','2026-03-01 12:05:00'),
        ('prior-owner','c','success','2026-03-01 10:05:00');
        INSERT INTO checkin_balances VALUES
        ('1','a',10,0,10,'USD','2026-03-01T10:00:00Z'),
        ('2','a',12,0,12,'USD','2026-03-01 12:00:00'),
        ('3','a',11,0,11,'USD','2026-03-01T15:00:00+04:00'),
        ('4','b',9,0,9,'USD','2026-03-01T09:00:00Z'),
        ('5','b',50,0,50,'USD','bad-time'),
        ('6','c',45,0,45,'USD','2026-03-01 10:00:00');",
    )
    .unwrap();
    let report = Overview::read(&db, now, &accounts, &providers)
        .unwrap()
        .report(&Filter::default());
    assert!(report.history_available);
    assert_eq!((report.completed, report.targets), (1, 3));
    assert_eq!(report.balances.groups["USD"].remaining, 12.);
    assert_eq!(report.days[&report.today].trend["USD"].remaining, 12.);
    assert_eq!((report.balances.unusable, report.balances.missing), (1, 2));
}

#[test]
fn local_completion_and_explicit_rewards_have_different_denominators() {
    let (db, accounts, providers) = fixture();
    let now = DateTime::parse_from_rfc3339("2026-05-01T00:20:00+08:00").unwrap();
    let earned =
        |id: &str, reward: &str| CheckinRecord::success(id.into(), None, Some(reward.into()));
    for (minutes, mut row) in [
        (20, earned("a", "+2 USD")),
        (18, earned("a", "+2 USD")),
        (17, CheckinRecord::already_checked_in("a".into(), None)),
        (14, CheckinRecord::failed("a".into(), "secret".into(), None)),
        (13, CheckinRecord::already_checked_in("b".into(), None)),
        (
            12,
            CheckinRecord::failed("c".into(), "secret".into(), Some("cookie_expired".into())),
        ),
        (21, earned("a", "+$8.00（余额差推断）")),
        (22, earned("b", "+6 积分")),
        (23, earned("c", "8")),
        (1440 * 7, earned("a", "3 USD")),
        (1440 * 30, earned("a", "80 USD")),
        (-1, earned("c", "11 USD")),
    ] {
        row.checked_in_at = now.with_timezone(&Utc) - Duration::minutes(minutes);
        repo::insert_record(&db, &row.with_balance(Some(1.), Some(100.))).unwrap();
    }
    let overview = Overview::read(&db, now, &accounts, &providers).unwrap();
    let report = overview.report(&Filter::default());
    assert!(report.history_available);
    assert_eq!(
        (report.completed, report.targets, report.excluded),
        (2, 3, 1)
    );
    assert_eq!(report.attention, [("c".to_owned(), Outcome::Credentials)]);
    assert_eq!(report.rewards(1), [("USD".into(), 2.)].into());
    assert_eq!(
        report.rewards(7),
        [("USD".into(), 2.), ("points".into(), 6.)].into()
    );
    assert_eq!(
        report.rewards(30),
        [("USD".into(), 5.), ("points".into(), 6.)].into()
    );
}

#[test]
fn daily_samples_are_local_latest_per_account_and_never_carried_or_converted() {
    use ccr_checkin::BalanceSnapshot;
    let (db, accounts, providers) = fixture();
    let now = DateTime::parse_from_rfc3339("2026-05-01T01:00:00+08:00").unwrap();
    for (id, unit, ago, remaining) in [
        ("a", "EUR", 55, 400.),
        ("a", " USD ", 35, 0.),
        ("b", "CNY", 1, 8.),
        ("c", "USD", 1441, 10.),
        ("d", " ", 2, 99.),
        ("a", "USD", -5, 999.),
        ("orphan", "CNY", 0, 60.),
    ] {
        let mut b = BalanceSnapshot::new(id.into(), remaining + 2., 2., remaining, unit.into());
        b.recorded_at = now.with_timezone(&Utc) - Duration::minutes(ago);
        repo::insert_balance(&db, &b).unwrap();
    }
    let overview = Overview::read(&db, now, &accounts, &providers).unwrap();
    let report = overview.report(&Filter::default());
    assert_eq!(report.balances.groups.len(), 2);
    let usd = &report.balances.groups["USD"];
    assert_eq!(
        (usd.accounts, usd.remaining, usd.total, usd.used),
        (1, 0., 2., 2.)
    );
    assert_eq!(report.balances.groups["CNY"].remaining, 8.);
    assert_eq!(
        (report.balances.unknown_unit, report.balances.stale),
        (1, 1)
    );
    assert_eq!(report.days[&report.today].trend["USD"].remaining, 0.);
    assert_eq!(
        report.days[&report.today.pred_opt().unwrap()].trend["USD"].remaining,
        10.
    );
    let filtered = overview.report(&Filter {
        account: Some("a".into()),
        ..Filter::default()
    });
    assert_eq!((filtered.targets, filtered.balances.groups.len()), (1, 1));
    assert_eq!(filtered.balances.groups["USD"].accounts, 1);
}

#[test]
fn corrupt_record_is_not_a_completion_and_malformed_units_never_merge_or_leak() {
    use ccr_checkin::BalanceSnapshot;
    let (db, accounts, mut providers) = fixture();
    providers[0].checkin_path.clear();
    let now = DateTime::parse_from_rfc3339("2026-05-02T04:00:00+08:00").unwrap();
    for (id, unit, value) in [
        ("a", "USD", f64::INFINITY),
        ("b", "UNKNOWN", 9.),
        ("c", "SecretSentinel", 45.),
    ] {
        let mut b = BalanceSnapshot::new(id.into(), value, 0., value, unit.into());
        b.recorded_at = now.with_timezone(&Utc);
        repo::insert_balance(&db, &b).unwrap();
    }
    db.execute("INSERT INTO checkin_records(id,account_id,status,checked_in_at) VALUES ('bad','a','success','not a date')",[]).unwrap();
    let overview = Overview::read(&db, now, &accounts, &providers).unwrap();
    let report = overview.report(&Filter::default());
    assert!(!report.history_available);
    assert_eq!(
        (report.completed, report.targets, report.excluded),
        (0, 0, 4)
    );
    assert_eq!(
        (
            report.balances.unknown_unit,
            report.balances.unusable,
            report.balances.missing
        ),
        (2, 1, 1)
    );
    assert!(!format!("{overview:?}").contains("SecretSentinel"));
    assert!(report.balances.groups.is_empty());
}

#[test]
fn account_history_computes_longest_streak_and_total_checked_days() {
    use ccr_db::database::repositories::checkin_history::RecordTarget;
    let (db, _accounts, _providers) = fixture();
    let now = DateTime::parse_from_rfc3339("2026-05-10T12:00:00Z").unwrap();
    let target_b = RecordTarget::read(&db, "b").unwrap().unwrap();
    let empty = ccr_checkin::overview::calendar::read(&db, &target_b, now.date_naive(), 30, now)
        .unwrap()
        .unwrap();
    assert_eq!(
        (
            empty.current_streak,
            empty.longest_streak,
            empty.total_checked_days
        ),
        (0, 0, 0)
    );

    db.execute_batch(
        "INSERT INTO checkin_records(id, account_id, status, checked_in_at) VALUES
        ('r1','a','success','2026-05-01 09:00:00'),
        ('r2','a','already_checked_in','2026-05-02 09:00:00'),
        ('r3','a','success','2026-05-03 09:00:00'),
        ('r3b','a','already_checked_in','2026-05-03 10:00:00'),
        ('r4','a','success','2026-05-04 09:00:00'),
        ('r5','a','failed','2026-05-05 09:00:00'),
        ('r6','a','skipped','2026-05-06 09:00:00'),
        ('r7','a','success','2026-05-09 09:00:00'),
        ('r8','a','success','2026-05-10 09:00:00');",
    )
    .unwrap();
    let target_a = RecordTarget::read(&db, "a").unwrap().unwrap();
    let history = ccr_checkin::overview::calendar::read(&db, &target_a, now.date_naive(), 30, now)
        .unwrap()
        .unwrap();
    assert_eq!(history.current_streak, 2);
    assert_eq!(history.longest_streak, 4);
    assert_eq!(history.total_checked_days, 6);
}
