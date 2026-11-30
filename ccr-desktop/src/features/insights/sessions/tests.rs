//! Agent sessions page: filters, split pane, drill-in and list semantics.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::features::insights::{InsightsPage, InsightsView, Surface};
use crate::runtime::insights::{InsightsPaths, InsightsSnapshot};
use crate::runtime::{ConfigSource, Services};
use crate::shell::Shell;
use crate::theme;
use ccr_app::runtime::{Platform, RuntimeOwner};
use ccr_app::sessions::SessionPage;
use ccr_db::database::repositories::usage_repo::{AgentSessionArchiveRow, UsageSourceState};
use ccr_store::sessions::{AgentSessionAgentId, AgentSessionProviderStatus, ProviderAvailability};
use gpui_kit::test::{TestAppContextExt, TestWindowExt};
use gpui_kit::{
    AnyWindowHandle, AppContext, Entity, SharedString, TestAppContext, WindowBounds, WindowOptions,
    px, size,
};
use std::sync::Arc;
use std::time::Duration;

/// Services whose archive does not exist: list reads fail, so tests inject snapshots.
fn empty_services(owner: &RuntimeOwner, root: &std::path::Path) -> Services {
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

fn sized(width: f32, height: f32) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(gpui_kit::Bounds::new(
            gpui_kit::point(px(0.), px(0.)),
            size(px(width), px(height)),
        ))),
        ..Default::default()
    }
}

fn open_view(
    cx: &mut TestAppContext,
    services: Services,
    width: f32,
    height: f32,
) -> (AnyWindowHandle, Entity<InsightsView>) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::init(cx);
        let (handle, view) = gpui_kit::open_window(sized(width, height), cx, |window, cx| {
            cx.new(|cx| InsightsView::new(services, window, cx))
        })
        .unwrap();
        (handle, view)
    })
}

/// The full shell at a window size; returns its Insights entity for state checks.
fn open_shell(
    cx: &mut TestAppContext,
    services: Services,
    width: f32,
    height: f32,
) -> (AnyWindowHandle, Entity<InsightsView>) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        let (handle, shell) = gpui_kit::open_window(sized(width, height), cx, |window, cx| {
            cx.new(|cx| Shell::new_with_preferences(services, Ok(Default::default()), window, cx))
        })
        .unwrap();
        let insights = shell.read(cx).insights_view();
        (handle, insights)
    })
}

fn row(index: usize, title: &str) -> AgentSessionArchiveRow {
    let now = chrono::Utc::now();
    AgentSessionArchiveRow {
        archive_id: format!("as-test-{index:03}"),
        session_id: format!("session-{index}"),
        platform: "claude".into(),
        source_variant: "claude-code".into(),
        title: Some(title.into()),
        cwd: "D:\\Documents\\research\\thesis".into(),
        message_count: 272,
        user_message_count: 100,
        assistant_message_count: 172,
        tool_use_count: 18,
        created_at: now,
        updated_at: now,
        source_state: UsageSourceState::Live,
        source_fidelity: "partial".into(),
    }
}

fn status(
    agent: AgentSessionAgentId,
    availability: ProviderAvailability,
    sources: usize,
    error: Option<&str>,
) -> AgentSessionProviderStatus {
    AgentSessionProviderStatus {
        agent,
        availability,
        variants: Vec::new(),
        source_count: sources,
        fidelity: None,
        error_category: error.map(str::to_string),
    }
}

fn statuses() -> Vec<AgentSessionProviderStatus> {
    vec![
        status(
            AgentSessionAgentId::Grok,
            ProviderAvailability::NotInstalled,
            0,
            None,
        ),
        status(
            AgentSessionAgentId::Claude,
            ProviderAvailability::NoData,
            0,
            None,
        ),
        status(
            AgentSessionAgentId::Codex,
            ProviderAvailability::Available,
            3,
            None,
        ),
        status(
            AgentSessionAgentId::Kimi,
            ProviderAvailability::Error,
            0,
            Some("permission_denied"),
        ),
    ]
}

/// 直接放入一页列表快照；不发起读取。
fn inject(
    view: &mut InsightsView,
    items: Vec<AgentSessionArchiveRow>,
    statuses: Vec<AgentSessionProviderStatus>,
    next_cursor: Option<String>,
) {
    view.surface = Surface::Sessions;
    view.page = InsightsPage::Sessions;
    view.snapshot = Some(Arc::new(InsightsSnapshot::Sessions {
        page: SessionPage { items, next_cursor },
        statuses,
        indexed: true,
    }));
}

fn requested_agents(
    view: &Entity<InsightsView>,
    cx: &mut gpui_kit::App,
) -> Option<Vec<AgentSessionAgentId>> {
    view.update(cx, |this, cx| this.session_list_request(cx).unwrap().agents)
}

