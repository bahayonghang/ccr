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
            this.snapshot = Some(super::Arc::new(super::InsightsSnapshot::Sessions {
                page: super::SessionPage {
                    items: vec![],
                    next_cursor: None,
                },
                statuses: statuses(),
                indexed: false,
            }));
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
async fn indexed_codex_heading_keeps_room_beside_actions_without_exposing_prompt(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let (_root, owner, services, _, id) =
        crate::runtime::insights::session_operations::tests::fixture();
    let (handle, _) = super::open_shell_and_select_session(
        cx,
        services,
        Default::default(),
        1280.,
        800.,
        Some(&id),
    )
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let heading = window.find("session-detail-title");
        let actions = window.find("session-export").bounds();
        let title = heading.bounds();
        assert!(title.size.width > px(0.) && title.size.height > px(0.));
        assert!(title.right() <= actions.left() || title.bottom() <= actions.top());
        super::assert_snapshots_exclude_body(window, &["private synthetic transcript"], "title");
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
