//! Three-tier page layout: columns, shared row edges, height allocation and resizing.
use super::*;
use gpui_kit::{Bounds, Point, component::Theme};

/// 系统标题栏在客户区之外；内容区再扣掉 1px 顶边，一直铺到窗口底边。
const TITLE_BAR: f32 = 32.;

/// 与外壳相同的内容区：左侧让出侧栏，上方让出 1px 顶边。
struct Sheet {
    overview: Entity<OverviewView>,
}

impl Render for Sheet {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let left = theme::sidebar_width(viewport.width) + theme::SHEET_EDGE;
        div().size_full().child(
            div()
                .ml(px(left))
                .mt(px(theme::SHEET_EDGE))
                .w(viewport.width - px(left))
                .h(viewport.height - px(theme::SHEET_EDGE))
                .child(self.overview.clone()),
        )
    }
}

fn client(width: f32, height: f32) -> Size<Pixels> {
    gpui_kit::size(px(width), px(height - TITLE_BAR))
}

/// 整窗（含标题栏）为 `width × height`。
fn open(
    stage: &Stage,
    cx: &mut TestAppContext,
    width: f32,
    height: f32,
) -> (AnyWindowHandle, Entity<OverviewView>) {
    open_with(stage.services(), cx, width, height)
}

fn open_with(
    services: Services,
    cx: &mut TestAppContext,
    width: f32,
    height: f32,
) -> (AnyWindowHandle, Entity<OverviewView>) {
    cx.update(|cx| {
        let mut overview = None;
        let (handle, _) = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(Bounds::new(
                    Point::default(),
                    client(width, height),
                ))),
                ..WindowOptions::default()
            },
            cx,
            |_, cx| {
                let view = cx.new(|cx| OverviewView::new(services, cx));
                overview = Some(view.clone());
                cx.new(|_| Sheet { overview: view })
            },
        )
        .unwrap_or_else(|e| panic!("sheet window: {e}"));
        (handle, overview.unwrap_or_else(|| panic!("overview")))
    })
}

const PANELS: [&str; 6] = [
    "overview-kpis",
    "overview-usage",
    "overview-platforms",
    "overview-activity",
    "overview-distribution",
    "overview-leaders",
];
const WINDOWS: [(f32, f32); 4] = [(960., 640.), (1280., 800.), (2048., 1080.), (2560., 1440.)];

fn at(window: &Window, id: &str) -> Bounds<Pixels> {
    window.find(SharedString::from(id.to_string())).bounds()
}

fn near(a: Pixels, b: Pixels) -> bool {
    (a - b).abs() <= px(1.)
}

/// `count` 个来源，请求数递减。超过 6 个时用没有工作台的来源，合计行与“没有记录”同时出现。
fn sources(count: usize) -> WorkbenchReport {
    let ids: &[&str] = if count > 6 {
        &[
            "kimi_code",
            "pi",
            "zcode",
            "s4",
            "s5",
            "s6",
            "s7",
            "s8",
            "s9",
        ]
    } else {
        &["claude", "codex", "grok", "antigravity", "kimi_code", "pi"]
    };
    WorkbenchReport {
        platforms: ids[..count]
            .iter()
            .zip((1..=9).rev())
            .map(|(id, scale)| source(id, &[scale * 10, 0, scale * 20, 5, scale, 0, scale * 30]))
            .collect(),
        ..report_fixture(Some(activity_fixture()))
    }
}

fn rows(window: &Window, report: &WorkbenchReport) -> Vec<Bounds<Pixels>> {
    report
        .platforms
        .iter()
        .filter_map(|platform| {
            let id = SharedString::from(format!("overview-platform-{}", platform.id));
            Some(window.try_find(id)?.bounds())
        })
        .collect()
}

/// 面板内每个可观察节点都在面板的实际范围内；自身横向滚动的区域除外。
fn assert_contained(window: &Window, label: &str) {
    let scrolled = ["overview-exact-table", "overview-heat-weeks"];
    for node in gpui_kit::base::test_support::snapshots(window) {
        let path: Vec<_> = node.path().iter().map(ToString::to_string).collect();
        let Some(panel) = PANELS
            .iter()
            .find(|panel| path.iter().any(|id| id == *panel))
        else {
            continue;
        };
        if path
            .iter()
            .rev()
            .skip(1)
            .any(|id| scrolled.contains(&id.as_str()))
        {
            continue;
        }
        let (panel, bounds) = (at(window, panel), node.bounds());
        assert!(
            bounds.left() >= panel.left() - px(0.5)
                && bounds.right() <= panel.right() + px(0.5)
                && bounds.top() >= panel.top() - px(0.5)
                && bounds.bottom() <= panel.bottom() + px(0.5),
            "{label}: {path:?} {bounds:?} leaves {panel:?}"
        );
    }
}

