use super::*;

#[gpui_kit::test]
fn linked_provider_risk_and_verification_stay_reachable_at_large_type(cx: &mut TestAppContext) {
    use crate::{
        locales::Language,
        runtime::preferences::{DesktopPreferences, TypographyPreferences},
        theme::Preference,
    };
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    for (theme, language) in [
        (Preference::Light, Language::English),
        (Preference::Dark, Language::Chinese),
        (Preference::Black, Language::English),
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
        enter_accounts(cx, h);
        wait(cx, h, |w| w.try_find("checkin-account-0").is_some());
        cx.update_window(h, |_, w, cx| {
            w.click("checkin-tab-providers", cx);
            w.render_frame(cx);
            assert_eq!(
                w.find(("checkin-delete-provider", 0usize)).disabled(),
                Some(true)
            );
            assert!(
                w.find("checkin-provider-summary-0")
                    .label()
                    .unwrap()
                    .contains('2')
            );
            assert!(w.try_find("catalog-summary").is_some());
            w.click(("checkin-edit-provider", 0usize), cx);
            w.render_frame(cx);
            assert_eq!(w.find("checkin-template-unknown").disabled(), Some(true));
            assert!(
                w.find("checkin-provider-impact")
                    .label()
                    .unwrap()
                    .contains('2')
            );
            let page = w.find("checkin-page").bounds();
            for id in [
                "checkin-provider-impact",
                "checkin-template-balance",
                "checkin-cancel-edit",
                "checkin-save",
            ] {
                let bounds = w.find(id).bounds();
                assert!(
                    bounds.origin.x >= page.origin.x && bounds.right() <= page.right(),
                    "{id} {bounds:?} {page:?}"
                );
            }
            w.press("escape", cx);
            w.render_frame(cx);
            for _ in 0..8 {
                if w.find("checkin-provider-info-0").visible() {
                    break;
                }
                w.scroll(
                    "checkin-page",
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-100.))),
                    cx,
                );
                w.render_frame(cx);
            }
            w.click("checkin-provider-info-0", cx);
            w.render_frame(cx);
            assert!(
                w.find("checkin-provider-status")
                    .label()
                    .unwrap()
                    .contains("CDK")
            );
            for _ in 0..8 {
                // 露出几像素时 visible() 已为真，点击中心仍可能在滚动区外。
                let waf = w.find("checkin-provider-waf-0");
                if waf.visible() && waf.bounds().bottom() <= page.bottom() {
                    break;
                }
                w.scroll(
                    "checkin-page",
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-100.))),
                    cx,
                );
                w.render_frame(cx);
            }
            assert!(w.find("checkin-provider-waf-0").bounds().bottom() <= page.bottom());
            w.click("checkin-provider-waf-0", cx);
            w.render_frame(cx);
            assert!(w.try_find("checkin-waf-save").is_some());
            w.click("checkin-tools-close", cx);
            w.render_frame(cx);
            assert!(w.try_find("checkin-provider-summary-0").is_some());
            assert!(!labels(w).contains("checkin-secret-sentinel"));
            w.remove_window();
        })
        .unwrap();
    }
    assert!(!root.path().join("checkin-crypto").exists());
    owner.shutdown();
}

