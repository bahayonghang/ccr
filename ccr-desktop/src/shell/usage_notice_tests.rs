//! 侧栏底部状态块（#418）：用量数据提示的出现条件与更新时机、F6 循环、几何和材质对比度。
#![allow(clippy::unwrap_used)]
use super::{
    Shell,
    material_tests::{contrast, fills_at, install, over},
};
use crate::{
    locales::Language,
    material::MaterialPlan,
    runtime::{
        ConfigSource, Services,
        insights::{InsightsError, InsightsPaths, InsightsRequests, data_status::UsageDataStatus},
    },
    theme,
};
use ccr_app::runtime::{Completion, Platform, RequestKey, RuntimeOwner};
use ccr_usage::fixtures::{
    SeedBucket, corrupt_run_log, create_projection_db, seed_bucket, seed_run, seed_worker_lock,
};
use gpui_kit::component::ActiveTheme;
use gpui_kit::test::{TestAppContextExt, TestWindowExt};
use gpui_kit::{
    AnyWindowHandle, AppContext, Bounds, Entity, TestAppContext, Window, WindowBounds,
    WindowOptions, point, px, size,
};
use std::time::Duration;

const NOTICE: &str = "sidebar-usage-notice";

struct Stage {
    owner: RuntimeOwner,
    root: tempfile::TempDir,
    services: Services,
}

impl Stage {
    fn new() -> Self {
        let owner = RuntimeOwner::new().unwrap();
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("home")).unwrap();
        let services = Services::new(
            owner.handle(),
            ConfigSource::Fixture {
                profiles: root.path().join("profiles.toml"),
                registry: root.path().join("registry.toml"),
                delay: Duration::ZERO,
            },
        )
        .with_insights_paths(InsightsPaths {
            usage_root: root.path().join("llmusage"),
            archive_db: root.path().join("archive.db"),
            provider_home: root.path().join("home"),
        });
        Self {
            owner,
            root,
            services,
        }
    }

    /// 空的合成用量库；同步记录由各用例自己写。
    fn database(&self) -> rusqlite::Connection {
        let paths = create_projection_db(&self.root.path().join("llmusage"));
        rusqlite::Connection::open(&paths.db_path).unwrap()
    }

    fn open(
        &self,
        cx: &mut TestAppContext,
        width: f32,
        height: f32,
    ) -> (AnyWindowHandle, Entity<Shell>) {
        cx.executor().allow_parking();
        cx.update(|cx| {
            crate::init_ui(cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(width), px(height)),
                    ))),
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    cx.new(|cx| {
                        Shell::new_with_preferences(
                            self.services.clone(),
                            Ok(Default::default()),
                            window,
                            cx,
                        )
                    })
                },
            )
            .unwrap()
        })
    }
}

/// 相对现在的小时数，写成上游的 UTC 时间。
fn hours_ago(hours: i64) -> String {
    (chrono::Utc::now() - chrono::Duration::hours(hours)).to_rfc3339()
}

fn finished(conn: &rusqlite::Connection, status: &str, hours: i64) {
    let at = hours_ago(hours);
    seed_run(conn, "sync", status, &at, Some(&at));
}

fn notice(window: &Window) -> Option<String> {
    window
        .try_find(NOTICE)
        .and_then(|node| node.label().map(str::to_string))
}

fn header(window: &Window) -> Option<String> {
    window
        .try_find("overview-last-sync")
        .and_then(|node| node.label().map(str::to_string))
}

async fn wait_notice(cx: &mut TestAppContext, handle: AnyWindowHandle, shown: bool) {
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        notice(window).is_some() == shown
    })
    .await;
}

