//! 切换范围与重新读取：保留当前内容和滚动位置，只认最后一次请求，换环境一定清空。
use super::*;
use crate::runtime::insights::remote::{Overview, PlatformSummary};
use gpui_kit::Point;

type Read = Completion<Arc<WorkbenchReport>, InsightsError>;

const PANELS: [&str; 8] = [
    "overview-kpis",
    "overview-platforms",
    "overview-usage",
    "overview-chart-bars",
    "overview-activity",
    "overview-heatmap",
    "overview-distribution",
    "overview-leaders",
];

/// 截至 2026-11-06 的 `days` 天，每天都有 `daily` 次 Codex 请求。
fn daily_report(days: u16, daily: i64) -> WorkbenchReport {
    WorkbenchReport {
        window_days: days,
        requests: i64::from(days) * daily,
        platforms: vec![source("codex", &vec![daily; usize::from(days)])],
        days: dates(days),
        ..report_fixture(Some(activity_fixture()))
    }
}

/// 进行中请求的身份。
fn pending(view: &Entity<OverviewView>, cx: &gpui_kit::App) -> RequestKey {
    let this = view.read(cx);
    assert!(this.loading, "no read is in progress");
    RequestKey {
        environment: this.requests.environment(),
        platform: Platform::Claude,
        generation: this.generation,
        request_id: this.generation,
    }
}

fn deliver(
    view: &Entity<OverviewView>,
    key: &RequestKey,
    result: Read,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) {
    view.update(cx, |this, cx| this.receive(key, &result, cx));
    window.render_frame(cx);
}

fn finish(view: &Entity<OverviewView>, result: Read, window: &mut Window, cx: &mut gpui_kit::App) {
    let key = pending(view, cx);
    deliver(view, &key, result, window, cx);
}

fn success(report: WorkbenchReport) -> Read {
    Completion::Success(Arc::new(report))
}

fn status(window: &Window) -> String {
    window
        .find("overview-status")
        .label()
        .unwrap_or_default()
        .to_string()
}

fn total_requests(window: &Window) -> Option<String> {
    window
        .try_find("overview-total-requests")
        .and_then(|node| node.value().map(str::to_string))
}

fn checked_range(window: &Window) -> Vec<&'static str> {
    [
        ("overview-window-7", "7D"),
        ("overview-window-30", "30D"),
        ("overview-window-90", "90D"),
    ]
    .into_iter()
    .filter(|(id, _)| window.find(*id).checked() == Some(true))
    .map(|(_, label)| label)
    .collect()
}

/// 页面、热力图、精确数值表纵向与横向的滚动位置。
fn scrolls(view: &Entity<OverviewView>, cx: &gpui_kit::App) -> [Point<Pixels>; 4] {
    let this = view.read(cx);
    [
        this.scroll.offset(),
        this.heat_scroll.offset(),
        this.exact_scroll.offset(),
        this.exact_x_scroll.offset(),
    ]
}

/// 展开精确数值表并把四处滚动都移离起点，返回布局钳制后的实际位置。
fn scroll_away(
    view: &Entity<OverviewView>,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) -> [Point<Pixels>; 4] {
    if window.try_find("overview-exact-table").is_none() {
        window.click("overview-exact-toggle", cx);
        window.render_frame(cx);
    }
    view.update(cx, |this, cx| {
        this.scroll.set_offset(point(px(0.), px(-300.)));
        this.heat_scroll.set_offset(point(px(-40.), px(0.)));
        this.exact_scroll.set_offset(point(px(0.), px(-90.)));
        this.exact_x_scroll.set_offset(point(px(-30.), px(0.)));
        cx.notify();
    });
    window.render_frame(cx);
    let offsets = scrolls(view, cx);
    assert_eq!(offsets[0], point(px(0.), px(-300.)));
    assert_eq!(offsets[1].x, px(-40.));
    assert_eq!(offsets[2].y, px(-90.));
    assert_eq!(offsets[3].x, px(-30.));
    offsets
}