fn page_max(view: &Entity<OverviewView>, cx: &App) -> Point<Pixels> {
    view.read(cx).scroll.max_offset()
}

#[test]
fn tier_and_columns_follow_the_content_width() {
    let at = |width: f32| Geometry::new(gpui_kit::size(px(width), px(800.)));
    // 内容宽 = 窗口宽 − 侧栏 − 1 − 两侧内边距，最宽 2000。
    for (width, tier, padding, content) in [
        (960., Tier::Single, 16., 743.),
        (1039., Tier::Single, 16., 822.),
        (1040., Tier::Double, 24., 775.),
        (1280., Tier::Double, 24., 1015.),
        (1864., Tier::Double, 24., 1599.),
        (1865., Tier::Wide, 24., 1600.),
        (2048., Tier::Wide, 24., 1783.),
        (2265., Tier::Wide, 24., 2000.),
        (2560., Tier::Wide, 24., 2000.),
    ] {
        let geometry = at(width);
        assert_eq!(
            (geometry.tier, geometry.padding, geometry.content_w),
            (tier, padding, content),
            "{width}"
        );
        let (plot, row, activity) = match tier {
            Tier::Single => ((232., 232.), (46., 46.), content),
            Tier::Double => ((232., 232.), (40., 140.), content),
            Tier::Wide => ((320., 560.), (40., 140.), 910.),
        };
        assert_eq!((geometry.plot.min, geometry.plot.max), plot, "{width}");
        assert_eq!(
            (geometry.platform_row.min, geometry.platform_row.max),
            row,
            "{width}"
        );
        assert_eq!(geometry.activity_w, activity, "{width}");
    }
}

#[gpui_kit::test]
fn panels_follow_the_three_tiers_without_page_overflow(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    for (width, height) in WINDOWS {
        let (handle, view) = open(&stage, cx, width, height);
        cx.update_window(handle, |_, window, cx| {
            show_status(&view, stale_status(), window, cx);
            show(&view, sources(6), window, cx);
            let label = format!("{width}×{height}");
            let page = at(window, "overview-root");
            let [kpis, usage, platforms, activity, distribution, leaders] =
                PANELS.map(|id| at(window, id));

            let gap = px(16.);
            let (left, right) = if width < 1040. {
                let edges = (page.left() + px(16.), page.right() - px(16.));
                let mut above = kpis;
                for panel in [usage, platforms, activity, distribution, leaders] {
                    assert_eq!(panel.top() - above.bottom(), gap, "{label}");
                    above = panel;
                }
                for panel in PANELS.map(|id| at(window, id)) {
                    assert_eq!((panel.left(), panel.right()), edges, "{label}");
                }
                assert!(near(
                    at(window, "overview-chart-bars").size.height,
                    px(232.)
                ));
                for row in rows(window, &sources(6)) {
                    // 46px 行高含 1px 分隔线。
                    assert!(near(row.size.height, px(45.)), "{label}: {row:?}");
                }
                edges
            } else if width < 1865. {
                assert_eq!(kpis.right() - kpis.left(), activity.size.width, "{label}");
                assert_eq!(platforms.size.width, px(396.), "{label}");
                assert_eq!(platforms.left() - usage.right(), gap, "{label}");
                assert_eq!(usage.top() - kpis.bottom(), gap, "{label}");
                assert_eq!(activity.top() - usage.bottom(), gap, "{label}");
                assert_eq!(distribution.top() - activity.bottom(), gap, "{label}");
                assert_eq!(leaders.left() - distribution.right(), gap, "{label}");
                assert_eq!(usage.left(), kpis.left(), "{label}");
                assert_eq!(platforms.right(), kpis.right(), "{label}");
                // 打开默认窗口，不滚动就能看完指标、图表和平台对比。
                assert!(
                    usage.bottom() <= page.bottom(),
                    "{label}: {usage:?} in {page:?}"
                );
                (kpis.left(), kpis.right())
            } else {
                assert_eq!(kpis.size.width, px(248.), "{label}");
                assert_eq!(platforms.size.width, px(480.), "{label}");
                assert_eq!(activity.size.width, px(910.), "{label}");
                assert_eq!(usage.left() - kpis.right(), gap, "{label}");
                assert_eq!(platforms.left() - usage.right(), gap, "{label}");
                assert_eq!(distribution.left() - activity.right(), gap, "{label}");
                assert_eq!(leaders.left() - distribution.right(), gap, "{label}");
                assert_eq!((kpis.top(), kpis.bottom()), (usage.top(), usage.bottom()));
                assert_eq!(
                    (activity.top(), activity.bottom()),
                    (distribution.top(), distribution.bottom())
                );
                assert_eq!(activity.top() - usage.bottom(), gap, "{label}");
                assert_eq!(activity.left(), kpis.left(), "{label}");
                assert_eq!(leaders.right(), platforms.right(), "{label}");
                (kpis.left(), platforms.right())
            };
            // 内容最宽 2000px，超出后居中。
            let expected =
                (f32::from(page.size.width) - 2. * theme::content_padding(px(width))).min(2000.);
            assert_eq!(right - left, px(expected), "{label}");
            assert!(near(left - page.left(), page.right() - right), "{label}");
            let heading = at(window, "overview-heading");
            assert_eq!(
                heading.left(),
                left,
                "{label}: heading shares the left edge"
            );
            if width >= 1040. {
                assert_eq!(
                    (usage.top(), usage.bottom()),
                    (platforms.top(), platforms.bottom())
                );
                assert_eq!(
                    (distribution.top(), distribution.bottom()),
                    (leaders.top(), leaders.bottom())
                );
                assert!(near(distribution.size.width, leaders.size.width), "{label}");
            }
            // 热力图不超出面板，摘要在图例下方。
            let legend = at(window, "overview-heat-legend");
            let summary = at(window, "overview-activity-summary");
            assert!(summary.top() >= legend.bottom(), "{label}");
            assert!(
                at(window, "overview-heat-grid").right() <= activity.right() - px(16.),
                "{label}"
            );
            assert_eq!(page_max(&view, cx).x, px(0.), "{label}");
            assert_contained(window, &label);
            window.remove_window();
        })
        .unwrap_or_else(|e| panic!("tiers {width}: {e}"));
    }
    stage.owner.shutdown();
}

