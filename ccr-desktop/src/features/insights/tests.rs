#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use crate::runtime::{ConfigSource, insights::InsightsPaths};
use ccr_app::runtime::RuntimeOwner;
use ccr_db::database::{
    create_pool,
    repositories::usage_repo::{AgentSessionArchiveRow, UsageSourceState},
};
use ccr_usage::fixtures::{SeedBucket, create_projection_db, seed_bucket};
use gpui_kit::{
    TestAppContext, WindowOptions,
    test::{TestAppContextExt, TestWindowExt},
};
use std::time::Duration;

fn services(owner: &RuntimeOwner, root: &std::path::Path) -> Services {
    Services::new(
        owner.handle(),
        ConfigSource::Fixture {
            profiles: root.join("profiles.toml"),
            registry: root.join("config.toml"),
            delay: Duration::ZERO,
        },
    )
    .with_insights_paths(InsightsPaths {
        usage_root: root.join("llmusage"),
        archive_db: root.join("archive.db"),
        provider_home: root.join("home"),
    })
}

#[gpui_kit::test]
async fn import_controls_reject_fixture_then_reattach_and_cancel_retained_work(
    cx: &mut TestAppContext,
) {
    use crate::runtime::insights::import::Status;
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("llmusage")).unwrap();
    std::fs::create_dir_all(root.path().join("home")).unwrap();
    let services = services(&owner, root.path());
    let requests = InsightsRequests::new(&services);
    let (handle, shell) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| {
                crate::shell::Shell::new_with_preferences(
                    services.clone(),
                    Ok(Default::default()),
                    window,
                    cx,
                )
            })
        })
        .unwrap()
    });
    let view = cx.update(|cx| shell.read(cx).insights_view());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-usage", cx);
        window.click("usage-range-menu", cx);
        window.click("usage-range-90", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.click("insights-refresh", cx);
        assert_eq!(requests.import_snapshot().status, Status::Idle);
        assert!(window.try_find("insights-import-confirmation").is_none());
        for _ in 0..64 {
            if window.find("usage-sync-menu").focused() == Some(true) {
                break;
            }
            window.press("tab", cx);
        }
        assert_eq!(window.find("usage-sync-menu").focused(), Some(true));
        window.press("shift-tab", cx);
        assert_ne!(window.find("usage-sync-menu").focused(), Some(true));
        window.click("usage-sync-menu", cx);
        window.render_frame(cx);
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        assert_eq!(window.find("insights-import-dismiss").focused(), Some(true));
        assert_eq!(requests.import_snapshot().status, Status::Idle);
        assert!(
            window
                .find("insights-import-confirmation")
                .label()
                .is_some_and(|label| label.contains("All sources")
                    && label.contains("30 days")
                    && label.contains("Fixture"))
        );
        window.press("tab", cx);
        assert_eq!(window.find("insights-import-source").focused(), Some(true));
        window.press("shift-tab", cx);
        assert_eq!(window.find("insights-import-dismiss").focused(), Some(true));
        window.press("escape", cx);
        assert_eq!(window.find("usage-sync-menu").focused(), Some(true));
        assert!(window.try_find("insights-import-confirmation").is_none());
        window.press("enter", cx);
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        assert_eq!(window.find("insights-import-dismiss").focused(), Some(true));
        window.press("enter", cx);
        assert_eq!(window.find("usage-sync-menu").focused(), Some(true));
        assert!(window.try_find("insights-import-confirmation").is_none());
        window.press("enter", cx);
        window.click("insights-import", cx);
        assert_eq!(requests.import_snapshot().status, Status::Idle);
        assert!(
            window
                .find("insights-import-availability")
                .label()
                .is_some_and(|label| label.contains("disabled for fixture"))
        );
    })
    .unwrap();
    assert_eq!(requests.import_snapshot().status, Status::Idle);
    requests.fixture_import(true);
    cx.update_window(handle, |_, window, cx| {
        window.click("insights-import-source", cx);
        window.render_frame(cx);
        window.click("insights-import-source-codex", cx);
        window.render_frame(cx);
        window.click("insights-import-days-7", cx);
        window.render_frame(cx);
        assert_eq!(requests.import_snapshot().status, Status::Idle);
        assert!(
            window
                .find("insights-import-confirmation")
                .label()
                .is_some_and(|label| label.contains("Codex") && label.contains("Last 7 days"))
        );
        window.click("insights-import", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, _| {
        requests.import_snapshot().status == Status::Running
    })
    .await;
    assert_eq!(
        requests.import_snapshot().options.source,
        Some(SourceKind::Codex)
    );
    assert_eq!(requests.import_snapshot().options.recent_days, 7);
    cx.update_window(handle, |_, window, cx| {
        let environment = services.environment();
        services.select_environment(ccr_app::runtime::EnvironmentId::Local("other".into()));
        window.render_frame(cx);
        assert!(
            window.try_find("insights-import-status").is_none(),
            "another environment exposed the running import"
        );
        assert!(window.try_find("insights-import-cancel").is_none());
        assert_eq!(requests.import_snapshot().status, Status::Running);
        assert_eq!(
            requests.start_import(RequestKey {
                environment: services.environment(),
                platform: Platform::Claude,
                generation: 99,
                request_id: 99,
            }),
            Err(crate::runtime::insights::import::Failure::Busy),
            "display isolation must preserve global import admission"
        );
        services.select_environment(environment);
        window.render_frame(cx);
    })
    .unwrap();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("insights-import-confirmation").is_none());
        window.click("usage-sync-menu", cx);
        window.click("insights-import-source", cx);
        assert!(window.try_find("insights-import-source-claude").is_none());
        window.click("insights-import-dismiss", cx);
        window.click("insights-policies-tab", cx);
        window.render_frame(cx);
        window.click("insights-usage", cx);
        window.render_frame(cx);
        window.click("insights-import-cancel", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, _| {
        requests.import_snapshot().status == Status::Cancelled
    })
    .await;
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("insights-import-status").is_some());
        assert_eq!(
            window.find("usage-range-menu").label(),
            Some("Last 90 days")
        );
        let environment = services.environment();
        services.select_environment(ccr_app::runtime::EnvironmentId::Local("other".into()));
        window.render_frame(cx);
        assert!(
            window.try_find("insights-import-status").is_none(),
            "another environment exposed the import terminal"
        );
        assert!(window.try_find("insights-import-cancel").is_none());
        assert_eq!(requests.import_snapshot().status, Status::Cancelled);
        services.select_environment(environment);
        services.select_environment(ccr_app::runtime::EnvironmentId::Ssh("another-host".into()));
        view.update(cx, |this, cx| this.suspend(cx));
        window.render_frame(cx);
        assert!(
            window.try_find("insights-import-status").is_none(),
            "standalone offline view exposed another environment's import"
        );
        assert!(window.try_find("insights-import").is_none());
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[cfg(windows)]
#[test]
fn usage_sync_keyboard_path_fits_windows_stack() {
    // Native debug starts with a 1 MiB main stack. Normal test workers have
    // more room, so replay the existing keyboard flow at the native limit.
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "features::insights::tests::import_controls_reject_fixture_then_reattach_and_cancel_retained_work",
        ])
        .env("RUST_MIN_STACK", "1048576")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "1 MiB usage interaction failed: {}\n{stdout}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr),
    );
}