#[gpui_kit::test]
fn provider_actions_disclose_impact_and_direct_reward_destination(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute("UPDATE checkin_providers SET builtin_id='builtin-x666', base_url='https://x666.me' WHERE id='provider-1'",[]).unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let h = open_size(cx, &owner, root.path(), 1280., 1000.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, h);
    wait(cx, h, |w| w.try_find("checkin-account-1").is_some());
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-account-1", cx);
        w.render_frame(cx);
        w.click("checkin-detail-cdk", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-cdk-code").is_none());
        w.click("checkin-cdk-recharge", cx);
        w.render_frame(cx);
        assert!(
            w.find("checkin-confirmation")
                .label()
                .unwrap()
                .contains("https://up.x666.me")
        );
        w.remove_window();
    })
    .unwrap();
    let h = open_size(cx, &owner, root.path(), 1280., 1000.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, h);
    wait(cx, h, |w| w.try_find("checkin-account-1").is_some());
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-tab-providers", cx);
        w.render_frame(cx);
        w.click("checkin-provider-toggle-0", cx);
        w.render_frame(cx);
        let notice = w.find("checkin-confirmation").label().unwrap().to_owned();
        assert!(notice.contains("2 accounts") && notice.contains("x666.me"));
        assert!(
            checkin_repo::get_provider_by_id(&db, "provider-1")
                .unwrap()
                .unwrap()
                .enabled
        );
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn provider_editor_applies_templates_and_restores_the_selected_row(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let h = open_size(cx, &owner, root.path(), 960., 640.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        crate::shell::open_destination(w, "nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("catalog-summary").is_some());
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-tab-providers", cx);
        w.render_frame(cx);
        w.click("checkin-new-provider", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-caption-2").is_none());
        assert!(w.find("checkin-template-new-api").visible());
        w.input("Example", cx);
        w.press("tab", cx);
        w.input("https://EXAMPLE.invalid:443/", cx);
        w.click("checkin-template-balance", cx);
        w.render_frame(cx);
        w.click("checkin-provider-advanced", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-caption-3").is_some());
        assert!(w.try_find("checkin-caption-5").is_some());
        w.click("checkin-provider-advanced", cx);
        w.render_frame(cx);
        w.click("checkin-save", cx);
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("checkin-provider-summary-0").is_some()
    });
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let row = &checkin_repo::get_all_providers(&db).unwrap()[0];
    assert_eq!(row.base_url, "https://example.invalid");
    assert_eq!(row.balance_path, "/api/user/self");
    assert!(row.checkin_path.is_empty());
    cx.update_window(h, |_, w, cx| {
        let summary = w.find("checkin-provider-summary-0");
        assert!(summary.label().unwrap().contains("0 accounts"));
        assert!(summary.label().unwrap().contains("Not tested"));
        w.click(("checkin-edit-provider", 0usize), cx);
        w.render_frame(cx);
        assert!(
            w.find("checkin-provider-impact")
                .label()
                .unwrap()
                .contains("0 accounts")
        );
        w.press("escape", cx);
        w.render_frame(cx);
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert_eq!(
            w.find(("checkin-edit-provider", 0usize)).focused(),
            Some(true)
        );
        w.click("checkin-provider-add-0", cx);
        w.render_frame(cx);
        assert!(
            w.find("checkin-enrollment-target")
                .label()
                .unwrap()
                .contains("example.invalid")
        );
        w.press("escape", cx);
        w.render_frame(cx);
        w.click("checkin-provider-toggle-0", cx);
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("checkin-provider-summary-0")
            .and_then(|node| node.label().map(|s| s.contains("Disabled")))
            == Some(true)
    });
    assert!(!checkin_repo::get_all_providers(&db).unwrap()[0].enabled);
    cx.update_window(h, |_, w, cx| {
        w.click(("checkin-edit-provider", 0usize), cx);
        w.render_frame(cx);
        w.click("checkin-template-unknown", cx);
        w.render_frame(cx);
        w.click("checkin-save", cx);
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("checkin-provider-add-0")
            .is_some_and(|node| node.disabled() == Some(true))
    });
    assert!(
        checkin_repo::get_all_providers(&db).unwrap()[0]
            .balance_path
            .is_empty()
    );
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-provider-info-0", cx);
        w.render_frame(cx);
        let details = w
            .find("checkin-provider-status")
            .label()
            .unwrap()
            .to_owned();
        assert!(
            details.contains("CDK · unknown") && details.contains("Review address or protocol"),
            "{details}"
        );
        assert_eq!(w.find("checkin-provider-waf-0").disabled(), Some(true));
        w.click(("checkin-delete-provider", 0usize), cx);
        w.render_frame(cx);
        let notice = w.find("checkin-confirmation").label().unwrap().to_owned();
        assert!(notice.contains("example.invalid") && notice.contains("verification cache"));
        w.click("checkin-confirm-delete", cx);
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("checkin-operation-status")
            .is_some_and(|node| node.label() == Some("Deleted."))
    });
    assert!(checkin_repo::get_all_providers(&db).unwrap().is_empty());
    assert!(!root.path().join("checkin-crypto").exists());
    cx.update_window(h, |_, w, _| w.remove_window()).unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn manual_first_account_opens_its_detail_and_can_toggle_without_credentials(
    cx: &mut TestAppContext,
) {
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
        window.try_find("checkin-new-provider").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("checkin-new-provider", cx);
        window.render_frame(cx);
        window.input("Sample vendor", cx);
        window.press("tab", cx);
        window.input("https://sample.invalid", cx);
        window.click("checkin-save", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("checkin-new-account").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("checkin-new-account", cx);
        window.render_frame(cx);
        window.click(("checkin-provider-choice", 0usize), cx);
        window.render_frame(cx);
        window.click("enroll-cookie", cx);
        window.render_frame(cx);
        window.input("New account", cx);
        window.press("tab", cx);
        window.input("synthetic-session-247", cx);
        window.click("enroll-skip", cx);
        window.render_frame(cx);
        window.click("checkin-save", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("checkin-account-0").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .find("checkin-detail")
                .label()
                .unwrap()
                .contains("New account")
        );
        assert!(!labels(window).contains("synthetic-session-247"));
        window.click("checkin-toggle-account", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("checkin-detail").and_then(|n| {
            n.label()
                .map(|s| s.contains("Disabled in the saved account."))
        }) == Some(true)
    })
    .await;
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn detail_connection_names_the_target_before_dispatch_and_fixture_refuses(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    ccr_core::core::LockManager::with_scoped_directory(&root.path().join("checkin-locks"), || {
        ccr_checkin::core::crypto::CryptoManager::new(&root.path().join("checkin-crypto")).unwrap();
        Ok(())
    })
    .unwrap();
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
        window.click("checkin-account-1", cx);
        window.render_frame(cx);
        assert!(window.try_find("checkin-detail-cdk").is_none());
        window.click("checkin-detail-connection", cx);
        window.render_frame(cx);
        let notice = window
            .find("checkin-confirmation")
            .label()
            .unwrap()
            .to_owned();
        assert!(
            notice.contains("Desk account")
                && notice.contains("Fixture provider")
                && notice.contains("credentials")
        );
        window.click("checkin-entry-confirm", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |w, _| {
        w.try_find("checkin-operation-status")
            .and_then(|n| n.label().map(|s| s.contains("disabled in fixture mode")))
            == Some(true)
    })
    .await;
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn editing_an_account_removed_by_another_client_restores_the_account_list(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let owner = RuntimeOwner::new().unwrap();
    let handle = open_size(cx, &owner, root.path(), 960., 640.);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        crate::shell::open_destination(window, "nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("checkin-account-1", cx);
        window.render_frame(cx);
        let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
        checkin_repo::delete_account(&db, "measured").unwrap();
        window.click(("checkin-edit-account", 1usize), cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |w, _| {
        w.try_find("checkin-credential-read-error").is_some()
            || w.try_find("checkin-account-0").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("checkin-editor").is_none());
        assert!(window.try_find("checkin-detail").is_none());
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        assert_eq!(window.find("checkin-read").focused(), Some(true));
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn account_tools_read_fresh_balances_from_current_accounts(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let path = root.path().join("checkin.db");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.pragma_update(None, "foreign_keys", false).unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let handle = open(cx, &owner, root.path());
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, handle);
    cx.update_window(handle, |_, w, cx| {
        w.click("checkin-tools-open", cx);
        w.render_frame(cx);
    })
    .unwrap();
    // 模拟缺少原密钥的旧库。余额读取不能触发补列或密钥验证。
    db.execute_batch(
        "DELETE FROM migrations WHERE version = 8;
        ALTER TABLE checkin_records DROP COLUMN error_code;",
    )
    .unwrap();
    for (id, unit, total) in [
        ("measured", " USD ", 10.),
        ("unmeasured", "USD", 0.),
        ("orphan", "EUR", 200.),
    ] {
        checkin_repo::insert_balance(
            &db,
            &BalanceSnapshot::new(id.into(), total, 0., total, unit.into()),
        )
        .unwrap();
    }
    cx.update_window(handle, |_, w, cx| w.click("checkin-balance-stats", cx))
        .unwrap();
    wait(cx, handle, |w| {
        w.try_find("checkin-balance-summary").and_then(|n| {
            n.label().map(|s| {
                s.contains("USD · 2/2 accounts") && s.contains("Balance 10") && !s.contains("EUR")
            })
        }) == Some(true)
    });
    assert!(
        db.prepare("SELECT error_code FROM checkin_records")
            .is_err()
    );
    assert!(!root.path().join("checkin-crypto").exists());
    cx.update_window(handle, |_, w, _| w.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn account_tools_read_waf_status_without_cleaning_or_initializing(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let path = root.path().join("checkin.db");
    let db = rusqlite::Connection::open(&path).unwrap();
    checkin_repo::upsert_waf_cookies(
        &db,
        "provider-1",
        "invalid-private-value",
        at("2020-01-01T00:00:00Z"),
        at("2020-01-02T00:00:00Z"),
    )
    .unwrap();
    checkin_repo::upsert_waf_cookies(
        &db,
        "cf-provider-1",
        "must-never-parse-this-value",
        at("2020-01-01T00:00:00Z"),
        at("2099-01-01T00:00:00Z"),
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
        w.click("checkin-tools-open", cx);
        w.render_frame(cx);
    })
    .unwrap();
    cx.update_window(handle, |_, w, cx| w.click("checkin-waf-status", cx))
        .unwrap();
    wait(cx, handle, |w| {
        labels(w).contains("WAF · Missing or expired · Cloudflare · Unexpired cache")
    });
    cx.update_window(handle, |_, w, _| {
        assert!(!labels(w).contains("must-never-parse-this-value"))
    })
    .unwrap();
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM checkin_waf_cookies", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        2
    );
    assert!(!root.path().join("checkin-locks").exists());
    drop(db);
    std::fs::remove_file(&path).unwrap();
    cx.update_window(handle, |_, w, cx| w.click("checkin-waf-status", cx))
        .unwrap();
    wait(cx, handle, |w| w.try_find("checkin-absent").is_some());
    assert!(!path.exists());
    cx.update_window(handle, |_, w, _| w.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn provider_detail_reads_cf_cache_for_its_own_provider(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute(
        "UPDATE checkin_providers SET builtin_id='builtin-runawaytime',base_url='https://runanytime.hxi.me' WHERE id='provider-1'",
        [],
    )
    .unwrap();
    let expires = at("2099-01-01T00:00:00Z");
    let other = ccr_checkin::CheckinProvider::new("Second".into(), "https://second.invalid".into());
    checkin_repo::insert_provider(&db, &other).unwrap();
    checkin_repo::upsert_waf_cookies(
        &db,
        "cf-provider-2",
        "unparsed-private-value",
        at("2020-01-01T00:00:00Z"),
        expires,
    )
    .unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let handle = open(cx, &owner, root.path());
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, handle, |w| w.try_find("checkin-all").is_some());
    cx.update_window(handle, |_, w, cx| {
        w.click("checkin-tab-providers", cx);
        w.render_frame(cx);
        w.click("checkin-provider-info-0", cx);
        w.render_frame(cx);
        assert!(
            w.find("checkin-provider-status")
                .label()
                .unwrap()
                .contains("Missing or expired")
        );
    })
    .unwrap();
    checkin_repo::upsert_waf_cookies(
        &db,
        "cf-provider-1",
        "unparsed-private-value",
        at("2020-01-01T00:00:00Z"),
        expires,
    )
    .unwrap();
    cx.update_window(handle, |_, w, cx| w.click("checkin-read", cx))
        .unwrap();
    wait(cx, handle, |w| {
        w.try_find("checkin-provider-status").and_then(|n| {
            n.label()
                .map(|s| s.contains("Unexpired cache") && s.contains("not validated"))
        }) == Some(true)
    });
    cx.update_window(handle, |_, w, cx| {
        assert!(!labels(w).contains("unparsed-private-value"));
        w.click("checkin-provider-waf-0", cx);
        w.render_frame(cx);
        w.click("checkin-waf-delete", cx);
        w.render_frame(cx);
        w.click("checkin-tools-confirm", cx);
    })
    .unwrap();
    wait(cx, handle, |w| w.try_find("checkin-waf-updated").is_some());
    cx.update_window(handle, |_, w, cx| {
        w.click("checkin-waf-provider-1", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-waf-updated").is_none());
        assert!(w.try_find("checkin-operation-status").is_none());
        w.click("checkin-waf-provider-0", cx);
        w.render_frame(cx);
        w.click("checkin-verification-account-0", cx);
        w.render_frame(cx);
        w.click("checkin-validate-waf", cx);
        w.render_frame(cx);
        assert!(
            w.find("checkin-confirmation")
                .label()
                .unwrap()
                .contains("https://runanytime.hxi.me")
        );
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn token_account_disables_waf_validation_and_redacts_missing_provider_confirm(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute(
        "UPDATE checkin_providers SET base_url='https://token-site.example' WHERE id='provider-1'",
        [],
    )
    .unwrap();
    db.execute(
        "UPDATE checkin_accounts SET cookies_json_encrypted='!new-api-pat-v1:sealed' WHERE id='measured'",
        [],
    )
    .unwrap();
    db.execute("PRAGMA foreign_keys = OFF", []).unwrap();
    db.execute(
        "UPDATE checkin_accounts SET provider_id='cf_clearance=legacy-site-value', cookies_json_encrypted='!new-api-pat-v1:sealed' WHERE id='unmeasured'",
        [],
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
    wait(cx, handle, |w| w.try_find("checkin-account-1").is_some());
    cx.update_window(handle, |_, w, cx| {
        let orphan_row = if w
            .find("checkin-account-0")
            .label()
            .is_some_and(|l| l.contains("Unmeasured account"))
        {
            "checkin-account-0"
        } else {
            "checkin-account-1"
        };
        w.click("checkin-tools-open", cx);
        w.render_frame(cx);
        let token_select = if w
            .find("checkin-select-0")
            .label()
            .is_some_and(|l| l.contains("Desk account"))
        {
            "checkin-select-0"
        } else {
            "checkin-select-1"
        };
        w.click(token_select, cx);
        w.render_frame(cx);
        assert_ne!(w.find("checkin-test-connection").disabled(), Some(true));
        assert_eq!(w.find("checkin-validate-waf").disabled(), Some(true));
        w.click("checkin-tools-close", cx);
        w.render_frame(cx);
        w.click(orphan_row, cx);
        w.render_frame(cx);
        w.click("checkin-forget-token", cx);
        w.render_frame(cx);
        let visible = labels(w);
        assert!(visible.contains("Unmeasured account"), "{visible}");
        assert!(!visible.contains("legacy-site-value"), "{visible}");
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn account_tools_hides_header_batch_actions_and_blocks_job_button_while_pending(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute(
        "UPDATE checkin_providers SET base_url='https://batch-site.example' WHERE id='provider-1'",
        [],
    )
    .unwrap();

    let owner = RuntimeOwner::new().unwrap();
    let handle = open_size(cx, &owner, root.path(), 1280., 1600.);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, handle);
    wait(cx, handle, |w| {
        w.try_find("checkin-account-0").is_some() && w.try_find("checkin-all").is_some()
    });
    cx.update_window(handle, |_, w, cx| {
        w.click("checkin-tools-open", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-all").is_none());
        w.click("checkin-select-0", cx);
        w.render_frame(cx);
        assert_ne!(w.find("checkin-batch-run").disabled(), Some(true));
        w.click("checkin-waf-provider-0", cx);
        w.render_frame(cx);
        w.click("checkin-waf-delete", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-tools-confirm").is_some());
        assert!(w.try_find("checkin-all").is_none());
        // editor.pending 活跃时 render_extended 提前返回确认页，面板内批量按钮不可见也不可触发。
        assert!(w.try_find("checkin-batch-run").is_none());
        w.click("checkin-tools-cancel", cx);
        w.render_frame(cx);
        assert_ne!(w.find("checkin-batch-run").disabled(), Some(true));
        w.click("checkin-tools-close", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-all").is_some());
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn waf_recovery_supports_cookie_string_badges_and_blocked_retry(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db_path = root.path().join("checkin.db");
    let db = rusqlite::Connection::open(&db_path).unwrap();
    db.execute(
        "UPDATE checkin_providers SET base_url='https://waf-site.example' WHERE id='provider-1'",
        [],
    )
    .unwrap();
    db.execute(
        "INSERT INTO checkin_records(id,account_id,status,error_code,checked_in_at)
         VALUES('waf-rec-1','measured','failed','cf_blocked',?1)",
        [chrono::Utc::now().to_rfc3339()],
    )
    .unwrap();
    drop(db);

    let owner = RuntimeOwner::new().unwrap();
    let handle = open_size(cx, &owner, root.path(), 1280., 1600.);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, handle);
    wait(cx, handle, |w| w.try_find("checkin-account-0").is_some());

    // Providers 卡片应显示启用徽章，此时尚未缓存 CF。
    cx.update_window(handle, |_, w, cx| {
        w.click("checkin-tab-providers", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-provider-enabled-0").is_some());
        assert!(w.try_find("checkin-provider-cf-badge-0").is_none());
        w.click("checkin-provider-info-0", cx);
        w.render_frame(cx);
        w.click("checkin-provider-waf-0", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-waf-open-site").is_some());
        assert!(w.try_find("checkin-waf-retry-blocked").is_none());
        // 包含 session 凭据的 Cookie 串必须被拒绝。
        w.click("checkin-waf-cookies", cx);
        w.input("Cookie: session=stolen-secret; cf_clearance=ok123", cx);
        w.render_frame(cx);
        w.click("checkin-waf-save", cx);
        w.render_frame(cx);
        w.click("checkin-tools-confirm", cx);
    })
    .unwrap();
    wait(cx, handle, |w| {
        (w.try_find("checkin-operation-status").is_some()
            || w.try_find("checkin-tools-error").is_some()
            || labels(w).contains("session credentials"))
            && w.try_find("checkin-status").is_none()
            && w.try_find("checkin-waf-provider-0").is_some()
    });
    let db = rusqlite::Connection::open(&db_path).unwrap();
    let count: i64 = db
        .query_row("SELECT COUNT(*) FROM checkin_waf_cookies", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 0);
    drop(db);

    // 仅含 cf_clearance 的原始 Cookie 串应保存成功，并出现受阻账户重试按钮（需先确认）。
    cx.update_window(handle, |_, w, cx| {
        w.click("checkin-waf-provider-0", cx);
        w.render_frame(cx);
        w.click("checkin-waf-cookies", cx);
        w.input("Cookie: cf_clearance=valid_cf_123", cx);
        w.render_frame(cx);
        w.click("checkin-waf-save", cx);
        w.render_frame(cx);
        w.click("checkin-tools-confirm", cx);
    })
    .unwrap();
    wait(cx, handle, |w| {
        w.try_find("checkin-waf-updated").is_some()
            && w.try_find("checkin-waf-retry-blocked").is_some()
    });
    cx.update_window(handle, |_, w, cx| {
        assert!(!labels(w).contains("valid_cf_123"));
        assert!(!labels(w).contains("stolen-secret"));
        w.click("checkin-waf-retry-blocked", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-confirmation").is_some());
        w.press("escape", cx);
        w.render_frame(cx);
        w.click("checkin-tools-close", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-provider-cf-badge-0").is_some());
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}
