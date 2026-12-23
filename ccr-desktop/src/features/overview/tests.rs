//! Rendered Overview contracts in Kit's headless harness; native pixels stay out of scope.
use super::model::{
    ExactRow, ExactRowModel, HeatCellModel, HeatModel, KpiDirection, KpiNoteModel, LeadersModel,
    OverviewReadModel, activity_scope, build_exact_rows, exact_rows, format_average, heat_bucket,
    heat_thresholds, latest_record, path_leaf, peak, trimmed_start,
};
use super::*;
use crate::locales::Language;
use crate::runtime::{
    ConfigSource, Services,
    insights::{InsightsPaths, SessionScope, SyncFreshness, WorkbenchDay, WorkbenchPlatform},
};
use ccr_app::{
    runtime::RuntimeOwner,
    usage::{
        home::{HomeInsightsSnapshot, InsightsAgentTally, InsightsTotals, InsightsWindow},
        read::{PreviousPeriod, UsageComparison},
    },
};
use ccr_usage::{InsightsDay, InsightsTally, RecordedCost, UsagePeriodSummary};
use chrono::NaiveDate;
use gpui_kit::{
    AnyWindowHandle, AppContext, Entity, SharedString, TestAppContext, WindowOptions,
    test::{TestAppContextExt, TestWindowExt},
};
use std::{sync::Arc, time::Duration};

/// Runtime and fixture roots for tests that render a seeded report.
struct Stage {
    owner: RuntimeOwner,
    root: tempfile::TempDir,
}

impl Stage {
    fn boot(cx: &mut TestAppContext) -> Self {
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        Self {
            owner: RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}")),
            root: tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}")),
        }
    }

    fn open(
        &self,
        cx: &mut TestAppContext,
        width: f32,
        height: f32,
    ) -> (AnyWindowHandle, Entity<OverviewView>) {
        let root = self.root.path();
        let services = Services::new(
            self.owner.handle(),
            ConfigSource::Fixture {
                profiles: root.join("profiles.toml"),
                registry: root.join("config.toml"),
                delay: Duration::ZERO,
            },
        )
        .with_insights_paths(InsightsPaths {
            usage_root: root.join("missing-usage"),
            archive_db: root.join("missing-archive"),
            provider_home: root.join("home"),
        });
        cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds::new(
                        gpui_kit::point(px(0.), px(0.)),
                        gpui_kit::size(px(width), px(height)),
                    ))),
                    ..WindowOptions::default()
                },
                cx,
                |_, cx| cx.new(|cx| OverviewView::new(services, cx)),
            )
            .unwrap_or_else(|e| panic!("overview window: {e}"))
        })
    }
}

fn show(
    view: &Entity<OverviewView>,
    report: WorkbenchReport,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) {
    view.update(cx, |this, cx| {
        this.show_report(Arc::new(report));
        cx.notify();
    });
    window.render_frame(cx);
}

/// Report date 2026-11-06 (a Friday), so the grid starts on Monday 2025-11-03.
fn activity_fixture() -> HomeInsightsSnapshot {
    let day = |date: &str, requests| InsightsDay {
        date: date.into(),
        requests,
    };
    let tally = |label: &str, requests| InsightsTally {
        key: label.into(),
        label: label.into(),
        requests,
        tokens: 1,
    };
    let mut hourly = vec![0; 24];
    hourly[9] = 10;
    hourly[14] = 40;
    HomeInsightsSnapshot {
        as_of: "2026-11-06".into(),
        first_date: Some("2024-01-01".into()),
        totals: InsightsTotals {
            requests: 1041,
            tokens: 900,
            sessions: 5,
            agents: 2,
            projects: 2,
            project_attribution_complete: true,
            active_days: 6,
        },
        sessions_indexed: true,
        last_7_days: InsightsWindow {
            requests: 120,
            sessions: 4,
            active_days: 3,
        },
        previous_7_days: InsightsWindow {
            requests: 100,
            sessions: 4,
            active_days: 0,
        },
        daily: vec![
            day("2025-11-03", 1),
            day("2026-11-03", 5),
            day("2026-11-04", 20),
            day("2026-11-05", 7),
            day("2026-11-06", 9),
        ],
        current_streak: 4,
        // 全历史读数比 53 周窗口更大：摘要不能读这两个字段。
        longest_streak: 30,
        busiest_day: Some(day("2024-01-01", 999)),
        hourly,
        weekday: vec![1, 30, 2, 3, 4, 0, 0],
        monthly: vec![0; 12],
        trend_start: "2025-11-03".into(),
        trend: Vec::new(),
        agents: vec![
            InsightsAgentTally {
                source: "kimi_code".into(),
                requests: 9,
                tokens: 1,
                sessions: 1,
                unmapped: false,
            },
            InsightsAgentTally {
                source: "archive-only".into(),
                requests: 0,
                tokens: 0,
                sessions: 3,
                unmapped: true,
            },
        ],
        projects: vec![
            tally(r"D:\Documents\thesis", 12),
            tally("/home/me/site/", 3),
        ],
        models: (0..10)
            .map(|index| tally(&format!("model-{index}"), 100 - index))
            .collect(),
        generated_at: "2026-11-06T00:00:00+00:00".into(),
    }
}

/// 紧邻 2026-10-31 – 2026-11-06 的上一周期。
fn previous_period(summary: Result<Option<UsagePeriodSummary>, String>) -> UsageComparison {
    let date = |day| NaiveDate::from_ymd_opt(2026, 10, day).unwrap_or_else(|| panic!("date"));
    UsageComparison {
        includes_today: true,
        previous: PreviousPeriod::Bounded {
            since: date(24),
            until: date(30),
            summary,
        },
    }
}

fn previous_summary() -> UsagePeriodSummary {
    UsagePeriodSummary {
        recorded_cost: RecordedCost::Known(1.2),
        tokens: 1200,
        requests: 100,
        active_days: 5,
    }
}

fn report_fixture(activity: Option<HomeInsightsSnapshot>) -> WorkbenchReport {
    WorkbenchReport {
        as_of: "2026-11-06".into(),
        window_days: 7,
        requests: 120,
        tokens: 900,
        recorded_cost: RecordedCost::Known(1.5),
        comparison: previous_period(Ok(Some(previous_summary()))),
        sessions_indexed: true,
        session_count: Some(4),
        session_scope: SessionScope::Window,
        other_requests: 0,
        platforms: vec![WorkbenchPlatform {
            id: "codex".into(),
            requests: 9,
            tokens: 1,
            requests_by_day: vec![0, 0, 0, 5, 2, 2, 0],
        }],
        days: [
            "10-31", "11-01", "11-02", "11-03", "11-04", "11-05", "11-06",
        ]
        .into_iter()
        .zip([0, 0, 0, 5, 2, 2, 0])
        .map(|(label, codex)| WorkbenchDay {
            label: label.into(),
            claude: 0,
            codex,
            antigravity: 0,
            opencode: 0,
        })
        .collect(),
        last_sync_at: Some("2026-11-06T02:04:00Z".into()),
        freshness: SyncFreshness {
            local: Some("11-06 02:04".into()),
            stale: false,
        },
        activity,
    }
}

fn days(values: &[i64]) -> Vec<WorkbenchDay> {
    values
        .iter()
        .enumerate()
        .map(|(index, value)| WorkbenchDay {
            label: format!("d{index}"),
            claude: *value,
            codex: 0,
            antigravity: 0,
            opencode: 0,
        })
        .collect()
}

#[test]
fn latest_record_names_the_last_active_day_only_before_trailing_gaps() {
    assert_eq!(latest_record(&days(&[0, 2, 5, 0, 0])), Some("d2"));
    assert_eq!(latest_record(&days(&[0, 2, 5])), None, "no trailing gap");
    assert_eq!(latest_record(&days(&[0, 0, 0])), None, "no records at all");
    assert_eq!(latest_record(&[]), None);
    // 热力图起点在一年前：口径保留年份。
    assert_eq!(
        activity_scope("2025-11-03", Language::English).as_ref(),
        "Last 53 weeks · since 2025-11-03"
    );
    assert_eq!(
        activity_scope("2025-11-03", Language::Chinese).as_ref(),
        "最近 53 周 · 自 2025-11-03 起"
    );
}

#[test]
fn exact_rows_are_newest_first_and_fold_every_quiet_run() {
    use ExactRow::{Day, Quiet};
    assert_eq!(exact_rows(&[]), Vec::new());
    let sample = days(&[0, 0, 2, 0, 0, 0, 5, 0]);
    assert_eq!(
        exact_rows(&sample),
        vec![
            Quiet { first: 7, last: 7 },
            Day(6),
            Quiet { first: 3, last: 5 },
            Day(2),
            Quiet { first: 0, last: 1 },
        ]
    );
    let built = build_exact_rows(&sample, Language::English);
    assert_eq!(built.len(), 5);
    assert_eq!(
        built[0],
        ExactRowModel::Quiet {
            id: "overview-exact-quiet-d7".into(),
            description: "d7 · no records".into(),
        }
    );
    assert_eq!(
        built[1],
        ExactRowModel::Day {
            id: "overview-exact-d6".into(),
            description: "d6: Claude Code 5; Codex 0; Antigravity 0; OpenCode 0; Chart total 5"
                .into(),
            cells: [
                "d6".into(),
                "5".into(),
                "0".into(),
                "0".into(),
                "0".into(),
                "5".into()
            ],
        }
    );
    assert_eq!(
        built[2],
        ExactRowModel::Quiet {
            id: "overview-exact-quiet-d3".into(),
            description: "d3 – d5 · no records (3 days)".into(),
        }
    );
    assert_eq!(exact_rows(&days(&[1, 2])), vec![Day(1), Day(0)]);
    assert_eq!(
        exact_rows(&days(&[0, 0, 0])),
        vec![Quiet { first: 0, last: 2 }]
    );
}

#[test]
fn chart_trims_to_one_day_before_the_first_record() {
    assert_eq!(trimmed_start(&days(&[0, 0, 0, 4, 0])), 2);
    assert_eq!(trimmed_start(&days(&[0, 4])), 0);
    assert_eq!(trimmed_start(&days(&[4, 0])), 0);
    // 没有任何记录时保留完整窗口（全部虚线基线），不假装有起点。
    assert_eq!(trimmed_start(&days(&[0, 0])), 0);
    assert_eq!(format_average(1500.), "1.5K");
    assert_eq!(format_average(143.4), "143");
    assert_eq!(format_average(0.25), "0.2");
}

#[test]
fn geometry_follows_the_viewport_and_the_shell_chrome() {
    let at = |width, height| Geometry::new(gpui_kit::size(px(width), px(height)));
    // 1280×800：内容宽 1015 = 1280 − 216 侧栏 − 1 起始侧细线 − 48 内边距；
    // 1015 × 0.24 = 243.6 收到下限 280，主列 1015 − 280 − 16 = 719。
    let default = at(1280., 800.);
    assert_eq!((default.rail_w, default.main_w), (280., 719.));
    // 面板内宽 719 − 34 = 685，(685 − 28 − 104) / 53 = 10.4 → 10。
    assert_eq!(default.heat_cell(), 10.);
    assert!(!default.summary_beside() && !default.heat_scrolls());
    // 2000×1080：内容宽 1735，比例算出 416，收到上限 360；格子收到上限 14，摘要放到右侧。
    let wide = at(2000., 1080.);
    assert_eq!((wide.rail_w, wide.main_w), (360., 1359.));
    assert_eq!(wide.heat_cell(), 14.);
    assert!(wide.summary_beside() && !wide.heat_scrolls());
    // 比例落在上下限之间时取 8 的倍数：内容宽 1375 × 0.24 = 330 → 328。
    assert_eq!(at(1640., 1000.).rail_w, 328.);
    // 1040 宽：内容宽 775，主列 479 放不下最小格，网格在面板内横滚。
    let tight = at(1040., 800.);
    assert_eq!((tight.rail_w, tight.main_w), (280., 479.));
    assert_eq!(tight.heat_cell(), theme::HEATMAP_CELL_MIN);
    assert!(tight.heat_scrolls());
    // 960×640：单列，内边距 16，主列就是内容宽。
    let narrow = at(960., 640.);
    assert!(narrow.stacked);
    assert_eq!((narrow.padding, narrow.main_w), (16., 743.));
    assert_eq!(narrow.heat_cell(), 10.);
    assert!(!narrow.summary_beside() && !narrow.heat_scrolls());
}

#[test]
fn heat_levels_split_active_days_by_quartile() {
    let thresholds = heat_thresholds(vec![5, 1, 4, 2, 3]);
    assert_eq!(thresholds, [2., 3., 4.]);
    assert_eq!(
        [0, 1, 2, 3, 4, 5].map(|value| heat_bucket(value, thresholds)),
        [0, 1, 1, 2, 3, 4]
    );
    // 线性插值；只有一天时所有阈值相同，落在最低一档而不是最高。
    assert_eq!(heat_thresholds(vec![1, 2, 3, 4]), [1.75, 2.5, 3.25]);
    assert_eq!(heat_bucket(7, heat_thresholds(vec![7])), 1);
    assert_eq!(heat_thresholds(Vec::new()), [0.; 3]);
}

#[test]
fn activity_summary_reads_only_the_53_week_window() {
    let heat = HeatModel::build(&activity_fixture(), Language::English)
        .unwrap_or_else(|| panic!("fixture heat model"));
    assert_eq!(heat.active_days, 5);
    assert_eq!(heat.longest_streak, 4);
    assert_eq!(
        heat.busiest,
        Some((
            NaiveDate::from_ymd_opt(2026, 11, 4).unwrap_or_else(|| panic!("fixture date")),
            20
        ))
    );
    assert_eq!(heat.thresholds, [5., 7., 9.]);
    assert_eq!(heat.cells.len(), 53 * 7);
    assert_eq!(heat.empty_cells.len(), 53 * 7 - 5 - 2);
    assert!(heat.empty_cells.contains(&(0, 1)));
    assert!(heat.empty_cells.contains(&(52, 0)));
    assert!(!heat.empty_cells.contains(&(0, 0)));
    assert!(!heat.empty_cells.contains(&(52, 4)));
    assert!(!heat.empty_cells.contains(&(52, 5)));
    assert!(!heat.empty_cells.contains(&(52, 6)));
    let active_cells: Vec<_> = heat
        .cells
        .iter()
        .filter_map(|cell| match cell {
            HeatCellModel::Active { level, detail } => Some((*level, detail.as_ref())),
            _ => None,
        })
        .collect();
    assert_eq!(active_cells.len(), 5);
    assert!(active_cells.contains(&(3, "2026-11-06 · 9 requests")));
    assert!(active_cells.contains(&(4, "2026-11-04 · 20 requests")));
    let mut unreadable = activity_fixture();
    unreadable.trend_start = "not a date".into();
    assert!(HeatModel::build(&unreadable, Language::English).is_none());
}

