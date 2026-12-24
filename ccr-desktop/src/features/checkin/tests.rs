//! Rendered local check-in page. Provider calls and account writes stay out of this test.
#![allow(clippy::unwrap_used)]
use super::*;
use crate::runtime::ConfigSource;
use crate::shell::Shell;
use ccr_app::runtime::RuntimeOwner;
use ccr_db::{
    database::{self, repositories::checkin_repo},
    models::checkin::{BalanceSnapshot, CheckinAccount, CheckinProvider},
};
use gpui_kit::test::{TestAppContextExt, TestWindowExt};
use gpui_kit::{AppContext, TestAppContext, WindowBounds, WindowOptions, px, size};
use std::time::Duration;

fn services(owner: &RuntimeOwner, root: &std::path::Path) -> Services {
    Services::new(
        owner.handle(),
        ConfigSource::Fixture {
            profiles: root.join("profiles.toml"),
            registry: root.join("registry.toml"),
            delay: Duration::ZERO,
        },
    )
}

#[track_caller]
fn wait(
    cx: &mut TestAppContext,
    handle: gpui_kit::AnyWindowHandle,
    mut ready: impl FnMut(&mut Window) -> bool,
) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        cx.run_until_parked();
        if cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                ready(window)
            })
            .unwrap()
        {
            cx.run_until_parked();
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "check-in controls did not reach expected state: {}",
            cx.update_window(handle, |_, w, _| labels(w)).unwrap()
        );
        cx.executor().advance_clock(Duration::from_millis(10));
        std::thread::yield_now();
    }
}

fn enter_accounts(cx: &mut TestAppContext, handle: gpui_kit::AnyWindowHandle) {
    wait(cx, handle, |w| w.try_find("checkin-all").is_some());
    cx.update_window(handle, |_, w, cx| {
        w.click("checkin-tab-accounts", cx);
        w.render_frame(cx);
    })
    .unwrap();
}

fn open(
    cx: &mut TestAppContext,
    owner: &RuntimeOwner,
    root: &std::path::Path,
) -> gpui_kit::AnyWindowHandle {
    open_size(cx, owner, root, 1280., 800.)
}

fn open_size(
    cx: &mut TestAppContext,
    owner: &RuntimeOwner,
    root: &std::path::Path,
    width: f32,
    height: f32,
) -> gpui_kit::AnyWindowHandle {
    open_services(cx, services(owner, root), width, height)
}

fn open_services(
    cx: &mut TestAppContext,
    services: Services,
    width: f32,
    height: f32,
) -> gpui_kit::AnyWindowHandle {
    open_preferences(cx, services, width, height, Default::default())
}

fn open_preferences(
    cx: &mut TestAppContext,
    services: Services,
    width: f32,
    height: f32,
    preferences: crate::runtime::preferences::DesktopPreferences,
) -> gpui_kit::AnyWindowHandle {
    cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(gpui_kit::Bounds::centered(
                    None,
                    size(px(width), px(height)),
                    cx,
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| {
                cx.new(|cx| Shell::new_with_preferences(services, Ok(preferences), window, cx))
            },
        )
        .unwrap()
        .0
    })
}

#[path = "account_table_tests.rs"]
mod account_table_tests;
#[path = "batch_controls.rs"]
mod batch_controls;
#[path = "catalog_tests.rs"]
mod catalog_tests;
#[path = "enrollment_tests.rs"]
mod enrollment_tests;
#[path = "job_controls.rs"]
mod job_controls;
#[path = "overview_tests.rs"]
mod overview_tests;
#[path = "recovery_tests.rs"]
mod recovery_tests;
#[path = "schedule_tests.rs"]
mod schedule_tests;

fn legacy_secret_ids() -> [String; 3] {
    [
        "session=legacy-sentinel; cf_clearance=challenge-sentinel".into(),
        format!("sk-sentinel-{}", "x".repeat(12)),
        format!("nap_sentinel-{}", "z".repeat(34)),
    ]
}

fn labels(window: &gpui_kit::Window) -> String {
    gpui_kit::base::test_support::snapshots(window)
        .into_iter()
        .filter_map(|node| node.label().map(str::to_string))
        .collect::<Vec<_>>()
        .join("\n")
}

fn at(stamp: &str) -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::parse_from_rfc3339(stamp)
        .unwrap()
        .with_timezone(&chrono::Utc)
}