#[gpui_kit::test]
fn provider_chips_toggle_several_agents_into_the_request(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let (handle, view) = open_view(cx, empty_services(&owner, root.path()), 1280., 800.);
    view.update(cx, |this, cx| {
        inject(this, vec![row(0, "Fixture")], statuses(), None);
        cx.notify();
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(requested_agents(&view, cx), None);
        assert_eq!(window.find("session-provider-codex").checked(), Some(false));
        assert_eq!(
            window.find("session-provider-codex").label(),
            Some("Codex · 3 sources")
        );
        window.click("session-provider-codex", cx);
        assert_eq!(
            requested_agents(&view, cx),
            Some(vec![AgentSessionAgentId::Codex])
        );
        window.render_frame(cx);
        assert_eq!(window.find("session-provider-codex").checked(), Some(true));
        // 无文件的提供方仍可选，且与已选的并存：多选。
        window.click("session-provider-claude", cx);
        assert_eq!(
            requested_agents(&view, cx),
            Some(vec![
                AgentSessionAgentId::Claude,
                AgentSessionAgentId::Codex
            ])
        );
        window.render_frame(cx);
        window.click("session-provider-codex", cx);
        assert_eq!(
            requested_agents(&view, cx),
            Some(vec![AgentSessionAgentId::Claude])
        );
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn not_installed_and_unreadable_provider_chips_cannot_be_selected(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let (handle, view) = open_view(cx, empty_services(&owner, root.path()), 1280., 800.);
    view.update(cx, |this, cx| {
        inject(this, vec![row(0, "Fixture")], statuses(), None);
        cx.notify();
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let generation = view.read(cx).generation;
        assert_eq!(
            window.find("session-provider-grok").label(),
            Some("Grok · not installed")
        );
        assert_eq!(
            window.find("session-provider-kimi").label(),
            Some("Kimi · unreadable")
        );
        // 禁用的 chip 没有焦点绑定，激活也不会改筛选或发起读取。
        for id in ["session-provider-grok", "session-provider-kimi"] {
            assert_eq!(window.find(id).focused(), None);
            assert_eq!(window.find(id).checked(), Some(false));
            window.click(id, cx);
        }
        assert_eq!(view.read(cx).generation, generation);
        assert_eq!(requested_agents(&view, cx), None);
        assert_eq!(window.find("session-provider-codex").focused(), Some(false));
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn platform_scope_locks_the_provider_and_states_it_in_one_line(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let (handle, view) = open_view(cx, empty_services(&owner, root.path()), 1280., 800.);
    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |this, cx| {
            this.open_platform(InsightsPage::Sessions, Platform::Claude, window, cx);
            inject(this, vec![row(0, "Fixture")], statuses(), None);
            cx.notify();
        });
        window.render_frame(cx);
        assert!(window.try_find("session-provider-codex").is_none());
        assert!(window.try_find("session-providers").is_none());
        assert_eq!(
            window.find("session-providers-locked").label(),
            Some("Showing Claude sessions")
        );
        assert_eq!(
            requested_agents(&view, cx),
            Some(vec![AgentSessionAgentId::Claude])
        );
        view.update(cx, |this, cx| {
            this.toggle_session_agent(AgentSessionAgentId::Codex, cx)
        });
        assert_eq!(
            requested_agents(&view, cx),
            Some(vec![AgentSessionAgentId::Claude])
        );
        // 回到全局页：锁定解除，chip 重新出现。
        view.update(cx, |this, cx| {
            this.open_global(InsightsPage::Sessions, window, cx);
            inject(this, vec![row(0, "Fixture")], statuses(), None);
            cx.notify();
        });
        window.render_frame(cx);
        assert!(window.try_find("session-providers-locked").is_none());
        assert!(window.try_find("session-provider-codex").is_some());
        assert_eq!(requested_agents(&view, cx), None);
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn long_titles_stay_on_one_line_inside_the_row(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let (handle, view) = open_view(cx, empty_services(&owner, root.path()), 1280., 800.);
    let long = "Investigate why the incremental archive refresh skips restored sessions ".repeat(6);
    // 第 0 行带很长的项目路径，第 1 行没有路径；两行的摘要文字相同。
    let mut deep = row(0, &long);
    deep.cwd = r"D:\Documents\LYH\research\thesis\chapters\".repeat(8);
    let mut bare = row(1, &long);
    bare.cwd = String::new();
    view.update(cx, |this, cx| {
        inject(this, vec![deep, bare], statuses(), None);
        cx.notify();
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let row = window.find("insights-row:as-test-000").bounds();
        let title = window.find("session-row-title:as-test-000").bounds();
        assert_eq!(row.size.height, px(theme::TWO_LINE_ROW_HEIGHT));
        assert!(
            title.size.width <= row.size.width,
            "title {title:?} wider than row {row:?}"
        );
        assert!(title.right() <= row.right());
        // 单行：标题高度就是一行 20px，不会折成两行把第二行挤出 60px 的行。
        assert!(title.size.height <= px(20.), "title wraps: {title:?}");
        // 第二行：摘要保持自然宽度（与无路径的行一样宽），只有路径被省略。
        let meta = window.find("session-row-meta:as-test-000").bounds();
        let natural = window.find("session-row-meta:as-test-001").bounds();
        assert_eq!(meta.size.width, natural.size.width, "metadata compressed");
        let cwd = window.find("session-row-cwd:as-test-000").bounds();
        assert!(cwd.left() >= meta.right(), "path overlaps metadata");
        assert!(cwd.right() <= row.right(), "path overflows the row");
        assert!(window.try_find("session-row-cwd:as-test-001").is_none());
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn paging_bar_follows_the_next_cursor_and_the_first_page(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let (handle, view) = open_view(cx, empty_services(&owner, root.path()), 1280., 800.);
    view.update(cx, |this, cx| {
        inject(
            this,
            vec![row(0, "First")],
            statuses(),
            Some("cursor".into()),
        );
        cx.notify();
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("insights-next").visible());
        assert!(window.try_find("session-first-page").is_none());
        assert!(window.find("session-page-count").bounds().size.width > px(0.));
        view.update(cx, |this, cx| {
            inject(this, vec![row(0, "Last")], statuses(), None);
            cx.notify();
        });
        window.render_frame(cx);
        assert!(window.try_find("insights-next").is_none());
        assert!(window.try_find("session-paging").is_none());
        // 不在第一页时可以回到最新一页。
        view.update(cx, |this, cx| {
            this.cursor = Some("cursor".into());
            cx.notify();
        });
        window.render_frame(cx);
        assert!(window.find("session-first-page").visible());
        assert!(window.try_find("insights-next").is_none());
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn search_typing_waits_for_the_debounce_and_enter_reads_at_once(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let (handle, view) = open_view(cx, empty_services(&owner, root.path()), 1280., 800.);
    view.update(cx, |this, cx| {
        inject(this, vec![row(0, "Fixture")], statuses(), None);
        cx.notify();
    });
    let generation = cx
        .update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("insights-filter-6", cx);
            window.input("arc", cx);
            view.read(cx).generation
        })
        .unwrap();
    cx.executor()
        .advance_clock(super::state::SEARCH_DEBOUNCE - Duration::from_millis(1));
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |this, _| this.generation), generation);
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    // 连续三个字符只在最后一次输入后查询一次。
    assert_eq!(
        view.read_with(cx, |this, _| this.generation),
        generation + 1
    );
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("insights-filter-6", cx);
        window.input("h", cx);
    })
    .unwrap();
    cx.run_until_parked();
    // 输入已经排上防抖，但时钟没走：此刻还没有查询。
    let before = view.read_with(cx, |this, _| this.generation);
    cx.update_window(handle, |_, window, cx| window.press("enter", cx))
        .unwrap();
    cx.run_until_parked();
    // Enter 不等防抖，立即查询一次。
    let generation = before + 1;
    assert_eq!(view.read_with(cx, |this, _| this.generation), generation);
    // Enter 让未到期的防抖 token 过期，到期后不再查询。
    cx.executor()
        .advance_clock(super::state::SEARCH_DEBOUNCE * 2);
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |this, _| this.generation), generation);
    let query =
        cx.update(|cx| view.update(cx, |this, cx| this.session_list_request(cx).unwrap().query));
    assert_eq!(query.as_deref(), Some("arch"));
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}

/// 真实归档 + 一个不存在的行：快速连续选择只显示后一个；列表刷新与筛选丢弃在途详情。
#[gpui_kit::test]
async fn detail_slot_keeps_only_the_latest_selection_and_list_changes_drop_it(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let (_root, owner, services, _, id) =
        crate::runtime::insights::session_operations::tests::fixture();
    let (handle, view) = open_view(cx, services, 1280., 800.);
    view.update(cx, |this, cx| this.open_product(InsightsPage::Sessions, cx));
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading
    })
    .await;
    // 在真实行之后追加一个归档里不存在的行。
    view.update(cx, |this, cx| {
        let (items, statuses) = match this.snapshot.as_deref() {
            Some(InsightsSnapshot::Sessions { page, statuses, .. }) => {
                (page.items.clone(), statuses.clone())
            }
            _ => panic!("sessions snapshot"),
        };
        let mut items = items;
        let mut missing = items[0].clone();
        missing.archive_id = "as-missing-fixture".into();
        items.push(missing);
        inject(this, items, statuses, None);
        cx.notify();
    });
    // 先选不存在的行，再选真实行：只显示真实行的详情。
    view.update(cx, |this, cx| {
        this.select(1, cx);
        this.select(0, cx);
    });
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).detail.loading
    })
    .await;
    std::thread::sleep(Duration::from_millis(100));
    cx.run_until_parked();
    view.read_with(cx, |this, _| {
        assert_eq!(this.detail.archive_id.as_deref(), Some(id.as_str()));
        assert_eq!(
            this.session_detail()
                .map(|detail| detail.archive_id.as_str()),
            Some(id.as_str())
        );
        assert!(this.detail.error.is_none());
        // 打开详情不清列表快照。
        assert!(matches!(
            this.snapshot.as_deref(),
            Some(InsightsSnapshot::Sessions { .. })
        ));
    });
    // 反过来：先真实行、再不存在的行，晚到的真实详情不得出现。
    view.update(cx, |this, cx| {
        this.select(0, cx);
        this.select(1, cx);
    });
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).detail.loading
    })
    .await;
    std::thread::sleep(Duration::from_millis(100));
    cx.run_until_parked();
    view.read_with(cx, |this, _| {
        assert_eq!(
            this.detail.archive_id.as_deref(),
            Some("as-missing-fixture")
        );
        assert!(this.session_detail().is_none());
        assert!(this.detail.error.is_some());
    });
    // 列表翻页保留详情槽。
    view.update(cx, |this, cx| {
        this.select(0, cx);
    });
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        view.read(cx).session_detail().is_some()
    })
    .await;
    view.update(cx, |this, cx| {
        let items = match this.snapshot.as_deref() {
            Some(InsightsSnapshot::Sessions { page, .. }) => page.items.clone(),
            _ => panic!("sessions snapshot"),
        };
        inject(this, items, statuses(), Some("next".into()));
        this.next(cx);
        assert_eq!(this.cursor.as_deref(), Some("next"));
        assert!(this.session_detail().is_some());
    });
    // 在途详情遇到列表刷新：详情槽清空，晚到的响应被丢弃。
    view.update(cx, |this, cx| {
        this.select(0, cx);
        assert!(this.detail.loading);
        this.refresh(cx);
        assert!(this.detail.archive_id.is_none());
        assert!(this.detail.task.is_none());
        assert!(!this.detail.loading);
    });
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading
    })
    .await;
    std::thread::sleep(Duration::from_millis(100));
    cx.run_until_parked();
    view.read_with(cx, |this, _| {
        assert!(this.session_detail().is_none());
        assert!(this.detail.archive_id.is_none());
    });
    // 筛选变化同样关闭详情。
    view.update(cx, |this, cx| {
        this.select(0, cx);
        this.set_session_fidelity(Some("partial"), cx);
        assert!(this.detail.archive_id.is_none());
        assert_eq!(
            this.session_list_request(cx).unwrap().fidelity.as_deref(),
            Some("partial")
        );
    });
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}