#[gpui_kit::test]
async fn notice_repeats_the_header_state_without_date_or_sync_action(cx: &mut TestAppContext) {
    let stage = Stage::new();
    let conn = stage.database();
    // 两天前成功：无论本机时区都早于报告日。
    finished(&conn, "success", 48);
    let (handle, shell) = stage.open(cx, 1280., 800.);
    // 启动后直接出现，不需要先做任何操作。
    wait_notice(cx, handle, true).await;
    // 写入记录、英文、中文；每条都是最新一次同步。
    let cases: [(&str, &str, &str); 4] = [
        (
            "success",
            "Newer usage may be incomplete",
            "较新的用量可能不完整",
        ),
        ("failed", "Last sync failed", "上次同步失败"),
        ("aborted", "Last sync was aborted", "上次同步已中止"),
        (
            "running",
            "Last sync did not finish normally",
            "上次同步未正常结束",
        ),
    ];
    for (hours, (status, english, chinese)) in [44, 43, 42, 1].into_iter().zip(cases) {
        if status == "running" {
            // 没有工作锁的运行中记录：同步没有正常结束。
            seed_run(&conn, "sync", status, &hours_ago(hours), None);
        } else {
            finished(&conn, status, hours);
        }
        // 上一次重新读取结束前按钮不可用。
        cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
            !shell.read(cx).overview.read(cx).is_loading()
        })
        .await;
        cx.update_window(handle, |_, window, cx| {
            cx.set_global(Language::English);
            cx.refresh_windows();
            window.render_frame(cx);
            window.click("overview-refresh", cx);
        })
        .unwrap();
        cx.wait_for(handle, Duration::from_secs(10), |window, _| {
            notice(window).as_deref() == Some(english)
                && header(window).is_some_and(|line| line.contains(english))
        })
        .await;
        cx.update_window(handle, |_, window, cx| {
            cx.set_global(Language::Chinese);
            cx.refresh_windows();
            window.render_frame(cx);
            assert_eq!(notice(window).as_deref(), Some(chinese));
            let line = header(window).unwrap();
            assert!(line.contains(chinese), "{line}");
            assert_eq!(window.find(NOTICE).role(), Some(gpui_kit::Role::Link));
        })
        .unwrap();
    }

    // 在别的页面也看得到；点击进入运行概览，不打开同步确认，也不启动导入。
    let requests = InsightsRequests::new(&stage.services);
    cx.update_window(handle, |_, window, cx| {
        window.click("tool-monitoring", cx);
        window.click("nav-checkin", cx);
        assert!(window.try_find("overview-root").is_none());
        window.click(NOTICE, cx);
        window.render_frame(cx);
        assert_eq!(window.find("nav-dashboard").checked(), Some(true));
        assert_eq!(window.find("tool-overview").checked(), Some(true));
        assert!(window.try_find("insights-import-confirmation").is_none());
        assert_eq!(requests.import_snapshot().run, 0);
        window.remove_window();
    })
    .unwrap();
    stage.owner.shutdown();
}

#[gpui_kit::test]
async fn notice_stays_hidden_when_nothing_needs_a_sync(cx: &mut TestAppContext) {
    // 没有用量库、数据正常、正在同步、同步记录读不出、只有会话归档过期。
    // 除最后一种外，会话归档都不存在。
    for case in ["missing", "fresh", "syncing", "unreadable", "old archive"] {
        let stage = Stage::new();
        if case == "old archive" {
            // 一条 60 天前索引过的会话。
            let conn = rusqlite::Connection::open(stage.root.path().join("archive.db")).unwrap();
            conn.execute_batch(include_str!(
                "../../../crates/ccr-app/src/sessions/fixtures/legacy_archive.sql"
            ))
            .unwrap();
            let at = hours_ago(60 * 24);
            conn.execute(
                "INSERT INTO usage_session_archive
                     (archive_id, session_id, platform, cwd, file_path, created_at, updated_at, archived_at)
                 VALUES ('old', 'old', 'codex', '/synthetic', '/synthetic/old.jsonl', ?1, ?1, ?1)",
                [&at],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO usage_session_source_state
                     (platform, source_path, source_kind, source_stat_hash, last_success_at)
                 VALUES ('codex', '/synthetic/old.jsonl', 'file', 'old', ?1)",
                [&at],
            )
            .unwrap();
        }
        if case != "missing" {
            let conn = stage.database();
            match case {
                "fresh" | "old archive" => finished(&conn, "success", 0),
                "syncing" => {
                    finished(&conn, "success", 48);
                    seed_run(&conn, "sync", "running", &hours_ago(1), None);
                    // 取锁要早于本次运行，不能与它落在相邻的两秒里。
                    seed_worker_lock(&conn, &hours_ago(2), &hours_ago(-1));
                }
                _ => finished(&conn, "success", 48),
            }
            drop(conn);
            if case == "unreadable" {
                corrupt_run_log(&ccr_usage::AppPaths::from_root(
                    stage.root.path().join("llmusage"),
                ));
            }
        }
        let (handle, shell) = stage.open(cx, 1280., 800.);
        // 概览页头给出这种情况的说明，表示状态已经读完。
        cx.wait_for(handle, Duration::from_secs(10), |window, cx| {
            let read = shell.read(cx).usage_notice.settled();
            let stated = match case {
                "missing" => window.try_find("overview-open-install").is_some(),
                "fresh" => header(window).is_some_and(|line| line.starts_with("Last successful")),
                "old archive" => window.try_find("overview-open-sessions").is_some(),
                "syncing" => header(window).is_some_and(|line| line.starts_with("Syncing usage")),
                _ => header(window).as_deref() == Some("Cannot read sync records"),
            };
            read && stated
        })
        .await;
        cx.update_window(handle, |_, window, _| {
            assert_eq!(notice(window), None, "{case}");
            window.remove_window();
        })
        .unwrap();
        stage.owner.shutdown();
    }
}

