//! Unit and headless GPUI shell tests for non-sensitive platform profile draft handoff (#386).
#![allow(clippy::unwrap_used)]

use super::super::super::{
    PlatformDraftAvailability, PlatformProfileDraft, collect_platform_drafts,
    validate_platform_base_url,
};
use super::super::{labels, wait};
use super::configured;
use crate::runtime::ConfigSource;
use crate::shell::Shell;
use ccr_app::runtime::{Platform, RuntimeOwner};
use ccr_checkin::builtin_providers::get_catalog_entry_by_id;
use ccr_db::{
    database::repositories::checkin_repo,
    models::checkin::{CheckinAccount, CheckinProvider},
};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, TestAppContext, WindowOptions};
use std::time::Duration;

fn read_profiles_state(source: &ConfigSource) -> (Vec<u8>, String) {
    let ctx = crate::runtime::profiles::context(source, ccr_config::Platform::Claude).unwrap();
    let bytes = std::fs::read(ctx.manager().profiles_db()).unwrap();
    let version = ctx.manager().snapshot().unwrap().version;
    (bytes, version)
}

fn seed_profiles(root: &std::path::Path) -> (ConfigSource, Vec<u8>, String) {
    let source = ConfigSource::Fixture {
        profiles: root.join("profiles.toml"),
        registry: root.join("registry.toml"),
        delay: Duration::ZERO,
    };
    let ctx = crate::runtime::profiles::context(&source, ccr_config::Platform::Claude).unwrap();
    ctx.run(|| {
        let mut config = ccr_config::CcsConfig {
            default_config: "alpha".into(),
            current_config: "alpha".into(),
            settings: Default::default(),
            sections: Default::default(),
        };
        config.sections.insert(
            "alpha".into(),
            ccr_config::ConfigSection {
                description: Some("Existing profile".into()),
                base_url: Some("https://existing.invalid".into()),
                auth_token: Some(ccr_core::Secret::new("sk-existing-fixture-sentinel")),
                model: Some("fixture-model".into()),
                enabled: Some(true),
                ..Default::default()
            },
        );
        ctx.manager().save(&config)
    })
    .unwrap();
    let (bytes, version) = read_profiles_state(&source);
    (source, bytes, version)
}

fn open_shell_with_source(
    cx: &mut TestAppContext,
    owner: &RuntimeOwner,
    source: ConfigSource,
    width: f32,
    height: f32,
) -> (gpui_kit::AnyWindowHandle, gpui_kit::Entity<Shell>) {
    let services = crate::runtime::Services::new(owner.handle(), source);
    cx.update(|cx| {
        gpui_kit::init(cx);
        let window = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(
                    gpui_kit::Bounds::centered(
                        None,
                        gpui_kit::size(gpui_kit::px(width), gpui_kit::px(height)),
                        cx,
                    ),
                )),
                ..Default::default()
            },
            cx,
            |window, cx| {
                cx.new(|cx| {
                    Shell::new_with_preferences(services, Ok(Default::default()), window, cx)
                })
            },
        )
        .unwrap();
        (window.0, window.1)
    })
}

fn provider_row_index(w: &mut gpui_kit::Window, needle: &str) -> usize {
    for index in 0..8 {
        let id = format!("checkin-provider-address-{index}");
        if let Some(node) = w.try_find(id)
            && node.label().is_some_and(|label| label.contains(needle))
        {
            return index;
        }
    }
    panic!("provider row matching {needle:?} not found");
}