/// 宽窗打开会话后列表仍在；列表与 pane 按 3:2 并排。
#[gpui_kit::test]
async fn wide_windows_keep_the_list_beside_the_opened_session(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (_root, owner, services, _, id) =
        crate::runtime::insights::session_operations::tests::fixture();
    let row = SharedString::from(format!("insights-row:{id}"));
    for (width, height) in [(1280., 800.), (2000., 1080.)] {
        let (handle, view) = open_shell(cx, services.clone(), width, height);
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("nav-agent-sessions", cx);
        })
        .unwrap();
        let wanted = row.clone();
        cx.wait_for(handle, Duration::from_secs(10), move |window, _| {
            window.try_find(wanted.clone()).is_some()
        })
        .await;
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            // 未打开会话：空态 pane 与列表同一列宽规则。
            let list = window.find("session-list").bounds();
            let empty = window.find("session-pane-empty").bounds();
            let body = window.find("session-body").bounds();
            assert!(list.bottom() < body.bottom(), "few rows must hug content");
            assert!(
                empty.bottom() < body.bottom(),
                "empty pane must hug content"
            );
            let ratio = f32::from(list.size.width) / f32::from(empty.size.width);
            assert!((ratio - 1.5).abs() < 0.01, "list/empty ratio {ratio}");
            window.click(row.clone(), cx);
        })
        .unwrap();
        cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
            view.read(cx).session_detail().is_some()
        })
        .await;
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let list = window.find("session-list").bounds();
            let pane = window.find("session-pane").bounds();
            println!(
                "{width}x{height}: session-list {} wide, session-pane {} wide",
                f32::from(list.size.width),
                f32::from(pane.size.width)
            );
            assert_eq!(list.top(), pane.top());
            assert_eq!(pane.left() - list.right(), px(theme::SECTION_GAP));
            assert!(list.size.width >= px(theme::LIST_MIN_WIDTH));
            assert!(pane.size.width >= px(theme::DETAIL_MIN_WIDTH));
            let ratio = f32::from(list.size.width) / f32::from(pane.size.width);
            assert!((ratio - 1.5).abs() < 0.01, "list/pane ratio {ratio}");
            assert!(window.find(row.clone()).visible());
            assert!(window.try_find("insights-back").is_none());
            assert!(window.find("session-transcript").visible());
            let variant = window
                .find("session-detail-variant")
                .label()
                .unwrap()
                .to_string();
            assert_eq!(variant, "Codex · codex-live");
            let counts = window
                .find("session-detail-counts")
                .label()
                .unwrap()
                .to_string();
            assert!(counts.contains("messages"), "{counts}");
            assert!(
                !counts.contains("Codex") && !counts.contains("codex-live"),
                "detail counts repeat the tag: {counts}"
            );
            // Codex 操作在 pane 头部，决策控件不落在折叠线以下。
            for id in ["session-export", "session-detail-title"] {
                let node = window.find(id).bounds();
                assert!(node.left() >= pane.left() && node.right() <= pane.right());
                assert!(node.bottom() <= px(height), "{id} below the fold");
            }
            let page = window.find("session-page").bounds();
            assert!(list.left() >= page.left() && pane.right() <= page.right());
            window.remove_window();
        })
        .unwrap();
    }
    owner.shutdown();
}

