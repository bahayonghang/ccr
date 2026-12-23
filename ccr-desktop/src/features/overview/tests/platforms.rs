//! Platform comparison list: selection, shared scale, accessible names and links.
use super::*;
use gpui_kit::{Bounds, Role};

/// 一周的报告；每个来源的总数取自它的每日序列。
fn platform_report(sources: &[(&str, [i64; 7])]) -> WorkbenchReport {
    WorkbenchReport {
        platforms: sources
            .iter()
            .map(|(id, by_day)| source(id, by_day))
            .collect(),
        ..report_fixture(None)
    }
}

/// `(来源, 当日请求)`：全部记录都在最后一天。
fn last_day(sources: &[(&'static str, i64)]) -> WorkbenchReport {
    platform_report(
        &sources
            .iter()
            .map(|(id, requests)| (*id, [0, 0, 0, 0, 0, 0, *requests]))
            .collect::<Vec<_>>(),
    )
}

/// 列表里的平台行，自上而下。
fn listed(window: &Window) -> Vec<String> {
    let mut rows: Vec<_> = [
        "claude",
        "codex",
        "grok",
        "antigravity",
        "opencode",
        "kimi_code",
        "pi",
        "zcode",
        "mystery",
    ]
    .into_iter()
    .filter_map(|id| {
        let row = window.try_find(SharedString::from(format!("overview-platform-{id}")))?;
        Some((row.bounds().top(), id.to_string()))
    })
    .collect();
    rows.sort_by_key(|(top, _)| *top);
    rows.into_iter().map(|(_, id)| id).collect()
}

fn label(window: &Window, id: &str) -> Option<String> {
    window
        .try_find(SharedString::from(id.to_string()))
        .and_then(|node| node.label().map(str::to_string))
}

/// 某平台趋势图里实际画出的柱子：`(中心在图内的横向比例, 高度)`，以及趋势图高度。
fn painted_trend(window: &Window, id: &str, cx: &App) -> (Vec<(f32, f32)>, f32) {
    let scale = window.scale_factor();
    let trend = window
        .find(SharedString::from(format!("overview-platform-{id}-trend")))
        .bounds();
    let ink = gpui_kit::Background::from(theme::chart_series(id, cx.theme().mode));
    let left = f32::from(trend.left()) * scale;
    let width = f32::from(trend.size.width) * scale;
    let mut bars: Vec<_> = window
        .painted_quads()
        .into_iter()
        .filter(|quad| {
            quad.background == ink
                && quad.bounds.left().as_f32() >= left - 0.5
                && quad.bounds.right().as_f32() <= left + width + 0.5
                && quad.bounds.top().as_f32() >= f32::from(trend.top()) * scale - 0.5
                && quad.bounds.bottom().as_f32() <= f32::from(trend.bottom()) * scale + 0.5
        })
        .map(|quad| {
            let center = quad.bounds.left().as_f32() + quad.bounds.size.width.as_f32() / 2.;
            (
                (center - left) / width,
                quad.bounds.size.height.as_f32() / scale,
            )
        })
        .collect();
    bars.sort_by(|a, b| a.0.total_cmp(&b.0));
    (bars, f32::from(trend.size.height))
}

#[gpui_kit::test]
fn trends_share_one_scale_and_keep_small_days_visible(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 1600.);
    cx.update_window(handle, |_, window, cx| {
        // Claude 是 Codex 的 40 倍；Grok 只有一天、一次请求。
        show(
            &view,
            platform_report(&[
                ("claude", [200, 400, 0, 200, 0, 0, 0]),
                ("codex", [0, 0, 10, 0, 0, 10, 0]),
                ("grok", [0, 0, 0, 0, 0, 0, 1]),
            ]),
            window,
            cx,
        );
        let (claude, height) = painted_trend(window, "claude", cx);
        assert_eq!(claude.len(), 3, "{claude:?}");
        assert!(
            height - claude[1].1 <= 2.,
            "the peak day must fill the trend"
        );
        assert!(approx_eq(claude[0].1, claude[1].1 / 2.), "{claude:?}");
        let (codex, _) = painted_trend(window, "codex", cx);
        assert_eq!(codex.len(), 2, "{codex:?}");
        for (_, bar) in &codex {
            // 同一刻度：10 是峰值 400 的 1/40，不会按自己的最大值撑满；非零值至少 1px。
            assert!(
                (1. ..=1.5).contains(bar),
                "codex bars must follow the shared scale: {codex:?}"
            );
        }
        let (grok, _) = painted_trend(window, "grok", cx);
        assert_eq!(grok.len(), 1);
        assert!(approx_eq(grok[0].1, 1.) && grok[0].1 >= 1., "{grok:?}");
        // 只有一天有记录：柱子落在最后一格，不铺满整行。
        assert!((6. / 7. ..=1.).contains(&grok[0].0), "{grok:?}");
        // 横轴对齐：各平台的同一天在同一位置。
        assert!((2. / 7. ..=3. / 7.).contains(&codex[0].0), "{codex:?}");
        assert_eq!(
            label(window, "overview-platforms-scale").as_deref(),
            Some("Shared scale · peak 400 requests in a day")
        );
        // 40:1 时占比仍按全部来源的合计计算；不足 1% 写“<1%”。
        assert_eq!(
            label(window, "overview-platform-claude").as_deref(),
            Some("Claude Code · 800 requests · 97% of requests")
        );
        assert_eq!(
            label(window, "overview-platform-codex").as_deref(),
            Some("Codex · 20 requests · 2% of requests")
        );
        assert_eq!(
            label(window, "overview-platform-grok").as_deref(),
            Some("Grok · 1 requests · <1% of requests")
        );
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("shared scale: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn six_rows_keep_every_workbench_platform_and_merge_the_rest(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 1600.);
    cx.update_window(handle, |_, window, cx| {
        // 9 个来源，Grok 最少：五个工作台平台都留下，其余只剩一个名额给最多的 Kimi。
        show(
            &view,
            last_day(&[
                ("kimi_code", 900),
                ("pi", 800),
                ("zcode", 700),
                ("mystery", 600),
                ("codex", 500),
                ("claude", 400),
                ("antigravity", 300),
                ("opencode", 200),
                ("grok", 100),
            ]),
            window,
            cx,
        );
        assert_eq!(
            listed(window),
            [
                "kimi_code",
                "codex",
                "claude",
                "antigravity",
                "opencode",
                "grok"
            ]
        );
        // 合计行在 6 行之外：800 + 700 + 600 = 2,100，占 4,500 的 47%。
        let rest = window.find("overview-platforms-rest");
        assert_eq!(
            rest.label(),
            Some("3 other sources · 2,100 requests · 47% of requests")
        );
        assert!(rest.bounds().top() >= window.find("overview-platform-grok").bounds().bottom());
        assert!(window.try_find("overview-platforms-none").is_none());

        // 没有工作台平台时，其他来源按请求数排满 6 行。
        show(
            &view,
            last_day(&[
                ("a", 7),
                ("kimi_code", 6),
                ("pi", 5),
                ("zcode", 4),
                ("mystery", 3),
                ("b", 2),
                ("c", 1),
            ]),
            window,
            cx,
        );
        for id in ["overview-platform-a", "overview-platform-b"] {
            assert!(window.try_find(id).is_some(), "{id}");
        }
        assert!(window.try_find("overview-platform-c").is_none());
        assert_eq!(
            label(window, "overview-platforms-rest").as_deref(),
            Some("1 other source · 1 requests · 4% of requests")
        );
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("six rows: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn platforms_without_records_share_one_line_and_never_read_zero(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 1600.);
    cx.update_window(handle, |_, window, cx| {
        // 恰好 6 个来源：没有合计行；只点名没有记录的工作台平台，其他来源不列出。
        show(
            &view,
            last_day(&[
                ("claude", 60),
                ("codex", 50),
                ("kimi_code", 40),
                ("pi", 30),
                ("zcode", 20),
                ("mystery", 10),
            ]),
            window,
            cx,
        );
        assert_eq!(listed(window).len(), 6);
        assert!(window.try_find("overview-platforms-rest").is_none());
        assert_eq!(
            label(window, "overview-platforms-none").as_deref(),
            Some("No records: Grok, Antigravity, OpenCode")
        );

        // 没有任何记录：只有一行说明，没有行、刻度和 0。
        show(&view, platform_report(&[]), window, cx);
        assert!(window.find("overview-platforms").visible());
        assert_eq!(listed(window), Vec::<String>::new());
        assert!(window.try_find("overview-platforms-rest").is_none());
        assert!(window.try_find("overview-platforms-scale").is_none());
        assert_eq!(
            label(window, "overview-platforms-none").as_deref(),
            Some("No records: Claude Code, Codex, Grok, Antigravity, OpenCode")
        );
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("no records: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn a_source_with_tokens_but_no_requests_is_still_a_recorded_row(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 1600.);
    cx.update_window(handle, |_, window, cx| {
        // 只有 Token、没有请求数的来源也有记录：照实写 0，不归进“没有记录”。
        let grok = WorkbenchPlatform {
            tokens: 700,
            ..source("grok", &[0; 7])
        };
        let mut report = platform_report(&[("claude", [0, 0, 0, 0, 0, 0, 9])]);
        report.platforms.push(grok.clone());
        show(&view, report, window, cx);
        assert_eq!(listed(window), ["claude", "grok"]);
        assert_eq!(
            label(window, "overview-platform-grok").as_deref(),
            Some("Grok · 0 requests · 0% of requests")
        );
        assert_eq!(
            label(window, "overview-platforms-none").as_deref(),
            Some("No records: Codex, Antigravity, OpenCode")
        );
        // 图表画的是请求数：没有请求的来源不占系列，图例与精确数值表同样不列它。
        window.click("overview-exact-toggle", cx);
        window.render_frame(cx);
        assert!(window.try_find("overview-chart-legend-grok").is_none());
        assert_eq!(
            window.find("overview-exact-11-06").value(),
            Some("11-06: Claude Code 9; Chart total 9")
        );

        // 全部来源都没有请求数时，占比没有分母，也写 0%；没有峰值就不写刻度。
        let mut report = platform_report(&[]);
        report.platforms.push(grok);
        show(&view, report, window, cx);
        assert_eq!(listed(window), ["grok"]);
        assert_eq!(
            label(window, "overview-platform-grok").as_deref(),
            Some("Grok · 0 requests · 0% of requests")
        );
        assert!(window.try_find("overview-platforms-scale").is_none());
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("tokens only: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn platform_copy_is_chinese_in_the_chinese_interface(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    cx.update(|cx| cx.set_global(Language::Chinese));
    let (handle, view) = stage.open(cx, 1280., 1600.);
    cx.update_window(handle, |_, window, cx| {
        show(
            &view,
            last_day(&[
                ("claude", 1_234),
                ("grok", 1),
                ("a", 9),
                ("b", 8),
                ("c", 7),
                ("d", 6),
                ("e", 5),
                ("f", 4),
            ]),
            window,
            cx,
        );
        for (id, expected) in [
            ("overview-platforms", "平台对比"),
            (
                "overview-platforms-scale",
                "同一刻度 · 单日最高 1,234 次请求",
            ),
            (
                "overview-platform-claude",
                "Claude Code · 1,234 次请求 · 占比 97%",
            ),
            ("overview-platform-grok", "Grok · 1 次请求 · 占比 <1%"),
            (
                "overview-platforms-rest",
                "其余 2 个来源 · 9 次请求 · 占比 <1%",
            ),
            (
                "overview-platforms-none",
                "没有记录：Codex、Antigravity、OpenCode",
            ),
        ] {
            assert_eq!(label(window, id).as_deref(), Some(expected), "{id}");
        }
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("chinese platforms: {e}"));
    stage.owner.shutdown();
}

/// 某区域内实际画出的色块与描边，用来判断悬停前后外观是否变化。
fn paint_in(window: &Window, area: Bounds<Pixels>) -> Vec<String> {
    let area = area.scale(window.scale_factor());
    window
        .painted_quads()
        .into_iter()
        .filter(|quad| quad.bounds.intersects(&area))
        .map(|quad| {
            format!(
                "{:?} {:?} {:?} {:?}",
                quad.bounds, quad.background, quad.border_widths, quad.border_color
            )
        })
        .collect()
}

#[gpui_kit::test]
fn only_workbench_platforms_take_pointer_and_keyboard_input(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 1600.);
    cx.update_window(handle, |_, window, cx| {
        show(
            &view,
            last_day(&[
                ("kimi_code", 90),
                ("codex", 80),
                ("claude", 70),
                ("antigravity", 60),
                ("opencode", 50),
                ("grok", 40),
                ("pi", 30),
                ("zcode", 20),
            ]),
            window,
            cx,
        );
        let destinations = [
            ("overview-platform-codex", Platform::Codex),
            ("overview-platform-claude", Platform::Claude),
            ("overview-platform-antigravity", Platform::Gemini),
            ("overview-platform-opencode", Platform::OpenCode),
            ("overview-platform-grok", Platform::Grok),
        ];
        let pending = |view: &Entity<OverviewView>, cx: &mut App| {
            view.update(cx, |this, _| this.take_pending())
        };
        for (id, platform) in destinations {
            assert_eq!(window.find(id).role(), Some(Role::Button), "{id}");
            window.click(id, cx);
            assert!(
                pending(&view, cx) == Some(OverviewLink::Platform(platform)),
                "click {id}"
            );
        }

        // 键盘：Tab 只停在有工作台的行上，顺序与列表一致；Enter 和 Space 都能进入。
        let plain = [
            "overview-platform-kimi_code",
            "overview-platforms-rest",
            "overview-platforms-none",
        ];
        view.update(cx, |this, cx| this.focus_main(window, cx));
        let mut visited = Vec::new();
        for _ in 0..20 {
            window.render_frame(cx);
            for (id, platform) in destinations {
                if window.find(id).focused() == Some(true) {
                    visited.push(id);
                    window.press(
                        if visited.len() % 2 == 0 {
                            "space"
                        } else {
                            "enter"
                        },
                        cx,
                    );
                    assert!(
                        pending(&view, cx) == Some(OverviewLink::Platform(platform)),
                        "activate {id}"
                    );
                }
            }
            window.press("tab", cx);
        }
        visited.truncate(destinations.len());
        assert_eq!(visited, destinations.map(|(id, _)| id));

        // 其他行没有焦点、点击和悬停反馈；有目的地的行悬停时有反馈。
        for id in plain.into_iter().take(2) {
            let row = window.find(id);
            assert_eq!(row.focused(), None, "{id}");
            assert_ne!(row.role(), Some(Role::Button), "{id}");
            window.click(id, cx);
            assert!(pending(&view, cx).is_none(), "{id}");
        }
        window.blur(cx);
        for (id, reacts) in [
            ("overview-platform-kimi_code", false),
            ("overview-platforms-rest", false),
            ("overview-platform-codex", true),
        ] {
            window.hover("overview-heading", cx);
            window.render_frame(cx);
            let bounds = window.find(id).bounds();
            let idle = paint_in(window, bounds);
            window.hover(id, cx);
            window.render_frame(cx);
            assert_eq!(paint_in(window, bounds) != idle, reacts, "hover {id}");
        }
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("platform links: {e}"));
    stage.owner.shutdown();
}

/// 名称会按单元格裁剪，行高必须放得下字体的上伸与下伸，否则 g、p 的下半截会被切掉。
#[gpui_kit::test]
fn platform_names_keep_their_descenders(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 1600.);
    cx.update_window(handle, |_, window, cx| {
        show(
            &view,
            last_day(&[
                ("antigravity", 90),
                ("opencode", 80),
                ("claude", 70),
                ("codex", 60),
                ("grok", 50),
                ("kimi_code", 40),
                ("pi", 30),
            ]),
            window,
            cx,
        );
        // 列表继承窗口字号，字号与字体都取自窗口。
        let style = window.text_style();
        let size = style.font_size.to_pixels(window.rem_size());
        let system = window.text_system();
        let font = system.resolve_font(&style.font());
        let glyphs = system.ascent(font, size) + system.descent(font, size).abs();
        assert!(
            glyphs > size,
            "the font needs more than its size: {glyphs:?}"
        );
        // 按钮行、只读行与合计行。
        for (row, name) in [
            (
                "overview-platform-antigravity",
                "overview-platform-antigravity-name",
            ),
            (
                "overview-platform-opencode",
                "overview-platform-opencode-name",
            ),
            (
                "overview-platform-kimi_code",
                "overview-platform-kimi_code-name",
            ),
            ("overview-platforms-rest", "overview-platforms-rest-name"),
        ] {
            let (row, bounds) = (window.find(row).bounds(), window.find(name).bounds());
            assert!(
                bounds.size.height >= glyphs,
                "{name}: {:?} clips glyphs of {glyphs:?}",
                bounds.size.height
            );
            assert!(
                bounds.top() >= row.top() && bounds.bottom() <= row.bottom(),
                "{name} stays inside its row"
            );
        }
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("platform names: {e}"));
    stage.owner.shutdown();
}