#[gpui_kit::test]
async fn shell_usage_exposes_policy_writes_without_a_usage_database(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let executor = owner.handle();
    let root = tempfile::tempdir().unwrap();
    let (handle, _) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| {
                crate::shell::Shell::new_with_preferences(
                    services(&owner, root.path()),
                    Ok(Default::default()),
                    window,
                    cx,
                )
            })
        })
        .unwrap()
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-usage", cx);
        assert!(window.try_find("tool-install").is_some());
        assert!(window.try_find("insights-capabilities").is_some());
        assert!(window.try_find("insights-observer-tab").is_some());
        assert_eq!(
            window.find("insights-policies-tab").label(),
            Some("Budget and pricing")
        );
        window.click("insights-policies-tab", cx);
        assert!(window.try_find("insights-policies").is_some());
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, _| {
        executor.active_tasks() == 0
    })
    .await;
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        // kit 0.12 起输入框的可观测节点统一为 `input-state`，以所属 View 作为唯一作用域。
        let node = gpui_kit::base::test_support::snapshots(window)
            .into_iter()
            .find(|node| node.label() == Some("Budget patch or pricing JSON"))
            .unwrap();
        let draft = node.path()[node.path().len() - 2].clone();
        window.within(draft).click("input-state", cx);
        window.press("ctrl-a", cx);
        window.input(r#"{"dailyLimit":17.25}"#, cx);
        window.click("policy-save-budget", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, _| {
        executor.active_tasks() == 0
    })
    .await;
    let budget = root.path().join("home/.claude/budget.toml");
    assert_eq!(
        ccr_store::BudgetManager::new(budget)
            .unwrap()
            .get_config()
            .daily_limit,
        Some(17.25)
    );
    cx.update_window(handle, |_, window, cx| {
        window.click("insights-usage", cx);
        assert!(window.try_find("insights-policies").is_none());
        assert!(window.try_find("insights-refresh").is_some());
        window.remove_window();
    })
    .unwrap();
    assert!(!root.path().join("llmusage").exists());
    assert!(!root.path().join("archive.db").exists());
    owner.shutdown();
}
#[gpui_kit::test]
async fn rendered_usage_controls_read_fixture_filters_and_keep_exact_costs(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let paths = create_projection_db(&root.path().join("llmusage"));
    let connection = rusqlite::Connection::open(&paths.db_path).unwrap();
    seed_bucket(
        &connection,
        &SeedBucket {
            cost_with_cache_usd: 0.123456789,
            pricing_status: "static".into(),
            pricing_source: Some("static-v1".into()),
            ..Default::default()
        },
    );
    connection.close().unwrap();
    let before = std::fs::read(&paths.db_path).unwrap();
    let (handle, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| InsightsView::new(services(&owner, root.path()), window, cx))
        })
        .unwrap()
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("insights-usage", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        assert!(view.read(cx).error.is_none());
        assert!(view.read(cx).summary().contains("100"));
        window.render_frame(cx);
        assert!(view.read(cx).section == Section::Sources);
        assert_eq!(
            window.find("insights-section-Sources").checked(),
            Some(true)
        );
        assert_eq!(window.find("insights-section-Daily").checked(), Some(false));
        assert_eq!(
            window.find("insights-section-Models").checked(),
            Some(false)
        );
        window.click("insights-section-Daily", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(view.read(cx).section == Section::Trends);
        assert_eq!(
            window.find("insights-section-Sources").checked(),
            Some(false)
        );
        assert_eq!(window.find("insights-section-Daily").checked(), Some(true));
        assert_eq!(
            window.find("insights-section-Models").checked(),
            Some(false)
        );
        window.click("insights-section-Models", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(view.read(cx).section == Section::Models);
        assert_eq!(
            window.find("insights-section-Sources").checked(),
            Some(false)
        );
        assert_eq!(window.find("insights-section-Daily").checked(), Some(false));
        assert_eq!(window.find("insights-section-Models").checked(), Some(true));
        window.click("insights-row:gpt-5", cx);
        window.render_frame(cx);
        assert!(window.find("insights-exact-detail").visible());
        assert!(view.read(cx).details(0).join(" ").contains("0.123456789"));
        assert!(view.read(cx).details(0).join(" ").contains("static-v1"));
        view.update(cx, |this, cx| {
            this.fields[2].update(cx, |state, cx| {
                state.set_value("not-this-provider", window, cx)
            });
            this.fields[4].update(cx, |state, cx| state.set_value("2026-07-01", window, cx));
            this.fields[5].update(cx, |state, cx| state.set_value("2026-07-01", window, cx));
        });
        window.click("insights-refresh", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        assert!(view.read(cx).error.is_none());
        assert_eq!(view.read(cx).row_count(), 0);
        view.update(cx, |this, cx| {
            this.fields[2].update(cx, |state, cx| state.set_value("openai", window, cx));
        });
        window.render_frame(cx);
        window.click("insights-refresh", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(view.read(cx).row_count(), 1);
        assert_eq!(view.read(cx).row(0).unwrap().left, "100");
        view.update(cx, |this, cx| {
            this.suspend(cx);
            assert!(this.snapshot.is_none());
            assert!(this.selected.is_none());
            assert!(!this.detail_open);
        });
        window.remove_window();
    })
    .unwrap();
    assert_eq!(before, std::fs::read(paths.db_path).unwrap());
    owner.shutdown();
}
#[gpui_kit::test]
fn archive_candidate_rows_are_virtualized_and_keyboard_selection_uses_opaque_ids(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let now = chrono::Utc::now();
    let rows = (0..10_000)
        .map(|i| AgentSessionArchiveRow {
            archive_id: format!("as-fixture-{i:05}"),
            session_id: format!("session-{i}"),
            platform: if i % 2 == 0 { "pi" } else { "omp" }.into(),
            source_variant: "fixture".into(),
            title: Some(format!("Archive fixture {i}")),
            cwd: String::new(),
            has_display_counts: false,
            activity_known: true,
            message_count: i,
            user_message_count: i,
            assistant_message_count: 0,
            tool_use_count: 0,
            created_at: now,
            updated_at: now,
            source_state: UsageSourceState::Live,
            source_fidelity: "partial".into(),
        })
        .collect();
    let (handle, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| {
                let mut view = InsightsView::new(services(&owner, root.path()), window, cx);
                view.page = InsightsPage::Sessions;
                view.snapshot = Some(Arc::new(InsightsSnapshot::Sessions {
                    page: ccr_app::sessions::SessionPage {
                        items: rows,
                        next_cursor: None,
                        off_page_title: None,
                    },
                    statuses: Vec::new(),
                    archive_present: true,
                    index: None,
                    indexed: true,
                }));
                view
            })
        })
        .unwrap()
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(view.read(cx).rendered_rows > 0 && view.read(cx).rendered_rows < 100);
        view.update(cx, |this, cx| this.focus_main(window, cx));
        window.press("down", cx);
        window.press("down", cx);
        assert_eq!(view.read(cx).selected.as_deref(), Some("as-fixture-00001"));
        assert!(view.read(cx).row(1).unwrap().label.starts_with("omp"));
        window.press("escape", cx);
        assert!(view.read(cx).selected.is_none());
        view.update(cx, |this, cx| this.suspend(cx));
        assert!(view.read(cx).snapshot.is_none());
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn records_last_page_renders_its_row_after_a_scrolled_full_page(cx: &mut TestAppContext) {
    use ccr_usage::fixtures::{SeedEvent, seed_event};
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let paths = create_projection_db(&root.path().join("llmusage"));
    let pool = create_pool(&paths.db_path, None).unwrap();
    for i in 0..101 {
        seed_event(
            &pool.get().unwrap(),
            &SeedEvent {
                event_key: format!("page-event-{i:03}"),
                ..Default::default()
            },
        );
    }
    drop(pool);
    let (handle, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| InsightsView::new(services(&owner, root.path()), window, cx))
        })
        .unwrap()
    });
    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |this, cx| {
            this.section = Section::Logs;
            this.set_page(InsightsPage::Usage, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(view.read(cx).row_count(), 100);
        view.read(cx)
            .scroll
            .scroll_to_item_strict(99, gpui_kit::ScrollStrategy::Bottom);
        window.render_frame(cx);
        let last = view.read(cx).row_key(99).unwrap().to_string();
        assert!(
            window
                .find(SharedString::from(format!("insights-row:{last}")))
                .visible()
        );
        window.click("insights-next", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(view.read(cx).row_count(), 1);
        window.render_frame(cx);
        let final_key = view.read(cx).row_key(0).unwrap().to_string();
        assert!(
            window
                .find(SharedString::from(format!("insights-row:{final_key}")))
                .visible()
        );
        assert!(view.read(cx).rendered_rows > 0);
        assert!(!view.read(cx).has_next());
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn rendered_archive_drill_in_pages_real_provider_messages_and_clears_plaintext(
    cx: &mut TestAppContext,
) {
    use ccr_db::database::{
        migrations::run_all_migrations,
        repositories::usage_repo::{self, UsageSessionArchiveEntry},
    };
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let source = home.join(".codex/sessions/2026/09/24/rollout-native.jsonl");
    std::fs::create_dir_all(source.parent().unwrap()).unwrap();
    let line = "{\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"scoped native transcript\"}]}}\n";
    std::fs::write(&source, line.repeat(250)).unwrap();
    let original = std::fs::read(&source).unwrap();
    let pool = create_pool(&root.path().join("archive.db"), None).unwrap();
    run_all_migrations(&pool.get().unwrap(), root.path()).unwrap();
    let now = chrono::Utc::now();
    let registry = ccr_store::sessions::AgentSessionProviderRegistry::new(home.clone())
        .without_environment_overrides();
    let discovered = registry
        .discover(AgentSessionAgentId::Codex)
        .unwrap()
        .remove(0);
    let fingerprint = registry.quick_fingerprint(&discovered).unwrap();
    let path = discovered.physical_path.to_string_lossy().to_string();
    // Archive identity is the provider's exact path, not a manually mixed Windows string.
    let id = usage_repo::agent_session_archive_id("codex", &path, "");
    usage_repo::upsert_session_archive_entry(
        &pool.get().unwrap(),
        &UsageSessionArchiveEntry {
            archive_id: id.clone(),
            session_id: "rollout-native".into(),
            platform: "codex".into(),
            title: Some("Native archive fixture".into()),
            cwd: String::new(),
            file_path: path,
            file_hash: Some(fingerprint.clone()),
            source_variant: "codex-live".into(),
            source_kind: "file".into(),
            source_member_id: String::new(),
            source_size: None,
            source_mtime_ns: None,
            source_stat_hash: Some(fingerprint),
            message_count: 250,
            user_message_count: 250,
            assistant_message_count: 0,
            tool_use_count: 0,
            source_fidelity: "partial".into(),
            created_at: now,
            updated_at: now,
            source_state: UsageSourceState::Live,
            last_seen_at: Some(now),
            raw_deleted_at: None,
            archived_at: now,
        },
    )
    .unwrap();
    drop(pool);
    let (handle, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| InsightsView::new(services(&owner, root.path()), window, cx))
        })
        .unwrap()
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("insights-sessions", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        assert!(view.read(cx).error.is_none());
        assert_eq!(view.read(cx).row_count(), 1);
        window.render_frame(cx);
        let key = SharedString::from(format!("insights-row:{id}"));
        let label = window.find(key.clone()).label().unwrap().to_owned();
        assert!(label.contains("codex") && !label.contains("Native archive fixture"));
        window.click(key, cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading
    })
    .await;
    let first_keys = cx
        .update_window(handle, |_, window, cx| {
            assert!(view.read(cx).error.is_none());
            assert_eq!(view.read(cx).row_count(), 100);
            assert!(view.read(cx).summary().contains("partial"));
            let keys = (0..100)
                .map(|i| view.read(cx).row_key(i).unwrap().to_string())
                .collect::<Vec<_>>();
            window.render_frame(cx);
            window.click(SharedString::from(format!("insights-row:{}", keys[0])), cx);
            window.render_frame(cx);
            assert!(window.find("insights-exact-detail").visible());
            assert!(
                view.read(cx)
                    .details(0)
                    .join(" ")
                    .contains("scoped native transcript")
            );
            window.click("insights-next", cx);
            keys
        })
        .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(view.read(cx).row_count(), 100);
        assert!((0..100).all(|i| {
            !first_keys
                .iter()
                .any(|key| Some(key.as_str()) == view.read(cx).row_key(i))
        }));
        window.render_frame(cx);
        window.click("insights-usage", cx);
        assert!(view.read(cx).snapshot.is_none());
        assert!(view.read(cx).selected.is_none());
        assert!(!view.read(cx).detail_open);
        view.update(cx, |this, cx| this.suspend(cx));
        window.remove_window();
    })
    .unwrap();
    assert_eq!(original, std::fs::read(source).unwrap());
    owner.shutdown();
}