/// 窄窗：打开会话即 drill-in，焦点进入 pane；返回后焦点回到列表；离页后延迟回调不抢焦点。
#[gpui_kit::test]
async fn narrow_windows_drill_in_and_return_to_the_list(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (_root, owner, services, _, id) =
        crate::runtime::insights::session_operations::tests::fixture();
    let row = SharedString::from(format!("insights-row:{id}"));
    let (handle, view) = open_shell(cx, services, 960., 640.);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-agent-sessions", cx);
    })
    .unwrap();
    let wanted = row.clone();
    cx.wait_for(handle, Duration::from_secs(10), move |window, _| {
        window.try_find(wanted.clone()).is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.find("session-cards").bounds().top() < px(640. * 0.45),
            "first row must be above 45% height"
        );
        assert!(window.try_find("session-pane").is_none());
        assert!(window.try_find("session-pane-empty").is_none());
        window.click(row.clone(), cx);
        window.render_frame(cx);
        assert!(window.try_find("session-list").is_none());
        assert!(window.find("session-pane").visible());
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        assert_eq!(window.find("insights-back").focused(), Some(true));
        // 只筛选隐藏列表的控件不占详情的高度。
        assert!(window.try_find("session-providers").is_none());
        assert!(window.try_find("insights-filter-6").is_none());
        assert!(window.try_find("session-toolbar").is_none());
        assert!(window.find("session-title").visible());
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        view.read(cx).session_detail().is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let pane = window.find("session-pane").bounds();
        let page = window.find("session-page").bounds();
        assert!(pane.right() <= page.right(), "no horizontal overflow");
        window.click("insights-back", cx);
        window.render_frame(cx);
        assert!(window.try_find("session-pane").is_none());
        assert!(window.find(row.clone()).visible());
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        assert_eq!(window.find("session-listbox").focused(), Some(true));
        assert_eq!(view.read(cx).selected.as_deref(), Some(id.as_str()));
        assert!(window.find("session-providers").visible());
        assert!(window.find("insights-filter-6").visible());
        // 键盘：Enter 打开当前选中行。
        window.press("enter", cx);
        window.render_frame(cx);
        assert!(window.find("session-pane").visible());
        window.click("insights-back", cx);
        window.render_frame(cx);
        // 离页后，延迟的 drill-in 焦点回调不抢走侧栏焦点。
        window.click(row.clone(), cx);
        window.click("nav-checkin", cx);
        assert_eq!(window.find("nav-checkin").focused(), Some(true));
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        assert_eq!(window.find("nav-checkin").focused(), Some(true));
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

/// 废纸篓：宽窗占 pane、窄窗在列表上方；恢复确认在长列表之前，焦点与主按钮都在视口内。
#[gpui_kit::test]
async fn trash_decisions_stay_above_the_long_list_in_the_split_pane(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (root, owner, services, _, _) =
        crate::runtime::insights::session_operations::tests::fixture();
    let trash =
        ccr_codex::CodexSessionTrashService::with_codex_home(root.path().join("home/.codex"));
    ccr_core::core::LockManager::with_scoped_directory(&root.path().join("locks"), || {
        trash.trash_sessions(["synthetic-session"])
    })
    .unwrap();
    for (width, height) in [(1280., 800.), (960., 640.)] {
        let (handle, view) = open_shell(cx, services.clone(), width, height);
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("nav-agent-sessions", cx);
        })
        .unwrap();
        cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
            !view.read(cx).loading
        })
        .await;
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("session-open-trash", cx);
        })
        .unwrap();
        cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
            view.read(cx).session_trash_loaded()
        })
        .await;
        // 长废纸篓：一页 6 行都渲染出来，确认区仍须在它们之前。
        view.update(cx, |this, cx| {
            this.repeat_session_trash(10_000);
            cx.notify();
        });
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("session-restore:5").is_some());
            assert!(window.find("session-trash-panel").visible());
            assert!(window.find("insights-filter-6").visible());
            assert!(window.find("session-trash-close").visible());
            if width >= theme::SPLIT_WIDTH {
                // 宽窗：废纸篓占 pane，列表在左。
                let list = window.find("session-list").bounds();
                let pane = window.find("session-pane").bounds();
                assert!(pane.left() > list.right());
            } else {
                // 窄窗：废纸篓在列表上方。
                let pane = window.find("session-pane").bounds();
                let list = window.find("session-list").bounds();
                assert!(pane.bottom() <= list.top());
            }
            window.click("session-restore:0", cx);
        })
        .unwrap();
        cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
            view.read(cx).session_restore_pending()
        })
        .await;
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.simulate_next_frame(cx);
            window.render_frame(cx);
            let confirm = window.find("session-restore-confirm").bounds();
            let first = window.find("session-restore:0").bounds();
            assert!(confirm.bottom() <= first.top(), "decision below the list");
            if width >= theme::SPLIT_WIDTH {
                assert!(confirm.bottom() <= px(height), "confirm below the fold");
                assert_eq!(window.find("session-restore-cancel").focused(), Some(true));
            }
            window.press("escape", cx);
            window.render_frame(cx);
            assert!(window.try_find("session-restore-confirm").is_none());
            window.click("session-trash-close", cx);
            window.render_frame(cx);
            assert!(window.try_find("session-trash-panel").is_none());
            assert!(!view.read(cx).session_ops_trash_open());
            window.remove_window();
        })
        .unwrap();
    }
    owner.shutdown();
}

