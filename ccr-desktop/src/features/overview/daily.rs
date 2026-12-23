//! Daily request chart read model: which sources get their own series, the axis
//! scale, and the exact-value rows.
//!
//! 可见来源的选择、堆叠顺序与“其他”的合并只在 [`select_series`] 决定；柱子、图例、悬停提示和
//! 精确数值表都从 [`PlotModel::series`] 读取，不各自再判断一次。
use super::{compact_count, grouped, platform_title};
use crate::{
    locales::Language,
    runtime::insights::{WorkbenchPlatform, WorkbenchReport},
    theme,
};
use gpui_kit::SharedString;
use std::sync::Arc;

/// 单独显示的来源上限，其余合并为“其他”。
const SERIES_LIMIT: usize = 4;
/// 合并系列的 id；它没有平台色，`theme::chart_series` 给出中性灰。
pub(super) const OTHER_SOURCE: &str = "other";
/// 刻度间隔数的上限。
const SCALE_INTERVALS: i64 = 5;

/// One stacked series with its requests for every day of the range.
pub(super) struct ChartSeries {
    pub(super) source: SharedString,
    pub(super) title: SharedString,
    pub(super) daily: Vec<i64>,
}

/// One calendar day of the range, recorded or not.
pub(super) struct ChartDay {
    pub(super) label: SharedString,
    pub(super) total: i64,
    pub(super) detail: SharedString,
    /// 与 [`PlotModel::series`] 一一对应的悬停文字。
    pub(super) segments: Vec<SharedString>,
}

/// Axis scale from zero to a rounded top, with evenly spaced whole-number ticks.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct ChartScale {
    pub(super) top: i64,
    pub(super) ticks: Vec<(i64, SharedString)>,
}

impl ChartScale {
    /// 间隔取 1、2、5 × 10ⁿ 中能用不超过五段覆盖 `max` 的最小值，刻度因此总是整数。
    pub(super) fn new(max: i64) -> Self {
        if max <= 0 {
            return Self {
                top: 1,
                ticks: vec![(0, "0".into())],
            };
        }
        let mut unit = 1_i64;
        let step = loop {
            let fits = [1, 2, 5]
                .into_iter()
                .map(|factor| unit.saturating_mul(factor))
                .find(|step| step.saturating_mul(SCALE_INTERVALS) >= max);
            match fits {
                Some(step) => break step,
                None => unit = unit.saturating_mul(10),
            }
        };
        let intervals = (max - 1) / step + 1;
        let top = step.saturating_mul(intervals);
        // 刻度值最多两位有效数字，缩写后仍是准确值。
        let label = |value: i64| {
            if top >= 10_000 {
                compact_count(value).replace(".0", "")
            } else {
                grouped(value)
            }
        };
        Self {
            top,
            ticks: (0..=intervals)
                .map(|index| step.saturating_mul(index))
                .map(|value| (value, label(value).into()))
                .collect(),
        }
    }
}

/// Everything the plot draws; sizes are decided when it is painted.
pub(super) struct PlotModel {
    /// 自下而上的堆叠顺序，也是图例与表格列的顺序。
    pub(super) series: Vec<ChartSeries>,
    pub(super) days: Vec<ChartDay>,
    pub(super) scale: ChartScale,
}

/// A displayed exact-value row index into `WorkbenchReport::days`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ExactRow {
    Day(usize),
    /// 连续全零日（含单日），`first` 更早、`last` 更晚。
    Quiet {
        first: usize,
        last: usize,
    },
}

/// Preformatted exact-value row ready for table rendering and accessibility labels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ExactRowModel {
    Day {
        id: SharedString,
        description: SharedString,
        /// 日期、各系列、合计；与表头列数一致。
        cells: Vec<SharedString>,
    },
    Quiet {
        id: SharedString,
        description: SharedString,
    },
}

impl ExactRowModel {
    /// 由日期组成的稳定 id，与语言和行号无关。
    pub(super) fn id(&self) -> &SharedString {
        match self {
            Self::Day { id, .. } | Self::Quiet { id, .. } => id,
        }
    }
}

/// Precomputed daily chart, coverage note, and folded exact-value table rows.
pub(super) struct DailyChartModel {
    /// 有记录的天数少于范围天数时才有。
    pub(super) coverage: Option<SharedString>,
    pub(super) plot: Arc<PlotModel>,
    /// 绘图区作为一张图的无障碍名称：范围与合计，逐日数值在精确数值表里。
    pub(super) plot_label: SharedString,
    pub(super) exact_rows: Arc<[ExactRowModel]>,
}