#[gpui_kit::test]
async fn own_import_hides_the_notice_and_its_result_decides_what_returns(cx: &mut TestAppContext) {
    let stage = Stage::new();
    let conn = stage.database();
    finished(&conn, "success", 48);
    let (handle, _) = stage.open(cx, 1280., 800.);
    wait_notice(cx, handle, true).await;
    // 停在与用量无关的页面：更新不依赖概览或用量页是否打开。
    cx.update_window(handle, |_, window, cx| window.click("nav-checkin", cx))
        .unwrap();
    let requests = InsightsRequests::new(&stage.services);
    requests.fixture_import(true);
    let start = |request_id| {
        requests
            .start_import(RequestKey {
                environment: requests.environment(),
                platform: Platform::Claude,
                generation: request_id,
                request_id,
            })
            .unwrap()
    };
    start(1);
    wait_notice(cx, handle, false).await;
    // 没有产生新的成功记录：提示回来。
    requests.cancel_import();
    wait_notice(cx, handle, true).await;
    start(2);
    wait_notice(cx, handle, false).await;
    // 这次有新的成功记录：不再提示。
    seed_bucket(
        &conn,
        &SeedBucket {
            hour_start: chrono::Utc::now().format("%Y-%m-%dT%H:00:00Z").to_string(),
            ..Default::default()
        },
    );
    finished(&conn, "success", 0);
    requests.cancel_import();
    cx.wait_for(handle, Duration::from_secs(10), |_, _| {
        !requests.import_snapshot().status.active()
    })
    .await;
    cx.update_window(handle, |_, window, cx| window.click("nav-dashboard", cx))
        .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        header(window).is_some_and(|line| line.starts_with("Last successful"))
    })
    .await;
    wait_notice(cx, handle, false).await;
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    stage.owner.shutdown();
}

/// 不强制刷新地推进到本次读取结束，并按真实帧绘制。
fn settle(cx: &mut TestAppContext, handle: AnyWindowHandle, shell: &Entity<Shell>) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        cx.run_until_parked();
        let settled = cx
            .update_window(handle, |_, window, cx| {
                window.draw(cx).clear(cx);
                shell.read(cx).usage_notice.settled()
            })
            .unwrap();
        if settled {
            return;
        }
        assert!(std::time::Instant::now() < deadline, "status read stalled");
        cx.executor().advance_clock(Duration::from_millis(10));
        std::thread::yield_now();
    }
}