/// 读取失败后保留最近提供方状态，筛选仍可操作，但不冒充已刷新列表。
#[gpui_kit::test]
async fn failed_list_read_keeps_provider_filters_and_codex_trash_visibility(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("archive.db"), b"invalid sqlite fixture").unwrap();
    let (handle, view) = open_view(cx, empty_services(&owner, root.path()), 1280., 800.);
    view.update(cx, |this, cx| {
        inject(this, vec![row(0, "Fixture")], statuses(), None);
        this.agents.insert(AgentSessionAgentId::Codex);
        this.submit(cx);
    });
    cx.wait_for(handle, Duration::from_secs(5), |_, cx| {
        !view.read(cx).loading
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(view.read(cx).error.is_some());
        assert_eq!(window.find("session-page-count").label(), Some(""));
        assert_eq!(window.find("session-provider-codex").checked(), Some(true));
        assert!(window.find("session-list-empty").visible());
        assert!(window.try_find("session-cards").is_none());
        assert!(window.try_find("session-pane-empty").is_none());
        assert!(window.find("session-open-trash").visible());
        view.update(cx, |this, cx| {
            inject(
                this,
                vec![row(0, "Fixture")],
                vec![status(
                    AgentSessionAgentId::Codex,
                    ProviderAvailability::NotInstalled,
                    0,
                    None,
                )],
                None,
            );
            this.error = None;
            cx.notify();
        });
        window.render_frame(cx);
        assert!(window.try_find("session-open-trash").is_none());
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

/// 多行时列表被可用高度约束，分页栏仍位于面板内。
#[gpui_kit::test]
fn many_session_rows_scroll_inside_the_content_sized_panel(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let (handle, view) = open_view(cx, empty_services(&owner, root.path()), 2000., 1080.);
    view.update(cx, |this, cx| {
        inject(
            this,
            (0..100).map(|i| row(i, "Fixture")).collect(),
            statuses(),
            Some("cursor".into()),
        );
        cx.notify();
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let list = window.find("session-list").bounds();
        let body = window.find("session-body").bounds();
        assert!(list.bottom() <= body.bottom());
        assert!(list.size.height < px(100. * theme::TWO_LINE_ROW_HEIGHT));
        assert!(window.find("session-paging").bounds().bottom() <= list.bottom());
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

/// 合成重会话 fixture 可直接在完整 Shell 中打开，首页呈现 100 条消息且决策控件在折叠线以上。
#[gpui_kit::test]
async fn heavy_session_fixture_opens_in_shell_with_100_messages_and_visible_controls(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let (_root, owner, services, info) = super::heavy_fixture::build_in_tempdir(2);
    let row = SharedString::from(format!("insights-row:{}", info.heavy_archive_id));
    let (handle, view) = open_shell(cx, services, 1280., 800.);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-agent-sessions", cx);
    })
    .unwrap();
    let wanted = row.clone();
    cx.wait_for(handle, Duration::from_secs(10), move |window, _| {
        window.try_find(wanted.clone()).is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(row.clone(), cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        view.read(cx).session_detail().is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let detail = view.read(cx).session_detail().unwrap();
        assert_eq!(detail.page.messages.len(), 100);
        assert!(detail.page.has_older);
        assert!(window.find("session-transcript").visible());
        let pane = window.find("session-pane").bounds();
        for id in [
            "session-detail-title",
            "session-export",
            "session-older-messages",
        ] {
            let bounds = window.find(id).bounds();
            assert!(bounds.left() >= pane.left() && bounds.right() <= pane.right());
            assert!(bounds.bottom() <= px(800.), "{id} below the fold");
        }
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

fn mounted_message_count(window: &gpui_kit::Window) -> usize {
    gpui_kit::base::test_support::snapshots(window)
        .iter()
        .filter(|node| {
            node.path()
                .last()
                .is_some_and(|id| id.to_string().starts_with("session-message:"))
        })
        .count()
}

fn dispatch_wheel(
    window: &mut gpui_kit::Window,
    position: gpui_kit::Point<gpui_kit::Pixels>,
    dy: f32,
    cx: &mut gpui_kit::App,
) {
    window.dispatch_event(
        gpui_kit::PlatformInput::ScrollWheel(gpui_kit::ScrollWheelEvent {
            position,
            delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(dy))),
            modifiers: gpui_kit::Modifiers::default(),
            touch_phase: gpui_kit::TouchPhase::Moved,
        }),
        cx,
    );
}

async fn open_shell_and_select_session(
    cx: &mut TestAppContext,
    services: Services,
    prefs: crate::runtime::preferences::DesktopPreferences,
    width: f32,
    height: f32,
    archive_id: Option<&str>,
) -> (AnyWindowHandle, Entity<InsightsView>) {
    let (handle, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        let (handle, shell) = gpui_kit::open_window(sized(width, height), cx, |window, cx| {
            cx.new(|cx| Shell::new_with_preferences(services, Ok(prefs), window, cx))
        })
        .unwrap();
        let insights = shell.read(cx).insights_view();
        (handle, insights)
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-agent-sessions", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading
    })
    .await;
    if let Some(archive_id) = archive_id {
        let row = SharedString::from(format!("insights-row:{archive_id}"));
        let wanted = row.clone();
        cx.wait_for(handle, Duration::from_secs(10), move |window, _| {
            window.try_find(wanted.clone()).is_some()
        })
        .await;
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click(row.clone(), cx);
        })
        .unwrap();
        cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
            view.read(cx).session_detail().is_some()
        })
        .await;
    }
    (handle, view)
}

/// 虚拟化：重会话打开后只挂载可见附近的 `session-message:*`，滚到底后最后一条消息可见。
#[gpui_kit::test]
async fn heavy_session_virtualizes_messages_and_reaches_the_last_message(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (_root, owner, services, info) = super::heavy_fixture::build_in_tempdir(2);
    let (first_ordinal, last_ordinal) = info.first_page_ordinal_range;
    let first_id = SharedString::from(format!("session-message:{first_ordinal}"));
    let last_id = SharedString::from(format!("session-message:{last_ordinal}"));
    let clipped_id = SharedString::from(format!("session-message:{}", info.clipped_ordinal));
    let mid_id = SharedString::from(format!("session-message:{}", first_ordinal + 30));

    let (handle, _view) = open_shell_and_select_session(
        cx,
        services,
        Default::default(),
        1280.,
        800.,
        Some(&info.heavy_archive_id),
    )
    .await;

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find(first_id.clone()).visible());
        let mounted = mounted_message_count(window);
        assert!(
            mounted > 0 && mounted < 20,
            "expected virtualized message count < 20, got {mounted}"
        );
        for distant in [mid_id.clone(), clipped_id.clone(), last_id.clone()] {
            assert!(
                window.try_find(distant.clone()).is_none(),
                "distant message {distant} must not be mounted at top"
            );
        }
        // 聚焦转录区并滚到底部，最后一条消息必须挂载且可见，首条卸载。
        window.click("session-transcript", cx);
        window.press("end", cx);
        window.render_frame(cx);
        assert!(
            window.find(last_id.clone()).visible(),
            "last message {last_id} must be visible after scrolling to bottom"
        );
        assert!(
            window.try_find(first_id.clone()).is_none(),
            "first message {first_id} must be unmounted at bottom"
        );
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