#[test]
fn validate_platform_base_url_enforces_https_and_normalizes() {
    assert_eq!(
        validate_platform_base_url("https://codex.cab"),
        Ok("https://codex.cab".into())
    );
    assert_eq!(
        validate_platform_base_url("https://CODEX.CAB:443/"),
        Ok("https://codex.cab".into())
    );
    assert_eq!(
        validate_platform_base_url(" https://api.example.invalid/v1/ "),
        Ok("https://api.example.invalid/v1".into())
    );

    for bad in [
        "",
        "   ",
        "http://codex.cab",
        "https://user:pass@codex.cab",
        "https://codex.cab?token=secret",
        "https://codex.cab?",
        "https://codex.cab#fragment",
        "https://codex.cab#",
        "https://codex.cab\nX-Injected: 1",
        "https://codex.cab\\evil",
        "https://codex.cab with-space",
        "javascript:alert(1)",
    ] {
        assert!(
            validate_platform_base_url(bad).is_err(),
            "expected URL to be rejected: {bad:?}"
        );
    }
}

#[test]
fn collect_platform_drafts_returns_only_non_sensitive_fields_and_blocks_invalid() {
    let codex_cab = get_catalog_entry_by_id("builtin-codex-cab").unwrap();
    let ready = collect_platform_drafts(Some(codex_cab), "Codex.cab", true);
    assert_eq!(
        ready,
        vec![
            PlatformDraftAvailability::Ready(PlatformProfileDraft {
                platform: Platform::Claude,
                suggested_name: "Codex.cab".into(),
                base_url: "https://codex.cab".into(),
                source_provider_name: "Codex.cab".into(),
            }),
            PlatformDraftAvailability::Ready(PlatformProfileDraft {
                platform: Platform::Codex,
                suggested_name: "Codex.cab".into(),
                base_url: "https://codex.cab".into(),
                source_provider_name: "Codex.cab".into(),
            }),
        ]
    );

    let anyrouter = get_catalog_entry_by_id("builtin-anyrouter").unwrap();
    assert!(collect_platform_drafts(Some(anyrouter), "AnyRouter", true).is_empty());

    let unavailable = collect_platform_drafts(Some(codex_cab), "Codex.cab", false);
    assert_eq!(unavailable.len(), 2);
    assert!(matches!(
        unavailable[0],
        PlatformDraftAvailability::Blocked { key: "claude", .. }
    ));
    assert!(matches!(
        unavailable[1],
        PlatformDraftAvailability::Blocked { key: "codex", .. }
    ));

    let mut invalid_entry = codex_cab.clone();
    invalid_entry.platforms = Some(serde_json::json!({
        "claude": {},
        "codex": { "baseUrl": "http://insecure.invalid" }
    }));
    let blocked = collect_platform_drafts(Some(&invalid_entry), "Invalid Site", true);
    assert_eq!(blocked.len(), 2);
    assert!(matches!(
        blocked[0],
        PlatformDraftAvailability::Blocked {
            platform: Platform::Claude,
            key: "claude",
            ..
        }
    ));
    assert!(matches!(
        blocked[1],
        PlatformDraftAvailability::Blocked {
            platform: Platform::Codex,
            key: "codex",
            ..
        }
    ));

    let redacted =
        collect_platform_drafts(Some(codex_cab), "Codex sk-sentinel-1234567890abcdef", true);
    let PlatformDraftAvailability::Ready(draft) = &redacted[0] else {
        panic!("expected ready draft");
    };
    assert!(
        !draft
            .suggested_name
            .contains("sk-sentinel-1234567890abcdef")
    );
    assert!(
        !draft
            .source_provider_name
            .contains("sk-sentinel-1234567890abcdef")
    );
}