fn seed(root: &std::path::Path) {
    let home = root.join("checkin-migration-home");
    std::fs::create_dir_all(&home).unwrap();
    let pool = database::create_pool(&root.join("checkin.db"), None).unwrap();
    let conn = pool.get().unwrap();
    database::migrations::run_all_migrations(&conn, &home).unwrap();
    let mut provider = CheckinProvider::new(
        "Fixture provider".into(),
        "https://example.invalid/checkin-secret-sentinel".into(),
    );
    provider.id = "provider-1".into();
    provider.created_at = at("2023-12-01T00:00:00Z");
    checkin_repo::insert_provider(&conn, &provider).unwrap();

    let mut measured = CheckinAccount::new(
        provider.id.clone(),
        "Desk account".into(),
        "checkin-secret-sentinel".into(),
        "checkin-secret-sentinel".into(),
    );
    measured.id = "measured".into();
    measured.created_at = at("2024-01-01T00:00:00Z");
    measured.last_checkin_at = Some(at("2024-03-03T00:00:00Z"));
    measured.extra_config = r#"{"token":"checkin-secret-sentinel"}"#.into();
    checkin_repo::insert_account(&conn, &measured).unwrap();
    let mut balance = BalanceSnapshot::new(measured.id.clone(), 10.0, 2.5, 7.5, "USD".into());
    balance.recorded_at = at("2024-04-04T00:00:00Z");
    checkin_repo::insert_balance(&conn, &balance).unwrap();

    let mut unmeasured = CheckinAccount::new(
        provider.id,
        "Unmeasured account".into(),
        "checkin-secret-sentinel".into(),
        "checkin-secret-sentinel".into(),
    );
    unmeasured.id = "unmeasured".into();
    unmeasured.created_at = at("2024-02-02T00:00:00Z");
    checkin_repo::insert_account(&conn, &unmeasured).unwrap();
}