/// 无头字体每字 0.6em，比 Segoe UI 宽，换行只会更多。
#[gpui_kit::test]
fn everything_fits_one_2048_by_1080_screen(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let outdated = NaiveDate::from_ymd_opt(2026, 10, 30);
    for language in [Language::English, Language::Chinese] {
        cx.update(|cx| cx.set_global(language));
        let (handle, view) = open(&stage, cx, 2048., 1080.);
        cx.update_window(handle, |_, window, cx| {
            show_status(&view, stale_status(), window, cx);
            // 会话归档未更新时说明位多一行链接，竖排指标最高。
            for (count, scope) in [0, 1, 6, 9].into_iter().flat_map(|count| {
                [SessionScope::Window, SessionScope::Stale(outdated)].map(|scope| (count, scope))
            }) {
                let label = format!("{count} sources, {scope:?}");
                // 项目不少于 8 个且归属不完整：项目页签比模型页签多一行说明。
                let mut activity = activity_fixture();
                activity.projects = activity.models.clone();
                activity.totals.project_attribution_complete = false;
                let report = WorkbenchReport {
                    session_scope: scope,
                    activity: Some(activity),
                    ..sources(count)
                };
                show(&view, report, window, cx);
                let page = at(window, "overview-root");
                assert_eq!(page.size.height, px(1080. - 32. - 1.));
                for tab in ["overview-leaders-projects", "overview-leaders-models"] {
                    window.click(tab, cx);
                    window.render_frame(cx);
                    assert_eq!(page_max(&view, cx), Point::default(), "{label} {tab}");
                    assert!(window.try_find("overview-leader-7").is_some(), "{tab}");
                    for id in PANELS {
                        assert!(
                            at(window, id).bottom() <= page.bottom() - px(24.),
                            "{label} {tab}: {id}"
                        );
                    }
                }
            }
            window.remove_window();
        })
        .unwrap_or_else(|e| panic!("one screen: {e}"));
    }
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn chart_and_platform_list_end_together_for_every_source_count(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    for ((width, height), font) in [(1280., 800.), (2048., 1080.), (2560., 1440.)]
        .into_iter()
        .flat_map(|window| [(window, 14.), (window, 20.)])
    {
        let (handle, view) = open(&stage, cx, width, height);
        cx.update_window(handle, |_, window, cx| {
            Theme::global_mut(cx).font_size = px(font);
            let base = px(if width < 1865. { 232. } else { 320. });
            for count in [0, 1, 6, 9] {
                let label = format!("{width}×{height} {font}px {count} sources");
                let report = sources(count);
                show(&view, report.clone(), window, cx);
                let usage = at(window, "overview-usage");
                let platforms = at(window, "overview-platforms");
                assert!(near(usage.top(), platforms.top()), "{label}");
                assert!(near(usage.bottom(), platforms.bottom()), "{label}");
                assert_contained(window, &label);

                // 绘图区与列表实色区都铺到面板内边距，没有各自的空隙。
                let bars = at(window, "overview-chart-bars");
                let surface = at(window, "overview-platforms-surface");
                assert!(
                    near(usage.bottom() - bars.bottom(), px(17.)),
                    "{label}: {bars:?}"
                );
                assert!(
                    near(platforms.bottom() - surface.bottom(), px(13.)),
                    "{label}"
                );
                assert!(bars.size.height >= base - px(0.5), "{label}: {bars:?}");
                // 高度超过上限只有一种情况：大字号下竖排指标自身更高，同一行仍要对齐。
                let note = at(window, "overview-total-sessions-note");
                assert!(
                    bars.size.height <= px(560.5) || near(usage.bottom() - note.bottom(), px(17.)),
                    "{label}: {bars:?}"
                );

                let rows = rows(window, &report);
                assert_eq!(rows.len(), count.min(6), "{label}");
                for pair in rows.windows(2) {
                    let pitch = pair[1].top() - pair[0].top();
                    assert!(
                        (px(39.5)..=px(140.5)).contains(&pitch),
                        "{label}: {pitch:?}"
                    );
                    assert!(near(pair[0].size.height, pair[1].size.height), "{label}");
                }
                // 平台行、合计行、说明行自上而下互不重叠，都在实色区内。
                let mut lines = rows.clone();
                for id in ["overview-platforms-rest", "overview-platforms-none"] {
                    lines.extend(window.try_find(id).map(|line| line.bounds()));
                }
                assert_eq!(
                    window.try_find("overview-platforms-rest").is_some(),
                    count > 6,
                    "{label}"
                );
                for pair in lines.windows(2) {
                    assert!(
                        pair[1].top() >= pair[0].bottom() - px(0.5),
                        "{label}: {lines:?}"
                    );
                }
                let last = lines.last().unwrap_or_else(|| panic!("{label}: no line"));
                assert!(
                    last.bottom() <= surface.bottom() - px(3.5),
                    "{label}: {last:?}"
                );
                // 行未到 140px 时占满列表；到上限后靠上，余量留在下方。
                let filled = near(last.bottom(), surface.bottom() - px(4.));
                match rows.first() {
                    Some(row) => {
                        assert_eq!(filled, row.size.height < px(138.5), "{label}: {row:?}");
                        let trend = at(
                            window,
                            &format!("overview-platform-{}-trend", report.platforms[0].id),
                        );
                        // 趋势图随行高变化：行内上下各 8px、2px 描边和 1px 基线。
                        assert!(
                            near(trend.size.height, row.size.height - px(21.)),
                            "{label}: {trend:?} in {row:?}"
                        );
                    }
                    None => assert!(!filled, "{label}"),
                }
            }
            window.remove_window();
        })
        .unwrap_or_else(|e| panic!("shared edges {width}: {e}"));
    }
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn only_the_wide_chart_takes_extra_height(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let plot = |cx: &mut TestAppContext, width, height, count| {
        let (handle, view) = open(&stage, cx, width, height);
        cx.update_window(handle, |_, window, cx| {
            show(&view, sources(count), window, cx);
            let others = [
                "overview-activity",
                "overview-distribution",
                "overview-leaders",
            ]
            .map(|id| at(window, id).size.height);
            let plot = at(window, "overview-chart-bars").size.height;
            window.remove_window();
            (plot, others)
        })
        .unwrap_or_else(|e| panic!("plot height {height}: {e}"))
    };
    // 双列：来源少时保持 232，6 个来源时为补齐列表而增高；与窗口高度无关。
    let (short, _) = plot(cx, 1280., 800., 1);
    assert_eq!(short, px(232.));
    assert_eq!(plot(cx, 1280., 1600., 1).0, short);
    let (raised, _) = plot(cx, 1280., 800., 6);
    assert!(raised > short, "{raised:?}");
    assert_eq!(plot(cx, 1280., 1600., 6).0, raised);

    // 宽屏：随可用高度增长，最高 560；其他面板不变。
    let heights: Vec<_> = [700., 1080., 1120., 1440., 2000.]
        .into_iter()
        .map(|height| plot(cx, 2048., height, 6))
        .collect();
    assert!(heights[0].0 >= px(320.), "{heights:?}");
    assert!(heights[1].0 > heights[0].0, "{heights:?}");
    assert!(near(heights[2].0 - heights[1].0, px(40.)), "{heights:?}");
    assert!(near(heights[3].0, px(560.)), "{heights:?}");
    assert!(near(heights[4].0, px(560.)), "{heights:?}");
    assert!(
        heights.iter().all(|(_, others)| *others == heights[0].1),
        "{heights:?}"
    );
    stage.owner.shutdown();
}

/// 双列档的平台面板只有 396px；最大界面字号下四列仍各占其位。
#[gpui_kit::test]
fn platform_columns_fit_the_narrow_panel_at_every_font_size(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = open(&stage, cx, 1040., 800.);
    cx.update_window(handle, |_, window, cx| {
        for font in [12., 14., 16., 18., 20.] {
            Theme::global_mut(cx).font_size = px(font);
            let mut report = sources(6);
            report.platforms[0] = source("claude", &[9_999_999, 0, 0, 0, 0, 0, 0]);
            show(&view, report, window, cx);
            let row = at(window, "overview-platform-claude");
            let name = at(window, "overview-platform-claude-name");
            let trend = at(window, "overview-platform-claude-trend");
            let requests = at(window, "overview-platform-claude-requests");
            let share = at(window, "overview-platform-claude-share");
            // 七位数仍写完整读数，不缩写。
            assert!(
                window
                    .find("overview-platform-claude")
                    .label()
                    .is_some_and(|label| label.contains("9,999,999"))
            );
            // 字宽取自 Segoe UI：Claude Code 5.64em、9,999,999 4.21em、100% 2.44em。
            assert!(name.size.width >= px(5.64 * font), "{font}: {name:?}");
            assert!(
                requests.size.width >= px(4.21 * font),
                "{font}: {requests:?}"
            );
            assert!(share.size.width >= px(2.44 * font), "{font}: {share:?}");
            // 列标题折行后最宽的一段是 “Daily” / “trend” 与 “逐日”，12/14 字号下 2.4em。
            assert!(
                trend.size.width >= px(2.4 * font * 12. / 14.),
                "{font}: {trend:?}"
            );
            for pair in [name, trend, requests, share].windows(2) {
                assert!(
                    pair[1].left() - pair[0].right() >= px(7.5),
                    "{font}: {pair:?}"
                );
            }
            assert!(
                share.right() <= row.right() - px(8.),
                "{font}: {share:?} in {row:?}"
            );
        }
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("columns: {e}"));
    stage.owner.shutdown();
}

/// 大字号下状态词与长数字都留在自己的格子里，四格仍同尺寸、同基线。
#[gpui_kit::test]
fn readings_fit_their_cells_at_every_font_size(cx: &mut TestAppContext) {
    // 字宽取自 Segoe UI Semibold（数字按 tnum 等宽），中文每字 1em；无头字体的字宽不同，不能直接量。
    let ems = |reading: &str| match reading {
        "Out of date" => 5.21,
        "Unindexed" => 4.90,
        "Unavailable" => 5.28,
        "未更新" | "未索引" | "不可用" => 3.,
        "$123456.78" => 5.41,
        "1000.0M" => 4.05,
        "1000.0B" => 3.73,
        other => panic!("no measured width for {other}"),
    };
    let stage = Stage::boot(cx);
    let outdated = NaiveDate::from_ymd_opt(2026, 10, 30);
    for (width, columns) in [(960., 2), (1040., 4), (1280., 4), (1865., 1), (2048., 1)] {
        let (handle, view) = open(&stage, cx, width, 1080.);
        cx.update_window(handle, |_, window, cx| {
            for (language, font) in [Language::English, Language::Chinese]
                .into_iter()
                .flat_map(|language| [12., 14., 16., 18., 20.].map(|font| (language, font)))
            {
                cx.set_global(language);
                Theme::global_mut(cx).font_size = px(font);
                for (scope, recorded_cost) in [
                    (
                        SessionScope::Stale(outdated),
                        RecordedCost::Known(123_456.78),
                    ),
                    (SessionScope::Stale(None), RecordedCost::Unavailable),
                    (SessionScope::Unindexed, RecordedCost::Known(123_456.78)),
                    (SessionScope::Unreadable, RecordedCost::Unavailable),
                ] {
                    let label = format!("{width} {font}px {scope:?}");
                    let report = WorkbenchReport {
                        requests: 999_999_999,
                        tokens: 999_999_999_999,
                        session_scope: scope,
                        session_count: None,
                        recorded_cost,
                        ..sources(1)
                    };
                    show(&view, report, window, cx);
                    let model = view
                        .read(cx)
                        .read_model
                        .as_ref()
                        .map(|cached| Arc::clone(&cached.model))
                        .unwrap_or_else(|| panic!("model"));
                    let kpis = &model.kpis;
                    let readings = [&kpis.cost, &kpis.requests, &kpis.tokens, &kpis.sessions]
                        .map(|cell| at(window, cell.id));
                    for (cell, bounds) in [&kpis.cost, &kpis.requests, &kpis.tokens, &kpis.sessions]
                        .into_iter()
                        .zip(readings)
                    {
                        // 行高是字号的 1.2 倍。
                        let size = f32::from(bounds.size.height) / 1.2;
                        let text = ems(&cell.reading) * size;
                        assert!(
                            text <= f32::from(bounds.size.width),
                            "{label}: {} needs {text} in {bounds:?}",
                            cell.reading
                        );
                        // 只在放不下时收小，且不小于默认字号的 28px。
                        let floor = 28. * font.min(14.) / 14.;
                        assert!(size >= floor - 0.5, "{label}: {size}");
                        assert_eq!(bounds.size.height, readings[0].size.height, "{label}");
                    }
                    for row in readings.chunks(columns) {
                        assert!(row.iter().all(|cell| cell.top() == row[0].top()), "{label}");
                    }
                }
            }
            window.remove_window();
        })
        .unwrap_or_else(|e| panic!("readings {width}: {e}"));
    }
    stage.owner.shutdown();
}

fn resize(cx: &mut TestAppContext, handle: AnyWindowHandle, width: f32, height: f32) {
    cx.simulate_window_resize(handle, client(width, height));
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("resize {width}: {e}"));
}

#[gpui_kit::test]
fn dragging_across_tiers_keeps_scroll_focus_and_expansion(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = open(&stage, cx, 1280., 640.);
    let mut report = sources(6);
    report.window_days = 30;
    report.days = dates(30);
    for platform in &mut report.platforms {
        platform.requests_by_day = vec![3; 30];
        platform.requests = 90;
    }
    cx.update_window(handle, |_, window, cx| {
        show(&view, report, window, cx);
        window.click("overview-exact-toggle", cx);
        window.render_frame(cx);
        view.update(cx, |this, cx| {
            this.leaders = insights::Leaders::Projects;
            window.focus(&this.exact_rows[12].0, cx);
            this.exact_scroll.scroll_to_item(12);
            this.scroll.set_offset(point(px(0.), px(-200.)));
        });
        window.render_frame(cx);
    })
    .unwrap_or_else(|e| panic!("prepare: {e}"));
    let state = |cx: &mut TestAppContext| {
        cx.update_window(handle, |_, window, cx| {
            let this = view.read(cx);
            (
                this.exact_scroll.offset().y,
                this.scroll.offset().y,
                this.exact_rows[12].0.is_focused(window),
                this.show_exact,
                window.find("overview-leaders-projects").checked(),
                window.find("overview-exact-table").visible(),
            )
        })
        .unwrap_or_else(|e| panic!("state: {e}"))
    };
    let before = state(cx);
    assert!(before.0 < px(0.) && before.1 == px(-200.), "{before:?}");
    assert_eq!((before.2, before.3, before.4), (true, true, Some(true)));
    for width in [1000., 1900., 2300., 1280.] {
        resize(cx, handle, width, 640.);
        assert_eq!(state(cx), before, "{width}");
    }

    // 键盘焦点停在按钮上时，跨档后仍是同一个按钮。
    for id in [
        "overview-exact-toggle",
        "overview-platform-codex",
        "overview-dist-weekday",
        "overview-leaders-agents",
    ] {
        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |this, cx| this.focus_main(window, cx));
            for _ in 0..80 {
                window.render_frame(cx);
                if window.find(id).focused() == Some(true) {
                    break;
                }
                window.press("tab", cx);
            }
            assert_eq!(window.find(id).focused(), Some(true), "{id}");
        })
        .unwrap_or_else(|e| panic!("focus {id}: {e}"));
        for width in [1000., 1900., 1280.] {
            resize(cx, handle, width, 640.);
            cx.update_window(handle, |_, window, _| {
                assert_eq!(window.find(id).focused(), Some(true), "{id} at {width}");
            })
            .unwrap_or_else(|e| panic!("focus {id}: {e}"));
        }
    }
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap_or_else(|e| panic!("close: {e}"));
    stage.owner.shutdown();
}

