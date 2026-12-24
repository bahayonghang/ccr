use super::*;

#[gpui_kit::test]
fn reloading_drops_the_selection_if_the_same_id_is_reassigned(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let owner = RuntimeOwner::new().unwrap();
    let h = open(cx, &owner, root.path());
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, h);
    wait(cx, h, |w| w.try_find("checkin-pick-measured").is_some());
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-pick-measured", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-selected-disable").is_some());
        let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
        db.execute(
            "UPDATE checkin_accounts SET created_at='2026-03-11T00:00:00Z' WHERE id='measured'",
            [],
        )
        .unwrap();
        w.click("checkin-read", cx);
        w.render_frame(cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-pick-measured").is_some());
    cx.update_window(h, |_, w, _| {
        assert!(w.try_find("checkin-selected-disable").is_none());
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn revalidate_site_before_a_confirmed_request_or_delete(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let service = services(&owner, root.path());
    let h = open_services(cx, service.clone(), 1280., 1100.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, h);
    wait(cx, h, |w| w.try_find("checkin-run-measured").is_some());
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-run-measured", cx);
        w.render_frame(cx);
        db.execute(
            "UPDATE checkin_providers SET base_url='https://changed.invalid'",
            [],
        )
        .unwrap();
        w.click("checkin-entry-confirm", cx);
    })
    .unwrap();
    wait(cx, h, |w| {
        // 后台结束时旧行仍可能可见，等待变更提示和刷新后的选择框同时出现。
        !service.checkin_operation_state().busy
            && w.try_find("checkin-run-measured").is_some()
            && w.try_find("checkin-pick-measured").is_some()
            && labels(w).contains("Review the targets again.")
    });
    assert_eq!(
        service.checkin_operation_state().result,
        Some(Err(crate::runtime::checkin::OperationError::TargetsChanged))
    );
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-pick-measured", cx);
        w.render_frame(cx);
        w.click("checkin-batch-delete", cx);
        w.render_frame(cx);
        std::fs::create_dir_all(root.path().join("checkin-crypto")).unwrap();
        std::fs::write(root.path().join("checkin-crypto/backups"), b"blocked").unwrap();
        w.click("checkin-tools-confirm", cx);
    })
    .unwrap();
    wait(cx, h, |w| labels(w).contains("Could not verify the backup"));
    assert_eq!(checkin_repo::get_all_accounts(&db).unwrap().len(), 2);
    assert!(!root.path().join("checkin-crypto/crypto.key").exists());
    cx.update_window(h, |_, w, _| w.remove_window()).unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn many_accounts_allow_keyboard_selection_and_return_to_scrolled_duplicate(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    {
        let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
        let tx = db.unchecked_transaction().unwrap();
        for i in 0..1100 {
            let mut row = CheckinAccount::new(
                "provider-1".into(),
                "Very long duplicate account".repeat(16),
                "secret-sentinel".into(),
                String::new(),
            );
            row.id = format!("bulk-{i:04}");
            row.created_at = at("2025-03-12T00:00:00Z") + chrono::Duration::seconds(i);
            checkin_repo::insert_account(&tx, &row).unwrap();
        }
        tx.commit().unwrap();
    }
    let owner = RuntimeOwner::new().unwrap();
    let h = open_size(cx, &owner, root.path(), 960., 640.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        crate::shell::open_destination(w, "nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, h);
    wait(cx, h, |w| w.try_find("checkin-account-0").is_some());
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-search", cx);
        w.input("duplicate", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-account-1099").is_none());
        let first = w.find("checkin-account-0").bounds();
        assert!(first.size.width > px(120.) && first.right() < px(960.));
        for _ in 0..16 {
            w.press("tab", cx);
            w.render_frame(cx);
            if w.find("checkin-pick-bulk-1099").focused() == Some(true) {
                break;
            }
        }
        assert_eq!(w.find("checkin-pick-bulk-1099").focused(), Some(true));
        w.press("space", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-selected-run").is_some());
        w.press("end", cx);
        w.render_frame(cx);
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert_eq!(w.find("checkin-account-1099").focused(), Some(true));
        w.press("shift-tab", cx);
        w.render_frame(cx);
        assert_eq!(w.find("checkin-pick-bulk-0000").focused(), Some(true));
        w.press("space", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-detail").is_none());
        w.press("tab", cx);
        w.render_frame(cx);
        w.press("enter", cx);
        w.render_frame(cx);
        assert!(
            w.find("checkin-detail")
                .label()
                .unwrap()
                .contains("bulk-0000")
        );
        assert!(w.try_find("checkin-account-1099").is_none());
        w.click("checkin-back", cx);
        w.render_frame(cx);
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert_eq!(w.find("checkin-account-1099").focused(), Some(true));
        assert!(w.try_find("checkin-account-0").is_none());
        w.click("checkin-selected-run", cx);
        w.render_frame(cx);
        let notice = w.find("checkin-confirmation");
        let names = notice.label().unwrap();
        assert!(
            names.contains("bulk-0000")
                && names.contains("bulk-1099")
                && names.contains("2 accounts")
        );
        assert!(!labels(w).contains("secret-sentinel"));
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn account_table_filters_sort_status_and_keep_selection_off_filter(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let profile = ccr_checkin::AccountProfile::from_fields("", "Team", "Main,Lab").initial_config();
    db.execute(
        "UPDATE checkin_accounts SET extra_config=?1 WHERE id='measured'",
        [profile],
    )
    .unwrap();
    let failure = ccr_db::models::checkin::CheckinRecord::failed(
        "measured".into(),
        "private-sentinel".into(),
        Some("cookie_expired".into()),
    );
    checkin_repo::insert_record(&db, &failure).unwrap();
    let version = || {
        db.query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    let before = version();
    let owner = RuntimeOwner::new().unwrap();
    let h = open_size(cx, &owner, root.path(), 1280., 1100.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, h);
    wait(cx, h, |w| w.try_find("checkin-account-1").is_some());
    cx.update_window(h, |_, w, cx| {
        let row = w.find("checkin-account-1");
        let label = row.label().unwrap();
        assert!(
            label.contains("Credentials expired")
                && label.contains("Global off")
                && label.contains("USD"),
            "{label}"
        );
        assert!(!labels(w).contains("private-sentinel"));
        w.click("checkin-sort-name", cx);
        w.render_frame(cx);
        assert!(
            w.find("checkin-account-1").bounds().origin.y
                < w.find("checkin-account-0").bounds().origin.y
        );
        for id in [
            "checkin-pick-unmeasured",
            "checkin-provider-filter-0",
            "checkin-filters",
            "checkin-group-0",
            "checkin-tag-0",
            "checkin-status-credentials",
        ] {
            w.click(id, cx);
            w.render_frame(cx);
        }
        assert!(w.try_find("checkin-account-0").is_none());
        assert!(w.try_find("checkin-account-1").is_some());
        assert!(
            w.find("checkin-selection-count")
                .label()
                .unwrap()
                .contains("Hidden 1")
        );
        w.click("checkin-selected-run", cx);
        w.render_frame(cx);
        let notice = w.find("checkin-confirmation");
        assert!(notice.label().unwrap().contains("unmeasured"));
        w.click("checkin-cancel-delete", cx);
        w.render_frame(cx);
        w.click("checkin-status-disabled", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-no-matches").is_some());
        w.click("checkin-clear-filters", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-account-0").is_some());
        w.remove_window();
    })
    .unwrap();
    assert_eq!(version(), before);
    assert!(!root.path().join("checkin-crypto").exists());
    owner.shutdown();
}

#[gpui_kit::test]
fn selected_changes_pin_duplicate_targets_and_back_up_before_deletion(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute("UPDATE checkin_accounts SET name='Same'", [])
        .unwrap();
    let version = || {
        db.query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    let before = version();
    let owner = RuntimeOwner::new().unwrap();
    let h = open_size(cx, &owner, root.path(), 1280., 1100.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, h);
    wait(cx, h, |w| w.try_find("checkin-pick-measured").is_some());
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-pick-measured", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-detail").is_none());
        w.click("checkin-selected-disable", cx);
        w.render_frame(cx);
        let dialog = w.find("checkin-confirmation");
        let names = dialog.label().unwrap();
        assert!(
            names.contains("measured") && !names.contains("unmeasured"),
            "{names}"
        );
        w.click("checkin-entry-confirm", cx);
    })
    .unwrap();
    wait(cx, h, |w| {
        labels(w).contains("Disabled · Same · measured")
            && w.try_find("checkin-pick-unmeasured").is_some()
    });
    assert!(
        !checkin_repo::get_account_by_id(&db, "measured")
            .unwrap()
            .unwrap()
            .enabled
    );
    assert!(
        checkin_repo::get_account_by_id(&db, "unmeasured")
            .unwrap()
            .unwrap()
            .enabled
    );
    assert_ne!(before, version());
    let confirmed = version();
    let backups = root.path().join("checkin-crypto/backups");
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-pick-unmeasured", cx);
        w.render_frame(cx);
        w.click("checkin-batch-delete", cx);
        w.render_frame(cx);
        let notice = w.find("checkin-confirmation");
        assert!(notice.label().unwrap().contains("balance history"));
        assert!(notice.label().unwrap().contains("2"));
        w.click("checkin-cancel-delete", cx);
        w.render_frame(cx);
        assert_eq!(version(), confirmed);
        assert!(!backups.exists());
        w.click("checkin-batch-delete", cx);
        w.render_frame(cx);
        db.execute(
            "UPDATE checkin_accounts SET cookies_json_encrypted='new-secret' WHERE id='unmeasured'",
            [],
        )
        .unwrap();
        w.click("checkin-tools-confirm", cx);
    })
    .unwrap();
    wait(cx, h, |w| labels(w).contains("Deleted: 1; Failed: 1"));
    cx.update_window(h, |_, w, _| {
        let result = labels(w);
        assert!(
            result.contains("Failed · Same · unmeasured") && result.contains("pre-delete-"),
            "{result}"
        );
        assert!(!result.contains("new-secret"));
        w.remove_window();
    })
    .unwrap();
    let file = std::fs::read_dir(backups)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let saved = rusqlite::Connection::open(file).unwrap();
    assert_eq!(checkin_repo::get_all_accounts(&saved).unwrap().len(), 2);
    assert_eq!(checkin_repo::get_all_accounts(&db).unwrap().len(), 1);
    assert_eq!(
        checkin_repo::get_account_by_id(&db, "unmeasured")
            .unwrap()
            .unwrap()
            .cookies_json_encrypted,
        "new-secret"
    );
    assert!(!root.path().join("checkin-crypto/crypto.key").exists());
    owner.shutdown();
}

fn open_profile_without_key(cx: &mut TestAppContext, handle: gpui_kit::AnyWindowHandle) {
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, handle);
    wait(cx, handle, |w| w.try_find("checkin-account-1").is_some());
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
        assert!(!labels(w).contains("hidden-sentinel"));
        w.click("checkin-edit-profile", cx);
        w.render_frame(cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn changing_only_group_preserves_original_note_and_unsplit_tags(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute(
        "UPDATE checkin_accounts SET extra_config = ?1 WHERE id='measured'",
        [r#"{"ccr_account_profile":{"note":"  original  ","tags":["[3, 4]"]}}"#],
    )
    .unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let handle = open_size(cx, &owner, root.path(), 1280., 1200.);
    open_profile_without_key(cx, handle);
    cx.update_window(handle, |_, w, cx| {
        w.click("checkin-input-5", cx);
        w.input("Workspace", cx);
        w.click("checkin-save", cx);
    })
    .unwrap();
    wait(cx, handle, |w| labels(w).contains("Group · Workspace"));
    let row = checkin_repo::get_account_by_id(&db, "measured")
        .unwrap()
        .unwrap();
    let stored: serde_json::Value = serde_json::from_str(&row.extra_config).unwrap();
    let profile = &stored["ccr_account_profile"];
    assert_eq!(profile["note"], "  original  ");
    assert_eq!(profile["tags"], serde_json::json!(["[3, 4]"]));
    cx.update_window(handle, |_, w, _| w.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn organize_with_missing_key_keeps_credentials_and_unknown_fields(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute(
        "UPDATE checkin_accounts SET extra_config = ?1 WHERE id='measured'",
        [r#"{"fuli_cookies":"hidden-sentinel","other":[2]}"#],
    )
    .unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let handle = open_size(cx, &owner, root.path(), 1280., 1200.);
    open_profile_without_key(cx, handle);
    cx.update_window(handle, |_, w, cx| {
        for (id, value) in [
            ("checkin-input-4", "Fixture note"),
            ("checkin-input-5", "Work"),
            ("checkin-input-6", "Lab, API, Lab"),
        ] {
            w.click(id, cx);
            w.input(value, cx);
        }
        w.click("checkin-save", cx);
    })
    .unwrap();
    wait(cx, handle, |w| labels(w).contains("Fixture note"));
    cx.update_window(handle, |_, w, cx| {
        assert!(!labels(w).contains("hidden-sentinel"));
        w.click("checkin-back", cx);
        w.render_frame(cx);
        w.click("checkin-read", cx);
    })
    .unwrap();
    wait(cx, handle, |w| w.try_find("checkin-account-1").is_some());
    cx.update_window(handle, |_, w, cx| {
        w.click("checkin-account-1", cx);
        w.render_frame(cx);
        let detail = w.find("checkin-detail");
        let label = detail.label().unwrap();
        assert!(
            label.contains("Fixture note") && label.contains("Work") && label.contains("Lab, API"),
            "{label}"
        );
        assert!(!labels(w).contains("hidden-sentinel"));
        w.remove_window();
    })
    .unwrap();
    let row = checkin_repo::get_account_by_id(&db, "measured")
        .unwrap()
        .unwrap();
    let extra: serde_json::Value = serde_json::from_str(&row.extra_config).unwrap();
    assert_eq!(extra["fuli_cookies"], "hidden-sentinel");
    assert_eq!(extra["other"][0], 2);
    assert_eq!(row.cookies_json_encrypted, "checkin-secret-sentinel");
    assert!(!root.path().join("checkin-crypto/crypto.key").exists());
    owner.shutdown();
}

#[gpui_kit::test]
fn wide_account_table_keeps_status_tags_and_accessible_balance_text(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let owner = RuntimeOwner::new().unwrap();
    let handle = open_size(cx, &owner, root.path(), 1440., 900.);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, handle);
    wait(cx, handle, |w| w.try_find("checkin-account-1").is_some());
    cx.update_window(handle, |_, w, _| {
        let text = labels(w);
        assert!(text.contains("No stored balance."));
        assert!(text.contains("Last check-in time was not recorded."));
        assert!(text.contains("7.5 USD"));
        assert!(!text.contains(" / "));
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn default_viewport_tables_keep_primary_columns_and_actions_unclipped(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute(
        "INSERT INTO checkin_records(id,account_id,status,checked_in_at)
         VALUES('bounds-rec-1','measured','success',?1)",
        [chrono::Utc::now().to_rfc3339()],
    )
    .unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let handle = open_size(cx, &owner, root.path(), 1280., 800.);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, handle);
    wait(cx, handle, |w| w.try_find("checkin-account-1").is_some());
    cx.update_window(handle, |_, w, cx| {
        let page_right = w.find("checkin-page").bounds().right();
        let sort_name_top = w.find("checkin-sort-name").bounds().top();
        let sort_balance_top = w.find("checkin-sort-balance").bounds().top();
        assert!((sort_name_top - sort_balance_top).abs() < px(2.));
        let account_bounds = w.find("checkin-account-0").bounds();
        assert!(account_bounds.size.width >= px(600.));
        assert!(account_bounds.right() <= page_right);
        assert!(w.find("checkin-row-measured").bounds().right() <= page_right);
        w.click("checkin-tab-records", cx);
    })
    .unwrap();
    wait(cx, handle, |w| {
        w.try_find("checkin-record-row-bounds-rec-1").is_some()
    });
    cx.update_window(handle, |_, w, _| {
        let page_right = w.find("checkin-page").bounds().right();
        assert!(w.find("checkin-record-row-bounds-rec-1").bounds().right() <= page_right);
        assert!(
            w.find("checkin-record-detail-bounds-rec-1")
                .bounds()
                .right()
                <= page_right
        );
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn account_table_displays_dialect_and_status_source_across_viewports(cx: &mut TestAppContext) {
    use crate::{locales::Language, runtime::preferences::DesktopPreferences, theme::Preference};
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute(
        "UPDATE checkin_providers SET builtin_id='builtin-anyrouter', base_url='https://anyrouter.top' WHERE id='provider-1'",
        [],
    )
    .unwrap();
    drop(db);
    let owner = RuntimeOwner::new().unwrap();

    // 1280×800 宽表：第二行显示协议方言与状态来源，无溢出且无 " / "
    let wide_h = open_size(cx, &owner, root.path(), 1280., 800.);
    cx.update_window(wide_h, |_, w, cx| {
        w.render_frame(cx);
        crate::shell::open_destination(w, "nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, wide_h);
    wait(cx, wide_h, |w| {
        w.try_find("checkin-account-meta-measured").is_some()
    });
    cx.update_window(wide_h, |_, w, _| {
        let page_right = w.find("checkin-page").bounds().right();
        let account_label = w.find("checkin-account-1").label().unwrap().to_owned();
        assert!(account_label.contains("New API v1"), "{account_label}");
        assert!(account_label.contains("Catalog claim"), "{account_label}");
        assert!(!account_label.contains(" / "), "{account_label}");
        assert!(w.find("checkin-row-measured").bounds().right() <= page_right);
        assert!(w.find("checkin-account-1").bounds().size.width >= px(600.));
        w.remove_window();
    })
    .unwrap();

    // 960×640 窄表（中文深色）：折叠为紧凑双行且显示方言与状态来源徽标
    let narrow_h = open_preferences(
        cx,
        services(&owner, root.path()),
        960.,
        640.,
        DesktopPreferences {
            theme: Preference::Dark,
            language: Language::Chinese,
            ..Default::default()
        },
    );
    cx.update_window(narrow_h, |_, w, cx| {
        w.render_frame(cx);
        crate::shell::open_destination(w, "nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, narrow_h);
    wait(cx, narrow_h, |w| {
        w.try_find("checkin-account-dialect-measured").is_some()
    });
    cx.update_window(narrow_h, |_, w, _| {
        let page_right = w.find("checkin-page").bounds().right();
        assert_eq!(
            w.find("checkin-account-dialect-measured").label(),
            Some("New API v1")
        );
        assert_eq!(
            w.find("checkin-account-source-measured").label(),
            Some("目录声明")
        );
        assert!(w.try_find("checkin-sort-name").is_none());
        assert!(w.find("checkin-row-measured").bounds().right() <= page_right);
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}