#[gpui_kit::test]
async fn checkin_page_without_a_database_stays_absent(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let handle = open(cx, &owner, root.path());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-checkin", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("checkin-absent").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("page-checkin").visible());
        assert!(window.try_find("nav-checkin").is_some());
        let text = labels(window);
        assert!(text.contains("No local check-in database was found."));
        assert_eq!(
            window.find("checkin-scope").role(),
            Some(gpui_kit::Role::Group)
        );
        assert!(text.contains("does not create a database"));
        assert!(!text.contains("Home insights"));
        assert!(!text.contains("Apply / refresh"));
        assert!(!text.contains(" / "));
        assert!(window.try_find("checkin-account-0").is_none());
        assert!(labels(window).contains("Local check-ins"));
        for (tab, control) in [
            ("checkin-tab-providers", "checkin-new-provider"),
            ("checkin-tab-records", "checkin-records-empty"),
            ("checkin-tab-transfer", "checkin-transfer-path"),
            ("checkin-tab-accounts", "checkin-new-provider"),
        ] {
            window.click(tab, cx);
            window.render_frame(cx);
            assert!(window.try_find(control).is_some(), "{tab} opens its task");
        }
        let action = window.find("checkin-new-provider");
        assert!(action.bounds().size.width < px(250.));
        window.click("checkin-new-provider", cx);
        window.render_frame(cx);
        assert!(window.try_find("checkin-editor").is_some());
        assert!(window.try_find("checkin-caption-2").is_none());
        window.click("checkin-provider-advanced", cx);
        window.render_frame(cx);
        for (index, label) in [
            (0, "Name"),
            (1, "Base URL"),
            (2, "Check-in path"),
            (3, "Balance path"),
            (4, "User info path"),
            (5, "Auth header"),
            (6, "Auth prefix"),
        ] {
            assert_eq!(
                window.find(format!("checkin-caption-{index}")).label(),
                Some(label)
            );
        }
        window.click("checkin-cancel-edit", cx);
        window.render_frame(cx);
        assert!(window.try_find("checkin-absent").is_some());
        assert!(!root.path().join("checkin-crypto").exists());
        assert!(!root.path().join("checkin-migration-home").exists());
        assert!(!root.path().join("checkin.db").exists());
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn checkin_page_shows_stored_rows_and_hides_secrets(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let owner = RuntimeOwner::new().unwrap();
    let handle = open(cx, &owner, root.path());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let text = labels(window);
        assert!(
            window.try_find("checkin-all").is_some(),
            "configured accounts have a header check-in action"
        );
        assert!(text.contains("Unmeasured account"));
        assert!(text.contains("Desk account"));
        assert!(text.contains("No stored balance."));
        assert!(text.contains("Last check-in time was not recorded."));
        assert!(!text.contains("No check-in is recorded for this account."));
        assert!(text.contains("7.5"));
        assert!(!text.contains("checkin-secret-sentinel"));
        assert!(!text.contains("example.invalid"));
        assert!(!text.contains("Home insights"));
        assert!(!text.contains("Apply / refresh"));
        assert!(!text.contains(" / "));
        window.click("checkin-account-1", cx);
        window.render_frame(cx);
        let measured = labels(window);
        assert!(measured.contains("Desk account"));
        assert!(measured.contains("Provider: Fixture provider"));
        assert!(measured.contains("Stored remaining 7.5 USD."));
        assert!(measured.contains("Stored total 10."));
        assert!(measured.contains("Stored used 2.5."));
        assert!(measured.contains("2024-04-04T00:00:00+00:00"));
        assert!(measured.contains("Last check-in at 2024-03-03T00:00:00+00:00."));
        assert!(measured.contains("does not contact the provider"));
        assert!(!measured.contains("checkin-secret-sentinel"));
        assert!(!measured.contains("example.invalid"));
        assert!(!measured.contains(" / "));
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn batch_delete_retains_receipts_after_a_database_version_change(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let conn = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let mut last = CheckinAccount::new(
        "provider-1".into(),
        "Third account".into(),
        "fixture".into(),
        "fixture".into(),
    );
    last.id = "z-last".into();
    checkin_repo::insert_account(&conn, &last).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER advance_schema AFTER DELETE ON checkin_accounts
         BEGIN INSERT INTO migrations(version,name,applied_at) VALUES(999,'future','2026-01-01'); END;",
    ).unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let handle = open_size(cx, &owner, root.path(), 1280., 1200.);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, handle);
    wait(cx, handle, |window| {
        window.try_find("checkin-account-2").is_some()
    });
    cx.update_window(handle, |_, window, cx| {
        for id in [
            "checkin-tools-open",
            "checkin-select-0",
            "checkin-select-1",
            "checkin-select-2",
            "checkin-batch-delete",
            "checkin-tools-confirm",
        ] {
            window.render_frame(cx);
            window.click(id, cx);
        }
    })
    .unwrap();
    wait(cx, handle, |window| {
        let report = labels(window);
        report.contains("Incompatible local database") && report.contains("Retry local read")
    });
    cx.update_window(handle, |_, window, cx| {
        let receipt = labels(window);
        assert!(
            receipt.contains("Deleted · Desk account · measured"),
            "{receipt}"
        );
        assert!(
            receipt.contains("Failed · Unmeasured account · unmeasured"),
            "{receipt}"
        );
        assert!(receipt.contains("Not attempted · z-last"), "{receipt}");
        window.click("checkin-tools-close", cx);
        window.render_frame(cx);
        assert!(window.try_find("checkin-tools-close").is_none());
        assert!(window.try_find("checkin-tools-result").is_some());
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
    let saved: String = conn
        .query_row(
            "SELECT group_concat(id) FROM (SELECT id FROM checkin_accounts ORDER BY id)",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(saved, "unmeasured,z-last");
}

#[gpui_kit::test]
fn account_tools_native_selection_cancel_and_batch_delete(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    {
        let conn = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
        checkin_repo::insert_record(
            &conn,
            &ccr_db::models::checkin::CheckinRecord::success("measured".into(), None, None),
        )
        .unwrap();
    }
    let owner = RuntimeOwner::new().unwrap();
    let handle = open(cx, &owner, root.path());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("checkin-tools-open", cx);
    })
    .unwrap();
    wait(cx, handle, |window| {
        window.try_find("checkin-select-1").is_some()
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("checkin-select-0", cx);
        window.render_frame(cx);
        window.click("checkin-batch-delete", cx);
        window.render_frame(cx);
        assert!(window.try_find("checkin-tools-confirm").is_some());
        let notice = window
            .find("checkin-confirmation")
            .label()
            .unwrap()
            .to_owned();
        assert!(
            notice.contains("1")
                && notice.contains("Unmeasured account")
                && notice.contains("balance history")
        );
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("checkin-tools-confirm").is_none());
        assert!(window.try_find("checkin-select-1").is_some());
        window.click("checkin-batch-delete", cx);
        window.render_frame(cx);
        window.click("checkin-tools-confirm", cx);
    })
    .unwrap();
    wait(cx, handle, |window| {
        // 删除回执先于异步重读返回，等剩余账户的操作控件也就绪再点击。
        labels(window).contains("Deleted: 1; Failed: 0")
            && labels(window).contains("Deleted · Unmeasured account")
            && window.try_find("checkin-select-0").is_some()
            && window.try_find("checkin-select-1").is_none()
    });
    fn reveal(cx: &mut TestAppContext, handle: gpui_kit::AnyWindowHandle, id: &'static str) {
        for _ in 0..20 {
            let ready = cx
                .update_window(handle, |_, window, cx| {
                    window.render_frame(cx);
                    let bounds = window.find(id).bounds();
                    let page = window.find("checkin-page").bounds();
                    if bounds.center().y > page.origin.y + px(20.)
                        && bounds.center().y < page.origin.y + page.size.height - px(20.)
                    {
                        return true;
                    }
                    let delta = if bounds.center().y < page.origin.y + px(20.) {
                        400.
                    } else {
                        -400.
                    };
                    window.scroll(
                        "checkin-page",
                        gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(delta))),
                        cx,
                    );
                    window.render_frame(cx);
                    false
                })
                .unwrap();
            if ready {
                return;
            }
            cx.run_until_parked();
        }
        panic!("control did not scroll into view: {id}");
    }
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("checkin-select-0", cx);
        window.render_frame(cx);
    })
    .unwrap();
    reveal(cx, handle, "checkin-tools-detail");
    cx.update_window(handle, |_, window, cx| {
        window.click("checkin-tools-detail", cx);
    })
    .unwrap();
    wait(cx, handle, |window| {
        labels(window).contains("Checked days: 1")
    });
    reveal(cx, handle, "checkin-back");
    cx.update_window(handle, |_, window, cx| {
        window.click("checkin-back", cx);
        window.render_frame(cx);
        assert!(window.try_find("checkin-select-0").is_some());
        assert!(window.try_find("checkin-select-1").is_none());
        assert!(!labels(window).contains("checkin-secret-sentinel"));
        window.remove_window();
    })
    .unwrap();
    let conn = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    assert_eq!(checkin_repo::get_all_accounts(&conn).unwrap().len(), 1);
    owner.shutdown();
}