/// 热力图只在比最小窗口还窄时横向滚动；放得下的宽度不能把位置清掉。
#[gpui_kit::test]
fn heatmap_keeps_its_week_after_a_width_that_fits(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = open(&stage, cx, 760., 800.);
    let offset = |cx: &mut TestAppContext| {
        cx.update_window(handle, |_, window, _| {
            at(window, "overview-heat-grid").left() - at(window, "overview-heat-weeks").left()
        })
        .unwrap_or_else(|e| panic!("offset: {e}"))
    };
    cx.update_window(handle, |_, window, cx| show(&view, sources(1), window, cx))
        .unwrap_or_else(|e| panic!("show: {e}"));
    let latest = offset(cx);
    assert!(latest < px(0.), "{latest:?}");
    for scrolled in [latest, latest / 2.] {
        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |this, cx| {
                this.heat_scroll.set_offset(point(scrolled, px(0.)));
                cx.notify();
            });
            window.render_frame(cx);
        })
        .unwrap_or_else(|e| panic!("scroll: {e}"));
        for width in [1280., 2048., 960.] {
            resize(cx, handle, width, 800.);
            assert_eq!(offset(cx), px(0.), "{width}");
        }
        resize(cx, handle, 760., 800.);
        assert!(
            near(offset(cx), scrolled),
            "{:?} vs {scrolled:?}",
            offset(cx)
        );
    }
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap_or_else(|e| panic!("close: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn sparse_reports_keep_the_layout_stable(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    for (width, height) in WINDOWS {
        let (handle, view) = open(&stage, cx, width, height);
        cx.update_window(handle, |_, window, cx| {
            let one_day = WorkbenchReport {
                platforms: vec![source("codex", &[0, 0, 0, 0, 0, 0, 9])],
                ..report_fixture(Some(activity_fixture()))
            };
            let empty = WorkbenchReport {
                platforms: Vec::new(),
                requests: 0,
                tokens: 0,
                ..report_fixture(Some(HomeInsightsSnapshot {
                    daily: Vec::new(),
                    hourly: vec![0; 24],
                    weekday: vec![0; 7],
                    agents: Vec::new(),
                    projects: Vec::new(),
                    models: Vec::new(),
                    ..activity_fixture()
                }))
            };
            let full = {
                show(&view, sources(6), window, cx);
                PANELS.map(|id| (at(window, id).left(), at(window, id).size.width))
            };
            for (name, report) in [("one day", one_day), ("no records", empty)] {
                let label = format!("{width}×{height} {name}");
                show(&view, report, window, cx);
                // 面板的列位置和宽度不随数据变化。
                let now = PANELS.map(|id| (at(window, id).left(), at(window, id).size.width));
                assert_eq!(now, full, "{label}");
                assert_eq!(page_max(&view, cx).x, px(0.), "{label}");
                assert_contained(window, &label);
                if width >= 1040. {
                    let (usage, platforms) = (
                        at(window, "overview-usage"),
                        at(window, "overview-platforms"),
                    );
                    assert!(near(usage.bottom(), platforms.bottom()), "{label}");
                }
            }
            window.remove_window();
        })
        .unwrap_or_else(|e| panic!("sparse {width}: {e}"));
    }
    stage.owner.shutdown();
}

