use super::*;

pub(super) fn configured(
    root: &std::path::Path,
    provider: &CheckinProvider,
) -> rusqlite::Connection {
    let conn = rusqlite::Connection::open(root.join("checkin.db")).unwrap();
    let migrations = tempfile::tempdir().unwrap();
    database::migrations::run_all_migrations(&conn, migrations.path()).unwrap();
    checkin_repo::insert_provider(&conn, provider).unwrap();
    conn
}

#[gpui_kit::test]
fn keyboard_catalog_add_reloads_and_continues_with_selected_provider(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let db = configured(
        root.path(),
        &CheckinProvider::new("Other provider".into(), "https://example.invalid".into()),
    );
    let h = open_size(cx, &owner, root.path(), 960., 640.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-new-account").is_some());
    let action = "catalog-action-builtin-anyrouter";
    cx.update_window(h, |_, w, cx| {
        w.click("catalog-search", cx);
        w.input("anyrouter", cx);
        w.render_frame(cx);
        w.press("tab", cx);
        w.render_frame(cx);
        assert_eq!(w.find(action).focused(), Some(true));
        w.press("enter", cx);
        w.render_frame(cx);
        w.click("catalog-filter-cdk", cx);
        w.render_frame(cx);
        assert!(w.try_find(action).is_some());
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-editor").is_some());
    assert!(!root.path().join("checkin-crypto").exists());
    cx.update_window(h, |_, w, cx| {
        assert!(
            w.find("checkin-enrollment-target")
                .label()
                .unwrap()
                .contains("https://anyrouter.top")
        );
        w.press("escape", cx);
        w.render_frame(cx);
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert!(
            w.find("catalog-builtin-anyrouter")
                .label()
                .unwrap()
                .contains("Configured")
        );
        assert_eq!(w.find(action).focused(), Some(true));
        assert!(w.try_find("catalog-builtin-agentrouter").is_none());
        w.press("enter", cx);
        w.render_frame(cx);
        w.click("enroll-cookie", cx);
        w.render_frame(cx);
        w.input("First account", cx);
        w.press("tab", cx);
        w.input("fixture-only-cookie", cx);
        assert!(w.try_find("checkin-save").is_none());
        w.click("enroll-skip", cx);
        w.render_frame(cx);
        assert!(labels(w).contains("Not verified"));
        assert!(!labels(w).contains("fixture-only-cookie"));
        assert!(w.find("checkin-save").visible());
        assert!(checkin_repo::get_all_accounts(&db).unwrap().is_empty());
        assert!(!root.path().join("checkin-crypto").exists());
        w.click("checkin-save", cx);
        w.click("checkin-save", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-detail").is_some());
    let rows = checkin_repo::get_all_providers(&db).unwrap();
    assert_eq!(rows.len(), 2);
    let target = rows
        .iter()
        .find(|row| row.builtin_id.as_deref() == Some("builtin-anyrouter"))
        .unwrap();
    let accounts = checkin_repo::get_all_accounts(&db).unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].provider_id, target.id);
    assert!(accounts[0].last_checkin_at.is_none());
    assert!(
        !accounts[0]
            .cookies_json_encrypted
            .contains("fixture-only-cookie")
    );
    cx.update_window(h, |_, w, cx| {
        assert!(labels(w).contains("Not verified"));
        assert!(!labels(w).contains("fixture-only-cookie"));
        w.click("checkin-back", cx);
        w.render_frame(cx);
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert_eq!(w.find("checkin-account-0").focused(), Some(true));
        assert!(w.find("checkin-account-0").visible());
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn legacy_catalog_identity_is_read_only_and_wrong_endpoint_cannot_continue(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let db = configured(
        root.path(),
        &CheckinProvider::new("Renamed".into(), "https://anyrouter.top/".into()),
    );
    let mut changed = CheckinProvider::new(
        "Different".into(),
        "https://other.invalid/token-sentinel".into(),
    );
    changed.builtin_id = Some("builtin-agentrouter".into());
    checkin_repo::insert_provider(&db, &changed).unwrap();
    let h = open(cx, &owner, root.path());
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-new-account").is_some());
    cx.update_window(h, |_, w, cx| {
        assert!(
            w.find("catalog-builtin-agentrouter")
                .label()
                .unwrap()
                .contains("Review saved address")
        );
        assert!(!labels(w).contains("token-sentinel"));
        assert!(labels(w).contains("https://other.invalid"));
        w.click("checkin-new-account", cx);
        w.render_frame(cx);
        let selected = w.find("checkin-enrollment-target");
        assert!(selected.label().unwrap().contains("https://anyrouter.top"));
        assert!(!labels(w).contains("token-sentinel"));
        w.press("escape", cx);
        w.render_frame(cx);
        w.click("catalog-action-builtin-anyrouter", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-editor").is_some());
        w.press("escape", cx);
        w.render_frame(cx);
        w.click("catalog-review-builtin-agentrouter", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-provider-status").is_some());
        assert!(labels(w).contains("https://other.invalid"));
        assert!(!labels(w).contains("token-sentinel"));
        w.remove_window();
    })
    .unwrap();
    let rows = checkin_repo::get_all_providers(&db).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .any(|p| p.name == "Renamed" && p.builtin_id.is_none())
    );
    assert!(!root.path().join("checkin-crypto").exists());
    owner.shutdown();
}

#[gpui_kit::test]
fn switching_provider_discards_session_cookie_json_and_api_user(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let db = configured(
        root.path(),
        &CheckinProvider::new("First".into(), "https://first.invalid".into()),
    );
    let second = CheckinProvider::new("Second".into(), "https://second.invalid".into());
    checkin_repo::insert_provider(&db, &second).unwrap();
    let h = open(cx, &owner, root.path());
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-new-account").is_some());
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-new-account", cx);
        w.render_frame(cx);
        w.click(("checkin-provider-choice", 0usize), cx);
        w.render_frame(cx);
        w.click("enroll-cookie", cx);
        w.render_frame(cx);
        w.input("Account", cx);
        w.press("tab", cx);
        w.input("first-cookie", cx);
        w.press("tab", cx);
        w.input("api-user-first", cx);
        w.click("checkin-advanced-cookies", cx);
        w.render_frame(cx);
        w.click("enroll-back", cx);
        w.render_frame(cx);
        w.click("enroll-back", cx);
        w.render_frame(cx);
        w.click(("checkin-provider-choice", 1usize), cx);
        w.render_frame(cx);
        assert!(
            w.find("checkin-enrollment-target")
                .label()
                .unwrap()
                .contains("second.invalid")
        );
        w.click("enroll-cookie", cx);
        w.render_frame(cx);
        w.click("enroll-skip", cx);
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("checkin-detail").is_some()
            || (w.try_find("checkin-status").is_none() && labels(w).contains("required fields"))
    });
    assert!(checkin_repo::get_all_accounts(&db).unwrap().is_empty());
    assert!(!root.path().join("checkin-crypto").exists());
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-input-1", cx);
        w.input(r#"{"session":"second-cookie"}"#, cx);
        w.click("enroll-skip", cx);
        w.render_frame(cx);
        w.click("checkin-save", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-detail").is_some());
    let accounts = checkin_repo::get_all_accounts(&db).unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].provider_id, second.id);
    assert!(accounts[0].api_user.is_empty());
    cx.update_window(h, |_, w, _| w.remove_window()).unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn enrollment_waits_for_a_verified_snapshot_before_reporting_changes(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("checkin.db");
    let held = root.path().join("held.db");
    drop(configured(
        root.path(),
        &CheckinProvider::new("Renamed".into(), "https://anyrouter.top".into()),
    ));
    let h = open_size(cx, &owner, root.path(), 960., 640.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("catalog-summary").is_some());
    cx.update_window(h, |_, w, cx| {
        w.click("catalog-action-builtin-anyrouter", cx);
        w.render_frame(cx);
        assert!(w.try_find("enroll-cookie").is_none());
        assert!(w.find("enroll-browser-guide").visible());
        w.input("Test account", cx);
        w.press("tab", cx);
        w.input("synthetic-session-359", cx);
        w.click("enroll-skip", cx);
        w.render_frame(cx);
        assert_ne!(w.find("checkin-save").disabled(), Some(true));
        std::fs::rename(&path, &held).unwrap();
        std::fs::create_dir(&path).unwrap();
        w.click("checkin-read", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-status").is_some());
        assert_eq!(w.find("checkin-save").disabled(), Some(true));
        assert!(!labels(w).contains("Review the targets again"));
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("checkin-status")
            .is_some_and(|n| n.label().is_some_and(|l| l.contains("could not be read")))
    });
    std::fs::remove_dir(&path).unwrap();
    std::fs::rename(&held, &path).unwrap();
    cx.update_window(h, |_, w, cx| {
        assert_eq!(w.find("checkin-save").disabled(), Some(true));
        assert!(!labels(w).contains("Review the targets again"));
        w.click("checkin-read", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-status").is_none());
    cx.update_window(h, |_, w, _| {
        assert_ne!(w.find("checkin-save").disabled(), Some(true));
        assert!(
            w.find("checkin-enrollment-target")
                .label()
                .unwrap()
                .contains("https://anyrouter.top")
        );
        w.remove_window();
    })
    .unwrap();
    assert!(!root.path().join("checkin-crypto").exists());
    owner.shutdown();
}

#[gpui_kit::test]
fn stale_enrollment_cannot_bind_a_cookie_to_a_replaced_address(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let db = configured(
        root.path(),
        &CheckinProvider::new("Renamed".into(), "https://anyrouter.top".into()),
    );
    let h = open_size(cx, &owner, root.path(), 960., 640.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("catalog-summary").is_some());
    cx.update_window(h, |_, w, cx| {
        w.click("catalog-action-builtin-anyrouter", cx);
        w.render_frame(cx);
        assert!(
            w.find("checkin-enrollment-target")
                .label()
                .unwrap()
                .contains("https://anyrouter.top")
        );
        assert!(w.try_find("enroll-cookie").is_none());
        assert!(w.find("enroll-browser-guide").visible());
        w.input("Test account", cx);
        w.press("tab", cx);
        w.input("synthetic-session-359", cx);
        w.click("enroll-skip", cx);
        w.render_frame(cx);
        db.execute(
            "UPDATE checkin_providers SET base_url='https://changed.invalid/hidden-359'",
            [],
        )
        .unwrap();
        w.click("checkin-save", cx);
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("checkin-status").is_none() && labels(w).contains("Review the targets again")
    });
    cx.update_window(h, |_, w, cx| {
        assert!(!labels(w).contains("synthetic-session-359"));
        assert!(!labels(w).contains("hidden-359"));
        w.click("checkin-save", cx);
        w.render_frame(cx);
        w.click("checkin-cancel-edit", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-editor").is_none());
        w.remove_window();
    })
    .unwrap();
    assert!(checkin_repo::get_all_accounts(&db).unwrap().is_empty());
    assert!(!root.path().join("checkin-crypto").exists());
    owner.shutdown();
}

#[gpui_kit::test]
fn conflicting_catalog_claims_require_review_before_enrollment(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let db = configured(
        root.path(),
        &CheckinProvider::new("AnyRouter".into(), "https://agentrouter.org/".into()),
    );
    let h = open(cx, &owner, root.path());
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("catalog-summary").is_some());
    cx.update_window(h, |_, w, cx| {
        for id in ["builtin-anyrouter", "builtin-agentrouter"] {
            assert!(
                w.find(format!("catalog-{id}"))
                    .label()
                    .unwrap()
                    .contains("Review saved address")
            );
            assert!(w.try_find(format!("catalog-action-{id}")).is_none());
        }
        w.click("checkin-new-account", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-editor").is_none());
        checkin_repo::insert_provider(
            &db,
            &CheckinProvider::new("Second".into(), "https://agentrouter.org".into()),
        )
        .unwrap();
        w.click("checkin-read", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("catalog-summary").is_some());
    cx.update_window(h, |_, w, _| {
        assert!(
            w.find("catalog-builtin-agentrouter")
                .label()
                .unwrap()
                .contains("Multiple saved providers")
        );
        assert!(w.try_find("catalog-action-builtin-agentrouter").is_none());
        w.remove_window();
    })
    .unwrap();
    assert!(checkin_repo::get_all_accounts(&db).unwrap().is_empty());
    assert!(!root.path().join("checkin-crypto").exists());
    owner.shutdown();
}

#[gpui_kit::test]
fn blocked_first_write_allows_retry_without_replacing_an_occupied_path(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("checkin.db");
    let h = open(cx, &owner, root.path());
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("catalog-summary").is_some());
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-read", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-status").is_some());
        assert_eq!(
            w.find("checkin-tab-accounts").label(),
            Some("Check-in overview")
        );
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("catalog-summary").is_some());
    std::fs::create_dir(&path).unwrap();
    cx.update_window(h, |_, w, cx| {
        w.click("catalog-action-builtin-anyrouter", cx)
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("checkin-status")
            .is_some_and(|n| n.label().is_some_and(|l| l.contains("could not be read")))
    });
    assert!(path.is_dir());
    assert!(!root.path().join("checkin-crypto").exists());
    std::fs::remove_dir(&path).unwrap();
    cx.update_window(h, |_, w, cx| {
        assert!(w.try_find("checkin-editor").is_none());
        assert!(w.try_find("checkin-absent").is_none());
        w.click("checkin-read", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("catalog-summary").is_some());
    cx.update_window(h, |_, w, cx| {
        assert!(w.try_find("checkin-absent").is_some());
        assert!(labels(w).contains("The operation did not finish"));
        w.click("catalog-action-builtin-anyrouter", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-editor").is_some());
    cx.update_window(h, |_, w, _| {
        w.remove_window();
    })
    .unwrap();
    let db = rusqlite::Connection::open(&path).unwrap();
    assert_eq!(checkin_repo::get_all_providers(&db).unwrap().len(), 1);
    assert!(checkin_repo::get_all_accounts(&db).unwrap().is_empty());
    assert!(!root.path().join("checkin-crypto").exists());
    owner.shutdown();
}

#[gpui_kit::test]
fn large_text_keeps_the_directory_inside_the_narrow_reading_surface(cx: &mut TestAppContext) {
    use crate::{
        locales::Language,
        runtime::preferences::{DesktopPreferences, TypographyPreferences},
        theme::Preference,
    };
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    for (theme, language, prompt) in [
        (
            Preference::Light,
            Language::English,
            "Search name or domain",
        ),
        (Preference::Dark, Language::Chinese, "搜索名称或域名"),
        (
            Preference::Black,
            Language::English,
            "Search name or domain",
        ),
    ] {
        let prefs = DesktopPreferences {
            theme,
            language,
            typography: TypographyPreferences {
                ui_size: 20,
                ..Default::default()
            },
            ..Default::default()
        };
        let h = open_preferences(cx, services(&owner, root.path()), 960., 640., prefs);
        cx.update_window(h, |_, w, cx| {
            w.render_frame(cx);
            if !w.find("nav-checkin").visible() {
                w.scroll(
                    "shell-nav-routes",
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-240.))),
                    cx,
                );
                w.render_frame(cx);
            }
            w.click("nav-checkin", cx);
        })
        .unwrap();
        wait(cx, h, |w| w.try_find("catalog-summary").is_some());
        cx.update_window(h, |_, w, cx| {
            assert_eq!(w.find("catalog-search").label(), Some(prompt));
            let page = w.find("checkin-page").bounds();
            for id in [
                "catalog-search",
                "catalog-filter-verification",
                "catalog-builtin-anyrouter",
                "catalog-action-builtin-anyrouter",
                "checkin-tab-transfer",
                "checkin-import-config",
                "checkin-new-provider",
            ] {
                let b = w.find(id).bounds();
                assert!(
                    b.origin.x >= page.origin.x && b.right() <= page.right(),
                    "{id}: {b:?} outside {page:?}"
                );
            }
            for _ in 0..40 {
                if w.find("catalog-search").focused() == Some(true) {
                    break;
                }
                w.press("tab", cx);
                w.render_frame(cx);
            }
            w.input("agentrouter", cx);
            w.render_frame(cx);
            assert!(w.try_find("catalog-builtin-anyrouter").is_none());
            w.press("tab", cx);
            w.render_frame(cx);
            w.simulate_next_frame(cx);
            w.render_frame(cx);
            let add = w.find("catalog-action-builtin-agentrouter");
            assert_eq!(add.focused(), Some(true));
            assert!(add.visible(), "{:?} outside {page:?}", add.bounds());
            w.remove_window();
        })
        .unwrap();
    }
    assert!(!root.path().join("checkin.db").exists());
    owner.shutdown();
}

#[gpui_kit::test]
fn first_run_explores_declared_capabilities_without_creating_storage(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let mut columns = Vec::new();
    for (width, height) in [(960., 640.), (1920., 1080.)] {
        let h = open_size(cx, &owner, root.path(), width, height);
        cx.update_window(h, |_, w, cx| {
            w.render_frame(cx);
            w.click("nav-checkin", cx);
        })
        .unwrap();
        wait(cx, h, |w| w.try_find("checkin-absent").is_some());
        cx.update_window(h, |_, w, cx| {
            let visible = labels(w);
            assert!(visible.contains("Choose a provider → Add an account → First check-in"));
            assert!(
                visible.contains("23 providers")
                    && visible.contains("19 declare check-in")
                    && visible.contains("1 known issue")
            );
            assert!(w.find("catalog-builtin-anyrouter").visible());
            assert!(
                w.find("catalog-builtin-agentrouter")
                    .label()
                    .unwrap()
                    .contains("Known issue")
            );
            assert!(
                w.find("catalog-builtin-x666")
                    .label()
                    .unwrap()
                    .contains("CDK")
            );
            let cards = ccr_checkin::builtin_providers::get_builtin_providers();
            let top = w.find("catalog-builtin-anyrouter").bounds().origin.y;
            columns.push(
                cards
                    .iter()
                    .filter(|p| w.find(format!("catalog-{}", p.id)).bounds().origin.y == top)
                    .count(),
            );
            w.click("catalog-search", cx);
            w.input("AnYrOuTeR.ToP", cx);
            w.render_frame(cx);
            assert!(w.try_find("catalog-builtin-anyrouter").is_some());
            assert!(w.try_find("catalog-builtin-agentrouter").is_none());
            w.click("catalog-filter-cdk", cx);
            w.render_frame(cx);
            assert!(w.try_find("catalog-builtin-anyrouter").is_none());
            w.click("catalog-clear", cx);
            w.render_frame(cx);
            assert!(w.try_find("catalog-builtin-agentrouter").is_some());
            w.click("checkin-import-config", cx);
            w.render_frame(cx);
            assert!(w.try_find("checkin-transfer-path").is_some());
            w.remove_window();
        })
        .unwrap();
        assert!(!root.path().join("checkin.db").exists());
        assert!(!root.path().join("checkin-crypto").exists());
    }
    assert!(columns[0] > 0 && columns[1] > columns[0]);
    owner.shutdown();
}

#[gpui_kit::test]
fn catalog_grid_keeps_equal_column_widths_on_incomplete_last_row(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let h = open_size(cx, &owner, root.path(), 1280., 800.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("catalog-summary").is_some());
    cx.update_window(h, |_, w, _| {
        let providers = ccr_checkin::builtin_providers::get_builtin_providers();
        let first = w.find(format!("catalog-{}", providers[0].id)).bounds();
        let last = w
            .find(format!("catalog-{}", providers.last().unwrap().id))
            .bounds();
        assert!(
            (f32::from(first.size.width) - f32::from(last.size.width)).abs() <= 1.0,
            "last row card stretched: first={first:?} last={last:?}"
        );
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn provider_setup_opens_as_modal_preserving_catalog_and_focus(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    drop(configured(
        root.path(),
        &CheckinProvider::new("AnyRouter".into(), "https://anyrouter.top".into()),
    ));
    let h = open_size(cx, &owner, root.path(), 1280., 800.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("catalog-summary").is_some());
    let action = "catalog-action-builtin-anyrouter";
    cx.update_window(h, |_, w, cx| {
        let card_before = w.find("catalog-builtin-anyrouter").bounds();
        w.click(action, cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-modal-backdrop").is_some());
        assert!(w.try_find("checkin-modal-dialog").is_some());
        assert!(w.try_find("checkin-editor").is_some());
        // 底层目录卡片仍保持挂载在原位，不被整页替换。
        let card_during = w.find("catalog-builtin-anyrouter").bounds();
        assert_eq!(card_during.origin.y, card_before.origin.y);
        // Tab 焦点留在弹窗内，不泄漏回侧边栏。
        for _ in 0..8 {
            w.press("tab", cx);
            w.render_frame(cx);
            assert_ne!(w.find("nav-dashboard").focused(), Some(true));
        }
        w.press("escape", cx);
        w.render_frame(cx);
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-modal-dialog").is_none());
        assert_eq!(w.find(action).focused(), Some(true));
        // 点击关闭按钮同样退出弹窗。
        w.press("enter", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-modal-dialog").is_some());
        w.click("checkin-modal-close", cx);
        w.render_frame(cx);
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-modal-dialog").is_none());
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}