#[gpui_kit::test]
async fn minimum_window_keeps_account_filters_and_unfiltered_balance_totals(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let conn = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let mut other = CheckinProvider::new("Second vendor".into(), "https://second.invalid".into());
    other.id = "second".into();
    checkin_repo::insert_provider(&conn, &other).unwrap();
    conn.execute(
        "UPDATE checkin_accounts SET provider_id='second' WHERE id='unmeasured'",
        [],
    )
    .unwrap();
    let owner = RuntimeOwner::new().unwrap();
    for (w, h) in [(960., 640.), (1280., 800.)] {
        let handle = open_size(cx, &owner, root.path(), w, h);
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            crate::shell::open_destination(window, "nav-checkin", cx);
        })
        .unwrap();
        enter_accounts(cx, handle);
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let summary = window
                .find("checkin-balance-summary")
                .label()
                .unwrap()
                .to_string();
            assert!(summary.contains("USD") && summary.contains("7.5") && summary.contains("1/2"));
            window.click("checkin-search", cx);
            window.input("vEnDoR", cx);
            window.render_frame(cx);
            assert!(labels(window).contains("Unmeasured account"));
            assert!(
                !labels(window).contains("Desk account"),
                "{:?} {}",
                window.find("checkin-search").value(),
                labels(window)
            );
            window.click("checkin-provider-filter-0", cx);
            window.render_frame(cx);
            assert!(window.try_find("checkin-clear-filters").is_some());
            assert!(window.try_find("checkin-account-0").is_none());
            assert_eq!(
                window.find("checkin-balance-summary").label(),
                Some(summary.as_str())
            );
            window.click("checkin-clear-filters", cx);
            window.render_frame(cx);
            window.click("checkin-account-1", cx);
            window.render_frame(cx);
            assert!(
                window
                    .find("checkin-detail")
                    .label()
                    .unwrap()
                    .contains("Desk account")
            );
            assert!(window.find("checkin-back").bounds().size.width < px(250.));
            window.click("checkin-back", cx);
            window.render_frame(cx);
            assert!(window.try_find("checkin-detail").is_none());
            window.simulate_next_frame(cx);
            window.render_frame(cx);
            assert_eq!(window.find("checkin-account-1").focused(), Some(true));
            window.press("enter", cx);
            window.render_frame(cx);
            assert!(
                window
                    .find("checkin-detail")
                    .label()
                    .unwrap()
                    .contains("Desk account")
            );
            window.click("checkin-back", cx);
            window.render_frame(cx);
            window.click("checkin-search", cx);
            window.input("DeSk", cx);
            window.render_frame(cx);
            assert!(labels(window).contains("Desk account"));
            assert!(!labels(window).contains("Unmeasured account"));
            assert_eq!(
                window.find("checkin-balance-summary").label(),
                Some(summary.as_str())
            );
            window.remove_window();
        })
        .unwrap();
    }
    owner.shutdown();
}