#[gpui_kit::test]
fn catalog_drawer_hands_off_claude_and_codex_drafts_without_writes_or_leaks(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let (source, before_bytes, before_version) = seed_profiles(root.path());

    let mut provider = CheckinProvider::new("Codex.cab".into(), "https://codex.cab".into());
    provider.builtin_id = Some("builtin-codex-cab".into());
    let db = configured(root.path(), &provider);
    let saved_provider = checkin_repo::get_all_providers(&db).unwrap().pop().unwrap();
    let mut account = CheckinAccount::new(
        saved_provider.id.clone(),
        "Main".into(),
        "sentinel-cookie-alpha-001; session=sentinel-token-beta".into(),
        "sentinel-api-user-999".into(),
    );
    account.enabled = true;
    checkin_repo::insert_account(&db, &account).unwrap();
    let before_accounts =
        serde_json::to_value(checkin_repo::get_all_accounts(&db).unwrap()).unwrap();
    let before_providers =
        serde_json::to_value(checkin_repo::get_all_providers(&db).unwrap()).unwrap();

    let (h, shell) = open_shell_with_source(cx, &owner, source.clone(), 1280., 800.);
    let emitted = std::sync::Arc::new(std::sync::Mutex::new(Vec::<PlatformProfileDraft>::new()));
    let emitted_sink = emitted.clone();
    let _sub = cx.update_window(h, |_, _, cx| {
        let checkin = shell.read(cx).checkin_for_test();
        cx.subscribe(&checkin, move |_, draft: &PlatformProfileDraft, _| {
            emitted_sink.lock().unwrap().push(draft.clone());
        })
    });

    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-tab-providers").is_some());

    // 未声明平台接口地址的站点不展示带入按钮，并在抽屉内明确说明原因。
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-tab-providers", cx);
        w.render_frame(cx);
        w.click("catalog-search", cx);
        w.input("anyrouter", cx);
        w.render_frame(cx);
        w.click("catalog-detail-builtin-anyrouter", cx);
        w.render_frame(cx);
        assert!(w.try_find("catalog-drawer-draft-claude").is_none());
        assert!(w.try_find("catalog-drawer-draft-codex").is_none());
        assert!(w.try_find("catalog-drawer-platforms-empty").is_some());
        w.press("escape", cx);
        w.render_frame(cx);
        w.simulate_next_frame(cx);
        w.render_frame(cx);
    })
    .unwrap();

    // 声明了 Claude Code / Codex 的站点点击带入 Claude Code 配置方案。
    cx.update_window(h, |_, w, cx| {
        w.click("catalog-clear", cx);
        w.render_frame(cx);
        w.click("catalog-search", cx);
        w.input("codex", cx);
        w.render_frame(cx);
        assert!(
            w.try_find("catalog-detail-builtin-codex-cab").is_some(),
            "missing codex-cab card; labels={}",
            labels(w)
        );
        w.click("catalog-detail-builtin-codex-cab", cx);
        w.render_frame(cx);
        assert!(w.try_find("catalog-drawer-draft-claude").is_some());
        assert!(w.try_find("catalog-drawer-draft-codex").is_some());
        w.click("catalog-drawer-draft-claude", cx);
        w.render_frame(cx);
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("page-claude-code").is_some()
            && w.try_find("profile-prefilled-draft-banner").is_some()
    });
    cx.update_window(h, |_, w, cx| {
        let banner = w
            .find("profile-prefilled-draft-banner")
            .label()
            .unwrap()
            .to_owned();
        assert!(banner.contains("Codex.cab"), "banner={banner}");
        assert!(banner.contains("Local"), "banner={banner}");
        let (name, base_url, credential) = shell
            .read(cx)
            .configurations_for_test()
            .read(cx)
            .draft_fields_for_test(cx);
        assert_eq!(name, "Codex.cab");
        assert_eq!(base_url, "https://codex.cab");
        assert!(credential.is_empty(), "credential must remain empty");

        let rendered = labels(w);
        for sentinel in [
            "sentinel-cookie-alpha-001",
            "sentinel-token-beta",
            "sentinel-api-user-999",
        ] {
            assert!(!rendered.contains(sentinel), "secret leaked: {sentinel}");
        }

        // 未保存前磁盘文件与修订号零变化。
        assert_eq!(
            read_profiles_state(&source),
            (before_bytes.clone(), before_version.clone())
        );

        // 取消时先提示放弃确认，选择保留则草稿不变，确认放弃后无副作用。
        w.click("profile-editor-cancel", cx);
        w.render_frame(cx);
        assert!(w.try_find("profile-confirmation").is_some());
        w.click("profile-confirm-cancel", cx);
        w.render_frame(cx);
        assert!(w.try_find("profile-prefilled-draft-banner").is_some());
        w.click("profile-editor-cancel", cx);
        w.render_frame(cx);
        w.click("profile-confirm", cx);
        w.render_frame(cx);
        assert!(w.try_find("profile-prefilled-draft-banner").is_none());
    })
    .unwrap();

    // 再从抽屉带入 Codex 配置方案。
    cx.update_window(h, |_, w, cx| {
        w.click("nav-checkin", cx);
        w.render_frame(cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-tab-providers").is_some());
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-tab-providers", cx);
        w.render_frame(cx);
        // suspend() 保留原有筛选词，可直接打开或先清除后重新搜索。
        if w.try_find("catalog-detail-builtin-codex-cab").is_none() {
            w.click("catalog-clear", cx);
            w.render_frame(cx);
            w.click("catalog-search", cx);
            w.input("codex", cx);
            w.render_frame(cx);
        }
        w.click("catalog-detail-builtin-codex-cab", cx);
        w.render_frame(cx);
        w.click("catalog-drawer-draft-codex", cx);
        w.render_frame(cx);
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("page-codex").is_some() && w.try_find("profile-prefilled-draft-banner").is_some()
    });
    cx.update_window(h, |_, w, cx| {
        let (name, base_url, credential) = shell
            .read(cx)
            .configurations_for_test()
            .read(cx)
            .draft_fields_for_test(cx);
        assert_eq!(name, "Codex.cab");
        assert_eq!(base_url, "https://codex.cab");
        assert!(credential.is_empty());
        w.click("profile-editor-cancel", cx);
        w.render_frame(cx);
        w.click("profile-confirm", cx);
        w.render_frame(cx);
        w.remove_window();
    })
    .unwrap();

    let payloads = emitted.lock().unwrap();
    assert_eq!(payloads.len(), 2);
    assert_eq!(payloads[0].platform, Platform::Claude);
    assert_eq!(payloads[1].platform, Platform::Codex);
    for draft in payloads.iter() {
        let dbg = format!("{draft:?}");
        for sentinel in [
            "sentinel-cookie-alpha-001",
            "sentinel-token-beta",
            "sentinel-api-user-999",
        ] {
            assert!(!dbg.contains(sentinel), "draft leaked: {sentinel}");
        }
    }
    assert_eq!(read_profiles_state(&source), (before_bytes, before_version));
    assert_eq!(
        serde_json::to_value(checkin_repo::get_all_providers(&db).unwrap()).unwrap(),
        before_providers
    );
    assert_eq!(
        serde_json::to_value(checkin_repo::get_all_accounts(&db).unwrap()).unwrap(),
        before_accounts
    );
    owner.shutdown();
}

