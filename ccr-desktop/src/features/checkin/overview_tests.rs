use super::*;
use ccr_db::models::checkin::CheckinRecord;

#[gpui_kit::test]
fn overview_counts_proven_completion_once_without_balance_inference(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let conn = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    for record in [
        CheckinRecord::success("measured".into(), None, Some("+2 USD".into())),
        CheckinRecord::already_checked_in("measured".into(), None),
        CheckinRecord::failed("measured".into(), "private-test".into(), None),
        CheckinRecord::failed(
            "unmeasured".into(),
            "private-test".into(),
            Some("cookie_expired".into()),
        ),
    ] {
        checkin_repo::insert_record(&conn, &record.with_balance(Some(1.), Some(900.))).unwrap();
    }
    drop(conn);
    let owner = RuntimeOwner::new().unwrap();
    let h = open(cx, &owner, root.path());
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-all").is_some());
    cx.update_window(h, |_, w, cx| {
        let summary = w.find("checkin-balance-summary");
        let label = summary.label().unwrap();
        assert!(label.contains("Today 1/2"), "{label}");
        assert!(label.contains("Needs attention 1"));
        assert!(label.contains("USD 2") && !label.contains("899"));
        assert!(!labels(w).contains("private-test"));
        w.click("overview-fix-unmeasured", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-editor").is_some());
        w.press("escape", cx);
        w.render_frame(cx);
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert_eq!(w.find("overview-fix-unmeasured").focused(), Some(true));
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
    assert!(!root.path().join("checkin-crypto").exists());
}

#[gpui_kit::test]
fn zero_targets_and_stale_balances_are_not_success_or_measured_zero(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute("UPDATE checkin_accounts SET enabled=0", [])
        .unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let h = open(cx, &owner, root.path());
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-all").is_some());
    cx.update_window(h, |_, w, _| {
        let summary = w.find("checkin-balance-summary");
        let line = summary.label().unwrap();
        assert!(
            line.contains("0/0") && line.contains("2 excluded"),
            "{line}"
        );
        assert!(!line.contains("Balance 0") && !line.contains("7.5"));
        assert!(line.contains("Stale") && line.contains("No stored balance"));
        assert!(!labels(w).contains("All targets completed"));
        assert_eq!(w.find("checkin-all").disabled(), Some(true));
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn overview_filters_daily_details_and_returns_by_id_without_changing_batch_scope(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let mut provider =
        CheckinProvider::new("Second provider".into(), "https://second.invalid".into());
    provider.id = "second".into();
    checkin_repo::insert_provider(&db, &provider).unwrap();
    db.execute("UPDATE checkin_accounts SET provider_id='second', name='Desk account' WHERE id='unmeasured'",[]).unwrap();
    for (id, unit, value) in [("measured", "USD", 5.), ("unmeasured", "CNY", 7.)] {
        checkin_repo::insert_balance(
            &db,
            &BalanceSnapshot::new(id.into(), value, 0., value, unit.into()),
        )
        .unwrap();
    }
    let mut row = CheckinRecord::success("measured".into(), None, Some("+3 USD".into()));
    row.checked_in_at -= chrono::Duration::days(2);
    checkin_repo::insert_record(&db, &row).unwrap();
    drop(db);
    let db_path = root.path().join("checkin.db");
    let before = std::fs::read(&db_path).unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let h = open(cx, &owner, root.path());
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-all").is_some());
    cx.update_window(h, |_, w, cx| {
        let summary = |w: &Window| {
            w.find("checkin-balance-summary")
                .label()
                .unwrap()
                .to_string()
        };
        assert!(summary(w).contains("USD") && summary(w).contains("CNY"));
        w.click("overview-period-7", cx);
        w.render_frame(cx);
        assert!(summary(w).contains("USD 3"));
        w.click("overview-period-30", cx);
        w.render_frame(cx);
        assert!(summary(w).contains("USD 3"));
        let today = chrono::Local::now().date_naive();
        w.click(format!("overview-day-{today}"), cx);
        w.render_frame(cx);
        let detail = w.find("overview-day-detail");
        assert!(
            detail.label().unwrap().contains("CNY 7") && detail.label().unwrap().contains("USD 5")
        );
        assert!(w.try_find("overview-recent").is_some());
        w.click("overview-unit-CNY", cx);
        w.render_frame(cx);
        assert!(summary(w).contains("CNY") && !summary(w).contains("USD"));
        assert!(w.try_find("overview-trend-USD").is_none());
        assert!(w.try_find("overview-trend-CNY").is_some());
        w.click("overview-site-second", cx);
        w.render_frame(cx);
        w.click("overview-account-unmeasured", cx);
        w.render_frame(cx);
        assert!(summary(w).contains("0/1"));
        assert!(w.try_find("overview-open-measured").is_none());
        w.click("checkin-all", cx);
        w.render_frame(cx);
        let notice = w.find("checkin-confirmation");
        assert!(notice.label().unwrap().contains("2 accounts"));
        w.click("checkin-cancel-delete", cx);
        w.render_frame(cx);
        w.click("overview-open-unmeasured", cx);
        w.render_frame(cx);
        assert!(
            w.find("checkin-detail")
                .label()
                .unwrap()
                .contains("Second provider")
        );
        w.click("checkin-back", cx);
        w.render_frame(cx);
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert_eq!(w.find("overview-open-unmeasured").focused(), Some(true));
        w.press("enter", cx);
        w.render_frame(cx);
        assert!(
            w.find("checkin-detail")
                .label()
                .unwrap()
                .contains("Second provider")
        );
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
    assert_eq!(std::fs::read(db_path).unwrap(), before);
    assert!(!root.path().join("checkin-crypto").exists());
}