#[gpui_kit::test]
async fn future_schema_first_read_has_warning_and_no_empty_state(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = root.path().join("checkin.db");
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute(
            "INSERT INTO migrations(version,name,applied_at) VALUES(999,'future','2026-01-01')",
            [],
        )
        .unwrap();
    let before = std::fs::read(&db).unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let handle = open_size(cx, &owner, root.path(), 960., 640.);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        crate::shell::open_destination(window, "nav-checkin", cx);
    })
    .unwrap();
    wait(cx, handle, |w| {
        w.try_find("checkin-status")
            .is_some_and(|n| n.label().is_some_and(|l| l.contains("Incompatible")))
    });
    cx.update_window(handle, |_, w, cx| {
        use crate::theme::{self, Preference};
        for preference in [Preference::Light, Preference::Dark, Preference::Black] {
            theme::apply(preference, w, cx);
            gpui_kit::component::Theme::update(cx, |t| t.font_size = gpui_kit::px(20.));
            w.render_frame(cx);
            assert!(w.try_find("checkin-status-icon").is_some());
            assert!(
                w.find("checkin-status")
                    .label()
                    .unwrap()
                    .contains("matching CCR version")
            );
            assert!(w.try_find("checkin-absent").is_none());
            assert!(w.try_find("checkin-new-provider").is_none());
        }
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
    assert!(std::fs::read(db).unwrap() == before);
}

#[gpui_kit::test]
async fn unreadable_database_retries_into_empty_store_then_configured_provider(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let db = root.path().join("checkin.db");
    std::fs::create_dir(&db).unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let handle = open_size(cx, &owner, root.path(), 960., 640.);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        crate::shell::open_destination(window, "nav-checkin", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window
            .try_find("checkin-status")
            .is_some_and(|n| n.label().is_some_and(|l| l.contains("could not be read")))
    })
    .await;
    std::fs::remove_dir(&db).unwrap();
    let conn = rusqlite::Connection::open(&db).unwrap();
    let migrations = tempfile::tempdir().unwrap();
    database::migrations::run_all_migrations(&conn, migrations.path()).unwrap();
    cx.update_window(handle, |_, window, cx| {
        assert!(window.try_find("checkin-status-icon").is_some());
        assert!(window.try_find("checkin-absent").is_none());
        assert!(window.try_find("catalog-summary").is_none());
        window.click("checkin-read", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("checkin-new-provider").is_some()
    })
    .await;
    let mut second = CheckinProvider::new(
        "Configured provider".into(),
        "https://example.invalid".into(),
    );
    second.id = "configured".into();
    checkin_repo::insert_provider(&conn, &second).unwrap();
    cx.update_window(handle, |_, window, cx| {
        assert!(
            window
                .find("checkin-empty")
                .label()
                .unwrap()
                .contains("No providers")
        );
        assert!(window.find("catalog-builtin-anyrouter").visible());
        assert!(window.find("checkin-import-config").visible());
        window.click("checkin-read", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("checkin-new-account").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        assert!(labels(window).contains("Configured provider"));
        let action = window.find("checkin-new-account");
        assert!(action.bounds().size.width < px(250.));
        assert!(action.bounds().bottom() <= window.find("checkin-page").bounds().bottom());
        window.click("checkin-new-account", cx);
        window.render_frame(cx);
        assert!(window.try_find("checkin-editor").is_some());
        assert!(labels(window).contains("Configured provider"));
        window.click(("checkin-provider-choice", 0usize), cx);
        window.render_frame(cx);
        window.click("enroll-cookie", cx);
        window.render_frame(cx);
        assert!(window.find("checkin-advanced-cookies").bounds().size.width < px(250.));
        window.click("checkin-cancel-edit", cx);
        window.render_frame(cx);
        assert!(window.try_find("checkin-new-account").is_some());
        window.remove_window();
    })
    .unwrap();
    assert!(!root.path().join("checkin-crypto").exists());
    assert!(!root.path().join("checkin-migration-home").exists());
    owner.shutdown();
}

fn transfer_ready(w: &mut Window, action: &'static str) -> bool {
    // 回执可能先于账户快照返回。导入预览和恢复核对可提前打开，后续确认还要等重读完成。
    ["checkin-read", action].into_iter().all(|id| {
        w.try_find(id)
            .is_some_and(|button| button.disabled() != Some(true))
    })
}

#[gpui_kit::test]
fn transfer_picker_cancel_and_recovery_use_only_confirmed_files(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("transfer.json");
    let provider = CheckinProvider::new("Fixture".into(), "https://example.invalid".into());
    let data = ccr_db::models::checkin::ExportData::new(vec![provider], vec![]);
    std::fs::write(&source, serde_json::to_vec(&data).unwrap()).unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let handle = open(cx, &owner, root.path());
    let click = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            w.click(id, cx);
            w.render_frame(cx);
        })
        .unwrap();
    };
    click(cx, "nav-checkin");
    wait(cx, handle, |w| w.try_find("checkin-absent").is_some());
    click(cx, "checkin-tab-transfer");
    click(cx, "checkin-choose-file");
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|options| {
        assert!(options.files && !options.directories && !options.multiple);
        None
    });
    cx.run_until_parked();
    let database = root.path().join("checkin.db");
    assert!(!database.exists());
    assert!(!root.path().join("checkin-crypto").exists());
    click(cx, "checkin-choose-file");
    cx.simulate_path_prompt_response(|_| Some(vec![source.clone()]));
    cx.run_until_parked();
    assert!(!database.exists());
    assert!(!root.path().join("checkin-crypto").exists());
    let conn = rusqlite::Connection::open(&database).unwrap();
    conn.execute_batch(database::schema::CREATE_TABLES_SQL)
        .unwrap();
    click(cx, "checkin-import-preview");
    wait(cx, handle, |w| transfer_ready(w, "checkin-import-skip"));
    click(cx, "checkin-import-skip");
    click(cx, "checkin-tools-confirm");
    wait(cx, handle, |w| {
        labels(w).contains("backups/pre-import-") && transfer_ready(w, "checkin-choose-destination")
    });
    assert_eq!(checkin_repo::get_all_providers(&conn).unwrap().len(), 1);
    let exported = root.path().join("fixture-export.json");
    click(cx, "checkin-choose-destination");
    assert!(cx.did_prompt_for_new_path());
    cx.simulate_new_path_selection(|_| Some(exported.clone()));
    cx.run_until_parked();
    assert!(!exported.exists());
    click(cx, "checkin-export");
    click(cx, "checkin-tools-confirm");
    wait(cx, handle, |w| {
        w.try_find("checkin-export-receipt").is_some()
            && transfer_ready(w, "checkin-import-preview")
    });
    assert!(exported.is_file());
    click(cx, "checkin-import-preview");
    wait(cx, handle, |w| {
        labels(w).contains("Skipped by default 1") && transfer_ready(w, "checkin-import-overwrite")
    });
    click(cx, "checkin-import-overwrite");
    cx.update_window(handle, |_, w, cx| {
        assert!(labels(w).contains("Confirm overwrite"));
        w.press("escape", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-tools-confirm").is_none());
        assert!(w.try_find("checkin-all").is_none());
    })
    .unwrap();
    wait(cx, handle, |w| transfer_ready(w, "checkin-restore-review"));
    click(cx, "checkin-restore-review");
    wait(cx, handle, |w| {
        w.try_find("checkin-tools-confirm").is_some() && transfer_ready(w, "checkin-tools-cancel")
    });
    click(cx, "checkin-tools-cancel");
    assert_eq!(checkin_repo::get_all_providers(&conn).unwrap().len(), 1);
    wait(cx, handle, |w| transfer_ready(w, "checkin-restore-review"));
    click(cx, "checkin-restore-review");
    wait(cx, handle, |w| transfer_ready(w, "checkin-tools-confirm"));
    click(cx, "checkin-tools-confirm");
    wait(cx, handle, |w| {
        w.try_find("checkin-restore-receipt").is_some()
    });
    assert!(checkin_repo::get_all_providers(&conn).unwrap().is_empty());
    cx.update_window(handle, |_, w, _| w.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn transfer_preview_cancel_and_commit_use_the_reviewed_source(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let provider = CheckinProvider::new("Sample".into(), "https://example.invalid".into());
    let account = ccr_db::models::checkin::ExportAccount {
        id: "controlled".into(),
        provider_id: provider.id.clone(),
        name: "Imported account".into(),
        cookies_json: ccr_core::Secret::from(r#"{"session":"transfer-secret-sentinel"}"#),
        cookies_json_encrypted: false,
        api_user: "7".into(),
        enabled: true,
        created_at: chrono::Utc::now(),
    };
    let source = root.path().join("config.json");
    let data = ccr_db::models::checkin::ExportData::new(vec![provider], vec![account]);
    std::fs::write(&source, serde_json::to_vec(&data).unwrap()).unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let handle = open(cx, &owner, root.path());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, handle, |w| w.try_find("checkin-absent").is_some());
    cx.update_window(handle, |_, w, cx| {
        w.click("checkin-tab-transfer", cx);
        w.render_frame(cx);
        w.click("checkin-transfer-path", cx);
        w.input(source.to_str().unwrap(), cx);
        w.render_frame(cx);
        w.click("checkin-import-preview", cx);
    })
    .unwrap();
    // Completion is delivered on the GPUI executor after this turn. Leaving before
    // delivery must not install the old session in a newly opened transfer panel.
    cx.update_window(handle, |_, w, cx| {
        w.click("checkin-tab-accounts", cx);
        w.render_frame(cx);
        w.click("checkin-tab-transfer", cx);
        w.render_frame(cx);
        w.click("checkin-transfer-path", cx);
        w.input(root.path().join("missing.json").to_str().unwrap(), cx);
        w.render_frame(cx);
        w.click("checkin-import-preview", cx);
    })
    .unwrap();
    wait(cx, handle, |w| w.try_find("checkin-import-error").is_some());
    cx.update_window(handle, |_, w, cx| {
        assert!(w.try_find("checkin-import-skip").is_none());
        w.click("checkin-tab-accounts", cx);
        w.render_frame(cx);
        w.click("checkin-tab-transfer", cx);
        w.render_frame(cx);
        w.click("checkin-transfer-path", cx);
        w.input(source.to_str().unwrap(), cx);
        w.render_frame(cx);
        w.click("checkin-import-preview", cx);
    })
    .unwrap();
    wait(cx, handle, |w| transfer_ready(w, "checkin-import-skip"));
    assert!(!root.path().join("checkin.db").exists());
    cx.update_window(handle, |_, w, cx| {
        assert!(labels(w).contains("Database will be created"));
        assert!(!labels(w).contains("transfer-secret-sentinel"));
        w.click("checkin-import-cancel", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-import-skip").is_none());
        w.click("checkin-import-preview", cx);
    })
    .unwrap();
    for name in [
        "checkin.db",
        "checkin-crypto",
        "checkin-migration-home",
        "checkin-locks",
    ] {
        assert!(
            !root.path().join(name).exists(),
            "{name} created during preview"
        );
    }
    wait(cx, handle, |w| transfer_ready(w, "checkin-import-skip"));
    cx.update_window(handle, |_, w, cx| {
        w.click("checkin-import-skip", cx);
        w.render_frame(cx);
        w.click("checkin-tools-confirm", cx);
    })
    .unwrap();
    wait(cx, handle, |w| {
        w.try_find("checkin-import-receipt").is_some()
            && transfer_ready(w, "checkin-import-preview")
    });
    cx.update_window(handle, |_, w, cx| {
        let summary = labels(w);
        assert!(summary.contains("Accounts imported 1"));
        assert!(summary.contains("No prior database"));
        assert!(!summary.contains("pre-import-"));
        assert!(!summary.contains("transfer-secret-sentinel"));
        let invalid = root.path().join("invalid-source.json");
        std::fs::write(&invalid, b"{}").unwrap();
        w.click("checkin-transfer-path", cx);
        w.press("ctrl-a", cx);
        w.input(invalid.to_str().unwrap(), cx);
        w.render_frame(cx);
        w.click("checkin-import-preview", cx);
    })
    .unwrap();
    wait(cx, handle, |w| w.try_find("checkin-import-error").is_some());
    cx.update_window(handle, |_, w, cx| {
        assert!(w.try_find("checkin-import-error-icon").is_some());
        assert!(
            w.find("checkin-import-error")
                .label()
                .unwrap()
                .contains("Import rejected")
        );
        assert!(w.try_find("checkin-import-receipt").is_none());
        assert!(w.try_find("checkin-import-skip").is_none());
        w.click("checkin-tab-accounts", cx);
    })
    .unwrap();
    wait(cx, handle, |w| labels(w).contains("Imported account"));
    let encrypted = root.path().join("device.json");
    cx.update_window(handle, |_, w, cx| {
        w.click("checkin-tab-transfer", cx);
        w.render_frame(cx);
        w.click("checkin-transfer-path", cx);
        w.input(encrypted.to_str().unwrap(), cx);
        w.render_frame(cx);
        w.click("checkin-export", cx);
        w.render_frame(cx);
        w.click("checkin-tools-confirm", cx);
    })
    .unwrap();
    wait(cx, handle, |w| {
        w.try_find("checkin-export-receipt").is_some() && transfer_ready(w, "checkin-export-stats")
    });
    let exported = std::fs::read_to_string(&encrypted).unwrap();
    assert!(!exported.contains("transfer-secret-sentinel"));
    let parsed: ccr_db::models::checkin::ExportData = serde_json::from_str(&exported).unwrap();
    assert_eq!(parsed.accounts.len(), 1);
    assert!(parsed.accounts[0].cookies_json_encrypted);
    cx.update_window(handle, |_, w, cx| {
        w.click("checkin-export-stats", cx);
        w.render_frame(cx);
        w.click("checkin-tools-confirm", cx);
    })
    .unwrap();
    wait(cx, handle, |w| {
        labels(w).contains("That file already exists")
    });
    assert_eq!(std::fs::read_to_string(&encrypted).unwrap(), exported);
    cx.update_window(handle, |_, w, _| w.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn provider_details_show_only_cache_status_and_locate_associated_accounts(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute(
        "UPDATE checkin_providers SET builtin_id='builtin-anyrouter',base_url='https://anyrouter.top' WHERE id='provider-1'",
        [],
    )
    .unwrap();
    checkin_repo::upsert_waf_cookies(
        &db,
        "provider-1",
        r#"{"cached":"cache-secret-sentinel"}"#,
        at("2020-01-01T00:00:00Z"),
        at("2020-01-01T00:01:00Z"),
    )
    .unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let handle = open(cx, &owner, root.path());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-checkin", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("checkin-all").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("checkin-tab-providers", cx);
        window.render_frame(cx);
        assert!(window.find("checkin-new-provider").bounds().size.width < px(250.));
        window.click("checkin-provider-info-0", cx);
        window.render_frame(cx);
        assert!(
            window
                .find("checkin-provider-status")
                .label()
                .unwrap()
                .contains("Missing or expired")
        );
        assert!(!labels(window).contains("cache-secret-sentinel"));
        window.click("checkin-provider-accounts-0", cx);
        window.render_frame(cx);
        assert!(window.try_find("checkin-account-1").is_some());
        window.remove_window();
    })
    .unwrap();
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM checkin_waf_cookies", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
    owner.shutdown();
}

#[path = "management_tests.rs"]
mod management;

#[path = "history_reader_tests.rs"]
mod history_reader;

#[path = "balance_tests.rs"]
mod balance_tests;
#[path = "history_tests.rs"]
pub(super) mod history_tests;

#[gpui_kit::test]
async fn metadata_only_save_preserves_a_redacted_name_without_key(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let original = "Desk token=synthetic-original-name";
    db.execute(
        "UPDATE checkin_accounts SET name=?1 WHERE id='measured'",
        [original],
    )
    .unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let handle = open(cx, &owner, root.path());
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, handle);
    cx.update_window(handle, |_, w, cx| {
        w.click("checkin-account-1", cx);
        w.render_frame(cx);
        w.click(("checkin-edit-account", 1usize), cx);
    })
    .unwrap();
    wait(cx, handle, |w| {
        w.try_find("checkin-credential-read-error").is_some()
    });
    cx.update_window(handle, |_, w, cx| {
        assert!(!labels(w).contains("synthetic-original-name"));
        w.click("checkin-editor-enabled", cx);
        w.render_frame(cx);
        w.click("checkin-save", cx);
    })
    .unwrap();
    wait(cx, handle, |w| w.try_find("checkin-editor").is_none());
    let row = checkin_repo::get_account_by_id(&db, "measured")
        .unwrap()
        .unwrap();
    assert!(!row.enabled);
    assert_eq!(row.name, original);
    assert!(!root.path().join("checkin-crypto/crypto.key").exists());
    cx.update_window(handle, |_, w, _| w.remove_window())
        .unwrap();
    owner.shutdown();
}