/// 1280×800 分栏 pane 下，固定决策区（确认、导出、更早的消息）位于折叠线以上且不随转录区滚动。
#[gpui_kit::test]
async fn split_pane_keeps_decision_controls_above_the_fold_for_heavy_session(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let (_root, owner, services, info) = super::heavy_fixture::build_in_tempdir(2);
    let (handle, view) = open_shell_and_select_session(
        cx,
        services,
        Default::default(),
        1280.,
        800.,
        Some(&info.heavy_archive_id),
    )
    .await;

    let (title_top_before, older_top_before) = cx
        .update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let pane = window.find("session-pane").bounds();
            let transcript = window.find("session-transcript").bounds();
            for id in [
                "session-detail-title",
                "session-export",
                "session-clone",
                "session-trash",
                "session-detail-counts",
                "session-older-messages",
            ] {
                let bounds = window.find(id).bounds();
                assert!(bounds.left() >= pane.left() && bounds.right() <= pane.right());
                assert!(
                    bounds.bottom() <= transcript.top(),
                    "{id} must stay above virtualized transcript"
                );
                assert!(bounds.bottom() <= px(800.), "{id} below the fold");
            }
            let title_top = window.find("session-detail-title").bounds().top();
            let older_top = window.find("session-older-messages").bounds().top();
            // 滚到转录底部时，上方固定决策区位置不变。
            window.click("session-transcript", cx);
            window.press("end", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find("session-detail-title").bounds().top(),
                title_top
            );
            assert_eq!(
                window.find("session-older-messages").bounds().top(),
                older_top
            );
            // 打开克隆确认区：初始焦点、Tab 陷阱、Esc 关闭，且位于转录区之上与折叠线以上。
            window.click("session-clone", cx);
            (title_top, older_top)
        })
        .unwrap();

    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("session-action-confirmation").is_some()
    })
    .await;

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        let transcript = window.find("session-transcript").bounds();
        for id in [
            "session-action-confirmation",
            "session-action-cancel",
            "session-action-confirm",
        ] {
            let bounds = window.find(id).bounds();
            assert!(
                bounds.bottom() <= transcript.top(),
                "{id} below transcript top"
            );
            assert!(bounds.bottom() <= px(800.), "{id} below the fold");
        }
        assert_eq!(window.find("session-action-cancel").focused(), Some(true));
        window.press("tab", cx);
        assert_eq!(window.find("session-action-confirm").focused(), Some(true));
        window.press("tab", cx);
        assert_eq!(window.find("session-action-cancel").focused(), Some(true));
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("session-action-confirmation").is_none());
        assert_eq!(
            window.find("session-detail-title").bounds().top(),
            title_top_before
        );
        assert_eq!(
            window.find("session-older-messages").bounds().top(),
            older_top_before
        );
        // 打开导出预览：保存、复制、预览框与更早的消息都在折叠线以上。
        window.click("session-export", cx);
    })
    .unwrap();

    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("session-markdown-preview").is_some()
    })
    .await;

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let transcript = window.find("session-transcript").bounds();
        for id in [
            "session-save-markdown",
            "session-copy-markdown",
            "session-markdown-preview",
            "session-older-messages",
        ] {
            let bounds = window.find(id).bounds();
            assert!(
                bounds.bottom() <= transcript.top(),
                "{id} below transcript top"
            );
            assert!(bounds.bottom() <= px(800.), "{id} below the fold");
        }
        assert!(view.read(cx).session_detail().is_some());
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

/// 切换会话、翻到更早一页或刷新后转录区回到顶部；同页普通 re-render 保持滚动位置。
#[gpui_kit::test]
async fn transcript_scroll_resets_on_switch_paging_and_refresh_but_persists_on_rerender(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let (_root, owner, services, info) = super::heavy_fixture::build_in_tempdir(2);
    let (first_ordinal, last_ordinal) = info.first_page_ordinal_range;
    let first_id = SharedString::from(format!("session-message:{first_ordinal}"));
    let last_id = SharedString::from(format!("session-message:{last_ordinal}"));
    let heavy_row = SharedString::from(format!("insights-row:{}", info.heavy_archive_id));
    let sibling_id = info.sibling_archive_ids[0].clone();
    let sibling_row = SharedString::from(format!("insights-row:{sibling_id}"));

    let (handle, view) = open_shell_and_select_session(
        cx,
        services,
        Default::default(),
        1280.,
        800.,
        Some(&info.heavy_archive_id),
    )
    .await;

    // 滚到底部；普通同页 re-render 不得重置位置。
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("session-transcript", cx);
        window.press("end", cx);
        window.render_frame(cx);
        assert!(window.find(last_id.clone()).visible());
        assert!(window.try_find(first_id.clone()).is_none());

        view.update(cx, |_, cx| cx.notify());
        window.render_frame(cx);
        assert!(
            window.find(last_id.clone()).visible(),
            "same-page re-render must preserve transcript scroll position"
        );
        assert!(window.try_find(first_id.clone()).is_none());

        // 点击「更早的消息」翻页。
        window.click("session-older-messages", cx);
    })
    .unwrap();

    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        view.read(cx)
            .session_detail()
            .is_some_and(|detail| detail.page.messages.first().map(|m| m.ordinal) == Some(0))
    })
    .await;

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let transcript = window.find("session-transcript").bounds();
        let older_first = window.find("session-message:0").bounds();
        assert!(
            (f32::from(older_first.top()) - f32::from(transcript.top())).abs() <= 4.,
            "paging to earlier messages must reset scroll to top: first={older_first:?}, transcript={transcript:?}"
        );
        // 滚到底部再切换到兄弟会话。
        window.click("session-transcript", cx);
        window.press("end", cx);
        window.render_frame(cx);
        window.click(sibling_row.clone(), cx);
    })
    .unwrap();

    let expected_sibling = sibling_id.clone();
    let check_view = view.clone();
    cx.wait_for(handle, Duration::from_secs(10), move |_, cx| {
        check_view
            .read(cx)
            .session_detail()
            .is_some_and(|detail| detail.archive_id == expected_sibling)
    })
    .await;

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let transcript = window.find("session-transcript").bounds();
        let sibling_first = window.find("session-message:0").bounds();
        assert!(
            (f32::from(sibling_first.top()) - f32::from(transcript.top())).abs() <= 4.,
            "switching sessions must reset scroll to top"
        );
        // 切回重会话，应该回到顶部。
        window.click(heavy_row.clone(), cx);
    })
    .unwrap();

    let expected_heavy = info.heavy_archive_id.clone();
    let check_view = view.clone();
    cx.wait_for(handle, Duration::from_secs(10), move |_, cx| {
        check_view
            .read(cx)
            .session_detail()
            .is_some_and(|detail| detail.archive_id == expected_heavy)
    })
    .await;

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find(first_id.clone()).visible());
        assert!(window.try_find(last_id.clone()).is_none());
        // 滚到底后再次点击同一重会话（重新读取）也回到顶部。
        window.click("session-transcript", cx);
        window.press("end", cx);
        window.render_frame(cx);
        assert!(window.find(last_id.clone()).visible());
        window.click(heavy_row.clone(), cx);
    })
    .unwrap();

    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).detail.loading && view.read(cx).session_detail().is_some()
    })
    .await;

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find(first_id.clone()).visible());
        assert!(window.try_find(last_id.clone()).is_none());
        // 滚到底后执行 refresh，重新打开重会话同样回到顶部。
        window.click("session-transcript", cx);
        window.press("end", cx);
        window.render_frame(cx);
        assert!(window.find(last_id.clone()).visible());
        view.update(cx, |this, cx| this.refresh(cx));
    })
    .unwrap();

    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading
    })
    .await;

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(heavy_row.clone(), cx);
    })
    .unwrap();

    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        view.read(cx).session_detail().is_some()
    })
    .await;

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find(first_id.clone()).visible());
        assert!(window.try_find(last_id.clone()).is_none());
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