/// 请求最多的四个有平台色的来源按固定顺序排列，其余来源（包括没有平台色的）合并为“其他”。
/// 图表只画请求数：只有 Token 的来源画不出柱子，留在平台对比里，不占系列。
fn select_series(
    platforms: &[WorkbenchPlatform],
    days: usize,
    language: Language,
) -> Vec<ChartSeries> {
    let daily = |platform: &WorkbenchPlatform| -> Vec<i64> {
        (0..days)
            .map(|day| platform.requests_by_day.get(day).copied().unwrap_or(0))
            .collect()
    };
    let mut shown: Vec<(usize, &WorkbenchPlatform)> = platforms
        .iter()
        .filter(|platform| platform.requests > 0)
        .filter_map(|platform| {
            let order = theme::PLATFORM_ORDER
                .iter()
                .position(|id| *id == platform.id)?;
            Some((order, platform))
        })
        .collect();
    shown.sort_by_key(|(order, platform)| (std::cmp::Reverse(platform.requests), *order));
    shown.truncate(SERIES_LIMIT);
    shown.sort_by_key(|(order, _)| *order);

    let mut other = vec![0; days];
    for platform in platforms {
        if shown.iter().all(|(_, visible)| visible.id != platform.id) {
            for (sum, value) in other.iter_mut().zip(daily(platform)) {
                *sum += value;
            }
        }
    }
    let mut series: Vec<_> = shown
        .into_iter()
        .map(|(_, platform)| ChartSeries {
            source: platform.id.clone().into(),
            title: platform_title(&platform.id).into(),
            daily: daily(platform),
        })
        .collect();
    if other.iter().any(|value| *value > 0) {
        series.push(ChartSeries {
            source: OTHER_SOURCE.into(),
            title: language.pick("Other", "其他").into(),
            daily: other,
        });
    }
    series
}

/// Newest-first rows with every run of all-zero days folded into one row.
pub(super) fn exact_rows(totals: &[i64]) -> Vec<ExactRow> {
    let mut rows = Vec::new();
    let mut index = totals.len();
    while index > 0 {
        index -= 1;
        if totals[index] > 0 {
            rows.push(ExactRow::Day(index));
            continue;
        }
        let last = index;
        while index > 0 && totals[index - 1] == 0 {
            index -= 1;
        }
        rows.push(ExactRow::Quiet { first: index, last });
    }
    rows
}

/// Label of the row and column that add up every charted series.
pub(super) fn total_title(language: Language) -> &'static str {
    language.pick("Chart total", "图中合计")
}

/// Preformats every exact-value row (active days and folded quiet runs) for one language.
fn build_exact_rows(plot: &PlotModel, language: Language) -> Vec<ExactRowModel> {
    let zh = language == Language::Chinese;
    let days = &plot.days;
    let totals: Vec<i64> = days.iter().map(|day| day.total).collect();
    let day_row = |index: usize| {
        let day = &days[index];
        let mut description = format!("{}: ", day.label);
        let mut cells = vec![day.label.clone()];
        for series in &plot.series {
            let value = grouped(series.daily[index]);
            description.push_str(&format!("{} {value}; ", series.title));
            cells.push(value.into());
        }
        let total = grouped(day.total);
        description.push_str(&format!("{} {total}", total_title(language)));
        cells.push(total.into());
        ExactRowModel::Day {
            id: format!("overview-exact-{}", day.label).into(),
            description: description.into(),
            cells,
        }
    };
    exact_rows(&totals)
        .into_iter()
        .map(|row| match row {
            ExactRow::Day(index) => day_row(index),
            ExactRow::Quiet { first, last } => {
                let (start, end) = (&days[first].label, &days[last].label);
                let count = last - first + 1;
                let description = match (count, zh) {
                    (1, true) => format!("{start} · 无记录"),
                    (1, false) => format!("{start} · no records"),
                    (_, true) => format!("{start} – {end} · {count} 日无记录"),
                    (_, false) => format!("{start} – {end} · no records ({count} days)"),
                };
                ExactRowModel::Quiet {
                    id: format!("overview-exact-quiet-{start}").into(),
                    description: description.into(),
                }
            }
        })
        .collect()
}

fn plot_label(plot: &PlotModel, language: Language) -> SharedString {
    let total = grouped(plot.days.iter().map(|day| day.total).sum());
    let (Some(first), Some(last)) = (plot.days.first(), plot.days.last()) else {
        return language.pick("Stacked bars", "堆叠柱状图").into();
    };
    if language == Language::Chinese {
        format!(
            "堆叠柱状图 · {} 至 {} · 图中合计 {total} 次请求",
            first.label, last.label
        )
    } else {
        format!(
            "Stacked bars · {} to {} · chart total {total} requests",
            first.label, last.label
        )
    }
    .into()
}

pub(super) fn build(report: &WorkbenchReport, language: Language) -> DailyChartModel {
    let zh = language == Language::Chinese;
    let series = select_series(&report.platforms, report.days.len(), language);
    let requests = language.pick("requests", "请求");
    let days: Vec<ChartDay> = report
        .days
        .iter()
        .enumerate()
        .map(|(index, label)| {
            let total = series.iter().map(|series| series.daily[index]).sum();
            ChartDay {
                label: label.clone().into(),
                total,
                detail: format!("{label} · {} {requests}", grouped(total)).into(),
                segments: series
                    .iter()
                    .map(|series| {
                        let value = grouped(series.daily[index]);
                        format!("{label} · {}: {value} {requests}", series.title).into()
                    })
                    .collect(),
            }
        })
        .collect();
    let recorded = days.iter().filter(|day| day.total > 0).count();
    // 只陈述有几天有记录：空白可能是没有用量，也可能是尚未导入，不推断原因。
    let coverage = (recorded < days.len()).then(|| {
        if zh {
            format!("{} 天中 {recorded} 天有记录", days.len())
        } else {
            format!("Records on {recorded} of {} days", days.len())
        }
        .into()
    });
    let plot = PlotModel {
        scale: ChartScale::new(days.iter().map(|day| day.total).max().unwrap_or(0)),
        series,
        days,
    };
    DailyChartModel {
        coverage,
        plot_label: plot_label(&plot, language),
        exact_rows: build_exact_rows(&plot, language).into(),
        plot: Arc::new(plot),
    }
}