/// 重绘只读新的绘图区尺寸：跨档后柱子仍在绘图区内，悬停读到同一天。
#[gpui_kit::test]
fn bars_scale_and_hover_follow_the_plot_after_a_tier_change(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = open(&stage, cx, 1280., 800.);
    cx.update_window(handle, |_, window, cx| {
        show(
            &view,
            WorkbenchReport {
                platforms: vec![source("codex", &[0, 0, 50, 0, 0, 0, 100])],
                ..report_fixture(Some(activity_fixture()))
            },
            window,
            cx,
        );
    })
    .unwrap_or_else(|e| panic!("show: {e}"));
    let mut seen = Vec::new();
    for (width, height) in [(1280., 800.), (2048., 1080.), (960., 640.), (2560., 1440.)] {
        resize(cx, handle, width, height);
        cx.update_window(handle, |_, window, cx| {
            let area = at(window, "overview-chart-bars");
            let scale = window.scale_factor();
            let ink = gpui_kit::Background::from(theme::chart_series("codex", cx.theme().mode));
            let bars: Vec<_> = window
                .painted_quads()
                .into_iter()
                .filter(|quad| {
                    quad.background == ink && {
                        let (x, y) = (quad.bounds.center().x, quad.bounds.center().y);
                        area.contains(&point(px(x.as_f32() / scale), px(y.as_f32() / scale)))
                    }
                })
                .map(|quad| quad.bounds)
                .collect();
            let tallest = bars
                .iter()
                .map(|bar| bar.size.height.as_f32())
                .fold(0., f32::max)
                / scale;
            // 峰值 100 就是刻度上限：柱高等于绘图区减去上方半行与下方一行半（行高 18px）。
            let zero = at(window, "overview-chart-scale-0").center().y;
            let top = at(window, "overview-chart-scale-100").center().y;
            assert!(
                (tallest - f32::from(zero - top)).abs() <= 1.,
                "{width}: {tallest}"
            );
            let dates = at(window, "overview-chart-axis");
            assert!(dates.bottom() <= area.bottom() + px(0.5), "{width}");
            assert!(near(dates.right(), area.right()), "{width}");
            seen.push(tallest);

            let last = bars
                .iter()
                .max_by(|a, b| a.left().as_f32().total_cmp(&b.left().as_f32()))
                .unwrap_or_else(|| panic!("{width}: no bar"));
            let position = point(
                px(last.center().x.as_f32() / scale),
                px(last.center().y.as_f32() / scale),
            );
            let chart = view
                .read(cx)
                .read_model
                .as_ref()
                .map(|cached| Arc::clone(&cached.model.chart.plot))
                .unwrap_or_else(|| panic!("model"));
            assert_eq!(
                plot::PlotLayout::new(chart, area, window, cx)
                    .hit(position)
                    .map(|(_, text)| text.to_string())
                    .as_deref(),
                Some("11-06 · Codex: 100 requests"),
                "{width}"
            );
        })
        .unwrap_or_else(|e| panic!("bars {width}: {e}"));
    }
    // 单列与双列一致；宽屏更高，2560×1440 最高。
    assert!(
        seen[0] == seen[2] && seen[1] > seen[0] && seen[3] > seen[1],
        "{seen:?}"
    );
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap_or_else(|e| panic!("close: {e}"));
    stage.owner.shutdown();
}