/// E5 回归：在 #257 已验证触发双层滚动链的尺寸与大字号下，内层滚轮不带动外层 `session-page` 页头。
#[gpui_kit::test]
async fn inner_scroll_does_not_chain_scroll_outer_session_page_at_e5_sizes(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let (_root, owner, services, info) = super::heavy_fixture::build_in_tempdir(25);
    let first_msg = SharedString::from(format!(
        "session-message:{}",
        info.first_page_ordinal_range.0
    ));
    let first_row = SharedString::from(format!("insights-row:{}", info.heavy_archive_id));

    for (width, height, ui_size, open_detail) in [
        (1280., 640., 20_u8, true),
        (1200., 640., 20_u8, true),
        (960., 640., 20_u8, false),
        (1280., 800., 14_u8, true),
    ] {
        let mut prefs = crate::runtime::preferences::DesktopPreferences::default();
        prefs.typography.ui_size = ui_size;
        prefs.language = crate::locales::Language::Chinese;
        let (handle, _view) = open_shell_and_select_session(
            cx,
            services.clone(),
            prefs,
            width,
            height,
            open_detail.then_some(info.heavy_archive_id.as_str()),
        )
        .await;

        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let page_bounds = window.find("session-page").bounds();
            let target = if open_detail {
                "session-transcript"
            } else {
                "session-cards"
            };
            let target_bounds = window.find(target).bounds();
            if open_detail {
                // 矮窗大字号下固定决策区不得被压缩并与转录区重叠。
                let older = window.find("session-older-messages").bounds();
                assert!(
                    older.bottom() <= target_bounds.top(),
                    "decision controls overlap transcript at {width}x{height}@{ui_size}px: older={older:?}, transcript={target_bounds:?}"
                );
            }
            let header_before = window.find("session-header").bounds().top();
            let title_before = open_detail.then(|| window.find("session-detail-title").bounds().top());
            let inner_before = if open_detail {
                window.find(first_msg.clone()).bounds().top()
            } else {
                window.find(first_row.clone()).bounds().top()
            };

            let position = target_bounds.intersect(&page_bounds).center();
            dispatch_wheel(window, position, -120., cx);
            window.render_frame(cx);

            let header_after = window.find("session-header").bounds().top();
            let header_dy = (f32::from(header_after) - f32::from(header_before)).abs();
            assert!(
                header_dy < 0.5,
                "E5 regression at {width}x{height}@{ui_size}px ({target}): outer header scrolled by {header_dy}"
            );
            if let Some(title_before) = title_before {
                let title_after = window.find("session-detail-title").bounds().top();
                assert!(
                    (f32::from(title_after) - f32::from(title_before)).abs() < 0.5,
                    "session-pane heading must stay fixed when wheeling transcript at {width}x{height}@{ui_size}px"
                );
            }
            let inner_moved = if open_detail {
                window
                    .try_find(first_msg.clone())
                    .is_none_or(|node| node.bounds().top() < inner_before - px(1.))
            } else {
                window
                    .try_find(first_row.clone())
                    .is_none_or(|node| node.bounds().top() < inner_before - px(1.))
            };
            assert!(
                inner_moved,
                "inner {target} did not scroll at {width}x{height}@{ui_size}px"
            );
            window.remove_window();
        })
        .unwrap();
    }
    owner.shutdown();
}

