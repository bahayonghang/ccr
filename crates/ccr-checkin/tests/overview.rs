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
    repo::insert_provider(&conn, &provider).unwrap();
    let accounts = ["a", "b", "c", "d"]
        .into_iter()
        .map(|id| {
            let mut a =
                CheckinAccount::new("p".into(), "Duplicate".into(), String::new(), String::new());
            a.id = id.into();
            a.enabled = id != "d";
            repo::insert_account(&conn, &a).unwrap();
            a
        })
        .collect();
    (conn, accounts, vec![provider])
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