#[gpui_kit::test]
async fn rereading_an_unchanged_state_does_not_render_the_sidebar(cx: &mut TestAppContext) {
    let stage = Stage::new();
    let conn = stage.database();
    finished(&conn, "success", 48);
    let (handle, shell) = stage.open(cx, 1280., 800.);
    wait_notice(cx, handle, true).await;
    settle(cx, handle, &shell);
    let renders =
        |cx: &mut TestAppContext| cx.update(|cx| shell.read(cx).chrome_render_counts(cx).sidebar);
    let before = renders(cx);
    for run in 0..3 {
        // 上次成功的时间每次都变，提示文字不变。
        finished(&conn, "success", 47 - run);
        shell.update(cx, |shell, cx| shell.refresh_usage_notice(cx));
        settle(cx, handle, &shell);
    }
    assert_eq!(
        renders(cx),
        before,
        "an unchanged notice repainted the sidebar"
    );
    // 状态真的变化时，同样的绘制方式能看到更新。
    finished(&conn, "failed", 1);
    shell.update(cx, |shell, cx| shell.refresh_usage_notice(cx));
    settle(cx, handle, &shell);
    assert_eq!(renders(cx), before + 1);
    cx.update_window(handle, |_, window, _| {
        assert_eq!(notice(window).as_deref(), Some("Last sync failed"));
        window.remove_window();
    })
    .unwrap();
    stage.owner.shutdown();
}

#[gpui_kit::test]
async fn a_read_without_a_result_keeps_the_shown_notice(cx: &mut TestAppContext) {
    let stage = Stage::new();
    let conn = stage.database();
    finished(&conn, "failed", 1);
    let (handle, shell) = stage.open(cx, 1280., 800.);
    wait_notice(cx, handle, true).await;
    settle(cx, handle, &shell);
    for result in [
        Completion::Failed(InsightsError::Unconfigured),
        Completion::Cancelled,
        Completion::WorkerFailed,
    ] {
        shell.update(cx, |shell, cx| {
            let generation = shell.usage_notice.generation;
            shell.receive_usage_notice(generation, &result, cx);
        });
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(notice(window).as_deref(), Some("Last sync failed"));
            assert!(header(window).is_some_and(|line| line.starts_with("Last sync failed")));
        })
        .unwrap();
    }
    // 读到结果时照常更新。
    shell.update(cx, |shell, cx| {
        let generation = shell.usage_notice.generation;
        shell.receive_usage_notice(
            generation,
            &Completion::Success(UsageDataStatus::Unreadable),
            cx,
        );
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(notice(window), None);
        window.remove_window();
    })
    .unwrap();
    stage.owner.shutdown();
}

/// 三站 F6 循环的当前站：目的地列表、主内容区、状态块。
fn station(window: &Window) -> &'static str {
    let inside = |id: &'static str| window.find(id).focused() == Some(true);
    match (
        inside("shell-navigation"),
        inside("overview-root"),
        inside("shell-environment"),
    ) {
        (true, false, false) => "destinations",
        (false, true, false) => "main",
        (false, false, true) => "environment",
        other => panic!("focus is in {other:?}"),
    }
}