/// 键盘导航与读屏隐私：Tab 进入转录区后可用方向键与 PageUp/PageDown 滚动，正文不进入 aria label / tooltip。
#[gpui_kit::test]
async fn transcript_keyboard_focus_and_scroll_keys_without_body_in_a11y(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (_root, owner, services, info) = super::heavy_fixture::build_in_tempdir(2);
    let first_msg = SharedString::from(format!(
        "session-message:{}",
        info.first_page_ordinal_range.0
    ));
    let (handle, _view) = open_shell_and_select_session(
        cx,
        services,
        Default::default(),
        1280.,
        800.,
        Some(&info.heavy_archive_id),
    )
    .await;

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        // 从工具栏搜索框起按 Tab 应能一路到达 session-transcript（避免误点列表行切换会话）。
        window.click("insights-filter-6", cx);
        let mut reached = false;
        for _ in 0..32 {
            window.press("tab", cx);
            window.render_frame(cx);
            if window.find("session-transcript").focused() == Some(true) {
                reached = true;
                break;
            }
        }
        assert!(reached, "Tab did not reach session-transcript");

        let top0 = window.find(first_msg.clone()).bounds().top();
        window.press("down", cx);
        window.render_frame(cx);
        let top_down = window.find(first_msg.clone()).bounds().top();
        assert!(
            top_down < top0,
            "ArrowDown did not scroll transcript: before={top0:?}, after={top_down:?}"
        );

        window.press("up", cx);
        window.render_frame(cx);
        let top_up = window.find(first_msg.clone()).bounds().top();
        assert!(
            top_up > top_down,
            "ArrowUp did not scroll transcript back: after_down={top_down:?}, after_up={top_up:?}"
        );

        window.press("pagedown", cx);
        window.render_frame(cx);
        let page_down_moved = window
            .try_find(first_msg.clone())
            .is_none_or(|node| node.bounds().top() <= top0 - px(100.));
        assert!(page_down_moved, "PageDown did not advance transcript");

        window.press("pageup", cx);
        window.render_frame(cx);
        let top_page_up = window.find(first_msg.clone()).bounds().top();
        assert!(
            (f32::from(top_page_up) - f32::from(top0)).abs() <= 4.,
            "PageUp did not return transcript near top: top0={top0:?}, after={top_page_up:?}"
        );

        // 隐私与无障碍语义：转录区与消息节点仅含角色/时间元数据，正文绝不进入任何 aria label / value。
        let first_label = window
            .find(first_msg.clone())
            .label()
            .unwrap_or_default()
            .to_string();
        assert!(
            first_label.contains("User"),
            "expected localized role in message aria label, got: {first_label}"
        );
        for node in gpui_kit::base::test_support::snapshots(window) {
            let is_transcript_node = node.path().last().is_some_and(|id| {
                let s = id.to_string();
                s == "session-transcript" || s.starts_with("session-message:")
            });
            for field in [node.label(), node.value()].into_iter().flatten() {
                assert!(
                    !field.contains("[synthetic-msg-020]")
                        && !field.contains("Synthetic heavy transcript")
                        && !field.contains("重会话首页首条消息")
                        && !field.contains("SYNTHETIC"),
                    "transcript body text leaked into accessibility snapshot: {field}"
                );
                if is_transcript_node {
                    assert!(
                        !field.contains("[synthetic-msg-"),
                        "message body text leaked into transcript node: {field}"
                    );
                }
            }
        }
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

/// 诊断工具：在多种窗口尺寸与字号下对内层滚动容器投递滚轮事件，观测外层 `session-page` 是否发生双层滚动链（E5）。
#[gpui_kit::test]
#[ignore = "diagnostic E5 scroll-chain matrix probe"]
async fn diagnose_e5_scroll_chain_matrix(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (_root, owner, services, info) = super::heavy_fixture::build_in_tempdir(25);
    let row = SharedString::from(format!("insights-row:{}", info.heavy_archive_id));
    for (width, height, ui_size, zh, open_detail) in [
        (1280., 800., 14_u8, true, true),
        (1280., 800., 20_u8, true, true),
        (1280., 640., 14_u8, true, true),
        (1280., 640., 20_u8, true, true),
        (1200., 640., 14_u8, true, true),
        (1200., 640., 20_u8, true, true),
        (960., 640., 14_u8, true, false),
        (960., 640., 14_u8, true, true),
        (960., 640., 20_u8, true, false),
        (960., 640., 20_u8, true, true),
    ] {
        let mut prefs = crate::runtime::preferences::DesktopPreferences::default();
        prefs.typography.ui_size = ui_size;
        prefs.language = if zh {
            crate::locales::Language::Chinese
        } else {
            crate::locales::Language::English
        };
        let (handle, view) = cx.update(|cx| {
            gpui_kit::init(cx);
            let (handle, shell) = gpui_kit::open_window(sized(width, height), cx, |window, cx| {
                cx.new(|cx| Shell::new_with_preferences(services.clone(), Ok(prefs), window, cx))
            })
            .unwrap();
            let insights = shell.read(cx).insights_view();
            (handle, insights)
        });
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            if width == 1280. && height == 800. && ui_size == 14 {
                let nav = window.find("nav-agent-sessions").bounds();
                println!(
                    "LAYOUT_1280x800 nav-agent-sessions center=({:.1},{:.1}) rect=({:.1},{:.1},{:.1},{:.1})",
                    f32::from(nav.center().x),
                    f32::from(nav.center().y),
                    f32::from(nav.left()),
                    f32::from(nav.top()),
                    f32::from(nav.right()),
                    f32::from(nav.bottom())
                );
            }
            window.click("nav-agent-sessions", cx);
        })
        .unwrap();
        let wanted = row.clone();
        cx.wait_for(handle, Duration::from_secs(10), move |window, _| {
            window.try_find(wanted.clone()).is_some()
        })
        .await;
        if open_detail {
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                if width == 1280. && height == 800. && ui_size == 14 {
                    let r0 = window.find(row.clone()).bounds();
                    println!(
                        "LAYOUT_1280x800 row0 center=({:.1},{:.1})",
                        f32::from(r0.center().x),
                        f32::from(r0.center().y)
                    );
                }
                window.click(row.clone(), cx);
            })
            .unwrap();
            cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
                view.read(cx).session_detail().is_some()
            })
            .await;
        }
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let target = if open_detail {
                "session-transcript"
            } else {
                "session-cards"
            };
            let first_msg =
                SharedString::from(format!("session-message:{}", info.first_page_ordinal_range.0));
            let page_bounds = window.find("session-page").bounds();
            let body_bounds = window.find("session-body").bounds();
            let target_bounds = window.find(target).bounds();
            if width == 1280. && height == 800. && ui_size == 14 {
                let list_b = window.find("session-list").bounds();
                let pane_b = window.find("session-pane").bounds();
                println!(
                    "LAYOUT_1280x800 list=({:.1},{:.1},{:.1},{:.1}) pane=({:.1},{:.1},{:.1},{:.1})",
                    f32::from(list_b.left()),
                    f32::from(list_b.top()),
                    f32::from(list_b.right()),
                    f32::from(list_b.bottom()),
                    f32::from(pane_b.left()),
                    f32::from(pane_b.top()),
                    f32::from(pane_b.right()),
                    f32::from(pane_b.bottom()),
                );
            }
            let header_before = window.find("session-header").bounds().top();
            let inner_before = if open_detail {
                window.find(first_msg.clone()).bounds().top()
            } else {
                window.find(row.clone()).bounds().top()
            };
            // Dispatch wheel at a visible point inside the intersection of target and page.
            let visible = target_bounds.intersect(&page_bounds);
            let position = visible.center();
            window.dispatch_event(
                gpui_kit::PlatformInput::ScrollWheel(gpui_kit::ScrollWheelEvent {
                    position,
                    delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-120.))),
                    modifiers: gpui_kit::Modifiers::default(),
                    touch_phase: gpui_kit::TouchPhase::Moved,
                }),
                cx,
            );
            window.render_frame(cx);
            let header_after = window.find("session-header").bounds().top();
            let inner_after = if open_detail {
                window
                    .try_find(first_msg.clone())
                    .map(|node| node.bounds().top())
                    .unwrap_or(px(-9999.))
            } else {
                window
                    .try_find(row.clone())
                    .map(|node| node.bounds().top())
                    .unwrap_or(px(-9999.))
            };
            let header_delta = f32::from(header_after) - f32::from(header_before);
            let inner_delta = f32::from(inner_after) - f32::from(inner_before);
            let overflow = f32::from(body_bounds.bottom()) - f32::from(page_bounds.bottom());
            println!(
                "E5_MATRIX {width}x{height} ui={ui_size}px target={target} vis=({:.0},{:.0}) overflow={overflow:.1} header_dy={header_delta:.1} inner_dy={inner_delta:.1} double_scrolled={}",
                f32::from(position.x),
                f32::from(position.y),
                header_delta.abs() > 0.5 && (inner_delta - header_delta).abs() > 0.5
            );
            window.remove_window();
        })
        .unwrap();
    }
    owner.shutdown();
}
