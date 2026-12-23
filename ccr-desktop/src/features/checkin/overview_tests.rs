use super::*;
use ccr_db::models::checkin::CheckinRecord;
use chrono::{Local, TimeZone};

fn clock() -> chrono::DateTime<Local> {
    Local
        .with_ymd_and_hms(2026, 3, 1, 12, 0, 0)
        .single()
        .unwrap()
}

fn open_overview(
    cx: &mut TestAppContext,
    owner: &RuntimeOwner,
    root: &std::path::Path,
) -> gpui_kit::AnyWindowHandle {
    let services = services(owner, root);
    services.set_checkin_at(clock());
    open_services(cx, services, 1280., 800.)
}

#[gpui_kit::test]
fn overview_distinguishes_temporary_preflight_and_regular_failures(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let conn = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    for (id, code) in [("measured", "temporary"), ("unmeasured", "api_error")] {
        let mut record = CheckinRecord::failed(id.into(), "private-test".into(), Some(code.into()));
        record.checked_in_at = clock().to_utc();
        record.id = id.into();
        checkin_repo::insert_record(&conn, &record).unwrap();
    }
    drop(conn);
    let owner = RuntimeOwner::new().unwrap();
    let h = open_overview(cx, &owner, root.path());
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("overview-open-measured").is_some());
    cx.update_window(h, |_, w, _| {
        assert!(
            w.find("overview-open-measured")
                .label()
                .unwrap()
                .contains("Temporary failure")
        );
        assert!(
            w.find("overview-open-unmeasured")
                .label()
                .unwrap()
                .contains("Check-in failed")
        );
        assert!(
            w.find("overview-attempt-1")
                .label()
                .unwrap()
                .contains("Temporary failure")
        );
        assert!(
            w.find("overview-attempt-0")
                .label()
                .unwrap()
                .contains("Check-in failed")
        );
        assert!(!labels(w).contains("private-test"));
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn overview_counts_proven_completion_once_without_balance_inference(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let conn = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    for mut record in [
        CheckinRecord::success("measured".into(), None, Some("+2 USD".into())),
        CheckinRecord::already_checked_in("measured".into(), None),
        CheckinRecord::failed("measured".into(), "private-test".into(), None),
        CheckinRecord::failed(
            "unmeasured".into(),
            "private-test".into(),
            Some("cookie_expired".into()),
        ),
    ] {
        record.checked_in_at = clock().to_utc();
        checkin_repo::insert_record(&conn, &record.with_balance(Some(1.), Some(900.))).unwrap();
    }
    drop(conn);
    let owner = RuntimeOwner::new().unwrap();
    let h = open_overview(cx, &owner, root.path());
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-all").is_some());
    cx.update_window(h, |_, w, _| {
        let summary = w.find("checkin-balance-summary");
        let label = summary.label().unwrap();
        assert!(label.contains("Today 1/2"), "{label}");
        assert!(label.contains("Needs attention 1"));
        assert!(label.contains("USD 2") && !label.contains("899"));
        assert!(!labels(w).contains("private-test"));
    })
    .unwrap();
    super::history_tests::click_control(cx, h, "overview-fix-unmeasured");
    cx.update_window(h, |_, w, cx| {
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
fn unavailable_history_keeps_measured_balance_without_asserting_zero_checks(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute_batch("ALTER TABLE checkin_records RENAME TO unavailable_records")
        .unwrap();
    let mut sample = BalanceSnapshot::new("measured".into(), 8., 0., 8., "USD".into());
    sample.recorded_at = clock().to_utc();
    checkin_repo::insert_balance(&db, &sample).unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let h = open_overview(cx, &owner, root.path());
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("overview-history-error").is_some());
    cx.update_window(h, |_, w, cx| {
        let point = w.find("overview-point-USD-2026-03-01");
        let label = point.label().unwrap();
        assert!(label.contains("Balance USD 8"), "{label}");
        assert!(
            label.contains("history unavailable")
                && !label.contains("Checked in 0")
                && !label.contains("None verified"),
            "{label}"
        );
        w.click("overview-toggle-month", cx);
        w.render_frame(cx);
        let empty_day = w.find("overview-day-detail");
        let label = empty_day.label().unwrap();
        assert!(
            label.contains("history unavailable") && label.contains("Rewards unavailable"),
            "{label}"
        );
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn overview_rejects_reused_account_and_provider_until_reselected(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    for (scope, replace) in [
        (
            "overview-account-measured",
            "UPDATE checkin_accounts SET created_at='2025-01-01 00:00:00' WHERE id='measured'",
        ),
        (
            "overview-account-measured",
            "UPDATE checkin_providers SET created_at='2025-01-01 00:00:00'",
        ),
        (
            "overview-site-provider-1",
            "UPDATE checkin_providers SET created_at='2025-01-01 00:00:00'",
        ),
    ] {
        let root = tempfile::tempdir().unwrap();
        seed(root.path());
        let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
        let owner = RuntimeOwner::new().unwrap();
        let h = open_overview(cx, &owner, root.path());
        cx.update_window(h, |_, w, cx| {
            w.render_frame(cx);
            w.click("nav-checkin", cx);
        })
        .unwrap();
        wait(cx, h, |w| w.try_find(scope).is_some());
        cx.update_window(h, |_, w, cx| {
            w.click(scope, cx);
            w.render_frame(cx);
            assert!(w.try_find("overview-open-measured").is_some());
            db.execute(replace, []).unwrap();
            w.click("checkin-read", cx);
            w.render_frame(cx);
        })
        .unwrap();
        wait(cx, h, |w| w.try_find(scope).is_some());
        cx.update_window(h, |_, w, cx| {
            assert!(w.try_find("overview-scope-changed").is_some());
            assert!(w.try_find("overview-open-measured").is_none());
            assert!(w.try_find("checkin-balance-summary").is_none());
            w.click(scope, cx);
            w.render_frame(cx);
            assert!(w.try_find("overview-scope-changed").is_none());
            assert!(w.try_find("overview-open-measured").is_some());
            assert!(w.try_find("checkin-balance-summary").is_some());
            w.remove_window();
        })
        .unwrap();
        owner.shutdown();
    }
}

#[gpui_kit::test]
fn chinese_overview_marks_unknown_units_and_dates_an_earlier_checkin(cx: &mut TestAppContext) {
    use crate::{locales::Language, runtime::preferences::DesktopPreferences};
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let mut previous = CheckinRecord::already_checked_in("measured".into(), None);
    previous.checked_in_at = clock().to_utc() - chrono::Duration::days(1);
    checkin_repo::insert_record(&db, &previous).unwrap();
    db.execute(
        "UPDATE checkin_balances SET currency='ZZZ', recorded_at=?1",
        [clock().to_rfc3339()],
    )
    .unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let svc = services(&owner, root.path());
    svc.set_checkin_at(clock());
    let h = open_preferences(
        cx,
        svc,
        1280.,
        800.,
        DesktopPreferences {
            language: Language::Chinese,
            ..Default::default()
        },
    );
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-all").is_some());
    cx.update_window(h, |_, w, cx| {
        assert!(
            w.find("checkin-balance-summary")
                .label()
                .unwrap()
                .contains("单位未知")
        );
        let recent = w.find("overview-attempt-0");
        let text = recent.label().unwrap();
        assert!(
            text.contains("02-28") && text.contains("当日已签") && !text.contains("今日已签"),
            "{text}"
        );
        w.click("checkin-tab-accounts", cx);
        w.render_frame(cx);
        assert!(!labels(w).contains("单位未保存"));
        w.click("checkin-account-1", cx);
        w.render_frame(cx);
        let detail = w.find("checkin-detail");
        let label = detail.label().unwrap();
        assert!(label.contains("7.5 单位未知"), "{label}");
        assert!(!label.contains("未保存货币"));
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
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
    let h = open_overview(cx, &owner, root.path());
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
    provider.created_at = at("2023-01-01T00:00:00Z");
    checkin_repo::insert_provider(&db, &provider).unwrap();
    db.execute("UPDATE checkin_accounts SET provider_id='second', name='Desk account' WHERE id='unmeasured'",[]).unwrap();
    for (id, unit, value) in [("measured", "USD", 5.), ("unmeasured", "CNY", 7.)] {
        let mut balance = BalanceSnapshot::new(id.into(), value, 0., value, unit.into());
        balance.recorded_at = clock().to_utc();
        checkin_repo::insert_balance(&db, &balance).unwrap();
    }
    let mut row = CheckinRecord::success("measured".into(), None, Some("+3 USD".into()));
    row.checked_in_at = clock().to_utc() - chrono::Duration::days(2);
    checkin_repo::insert_record(&db, &row).unwrap();
    drop(db);
    let db_path = root.path().join("checkin.db");
    let before = std::fs::read(&db_path).unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let h = open_overview(cx, &owner, root.path());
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
        let today = clock().date_naive();
        w.click("overview-toggle-month", cx);
        w.render_frame(cx);
        w.click("overview-day-2026-02-27", cx);
        w.render_frame(cx);
        assert!(
            w.find("overview-day-detail")
                .label()
                .unwrap()
                .contains("USD 3")
        );
        w.click("overview-toggle-month", cx);
        w.render_frame(cx);
        w.click("overview-day-2026-01-31", cx);
        w.render_frame(cx);
        w.click("overview-this-month", cx);
        w.render_frame(cx);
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
    })
    .unwrap();
    super::history_tests::click_control(cx, h, "overview-open-unmeasured");
    cx.update_window(h, |_, w, cx| {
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

#[gpui_kit::test]
fn overview_trend_window_and_detail_streak_strip_render(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let owner = RuntimeOwner::new().unwrap();
    let h = open_size(cx, &owner, root.path(), 1440., 900.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("overview-trend-window-30").is_some());
    cx.update_window(h, |_, w, cx| {
        w.click("overview-trend-window-7", cx);
        w.render_frame(cx);
        assert!(w.try_find("overview-trend-window-14").is_some());
        w.click("overview-trend-window-30", cx);
        w.render_frame(cx);
    })
    .unwrap();
    super::history_tests::click_control(cx, h, "overview-open-measured");
    wait(cx, h, |w| w.try_find("checkin-streak-stats").is_some());
    cx.update_window(h, |_, w, _| {
        assert!(w.try_find("checkin-calendar-summary").is_some());
        assert!(w.try_find("checkin-streak-stats").is_some());
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn first_use_and_configured_states_keep_header_and_tabs_aligned(cx: &mut TestAppContext) {
    use crate::{locales::Language, runtime::preferences::DesktopPreferences, theme::Preference};
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();

    // 首次配置态（无账户）
    let empty_root = tempfile::tempdir().unwrap();
    let empty_h = open_size(cx, &owner, empty_root.path(), 1280., 800.);
    cx.update_window(empty_h, |_, w, cx| {
        w.render_frame(cx);
        crate::shell::open_destination(w, "nav-checkin", cx);
    })
    .unwrap();
    wait(cx, empty_h, |w| w.try_find("checkin-absent").is_some());
    let (empty_scope_y, empty_tabs_y, empty_tabs_h) = cx
        .update_window(empty_h, |_, w, _| {
            let scope_y = w.find("checkin-scope").bounds().origin.y;
            let tabs = w.find("checkin-tab-providers").bounds();
            w.remove_window();
            (scope_y, tabs.origin.y, tabs.size.height)
        })
        .unwrap();

    // 有账户态（默认浅色英文 + 窄窗深色中文/OLED）
    let full_root = tempfile::tempdir().unwrap();
    seed(full_root.path());
    let conn = rusqlite::Connection::open(full_root.path().join("checkin.db")).unwrap();
    let mut rec = CheckinRecord::failed(
        "unmeasured".into(),
        "private-test".into(),
        Some("api_error".into()),
    );
    rec.checked_in_at = clock().to_utc();
    checkin_repo::insert_record(&conn, &rec).unwrap();
    drop(conn);

    let full_h = open_overview(cx, &owner, full_root.path());
    cx.update_window(full_h, |_, w, cx| {
        w.render_frame(cx);
        crate::shell::open_destination(w, "nav-checkin", cx);
    })
    .unwrap();
    wait(cx, full_h, |w| {
        w.try_find("overview-attention-count").is_some()
    });
    cx.update_window(full_h, |_, w, _| {
        let scope_y = w.find("checkin-scope").bounds().origin.y;
        let tabs = w.find("checkin-tab-providers").bounds();
        assert!(
            (scope_y - empty_scope_y).abs() < px(2.),
            "scope jumped: empty={empty_scope_y:?} full={scope_y:?}"
        );
        assert!(
            (tabs.origin.y - empty_tabs_y).abs() < px(2.),
            "tabs jumped: empty={empty_tabs_y:?} full={:?}",
            tabs.origin.y
        );
        assert!(
            (tabs.size.height - empty_tabs_h).abs() < px(2.),
            "tabs height drifted: empty={empty_tabs_h:?} full={:?}",
            tabs.size.height
        );
        assert_eq!(w.find("overview-attention-count").label(), Some("2"));
        assert!(w.try_find("overview-progress-pending").is_some());
        assert!(w.try_find("overview-progress-failed").is_some());
        let page = w.find("checkin-page").bounds();
        assert!(w.find("checkin-balance-summary").bounds().right() <= page.right());
        w.remove_window();
    })
    .unwrap();

    for (theme, language) in [
        (Preference::Dark, Language::Chinese),
        (Preference::Black, Language::English),
    ] {
        let svc = services(&owner, full_root.path());
        svc.set_checkin_at(clock());
        let h = open_preferences(
            cx,
            svc,
            960.,
            640.,
            DesktopPreferences {
                theme,
                language,
                ..Default::default()
            },
        );
        cx.update_window(h, |_, w, cx| {
            w.render_frame(cx);
            crate::shell::open_destination(w, "nav-checkin", cx);
        })
        .unwrap();
        wait(cx, h, |w| w.try_find("overview-attention-count").is_some());
        cx.update_window(h, |_, w, _| {
            let page = w.find("checkin-page").bounds();
            assert!(w.find("checkin-balance-summary").bounds().right() <= page.right());
            assert!(w.find("overview-recent").bounds().right() <= page.right());
            w.remove_window();
        })
        .unwrap();
    }
    owner.shutdown();
}
