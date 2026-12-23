use super::*;

fn open_configured_catalog(cx: &mut TestAppContext, h: gpui_kit::AnyWindowHandle) {
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("checkin-tab-providers")
            .is_some_and(|tab| tab.visible() && tab.disabled() != Some(true))
    });
    cx.update_window(h, |_, w, cx| w.click("checkin-tab-providers", cx))
        .unwrap();
    // 页签先于本机快照挂载，等已配站点和目录搜索框都就绪再交互。
    wait(cx, h, |w| {
        w.try_find("checkin-provider-address-0").is_some()
            && w.try_find("catalog-search")
                .is_some_and(|search| search.disabled() != Some(true))
    });
}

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
        crate::shell::open_destination(w, "nav-checkin", cx);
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
    let (h, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        crate::theme::init(cx);
        let options = gpui_kit::WindowOptions {
            window_bounds: Some(gpui_kit::WindowBounds::Windowed(
                gpui_kit::Bounds::centered(None, gpui_kit::size(px(960.), px(640.)), cx),
            )),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| CheckinView::new(services(&owner, root.path()), window, cx))
        })
        .unwrap()
    });
    cx.update(|cx| view.update(cx, |this, cx| this.refresh(cx)));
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
        // 弹窗打开期间背景页头刷新保持禁用，不再提供误导性的弹窗顶部刷新图标。
        assert_eq!(w.find("checkin-read").disabled(), Some(true));
        std::fs::rename(&path, &held).unwrap();
        std::fs::create_dir(&path).unwrap();
        view.update(cx, |this, cx| this.refresh(cx));
        w.render_frame(cx);
        assert!(w.try_find("checkin-status").is_some());
        assert_eq!(w.find("checkin-save").disabled(), Some(true));
        assert!(!labels(w).contains("Review the targets again"));
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("checkin-status")
            .is_some_and(|n| n.label().is_some_and(|l| l.contains("could not be read")))
            && w.try_find("checkin-modal-retry").is_some()
    });
    std::fs::remove_dir(&path).unwrap();
    std::fs::rename(&held, &path).unwrap();
    cx.update_window(h, |_, w, cx| {
        assert_eq!(w.find("checkin-save").disabled(), Some(true));
        assert!(!labels(w).contains("Review the targets again"));
        w.click("checkin-modal-retry", cx);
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
        crate::shell::open_destination(w, "nav-checkin", cx);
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
            "Search name, domain, alias or tag",
        ),
        (
            Preference::Dark,
            Language::Chinese,
            "搜索名称、域名、别名或标签",
        ),
        (
            Preference::Black,
            Language::English,
            "Search name, domain, alias or tag",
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
            crate::shell::open_destination(w, "nav-checkin", cx);
        })
        .unwrap();
        wait(cx, h, |w| w.try_find("checkin-absent").is_some());
        cx.update_window(h, |_, w, cx| {
            let visible = labels(w);
            assert!(visible.contains("Choose a provider → Add an account → First check-in"));
            let cards = ccr_checkin::builtin_providers::get_builtin_providers();
            let total = cards.len();
            let declared = cards.iter().filter(|p| p.supports_checkin).count();
            let issues = cards
                .iter()
                .filter(|p| p.supports_checkin && p.checkin_bugged)
                .count();
            let expected_issues =
                format!("{issues} known issue{}", if issues == 1 { "" } else { "s" });
            assert!(
                visible.contains(&format!("{total} providers"))
                    && visible.contains(&format!("{declared} declare check-in"))
                    && visible.contains(&expected_issues),
                "summary mismatch: {visible}"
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

#[gpui_kit::test]
fn onboarding_keeps_custom_provider_and_import_reachable_across_all_three_states(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();

    // 状态 1：无库
    let root_absent = tempfile::tempdir().unwrap();
    let h = open_size(cx, &owner, root_absent.path(), 960., 640.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        crate::shell::open_destination(w, "nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-absent").is_some());
    cx.update_window(h, |_, w, _| {
        assert!(w.find("checkin-import-config").visible());
        assert!(w.find("checkin-new-provider").visible());
        assert!(w.try_find("checkin-new-account").is_none());
        w.remove_window();
    })
    .unwrap();

    // 状态 2：空库无站点
    let root_empty = tempfile::tempdir().unwrap();
    {
        let conn = rusqlite::Connection::open(root_empty.path().join("checkin.db")).unwrap();
        let migrations = tempfile::tempdir().unwrap();
        database::migrations::run_all_migrations(&conn, migrations.path()).unwrap();
    }
    let h = open_size(cx, &owner, root_empty.path(), 960., 640.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        crate::shell::open_destination(w, "nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-empty").is_some());
    cx.update_window(h, |_, w, _| {
        assert!(w.find("checkin-import-config").visible());
        assert!(w.find("checkin-new-provider").visible());
        assert!(w.try_find("checkin-new-account").is_none());
        w.remove_window();
    })
    .unwrap();

    // 状态 3：有站无账户
    let root_providers = tempfile::tempdir().unwrap();
    drop(configured(
        root_providers.path(),
        &CheckinProvider::new("Fixture site".into(), "https://example.invalid".into()),
    ));
    let h = open_size(cx, &owner, root_providers.path(), 960., 640.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        crate::shell::open_destination(w, "nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-new-account").is_some());
    cx.update_window(h, |_, w, _| {
        let page = w.find("checkin-page").bounds();
        for id in [
            "checkin-import-config",
            "checkin-new-provider",
            "checkin-new-account",
        ] {
            let node = w.find(id);
            let b = node.bounds();
            assert!(node.visible(), "{id} should be visible");
            assert!(
                b.origin.x >= page.origin.x && b.right() <= page.right(),
                "{id}: {b:?} outside {page:?}"
            );
        }
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn search_matches_aliases_tags_description_and_stacks_with_dialect_and_state_filters(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let db = configured(
        root.path(),
        &CheckinProvider::new("AnyRouter".into(), "https://anyrouter.top".into()),
    );
    let anyrouter = checkin_repo::get_all_providers(&db)
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    let mut account = CheckinAccount::new(anyrouter.id, "Main".into(), "enc".into(), String::new());
    account.enabled = true;
    checkin_repo::insert_account(&db, &account).unwrap();

    let h = open_size(cx, &owner, root.path(), 1280., 800.);
    open_configured_catalog(cx, h);
    cx.update_window(h, |_, w, cx| {
        assert!(w.try_find("catalog-summary").is_some());
        // 卡片诚实展示已配置关联账户数，且不重复渲染底栏同类提示文案。
        let card_node = w.find("catalog-builtin-anyrouter");
        let card_label = card_node.label().unwrap();
        assert!(card_label.contains("1 account"), "card_label={card_label}");
        assert!(
            !card_label.contains("Standard site") && !card_label.contains("WAF bypass"),
            "redundant hint in card_label={card_label}"
        );

        // 1. 按别名搜索（jarvis -> builtin-jarvisai）
        w.click("catalog-search", cx);
        w.input("jarvis", cx);
        w.render_frame(cx);
        assert!(w.try_find("catalog-builtin-jarvisai").is_some());
        assert!(w.try_find("catalog-builtin-anyrouter").is_none());

        // 2. 按标签搜索（GPT-6.1 Sol -> builtin-jarvisai）
        w.click("catalog-clear", cx);
        w.render_frame(cx);
        w.click("catalog-search", cx);
        w.input("GPT-6.1 Sol", cx);
        w.render_frame(cx);
        assert!(w.try_find("catalog-builtin-jarvisai").is_some());
        assert!(w.try_find("catalog-builtin-anyrouter").is_none());

        // 3. 按描述搜索
        w.click("catalog-clear", cx);
        w.render_frame(cx);
        w.click("catalog-search", cx);
        w.input("支持多模型，需要 WAF 验证", cx);
        w.render_frame(cx);
        assert!(w.try_find("catalog-builtin-anyrouter").is_some());

        // 4. 协议方言筛选（wong -> builtin-wzw）
        w.click("catalog-clear", cx);
        w.render_frame(cx);
        w.click("catalog-dialect-wong", cx);
        w.render_frame(cx);
        assert!(w.try_find("catalog-builtin-wzw").is_some());
        assert!(w.try_find("catalog-builtin-anyrouter").is_none());

        // 5. 已配置快速筛选（仅 builtin-anyrouter）
        w.click("catalog-clear", cx);
        w.render_frame(cx);
        w.click("catalog-filter-configured", cx);
        w.render_frame(cx);
        assert!(w.try_find("catalog-builtin-anyrouter").is_some());
        assert!(w.try_find("catalog-builtin-jarvisai").is_none());

        // 6. 一键清除恢复完整目录
        w.click("catalog-clear", cx);
        w.render_frame(cx);
        assert!(w.try_find("catalog-builtin-jarvisai").is_some());
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn favorites_pin_providers_switch_grid_table_and_persist_to_preferences(cx: &mut TestAppContext) {
    use crate::runtime::preferences::{CheckinCatalogView, DesktopPreferences};
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let h = open_size(cx, &owner, root.path(), 1280., 800.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        crate::shell::open_destination(w, "nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("catalog-summary").is_some());
    cx.update_window(h, |_, w, cx| {
        // 先筛到靠后的 builtin-wzw 并收藏，清除筛选后验证它自动置顶至 builtin-anyrouter 之上。
        let before_y = w.find("catalog-builtin-anyrouter").bounds().origin.y;
        w.click("catalog-dialect-wong", cx);
        w.render_frame(cx);
        w.click("catalog-fav-builtin-wzw", cx);
        w.render_frame(cx);
        w.click("catalog-clear", cx);
        w.render_frame(cx);
        assert!(
            w.find("catalog-builtin-wzw").bounds().origin.y <= before_y,
            "favorite site should pin to top"
        );
        // 开启收藏筛选只留 builtin-wzw。
        w.click("catalog-filter-favorites", cx);
        w.render_frame(cx);
        assert!(w.try_find("catalog-builtin-wzw").is_some());
        assert!(w.try_find("catalog-builtin-anyrouter").is_none());
        // 切换表格视图。
        w.click("catalog-view-table", cx);
        w.render_frame(cx);
        assert!(w.try_find("catalog-table").is_some());
        assert!(w.try_find("catalog-row-builtin-wzw").is_some());
        w.remove_window();
    })
    .unwrap();

    // 以已保存的偏好重新开窗，验证收藏与表格视图生效（偏好持久化恢复）。
    let reloaded = DesktopPreferences {
        checkin_favorites: vec!["builtin-wzw".into()],
        checkin_catalog_view: CheckinCatalogView::Table,
        ..DesktopPreferences::default()
    };
    let h2 = open_preferences(cx, services(&owner, root.path()), 960., 640., reloaded);
    cx.update_window(h2, |_, w, cx| {
        w.render_frame(cx);
        crate::shell::open_destination(w, "nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h2, |w| w.try_find("catalog-table").is_some());
    cx.update_window(h2, |_, w, _| {
        let page = w.find("checkin-page").bounds();
        let table = w.find("catalog-table").bounds();
        assert!(
            table.origin.x >= page.origin.x && table.right() <= page.right(),
            "narrow table overflow: table={table:?} page={page:?}"
        );
        let first_y = w.find("catalog-row-builtin-wzw").bounds().origin.y;
        let second_y = w.find("catalog-row-builtin-anyrouter").bounds().origin.y;
        assert!(first_y < second_y, "persisted favorite must stay pinned");
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn catalog_detail_drawer_shows_metadata_unchecked_probe_and_restores_focus_and_filters(
    cx: &mut TestAppContext,
) {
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
    cx.update_window(h, |_, w, cx| {
        w.click("catalog-search", cx);
        w.input("jarvis", cx);
        w.render_frame(cx);
        w.click("catalog-detail-builtin-jarvisai", cx);
        w.render_frame(cx);
        assert!(w.try_find("catalog-drawer").is_some());
        let drawer_text = labels(w);
        assert!(drawer_text.contains("Sub2API"), "missing dialect");
        assert!(
            drawer_text.contains("panxunying/anyrouter-auto-checkin"),
            "missing source_repo"
        );
        assert!(drawer_text.contains("Active"), "missing maintenance status");
        assert!(
            w.try_find("catalog-drawer-kv-checkin-status").is_some(),
            "missing checkin_status_path field"
        );
        assert!(
            w.find("catalog-drawer-probe")
                .label()
                .unwrap()
                .contains("Unchecked"),
            "probe slot must honestly say Unchecked"
        );
        assert!(w.try_find("catalog-drawer-action").is_some());
        // 按 Escape 关闭抽屉，恢复原筛选与入口焦点。
        w.press("escape", cx);
        w.render_frame(cx);
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert!(w.try_find("catalog-drawer").is_none());
        assert!(w.try_find("catalog-builtin-jarvisai").is_some());
        assert!(w.try_find("catalog-builtin-anyrouter").is_none());
        assert_eq!(
            w.find("catalog-detail-builtin-jarvisai").focused(),
            Some(true)
        );
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

struct CapturedCatalogRequest {
    method: String,
    path: String,
    headers: std::collections::HashMap<String, String>,
}

struct CatalogLoopbackServer {
    base_url: String,
    requests: Arc<std::sync::Mutex<Vec<CapturedCatalogRequest>>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl CatalogLoopbackServer {
    fn spawn<F>(handler: F) -> Self
    where
        F: Fn(&str) -> (u16, &'static str, String) + Send + Sync + 'static,
    {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::Ordering;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reqs_bg = Arc::clone(&requests);
        let stop_bg = Arc::clone(&stop);
        let handler = Arc::new(handler);

        let handle = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stop_bg.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut socket) = stream else {
                    continue;
                };
                let reqs = Arc::clone(&reqs_bg);
                let handler = Arc::clone(&handler);
                std::thread::spawn(move || {
                    let mut buf = [0u8; 4096];
                    let Ok(n) = socket.read(&mut buf) else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    let raw = String::from_utf8_lossy(&buf[..n]);
                    let mut lines = raw.split("\r\n");
                    let req_line = lines.next().unwrap_or_default();
                    let mut parts = req_line.split_whitespace();
                    let method = parts.next().unwrap_or_default().to_owned();
                    let path = parts.next().unwrap_or_default().to_owned();
                    let mut headers = std::collections::HashMap::new();
                    for line in lines {
                        if line.is_empty() {
                            break;
                        }
                        if let Some((k, v)) = line.split_once(':') {
                            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
                        }
                    }
                    reqs.lock().unwrap().push(CapturedCatalogRequest {
                        method,
                        path: path.clone(),
                        headers,
                    });
                    let (status, content_type, body) = handler(&path);
                    let head = format!(
                        "HTTP/1.1 {status} Status\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = socket.write_all(head.as_bytes());
                    let _ = socket.write_all(body.as_bytes());
                });
            }
        });

        Self {
            base_url: format!("http://{addr}"),
            requests,
            stop,
            handle: Some(handle),
        }
    }

    fn hit_count(&self) -> usize {
        self.requests.lock().unwrap().len()
    }

    fn clear_requests(&self) {
        self.requests.lock().unwrap().clear();
    }

    fn assert_get_only_and_no_credentials(&self) {
        let reqs = self.requests.lock().unwrap();
        for req in reqs.iter() {
            assert_eq!(req.method, "GET", "non-GET request captured: {}", req.path);
            assert!(
                !req.headers.contains_key("cookie"),
                "Cookie header leaked on {}",
                req.path
            );
            assert!(
                !req.headers.contains_key("authorization"),
                "Authorization header leaked on {}",
                req.path
            );
        }
    }
}

impl Drop for CatalogLoopbackServer {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(self.base_url.trim_start_matches("http://"));
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn open_checkin_view_with_controller(
    cx: &mut TestAppContext,
    services: Services,
    controller: crate::runtime::checkin::catalog_sources::CatalogSourcesController,
    width: f32,
    height: f32,
) -> (gpui_kit::AnyWindowHandle, gpui_kit::Entity<CheckinView>) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::init(cx);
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
                cx.new(|cx| {
                    let mut view = CheckinView::new(services, window, cx);
                    view.set_catalog_sources_controller(controller, cx);
                    view.refresh(cx);
                    view
                })
            },
        )
        .unwrap()
    })
}

fn catalog_provider_json(
    id: &str,
    name: &str,
    desc: &str,
    domain: &str,
    base_url: &str,
    status_path: &str,
    maintenance_status: &str,
) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "name": name,
        "description": desc,
        "domain": domain,
        "icon": "🌐",
        "bizCategory": "community",
        "sourceRepo": "community/loopback-fixture",
        "catalogUpdatedAt": "2026-12-19",
        "maintenanceStatus": maintenance_status,
        "checkin": {
            "baseUrl": base_url,
            "checkinPath": "/api/user/checkin",
            "dialect": "newapi_v1",
            "statusPath": status_path,
            "balancePath": "/api/user/self",
            "userInfoPath": "/api/user/self",
            "authHeader": "Authorization",
            "authPrefix": "Bearer",
            "supportsCheckin": true,
            "requiresWafBypass": false,
            "requiresCfClearance": false,
            "checkinBugged": false
        }
    })
}

#[gpui_kit::test]
fn catalog_sync_manual_only_merges_layered_sources_and_preserves_cache_on_failure(
    cx: &mut TestAppContext,
) {
    use crate::runtime::checkin::catalog_sources::CatalogSourcesController;
    use std::sync::atomic::{AtomicBool, Ordering};

    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let sources_root = tempfile::tempdir().unwrap();
    let db = configured(
        root.path(),
        &CheckinProvider::new("AnyRouter".into(), "https://anyrouter.top".into()),
    );

    let fail_sync = Arc::new(AtomicBool::new(false));
    let fail_flag = Arc::clone(&fail_sync);
    let server_url_holder = Arc::new(std::sync::Mutex::new(String::new()));
    let server_url_bg = Arc::clone(&server_url_holder);
    let server = CatalogLoopbackServer::spawn(move |path| {
        if path != "/catalog.json" {
            return (404, "text/plain", "not found".to_owned());
        }
        if fail_flag.load(Ordering::SeqCst) {
            return (500, "text/plain", "internal server error".to_owned());
        }
        let base = server_url_bg.lock().unwrap().clone();
        let body = serde_json::json!({
            "schemaVersion": 1,
            "catalogUpdatedAt": "2026-12-19",
            "catalogSource": "loopback/mirror",
            "providers": [
                catalog_provider_json(
                    "builtin-custom-loopback-site",
                    "Loopback Remote Site",
                    "remote only preview entry",
                    "remote.invalid",
                    &base,
                    "/ok",
                    "active"
                ),
                catalog_provider_json(
                    "builtin-anyrouter",
                    "AnyRouter",
                    "remote override anyrouter",
                    "anyrouter.top",
                    "https://anyrouter.top",
                    "/api/status",
                    "degraded"
                ),
                catalog_provider_json(
                    "builtin-jarvisai",
                    "Jarvis AI",
                    "remote override jarvis",
                    "jarvisai.invalid",
                    "https://jarvisai.invalid",
                    "/api/status",
                    "active"
                )
            ]
        })
        .to_string();
        (200, "application/json", body)
    });
    *server_url_holder.lock().unwrap() = server.base_url.clone();

    let controller = CatalogSourcesController::new(sources_root.path().to_path_buf())
        .with_loopback(true)
        .with_sync_timeout(Duration::from_secs(3));
    let (h, _view) = open_checkin_view_with_controller(
        cx,
        services(&owner, root.path()),
        controller.clone(),
        1280.,
        800.,
    );

    // 1. 打开、切页、搜索、筛选全程零联网请求
    wait(cx, h, |w| w.try_find("catalog-summary").is_some());
    cx.update_window(h, |_, w, cx| {
        w.click("catalog-search", cx);
        w.input("jarvis", cx);
        w.render_frame(cx);
        w.click("catalog-clear", cx);
        w.render_frame(cx);
        assert_eq!(server.hit_count(), 0);

        // 2. 打开目录源面板：官方源不可删除，非法 URL 与 userinfo 均被拒绝
        w.click("catalog-sources-toggle", cx);
        w.render_frame(cx);
        assert!(w.try_find("catalog-sources-panel").is_some());
        assert!(w.try_find("catalog-source-remove-official").is_none());

        w.click("catalog-source-name-input", cx);
        w.input("Bad HTTP", cx);
        w.click("catalog-source-url-input", cx);
        w.input("http://insecure.invalid/catalog.json", cx);
        w.click("catalog-source-add-btn", cx);
        w.render_frame(cx);
        assert!(w.try_find("catalog-source-error").is_some());
        assert_eq!(server.hit_count(), 0);

        w.click("catalog-source-url-input", cx);
        w.press("ctrl-a", cx);
        w.press("backspace", cx);
        w.input("https://user:pass@example.invalid/catalog.json", cx);
        w.click("catalog-source-add-btn", cx);
        w.render_frame(cx);
        assert!(w.try_find("catalog-source-error").is_some());
        assert_eq!(server.hit_count(), 0);
    })
    .unwrap();

    // 3. 添加合法自定义源并停用官方源（确保零外部联网）
    let custom_url = format!("{}/catalog.json", server.base_url);
    cx.update_window(h, |_, w, cx| {
        w.click("catalog-source-name-input", cx);
        w.press("ctrl-a", cx);
        w.press("backspace", cx);
        w.input("Loopback Mirror", cx);
        w.click("catalog-source-url-input", cx);
        w.press("ctrl-a", cx);
        w.press("backspace", cx);
        w.input(&custom_url, cx);
        w.click("catalog-source-add-btn", cx);
        w.render_frame(cx);
        assert!(w.try_find("catalog-source-error").is_none());
        assert_eq!(server.hit_count(), 0);

        w.click("catalog-source-toggle-official", cx);
        w.render_frame(cx);
        assert_eq!(server.hit_count(), 0);
    })
    .unwrap();

    let custom_id = controller
        .snapshot()
        .sources
        .into_iter()
        .find(|s| !s.is_official)
        .unwrap()
        .id;

    // 4. 手动触发同步成功 -> 分层合并 Local > CustomCache > Builtin
    cx.update_window(h, |_, w, cx| {
        w.click("catalog-sync-btn", cx);
        w.render_frame(cx);
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("catalog-sync-status")
            .is_some_and(|n| n.label().is_some_and(|s| s.contains("Synced 1/1")))
    });
    server.assert_get_only_and_no_credentials();
    assert_eq!(server.hit_count(), 1);

    cx.update_window(h, |_, w, cx| {
        assert!(w.try_find("catalog-builtin-custom-loopback-site").is_some());
        assert!(
            w.find("catalog-action-builtin-custom-loopback-site")
                .label()
                .unwrap()
                .contains("Preview only")
        );
        // 收起目录源面板后核查合并卡片与详情抽屉来源优先级
        w.click("catalog-sources-close", cx);
        w.render_frame(cx);
        assert!(w.try_find("catalog-sources-panel").is_none());

        // 未本地配置的 builtin-jarvisai 使用自定义缓存来源
        w.click("catalog-search", cx);
        w.input("jarvis", cx);
        w.render_frame(cx);
        w.click("catalog-detail-builtin-jarvisai", cx);
        w.render_frame(cx);
        assert!(
            w.find("catalog-drawer-origin")
                .label()
                .unwrap()
                .contains("Custom source cache")
        );
        w.press("escape", cx);
        w.render_frame(cx);

        // 本地已配置的 builtin-anyrouter 仍以 Local 优先
        w.click("catalog-clear", cx);
        w.render_frame(cx);
        w.click("catalog-search", cx);
        w.input("anyrouter", cx);
        w.render_frame(cx);
        w.click("catalog-detail-builtin-anyrouter", cx);
        w.render_frame(cx);
        assert!(
            w.find("catalog-drawer-origin")
                .label()
                .unwrap()
                .contains("Local configured")
        );
        w.press("escape", cx);
        w.render_frame(cx);
        w.click("catalog-clear", cx);
        w.render_frame(cx);
    })
    .unwrap();

    // 5. 后续同步失败（HTTP 500）-> 展示脱敏错误并保留旧有效缓存与内置目录
    fail_sync.store(true, Ordering::SeqCst);
    cx.update_window(h, |_, w, cx| {
        w.click("catalog-sync-btn", cx);
        w.render_frame(cx);
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("catalog-sync-status").is_some_and(|n| {
            n.label()
                .is_some_and(|s| s.contains("HTTP 500") && s.contains("Kept previous cache"))
        })
    });
    cx.update_window(h, |_, w, cx| {
        assert!(w.try_find("catalog-builtin-custom-loopback-site").is_some());
        assert!(w.try_find("catalog-builtin-anyrouter").is_some());

        // 6. 移除自定义源不影响本地已保存提供商
        w.click("catalog-sources-toggle", cx);
        w.render_frame(cx);
        w.click(format!("catalog-source-remove-{custom_id}"), cx);
        w.render_frame(cx);
        assert!(w.try_find("catalog-builtin-custom-loopback-site").is_none());
        assert!(w.try_find("catalog-builtin-anyrouter").is_some());
        w.remove_window();
    })
    .unwrap();
    let providers_after = checkin_repo::get_all_providers(&db).unwrap();
    assert_eq!(providers_after.len(), 1);
    assert_eq!(providers_after[0].name, "AnyRouter");

    // 7. 窄窗 960×640 下目录源面板不产生整窗横滚
    let (h_narrow, _view_narrow) = open_checkin_view_with_controller(
        cx,
        services(&owner, root.path()),
        controller,
        960.,
        640.,
    );
    wait(cx, h_narrow, |w| w.try_find("catalog-summary").is_some());
    cx.update_window(h_narrow, |_, w, cx| {
        w.click("catalog-sources-toggle", cx);
        w.render_frame(cx);
        let page = w.find("checkin-page").bounds();
        let panel = w.find("catalog-sources-panel").bounds();
        assert!(
            panel.origin.x >= page.origin.x && panel.right() <= page.right(),
            "sources panel overflow: panel={panel:?} page={page:?}"
        );
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn catalog_probe_shows_four_states_supports_single_probe_and_cancel(cx: &mut TestAppContext) {
    use crate::runtime::checkin::catalog_sources::CatalogSourcesController;
    use ccr_checkin::catalog_probe::CatalogProbeOptions;
    use std::sync::atomic::{AtomicBool, Ordering};

    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let sources_root = tempfile::tempdir().unwrap();

    let slow_started = Arc::new(AtomicBool::new(false));
    let release_slow = Arc::new(AtomicBool::new(false));
    let slow_started_bg = Arc::clone(&slow_started);
    let release_slow_bg = Arc::clone(&release_slow);
    let server_url_holder = Arc::new(std::sync::Mutex::new(String::new()));
    let server_url_bg = Arc::clone(&server_url_holder);

    let server = CatalogLoopbackServer::spawn(move |path| match path {
        "/catalog.json" => {
            let base = server_url_bg.lock().unwrap().clone();
            let body = serde_json::json!({
                "schemaVersion": 1,
                "catalogUpdatedAt": "2026-12-19",
                "catalogSource": "loopback/probe",
                "providers": [
                    catalog_provider_json(
                        "builtin-probe-single-ok",
                        "Probe Single OK",
                        "singleprobe",
                        "single.invalid",
                        &base,
                        "/ok",
                        "active"
                    ),
                    catalog_provider_json(
                        "builtin-probe-batch-ok",
                        "Probe Batch OK",
                        "batchprobe",
                        "batch-ok.invalid",
                        &base,
                        "/ok",
                        "active"
                    ),
                    catalog_provider_json(
                        "builtin-probe-batch-waf",
                        "Probe Batch WAF",
                        "batchprobe",
                        "batch-waf.invalid",
                        &base,
                        "/waf",
                        "active"
                    ),
                    catalog_provider_json(
                        "builtin-probe-batch-err",
                        "Probe Batch Err",
                        "batchprobe",
                        "batch-err.invalid",
                        &base,
                        "/err",
                        "degraded"
                    ),
                    catalog_provider_json(
                        "builtin-probe-untouched",
                        "Probe Untouched",
                        "untouched",
                        "untouched.invalid",
                        &base,
                        "/never",
                        "active"
                    ),
                    catalog_provider_json(
                        "builtin-probe-slow-1",
                        "Probe Slow 1",
                        "slowbatch",
                        "slow1.invalid",
                        &base,
                        "/slow-1",
                        "active"
                    ),
                    catalog_provider_json(
                        "builtin-probe-slow-2",
                        "Probe Slow 2",
                        "slowbatch",
                        "slow2.invalid",
                        &base,
                        "/slow-2",
                        "active"
                    )
                ]
            })
            .to_string();
            (200, "application/json", body)
        }
        "/ok" => (200, "application/json", r#"{"ok":true}"#.to_owned()),
        "/waf" => (
            403,
            "text/html",
            "<!DOCTYPE html><html>Just a moment cloudflare</html>".to_owned(),
        ),
        "/err" => (502, "text/plain", "bad gateway".to_owned()),
        "/slow-1" | "/slow-2" => {
            slow_started_bg.store(true, Ordering::SeqCst);
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            while !release_slow_bg.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            (200, "application/json", r#"{"ok":true}"#.to_owned())
        }
        _ => (404, "text/plain", "not found".to_owned()),
    });
    *server_url_holder.lock().unwrap() = server.base_url.clone();

    let controller = CatalogSourcesController::new(sources_root.path().to_path_buf())
        .with_loopback(true)
        .with_sync_timeout(Duration::from_secs(3))
        .with_probe_options(CatalogProbeOptions {
            max_concurrency: 1,
            timeout: Duration::from_secs(4),
            allow_loopback: true,
        });
    controller
        .set_source_enabled(ccr_checkin::catalog_sync::DEFAULT_OFFICIAL_SOURCE_ID, false)
        .unwrap();
    controller
        .add_custom_source("Probe Mirror", &format!("{}/catalog.json", server.base_url))
        .unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let sync_report = rt.block_on(controller.sync_all()).unwrap();
    assert!(
        sync_report.results.len() == 1 && sync_report.results[0].error.is_none(),
        "sync fixture failed: {sync_report:?}"
    );
    server.clear_requests();

    let (h, _view) = open_checkin_view_with_controller(
        cx,
        services(&owner, root.path()),
        controller,
        1280.,
        800.,
    );
    wait(cx, h, |w| w.try_find("catalog-summary").is_some());
    assert_eq!(server.hit_count(), 0);

    // 1. 抽屉单站探活：未检测 -> 在线（含 HTTP 状态码、延迟、UTC 时间戳）
    cx.update_window(h, |_, w, cx| {
        w.click("catalog-search", cx);
        w.input("singleprobe", cx);
        w.render_frame(cx);
        w.click("catalog-detail-builtin-probe-single-ok", cx);
        w.render_frame(cx);
        assert!(
            w.find("catalog-drawer-probe")
                .label()
                .unwrap()
                .contains("Unchecked")
        );
        w.click("catalog-drawer-probe-btn", cx);
        w.render_frame(cx);
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("catalog-drawer-probe")
            .is_some_and(|n| n.label().is_some_and(|s| s.contains("Online")))
    });
    cx.update_window(h, |_, w, cx| {
        let probe_label = w.find("catalog-drawer-probe").label().unwrap().to_owned();
        assert!(
            probe_label.contains("HTTP 200"),
            "probe_label={probe_label}"
        );
        assert!(probe_label.contains("ms"), "probe_label={probe_label}");
        assert!(probe_label.contains("UTC"), "probe_label={probe_label}");
        w.press("escape", cx);
        w.render_frame(cx);
    })
    .unwrap();

    // 2. 筛选批量探活：只探活当前筛选结果，同时展示在线 / 需人工验证 / 不可达 / 已跳过计数
    cx.update_window(h, |_, w, cx| {
        w.click("catalog-clear", cx);
        w.render_frame(cx);
        w.click("catalog-search", cx);
        w.input("batchprobe", cx);
        w.render_frame(cx);
        w.click("catalog-probe-filtered", cx);
        w.render_frame(cx);
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("catalog-probe-summary")
            .is_some_and(|n| n.label().is_some_and(|s| s.contains("Online 1")))
    });
    cx.update_window(h, |_, w, cx| {
        let summary = w.find("catalog-probe-summary").label().unwrap().to_owned();
        assert!(
            summary.contains("Online 1")
                && summary.contains("Needs verification 1")
                && summary.contains("Unreachable 1")
                && summary.contains("Skipped 0"),
            "summary={summary}"
        );
        assert_eq!(
            w.find("catalog-probe-builtin-probe-batch-ok").label(),
            Some("Online")
        );
        assert_eq!(
            w.find("catalog-probe-builtin-probe-batch-waf").label(),
            Some("Needs verification")
        );
        assert_eq!(
            w.find("catalog-probe-builtin-probe-batch-err").label(),
            Some("Unreachable")
        );

        w.click("catalog-detail-builtin-probe-batch-waf", cx);
        w.render_frame(cx);
        let waf_label = w.find("catalog-drawer-probe").label().unwrap().to_owned();
        assert!(
            waf_label.contains("Needs verification") && waf_label.contains("HTTP 403"),
            "waf_label={waf_label}"
        );
        w.press("escape", cx);
        w.render_frame(cx);

        // 未检测站点保持诚实「Unchecked」
        w.click("catalog-clear", cx);
        w.render_frame(cx);
        w.click("catalog-search", cx);
        w.input("untouched", cx);
        w.render_frame(cx);
        w.click("catalog-detail-builtin-probe-untouched", cx);
        w.render_frame(cx);
        assert!(
            w.find("catalog-drawer-probe")
                .label()
                .unwrap()
                .contains("Unchecked")
        );
        w.press("escape", cx);
        w.render_frame(cx);
    })
    .unwrap();

    // 3. 中途取消批量探活：显示 Cancelled/Skipped 且不覆盖既有 Online 结果
    cx.update_window(h, |_, w, cx| {
        w.click("catalog-clear", cx);
        w.render_frame(cx);
        w.click("catalog-search", cx);
        w.input("slowbatch", cx);
        w.render_frame(cx);
        w.click("catalog-probe-filtered", cx);
        w.render_frame(cx);
    })
    .unwrap();
    let cancel_deadline = std::time::Instant::now() + Duration::from_secs(2);
    while !slow_started.load(Ordering::SeqCst) && std::time::Instant::now() < cancel_deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        slow_started.load(Ordering::SeqCst),
        "slow probe request never started"
    );
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("catalog-probe-cancel").is_some());
        w.click("catalog-probe-cancel", cx);
        w.render_frame(cx);
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("catalog-probe-summary")
            .is_some_and(|n| n.label().is_some_and(|s| s.contains("Cancelled")))
    });
    release_slow.store(true, Ordering::SeqCst);

    cx.update_window(h, |_, w, cx| {
        let summary = w.find("catalog-probe-summary").label().unwrap().to_owned();
        assert!(summary.contains("Skipped"), "summary={summary}");
        w.click("catalog-clear", cx);
        w.render_frame(cx);
        w.click("catalog-search", cx);
        w.input("batchprobe", cx);
        w.render_frame(cx);
        assert_eq!(
            w.find("catalog-probe-builtin-probe-batch-ok").label(),
            Some("Online")
        );
        w.remove_window();
    })
    .unwrap();

    server.assert_get_only_and_no_credentials();
    owner.shutdown();
}

#[gpui_kit::test]
fn providers_and_catalog_support_bidirectional_locate_and_dialect_source_badges(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let mut provider = CheckinProvider::new("AnyRouter".into(), "https://anyrouter.top".into());
    provider.id = "anyrouter-local".into();
    provider.builtin_id = Some("builtin-anyrouter".into());
    drop(configured(root.path(), &provider));

    let h = open_size(cx, &owner, root.path(), 1280., 800.);
    open_configured_catalog(cx, h);
    cx.update_window(h, |_, w, cx| {
        assert_eq!(
            w.find("checkin-provider-dialect-0").label(),
            Some("New API v1")
        );
        assert_eq!(
            w.find("checkin-provider-origin-0").label(),
            Some("Catalog claim")
        );
        // 已配站点 -> 在目录中查看 -> 目录项高亮并过滤
        w.click("checkin-provider-in-catalog-0", cx);
        w.render_frame(cx);
        assert!(
            w.try_find("catalog-highlight-bar-builtin-anyrouter")
                .is_some(),
            "catalog card should highlight when jumped from provider row"
        );
        assert!(
            w.try_find("catalog-locate-provider-builtin-anyrouter")
                .is_some()
        );
        // 切换至表格视图同样保留高亮竖条与定位按钮
        w.click("catalog-view-table", cx);
        w.render_frame(cx);
        assert!(
            w.try_find("catalog-row-highlight-bar-builtin-anyrouter")
                .is_some()
        );
        // 目录项 -> 定位已配站点 -> 上方已配卡片高亮并清除目录高亮
        w.click("catalog-locate-provider-builtin-anyrouter", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-provider-highlight-bar-0").is_some());
        assert!(
            w.try_find("catalog-row-highlight-bar-builtin-anyrouter")
                .is_none()
        );
        let page = w.find("checkin-page").bounds();
        assert!(w.find("checkin-provider-card-0").bounds().right() <= page.right());
        assert!(w.find("catalog-table").bounds().right() <= page.right());
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[path = "profile_draft_tests.rs"]
mod profile_draft_tests;