#[test]
fn leaders_rank_real_requests_and_shorten_project_paths() {
    let activity = activity_fixture();
    let leaders = LeadersModel::build(&activity, Language::English);
    assert_eq!(leaders.models.rows.len(), 8);
    assert_eq!(leaders.models.rows[0].label.as_ref(), "model-0");
    assert_eq!(leaders.projects.rows[0].label.as_ref(), "thesis");
    assert_eq!(
        leaders.projects.rows[0].full.as_ref(),
        r"D:\Documents\thesis"
    );
    assert_eq!(leaders.projects.rows[1].label.as_ref(), "site");
    // 只有会话、没有请求的来源不进请求排行；已知来源用平台显示名。
    assert_eq!(leaders.agents.rows.len(), 1);
    assert_eq!(leaders.agents.rows[0].label.as_ref(), "Kimi");
    assert_eq!(path_leaf("plain"), "plain");
    assert_eq!(path_leaf("/"), "/");
    assert_eq!(peak(&[0, 3, 3, 1]), Some((1, 3)));
    assert_eq!(peak(&[0, 0]), None);
}

#[test]
fn read_model_builds_complete_english_and_chinese_projections() {
    let report = WorkbenchReport {
        freshness: SyncFreshness {
            local: Some("11-05 14:34".into()),
            stale: true,
        },
        ..report_fixture(Some(activity_fixture()))
    };
    let en = OverviewReadModel::build(&report, Language::English, "");
    let zh = OverviewReadModel::build(&report, Language::Chinese, "");

    assert_eq!(
        en.header.window_status.as_ref(),
        "Local usage · 7 days ending 2026-11-06"
    );
    assert_eq!(
        zh.header.window_status.as_ref(),
        "本机用量 · 截至 2026-11-06 的 7 日"
    );
    assert!(en.header.sync_description.contains("Last successful sync"));
    assert!(zh.header.sync_description.contains("上次成功同步"));
    assert!(!zh.header.sync_description.contains("Last successful sync"));

    // 对比行的可见部分：周期、方向符号与百分比；持平没有方向。
    let change = |note: &KpiNoteModel| {
        let change = note.change.as_ref().unwrap_or_else(|| panic!("change"));
        (
            note.text.to_string(),
            change.direction,
            change.amount.to_string(),
        )
    };
    assert_eq!(
        change(&en.kpis.requests.note),
        (
            "vs previous 7 days".into(),
            Some(KpiDirection::Up),
            "20%".into()
        )
    );
    assert_eq!(
        change(&zh.kpis.tokens.note),
        ("较前 7 天".into(), Some(KpiDirection::Down), "25%".into())
    );
    let mut level = report.clone();
    level.requests = 100;
    let level = OverviewReadModel::build(&level, Language::Chinese, "");
    assert_eq!(
        change(&level.kpis.requests.note),
        ("较前 7 天".into(), None, "持平 0%".into())
    );
    assert!(zh.kpis.sessions.note.change.is_none());

    let en_heat = en.heat.as_ref().unwrap_or_else(|| panic!("en heat"));
    let zh_heat = zh.heat.as_ref().unwrap_or_else(|| panic!("zh heat"));
    assert!(en_heat.summary_sentence.starts_with("Last 53 weeks: "));
    assert!(zh_heat.summary_sentence.starts_with("最近 53 周："));
    assert!(!zh_heat.summary_sentence.contains("requests"));
    assert!(!zh_heat.summary_sentence.contains("days"));
}

#[gpui_kit::test]
fn heatmap_cell_size_and_summary_side_follow_the_viewport(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    for (width, height, cell, beside) in [(1280., 800., 10., false), (2000., 1080., 14., true)] {
        let (handle, view) = stage.open(cx, width, height);
        cx.update_window(handle, |_, window, cx| {
            show(&view, report_fixture(Some(activity_fixture())), window, cx);
            assert_eq!(Geometry::new(window.viewport_size()).heat_cell(), cell);
            let step = cell + theme::HEATMAP_GAP;
            let expected_w = 53. * cell + 52. * theme::HEATMAP_GAP;
            let expected_h = 7. * cell + 6. * theme::HEATMAP_GAP;
            let map = window.find("overview-heatmap").bounds();
            let grid = window.find("overview-heat-grid").bounds();
            assert_eq!(grid.size.width, px(expected_w));
            assert_eq!(grid.size.height, px(expected_h));
            assert_eq!(grid.top(), map.top());
            assert_eq!(grid.left(), map.left() + px(theme::HEATMAP_LABEL_WIDTH));
            // 纯单画布渲染：不生成逐格无障碍/布局节点，由容器摘要与画布 O(1) 悬停命中承载。
            assert_eq!(heat_cell_ids(window), 0);
            let heat_model = view
                .read(cx)
                .read_model
                .as_ref()
                .and_then(|cached| cached.model.heat.as_ref())
                .unwrap_or_else(|| panic!("heat model"));
            // 周一在上：同一周的周二 (52, 1) 与周五 (52, 4) 同列间隔 3 格，首周周一在 (0, 0)。
            let friday_hit = activity::hit_heat_cell(
                &heat_model.cells,
                cell,
                grid,
                point(
                    grid.left() + px(52. * step + cell * 0.5),
                    grid.top() + px(4. * step + cell * 0.5),
                ),
            );
            assert_eq!(
                friday_hit.as_ref().map(|(_, text)| text.as_ref()),
                Some("2026-11-06 · 9 requests")
            );
            let tuesday_hit = activity::hit_heat_cell(
                &heat_model.cells,
                cell,
                grid,
                point(
                    grid.left() + px(52. * step + cell * 0.5),
                    grid.top() + px(1. * step + cell * 0.5),
                ),
            );
            assert_eq!(
                tuesday_hit.as_ref().map(|(_, text)| text.as_ref()),
                Some("2026-11-03 · 5 requests")
            );
            let first_hit = activity::hit_heat_cell(
                &heat_model.cells,
                cell,
                grid,
                point(grid.left() + px(cell * 0.5), grid.top() + px(cell * 0.5)),
            );
            assert_eq!(
                first_hit.as_ref().map(|(_, text)| text.as_ref()),
                Some("2025-11-03 · 1 requests")
            );
            let summary = window.find("overview-activity-summary").bounds();
            if beside {
                assert!(summary.left() >= map.right(), "{summary:?} vs {map:?}");
                assert_eq!(summary.top(), map.top());
            } else {
                assert!(summary.top() >= map.bottom(), "{summary:?} vs {map:?}");
            }
            let legend = window.find("overview-heat-legend").bounds();
            // 图例紧贴网格下方并与网格右缘对齐；堆叠时摘要排在图例之后。
            assert!(map.bottom() <= legend.top(), "{map:?} vs {legend:?}");
            assert_eq!(legend.right(), map.right());
            if !beside {
                assert!(
                    summary.top() >= legend.bottom(),
                    "{summary:?} vs {legend:?}"
                );
            }
            // 摘要与无障碍句都是 53 周口径，不读全历史的 30 天和 999 次。
            assert_eq!(
                window.find("overview-activity-longest-streak").value(),
                Some("Longest streak: 4 days")
            );
            assert_eq!(
                window.find("overview-activity-busiest").value(),
                Some("Busiest day: 2026-11-04 · 20 requests")
            );
            assert_eq!(
                window.find("overview-heatmap").label(),
                Some(
                    "Last 53 weeks: Active days 5; Current streak 4 days; \
                     Longest streak 4 days; Busiest day 2026-11-04 · 20 requests"
                )
            );
            window.remove_window();
        })
        .unwrap_or_else(|e| panic!("heatmap {width}: {e}"));
    }
    stage.owner.shutdown();
}

fn heat_cell_ids(window: &Window) -> usize {
    gpui_kit::base::test_support::snapshots(window)
        .iter()
        .filter(|node| {
            node.path()
                .last()
                .is_some_and(|id| id.to_string().starts_with("overview-heat-20"))
        })
        .count()
}

fn heat_cell_hit_detail(
    view: &Entity<OverviewView>,
    window: &Window,
    cx: &gpui_kit::App,
    week: usize,
    day: usize,
) -> Option<String> {
    let cell = Geometry::new(window.viewport_size()).heat_cell();
    let step = cell + theme::HEATMAP_GAP;
    let grid = window.find("overview-heat-grid").bounds();
    let heat = view
        .read(cx)
        .read_model
        .as_ref()
        .and_then(|cached| cached.model.heat.as_ref())?;
    let center = point(
        grid.left() + px(week as f32 * step + cell * 0.5),
        grid.top() + px(day as f32 * step + cell * 0.5),
    );
    activity::hit_heat_cell(&heat.cells, cell, grid, center).map(|(_, text)| text.to_string())
}

#[gpui_kit::test]
fn columns_end_together_and_the_chart_keeps_no_dead_zone(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    for (width, height, rail_width) in [(1280., 800., 280.), (2000., 1080., 360.)] {
        let (handle, view) = stage.open(cx, width, height);
        cx.update_window(handle, |_, window, cx| {
            show(&view, report_fixture(Some(activity_fixture())), window, cx);
            let main = window.find("overview-main").bounds();
            let rail = window.find("overview-rail").bounds();
            assert_eq!(rail.size.width, px(rail_width));
            assert_eq!(main.top(), rail.top());
            assert_eq!(main.bottom(), rail.bottom());
            // 多余高度只进每列最后一个面板；图表面板不伸展。
            let usage = window.find("overview-usage").bounds();
            let axis = window.find("overview-chart-axis").bounds();
            assert!(
                usage.bottom() - axis.bottom() <= px(24.),
                "{usage:?} vs {axis:?}"
            );
            let activity = window.find("overview-activity").bounds();
            assert_eq!(activity.bottom(), main.bottom());
            assert_eq!(
                window.find("overview-data-source").bounds().bottom(),
                rail.bottom()
            );
            // 吸收的余量均分在内容上下：内容块在活动面板主体内垂直居中，不沉底也不贴顶。
            let body = window.find("overview-activity-body").bounds();
            let block = window.find("overview-activity-block").bounds();
            let (above, below) = (block.top() - body.top(), body.bottom() - block.bottom());
            assert!(
                above <= below + px(1.) && below <= above + px(1.),
                "{block:?} in {body:?}"
            );
            assert_eq!(
                activity.bottom() - body.bottom(),
                px(theme::SECTION_GAP + 1.)
            );
            // 右栏剩余两个面板以固定间距依次排列，洞察行在两列之下且 1:1 等高。
            assert_eq!(
                window.find("overview-data-source").bounds().top()
                    - window.find("overview-actions").bounds().bottom(),
                px(16.)
            );
            assert!(window.try_find("overview-week").is_none());
            let distribution = window.find("overview-distribution").bounds();
            let leaders = window.find("overview-leaders").bounds();
            assert!(distribution.top() >= main.bottom());
            assert_eq!(distribution.top(), leaders.top());
            assert_eq!(distribution.bottom(), leaders.bottom());
            assert_eq!(distribution.size.width, leaders.size.width);
            window.remove_window();
        })
        .unwrap_or_else(|e| panic!("columns {width}: {e}"));
    }
    stage.owner.shutdown();
}

/// 面板 id → 面板内实色区 id。右栏面板只有文字与操作行，没有实色区。
const CARD_PANELS: [(&str, &[&str]); 8] = [
    ("overview-kpis", &[]),
    ("overview-platform-band", &["overview-sparkline-claude"]),
    (
        "overview-usage",
        &["overview-chart-plot", "overview-exact-surface"],
    ),
    ("overview-activity", &["overview-heat-plot"]),
    ("overview-actions", &[]),
    ("overview-data-source", &[]),
    ("overview-distribution", &["overview-dist-plot"]),
    ("overview-leaders", &["overview-leaders-surface"]),
];

/// 与 `bounds` 完全重合的色块圆角（逻辑像素）。
fn painted_radius(window: &Window, bounds: gpui_kit::Bounds<Pixels>) -> Option<f32> {
    let scale = window.scale_factor();
    let bounds = bounds.scale(scale);
    window
        .painted_quads()
        .into_iter()
        .filter(|quad| quad.bounds == bounds)
        .map(|quad| quad.corner_radii.top_left.as_f32() / scale)
        .reduce(f32::max)
}

