use super::{empty_services, inject, open_view, row, statuses};
use crate::locales::Language;
use ccr_app::runtime::RuntimeOwner;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, TestAppContext, px};

#[gpui_kit::test]
fn pending_unindexed_and_filtered_empty_are_distinct_and_clear_keeps_scope(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let (handle, view) = open_view(cx, empty_services(&owner, root.path()), 960., 640.);
    cx.update_window(handle, |_, window, cx| {
        cx.set_global(Language::Chinese);
        view.update(cx, |this, cx| {
            this.open_platform(
                super::InsightsPage::Sessions,
                super::Platform::Claude,
                window,
                cx,
            );
            inject(this, vec![], statuses(), None);
            this.loading = true;
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(
            window.find("session-page-count").label(),
            Some("正在读取归档…")
        );
        assert!(window.try_find("session-list-empty").is_none());
        view.update(cx, |this, cx| {
            this.loading = false;
            inject(this, vec![], statuses(), None);
            let Some(super::InsightsSnapshot::Sessions { indexed, .. }) =
                this.snapshot.as_mut().and_then(super::Arc::get_mut)
            else {
                panic!("expected a fresh session fixture");
            };
            *indexed = false;
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(window.find("session-page-count").label(), Some(""));
        assert_eq!(
            window.find("session-list-empty").label(),
            Some("会话尚未索引。")
        );
        assert!(window.try_find("session-filter-clear").is_none());
        view.update(cx, |this, cx| {
            inject(this, vec![], statuses(), None);
            this.cursor = Some("older".into());
            this.source_state = Some("missing");
            this.fidelity = Some("partial");
            this.fields[6].update(cx, |state, cx| state.set_value("query", window, cx));
            cx.notify();
        });
        window.render_frame(cx);
        // 匹配项可能因新活动移回首页，旧游标之后没有行不代表全局无匹配。
        assert_eq!(
            window.find("session-list-empty").label(),
            Some("本页没有已索引会话。")
        );
        assert!(window.find("session-first-page").visible());
        assert!(window.find("session-filter-clear").visible());
        view.update(cx, |this, cx| {
            this.cursor = None;
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(
            window.find("session-list-empty").label(),
            Some("没有已索引会话匹配这些筛选。")
        );
        window.click("session-filter-clear", cx);
        let request = view.update(cx, |this, cx| this.session_list_request(cx).unwrap());
        assert_eq!(
            request.agents,
            Some(vec![super::AgentSessionAgentId::Claude])
        );
        assert!(request.cursor.is_none() && request.query.is_none());
        assert!(request.fidelity.is_none() && request.source_state.is_none());
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn rereading_the_same_query_keeps_cached_rows_and_provider_filters(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let (handle, view) = open_view(cx, empty_services(&owner, root.path()), 1280., 800.);
    cx.update_window(handle, |_, window, cx| {
        cx.set_global(Language::English);
        view.update(cx, |this, cx| {
            inject(this, vec![row(0, "Cached")], statuses(), None);
            cx.notify();
        });
        window.render_frame(cx);
        assert!(window.find("insights-row:as-test-000").visible());
        // 在同一帧检查请求已发出、异步结果尚未回到视图的状态。
        view.update(cx, |this, cx| this.refresh(cx));
        window.render_frame(cx);
        assert_eq!(
            window.find("session-page-count").label(),
            Some("Reading the archive…")
        );
        assert!(window.find("insights-row:as-test-000").visible());
        assert!(window.find("session-provider-codex").visible());
        assert!(window.try_find("session-list-empty").is_none());
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn missing_source_reading_still_filters_and_clears_the_archive(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let (handle, view) = open_view(cx, empty_services(&owner, root.path()), 1280., 800.);
    let chip = "session-provider-claude";
    cx.update_window(handle, |_, window, cx| {
        for (language, label, mut readings) in [
            (Language::English, "Claude · unknown", vec![]),
            (Language::Chinese, "Claude · 未知", statuses()),
        ] {
            cx.set_global(language);
            readings.retain(|s| s.agent != super::AgentSessionAgentId::Claude);
            view.update(cx, |this, cx| {
                inject(this, vec![row(0, "Cached")], readings, None);
                cx.notify();
            });
            window.render_frame(cx);
            assert!(window.find("insights-row:as-test-000").visible());
            assert_eq!(window.find(chip).label(), Some(label));
            assert_eq!(window.find(chip).checked(), Some(false));
            window.click(chip, cx);
            window.render_frame(cx);
            assert_eq!(window.find(chip).checked(), Some(true));
            assert_eq!(
                super::requested_agents(&view, cx),
                Some(vec![super::AgentSessionAgentId::Claude])
            );
            window.click(chip, cx);
            window.render_frame(cx);
            assert_eq!(window.find(chip).checked(), Some(false));
            assert_eq!(super::requested_agents(&view, cx), None);
        }
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn locked_provider_reports_unknown_without_borrowing_another_reading(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let (handle, view) = open_view(cx, empty_services(&owner, root.path()), 960., 640.);
    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |this, cx| {
            this.open_platform(
                super::InsightsPage::Sessions,
                super::Platform::Claude,
                window,
                cx,
            );
            let mut readings = statuses();
            readings.retain(|s| s.agent != super::AgentSessionAgentId::Claude);
            inject(this, vec![row(0, "Cached")], readings, None);
            cx.notify();
        });
        for (language, label) in [
            (
                Language::English,
                "Showing Claude sessions · Source scan: unknown",
            ),
            (Language::Chinese, "只显示 Claude 会话 · 来源探测：未知"),
        ] {
            cx.set_global(language);
            view.update(cx, |_, cx| cx.notify());
            window.render_frame(cx);
            assert_eq!(window.find("session-providers-locked").label(), Some(label));
            assert!(window.try_find("session-providers").is_none());
            assert_eq!(
                super::requested_agents(&view, cx),
                Some(vec![super::AgentSessionAgentId::Claude])
            );
        }
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn unreadable_provider_only_describes_known_error_categories(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let (handle, view) = open_view(cx, empty_services(&owner, root.path()), 1280., 800.);
    cx.update_window(handle, |_, window, cx| {
        for (category, english, chinese) in [
            (
                Some("discovery_failed"),
                "Source scan failed",
                "来源探测失败",
            ),
            (Some("permission_denied"), "Permission denied", "权限不足"),
            (
                Some("permission_denied:synthetic-private"),
                "Unknown error",
                "未知错误",
            ),
            (None, "Unknown error", "未知错误"),
        ] {
            for (language, label, tip) in [
                (Language::English, "Claude · unreadable", english),
                (Language::Chinese, "Claude · 不可读", chinese),
            ] {
                cx.set_global(language);
                view.update(cx, |this, cx| {
                    let failed = super::status(
                        super::AgentSessionAgentId::Claude,
                        super::ProviderAvailability::Error,
                        0,
                        category,
                    );
                    inject(this, vec![row(0, "Cached")], vec![failed], None);
                    cx.notify();
                });
                window.render_frame(cx);
                let chip = window.find("session-provider-claude");
                assert_eq!(chip.label(), Some(label));
                assert!(chip.description() == Some(tip));
            }
        }
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn source_scan_and_archive_page_have_separate_localized_units(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let (handle, view) = open_view(cx, empty_services(&owner, root.path()), 960., 640.);
    for (language, group, sources, missing, page, order) in [
        (
            Language::English,
            "Source scan · Filter archive",
            "Codex · 3 sources",
            "Grok · not installed",
            "1 session on this page · Indexed total unknown",
            "Latest activity first · Local time",
        ),
        (
            Language::Chinese,
            "来源探测 · 筛选归档",
            "Codex · 3 个来源",
            "Grok · 未安装",
            "本页 1 条会话 · 索引总数未知",
            "最近活动优先 · 本地时间",
        ),
    ] {
        cx.update_window(handle, |_, window, cx| {
            cx.set_global(language);
            view.update(cx, |this, cx| {
                let mut history = row(0, "archived");
                history.platform = "grok".into();
                history.source_variant = "grok-bundle".into();
                history.source_state = super::UsageSourceState::Missing;
                inject(this, vec![history], statuses(), Some("older".into()));
                cx.notify();
            });
            window.render_frame(cx);
            assert_eq!(window.find("session-page-count").label(), Some(page));
            assert_eq!(window.find("session-activity-order").label(), Some(order));
            assert_eq!(window.find("session-providers").label(), Some(group));
            assert_eq!(window.find("session-provider-codex").label(), Some(sources));
            assert_eq!(window.find("session-provider-grok").label(), Some(missing));
            assert!(window.find("insights-row:as-test-000").visible());
            let toolbar = window.find("session-toolbar").bounds();
            let count = window.find("session-page-count").bounds();
            assert!(count.right() <= toolbar.right() && count.bottom() <= toolbar.bottom());
        })
        .unwrap();
    }
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn indexed_codex_heading_wraps_actions_without_exposing_prompt(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (_root, owner, services, _, id) =
        crate::runtime::insights::session_operations::tests::fixture();
    // Headless 与 Windows 字宽不同；1440 的分栏恰好能排下三颗按钮。
    for (width, height) in [(1280., 800.), (1440., 800.), (960., 640.)] {
        let (handle, _) = super::open_shell_and_select_session(
            cx,
            services.clone(),
            Default::default(),
            width,
            height,
            Some(&id),
        )
        .await;
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let heading = window.find("session-detail-heading").bounds();
            let title = window.find("session-detail-title").bounds();
            // 至少容纳 16 个全宽标题字；只有省略号也会得到非零布局宽度。
            assert!(
                title.size.width >= px(256.) && title.size.height > px(0.),
                "title: {title:?}, heading: {heading:?}"
            );
            let id = window.find("session-detail-id").bounds();
            let variant = window.find("session-detail-variant").bounds();
            assert!(id.size.width >= px(80.) && id.right() <= variant.left());
            assert!(id.top() >= title.bottom() && variant.top() >= title.bottom());
            assert!(variant.right() <= heading.right());
            for action in ["session-export", "session-clone", "session-trash"] {
                let button = window.find(action).bounds();
                if width >= super::theme::SPLIT_WIDTH {
                    assert!(button.top() >= id.bottom().max(variant.bottom()));
                } else {
                    assert!(button.left() >= title.right() || button.top() >= variant.bottom());
                }
                assert!(button.left() >= heading.left() && button.right() <= heading.right());
            }
            let counts = window.find("session-detail-counts").bounds();
            let transcript = window.find("session-transcript").bounds();
            assert!(counts.bottom() <= transcript.top() && transcript.size.height > px(0.));
            super::assert_snapshots_exclude_body(
                window,
                &["private synthetic transcript"],
                "title",
            );
            window.remove_window();
        })
        .unwrap();
    }
    owner.shutdown();
}

#[gpui_kit::test]
async fn large_type_keeps_the_second_of_two_sessions_clickable(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (_root, owner, services, info) = super::super::heavy_fixture::build_in_tempdir(1);
    let mut prefs = crate::runtime::preferences::DesktopPreferences::default();
    prefs.typography.ui_size = 20;
    for (width, height, mono_size, language) in [
        (1280., 800., 20, Language::English),
        (1200., 640., 12, Language::Chinese),
        (1200., 640., 20, Language::English),
        (1280., 640., 20, Language::English),
        (960., 640., 20, Language::Chinese),
        (960., 640., 20, Language::English),
    ] {
        prefs.typography.mono_size = mono_size;
        prefs.language = language;
        let (handle, view) = super::open_shell_and_select_session(
            cx,
            services.clone(),
            prefs.clone(),
            width,
            height,
            (width >= super::theme::SPLIT_WIDTH).then_some(info.heavy_archive_id.as_str()),
        )
        .await;
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(view.read(cx).row_count(), 2);
            let id = view.read(cx).row_key(1).unwrap().to_owned();
            let key = gpui_kit::SharedString::from(format!("insights-row:{id}"));
            let cards = window.find("session-cards").bounds();
            let second = window.find(key.clone()).bounds();
            let page = window.find("session-page").bounds();
            assert_ne!(view.read(cx).detail.archive_id.as_ref(), Some(&id));
            assert!(second.size.height > px(super::theme::TWO_LINE_ROW_HEIGHT));
            assert!(
                cards.intersect(&page).contains(&second.center()),
                "{width}x{height}: {cards:?} {second:?} {page:?}"
            );
            window.click(key, cx);
            window.render_frame(cx);
            assert_eq!(
                view.read(cx).detail.archive_id.as_deref(),
                Some(id.as_str())
            );
            assert!(window.find("session-detail-title").visible());
            window.remove_window();
        })
        .unwrap();
    }
    owner.shutdown();
}

#[gpui_kit::test]
fn legacy_activity_and_private_project_paths_do_not_mislead_on_hover(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let (handle, view) = open_view(cx, empty_services(&owner, root.path()), 1280., 800.);
    let mut item = row(0, "fixture");
    item.platform = "codex".into();
    item.activity_known = false;
    item.source_state = ccr_db::database::repositories::usage_repo::UsageSourceState::Missing;
    item.source_fidelity = "full".into();
    item.cwd = "private-project".into();
    let tips = |window: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
        window.render_frame(cx);
        let bg = gpui_kit::Background::from(crate::theme::layers(cx).tip.color());
        window
            .painted_quads()
            .into_iter()
            .filter(|q| q.background == bg)
            .count()
    };
    let before = cx
        .update_window(handle, |_, window, cx| {
            view.update(cx, |this, cx| {
                inject(this, vec![item], statuses(), None);
                cx.notify();
            });
            let n = tips(window, cx);
            assert!(
                window
                    .find("session-row-cwd:as-test-000")
                    .bounds()
                    .size
                    .width
                    > px(0.)
            );
            window.hover("session-row-cwd:as-test-000", cx);
            n
        })
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(800));
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(tips(window, cx), before);
        let option = window.find("insights-row:as-test-000");
        assert!(
            option
                .label()
                .unwrap()
                .contains("Last activity (local) unknown")
        );
        assert!(!option.label().unwrap().contains("private-project"));
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn task_titles_are_visual_only_and_leave_space_for_local_activity(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let (handle, view) = open_view(cx, empty_services(&owner, root.path()), 1200., 800.);
    let mut item = row(0, &"synthetic-prompt-问题".repeat(100));
    item.cwd = "synthetic-path/".repeat(100);
    item.updated_at = "2024-12-31T23:59:58Z".parse().unwrap();
    let local = item.updated_at.with_timezone(&chrono::Local);
    let expected = local.format("%Y-%m-%d %H:%M:%S").to_string();
    view.update(cx, |this, cx| {
        crate::theme::apply_typography(
            &crate::runtime::preferences::TypographyPreferences {
                ui_size: 20,
                mono_size: 20,
                ..Default::default()
            },
            cx,
        );
        inject(this, vec![item], statuses(), None);
        cx.notify();
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("insights-row:as-test-000", cx);
        window.render_frame(cx);
        let option = window.find("insights-row:as-test-000");
        assert_eq!(option.selected(), Some(true));
        let label = option.label().unwrap();
        assert!(!label.contains("synthetic-prompt"));
        assert!(!label.contains("synthetic-path"));
        assert!(label.contains(&expected));
        let title = window.find("session-row-title:as-test-000").bounds();
        let time = window.find("session-row-activity:as-test-000").bounds();
        assert!(title.size.width > px(0.) && title.right() <= time.left());
        assert!(time.size.width > px(0.) && time.right() <= option.bounds().right());
        assert!(window.find("session-detail-title").visible());
        for node in gpui_kit::base::test_support::snapshots(window) {
            for field in [node.label(), node.value()].into_iter().flatten() {
                assert!(!field.contains("synthetic-prompt"));
            }
        }
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}
