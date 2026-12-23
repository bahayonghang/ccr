//! Daily request chart: scale, stacking, bar width, visible sources and resizing.
use super::super::{
    hover_tooltip::HoverTooltipController,
    platforms::trend,
    plot::{PlotLayout, plot},
};
use super::*;
use gpui_kit::{Background, Bounds, Point};

const MAX_BAR_WIDTH: f32 = 48.;

fn chart_report(sources: &[(&str, &[i64])]) -> WorkbenchReport {
    let days = sources.first().map_or(7, |(_, daily)| daily.len()) as u16;
    let platforms: Vec<_> = sources
        .iter()
        .map(|(id, daily)| source(id, daily))
        .collect();
    WorkbenchReport {
        window_days: days,
        requests: platforms.iter().map(|platform| platform.requests).sum(),
        days: dates(days),
        platforms,
        ..report_fixture(None)
    }
}

/// 与窗口里那张图表同一尺寸的布局，用来查询悬停命中。
pub(super) fn layout(
    view: &Entity<OverviewView>,
    bounds: Bounds<Pixels>,
    window: &Window,
    cx: &App,
) -> PlotLayout {
    let model = view
        .read(cx)
        .read_model
        .as_ref()
        .unwrap_or_else(|| panic!("chart model"));
    PlotLayout::new(Arc::clone(&model.model.chart.plot), bounds, window, cx)
}

/// 某来源在 `area` 内画出的色块（逻辑像素），按横向位置排列。圆角色块在绘制时会拆成几片，
/// 相接的片段合并回一块。
fn painted(window: &Window, area: Bounds<Pixels>, id: &str, cx: &App) -> Vec<Bounds<Pixels>> {
    let ink = Background::from(theme::chart_series(id, cx.theme().mode));
    let scale = window.scale_factor();
    let mut blocks: Vec<Bounds<Pixels>> = Vec::new();
    for quad in window.painted_quads() {
        if quad.background != ink {
            continue;
        }
        let logical = |value: gpui_kit::ScaledPixels| px(value.as_f32() / scale);
        let visible = quad.bounds.intersect(&quad.content_mask.bounds);
        let mut block = Bounds::from_corners(
            point(logical(visible.left()), logical(visible.top())),
            point(logical(visible.right()), logical(visible.bottom())),
        );
        if !area.contains(&block.center()) {
            continue;
        }
        while let Some(index) = blocks
            .iter()
            .position(|other| other.dilate(px(0.25)).intersects(&block))
        {
            block = block.union(&blocks.swap_remove(index));
        }
        blocks.push(block);
    }
    blocks.sort_by(|a, b| f32::from(a.left()).total_cmp(&f32::from(b.left())));
    blocks
}

/// 刻度标签：`(数值, 文字, 边界)`，自下而上。
fn scale(window: &Window) -> Vec<(i64, String, Bounds<Pixels>)> {
    let mut labels: Vec<_> = gpui_kit::base::test_support::snapshots(window)
        .iter()
        .filter_map(|node| {
            let id = node.path().last()?.to_string();
            let value = id.strip_prefix("overview-chart-scale-")?.parse().ok()?;
            Some((value, node.label()?.to_string(), node.bounds()))
        })
        .collect();
    labels.sort_by_key(|(value, ..)| *value);
    labels
}

/// 日期标签：`(日期, 边界)`，自左而右。
fn date_labels(window: &Window) -> Vec<(String, Bounds<Pixels>)> {
    let mut labels: Vec<_> = gpui_kit::base::test_support::snapshots(window)
        .iter()
        .filter_map(|node| {
            let id = node.path().last()?.to_string();
            let date = id.strip_prefix("overview-chart-date-")?.to_string();
            Some((date, node.bounds()))
        })
        .collect();
    labels.sort_by(|a, b| f32::from(a.1.left()).total_cmp(&f32::from(b.1.left())));
    labels
}

fn near(a: Pixels, b: Pixels, tolerance: f32) -> bool {
    f32::from(a - b).abs() <= tolerance
}