#[gpui_kit::test]
async fn platform_import_locks_source_and_keeps_read_only_report_after_partial_sync(
    cx: &mut TestAppContext,
) {
    use crate::runtime::insights::import::{Scenario, Status, ToolUpdate};
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let usage = create_projection_db(&root.path().join("llmusage"));
    let original_db = std::fs::read(&usage.db_path).unwrap();
    std::fs::create_dir_all(root.path().join("home")).unwrap();
    let services = services(&owner, root.path()).with_import_fixture(Some(Scenario::Partial));
    let requests = InsightsRequests::new(&services);
    let (handle, _) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(
                    gpui_kit::Bounds::centered(None, gpui_kit::size(px(960.), px(640.)), cx),
                )),
                ..WindowOptions::default()
            },
            cx,
            |window, cx| {
                cx.new(|cx| {
                    crate::shell::Shell::new_with_preferences(
                        services,
                        Ok(Default::default()),
                        window,
                        cx,
                    )
                })
            },
        )
        .unwrap()
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-codex", cx);
        if !window.find("tool-platform-usage").visible() {
            window.scroll(
                "platform-tab-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(-800.), px(0.))),
                cx,
            );
            window.render_frame(cx);
        }
        window.click("tool-platform-usage", cx);
        window.render_frame(cx);
        assert!(window.find("usage-sync-menu").visible());
        window.click("usage-range-menu", cx);
        window.click("usage-range-90", cx);
        window.click("usage-sync-menu", cx);
        window.click("insights-import-source", cx);
        assert!(window.try_find("insights-import-source-claude").is_none());
        assert!(window.try_find("insights-import-source-claude").is_none());
        assert!(
            window
                .find("insights-import-confirmation")
                .label()
                .is_some_and(|label| label.contains("Codex") && label.contains("Last 30 days"))
        );
        assert_eq!(requests.import_snapshot().status, Status::Idle);
        assert!(window.find("insights-import").visible());
        window.click("insights-import", cx);
        window.render_frame(cx);
        assert!(window.find("insights-import-cancel").visible());
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window
            .try_find("insights-import-status")
            .is_some_and(|node| {
                node.label().is_some_and(|label| {
                    label.contains("Import partially completed")
                        && label.contains("Source errors 1")
                })
            })
    })
    .await;
    assert_eq!(requests.import_snapshot().status, Status::Finished);
    assert_eq!(
        requests.import_snapshot().options.source,
        Some(SourceKind::Codex)
    );
    assert_eq!(requests.import_snapshot().options.recent_days, 30);
    assert!(matches!(
        requests.import_snapshot().tools,
        ToolUpdate::NotStarted
    ));
    cx.update_window(handle, |_, window, _| {
        assert_eq!(
            window.find("usage-range-menu").label(),
            Some("Last 90 days")
        );
        assert!(window.try_find("insights-import-cancel").is_none());
        window.remove_window();
    })
    .unwrap();
    assert_eq!(std::fs::read(&usage.db_path).unwrap(), original_db);
    assert!(!root.path().join("observer.db").exists());
    owner.shutdown();
}