#[gpui_kit::test]
async fn f6_cycles_three_stations_both_ways_from_every_start(cx: &mut TestAppContext) {
    let stage = Stage::new();
    finished(&stage.database(), "success", 48);
    let (handle, shell) = stage.open(cx, 1280., 800.);
    wait_notice(cx, handle, true).await;
    let forward = ["destinations", "main", "environment"];
    cx.update_window(handle, |_, window, cx| {
        window.click("nav-dashboard", cx);
        for start in [
            "nav-usage",
            "nav-settings",
            "overview-refresh",
            "environment-switcher",
            "menu closed",
            NOTICE,
        ] {
            for key in ["f6", "shift-f6"] {
                // 每次都用键盘从首行走到起点，不依赖鼠标聚焦。
                window.press("f6", cx);
                for _ in 0..3 {
                    if window.find("nav-dashboard").focused() == Some(true) {
                        break;
                    }
                    window.press("f6", cx);
                }
                assert_eq!(window.find("nav-dashboard").focused(), Some(true));
                let target = if start == "menu closed" {
                    "environment-switcher"
                } else {
                    start
                };
                for _ in 0..60 {
                    if window.find(target).focused() == Some(true) {
                        break;
                    }
                    window.press("tab", cx);
                }
                assert_eq!(window.find(target).focused(), Some(true), "{start}");
                if start == "menu closed" {
                    window.press("enter", cx);
                    window.simulate_next_frame(cx);
                    window.render_frame(cx);
                    assert_eq!(window.find("environment-local").focused(), Some(true));
                    window.press("escape", cx);
                    assert!(window.try_find("environment-menu").is_none());
                    assert_eq!(window.find(target).focused(), Some(true));
                }
                let at = forward.iter().position(|s| *s == station(window)).unwrap();
                for step in 1..=3 {
                    window.press(key, cx);
                    let expected = if key == "f6" {
                        at + step
                    } else {
                        at + 6 - step
                    };
                    assert_eq!(
                        station(window),
                        forward[expected % 3],
                        "{key} step {step} from {start}"
                    );
                    if station(window) == "environment" {
                        assert_eq!(
                            window.find("environment-switcher").focused(),
                            Some(true),
                            "the block is entered at its button"
                        );
                    }
                }
            }
        }
        // 菜单打开时按 F6：先收起菜单，再从切换按钮前往下一站。
        window.click("environment-switcher", cx);
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        window.press("f6", cx);
        assert!(window.try_find("environment-menu").is_none());
        assert_eq!(window.find("nav-dashboard").focused(), Some(true));

        // 状态块里的上下键不进目的地列表，也不改变选中的目的地。
        window.press("shift-f6", cx);
        for start in ["environment-switcher", NOTICE] {
            assert_eq!(window.find(start).focused(), Some(true));
            for key in ["down", "up"] {
                window.press(key, cx);
                assert_eq!(window.find(start).focused(), Some(true), "{key}");
                assert_eq!(window.find("nav-dashboard").checked(), Some(true));
            }
            window.press("tab", cx);
        }
        // 反过来，目的地列表的上下键首尾相接，不进入状态块。
        for _ in 0..3 {
            if window.find("nav-dashboard").focused() == Some(true) {
                break;
            }
            window.press("f6", cx);
        }
        window.press("up", cx);
        assert_eq!(window.find("nav-settings").focused(), Some(true));
        window.press("down", cx);
        assert_eq!(window.find("nav-dashboard").focused(), Some(true));

        // 提示消失时焦点若在链接上，交还给切换按钮，F6 仍有起点。
        window.press("shift-f6", cx);
        window.press("tab", cx);
        assert_eq!(window.find(NOTICE).focused(), Some(true));
    })
    .unwrap();
    finished(
        &rusqlite::Connection::open(
            ccr_usage::AppPaths::from_root(stage.root.path().join("llmusage")).db_path,
        )
        .unwrap(),
        "success",
        0,
    );
    shell.update(cx, |shell, cx| shell.refresh_usage_notice(cx));
    wait_notice(cx, handle, false).await;
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(window.find("environment-switcher").focused(), Some(true));
        window.press("f6", cx);
        assert_eq!(station(window), "destinations");
        window.remove_window();
    })
    .unwrap();
    stage.owner.shutdown();
}