#[gpui_kit::test]
fn configured_provider_rows_gate_draft_actions_by_declaration_and_safety(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let (source, before_bytes, before_version) = seed_profiles(root.path());

    let mut valid = CheckinProvider::new("Valid CodexCab".into(), "https://codex.cab".into());
    valid.builtin_id = Some("builtin-codex-cab".into());
    let db = configured(root.path(), &valid);
    let mut invalid =
        CheckinProvider::new("Invalid CodexCab".into(), "http://insecure.invalid".into());
    invalid.builtin_id = Some("builtin-codex-cab".into());
    checkin_repo::insert_provider(&db, &invalid).unwrap();
    let custom = CheckinProvider::new(
        "Manual Custom".into(),
        "https://custom.example.invalid".into(),
    );
    checkin_repo::insert_provider(&db, &custom).unwrap();

    let (h, shell) = open_shell_with_source(cx, &owner, source.clone(), 1280., 800.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-tab-providers").is_some());
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-tab-providers", cx);
        w.render_frame(cx);
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("checkin-provider-address-0").is_some()
    });
    cx.update_window(h, |_, w, cx| {
        let valid_idx = provider_row_index(w, "Valid CodexCab");
        let invalid_idx = provider_row_index(w, "Invalid CodexCab");
        let custom_idx = provider_row_index(w, "Manual Custom");

        assert!(
            w.try_find(format!("checkin-provider-draft-claude-{valid_idx}"))
                .is_some()
        );
        assert!(
            w.try_find(format!("checkin-provider-draft-codex-{valid_idx}"))
                .is_some()
        );

        assert!(
            w.try_find(format!("checkin-provider-draft-claude-{invalid_idx}"))
                .is_none()
        );
        assert!(
            w.try_find(format!(
                "checkin-provider-draft-blocked-claude-{invalid_idx}"
            ))
            .is_some()
        );
        let reason = w
            .find(format!(
                "checkin-provider-draft-reason-claude-{invalid_idx}"
            ))
            .label()
            .unwrap()
            .to_owned();
        assert!(
            reason.contains("Review provider address"),
            "reason={reason}"
        );
        // 相同禁用原因按原因去重，不在同一提供商卡片内重复渲染两行警告
        assert!(
            w.try_find(format!("checkin-provider-draft-reason-codex-{invalid_idx}"))
                .is_none()
        );

        assert!(
            w.try_find(format!("checkin-provider-draft-claude-{custom_idx}"))
                .is_none()
        );
        assert!(
            w.try_find(format!("checkin-provider-draft-codex-{custom_idx}"))
                .is_none()
        );

        let btn_id = format!("checkin-provider-draft-codex-{valid_idx}");
        for _ in 0..8 {
            if w.find(btn_id.clone()).visible() {
                break;
            }
            w.scroll(
                "checkin-page",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::px(0.),
                    gpui_kit::px(-240.),
                )),
                cx,
            );
            w.render_frame(cx);
        }
        w.click(btn_id, cx);
        w.render_frame(cx);
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("page-codex").is_some() && w.try_find("profile-prefilled-draft-banner").is_some()
    });
    cx.update_window(h, |_, w, cx| {
        let (name, base_url, credential) = shell
            .read(cx)
            .configurations_for_test()
            .read(cx)
            .draft_fields_for_test(cx);
        assert_eq!(name, "Valid CodexCab");
        assert_eq!(base_url, "https://codex.cab");
        assert!(credential.is_empty());
        assert_eq!(read_profiles_state(&source), (before_bytes, before_version));
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn dirty_draft_guard_blocks_silent_overwrite_and_discards_only_on_confirm(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let (source, before_bytes, before_version) = seed_profiles(root.path());
    let (h, shell) = open_shell_with_source(cx, &owner, source.clone(), 1280., 800.);

    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-claude-code", cx);
        w.render_frame(cx);
        w.click("tool-profiles", cx);
        w.render_frame(cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("profile-create").is_some());
    cx.update_window(h, |_, w, cx| {
        w.click("profile-create", cx);
        w.render_frame(cx);
        w.click("profile-name", cx);
        w.input("DIRTY_USER_DRAFT", cx);
        w.render_frame(cx);

        let draft = PlatformProfileDraft {
            platform: Platform::Codex,
            suggested_name: "Codex.cab".into(),
            base_url: "https://codex.cab".into(),
            source_provider_name: "Codex.cab".into(),
        };
        let checkin = shell.read(cx).checkin_for_test();
        checkin.update(cx, |view, cx| view.emit_profile_draft(draft.clone(), cx));
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("profile-navigation-confirmation").is_some()
    });
    cx.update_window(h, |_, w, cx| {
        assert!(w.try_find("page-claude-code").is_some());

        // 选择继续编辑：原草稿完整保留。
        w.click("profile-navigation-cancel", cx);
        w.render_frame(cx);
        assert!(w.try_find("profile-navigation-confirmation").is_none());
        assert!(w.try_find("page-claude-code").is_some());
        assert_eq!(
            shell
                .read(cx)
                .configurations_for_test()
                .read(cx)
                .draft_fields_for_test(cx)
                .0,
            "DIRTY_USER_DRAFT"
        );

        // 再次发出并按 Escape：同样不静默覆盖。
        let draft = PlatformProfileDraft {
            platform: Platform::Codex,
            suggested_name: "Codex.cab".into(),
            base_url: "https://codex.cab".into(),
            source_provider_name: "Codex.cab".into(),
        };
        let checkin = shell.read(cx).checkin_for_test();
        checkin.update(cx, |view, cx| view.emit_profile_draft(draft, cx));
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("profile-navigation-confirmation").is_some()
    });
    cx.update_window(h, |_, w, cx| {
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        w.press("escape", cx);
        w.render_frame(cx);
        assert!(w.try_find("profile-navigation-confirmation").is_none());
        assert!(w.try_find("page-claude-code").is_some());
        assert_eq!(
            shell
                .read(cx)
                .configurations_for_test()
                .read(cx)
                .draft_fields_for_test(cx)
                .0,
            "DIRTY_USER_DRAFT"
        );

        // 明确点击丢弃并离开：跳转目标平台并加载新预填草稿，凭据为空，零磁盘写入。
        let draft = PlatformProfileDraft {
            platform: Platform::Codex,
            suggested_name: "Codex.cab".into(),
            base_url: "https://codex.cab".into(),
            source_provider_name: "Codex.cab".into(),
        };
        let checkin = shell.read(cx).checkin_for_test();
        checkin.update(cx, |view, cx| view.emit_profile_draft(draft, cx));
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("profile-navigation-confirmation").is_some()
    });
    cx.update_window(h, |_, w, cx| {
        w.click("profile-navigation-discard", cx);
        w.render_frame(cx);
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("page-codex").is_some() && w.try_find("profile-prefilled-draft-banner").is_some()
    });
    cx.update_window(h, |_, w, cx| {
        let (name, base_url, credential) = shell
            .read(cx)
            .configurations_for_test()
            .read(cx)
            .draft_fields_for_test(cx);
        assert_eq!(name, "Codex.cab");
        assert_eq!(base_url, "https://codex.cab");
        assert!(credential.is_empty());
        assert_eq!(read_profiles_state(&source), (before_bytes, before_version));
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn prefilled_draft_displays_active_ssh_environment_label(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let (source, before_bytes, before_version) = seed_profiles(root.path());
    let (h, shell) = open_shell_with_source(cx, &owner, source.clone(), 1280., 800.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-claude-code", cx);
        w.render_frame(cx);
        w.click("tool-profiles", cx);
        w.render_frame(cx);
        let draft = PlatformProfileDraft {
            platform: Platform::Claude,
            suggested_name: "Clove".into(),
            base_url: "https://clove.cc.cd".into(),
            source_provider_name: "Clove".into(),
        };
        shell
            .read(cx)
            .configurations_for_test()
            .update(cx, |view, cx| {
                view.open_prefilled_draft(draft, "staging-ssh".into(), w, cx);
            });
        w.render_frame(cx);
        assert!(
            w.find("profile-prefilled-draft-banner")
                .label()
                .unwrap()
                .contains("staging-ssh")
        );
        assert!(
            w.find("profile-prefilled-draft-env")
                .label()
                .unwrap()
                .contains("staging-ssh")
        );
        assert!(
            shell
                .read(cx)
                .configurations_for_test()
                .read(cx)
                .draft_fields_for_test(cx)
                .2
                .is_empty()
        );
        assert_eq!(read_profiles_state(&source), (before_bytes, before_version));
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}