/// #409：概览面板是设置页的同一种卡片，且卡片是最后一层半透明面；绘图区、表格和列表是实色。
#[gpui_kit::test]
fn panels_are_translucent_cards_with_opaque_reading_areas(cx: &mut TestAppContext) {
    use crate::shell::material_tests::{fills_at, install};
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 2400.);
    cx.update_window(handle, |_, window, cx| {
        for (preference, high_contrast) in [
            (theme::Preference::Light, false),
            (theme::Preference::Dark, false),
            (theme::Preference::Light, true),
            (theme::Preference::Dark, true),
            (theme::Preference::Black, false),
        ] {
            let plan = install(preference, high_contrast, window, cx);
            let solid = high_contrast || preference == theme::Preference::Black;
            assert_eq!(plan.uses_translucent_tokens(), !solid, "{preference:?}");
            show(
                &view,
                multi_platform_report(Some(activity_fixture())),
                window,
                cx,
            );
            view.update(cx, |this, cx| {
                this.show_exact = true;
                cx.notify();
            });
            window.render_frame(cx);
            let layers = theme::layers(cx);
            let (card, reading) = (layers.card_bg.color(), layers.sheet_solid.color());
            for (id, areas) in CARD_PANELS {
                let label = format!("{preference:?} high_contrast={high_contrast} {id}");
                let panel = window.find(id).bounds();
                assert_eq!(painted_radius(window, panel), Some(8.), "{label}: radius");
                // 左侧内边距里的空白点：最上面一层就是卡片，卡片之上没有别的面。
                let fills = fills_at(window, point(panel.left() + px(4.), panel.center().y));
                assert_eq!(fills.last(), Some(&card), "{label}: card fill {fills:?}");
                assert_eq!(
                    fills.iter().filter(|fill| fill.a < 1.).count(),
                    usize::from(!solid),
                    "{label}: the card is the only translucent layer it adds {fills:?}"
                );
                for area in areas {
                    let label = format!("{label} {area}");
                    let bounds = window.find(*area).bounds();
                    assert!(
                        bounds.left() >= panel.left() + px(8.)
                            && bounds.right() <= panel.right() - px(8.)
                            && bounds.top() >= panel.top() + px(8.)
                            && bounds.bottom() <= panel.bottom() - px(8.),
                        "{label}: {bounds:?} stays inside the card corners"
                    );
                    assert_eq!(painted_radius(window, bounds), Some(4.), "{label}: radius");
                    let fills = fills_at(window, point(bounds.left() + px(2.), bounds.center().y));
                    assert_eq!(fills.last(), Some(&reading), "{label}: {fills:?}");
                    assert_eq!(reading.a, 1., "{label}: opaque");
                }
            }
            // 实色区里的柱子、热力格与行都避开 4px 圆角。
            for (inner, area) in [
                ("overview-chart-bars", "overview-chart-plot"),
                ("overview-exact-table", "overview-exact-surface"),
                ("overview-heatmap", "overview-heat-plot"),
                ("overview-dist-bars", "overview-dist-plot"),
                ("overview-leaders-list", "overview-leaders-surface"),
            ] {
                let (inner_bounds, area_bounds) =
                    (window.find(inner).bounds(), window.find(area).bounds());
                assert!(
                    inner_bounds.left() - area_bounds.left() >= px(4.)
                        && area_bounds.right() - inner_bounds.right() >= px(4.)
                        && inner_bounds.top() - area_bounds.top() >= px(4.)
                        && area_bounds.bottom() - inner_bounds.bottom() >= px(4.),
                    "{inner} {inner_bounds:?} in {area_bounds:?}"
                );
            }
            // 平台顶部身份色条不伸进卡片 8px 圆角。
            let scale = window.scale_factor();
            let band = window.find("overview-platform-band").bounds();
            let ink = gpui_kit::Background::from(theme::platform_color("claude", cx.theme().mode));
            let strip = window
                .painted_quads()
                .into_iter()
                .find(|quad| {
                    quad.background == ink && quad.bounds.size.height.as_f32() == 2. * scale
                })
                .unwrap_or_else(|| panic!("missing platform strip"));
            assert!(strip.bounds.left().as_f32() / scale >= f32::from(band.left()) + 8.);
        }
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("card material: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn activity_survives_an_unavailable_archive_and_sessions_are_named(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 800.);
    cx.update_window(handle, |_, window, cx| {
        let degraded = |scope| {
            let mut activity = activity_fixture();
            activity.sessions_indexed = false;
            activity.last_7_days.sessions = 0;
            activity.previous_7_days.sessions = 0;
            WorkbenchReport {
                sessions_indexed: false,
                session_count: None,
                session_scope: scope,
                ..report_fixture(Some(activity))
            }
        };
        show(&view, degraded(SessionScope::Unavailable), window, cx);
        assert!(window.find("overview-activity").visible());
        assert!(window.try_find("overview-heat-grid").is_some());
        assert!(window.try_find("overview-insights-row").is_some());
        assert_eq!(
            window.find("overview-total-sessions").value(),
            Some("Sessions: Session count unavailable")
        );
        assert_eq!(
            window.find("overview-total-sessions-note").label(),
            Some("Sessions · Session count unavailable")
        );
        // 归档读不出只影响会话，用量指标的对比照常。
        assert_eq!(
            window.find("overview-total-requests-note").label(),
            Some("Requests · vs previous 7 days · Up +20% · Previous value 100")
        );
        show(&view, degraded(SessionScope::Unindexed), window, cx);
        assert_eq!(
            window.find("overview-total-sessions").value(),
            Some("Sessions: Archive not indexed")
        );
        // 读得到时只写范围：会话没有周期对比。
        show(&view, report_fixture(Some(activity_fixture())), window, cx);
        assert_eq!(
            window.find("overview-total-sessions").value(),
            Some("Sessions · 7D: 4")
        );
        assert_eq!(
            window.find("overview-total-sessions-note").label(),
            Some("Sessions · 7 days")
        );
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("archive unavailable: {e}"));
    stage.owner.shutdown();
}

const KPI_IDS: [&str; 4] = [
    "overview-total-cost",
    "overview-total-requests",
    "overview-total-tokens",
    "overview-total-sessions",
];

fn note_label(window: &Window, id: &str) -> String {
    window
        .find(SharedString::from(format!("{id}-note")))
        .label()
        .unwrap_or_default()
        .to_string()
}

/// 每格读数与说明相对指标带顶部的位置。
fn kpi_rows(window: &Window) -> Vec<(Pixels, Pixels, Pixels)> {
    let band = window.find("overview-kpis").bounds();
    KPI_IDS
        .iter()
        .map(|id| {
            let reading = window.find(*id).bounds();
            let note = window
                .find(SharedString::from(format!("{id}-note")))
                .bounds();
            (
                reading.top() - band.top(),
                reading.size.height,
                note.top() - reading.top(),
            )
        })
        .collect()
}

#[gpui_kit::test]
fn kpi_readings_share_one_size_and_row_position(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    for (width, columns) in [(1280., 4), (960., 2)] {
        // 应用默认界面字号 14px。
        cx.update(theme::init);
        let (handle, view) = stage.open(cx, width, 800.);
        cx.update_window(handle, |_, window, cx| {
            // 数字、文字状态与“无法比较”混排时，四格仍然同尺寸、同位置。
            for (scope, recorded_cost) in [
                (SessionScope::Window, RecordedCost::Known(1.5)),
                (SessionScope::Unindexed, RecordedCost::Unavailable),
                (SessionScope::Unavailable, RecordedCost::Partial(1.5)),
            ] {
                let report = WorkbenchReport {
                    session_scope: scope,
                    session_count: (scope == SessionScope::Window).then_some(4),
                    recorded_cost,
                    ..report_fixture(None)
                };
                show(&view, report, window, cx);
                let rows = kpi_rows(window);
                for row in rows.chunks(columns) {
                    assert!(row.iter().all(|cell| *cell == row[0]), "{width}: {rows:?}");
                }
                // 28px 读数，行高 1.2 倍。
                for (_, height, offset) in &rows {
                    assert!((f32::from(*height) - 33.6).abs() < 0.5, "{rows:?}");
                    assert_eq!(*offset, rows[0].2);
                }
            }
            // 界面字号 14 → 20：读数按同一比例变为 40px。
            gpui_kit::component::Theme::global_mut(cx).font_size = px(20.);
            show(&view, report_fixture(None), window, cx);
            for (_, height, _) in kpi_rows(window) {
                assert!((f32::from(height) - 48.).abs() < 0.5, "{height:?}");
            }
            window.remove_window();
        })
        .unwrap_or_else(|e| panic!("kpi geometry {width}: {e}"));
    }
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn kpis_state_why_a_previous_period_cannot_be_compared(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 800.);
    cx.update_window(handle, |_, window, cx| {
        let zero = UsagePeriodSummary {
            recorded_cost: RecordedCost::Known(0.),
            tokens: 0,
            requests: 0,
            active_days: 0,
        };
        for (language, summary, reason) in [
            (Language::English, Ok(None), "No records in previous period"),
            (Language::Chinese, Ok(None), "上一周期无记录"),
            (
                Language::English,
                Err("query".to_string()),
                "Previous period could not be read",
            ),
            (
                Language::Chinese,
                Err("query".to_string()),
                "上一周期读取失败",
            ),
            (Language::English, Ok(Some(zero)), "Previous value was zero"),
            (Language::Chinese, Ok(Some(zero)), "上期基数为零"),
        ] {
            cx.set_global(language);
            let report = WorkbenchReport {
                comparison: previous_period(summary),
                ..report_fixture(None)
            };
            show(&view, report, window, cx);
            for id in &KPI_IDS[..3] {
                let label = note_label(window, id);
                assert!(label.contains(reason), "{id}: {label}");
                assert!(!label.contains('%'), "{id}: {label}");
            }
        }
        // 估算覆盖不完整只影响费用；请求与 Token 仍可比较。
        let uncovered = |current, previous| WorkbenchReport {
            recorded_cost: current,
            comparison: previous_period(Ok(Some(UsagePeriodSummary {
                recorded_cost: previous,
                ..previous_summary()
            }))),
            ..report_fixture(None)
        };
        for (language, reason) in [
            (Language::English, "Cost coverage incomplete"),
            (Language::Chinese, "估算覆盖不完整"),
        ] {
            cx.set_global(language);
            for (current, previous) in [
                (RecordedCost::Partial(1.5), RecordedCost::Known(1.2)),
                (RecordedCost::Mixed(1.5), RecordedCost::Known(1.2)),
                (RecordedCost::Unavailable, RecordedCost::Known(1.2)),
                (RecordedCost::Known(1.5), RecordedCost::Partial(1.2)),
            ] {
                show(&view, uncovered(current, previous), window, cx);
                let label = note_label(window, "overview-total-cost");
                assert!(label.contains(reason), "{current:?}: {label}");
                assert!(!label.contains('%'), "{current:?}: {label}");
                assert!(note_label(window, "overview-total-requests").contains("+20%"));
            }
        }
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("kpi reasons: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn kpis_follow_the_range_and_take_no_input(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 800.);
    cx.update_window(handle, |_, window, cx| {
        for days in [7, 30, 90] {
            let report = WorkbenchReport {
                window_days: days,
                ..report_fixture(None)
            };
            show(&view, report, window, cx);
            assert_eq!(
                note_label(window, "overview-total-cost"),
                format!("Recorded cost · vs previous {days} days · Up +25% · Previous value $1.2")
            );
            assert_eq!(
                window.find("overview-total-sessions").value(),
                Some(format!("Sessions · {days}D: 4").as_str())
            );
        }
        // 只读：点击不产生导航，Tab 也不会停在指标上。
        for id in KPI_IDS {
            window.click(id, cx);
            assert!(!view.read(cx).has_pending(), "{id}");
        }
        view.update(cx, |this, cx| this.focus_main(window, cx));
        for _ in 0..20 {
            window.render_frame(cx);
            for id in KPI_IDS {
                assert_ne!(window.find(id).focused(), Some(true), "{id}");
            }
            window.press("tab", cx);
        }
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("kpi input: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn missing_projection_states_its_reason_and_draws_no_insights(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 800.);
    cx.update_window(handle, |_, window, cx| {
        show(&view, report_fixture(None), window, cx);
        assert_eq!(
            window.find("overview-activity-unavailable").label(),
            Some("Activity unavailable")
        );
        // 对比来自用量汇总，不依赖活动投影。
        assert_eq!(
            window.find("overview-total-tokens-note").label(),
            Some("Tokens · vs previous 7 days · Down −25% · Previous value 1200")
        );
        assert!(window.try_find("overview-heatmap").is_none());
        assert!(window.try_find("overview-insights-row").is_none());
        // 主列与右栏仍然等高，KPI 与图表不受影响。
        assert_eq!(
            window.find("overview-main").bounds().bottom(),
            window.find("overview-rail").bounds().bottom()
        );
        assert!(window.find("overview-chart-axis").visible());
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("missing projection: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn freshness_is_stated_in_the_header_chart_and_data_source(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 800.);
    cx.update_window(handle, |_, window, cx| {
        show(&view, report_fixture(None), window, cx);
        assert_eq!(
            window.find("overview-last-sync").label(),
            Some("Last successful sync (any source) 11-06 02:04")
        );
        for id in ["overview-last-sync-stale", "overview-source-stale"] {
            assert!(window.try_find(id).is_none(), "fresh report shows {id}");
        }
        // 末尾无记录的日子只写“最新记录”这一事实，与同步是否过期无关。
        assert_eq!(
            window.find("overview-chart-latest").label(),
            Some("· latest record 11-05")
        );
        show(
            &view,
            WorkbenchReport {
                last_sync_at: Some("2026-11-05T14:34:00Z".into()),
                freshness: SyncFreshness {
                    local: Some("11-05 14:34".into()),
                    stale: true,
                },
                ..report_fixture(None)
            },
            window,
            cx,
        );
        assert_eq!(
            window.find("overview-last-sync").label(),
            Some(
                "Last successful sync (any source) 11-05 14:34. Newer usage may be missing until a sync succeeds"
            )
        );
        assert!(window.find("overview-last-sync-stale").visible());
        assert_eq!(
            window.find("overview-chart-latest").label(),
            Some("· latest record 11-05")
        );
        assert_eq!(
            window.find("overview-source-stale").label(),
            Some("Newer usage may be missing until a sync succeeds")
        );
        // 窗口最后一天有记录：没有末尾空白，不写“最新记录”。
        let mut through_today = report_fixture(None);
        if let Some(last) = through_today.days.last_mut() {
            last.codex = 3;
        }
        show(&view, through_today, window, cx);
        assert!(window.try_find("overview-chart-latest").is_none());
        // 没有成功记录：写明未记录并算过期，但不追加“可能缺失”的推断句。
        let unknown = |raw: Option<&str>| WorkbenchReport {
            last_sync_at: raw.map(Into::into),
            freshness: SyncFreshness {
                local: None,
                stale: true,
            },
            ..report_fixture(None)
        };
        show(&view, unknown(None), window, cx);
        assert_eq!(
            window.find("overview-last-sync").label(),
            Some("No successful sync recorded (any source)")
        );
        assert!(window.find("overview-last-sync-stale").visible());
        assert!(window.try_find("overview-source-stale").is_none());
        show(&view, unknown(Some("yesterday")), window, cx);
        assert_eq!(
            window.find("overview-last-sync").label(),
            Some("Sync time unreadable (any source)")
        );
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("freshness: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn no_report_keeps_columns_level_without_placeholder_panels(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, _view) = stage.open(cx, 1280., 800.);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        for id in [
            "overview-activity",
            "overview-kpis",
            "overview-insights-row",
            "overview-last-sync",
        ] {
            assert!(window.try_find(id).is_none(), "no report shows {id}");
        }
        // 主列只有用量面板，由它吸收与右栏的高度差。
        let usage = window.find("overview-usage").bounds();
        let rail = window.find("overview-rail").bounds();
        assert_eq!(usage.bottom(), rail.bottom());
        assert_eq!(
            window.find("overview-data-source").bounds().bottom(),
            rail.bottom()
        );
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("no report: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn chinese_copy_keeps_scopes_and_freshness(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    cx.update(|cx| cx.set_global(crate::locales::Language::Chinese));
    let (handle, view) = stage.open(cx, 1280., 1600.);
    cx.update_window(handle, |_, window, cx| {
        show(
            &view,
            WorkbenchReport {
                freshness: SyncFreshness {
                    local: Some("11-05 14:34".into()),
                    stale: true,
                },
                ..report_fixture(Some(activity_fixture()))
            },
            window,
            cx,
        );
        assert_eq!(
            window.find("overview-last-sync").label(),
            Some("上次成功同步（任意来源）11-05 14:34。同步成功前，较新的用量可能缺失")
        );
        assert_eq!(
            window.find("overview-chart-latest").label(),
            Some("· 最新记录 11-05")
        );
        assert_eq!(
            heat_cell_hit_detail(&view, window, cx, 52, 4).as_deref(),
            Some("2026-11-06 · 9 次请求")
        );
        assert_eq!(
            window.find("overview-total-cost").value(),
            Some("记录费用: USD 1.5")
        );
        assert_eq!(
            window.find("overview-total-cost-note").label(),
            Some("记录费用 · 较前 7 天 · 增加 +25% · 上期读数 $1.2")
        );
        assert_eq!(
            window.find("overview-total-sessions-note").label(),
            Some("会话 · 7 日")
        );
        assert_eq!(
            window.find("overview-dist-caption").label(),
            Some("峰值 14:00 · 40 次请求 · 全历史")
        );
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("chinese copy: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn empty_daily_draws_no_zero_cells(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 800.);
    cx.update_window(handle, |_, window, cx| {
        let mut activity = activity_fixture();
        activity.daily = Vec::new();
        show(&view, report_fixture(Some(activity)), window, cx);
        assert_eq!(
            window.find("overview-activity-empty").label(),
            Some("No requests in the last 53 weeks")
        );
        assert_eq!(heat_cell_ids(window), 0);
        for id in [
            "overview-heatmap",
            "overview-heat-weeks",
            "overview-heat-legend",
            "overview-activity-summary",
        ] {
            assert!(window.try_find(id).is_none(), "empty daily shows {id}");
        }
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("empty daily: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn narrow_window_is_a_single_column_without_page_overflow(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 960., 640.);
    cx.update_window(handle, |_, window, cx| {
        show(&view, report_fixture(Some(activity_fixture())), window, cx);
        let page = window.find("overview-root").bounds();
        assert_eq!(
            window.find("overview-heading").bounds().left() - page.left(),
            px(16.)
        );
        let main = window.find("overview-main").bounds();
        let rail = window.find("overview-rail").bounds();
        assert_eq!(main.left(), rail.left());
        assert_eq!(main.size.width, rail.size.width);
        assert!(rail.top() >= main.bottom(), "{rail:?} vs {main:?}");
        // KPI 2×2。
        let cost = window.find("overview-total-cost").bounds();
        assert_eq!(
            cost.top(),
            window.find("overview-total-requests").bounds().top()
        );
        assert!(window.find("overview-total-tokens").bounds().top() >= cost.bottom());
        // 洞察行也堆叠。
        let distribution = window.find("overview-distribution").bounds();
        let leaders = window.find("overview-leaders").bounds();
        assert_eq!(distribution.left(), leaders.left());
        assert!(leaders.top() >= distribution.bottom());
        // 整页没有可横滚的量，所有面板都在页面内边距之内。
        assert_eq!(view.read(cx).scroll.max_offset().x, px(0.));
        // 窄宽没有确定高度：吸收余量的面板仍要按内容撑开，不能被压扁或互相重叠。
        let activity = window.find("overview-activity").bounds();
        assert!(activity.top() >= window.find("overview-usage").bounds().bottom());
        let legend = window.find("overview-heat-legend").bounds();
        let summary = window.find("overview-activity-summary").bounds();
        assert!(
            legend.bottom() <= summary.top(),
            "{legend:?} vs {summary:?}"
        );
        assert_eq!(
            activity.bottom() - summary.bottom(),
            px(theme::SECTION_GAP + 1.)
        );
        let source = window.find("overview-data-source").bounds();
        assert!(source.top() >= window.find("overview-actions").bounds().bottom());
        assert!(window.find("overview-source-state").bounds().bottom() <= source.bottom());
        for id in [
            "overview-kpis",
            "overview-platform-band",
            "overview-usage",
            "overview-activity",
            "overview-actions",
            "overview-data-source",
            "overview-distribution",
            "overview-leaders",
        ] {
            let bounds = window.find(id).bounds();
            assert!(
                bounds.right() <= page.right() - px(16.),
                "{id} overflows the page: {bounds:?} vs {page:?}"
            );
        }
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("narrow: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn distribution_and_leader_tabs_switch_in_place(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    // 洞察行在首屏之下；窗口够高才能直接点到胶囊。
    let (handle, view) = stage.open(cx, 1280., 1600.);
    cx.update_window(handle, |_, window, cx| {
        show(&view, report_fixture(Some(activity_fixture())), window, cx);
        // 分布：默认按小时，24 柱，峰值写进说明。
        assert_eq!(window.find("overview-dist-hourly").checked(), Some(true));
        assert_eq!(window.find("overview-dist-weekday").checked(), Some(false));
        assert_eq!(
            window.find("overview-dist-caption").label(),
            Some("Peak 14:00 · 40 requests · All history")
        );
        assert_eq!(
            window.find("overview-dist-bar-14").label(),
            Some("14:00 · 40 requests")
        );
        window.click("overview-dist-weekday", cx);
        assert_eq!(window.find("overview-dist-hourly").checked(), Some(false));
        assert_eq!(window.find("overview-dist-weekday").checked(), Some(true));
        assert!(window.try_find("overview-dist-bar-23").is_none());
        assert_eq!(
            window.find("overview-dist-bar-1").label(),
            Some("Tue · 30 requests")
        );
        assert_eq!(
            window.find("overview-dist-caption").label(),
            Some("Peak Tue · 30 requests · All history")
        );
        // 排行：默认模型，只取前 8。
        assert_eq!(window.find("overview-leaders-models").checked(), Some(true));
        assert_eq!(
            window.find("overview-leader-0").label(),
            Some("model-0 · 100 requests")
        );
        assert!(window.try_find("overview-leader-7").is_some());
        assert!(window.try_find("overview-leader-8").is_none());
        window.click("overview-leaders-projects", cx);
        assert_eq!(
            window.find("overview-leaders-models").checked(),
            Some(false)
        );
        assert_eq!(
            window.find("overview-leaders-projects").checked(),
            Some(true)
        );
        // 名称显示末段，无障碍标签保留完整路径。
        assert_eq!(
            window.find("overview-leader-0").label(),
            Some(r"D:\Documents\thesis · 12 requests")
        );
        assert!(window.try_find("overview-leader-2").is_none());
        window.click("overview-leaders-agents", cx);
        assert_eq!(window.find("overview-leaders-agents").checked(), Some(true));
        assert_eq!(
            window.find("overview-leader-0").label(),
            Some("Kimi · 9 requests")
        );
        assert!(window.try_find("overview-leader-1").is_none());
        // 空榜与全零分布写原因，不铺 0。
        let mut empty = activity_fixture();
        empty.agents = Vec::new();
        empty.hourly = vec![0; 24];
        empty.weekday = vec![0; 7];
        show(&view, report_fixture(Some(empty)), window, cx);
        assert_eq!(
            window.find("overview-leaders-empty").label(),
            Some("No records")
        );
        assert_eq!(
            window.find("overview-dist-empty").label(),
            Some("No requests recorded · All history")
        );
        assert!(window.try_find("overview-dist-bars").is_none());
        let mut unattributed = activity_fixture();
        unattributed.projects.clear();
        unattributed.totals.projects = 0;
        unattributed.totals.project_attribution_complete = false;
        show(&view, report_fixture(Some(unattributed)), window, cx);
        window.click("overview-leaders-projects", cx);
        assert_eq!(
            window.find("overview-leaders-empty").label(),
            Some("No attributed projects")
        );
        // 部分归属：保留已归属榜单，并说明只列出已归属项目。
        let partial_caption =
            "Some usage has no project attribution; only attributed projects are listed.";
        let caption_present = |window: &Window| {
            gpui_kit::base::test_support::snapshots(window)
                .iter()
                .any(|node| node.label() == Some(partial_caption))
        };
        assert!(caption_present(window));
        let mut partial = activity_fixture();
        partial.totals.project_attribution_complete = false;
        show(&view, report_fixture(Some(partial)), window, cx);
        window.click("overview-leaders-projects", cx);
        assert_eq!(
            window.find("overview-leader-0").label(),
            Some(r"D:\Documents\thesis · 12 requests")
        );
        assert!(window.try_find("overview-leaders-empty").is_none());
        assert!(caption_present(window));
        // 真实空：归属完整且无项目时写“暂无记录”，不带未归属说明。
        let mut no_projects = activity_fixture();
        no_projects.projects.clear();
        no_projects.totals.projects = 0;
        show(&view, report_fixture(Some(no_projects)), window, cx);
        window.click("overview-leaders-projects", cx);
        assert_eq!(
            window.find("overview-leaders-empty").label(),
            Some("No records")
        );
        assert!(!caption_present(window));
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("tabs: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
async fn overview_ranges_hide_stale_totals_and_preserve_exact_metrics(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let services = Services::new(
        owner.handle(),
        ConfigSource::Fixture {
            profiles: root.path().join("profiles.toml"),
            registry: root.path().join("config.toml"),
            delay: Duration::ZERO,
        },
    )
    .with_insights_paths(InsightsPaths {
        usage_root: root.path().join("missing-usage"),
        archive_db: root.path().join("missing-archive"),
        provider_home: root.path().join("home"),
    });
    let (handle, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        theme::init(cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds::new(
                    gpui_kit::point(px(0.), px(0.)),
                    gpui_kit::size(px(1280.), px(800.)),
                ))),
                ..WindowOptions::default()
            },
            cx,
            |_, cx| cx.new(|cx| OverviewView::new(services, cx)),
        )
        .unwrap_or_else(|e| panic!("overview window: {e}"))
    });
    cx.update_window(handle, |_, window, _| window.activate_window())
        .unwrap_or_else(|e| panic!("activate overview: {e}"));
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |this, cx| {
            this.show_report(Arc::new(WorkbenchReport {
                as_of: "2026-11-06".into(),
                window_days: 7,
                requests: 1002,
                tokens: 338926579,
                recorded_cost: RecordedCost::Unavailable,
                comparison: previous_period(Ok(None)),
                sessions_indexed: true,
                session_count: Some(3),
                session_scope: SessionScope::Window,
                other_requests: 1000,
                platforms: vec![WorkbenchPlatform {
                    id: "codex".into(),
                    requests: 2,
                    tokens: 10,
                    requests_by_day: vec![2],
                }],
                days: vec![WorkbenchDay {
                    label: "11-06".into(),
                    claude: 0,
                    codex: 2,
                    antigravity: 0,
                    opencode: 0,
                }],
                last_sync_at: None,
                freshness: SyncFreshness {
                    local: None,
                    stale: true,
                },
                activity: None,
            }));
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(
            window.find("overview-total-tokens").value(),
            Some("Tokens: 338,926,579")
        );
        assert_eq!(
            window.find("overview-codex-requests").value(),
            Some("Requests: 2")
        );
        assert_eq!(
            window.find("overview-total-sessions").value(),
            Some("Sessions · 7D: 3")
        );
        assert_eq!(
            window.find("overview-total-cost").value(),
            Some("Recorded cost: Estimate unavailable")
        );
        assert!(window.try_find("overview-exact-table").is_none());
        view.update(cx, |this, cx| this.focus_main(window, cx));
        for _ in 0..10 {
            window.render_frame(cx);
            if window.find("overview-exact-toggle").focused() == Some(true) {
                break;
            }
            window.press("tab", cx);
        }
        assert_eq!(window.find("overview-exact-toggle").focused(), Some(true));
        window.press("enter", cx);
        assert!(window.try_find("overview-exact-table").is_some());
        window.press("tab", cx);
        assert_eq!(window.find("overview-exact-11-06").focused(), Some(true));
        assert_eq!(
            window.find("overview-exact-11-06").value(),
            Some("11-06: Claude Code 0; Codex 2; Antigravity 0; OpenCode 0; Chart total 2"),
        );
        window.press("shift-tab", cx);
        assert_eq!(window.find("overview-exact-toggle").focused(), Some(true));
        window.press("enter", cx);
        assert!(window.try_find("overview-exact-table").is_none());
    })
    .unwrap_or_else(|e| panic!("overview exact values: {e}"));
    let seeded = cx.update(|cx| {
        view.read(cx)
            .report
            .clone()
            .unwrap_or_else(|| panic!("seeded report"))
    });
    for day_count in [30_u16, 90] {
        let start =
            chrono::NaiveDate::from_ymd_opt(2026, 8, 1).unwrap_or_else(|| panic!("fixture date"));
        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |this, cx| {
                let mut report = seeded.as_ref().clone();
                report.window_days = day_count;
                report.days = (0..day_count)
                    .map(|index| WorkbenchDay {
                        label: (start + chrono::Duration::days(i64::from(index)))
                            .format("%m-%d")
                            .to_string(),
                        claude: 0,
                        codex: 1,
                        antigravity: 0,
                        opencode: 0,
                    })
                    .collect();
                this.show_report(Arc::new(report));
                this.scroll.set_offset(Default::default());
                this.exact_scroll.set_offset(Default::default());
                cx.notify();
            });
            window.render_frame(cx);
            view.update(cx, |this, cx| this.focus_main(window, cx));
            for _ in 0..10 {
                window.render_frame(cx);
                if window.find("overview-exact-toggle").focused() == Some(true) {
                    break;
                }
                window.press("tab", cx);
            }
            assert_eq!(window.find("overview-exact-toggle").focused(), Some(true));
            window.press("enter", cx);
        })
        .unwrap_or_else(|e| panic!("long report: {e}"));
        for (index, key) in (0..day_count)
            .map(|index| (index, "tab"))
            .chain((0..day_count - 1).rev().map(|index| (index, "shift-tab")))
        {
            cx.update_window(handle, |_, window, cx| {
                window.press(key, cx);
                // Focus observers run after paint; render their requested
                // scroll before checking the focused row's visible bounds.
                window.render_frame(cx);
                // 精确值表最新在上：第 index 个表行是倒数第 index 个日期。
                let id = format!(
                    "overview-exact-{}",
                    (start + chrono::Duration::days(i64::from(day_count - 1 - index)))
                        .format("%m-%d")
                );
                let row = window.find(SharedString::from(id.clone()));
                assert_eq!(row.focused(), Some(true), "{day_count}D {key}: {id}");
                let row = row.bounds();
                let table = window.find("overview-exact-table").bounds();
                let page = window.find("overview-root").bounds();
                assert!(
                    row.top() >= table.top().max(page.top())
                        && row.bottom() <= table.bottom().min(page.bottom()),
                    "{day_count}D {key}: {id} {row:?} outside table {table:?} / page {page:?}",
                );
            })
            .unwrap_or_else(|e| panic!("exact row reveal: {e}"));
        }
        cx.update_window(handle, |_, window, cx| {
            window.press("shift-tab", cx);
            assert_eq!(window.find("overview-exact-toggle").focused(), Some(true));
            window.press("enter", cx);
            assert!(window.try_find("overview-exact-table").is_none());
        })
        .unwrap_or_else(|e| panic!("close long report: {e}"));
    }
    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |this, cx| {
            let mut report = seeded.as_ref().clone();
            report.window_days = 7;
            // 没有“未画入”说明时，轴标签就是图表面板的最后一行。
            report.other_requests = 0;
            report.platforms = vec![
                WorkbenchPlatform {
                    id: "codex".into(),
                    requests: 4,
                    tokens: 10,
                    requests_by_day: vec![0, 0, 1, 0, 0, 3, 0],
                },
                WorkbenchPlatform {
                    id: "grok".into(),
                    requests: 9,
                    tokens: 3,
                    requests_by_day: Vec::new(),
                },
                WorkbenchPlatform {
                    id: "pi".into(),
                    requests: 0,
                    tokens: 0,
                    requests_by_day: vec![0; 7],
                },
            ];
            report.days = [
                "10-31", "11-01", "11-02", "11-03", "11-04", "11-05", "11-06",
            ]
            .into_iter()
            .zip([0, 0, 1, 0, 0, 3, 0])
            .map(|(label, codex)| WorkbenchDay {
                label: label.into(),
                claude: 0,
                codex,
                antigravity: 0,
                opencode: 0,
            })
            .collect();
            this.show_report(Arc::new(report));
            this.show_exact = false;
            this.scroll.set_offset(Default::default());
            this.exact_scroll.set_offset(Default::default());
            cx.notify();
        });
        window.render_frame(cx);
        // 页头：标题、范围切换与刷新同一行。
        let heading = window.find("overview-heading").bounds();
        for id in ["overview-window-7", "overview-refresh"] {
            let control = window.find(id).bounds();
            assert!(
                control.top() < heading.bottom() && heading.top() < control.bottom(),
                "{id} is not on the heading row: {control:?} vs {heading:?}"
            );
        }
        // KPI 四栏同一行；右栏与主列等高，图表面板内没有死区。
        assert_eq!(
            window.find("overview-total-cost").bounds().top(),
            window.find("overview-total-requests").bounds().top()
        );
        assert_eq!(
            window.find("overview-rail").bounds().bottom(),
            window.find("overview-main").bounds().bottom()
        );
        assert!(
            window.find("overview-usage").bounds().bottom()
                - window.find("overview-chart-axis").bounds().bottom()
                <= px(24.)
        );
        assert!(window.find("overview-data-source").visible());
        // 只有有逐日记录的平台单独成格；其余合并到“其他来源”并写明原因。
        assert_eq!(
            window.find("overview-codex-requests").value(),
            Some("Requests: 4")
        );
        assert!(window.try_find("overview-grok-requests").is_none());
        assert_eq!(
            window.find("overview-other-grok").label(),
            Some("Grok · 9 requests · daily split unavailable")
        );
        assert_eq!(
            window.find("overview-other-pi").label(),
            Some("Pi · no requests")
        );
        // 趋势图收紧到首个有数据日（11-02）的前一天。
        assert_eq!(
            window.find("overview-chart-since").label(),
            Some("since 11-01")
        );
        let plotted_labels: Vec<&str> = view
            .read(cx)
            .read_model
            .as_ref()
            .map(|cached| {
                cached
                    .model
                    .chart
                    .days
                    .iter()
                    .map(|day| day.label.as_ref())
                    .collect()
            })
            .unwrap_or_default();
        assert!(!plotted_labels.contains(&"10-31"));
        assert_eq!(plotted_labels.first().copied(), Some("11-01"));
        view.update(cx, |this, cx| this.focus_main(window, cx));
        for _ in 0..10 {
            window.render_frame(cx);
            if window.find("overview-exact-toggle").focused() == Some(true) {
                break;
            }
            window.press("tab", cx);
        }
        assert_eq!(window.find("overview-exact-toggle").focused(), Some(true));
        window.press("enter", cx);
        // 最新在上，连续全零日折叠为一行，折叠行同样可聚焦。
        let rows = [
            ("overview-exact-quiet-11-06", "11-06 · no records"),
            (
                "overview-exact-11-05",
                "11-05: Claude Code 0; Codex 3; Antigravity 0; OpenCode 0; Chart total 3",
            ),
            (
                "overview-exact-quiet-11-03",
                "11-03 – 11-04 · no records (2 days)",
            ),
            (
                "overview-exact-11-02",
                "11-02: Claude Code 0; Codex 1; Antigravity 0; OpenCode 0; Chart total 1",
            ),
            (
                "overview-exact-quiet-10-31",
                "10-31 – 11-01 · no records (2 days)",
            ),
        ];
        for id in [
            "overview-exact-11-03",
            "overview-exact-11-04",
            "overview-exact-11-06",
        ] {
            assert!(window.try_find(id).is_none(), "{id} should be folded");
        }
        for (id, value) in rows {
            window.press("tab", cx);
            window.render_frame(cx);
            let row = window.find(id);
            assert_eq!(row.focused(), Some(true), "tab: {id}");
            assert_eq!(row.value(), Some(value));
        }
        for (id, _) in rows.iter().rev().skip(1) {
            window.press("shift-tab", cx);
            window.render_frame(cx);
            assert_eq!(window.find(*id).focused(), Some(true), "shift-tab: {id}");
        }
        window.press("shift-tab", cx);
        assert_eq!(window.find("overview-exact-toggle").focused(), Some(true));
        window.press("enter", cx);
        assert!(window.try_find("overview-exact-table").is_none());
    })
    .unwrap_or_else(|e| panic!("overview folded exact rows: {e}"));
    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |this, cx| {
            this.show_report(seeded);
            this.scroll.set_offset(Default::default());
            cx.notify();
        });
        window.render_frame(cx);
        for (scope, description) in [
            (SessionScope::Unindexed, "Sessions: Archive not indexed"),
            (
                SessionScope::Unavailable,
                "Sessions: Session count unavailable",
            ),
        ] {
            view.update(cx, |this, cx| {
                let Some(current) = this.report.as_deref() else {
                    panic!("expected the seeded overview report");
                };
                let mut report = current.clone();
                report.session_scope = scope;
                report.session_count = None;
                report.sessions_indexed = false;
                this.show_report(Arc::new(report));
                cx.notify();
            });
            window.render_frame(cx);
            assert_eq!(
                window.find("overview-total-sessions").value(),
                Some(description)
            );
        }
        for (id, link) in [
            ("overview-open-usage", OverviewLink::Usage),
            ("overview-open-sessions", OverviewLink::Sessions),
            ("overview-open-commands", OverviewLink::Commands),
            ("overview-open-install", OverviewLink::Install),
        ] {
            window.click(id, cx);
            assert!(view.update(cx, |v, _| v.take_pending()) == Some(link));
        }
        window.click("overview-window-30", cx);
        assert_eq!(window.find("overview-window-30").checked(), Some(true));
        assert!(window.try_find("overview-total-tokens").is_none());
        let old = RequestKey {
            environment: EnvironmentId::Local("overview".into()),
            platform: Platform::Claude,
            generation: view.read(cx).generation,
            request_id: view.read(cx).generation,
        };
        window.click("overview-window-90", cx);
        assert!(!view.read(cx).gate.accepts(&old));
        assert_eq!(window.find("overview-window-90").checked(), Some(true));
    })
    .unwrap_or_else(|e| panic!("overview interaction: {e}"));
    cx.wait_for(handle, Duration::from_secs(5), |_, cx| {
        view.read(cx).error.is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("overview-total-tokens").is_none());
        assert!(
            window
                .find("overview-status")
                .label()
                .is_some_and(|s| !s.is_empty())
        );
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("overview failed read: {e}"));
    owner.shutdown();
}

#[gpui_kit::test]
fn repeated_renders_with_same_report_and_language_build_model_once(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 1600.);
    cx.update_window(handle, |_, window, cx| {
        show(&view, report_fixture(Some(activity_fixture())), window, cx);
        assert_eq!(view.read(cx).model_build_count(), 1);

        // 模拟多次滚动、通知、展开精确值和切换洞察标签：同一报告与语言绝不重建模型。
        for offset in [-40., -120., -240., 0.] {
            view.update(cx, |this, cx| {
                this.scroll.set_offset(gpui_kit::point(px(0.), px(offset)));
                cx.notify();
            });
            window.render_frame(cx);
        }
        window.click("overview-exact-toggle", cx);
        window.render_frame(cx);
        window.click("overview-dist-weekday", cx);
        window.render_frame(cx);
        window.click("overview-leaders-projects", cx);
        window.render_frame(cx);
        window.click("overview-leaders-agents", cx);
        window.render_frame(cx);
        window.click("overview-exact-toggle", cx);
        window.render_frame(cx);

        assert_eq!(
            view.read(cx).model_build_count(),
            1,
            "same report & language must never rebuild OverviewReadModel across renders"
        );
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("repeated renders: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn switching_language_rebuilds_read_model_and_clears_old_language_copy(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 1600.);
    cx.update_window(handle, |_, window, cx| {
        cx.set_global(Language::English);
        let report = WorkbenchReport {
            freshness: SyncFreshness {
                local: Some("11-05 14:34".into()),
                stale: true,
            },
            ..report_fixture(Some(activity_fixture()))
        };
        show(&view, report, window, cx);
        window.click("overview-exact-toggle", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).model_build_count(), 1);
        assert_eq!(
            heat_cell_hit_detail(&view, window, cx, 52, 4).as_deref(),
            Some("2026-11-06 · 9 requests")
        );
        assert_eq!(
            window.find("overview-heatmap").label(),
            Some(
                "Last 53 weeks: Active days 5; Current streak 4 days; \
                 Longest streak 4 days; Busiest day 2026-11-04 · 20 requests"
            )
        );
        assert_eq!(
            window.find("overview-exact-quiet-11-06").value(),
            Some("11-06 · no records")
        );
        assert_eq!(
            window.find("overview-dist-caption").label(),
            Some("Peak 14:00 · 40 requests · All history")
        );
        assert_eq!(
            window.find("overview-leader-0").label(),
            Some("model-0 · 100 requests")
        );

        // 切至中文：模型仅重建一次，且所有本地化文案全部替换为中文，不残留旧英文。
        cx.set_global(Language::Chinese);
        view.update(cx, |_, cx| cx.notify());
        window.render_frame(cx);
        assert_eq!(view.read(cx).model_build_count(), 2);

        assert_eq!(
            window.find("overview-status").label(),
            Some("本机用量 · 截至 2026-11-06 的 7 日")
        );
        assert_eq!(
            window.find("overview-last-sync").label(),
            Some("上次成功同步（任意来源）11-05 14:34。同步成功前，较新的用量可能缺失")
        );
        assert_eq!(
            window.find("overview-chart-since").label(),
            Some("自 11-02 起")
        );
        assert_eq!(
            window.find("overview-chart-latest").label(),
            Some("· 最新记录 11-05")
        );
        assert_eq!(
            heat_cell_hit_detail(&view, window, cx, 52, 4).as_deref(),
            Some("2026-11-06 · 9 次请求")
        );
        assert_eq!(
            window.find("overview-heatmap").label(),
            Some(
                "最近 53 周：活跃天数 5；当前连续 4 天；\
                 最长连续 4 天；最忙日 2026-11-04 · 20 次请求"
            )
        );
        assert_eq!(
            window.find("overview-activity-active-days").value(),
            Some("活跃天数: 5")
        );
        assert_eq!(
            window.find("overview-activity-busiest").value(),
            Some("最忙日: 2026-11-04 · 20 次请求")
        );
        assert_eq!(
            window.find("overview-total-requests-note").label(),
            Some("请求 · 较前 7 天 · 增加 +20% · 上期读数 100")
        );
        assert_eq!(
            window.find("overview-exact-quiet-11-06").value(),
            Some("11-06 · 无记录")
        );
        assert_eq!(
            window.find("overview-dist-caption").label(),
            Some("峰值 14:00 · 40 次请求 · 全历史")
        );
        assert_eq!(
            window.find("overview-dist-bar-14").label(),
            Some("14:00 · 40 次请求")
        );
        assert_eq!(
            window.find("overview-leader-0").label(),
            Some("model-0 · 100 次请求")
        );

        let zh_snapshot_text: Vec<String> = gpui_kit::base::test_support::snapshots(window)
            .into_iter()
            .flat_map(|node| {
                [
                    node.label().map(str::to_string),
                    node.value().map(str::to_string),
                ]
            })
            .flatten()
            .collect();
        for stale_en in [
            "Last 53 weeks",
            "requests",
            "Peak ",
            "Last successful sync",
            "no records",
            "latest record",
            "Longest streak",
            "Busiest day",
            "previous",
            "Recorded cost",
        ] {
            assert!(
                !zh_snapshot_text.iter().any(|text| text.contains(stale_en)),
                "stale English copy {stale_en:?} remained after switching to Chinese: {zh_snapshot_text:?}"
            );
        }

        // 中文下再次渲染不再重建。
        view.update(cx, |_, cx| cx.notify());
        window.render_frame(cx);
        assert_eq!(view.read(cx).model_build_count(), 2);

        // 切回英文：重建一次并清除旧中文文案。
        cx.set_global(Language::English);
        view.update(cx, |_, cx| cx.notify());
        window.render_frame(cx);
        assert_eq!(view.read(cx).model_build_count(), 3);
        assert_eq!(
            heat_cell_hit_detail(&view, window, cx, 52, 4).as_deref(),
            Some("2026-11-06 · 9 requests")
        );
        assert_eq!(
            window.find("overview-heatmap").label(),
            Some(
                "Last 53 weeks: Active days 5; Current streak 4 days; \
                 Longest streak 4 days; Busiest day 2026-11-04 · 20 requests"
            )
        );
        let en_snapshot_text: Vec<String> = gpui_kit::base::test_support::snapshots(window)
            .into_iter()
            .flat_map(|node| {
                [
                    node.label().map(str::to_string),
                    node.value().map(str::to_string),
                ]
            })
            .flatten()
            .collect();
        for stale_zh in [
            "次请求",
            "最近 53 周",
            "峰值 ",
            "上次成功同步",
            "无记录",
            "较前",
            "记录费用",
        ] {
            assert!(
                !en_snapshot_text.iter().any(|text| text.contains(stale_zh)),
                "stale Chinese copy {stale_zh:?} remained after switching to English: {en_snapshot_text:?}"
            );
        }
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("language switch: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn refresh_and_range_switch_rebuild_model_without_stale_values(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 1600.);
    cx.update_window(handle, |_, window, cx| {
        cx.set_global(Language::English);
        show(&view, report_fixture(Some(activity_fixture())), window, cx);
        assert_eq!(view.read(cx).model_build_count(), 1);
        assert_eq!(
            window.find("overview-total-requests").value(),
            Some("Requests: 120")
        );
        assert_eq!(
            heat_cell_hit_detail(&view, window, cx, 52, 4).as_deref(),
            Some("2026-11-06 · 9 requests")
        );

        // 触发刷新期间保留上次报告而不重建模型，状态栏显示预计算的 loading 文案。
        window.click("overview-refresh", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).model_build_count(), 1);
        assert_eq!(
            window.find("overview-status").label(),
            Some("Reading local usage… · Last report: Local usage · 7 days ending 2026-11-06")
        );

        // 刷新得到新 7D 报告：重建并彻底替换旧读数。
        let mut refreshed_activity = activity_fixture();
        refreshed_activity.daily[4].requests = 42;
        let refreshed = WorkbenchReport {
            requests: 456,
            tokens: 9_876,
            ..report_fixture(Some(refreshed_activity))
        };
        view.update(cx, |this, cx| {
            this.task = None;
            this.gate.clear();
            this.loading = false;
            this.show_report(Arc::new(refreshed));
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(view.read(cx).model_build_count(), 2);
        assert_eq!(
            window.find("overview-status").label(),
            Some("Local usage · 7 days ending 2026-11-06")
        );
        assert_eq!(
            window.find("overview-total-requests").value(),
            Some("Requests: 456")
        );
        assert_eq!(
            window.find("overview-total-tokens").value(),
            Some("Tokens: 9,876")
        );
        assert_eq!(
            heat_cell_hit_detail(&view, window, cx, 52, 4).as_deref(),
            Some("2026-11-06 · 42 requests")
        );

        // 切换到 30D：立即清空旧报告与缓存模型，不显示旧读数。
        window.click("overview-window-30", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).days, 30);
        assert!(window.try_find("overview-total-requests").is_none());
        assert!(window.try_find("overview-heatmap").is_none());
        assert_eq!(view.read(cx).model_build_count(), 2);

        let report_30 = WorkbenchReport {
            window_days: 30,
            requests: 2_345,
            tokens: 55_000,
            ..report_fixture(Some(activity_fixture()))
        };
        view.update(cx, |this, cx| {
            this.task = None;
            this.gate.clear();
            this.loading = false;
            this.show_report(Arc::new(report_30));
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(view.read(cx).model_build_count(), 3);
        assert_eq!(
            window.find("overview-status").label(),
            Some("Local usage · 30 days ending 2026-11-06")
        );
        assert_eq!(
            window.find("overview-total-requests").value(),
            Some("Requests: 2,345")
        );

        // 切换到 90D：再次清空旧缓存并随新报告重建。
        window.click("overview-window-90", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).days, 90);
        assert!(window.try_find("overview-total-requests").is_none());
        assert_eq!(view.read(cx).model_build_count(), 3);

        let report_90 = WorkbenchReport {
            window_days: 90,
            requests: 8_910,
            tokens: 123_456,
            ..report_fixture(Some(activity_fixture()))
        };
        view.update(cx, |this, cx| {
            this.task = None;
            this.gate.clear();
            this.loading = false;
            this.show_report(Arc::new(report_90));
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(view.read(cx).model_build_count(), 4);
        assert_eq!(
            window.find("overview-status").label(),
            Some("Local usage · 90 days ending 2026-11-06")
        );
        assert_eq!(
            window.find("overview-total-requests").value(),
            Some("Requests: 8,910")
        );
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("range switch: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn switching_theme_updates_colors_without_rebuilding_read_model(cx: &mut TestAppContext) {
    use gpui_kit::component::{Theme, ThemeMode};

    let stage = Stage::boot(cx);
    cx.update(theme::init);
    let (handle, view) = stage.open(cx, 1280., 1600.);
    cx.update_window(handle, |_, window, cx| {
        let assert_painted_mode =
            |window: &Window, active: ThemeMode, stale: ThemeMode, cx: &App| {
                let quads = window.painted_quads();
                let panel_bg = gpui_kit::Background::from(theme::layers(cx).card_bg.color());
                let kpi_bounds = window
                    .find("overview-kpis")
                    .bounds()
                    .scale(window.scale_factor());
                assert!(
                    quads
                        .iter()
                        .any(|q| q.bounds == kpi_bounds && q.background == panel_bg),
                    "KPI panel did not paint {active:?} background"
                );

                let active_series =
                    gpui_kit::Background::from(theme::chart_series("codex", active));
                let stale_series = gpui_kit::Background::from(theme::chart_series("codex", stale));
                assert!(
                    quads.iter().any(|q| q.background == active_series),
                    "daily chart did not paint {active:?} codex series color"
                );
                assert!(
                    !quads.iter().any(|q| q.background == stale_series),
                    "stale {stale:?} codex series color remained after switching to {active:?}"
                );

                let active_heat = gpui_kit::Background::from(theme::heat_level(4, active));
                let stale_heat = gpui_kit::Background::from(theme::heat_level(4, stale));
                assert!(
                    quads.iter().any(|q| q.background == active_heat),
                    "heatmap did not paint {active:?} L4 fill"
                );
                assert!(
                    !quads.iter().any(|q| q.background == stale_heat),
                    "stale {stale:?} heatmap L4 fill remained after switching to {active:?}"
                );
            };

        theme::apply(theme::Preference::Light, window, cx);
        show(&view, report_fixture(Some(activity_fixture())), window, cx);
        assert_eq!(view.read(cx).model_build_count(), 1);
        assert_eq!(Theme::global(cx).mode, ThemeMode::Light);
        assert_painted_mode(window, ThemeMode::Light, ThemeMode::Dark, cx);

        // 切换到深色主题：不重建模型，真实绘制的面板、图表系列与热力图色块立即更新。
        theme::apply(theme::Preference::Dark, window, cx);
        view.update(cx, |_, cx| cx.notify());
        window.render_frame(cx);
        assert_eq!(
            view.read(cx).model_build_count(),
            1,
            "theme switch must not rebuild OverviewReadModel"
        );
        assert_eq!(Theme::global(cx).mode, ThemeMode::Dark);
        assert_painted_mode(window, ThemeMode::Dark, ThemeMode::Light, cx);

        // 切回浅色主题：仍然零重建并恢复浅色绘制结果。
        theme::apply(theme::Preference::Light, window, cx);
        view.update(cx, |_, cx| cx.notify());
        window.render_frame(cx);
        assert_eq!(view.read(cx).model_build_count(), 1);
        assert_painted_mode(window, ThemeMode::Light, ThemeMode::Dark, cx);
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("theme switch: {e}"));
    stage.owner.shutdown();
}

/// Mirrors `Shell`'s sheet width for a viewport so headless Overview tests exercise
/// real horizontal overflow (`1040×800` heatmap scroll and narrow platform-band scroll)
/// without booting a full SQLite shell.
struct ShellFramedOverview {
    overview: Entity<OverviewView>,
}

impl Render for ShellFramedOverview {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let sheet_w =
            f32::from(viewport.width) - theme::sidebar_width(viewport.width) - theme::SHEET_EDGE;
        div()
            .size_full()
            .flex()
            .child(div().w(px(sheet_w)).h_full().child(self.overview.clone()))
    }
}

impl Stage {
    fn open_framed(
        &self,
        cx: &mut TestAppContext,
        width: f32,
        height: f32,
    ) -> (AnyWindowHandle, Entity<OverviewView>) {
        let root = self.root.path();
        let services = Services::new(
            self.owner.handle(),
            ConfigSource::Fixture {
                profiles: root.join("profiles.toml"),
                registry: root.join("config.toml"),
                delay: Duration::ZERO,
            },
        )
        .with_insights_paths(InsightsPaths {
            usage_root: root.join("missing-usage"),
            archive_db: root.join("missing-archive"),
            provider_home: root.join("home"),
        });
        cx.update(|cx| {
            let mut overview_entity: Option<Entity<OverviewView>> = None;
            let (handle, _) = gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds::new(
                        gpui_kit::point(px(0.), px(0.)),
                        gpui_kit::size(px(width), px(height)),
                    ))),
                    ..WindowOptions::default()
                },
                cx,
                |_, cx| {
                    let overview = cx.new(|cx| OverviewView::new(services, cx));
                    overview_entity = Some(overview.clone());
                    cx.new(|_| ShellFramedOverview { overview })
                },
            )
            .unwrap_or_else(|e| panic!("framed overview window: {e}"));
            let overview = overview_entity
                .unwrap_or_else(|| panic!("framed overview entity was not constructed"));
            (handle, overview)
        })
    }
}

fn multi_platform_report(activity: Option<HomeInsightsSnapshot>) -> WorkbenchReport {
    let recorded = |id: &str, requests: i64| WorkbenchPlatform {
        id: id.into(),
        requests,
        tokens: requests * 100,
        requests_by_day: vec![1, 2, 0, requests, 2, 1, 0],
    };
    WorkbenchReport {
        platforms: vec![
            recorded("claude", 24),
            recorded("codex", 18),
            recorded("antigravity", 12),
            recorded("opencode", 9),
            WorkbenchPlatform {
                id: "grok".into(),
                requests: 5,
                tokens: 500,
                requests_by_day: Vec::new(),
            },
        ],
        ..report_fixture(activity)
    }
}

fn dispatch_wheel(
    window: &mut Window,
    position: gpui_kit::Point<Pixels>,
    delta: gpui_kit::ScrollDelta,
    cx: &mut gpui_kit::App,
) {
    window.dispatch_event(
        gpui_kit::PlatformInput::MouseMove(gpui_kit::MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers: gpui_kit::Modifiers::default(),
        }),
        cx,
    );
    window.dispatch_event(
        gpui_kit::PlatformInput::Scroll(gpui_kit::ScrollEvent {
            position,
            delta,
            modifiers: gpui_kit::Modifiers::default(),
            touch_phase: gpui_kit::TouchPhase::Moved,
            source: gpui_kit::ScrollSource::Pointer,
        }),
        cx,
    );
}

#[gpui_kit::test]
fn vertical_wheel_over_platform_band_scrolls_page_without_horizontal_drift(
    cx: &mut TestAppContext,
) {
    let stage = Stage::boot(cx);
    // 960×640 下内容宽 743px，5 个平台格最小总宽 790px，平台带横向溢出且整页纵向溢出。
    let (handle, view) = stage.open_framed(cx, 960., 640.);
    cx.update_window(handle, |_, window, cx| {
        show(
            &view,
            multi_platform_report(Some(activity_fixture())),
            window,
            cx,
        );
        assert!(
            view.read(cx).scroll.max_offset().y > px(0.),
            "overview-root must overflow vertically at 960x640"
        );
        assert!(
            view.read(cx).platform_scroll.max_offset().x > px(0.),
            "platform_scroll must overflow horizontally at 960x640"
        );
        assert_eq!(view.read(cx).platform_scroll.offset().x, px(0.));
        let band = window.find("overview-platform-band").bounds();
        let other = window.find("overview-other-sources").bounds();
        assert!(
            other.right() > band.right(),
            "platform band must overflow horizontally at 960x640: {other:?} vs {band:?}"
        );
        let codex_left_before = window.find("overview-codex-requests").bounds().left();
        let page_y_before = view.read(cx).scroll.offset().y;

        dispatch_wheel(
            window,
            band.center(),
            gpui_kit::ScrollDelta::Lines(point(0., -3.)),
            cx,
        );
        window.render_frame(cx);

        assert!(
            view.read(cx).scroll.offset().y < page_y_before,
            "vertical line wheel over platform band must scroll overview-root vertically"
        );
        assert_eq!(
            view.read(cx).platform_scroll.offset().x,
            px(0.),
            "vertical line wheel over platform band must leave platform_scroll.x at 0"
        );
        assert_eq!(
            window.find("overview-codex-requests").bounds().left(),
            codex_left_before,
            "vertical line wheel over platform band must not drift horizontally"
        );

        let page_y_mid = view.read(cx).scroll.offset().y;
        let band_mid = window.find("overview-platform-band").bounds();
        dispatch_wheel(
            window,
            band_mid.center(),
            gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-80.))),
            cx,
        );
        window.render_frame(cx);
        assert!(
            view.read(cx).scroll.offset().y < page_y_mid,
            "vertical pixel wheel over platform band must continue scrolling overview-root"
        );
        assert_eq!(
            view.read(cx).platform_scroll.offset().x,
            px(0.),
            "vertical pixel wheel over platform band must leave platform_scroll.x at 0"
        );

        // 横向滚轮仍然可以横向滚动平台带，且不冒泡带动整页纵向滚动。
        view.update(cx, |this, cx| {
            this.scroll.set_offset(Default::default());
            cx.notify();
        });
        window.render_frame(cx);
        let page_y_before_h = view.read(cx).scroll.offset().y;
        let band_reset = window.find("overview-platform-band").bounds();
        dispatch_wheel(
            window,
            band_reset.center(),
            gpui_kit::ScrollDelta::Pixels(point(px(-40.), px(0.))),
            cx,
        );
        window.render_frame(cx);
        assert!(
            view.read(cx).platform_scroll.offset().x < px(0.),
            "horizontal wheel over platform band must still scroll platform band"
        );
        assert_eq!(
            view.read(cx).scroll.offset().y,
            page_y_before_h,
            "horizontal wheel over platform band must not scroll overview-root vertically"
        );
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("platform band vertical wheel: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn vertical_wheel_over_heatmap_scrolls_page_without_horizontal_drift(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    // 1040×800 下主列 459px，热力图格子 8px（528px > 397px）横向溢出且整页纵向溢出。
    let (handle, view) = stage.open_framed(cx, 1040., 800.);
    cx.update_window(handle, |_, window, cx| {
        show(&view, report_fixture(Some(activity_fixture())), window, cx);
        assert!(
            view.read(cx).heat_scroll.max_offset().x > px(0.),
            "heatmap must overflow horizontally at 1040x800"
        );
        assert!(
            view.read(cx).scroll.max_offset().y > px(0.),
            "overview-root must overflow vertically at 1040x800"
        );
        let heat_x_before = view.read(cx).heat_scroll.offset().x;
        assert!(
            heat_x_before < px(0.),
            "heatmap must open revealed on the latest week: offset.x={heat_x_before:?}"
        );

        // 确保热力图处于窗口可见区域内再派发滚轮事件。
        let root_bounds = window.find("overview-root").bounds();
        let weeks_bounds = window.find("overview-heat-weeks").bounds();
        if weeks_bounds.bottom() > root_bounds.bottom() {
            let needed = weeks_bounds.bottom() - root_bounds.bottom() + px(24.);
            view.update(cx, |this, cx| {
                this.scroll.set_offset(point(px(0.), -needed));
                cx.notify();
            });
            window.render_frame(cx);
        }
        let weeks = window.find("overview-heat-weeks").bounds();
        let root_now = window.find("overview-root").bounds();
        let target = point(
            weeks.center().x,
            weeks
                .center()
                .y
                .clamp(root_now.top() + px(8.), root_now.bottom() - px(8.)),
        );
        let page_y_before = view.read(cx).scroll.offset().y;

        dispatch_wheel(
            window,
            target,
            gpui_kit::ScrollDelta::Lines(point(0., -3.)),
            cx,
        );
        window.render_frame(cx);

        assert_eq!(
            view.read(cx).heat_scroll.offset().x,
            heat_x_before,
            "vertical wheel over heatmap must leave heat_scroll.x unchanged"
        );
        assert!(
            view.read(cx).scroll.offset().y < page_y_before,
            "vertical wheel over heatmap must scroll overview-root vertically"
        );

        // 横向滚轮仍然可以向较早周横向滚动热力图，且不冒泡带动整页纵向滚动。
        let page_y_before_h = view.read(cx).scroll.offset().y;
        let weeks_after = window.find("overview-heat-weeks").bounds();
        let target_h = point(
            weeks_after.center().x,
            weeks_after
                .center()
                .y
                .clamp(root_now.top() + px(8.), root_now.bottom() - px(8.)),
        );
        dispatch_wheel(
            window,
            target_h,
            gpui_kit::ScrollDelta::Pixels(point(px(48.), px(0.))),
            cx,
        );
        window.render_frame(cx);
        assert!(
            view.read(cx).heat_scroll.offset().x > heat_x_before,
            "horizontal wheel over heatmap must still scroll horizontally"
        );
        assert_eq!(
            view.read(cx).scroll.offset().y,
            page_y_before_h,
            "horizontal wheel over heatmap must not scroll overview-root vertically"
        );
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("heatmap vertical wheel: {e}"));
    stage.owner.shutdown();
}

fn approx_eq(a: f32, b: f32) -> bool {
    (a - b).abs() <= 0.75
}

fn scroll_heatmap_into_view(
    view: &Entity<OverviewView>,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) {
    let root = window.find("overview-root").bounds();
    let map = window.find("overview-heatmap").bounds();
    if map.bottom() > root.bottom() || map.top() < root.top() {
        let shift = map.top() - root.top() - px(32.);
        view.update(cx, |this, cx| {
            let current_y = this.scroll.offset().y;
            this.scroll.set_offset(point(px(0.), current_y - shift));
            cx.notify();
        });
        window.render_frame(cx);
    }
}

fn count_heat_quads_in_weeks(
    window: &Window,
    weeks: gpui_kit::Bounds<Pixels>,
    cell: f32,
    color: gpui_kit::Hsla,
) -> usize {
    let scale = window.scale_factor();
    let bg = gpui_kit::Background::from(color);
    let side = cell * scale;
    let radius = theme::CHART_BAR_RADIUS * scale;
    let min_x = f32::from(weeks.left()) * scale - 1.;
    let max_x = f32::from(weeks.right()) * scale + 1.;
    let min_y = f32::from(weeks.top()) * scale - 1.;
    let max_y = f32::from(weeks.bottom()) * scale + 1.;
    window
        .painted_quads()
        .into_iter()
        .filter(|quad| {
            quad.background == bg
                && approx_eq(quad.bounds.size.width.as_f32(), side)
                && approx_eq(quad.bounds.size.height.as_f32(), side)
                && approx_eq(quad.corner_radii.top_left.as_f32(), radius)
                && approx_eq(quad.corner_radii.bottom_right.as_f32(), radius)
                && quad.bounds.left().as_f32() >= min_x
                && quad.bounds.right().as_f32() <= max_x
                && quad.bounds.top().as_f32() >= min_y
                && quad.bounds.bottom().as_f32() <= max_y
        })
        // gpui-pre 0.3.15 把圆角色块拆成内部矩形与四条遮罩边带，每条边带保留整格 bounds；按格子原点去重计数。
        .map(|quad| {
            (
                quad.bounds.origin.x.as_f32().to_bits(),
                quad.bounds.origin.y.as_f32().to_bits(),
            )
        })
        .collect::<std::collections::HashSet<_>>()
        .len()
}

fn has_heat_quad_at(
    window: &Window,
    left: Pixels,
    top: Pixels,
    cell: f32,
    color: Option<gpui_kit::Hsla>,
) -> bool {
    let scale = window.scale_factor();
    let x = f32::from(left) * scale;
    let y = f32::from(top) * scale;
    let side = cell * scale;
    let radius = theme::CHART_BAR_RADIUS * scale;
    window.painted_quads().into_iter().any(|quad| {
        approx_eq(quad.bounds.origin.x.as_f32(), x)
            && approx_eq(quad.bounds.origin.y.as_f32(), y)
            && approx_eq(quad.bounds.size.width.as_f32(), side)
            && approx_eq(quad.bounds.size.height.as_f32(), side)
            && approx_eq(quad.corner_radii.top_left.as_f32(), radius)
            && approx_eq(quad.corner_radii.bottom_right.as_f32(), radius)
            && color.is_none_or(|expected| quad.background == gpui_kit::Background::from(expected))
    })
}

const FIXTURE_ACTIVE_CELLS: [(&str, usize, usize, u8, &str); 5] = [
    (
        "overview-heat-2025-11-03",
        0,
        0,
        1,
        "2025-11-03 · 1 requests",
    ),
    (
        "overview-heat-2026-11-03",
        52,
        1,
        1,
        "2026-11-03 · 5 requests",
    ),
    (
        "overview-heat-2026-11-04",
        52,
        2,
        4,
        "2026-11-04 · 20 requests",
    ),
    (
        "overview-heat-2026-11-05",
        52,
        3,
        2,
        "2026-11-05 · 7 requests",
    ),
    (
        "overview-heat-2026-11-06",
        52,
        4,
        3,
        "2026-11-06 · 9 requests",
    ),
];

#[gpui_kit::test]
fn heatmap_merged_canvas_preserves_geometry_scroll_and_a11y_across_viewports(
    cx: &mut TestAppContext,
) {
    use gpui_kit::component::ThemeMode;

    let stage = Stage::boot(cx);
    cx.update(theme::init);
    for (width, height, cell, scrolls) in [
        (1280., 800., 10., false),
        (960., 640., 10., false),
        (1040., 800., 8., true),
    ] {
        let (handle, view) = stage.open_framed(cx, width, height);
        cx.update_window(handle, |_, window, cx| {
            theme::apply(theme::Preference::Light, window, cx);
            show(&view, report_fixture(Some(activity_fixture())), window, cx);
            let geometry = Geometry::new(window.viewport_size());
            assert_eq!(geometry.heat_cell(), cell, "cell size at {width}x{height}");
            assert_eq!(
                geometry.heat_scrolls(),
                scrolls,
                "scroll flag at {width}x{height}"
            );

            // 纯单画布无障碍合同：不生成逐格节点，容器仍读 53 周摘要句。
            assert_eq!(
                heat_cell_ids(window),
                0,
                "pure canvas heatmap must not emit per-cell nodes at {width}x{height}"
            );
            let map_node = window.find("overview-heatmap");
            assert_eq!(map_node.role(), Some(gpui_kit::Role::Group));
            assert_eq!(
                map_node.label(),
                Some(
                    "Last 53 weeks: Active days 5; Current streak 4 days; \
                     Longest streak 4 days; Busiest day 2026-11-04 · 20 requests"
                )
            );

            // 把热力图滚进视口以验证全部绘制出的 L0 与活跃格 quad。
            scroll_heatmap_into_view(&view, window, cx);

            let map = window.find("overview-heatmap").bounds();
            let weekdays = window.find("overview-heat-weekdays").bounds();
            let weeks = window.find("overview-heat-weeks").bounds();
            let grid = window.find("overview-heat-grid").bounds();
            assert_eq!(weekdays.left(), map.left());
            assert_eq!(weekdays.size.width, px(theme::HEATMAP_LABEL_WIDTH));
            assert_eq!(weeks.left(), weekdays.right());

            let step = cell + theme::HEATMAP_GAP;
            let expected_grid_w = 53. * cell + 52. * theme::HEATMAP_GAP;
            let expected_grid_h = 7. * cell + 6. * theme::HEATMAP_GAP;
            assert_eq!(grid.size.width, px(expected_grid_w));
            assert_eq!(grid.size.height, px(expected_grid_h));
            let offset_x = view.read(cx).heat_scroll.offset().x;
            let max_x = view.read(cx).heat_scroll.max_offset().x;
            assert_eq!(grid.left(), weeks.left() + offset_x);
            if scrolls {
                assert!(
                    max_x > px(0.),
                    "expected horizontal overflow at {width}x{height}"
                );
                assert_eq!(
                    offset_x, -max_x,
                    "initial render at {width}x{height} must reveal latest week"
                );
            } else {
                assert_eq!(
                    max_x,
                    px(0.),
                    "unexpected horizontal overflow at {width}x{height}"
                );
                assert_eq!(offset_x, px(0.));
            }

            // 所有 5 个活跃格精确绘制在 (weeks.left + offset_x + week*step, weeks.top + day*step)，且命中测试一致。
            let heat_model = view
                .read(cx)
                .read_model
                .as_ref()
                .and_then(|cached| cached.model.heat.as_ref())
                .unwrap_or_else(|| panic!("heat model"));
            for (id, week, day, level, detail) in FIXTURE_ACTIVE_CELLS {
                let expected_left = weeks.left() + offset_x + px(week as f32 * step);
                let expected_top = weeks.top() + px(day as f32 * step);
                let center = point(
                    expected_left + px(cell * 0.5),
                    expected_top + px(cell * 0.5),
                );
                assert_eq!(
                    activity::hit_heat_cell(&heat_model.cells, cell, grid, center)
                        .as_ref()
                        .map(|(_, text)| text.as_ref()),
                    Some(detail),
                    "{id} hit test at {width}x{height}"
                );
                if expected_left + px(cell) > weeks.left() && expected_left < weeks.right() {
                    assert!(
                        has_heat_quad_at(
                            window,
                            expected_left,
                            expected_top,
                            cell,
                            Some(theme::heat_level(level, ThemeMode::Light)),
                        ),
                        "missing painted active quad for {id} (L{level}) at {width}x{height}"
                    );
                }
            }

            // 未来占位格 (week=52, day=5/6) 不绘制任何色块。
            for future_day in [5_usize, 6] {
                let left = weeks.left() + offset_x + px(52. * step);
                let top = weeks.top() + px(future_day as f32 * step);
                assert!(
                    !has_heat_quad_at(window, left, top, cell, None),
                    "future cell (52, {future_day}) must not paint a quad at {width}x{height}"
                );
            }

            // L0 静态空格 (52, 0) 精确落位；非横滚视口下 364 个空格全部绘制。
            let l0_color = theme::heat_level(0, ThemeMode::Light);
            assert!(
                has_heat_quad_at(
                    window,
                    weeks.left() + offset_x + px(52. * step),
                    weeks.top(),
                    cell,
                    Some(l0_color),
                ),
                "missing painted L0 quad at (52, 0) for {width}x{height}"
            );
            if !scrolls {
                assert_eq!(
                    count_heat_quads_in_weeks(window, weeks, cell, l0_color),
                    364,
                    "expected all 364 empty L0 quads at {width}x{height}"
                );
                assert!(
                    has_heat_quad_at(
                        window,
                        weeks.left(),
                        weeks.top() + px(step),
                        cell,
                        Some(l0_color)
                    ),
                    "missing painted L0 quad at (0, 1) for {width}x{height}"
                );
            } else {
                // 1040 宽：初始露出最新一周（周 52 贴右缘，周 0 在左缘之外）。
                assert_eq!(grid.right(), weeks.right());
                assert!(grid.left() < weeks.left());

                // 横向滚回最旧一周：星期标签列原地不动，周 0 进入视口并画出 L0 与首周活跃格。
                view.update(cx, |this, cx| {
                    this.heat_scroll.set_offset(point(px(0.), px(0.)));
                    cx.notify();
                });
                window.render_frame(cx);

                assert_eq!(
                    window.find("overview-heat-weekdays").bounds(),
                    weekdays,
                    "weekday labels must remain pinned while heatmap scrolls horizontally"
                );
                assert_eq!(window.find("overview-heat-weeks").bounds(), weeks);
                assert_eq!(
                    window.find("overview-heat-grid").bounds().left(),
                    weeks.left()
                );
                assert!(
                    has_heat_quad_at(
                        window,
                        weeks.left(),
                        weeks.top(),
                        cell,
                        Some(theme::heat_level(1, ThemeMode::Light)),
                    ),
                    "missing painted active quad at (0, 0) after scrolling 1040x800 to week 0"
                );
                assert!(
                    has_heat_quad_at(
                        window,
                        weeks.left(),
                        weeks.top() + px(step),
                        cell,
                        Some(l0_color),
                    ),
                    "missing painted L0 quad at (0, 1) after scrolling 1040x800 to week 0"
                );
            }
            window.remove_window();
        })
        .unwrap_or_else(|e| panic!("heatmap geometry {width}x{height}: {e}"));
    }
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn heatmap_theme_switch_updates_canvas_and_active_quad_fills_immediately(cx: &mut TestAppContext) {
    use gpui_kit::component::ThemeMode;

    let stage = Stage::boot(cx);
    cx.update(theme::init);
    let (handle, view) = stage.open_framed(cx, 1280., 800.);
    cx.update_window(handle, |_, window, cx| {
        theme::apply(theme::Preference::Light, window, cx);
        show(&view, report_fixture(Some(activity_fixture())), window, cx);
        scroll_heatmap_into_view(&view, window, cx);
        assert_eq!(view.read(cx).model_build_count(), 1);

        let cell = 10.;
        let step = cell + theme::HEATMAP_GAP;
        let weeks = window.find("overview-heat-weeks").bounds();
        let light_l0 = theme::heat_level(0, ThemeMode::Light);
        let dark_l0 = theme::heat_level(0, ThemeMode::Dark);
        assert_ne!(light_l0, dark_l0);

        let assert_theme_quads =
            |window: &Window, active_mode: ThemeMode, other_mode: ThemeMode| {
                let active_l0 = theme::heat_level(0, active_mode);
                let stale_l0 = theme::heat_level(0, other_mode);
                assert_eq!(
                    count_heat_quads_in_weeks(window, weeks, cell, active_l0),
                    364,
                    "expected 364 canvas L0 quads in {active_mode:?}"
                );
                assert_eq!(
                    count_heat_quads_in_weeks(window, weeks, cell, stale_l0),
                    0,
                    "stale L0 quads from {other_mode:?} remained after switching to {active_mode:?}"
                );
                for (id, week, day, level, _) in FIXTURE_ACTIVE_CELLS {
                    let left = weeks.left() + px(week as f32 * step);
                    let top = weeks.top() + px(day as f32 * step);
                    assert!(
                        has_heat_quad_at(
                            window,
                            left,
                            top,
                            cell,
                            Some(theme::heat_level(level, active_mode)),
                        ),
                        "active cell {id} (L{level}) did not paint {active_mode:?} fill"
                    );
                }
            };

        assert_theme_quads(window, ThemeMode::Light, ThemeMode::Dark);

        // 切到深色主题：不重建读模型，L0 画布与所有活跃格色块立即切换。
        theme::apply(theme::Preference::Dark, window, cx);
        view.update(cx, |_, cx| cx.notify());
        window.render_frame(cx);
        assert_eq!(view.read(cx).model_build_count(), 1);
        assert_theme_quads(window, ThemeMode::Dark, ThemeMode::Light);

        // 切回浅色主题：再次即时恢复。
        theme::apply(theme::Preference::Light, window, cx);
        view.update(cx, |_, cx| cx.notify());
        window.render_frame(cx);
        assert_eq!(view.read(cx).model_build_count(), 1);
        assert_theme_quads(window, ThemeMode::Light, ThemeMode::Dark);

        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("heatmap theme switch: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn expanded_exact_table_wheel_isolates_scrollable_axis_from_page(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open_framed(cx, 1280., 800.);
    cx.update_window(handle, |_, window, cx| {
        // 30D 多日明细会超出精确值表 240px 最大高度，纵滚应只滚表内而不冒泡带动整页。
        let mut many_days = report_fixture(Some(activity_fixture()));
        many_days.window_days = 30;
        many_days.days = (1..=25)
            .map(|day| WorkbenchDay {
                label: format!("10-{day:02}"),
                claude: 3,
                codex: 2,
                antigravity: 1,
                opencode: 1,
            })
            .collect();
        show(&view, many_days, window, cx);
        window.click("overview-exact-toggle", cx);
        window.render_frame(cx);
        assert!(
            view.read(cx).exact_scroll.max_offset().y > px(0.),
            "30D exact table must overflow vertically"
        );
        let root_bounds = window.find("overview-root").bounds();
        let table_bounds = window.find("overview-exact-table").bounds();
        if table_bounds.bottom() > root_bounds.bottom() {
            let needed = table_bounds.bottom() - root_bounds.bottom() + px(16.);
            view.update(cx, |this, cx| {
                this.scroll.set_offset(point(px(0.), -needed));
                cx.notify();
            });
            window.render_frame(cx);
        }
        let table_visible = window.find("overview-exact-table").bounds();
        let root_now = window.find("overview-root").bounds();
        let target = point(
            table_visible.center().x,
            table_visible
                .center()
                .y
                .clamp(root_now.top() + px(8.), root_now.bottom() - px(8.)),
        );
        let page_y_before = view.read(cx).scroll.offset().y;
        dispatch_wheel(
            window,
            target,
            gpui_kit::ScrollDelta::Lines(point(0., -3.)),
            cx,
        );
        window.render_frame(cx);
        assert!(
            view.read(cx).exact_scroll.offset().y < px(0.),
            "vertical wheel over overflowing exact table must scroll table"
        );
        assert_eq!(
            view.read(cx).scroll.offset().y,
            page_y_before,
            "vertical wheel over overflowing exact table must not double-scroll overview-root"
        );

        // 非溢出（短列表）精确值表上纵滚时，应继续滚动外层整页。
        show(&view, report_fixture(Some(activity_fixture())), window, cx);
        view.update(cx, |this, cx| {
            this.scroll.set_offset(Default::default());
            this.exact_scroll.set_offset(Default::default());
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(
            view.read(cx).exact_scroll.max_offset().y,
            px(0.),
            "short 7D exact table should not overflow vertically"
        );
        let root_short = window.find("overview-root").bounds();
        let short_bounds = window.find("overview-exact-table").bounds();
        if short_bounds.bottom() > root_short.bottom() {
            let needed = short_bounds.bottom() - root_short.bottom() + px(16.);
            view.update(cx, |this, cx| {
                this.scroll.set_offset(point(px(0.), -needed));
                cx.notify();
            });
            window.render_frame(cx);
        }
        let short_table = window.find("overview-exact-table").bounds();
        let root_short_now = window.find("overview-root").bounds();
        let target_short = point(
            short_table.center().x,
            short_table
                .center()
                .y
                .clamp(root_short_now.top() + px(8.), root_short_now.bottom() - px(8.)),
        );
        let page_y_short = view.read(cx).scroll.offset().y;
        dispatch_wheel(
            window,
            target_short,
            gpui_kit::ScrollDelta::Lines(point(0., -3.)),
            cx,
        );
        window.render_frame(cx);
        assert!(
            view.read(cx).scroll.offset().y < page_y_short,
            "vertical wheel over non-overflowing exact table should scroll overview-root: before={page_y_short:?} after={:?} target={target_short:?} root={root_short_now:?}",
            view.read(cx).scroll.offset().y
        );
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("exact table wheel isolation: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn active_heatmap_cell_hover_paints_tooltip_while_empty_cell_does_not(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    cx.update(theme::init);
    let (handle, view) = stage.open_framed(cx, 1280., 800.);
    let (empty_center, active_center) = cx
        .update_window(handle, |_, window, cx| {
            theme::apply(theme::Preference::Light, window, cx);
            show(&view, report_fixture(Some(activity_fixture())), window, cx);
            scroll_heatmap_into_view(&view, window, cx);
            let cell = 10.;
            let step = cell + theme::HEATMAP_GAP;
            let weeks = window.find("overview-heat-weeks").bounds();
            let empty_center = point(
                weeks.left() + px(52. * step + cell * 0.5),
                weeks.top() + px(cell * 0.5),
            );
            let active_center = point(
                weeks.left() + px(52. * step + cell * 0.5),
                weeks.top() + px(4. * step + cell * 0.5),
            );
            (empty_center, active_center)
        })
        .unwrap_or_else(|e| panic!("heatmap tooltip setup: {e}"));

    // 悬停在合并绘制的 L0 空格上不会触发 tooltip 弹层。
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_event(
            gpui_kit::PlatformInput::MouseMove(gpui_kit::MouseMoveEvent {
                position: empty_center,
                pressed_button: None,
                modifiers: gpui_kit::Modifiers::default(),
            }),
            cx,
        );
        window.render_frame(cx);
    })
    .unwrap_or_else(|e| panic!("hover empty cell: {e}"));
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(800));
    cx.run_until_parked();
    let empty_popover_count = cx
        .update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let popover = gpui_kit::Background::from(cx.theme().popover);
            window
                .painted_quads()
                .into_iter()
                .filter(|quad| quad.background == popover)
                .count()
        })
        .unwrap_or_else(|e| panic!("empty tooltip check: {e}"));

    // 悬停在有记录的活跃热力格上会延迟弹出 Tooltip 弹层。
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_event(
            gpui_kit::PlatformInput::MouseMove(gpui_kit::MouseMoveEvent {
                position: active_center,
                pressed_button: None,
                modifiers: gpui_kit::Modifiers::default(),
            }),
            cx,
        );
        window.render_frame(cx);
    })
    .unwrap_or_else(|e| panic!("hover active cell: {e}"));
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(800));
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let popover = gpui_kit::Background::from(cx.theme().popover);
        let active_popover_count = window
            .painted_quads()
            .into_iter()
            .filter(|quad| quad.background == popover)
            .count();
        assert!(
            active_popover_count > empty_popover_count,
            "hovering active heatmap cell must paint tooltip popover: active={active_popover_count}, empty={empty_popover_count}"
        );
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("active tooltip check: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn daily_chart_canvas_hover_hits_segment_and_day_and_updates_theme_colors(cx: &mut TestAppContext) {
    use gpui_kit::component::ThemeMode;

    let stage = Stage::boot(cx);
    cx.update(theme::init);
    let (handle, view) = stage.open_framed(cx, 1280., 800.);
    let (segment_pos, day_top_pos, quiet_day_pos) = cx
        .update_window(handle, |_, window, cx| {
            theme::apply(theme::Preference::Light, window, cx);
            let mut report = report_fixture(Some(activity_fixture()));
            report.days = vec![
                WorkbenchDay {
                    label: "11-04".into(),
                    claude: 20,
                    codex: 10,
                    antigravity: 0,
                    opencode: 0,
                },
                WorkbenchDay {
                    label: "11-05".into(),
                    claude: 0,
                    codex: 0,
                    antigravity: 0,
                    opencode: 0,
                },
            ];
            show(&view, report, window, cx);
            let bars = window.find("overview-chart-bars").bounds();
            let chart_model = &view
                .read(cx)
                .read_model
                .as_ref()
                .unwrap_or_else(|| panic!("chart model"))
                .model
                .chart;
            let col0_x = bars.left() + bars.size.width * 0.25;
            let col1_x = bars.left() + bars.size.width * 0.75;
            // 底段是 Claude Code（20/30 高度），顶部空白区位于整日柱上方（11-04 满高，测试 11-05 空列与 11-04 底段）。
            let segment_pos = point(col0_x, bars.bottom() - px(10.));
            let day_top_pos = point(col0_x, bars.top() + px(10.));
            let quiet_day_pos = point(col1_x, bars.center().y);

            let seg_hit = chart::hit_daily_chart(
                &chart_model.days,
                chart_model.compact_gap,
                bars,
                segment_pos,
            );
            assert_eq!(
                seg_hit.as_ref().map(|(_, text)| text.as_ref()),
                Some("11-04 · Claude Code: 20 requests")
            );
            let top_seg_hit = chart::hit_daily_chart(
                &chart_model.days,
                chart_model.compact_gap,
                bars,
                day_top_pos,
            );
            assert_eq!(
                top_seg_hit.as_ref().map(|(_, text)| text.as_ref()),
                Some("11-04 · Codex: 10 requests")
            );
            let quiet_hit = chart::hit_daily_chart(
                &chart_model.days,
                chart_model.compact_gap,
                bars,
                quiet_day_pos,
            );
            assert_eq!(
                quiet_hit.as_ref().map(|(_, text)| text.as_ref()),
                Some("11-05 · 0 requests")
            );

            // 主题切换不重建读模型，并立即更新画布中绘制的系列色块。
            let light_claude =
                gpui_kit::Background::from(theme::chart_series("claude", ThemeMode::Light));
            let dark_claude =
                gpui_kit::Background::from(theme::chart_series("claude", ThemeMode::Dark));
            assert!(
                window
                    .painted_quads()
                    .into_iter()
                    .any(|q| q.background == light_claude),
                "expected Light claude series quad in daily chart canvas"
            );
            theme::apply(theme::Preference::Dark, window, cx);
            view.update(cx, |_, cx| cx.notify());
            window.render_frame(cx);
            assert_eq!(view.read(cx).model_build_count(), 1);
            assert!(
                window
                    .painted_quads()
                    .into_iter()
                    .any(|q| q.background == dark_claude),
                "expected Dark claude series quad after theme switch"
            );
            theme::apply(theme::Preference::Light, window, cx);
            view.update(cx, |_, cx| cx.notify());
            window.render_frame(cx);
            (segment_pos, day_top_pos, quiet_day_pos)
        })
        .unwrap_or_else(|e| panic!("chart canvas setup: {e}"));

    // 悬停到逐日图柱段并在 500ms 后弹出真实 Tooltip 弹层，滚轮触发时自动关闭。
    let _ = (day_top_pos, quiet_day_pos);
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_event(
            gpui_kit::PlatformInput::MouseMove(gpui_kit::MouseMoveEvent {
                position: segment_pos,
                pressed_button: None,
                modifiers: gpui_kit::Modifiers::default(),
            }),
            cx,
        );
        window.render_frame(cx);
    })
    .unwrap_or_else(|e| panic!("hover chart segment: {e}"));
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(800));
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let popover = gpui_kit::Background::from(cx.theme().popover);
        let visible_popovers = window
            .painted_quads()
            .into_iter()
            .filter(|quad| quad.background == popover)
            .count();
        assert!(
            visible_popovers > 0,
            "hovering daily chart canvas segment must paint tooltip popover"
        );
        dispatch_wheel(
            window,
            segment_pos,
            gpui_kit::ScrollDelta::Lines(point(0., -1.)),
            cx,
        );
        window.render_frame(cx);
        let after_wheel_popovers = window
            .painted_quads()
            .into_iter()
            .filter(|quad| quad.background == popover)
            .count();
        assert_eq!(
            after_wheel_popovers, 0,
            "wheel scroll must dismiss active chart canvas tooltip"
        );
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("chart tooltip check: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn virtualized_exact_table_mounts_only_visible_rows_for_90d(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open_framed(cx, 1280., 800.);
    cx.update_window(handle, |_, window, cx| {
        let start =
            chrono::NaiveDate::from_ymd_opt(2026, 8, 1).unwrap_or_else(|| panic!("fixture date"));
        let mut report = report_fixture(Some(activity_fixture()));
        report.window_days = 90;
        report.days = (0..90)
            .map(|index| WorkbenchDay {
                label: (start + chrono::Duration::days(i64::from(index)))
                    .format("%m-%d")
                    .to_string(),
                claude: 4,
                codex: 3,
                antigravity: 2,
                opencode: 1,
            })
            .collect();
        show(&view, report, window, cx);
        window.click("overview-exact-toggle", cx);
        window.render_frame(cx);
        let mounted_exact_rows = gpui_kit::base::test_support::snapshots(window)
            .iter()
            .filter(|node| {
                node.path().last().is_some_and(|id| {
                    let name = id.to_string();
                    name.starts_with("overview-exact-")
                        && name != "overview-exact-toggle"
                        && name != "overview-exact-table"
                        && name != "overview-exact-rows"
                })
            })
            .count();
        assert!(
            mounted_exact_rows > 0 && mounted_exact_rows <= 12,
            "expected virtualized 90D exact table to mount only visible rows (1..=12), got {mounted_exact_rows}"
        );
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("exact virtualization check: {e}"));
    stage.owner.shutdown();
}