#[gpui_kit::test]
async fn block_settings_and_destinations_never_overlap(cx: &mut TestAppContext) {
    let stage = Stage::new();
    let conn = stage.database();
    finished(&conn, "success", 48);
    // 最长的一句提示。
    seed_run(&conn, "sync", "running", &hours_ago(1), None);
    for (width, height, ui_size) in [
        (theme::MIN_WIDTH, theme::MIN_HEIGHT, 14),
        (theme::MIN_WIDTH, theme::MIN_HEIGHT, 20),
        (theme::WINDOW_WIDTH, theme::WINDOW_HEIGHT, 14),
    ] {
        let (handle, _) = stage.open(cx, width, height);
        wait_notice(cx, handle, true).await;
        cx.update_window(handle, |_, window, cx| {
            theme::apply_typography(
                &crate::runtime::preferences::TypographyPreferences {
                    ui_size,
                    ..Default::default()
                },
                cx,
            );
            for (name, language) in [("en", Language::English), ("zh", Language::Chinese)] {
                let tag = format!("{width}x{height}@{ui_size} {name}");
                cx.set_global(language);
                cx.refresh_windows();
                window.render_frame(cx);
                window.render_frame(cx);
                let bounds = |id: &'static str| window.find(id).bounds();
                let sidebar = bounds("shell-sidebar");
                let stack = [
                    bounds("shell-nav-routes"),
                    bounds("nav-settings"),
                    bounds("environment-switcher"),
                    bounds(NOTICE),
                ];
                for pair in stack.windows(2) {
                    assert!(pair[0].bottom() <= pair[1].top(), "{tag}: {pair:?}");
                }
                for part in stack {
                    assert!(
                        part.left() >= sidebar.left() + px(12.)
                            && part.right() <= sidebar.right() - px(12.)
                            && part.bottom() <= sidebar.bottom() - px(12.),
                        "{tag}: {part:?} in {sidebar:?}"
                    );
                }
                assert_eq!(sidebar.bottom(), px(height), "{tag}");
                // 目的地仍有可用的滚动区，至少能完整显示三行。
                assert!(
                    stack[0].size.height >= bounds("nav-usage").size.height * 3.,
                    "{tag}: routes {:?}",
                    stack[0]
                );
                // 菜单在按钮上方展开，不超出窗口。
                window.click("environment-switcher", cx);
                window.simulate_next_frame(cx);
                window.render_frame(cx);
                let menu = window.find("environment-menu").bounds();
                let trigger = window.find("environment-switcher").bounds();
                assert!(menu.bottom() <= trigger.top(), "{tag}: {menu:?}");
                assert!(
                    menu.left() >= px(8.) && menu.top() >= px(8.) && menu.right() <= px(width - 8.),
                    "{tag}: {menu:?}"
                );
                window.press("escape", cx);
            }
            window.remove_window();
        })
        .unwrap();
    }
    stage.owner.shutdown();
}

#[gpui_kit::test]
async fn block_ink_keeps_contrast_over_system_materials(cx: &mut TestAppContext) {
    let stage = Stage::new();
    finished(&stage.database(), "success", 48);
    let (handle, _) = stage.open(cx, 1280., 800.);
    wait_notice(cx, handle, true).await;
    cx.update_window(handle, |_, window, cx| {
        for preference in [theme::Preference::Light, theme::Preference::Dark] {
            assert_ne!(install(preference, false, window, cx), MaterialPlan::Opaque);
            for (row, line) in [
                ("environment-switcher", "environment-current-state"),
                (NOTICE, NOTICE),
            ] {
                window.hover(row, cx);
                window.render_frame(cx);
                let line = window.find(line).bounds();
                // 提示整行就是链接，圆点前还有 2px 边框与 8px 内边距。
                let inset = if row == NOTICE { px(10.) } else { px(0.) };
                let fills = fills_at(window, point(line.left() + inset + px(4.), line.center().y));
                let (dot, ground) = fills.split_last().unwrap();
                // 悬停底直接落在材质上，没有另铺面层。
                assert_eq!(ground, [theme::sidebar_nav_colors(cx).hover], "{row}");
                for (sample, color) in theme::material_samples(cx.theme().mode) {
                    let base = [16, 8, 0].map(|shift| ((color >> shift) & 0xff) as f32 / 255.);
                    let hover = over(base, ground[0]);
                    for host in [base, hover] {
                        let label = format!("{preference:?} {sample} {row}");
                        let ratio = contrast(over(host, *dot), host);
                        assert!(ratio >= 3., "{label} dot: {ratio:.2}");
                        for ink in [theme::sidebar_muted(cx), cx.theme().sidebar_foreground] {
                            let ratio = contrast(over(host, ink), host);
                            assert!(ratio >= 4.5, "{label} text: {ratio:.2}");
                        }
                    }
                }
            }
            // 其余连接状态的圆点颜色也要在同一批底色上达标。
            for color in [cx.theme().info, cx.theme().warning, cx.theme().success] {
                for (sample, base) in theme::material_samples(cx.theme().mode) {
                    let base = [16, 8, 0].map(|shift| ((base >> shift) & 0xff) as f32 / 255.);
                    for host in [base, over(base, theme::sidebar_nav_colors(cx).pressed)] {
                        let ratio = contrast(over(host, color), host);
                        assert!(ratio >= 3., "{preference:?} {sample}: {ratio:.2}");
                    }
                }
            }
        }
        window.remove_window();
    })
    .unwrap();
    stage.owner.shutdown();
}