#[gpui_kit::test]
fn switching_or_reloading_keeps_every_panel_and_scroll_position(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open_framed(cx, 760., 800.);
    cx.update_window(handle, |_, window, cx| {
        cx.set_global(Language::English);
        show(&view, daily_report(30, 3), window, cx);
        assert_eq!(checked_range(window), ["30D"]);
        let kept = scroll_away(&view, window, cx);

        for (trigger, target) in [("overview-window-90", "90D"), ("overview-refresh", "30D")] {
            view.update(cx, |this, cx| {
                this.scroll.set_offset(Default::default());
                cx.notify();
            });
            window.render_frame(cx);
            window.click(trigger, cx);
            scroll_away(&view, window, cx);

            // 更新中：全部面板和读数都在，状态写明正在更新，并注明读数实际对应的范围。
            for id in PANELS {
                assert!(window.try_find(id).is_some(), "{trigger} removed {id}");
            }
            assert_eq!(total_requests(window).as_deref(), Some("Requests: 90"));
            assert_eq!(
                window.find("overview-total-sessions").value(),
                Some("Sessions · 30D: 4")
            );
            assert_eq!(
                status(window),
                "Updating… · Showing: Local usage · 30 days ending 2026-11-06"
            );
            assert_eq!(checked_range(window), [target]);
            assert_eq!(scrolls(&view, cx), kept);

            // 失败：保留内容和位置，写明原因，范围胶囊回到内容对应的范围。
            finish(
                &view,
                Completion::Failed(InsightsError::Unreadable),
                window,
                cx,
            );
            for id in PANELS {
                assert!(window.try_find(id).is_some(), "failed read removed {id}");
            }
            assert_eq!(total_requests(window).as_deref(), Some("Requests: 90"));
            assert_eq!(
                status(window),
                "Update failed: Cannot read the usage database. Check file access. · Showing: Local usage · 30 days ending 2026-11-06"
            );
            assert_eq!(checked_range(window), ["30D"]);
            assert_eq!(scrolls(&view, cx), kept);
        }

        // 失败后仍可再选同一范围。
        view.update(cx, |this, cx| {
            this.scroll.set_offset(Default::default());
            cx.notify();
        });
        window.render_frame(cx);
        window.click("overview-window-90", cx);
        assert_eq!(checked_range(window), ["90D"]);
        scroll_away(&view, window, cx);

        // 范围改变后成功：页面和热力图不动，精确数值表回到顶部。
        finish(&view, success(daily_report(90, 2)), window, cx);
        assert_eq!(total_requests(window).as_deref(), Some("Requests: 180"));
        assert_eq!(
            status(window),
            "Updated · Local usage · 90 days ending 2026-11-06"
        );
        let after = scrolls(&view, cx);
        assert_eq!(after[..2], kept[..2]);
        assert_eq!(after[2..], [Point::default(), Point::default()]);

        // 范围不变时，精确数值表也不动。
        scroll_away(&view, window, cx);
        view.update(cx, |this, cx| this.refresh(cx));
        finish(&view, success(daily_report(90, 5)), window, cx);
        assert_eq!(total_requests(window).as_deref(), Some("Requests: 450"));
        assert_eq!(scrolls(&view, cx), kept);
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("retained content: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn starting_an_update_moves_no_panel(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    for (width, height) in [
        (theme::MIN_WIDTH, theme::MIN_HEIGHT),
        (1280., 800.),
        (2048., 1080.),
        (2560., 1440.),
    ] {
        for language in [Language::English, Language::Chinese] {
            let (handle, view) = stage.open_framed(cx, width, height);
            cx.update_window(handle, |_, window, cx| {
                cx.set_global(language);
                show(&view, daily_report(7, 3), window, cx);
                show_status(&view, stale_status(), window, cx);
                let bounds = |window: &Window| PANELS.map(|id| window.find(id).bounds());
                let before = bounds(window);
                window.click("overview-window-30", cx);
                window.render_frame(cx);
                assert!(view.read(cx).loading);
                assert_eq!(
                    bounds(window),
                    before,
                    "{width} {}",
                    language.pick("en", "zh")
                );
                finish(&view, success(daily_report(30, 3)), window, cx);
                assert_eq!(
                    window.find("overview-kpis").bounds(),
                    before[0],
                    "{width} {}",
                    language.pick("en", "zh")
                );
                window.remove_window();
            })
            .unwrap_or_else(|e| panic!("stable panels: {e}"));
        }
    }
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn chinese_states_name_the_update_and_the_shown_range(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 800.);
    cx.update_window(handle, |_, window, cx| {
        cx.set_global(Language::Chinese);
        show(&view, daily_report(7, 3), window, cx);
        assert_eq!(status(window), "已更新 · 本机用量 · 截至 2026-11-06 的 7 日");
        window.click("overview-window-30", cx);
        assert_eq!(
            status(window),
            "正在更新… · 当前显示：本机用量 · 截至 2026-11-06 的 7 日"
        );
        finish(
            &view,
            Completion::Failed(InsightsError::Unreadable),
            window,
            cx,
        );
        assert_eq!(
            status(window),
            "更新失败：无法读取用量数据库，请检查访问权限 · 当前显示：本机用量 · 截至 2026-11-06 的 7 日"
        );
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("chinese states: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn shorter_content_stops_every_scroll_inside_its_range(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open_framed(cx, 760., 800.);
    cx.update_window(handle, |_, window, cx| {
        show(&view, daily_report(30, 3), window, cx);
        window.click("overview-exact-toggle", cx);
        window.render_frame(cx);
        view.update(cx, |this, cx| {
            this.scroll.set_offset(point(px(0.), px(-100_000.)));
            this.heat_scroll.set_offset(point(px(-100_000.), px(0.)));
            this.exact_scroll.set_offset(point(px(0.), px(-100_000.)));
            cx.notify();
        });
        window.render_frame(cx);
        let before = scrolls(&view, cx);
        assert!(
            before
                .iter()
                .take(3)
                .all(|offset| *offset != Point::default())
        );

        // 同一范围，但大多数日子没有记录：精确数值表折叠，活动面板变成一行空态。
        let mut quiet = vec![0; 30];
        quiet[29] = 4;
        let shorter = WorkbenchReport {
            platforms: vec![source("codex", &quiet)],
            activity: None,
            ..daily_report(30, 3)
        };
        view.update(cx, |this, cx| this.refresh(cx));
        finish(&view, success(shorter), window, cx);
        window.render_frame(cx);
        let this = view.read(cx);
        assert!(this.scroll.max_offset().y > px(0.));
        assert_eq!(this.scroll.offset().y, -this.scroll.max_offset().y);
        assert!(this.scroll.offset().y > before[0].y);
        assert_eq!(this.exact_scroll.max_offset().y, px(0.));
        assert_eq!(this.exact_scroll.offset().y, px(0.));
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("clamped scroll: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn a_focused_exact_row_is_followed_by_date_or_handed_to_the_toggle(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 1600.);
    let focused = |window: &Window, id: &'static str| window.find(id).focused() == Some(true);
    cx.update_window(handle, |_, window, cx| {
        show(&view, daily_report(7, 3), window, cx);
        window.click("overview-exact-toggle", cx);
        window.render_frame(cx);
        view.update(cx, |this, cx| this.focus_main(window, cx));
        for _ in 0..30 {
            if window.find("overview-exact-11-04").focused() == Some(true) {
                break;
            }
            window.press("tab", cx);
        }
        assert!(focused(window, "overview-exact-11-04"));

        // 新的一天插到最前面：焦点跟随日期，不停在原来的行号上。
        let mut next_day = daily_report(7, 3);
        next_day.as_of = "2026-11-07".into();
        next_day.days.remove(0);
        next_day.days.push("11-07".into());
        view.update(cx, |this, cx| this.refresh(cx));
        finish(&view, success(next_day), window, cx);
        assert!(focused(window, "overview-exact-11-04"));
        assert!(!focused(window, "overview-exact-11-05"));

        // 这一天不再有记录，被折叠进无记录行：焦点交给展开按钮。
        let gone = WorkbenchReport {
            platforms: vec![source("codex", &[1, 1, 1, 0, 0, 0, 1])],
            ..daily_report(7, 3)
        };
        view.update(cx, |this, cx| this.refresh(cx));
        finish(&view, success(gone), window, cx);
        assert!(window.try_find("overview-exact-11-04").is_none());
    })
    .unwrap_or_else(|e| panic!("exact focus: {e}"));
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(focused(window, "overview-exact-toggle"));
        // 键盘可以从这里继续进入表格。
        window.press("tab", cx);
        assert!(focused(window, "overview-exact-11-06"));
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("toggle focus: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn an_update_leaves_focus_outside_the_table_alone(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 1600.);
    cx.update_window(handle, |_, window, cx| {
        show(&view, daily_report(30, 3), window, cx);
        window.click("overview-exact-toggle", cx);
        view.update(cx, |this, cx| this.focus_main(window, cx));
        window.render_frame(cx);
        assert_eq!(window.find("overview-window-7").focused(), Some(true));
        window.press("enter", cx);
        assert_eq!(window.find("overview-window-7").checked(), Some(true));
        finish(&view, success(daily_report(7, 3)), window, cx);
    })
    .unwrap_or_else(|e| panic!("outside focus: {e}"));
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("overview-window-7").focused(), Some(true));
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("outside focus kept: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn only_the_last_selected_range_takes_effect(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 800.);
    cx.update_window(handle, |_, window, cx| {
        show(&view, daily_report(7, 1), window, cx);
        window.click("overview-window-30", cx);
        let first = pending(&view, cx);
        window.click("overview-window-90", cx);
        let second = pending(&view, cx);
        window.click("overview-window-30", cx);
        let last = pending(&view, cx);

        // 两个旧响应先到：一个成功、一个失败，都不改变页面。
        deliver(&view, &second, success(daily_report(90, 9)), window, cx);
        deliver(
            &view,
            &first,
            Completion::Failed(InsightsError::Query),
            window,
            cx,
        );
        assert!(
            status(window).starts_with("Updating…"),
            "{}",
            status(window)
        );
        assert_eq!(total_requests(window).as_deref(), Some("Requests: 7"));
        assert_eq!(checked_range(window), ["30D"]);

        deliver(&view, &last, success(daily_report(30, 2)), window, cx);
        assert_eq!(total_requests(window).as_deref(), Some("Requests: 60"));
        // 新结果之后才到的旧响应同样丢弃。
        for old in [&first, &second, &last] {
            deliver(&view, old, success(daily_report(90, 9)), window, cx);
            deliver(&view, old, Completion::Cancelled, window, cx);
        }
        assert_eq!(total_requests(window).as_deref(), Some("Requests: 60"));
        assert_eq!(checked_range(window), ["30D"]);
        assert!(status(window).starts_with("Updated"), "{}", status(window));
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("race: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
async fn quick_switches_settle_on_the_last_range_with_real_reads(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    ccr_usage::fixtures::create_projection_db(&stage.root.path().join("missing-usage"));
    let (handle, view) = stage.open(cx, 1280., 800.);
    view.update(cx, |this, cx| this.refresh(cx));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        // 第一次读取：没有可保留的内容，用加载占位。
        assert!(window.try_find("overview-kpis").is_none());
        assert_eq!(status(window), "Reading local usage…");
    })
    .unwrap_or_else(|e| panic!("first read: {e}"));
    let settled = |days: u16| {
        let view = view.clone();
        move |_: &mut Window, cx: &mut gpui_kit::App| {
            let this = view.read(cx);
            !this.loading && this.report.as_ref().is_some_and(|r| r.window_days == days)
        }
    };
    cx.wait_for(handle, Duration::from_secs(10), settled(7))
        .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        for id in [
            "overview-window-30",
            "overview-window-90",
            "overview-window-7",
            "overview-window-90",
        ] {
            window.click(id, cx);
            assert!(window.try_find("overview-kpis").is_some());
        }
    })
    .unwrap_or_else(|e| panic!("quick switches: {e}"));
    cx.wait_for(handle, Duration::from_secs(10), settled(90))
        .await;
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(checked_range(window), ["90D"]);
        assert_eq!(
            view.read(cx).report.as_ref().map(|r| r.window_days),
            Some(90)
        );
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("settled: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn switching_the_environment_never_keeps_the_other_ones_content(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let services = stage.services();
    let (handle, view) = Stage::open_with(services.clone(), cx, 1280., 800.);
    let local = services.environment();
    cx.update_window(handle, |_, window, cx| {
        show(&view, daily_report(7, 3), window, cx);
        show_status(&view, stale_status(), window, cx);
        window.click("overview-window-30", cx);
        let late_local = pending(&view, cx);

        // 本机 → SSH：读数、面板和本机状态都清空，迟到的本机响应也不进来。
        services.select_environment(EnvironmentId::Ssh("fixture".into()));
        view.update(cx, |this, cx| this.open_remote(None, cx));
        deliver(&view, &late_local, success(daily_report(30, 9)), window, cx);
        for id in PANELS.into_iter().chain(["overview-last-sync"]) {
            assert!(window.try_find(id).is_none(), "SSH keeps local {id}");
        }

        view.update(cx, |this, cx| {
            this.task = None;
            this.gate.clear();
            this.loading = false;
            this.error = None;
            this.remote = Some(Arc::new(Overview {
                platforms: vec![PlatformSummary {
                    platform: Platform::Codex,
                    cli: true,
                    configuration: true,
                    session_sources: Some(3),
                }],
                usage: Ok(daily_report(7, 8)),
            }));
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(total_requests(window).as_deref(), Some("Requests: 56"));

        // SSH → 本机：远端内容和离开前的本机内容都不出现，直到本机重新读取成功。
        services.select_environment(local);
        view.update(cx, |this, cx| this.refresh(cx));
        window.render_frame(cx);
        for id in PANELS
            .into_iter()
            .filter(|id| *id != "overview-usage")
            .chain(["ssh-overview-codex", "ssh-overview-source"])
        {
            assert!(window.try_find(id).is_none(), "local keeps SSH {id}");
        }
        assert_eq!(status(window), "Reading local usage…");
        finish(
            &view,
            Completion::Failed(InsightsError::Unreadable),
            window,
            cx,
        );
        assert_eq!(total_requests(window), None);
        assert_eq!(
            status(window),
            "Cannot read the usage database. Check file access."
        );
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("environment switch: {e}"));
    stage.owner.shutdown();
}

/// 三个会随后台重读消失的入口：让它出现、让它消失。
type Entry = (
    &'static str,
    fn(&Entity<OverviewView>, &mut Window, &mut gpui_kit::App),
    fn(&Entity<OverviewView>, &mut Window, &mut gpui_kit::App),
);

const ENTRIES: [Entry; 3] = [
    (
        "overview-sync-usage",
        |view, window, cx| show_status(view, stale_status(), window, cx),
        |view, window, cx| show_status(view, UsageDataStatus::Unreadable, window, cx),
    ),
    (
        "overview-open-install",
        |view, window, cx| show_status(view, UsageDataStatus::Missing, window, cx),
        |view, window, cx| show_status(view, UsageDataStatus::Unreadable, window, cx),
    ),
    (
        "overview-open-sessions",
        |view, window, cx| {
            let outdated = WorkbenchReport {
                session_scope: SessionScope::Stale(None),
                session_count: None,
                ..daily_report(7, 3)
            };
            show(view, outdated, window, cx);
        },
        |view, window, cx| show(view, daily_report(7, 3), window, cx),
    ),
];

#[gpui_kit::test]
fn an_entry_that_disappears_hands_its_focus_to_reload(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    for (entry, appear, disappear) in ENTRIES {
        for (focused, expected) in [
            (entry, "overview-refresh"),
            // 焦点不在消失的入口上：不抢。
            ("overview-window-30", "overview-window-30"),
        ] {
            let (handle, view) = stage.open(cx, 1280., 1600.);
            cx.update_window(handle, |_, window, cx| {
                show(&view, daily_report(7, 3), window, cx);
                appear(&view, window, cx);
                view.update(cx, |this, cx| this.focus_main(window, cx));
                for _ in 0..30 {
                    window.render_frame(cx);
                    if window.find(focused).focused() == Some(true) {
                        break;
                    }
                    window.press("tab", cx);
                }
                assert_eq!(window.find(focused).focused(), Some(true));
                disappear(&view, window, cx);
                assert!(window.try_find(entry).is_none());
            })
            .unwrap_or_else(|e| panic!("{entry} disappears: {e}"));
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                assert_eq!(
                    window.find(expected).focused(),
                    Some(true),
                    "{entry} from {focused}"
                );
                // 键盘可以从这里继续。
                window.press("tab", cx);
                assert_eq!(window.find(expected).focused(), Some(false));
                window.remove_window();
            })
            .unwrap_or_else(|e| panic!("{entry} focus: {e}"));
        }
    }
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn focus_handed_to_reload_survives_the_read_in_progress(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 1600.);
    cx.update_window(handle, |_, window, cx| {
        show(&view, daily_report(7, 3), window, cx);
        show_status(&view, stale_status(), window, cx);
        view.update(cx, |this, cx| this.focus_main(window, cx));
        for _ in 0..30 {
            window.render_frame(cx);
            if window.find("overview-sync-usage").focused() == Some(true) {
                break;
            }
            window.press("tab", cx);
        }
        // 重读期间状态先到：此时「重新读取」不可用，但仍要接住焦点。
        view.update(cx, |this, cx| this.refresh(cx));
        show_status(&view, UsageDataStatus::Unreadable, window, cx);
        assert!(view.read(cx).loading);
    })
    .unwrap_or_else(|e| panic!("status first: {e}"));
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("overview-refresh").focused(), Some(true));
        if view.read(cx).loading {
            finish(&view, success(daily_report(7, 4)), window, cx);
        }
        assert_eq!(window.find("overview-refresh").focused(), Some(true));
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("kept focus: {e}"));
    stage.owner.shutdown();
}