#[gpui_kit::test]
fn whole_number_scale_starts_at_zero_and_stays_clear_of_bars_and_dates(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 1600.);
    cx.update_window(handle, |_, window, cx| {
        for (peak, expected) in [
            (1, vec!["0", "1"]),
            (7, vec!["0", "2", "4", "6", "8"]),
            (1_001, vec!["0", "500", "1,000", "1,500"]),
            (24_000, vec!["0", "5K", "10K", "15K", "20K", "25K"]),
            (1_400_000, vec!["0", "500K", "1M", "1.5M"]),
        ] {
            show(
                &view,
                chart_report(&[("claude", &[peak, 0, 0, 0, 0, 0, peak])]),
                window,
                cx,
            );
            let labels = scale(window);
            let texts: Vec<_> = labels.iter().map(|(_, text, _)| text.as_str()).collect();
            assert_eq!(texts, expected, "peak {peak}");

            let plot = window.find("overview-chart-bars").bounds();
            let bars = painted(window, plot, "claude", cx);
            assert_eq!(bars.len(), 2, "peak {peak}");
            for (_, text, label) in &labels {
                assert!(label.right() <= bars[0].left(), "{text} covers a bar");
                assert!(plot.top() <= label.top() && label.bottom() <= plot.bottom());
                for (date, bounds) in date_labels(window) {
                    assert!(!label.intersects(&bounds), "{text} covers {date}");
                }
            }
            assert!(
                labels
                    .windows(2)
                    .all(|pair| pair[1].2.bottom() <= pair[0].2.top()),
                "scale labels overlap: {labels:?}"
            );
            // 柱顶落在刻度读出的数值上。
            let zero = labels[0].2.center().y;
            let (top_value, _, top) = &labels[labels.len() - 1];
            let expected = (zero - top.center().y) * (peak as f32 / *top_value as f32);
            for bar in bars {
                assert!(near(bar.bottom(), zero, 1.), "{bar:?} vs {zero:?}");
                assert!(
                    near(bar.size.height, expected, 1.),
                    "{bar:?} vs {expected:?}"
                );
            }
        }
        // 没有任何记录：只有零刻度和虚线基线，不编造上限。
        show(&view, chart_report(&[("claude", &[0; 7])]), window, cx);
        assert_eq!(scale(window).len(), 1);
        assert_eq!(
            window.find("overview-chart-coverage").label(),
            Some("Records on 0 of 7 days")
        );
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("scale: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn a_thousandfold_gap_keeps_the_small_source_visible_inside_the_same_bar(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 1600.);
    cx.update_window(handle, |_, window, cx| {
        // 第一天：999 + 1 = 1,000，正好顶到刻度上限。第四天：998 + 1 + 1。第七天总共只有 2。
        show(
            &view,
            chart_report(&[
                ("claude", &[999, 0, 0, 1, 0, 0, 1]),
                ("grok", &[1, 0, 0, 998, 0, 0, 1]),
                ("codex", &[0, 0, 0, 1, 0, 0, 0]),
            ]),
            window,
            cx,
        );
        let plot = window.find("overview-chart-bars").bounds();
        let labels = scale(window);
        let zero = labels[0].2.center().y;
        let limit = labels[labels.len() - 1].2.center().y;
        assert_eq!(labels[labels.len() - 1].0, 1_000);
        let claude = painted(window, plot, "claude", cx);
        let grok = painted(window, plot, "grok", cx);
        let codex = painted(window, plot, "codex", cx);

        // 整柱高度由合计决定，不因抬高小分段而超过上限。
        let stacks = [vec![claude[0], grok[0]], vec![claude[1], grok[1], codex[0]]];
        for stack in &stacks {
            assert!(near(stack[0].bottom(), zero, 1.));
            assert!(near(stack[stack.len() - 1].top(), limit, 1.), "{stack:?}");
            assert!(stack[stack.len() - 1].top() >= limit - px(0.5));
            for segment in stack {
                assert!(segment.size.height >= px(1.), "{segment:?} is invisible");
            }
            for pair in stack.windows(2) {
                // 自下而上按固定顺序排列，段间露出阅读面。
                let gap = pair[0].top() - pair[1].bottom();
                assert!(gap > px(0.) && gap <= px(2.), "gap {gap:?} in {stack:?}");
            }
        }
        // 放不下两段的极矮柱仍画出一小条，不会被最小分段撑高。
        let tiny: Vec<_> = [&claude, &grok]
            .into_iter()
            .flatten()
            .filter(|bounds| bounds.center().x > claude[1].right() + px(20.))
            .collect();
        assert_eq!(tiny.len(), 1);
        assert!(tiny[0].size.height <= px(2.), "{tiny:?}");
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("thousandfold: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn bars_are_capped_and_never_overlap_in_any_range(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    for width in [960., 1280., 2048., 2560.] {
        let (handle, view) = stage.open(cx, width, 1600.);
        cx.update_window(handle, |_, window, cx| {
            for days in [7, 30, 90] {
                let at = format!("{days}D at {width}");
                show(
                    &view,
                    chart_report(&[("codex", &vec![5; days])]),
                    window,
                    cx,
                );
                let plot = window.find("overview-chart-bars").bounds();
                let bars = painted(window, plot, "codex", cx);
                assert_eq!(bars.len(), days, "{at}");
                for bar in &bars {
                    assert!(
                        bar.size.width >= px(1.) && bar.size.width <= px(MAX_BAR_WIDTH + 1.),
                        "{at}: {bar:?}"
                    );
                    assert!(
                        plot.left() <= bar.left() && bar.right() <= plot.right(),
                        "{at}"
                    );
                }
                assert!(
                    bars.windows(2).all(|pair| pair[0].right() < pair[1].left()),
                    "{at}: bars touch"
                );
                let all = dates(days as u16);
                let labels = date_labels(window);
                assert!(labels.len() >= 2 && labels.len() <= 7, "{at}: {labels:?}");
                assert!(
                    labels
                        .windows(2)
                        .all(|pair| pair[0].1.right() < pair[1].1.left()),
                    "{at}: dates overlap {labels:?}"
                );
                for (date, bounds) in labels {
                    assert!(plot.left() <= bounds.left() && bounds.right() <= plot.right());
                    // 日期居中写在它那根柱子下面。
                    let index = all.iter().position(|day| *day == date);
                    let bar = index.map(|index| bars[index]).unwrap_or_default();
                    assert!(near(bounds.center().x, bar.center().x, 1.), "{at}: {date}");
                    assert!(bounds.top() >= bar.bottom(), "{at}: {date}");
                }
            }
            window.remove_window();
        })
        .unwrap_or_else(|e| panic!("bar width {width}: {e}"));
    }
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn one_recorded_day_keeps_its_place_in_the_full_range(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    cx.update(|cx| cx.set_global(Language::Chinese));
    let (handle, view) = stage.open(cx, 2048., 1080.);
    cx.update_window(handle, |_, window, cx| {
        show(
            &view,
            chart_report(&[("kimi_code", &[0, 0, 0, 0, 0, 0, 12])]),
            window,
            cx,
        );
        // 开头六天没有记录也照样占位；一天的数据不会铺成色块。
        let labels: Vec<_> = date_labels(window)
            .into_iter()
            .map(|(date, _)| date)
            .collect();
        assert_eq!(labels, dates(7));
        let plot = window.find("overview-chart-bars").bounds();
        let bars = painted(window, plot, "kimi_code", cx);
        assert_eq!(bars.len(), 1);
        assert!(near(bars[0].size.width, px(MAX_BAR_WIDTH), 1.));
        assert!(bars[0].left() > plot.left() + plot.size.width * (6. / 7.));
        assert_eq!(
            window.find("overview-chart-coverage").label(),
            Some("7 天中 1 天有记录")
        );
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("sparse range: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn four_sources_keep_fixed_colors_and_the_rest_add_up_to_other(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 1600.);
    cx.update_window(handle, |_, window, cx| {
        // 九个来源；没有平台色的 zcode 请求最多，也只进“其他”。
        let everything: [(&str, &[i64]); 9] = [
            ("zcode", &[900, 0]),
            ("pi", &[800, 0]),
            ("kimi_code", &[700, 0]),
            ("grok", &[600, 0]),
            ("claude", &[500, 0]),
            ("codex", &[400, 100]),
            ("opencode", &[300, 0]),
            ("antigravity", &[200, 0]),
            ("mystery", &[100, 0]),
        ];
        show(&view, chart_report(&everything), window, cx);
        window.click("overview-exact-toggle", cx);
        window.render_frame(cx);
        // 前四：Pi、Kimi、Grok，以及并列 500 时按固定顺序取先的 Claude。
        assert_eq!(
            legend(window),
            ["Claude Code", "Grok", "Kimi", "Pi", "Other"]
        );
        assert_eq!(
            headers(window),
            [
                "Date",
                "Claude Code",
                "Grok",
                "Kimi",
                "Pi",
                "Other",
                "Chart total"
            ]
        );
        // 图中合计 4,500 + 100 等于九个来源的请求总数 4,600。
        assert_eq!(
            window.find("overview-exact-11-05").value(),
            Some(
                "11-05: Claude Code 500; Grok 600; Kimi 700; Pi 800; Other 1,900; Chart total 4,500"
            )
        );
        assert_eq!(
            window.find("overview-exact-11-06").value(),
            Some("11-06: Claude Code 0; Grok 0; Kimi 0; Pi 0; Other 100; Chart total 100")
        );
        // 自下而上的来源；换报告会移动图表，所以每次重新取边界。
        let order = |window: &Window, ids: &[&str], cx: &App| {
            let plot = window.find("overview-chart-bars").bounds();
            let mut stack: Vec<_> = ids
                .iter()
                .map(|id| (painted(window, plot, id, cx)[0].bottom(), id.to_string()))
                .collect();
            stack.sort_by(|a, b| f32::from(b.0).total_cmp(&f32::from(a.0)));
            stack.into_iter().map(|(_, id)| id).collect::<Vec<_>>()
        };
        let stacked = ["claude", "grok", "kimi_code", "pi", "other"];
        assert_eq!(order(window, &stacked, cx), stacked);

        // 少了几个来源、排名变化后，留下的平台仍是原来的颜色和相对顺序，没有“其他”。
        show(
            &view,
            chart_report(&[
                ("pi", &[3, 0]),
                ("claude", &[2, 0]),
                ("antigravity", &[1, 0]),
                ("grok", &[1, 0]),
            ]),
            window,
            cx,
        );
        assert_eq!(legend(window), ["Claude Code", "Grok", "Antigravity", "Pi"]);
        let plot = window.find("overview-chart-bars").bounds();
        assert!(painted(window, plot, "other", cx).is_empty());
        let stacked = ["claude", "grok", "antigravity", "pi"];
        assert_eq!(order(window, &stacked, cx), stacked);
        // 图例色块与柱子同色。
        for id in stacked {
            let swatch = window
                .find(SharedString::from(format!("overview-chart-legend-{id}")))
                .bounds();
            assert_eq!(painted(window, swatch, id, cx).len(), 1, "{id}");
        }
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("series: {e}"));
    stage.owner.shutdown();
}

/// 图例文字，自左而右。
fn legend(window: &Window) -> Vec<String> {
    labelled(window, "overview-chart-legend-")
}

fn headers(window: &Window) -> Vec<String> {
    labelled(window, "overview-exact-column")
}

fn labelled(window: &Window, prefix: &str) -> Vec<String> {
    let mut nodes: Vec<_> = gpui_kit::base::test_support::snapshots(window)
        .iter()
        .filter(|node| {
            node.path()
                .last()
                .is_some_and(|id| id.to_string().starts_with(prefix))
        })
        .filter_map(|node| Some((node.bounds().left(), node.label()?.to_string())))
        .collect();
    nodes.sort_by(|a, b| f32::from(a.0).total_cmp(&f32::from(b.0)));
    nodes.into_iter().map(|(_, label)| label).collect()
}

/// 只负责给图表和一条平台趋势指定尺寸，之后的布局票也只会做这件事。
struct Sized {
    model: Arc<OverviewReadModel>,
    tooltip: HoverTooltipController,
    plot: gpui_kit::Size<Pixels>,
    trend: gpui_kit::Size<Pixels>,
}

impl Render for Sized {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let row = &self.model.platforms.rows[0];
        let ink = theme::chart_series(&row.source, cx.theme().mode);
        div()
            .size_full()
            .bg(cx.theme().background)
            .child(
                div()
                    .id("plot")
                    .test_support()
                    .w(self.plot.width)
                    .h(self.plot.height)
                    .child(plot(&self.model.chart.plot, &self.tooltip)),
            )
            .child(div().w(self.trend.width).h(self.trend.height).child(trend(
                row,
                self.model.platforms.daily_max,
                ink,
                cx,
            )))
    }
}

#[gpui_kit::test]
fn one_report_redraws_consistently_at_every_size(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.update(theme::init);
    let report = chart_report(&[
        ("claude", &[30, 0, 60, 0, 0, 0, 90]),
        ("grok", &[10, 0, 0, 0, 0, 0, 10]),
    ]);
    let model = Arc::new(OverviewReadModel::build(&report, Language::English, ""));
    let extent = |width, height| gpui_kit::size(px(width), px(height));
    let (handle, view) = cx.update(|cx| {
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(Bounds::new(
                    Point::default(),
                    extent(1600., 1000.),
                ))),
                ..WindowOptions::default()
            },
            cx,
            |_, cx| {
                cx.new(|_| Sized {
                    model: Arc::clone(&model),
                    tooltip: HoverTooltipController::default(),
                    plot: extent(400., 232.),
                    trend: extent(200., 46.),
                })
            },
        )
        .unwrap_or_else(|e| panic!("sized window: {e}"))
    });
    let mut heights = Vec::new();
    for (plot, row) in [
        (extent(300., 232.), extent(120., 40.)),
        (extent(700., 232.), extent(240., 46.)),
        (extent(1100., 560.), extent(320., 140.)),
        (extent(480., 320.), extent(160., 60.)),
    ] {
        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |this, cx| {
                (this.plot, this.trend) = (plot, row);
                cx.notify();
            });
            window.render_frame(cx);
            let area = window.find("plot").bounds();
            assert_eq!(area.size, plot);
            let labels = scale(window);
            let zero = labels[0].2.center().y;
            let (top_value, _, top) = &labels[labels.len() - 1];
            assert_eq!(*top_value, 100);
            let unit = (zero - top.center().y) / 100.;
            let claude = painted(window, area, "claude", cx);
            let grok = painted(window, area, "grok", cx);
            assert_eq!((claude.len(), grok.len()), (3, 2));
            // 30 + 10、60、90 + 10 都按同一刻度读出，柱子随高度伸缩。
            for (bar, total) in [(grok[0], 40.), (claude[1], 60.), (grok[1], 100.)] {
                assert!(near(zero - bar.top(), unit * total, 1.), "{plot:?}: {bar:?}");
            }
            heights.push(claude[1].size.height);
            // 日期在柱子正下方；悬停在画出的色块上，读到同一天、同一来源。
            for (date, bounds) in date_labels(window) {
                if let Some(bar) = claude.iter().find(|bar| near(bar.center().x, bounds.center().x, 1.)) {
                    let hit = PlotLayout::new(Arc::clone(&model.chart.plot), area, window, cx)
                        .hit(bar.center())
                        .map(|(_, text)| text.to_string());
                    assert!(
                        hit.is_some_and(|text| text.starts_with(&format!("{date} · Claude Code: "))),
                        "{plot:?}: {date}"
                    );
                }
            }
            let layout = PlotLayout::new(Arc::clone(&model.chart.plot), area, window, cx);
            let read = |position| layout.hit(position).map(|(_, text)| text.to_string());
            for (position, expected) in [
                (claude[0].center(), Some("10-31 · Claude Code: 30 requests")),
                (grok[1].center(), Some("11-06 · Grok: 10 requests")),
                (claude[1].center(), Some("11-02 · Claude Code: 60 requests")),
                // 柱子上方读整天；刻度栏和日期行不属于任何一天。
                (
                    point(claude[1].center().x, claude[1].top() - px(4.)),
                    Some("11-02 · 60 requests"),
                ),
                (labels[0].2.center(), None),
                (point(claude[1].center().x, area.bottom() - px(1.)), None),
            ] {
                assert_eq!(read(position).as_deref(), expected, "{plot:?}");
            }

            // 平台行的趋势图跟着自己的尺寸走：峰值 90 撑满高度，60 是它的三分之二。
            let line = window.find("overview-platform-claude-trend").bounds();
            let bars = painted(window, line, "claude", cx);
            assert_eq!(bars.len(), 3);
            assert!(near(bars[2].size.height, line.size.height, 1.), "{row:?}");
            assert!(near(bars[1].size.height, line.size.height * (2. / 3.), 1.));
            assert!(near(line.size.width, row.width, 1.));
        })
        .unwrap_or_else(|e| panic!("resize {plot:?}: {e}"));
    }
    assert!(heights[0] == heights[1] && heights[2] > heights[3] && heights[3] > heights[0]);
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap_or_else(|e| panic!("close: {e}"));
}