/// SSH 概览没有图表与平台面板，只按宽度规则排列指标并限制内容宽度。
#[gpui_kit::test]
fn ssh_overview_follows_the_width_rules_only(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    for (width, height) in WINDOWS {
        let services = stage.services();
        services.select_environment(EnvironmentId::Ssh("fixture".into()));
        let (handle, view) = open_with(services, cx, width, height);
        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |this, cx| {
                this.remote = Some(Arc::new(crate::runtime::insights::remote::Overview {
                    platforms: Vec::new(),
                    usage: Ok(report_fixture(None)),
                }));
                cx.notify();
            });
            window.render_frame(cx);
            let page = at(window, "overview-root");
            let band = at(window, "overview-kpis");
            let expected =
                (f32::from(page.size.width) - 2. * theme::content_padding(px(width))).min(2000.);
            assert_eq!(band.size.width, px(expected), "{width}");
            assert!(near(band.left() - page.left(), page.right() - band.right()));
            assert_eq!(at(window, "ssh-overview-source").left(), band.left());
            let tops = KPI_IDS.map(|id| at(window, id).top());
            // 单列 2×2，其余宽度一行四格。
            assert_eq!(tops[0], tops[1], "{width}");
            assert_eq!(tops[2] == tops[0], width >= 1040., "{width}");
            assert_eq!(page_max(&view, cx).x, px(0.), "{width}");
            for id in ["overview-usage", "overview-platforms", "overview-activity"] {
                assert!(window.try_find(id).is_none(), "{width}: {id}");
            }
            window.remove_window();
        })
        .unwrap_or_else(|e| panic!("ssh {width}: {e}"));
    }
    stage.owner.shutdown();
}
