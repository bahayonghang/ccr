//! Pure precomputed read model for Overview, built once per `(report_revision, Language)`.
//!
//! 所有字符串格式化、日期解析、四分位计算、连续天数、精确值行折叠与榜单筛选都在
//! 本模块一次完成；`render()` 只克隆引用计数的 `SharedString` 并在绘制期按当前主题
//! 模式动态取色，保证滚动零重算且浅/深色主题即时切换。
use super::{compact_count, grouped, platform_title};
use crate::{
    features::{
        usage_copy::{self, ChangeCopy, ChangeOutcome},
        workbench::{self, format_recorded_cost},
    },
    locales::Language,
    runtime::insights::{SessionScope, WorkbenchDay, WorkbenchPlatform, WorkbenchReport},
    theme,
};
use ccr_app::{runtime::Platform, usage::home::HomeInsightsSnapshot};
use ccr_usage::{RecordedCost, UsagePeriodSummary};
use chrono::NaiveDate;
use gpui_kit::SharedString;
use std::collections::BTreeMap;
use std::sync::Arc;

pub(super) const HEAT_WEEKS: usize = 53;
pub(super) const HEAT_DAYS: usize = 7;

const SERIES: [&str; 4] = ["claude", "codex", "antigravity", "opencode"];
const LEADER_LIMIT: usize = 8;

#[inline]
fn is_zh(language: Language) -> bool {
    language == Language::Chinese
}

#[inline]
fn pick(language: Language, en: &'static str, zh: &'static str) -> &'static str {
    language.pick(en, zh)
}

/// Static display name for chart series identifiers (all four are known).
fn series_title(id: &'static str) -> &'static str {
    match id {
        "claude" => "Claude Code",
        "codex" => "Codex",
        "antigravity" => "Antigravity",
        "opencode" => "OpenCode",
        other => other,
    }
}

/// Complete localized read model derived from one [`WorkbenchReport`].
pub(super) struct OverviewReadModel {
    pub(super) header: HeaderModel,
    pub(super) kpis: KpiBandModel,
    pub(super) platforms: PlatformListModel,
    pub(super) chart: DailyChartModel,
    pub(super) heat: Option<HeatModel>,
    pub(super) source: DataSourceModel,
    pub(super) insights: Option<InsightsModel>,
}

impl OverviewReadModel {
    /// Builds all report-derived projections once for the given report, language, and timezone label.
    pub(super) fn build(report: &WorkbenchReport, language: Language, zone: &'static str) -> Self {
        let header = build_header(report, language, zone);
        let kpis = KpiBandModel::build(report, language);
        let platforms = build_platforms(report, language);
        let chart = build_daily_chart(report, language);
        let heat = report
            .activity
            .as_ref()
            .and_then(|activity| HeatModel::build(activity, language));
        let source = build_data_source(report, language, zone);
        let insights = report
            .activity
            .as_ref()
            .map(|activity| InsightsModel::build(activity, language));
        Self {
            header,
            kpis,
            platforms,
            chart,
            heat,
            source,
            insights,
        }
    }
}

/// Precomputed header status and sync freshness copy.
pub(super) struct HeaderModel {
    pub(super) window_status: SharedString,
    pub(super) loading_status: SharedString,
    pub(super) last_report_prefix: &'static str,
    pub(super) sync_line: SharedString,
    pub(super) stale: bool,
    pub(super) sync_description: SharedString,
}

fn build_header(report: &WorkbenchReport, language: Language, zone: &'static str) -> HeaderModel {
    let zh = is_zh(language);
    let window_status: SharedString = if zh {
        format!(
            "本机用量 · 截至 {}{zone} 的 {} 日",
            report.as_of, report.window_days
        )
    } else {
        format!(
            "Local usage · {} days ending {}{zone}",
            report.window_days, report.as_of
        )
    }
    .into();
    let last_report_prefix = pick(language, "Last report:", "上次报告：");
    let loading_status: SharedString = format!(
        "{} · {last_report_prefix} {window_status}",
        pick(language, "Reading local usage…", "正在读取本机用量…")
    )
    .into();
    let sync_line = build_sync_line(report, language, zone);
    let stale = report.freshness.stale;
    let sync_description = if stale && report.freshness.local.is_some() {
        format!(
            "{sync_line}{}",
            pick(
                language,
                ". Newer usage may be missing until a sync succeeds",
                "。同步成功前，较新的用量可能缺失"
            )
        )
        .into()
    } else {
        sync_line.clone()
    };
    HeaderModel {
        window_status,
        loading_status,
        last_report_prefix,
        sync_line,
        stale,
        sync_description,
    }
}

fn build_sync_line(
    report: &WorkbenchReport,
    language: Language,
    zone: &'static str,
) -> SharedString {
    match (&report.freshness.local, &report.last_sync_at) {
        (Some(local), _) if is_zh(language) => {
            format!("上次成功同步（任意来源）{local}{zone}").into()
        }
        (Some(local), _) => format!("Last successful sync (any source) {local}{zone}").into(),
        (None, Some(_)) => SharedString::new_static(pick(
            language,
            "Sync time unreadable (any source)",
            "同步时间不可读（任意来源）",
        )),
        (None, None) => SharedString::new_static(pick(
            language,
            "No successful sync recorded (any source)",
            "未记录成功同步（任意来源）",
        )),
    }
}

/// Precomputed KPI cell data (theme colors stay dynamic at render time).
pub(super) struct KpiCellModel {
    pub(super) id: &'static str,
    pub(super) label: &'static str,
    /// Exact value with its label.
    pub(super) description: SharedString,
    /// Exact value plus derived readings, for the tooltip.
    pub(super) detail: SharedString,
    pub(super) reading: SharedString,
    /// The reading is a word such as “未索引”, not a number.
    pub(super) is_state: bool,
    pub(super) note: KpiNoteModel,
}

/// 读数下方的一行说明：统计范围、状态原因，或与上一周期的对比。
pub(super) struct KpiNoteModel {
    pub(super) id: SharedString,
    pub(super) text: SharedString,
    pub(super) change: Option<KpiChangeModel>,
    pub(super) description: SharedString,
}

/// 百分比变化；方向只用符号表达，不带好坏含义。
pub(super) struct KpiChangeModel {
    pub(super) direction: Option<KpiDirection>,
    pub(super) amount: SharedString,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum KpiDirection {
    Up,
    Down,
}

impl KpiNoteModel {
    fn text(id: &str, label: &str, text: SharedString) -> Self {
        Self {
            id: format!("{id}-note").into(),
            description: format!("{label} · {text}").into(),
            text,
            change: None,
        }
    }

    /// `change` 只在读到上一周期时求值；读不到时写原因，不出现百分比。
    fn comparison(
        id: &str,
        label: &str,
        report: &WorkbenchReport,
        language: Language,
        change: impl FnOnce(&UsagePeriodSummary) -> ChangeCopy,
    ) -> Self {
        let change = match usage_copy::previous_summary(&report.comparison.previous, language) {
            Ok(previous) => change(previous),
            Err(reason) => return Self::text(id, label, reason.into()),
        };
        let (direction, amount) = match &change.outcome {
            ChangeOutcome::Up(amount) => (Some(KpiDirection::Up), amount.clone()),
            ChangeOutcome::Down(amount) => (Some(KpiDirection::Down), amount.clone()),
            ChangeOutcome::Unchanged => (None, change.text()),
            ChangeOutcome::Incomparable(reason) => {
                return Self {
                    description: format!("{label} · {}", change.description()).into(),
                    ..Self::text(id, label, (*reason).into())
                };
            }
        };
        let period = if is_zh(language) {
            format!("较前 {} 天", report.window_days)
        } else {
            format!("vs previous {} days", report.window_days)
        };
        Self {
            id: format!("{id}-note").into(),
            description: format!("{label} · {period} · {}", change.description()).into(),
            text: period.into(),
            change: Some(KpiChangeModel {
                direction,
                amount: amount.into(),
            }),
        }
    }
}

/// Precomputed four-reading KPI band.
pub(super) struct KpiBandModel {
    pub(super) cost: KpiCellModel,
    pub(super) requests: KpiCellModel,
    pub(super) tokens: KpiCellModel,
    pub(super) sessions: KpiCellModel,
}

impl KpiBandModel {
    pub(super) fn build(report: &WorkbenchReport, language: Language) -> Self {
        let span: SharedString = if is_zh(language) {
            format!("{} 日", report.window_days)
        } else {
            format!("{} days", report.window_days)
        }
        .into();
        Self {
            cost: build_cost_kpi(report, &span, language),
            requests: build_count_kpi(
                "overview-total-requests",
                pick(language, "Requests", "请求"),
                report,
                &span,
                language,
                report.requests,
                |previous| previous.requests,
            ),
            tokens: build_count_kpi(
                "overview-total-tokens",
                pick(language, "Tokens", "Token"),
                report,
                &span,
                language,
                report.tokens,
                |previous| previous.tokens,
            ),
            sessions: build_session_kpi(report, span, language),
        }
    }
}

/// 派生值（日均 = 总量 ÷ 窗口天数）必须带“日均 / avg”标签，只出现在 tooltip。
fn daily_average(span: &str, value: &str, language: Language) -> String {
    if is_zh(language) {
        format!("{span} · 日均 {value}")
    } else {
        format!("{span} · avg {value}/day")
    }
}

fn build_cost_kpi(report: &WorkbenchReport, span: &str, language: Language) -> KpiCellModel {
    let id = "overview-total-cost";
    let label = pick(language, "Recorded cost", "记录费用");
    let coverage = usage_copy::cost_coverage(report.recorded_cost, language);
    let amount = match report.recorded_cost {
        RecordedCost::Unavailable => None,
        RecordedCost::Partial(amount)
        | RecordedCost::Mixed(amount)
        | RecordedCost::Known(amount) => Some(amount),
    };
    let (reading, description, detail) = match amount {
        Some(amount) => {
            let daily = format_recorded_cost(amount / f64::from(report.window_days.max(1)));
            let description = format!("{label}: USD {amount}");
            let detail = format!(
                "{description} · {coverage} · {}",
                daily_average(span, &daily, language)
            );
            (format_recorded_cost(amount).into(), description, detail)
        }
        None => {
            let description = format!("{label}: {coverage}");
            let state = pick(language, "Unavailable", "不可用");
            (
                SharedString::new_static(state),
                description.clone(),
                description,
            )
        }
    };
    KpiCellModel {
        id,
        label,
        description: description.into(),
        detail: detail.into(),
        reading,
        is_state: amount.is_none(),
        note: KpiNoteModel::comparison(id, label, report, language, |previous| {
            ChangeCopy::cost(report.recorded_cost, previous.recorded_cost, language)
        }),
    }
}

fn build_count_kpi(
    id: &'static str,
    label: &'static str,
    report: &WorkbenchReport,
    span: &str,
    language: Language,
    value: i64,
    previous: fn(&UsagePeriodSummary) -> i64,
) -> KpiCellModel {
    let description = format!("{label}: {}", grouped(value));
    let average = format_average(value as f64 / f64::from(report.window_days.max(1)));
    KpiCellModel {
        id,
        label,
        detail: format!(
            "{description} · {}",
            daily_average(span, &average, language)
        )
        .into(),
        description: description.into(),
        reading: compact_count(value).into(),
        is_state: false,
        note: KpiNoteModel::comparison(id, label, report, language, |summary| {
            ChangeCopy::count(value, previous(summary), language)
        }),
    }
}

/// 会话只写所选范围的数量；没有周期对比。
fn build_session_kpi(
    report: &WorkbenchReport,
    span: SharedString,
    language: Language,
) -> KpiCellModel {
    let id = "overview-total-sessions";
    let label = pick(language, "Sessions", "会话");
    let count = report
        .session_count
        .filter(|_| report.session_scope == SessionScope::Window);
    let (reading, description, note): (SharedString, String, SharedString) = match count {
        Some(count) => {
            let title = if is_zh(language) {
                format!("{label} · {} 日", report.window_days)
            } else {
                format!("{label} · {}D", report.window_days)
            };
            (
                compact_count(count).into(),
                format!("{title}: {}", grouped(count)),
                span,
            )
        }
        None => {
            let (state, reason) = if report.session_scope == SessionScope::Unindexed {
                (
                    pick(language, "Unindexed", "未索引"),
                    pick(language, "Archive not indexed", "归档未索引"),
                )
            } else {
                (
                    pick(language, "Unavailable", "不可用"),
                    pick(language, "Session count unavailable", "会话数不可用"),
                )
            };
            (state.into(), format!("{label}: {reason}"), reason.into())
        }
    };
    let description: SharedString = description.into();
    KpiCellModel {
        id,
        label,
        detail: description.clone(),
        description,
        reading,
        is_state: count.is_none(),
        note: KpiNoteModel::text(id, label, note),
    }
}

/// Labelled derived averages: compact from 1K, whole numbers from 10, one decimal below.
pub(super) fn format_average(value: f64) -> String {
    if value >= 1_000. {
        compact_count(value.round() as i64)
    } else if value >= 10. {
        format!("{value:.0}")
    } else {
        format!("{value:.1}")
    }
}

/// 有工作台的平台，按侧栏顺序。只要有记录就单独成行。
const WORKBENCH_PLATFORMS: [Platform; 5] = [
    Platform::Claude,
    Platform::Codex,
    Platform::Grok,
    Platform::Gemini,
    Platform::OpenCode,
];
/// 平台行上限；合计行与“没有记录”说明不占名额。
const PLATFORM_ROW_LIMIT: usize = 6;

fn workbench_platform(source: &str) -> Option<Platform> {
    WORKBENCH_PLATFORMS
        .into_iter()
        .find(|platform| workbench::source(*platform).is_some_and(|kind| kind.as_str() == source))
}

/// Requests and share of one comparison row, plus its full accessible name.
pub(super) struct PlatformReadingModel {
    pub(super) requests: SharedString,
    pub(super) share: SharedString,
    pub(super) description: SharedString,
}

impl PlatformReadingModel {
    fn new(name: &str, requests: i64, total: i64, language: Language) -> Self {
        let share = share_text(requests, total);
        let description = if is_zh(language) {
            format!("{name} · {} 次请求 · 占比 {share}", grouped(requests))
        } else {
            format!(
                "{name} · {} requests · {share} of requests",
                grouped(requests)
            )
        };
        Self {
            requests: count_reading(requests).into(),
            share: share.into(),
            description: description.into(),
        }
    }
}

/// One listed source. `daily` keeps raw values: bar heights depend on the painted size.
pub(super) struct PlatformRowModel {
    pub(super) id: SharedString,
    pub(super) trend_id: SharedString,
    pub(super) source: SharedString,
    pub(super) title: SharedString,
    pub(super) daily: Arc<[i64]>,
    pub(super) reading: PlatformReadingModel,
    /// Workbench opened by the row; `None` keeps the row read-only.
    pub(super) destination: Option<Platform>,
}

/// Sources beyond the row limit, merged into one line.
pub(super) struct PlatformRestModel {
    pub(super) title: SharedString,
    pub(super) reading: PlatformReadingModel,
}

/// Precomputed platform comparison list.
pub(super) struct PlatformListModel {
    pub(super) rows: Vec<PlatformRowModel>,
    /// 所有趋势图共用的最大单日请求数。
    pub(super) daily_max: i64,
    pub(super) scale_note: Option<SharedString>,
    pub(super) rest: Option<PlatformRestModel>,
    /// 没有记录的工作台平台，合并成一行文字。
    pub(super) unrecorded: Option<SharedString>,
}

fn build_platforms(report: &WorkbenchReport, language: Language) -> PlatformListModel {
    let zh = is_zh(language);
    let mut recorded: Vec<&WorkbenchPlatform> = report
        .platforms
        .iter()
        .filter(|platform| platform.requests > 0)
        .collect();
    recorded.sort_by_key(|platform| std::cmp::Reverse(platform.requests));
    let total = recorded.iter().map(|platform| platform.requests).sum();

    // 工作台平台先占名额，其他来源按请求数补满；两组都保持原有的请求数顺序。
    let reserved = recorded
        .iter()
        .filter(|platform| workbench_platform(&platform.id).is_some())
        .count();
    let mut free = PLATFORM_ROW_LIMIT.saturating_sub(reserved);
    let (listed, rest): (Vec<_>, Vec<_>) = recorded.into_iter().partition(|platform| {
        if workbench_platform(&platform.id).is_some() {
            return true;
        }
        let fits = free > 0;
        free = free.saturating_sub(1);
        fits
    });

    let daily_max = listed
        .iter()
        .flat_map(|platform| platform.requests_by_day.iter().copied())
        .max()
        .unwrap_or(0);
    let scale_note = (daily_max > 0).then(|| {
        if zh {
            format!("同一刻度 · 单日最高 {} 次请求", grouped(daily_max))
        } else {
            format!(
                "Shared scale · peak {} requests in a day",
                grouped(daily_max)
            )
        }
        .into()
    });
    let missing: Vec<_> = WORKBENCH_PLATFORMS
        .into_iter()
        .filter(|platform| {
            !listed
                .iter()
                .any(|row| workbench_platform(&row.id) == Some(*platform))
        })
        .map(workbench::name)
        .collect();
    PlatformListModel {
        rows: listed
            .iter()
            .map(|platform| build_platform_row(platform, total, language))
            .collect(),
        daily_max,
        scale_note,
        rest: (!rest.is_empty()).then(|| build_platform_rest(&rest, total, language)),
        unrecorded: (!missing.is_empty()).then(|| {
            if zh {
                format!("没有记录：{}", missing.join("、"))
            } else {
                format!("No records: {}", missing.join(", "))
            }
            .into()
        }),
    }
}

fn build_platform_row(
    platform: &WorkbenchPlatform,
    total: i64,
    language: Language,
) -> PlatformRowModel {
    let title = platform_title(&platform.id);
    PlatformRowModel {
        id: format!("overview-platform-{}", platform.id).into(),
        trend_id: format!("overview-platform-{}-trend", platform.id).into(),
        source: platform.id.clone().into(),
        daily: Arc::from(platform.requests_by_day.as_slice()),
        reading: PlatformReadingModel::new(&title, platform.requests, total, language),
        destination: workbench_platform(&platform.id),
        title: title.into(),
    }
}

fn build_platform_rest(
    rest: &[&WorkbenchPlatform],
    total: i64,
    language: Language,
) -> PlatformRestModel {
    let title = match (rest.len(), is_zh(language)) {
        (count, true) => format!("其余 {count} 个来源"),
        (1, false) => "1 other source".into(),
        (count, false) => format!("{count} other sources"),
    };
    let requests = rest.iter().map(|platform| platform.requests).sum();
    PlatformRestModel {
        reading: PlatformReadingModel::new(&title, requests, total, language),
        title: title.into(),
    }
}

/// 整数百分比；不足 1% 时写“<1%”，不写成 0。
fn share_text(requests: i64, total: i64) -> String {
    let percent = requests as f64 / total.max(1) as f64 * 100.;
    if percent < 1. {
        "<1%".into()
    } else {
        format!("{percent:.0}%")
    }
}

/// Exact count, compacted only once it no longer fits a list column.
fn count_reading(requests: i64) -> String {
    if requests.abs() >= 10_000_000 {
        compact_count(requests)
    } else {
        grouped(requests)
    }
}

/// Active series entry in the daily chart legend.
pub(super) struct LegendSeriesModel {
    pub(super) series_id: &'static str,
    pub(super) title: &'static str,
}

/// Single stacked source segment inside a daily request bar.
pub(super) struct ChartSegmentModel {
    pub(super) series_id: &'static str,
    pub(super) height: f32,
    pub(super) is_top: bool,
    pub(super) detail: SharedString,
}

/// Precomputed daily bar column.
pub(super) struct ChartDayModel {
    #[cfg(test)]
    pub(super) label: SharedString,
    pub(super) detail: SharedString,
    pub(super) segments: Vec<ChartSegmentModel>,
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
        /// `[date, claude, codex, antigravity, opencode, total]`
        cells: [SharedString; 6],
    },
    Quiet {
        id: SharedString,
        description: SharedString,
    },
}

/// Precomputed daily chart bars, ticks, legend, notes, and folded exact-value table rows.
pub(super) struct DailyChartModel {
    pub(super) since_label: Option<SharedString>,
    pub(super) latest_label: Option<SharedString>,
    pub(super) legend: Vec<LegendSeriesModel>,
    pub(super) compact_gap: bool,
    pub(super) days: Arc<[ChartDayModel]>,
    pub(super) axis_ticks: Vec<SharedString>,
    pub(super) empty_message: Option<&'static str>,
    pub(super) other_requests_note: Option<SharedString>,
    pub(super) days_empty: bool,
    pub(super) exact_rows: Arc<[ExactRowModel]>,
}

fn day_values(day: &WorkbenchDay) -> [i64; 4] {
    [day.claude, day.codex, day.antigravity, day.opencode]
}

pub(super) fn day_total(day: &WorkbenchDay) -> i64 {
    day_values(day).iter().sum()
}

/// First plotted day: one day before the first day with chart data, so a long
/// window does not open with an empty stretch. No data keeps the full window.
pub(super) fn trimmed_start(days: &[WorkbenchDay]) -> usize {
    days.iter()
        .position(|day| day_total(day) > 0)
        .map_or(0, |first| first.saturating_sub(1))
}

/// Label of the last day with records when the window ends in empty days.
///
/// 只陈述事实：末尾的空白可能是没有用量，也可能是同步失败后尚未导入，这里不推断原因。
pub(super) fn latest_record(days: &[WorkbenchDay]) -> Option<&str> {
    let last = days.iter().rposition(|day| day_total(day) > 0)?;
    if last + 1 == days.len() {
        return None;
    }
    days.get(last).map(|day| day.label.as_str())
}

/// Newest-first rows with every run of all-zero days folded into one row.
pub(super) fn exact_rows(days: &[WorkbenchDay]) -> Vec<ExactRow> {
    let mut rows = Vec::new();
    let mut index = days.len();
    while index > 0 {
        index -= 1;
        if day_total(&days[index]) > 0 {
            rows.push(ExactRow::Day(index));
            continue;
        }
        let last = index;
        while index > 0 && day_total(&days[index - 1]) == 0 {
            index -= 1;
        }
        rows.push(ExactRow::Quiet { first: index, last });
    }
    rows
}

/// Preformats every exact-value row (active days and folded quiet runs) for one language.
pub(super) fn build_exact_rows(days: &[WorkbenchDay], language: Language) -> Vec<ExactRowModel> {
    let zh = is_zh(language);
    let total_label = pick(language, "Chart total", "图中合计");
    exact_rows(days)
        .into_iter()
        .filter_map(|row| match row {
            ExactRow::Day(day_index) => {
                let day = days.get(day_index)?;
                let values = day_values(day);
                let total: i64 = values.iter().sum();
                let c0 = grouped(values[0]);
                let c1 = grouped(values[1]);
                let c2 = grouped(values[2]);
                let c3 = grouped(values[3]);
                let ct = grouped(total);
                let description = format!(
                    "{}: Claude Code {c0}; Codex {c1}; Antigravity {c2}; OpenCode {c3}; {total_label} {ct}",
                    day.label
                );
                Some(ExactRowModel::Day {
                    id: format!("overview-exact-{}", day.label).into(),
                    description: description.into(),
                    cells: [
                        SharedString::from(day.label.clone()),
                        c0.into(),
                        c1.into(),
                        c2.into(),
                        c3.into(),
                        ct.into(),
                    ],
                })
            }
            ExactRow::Quiet { first, last } => {
                let first_day = days.get(first)?;
                let last_day = days.get(last)?;
                let count = last - first + 1;
                let description = match (count, zh) {
                    (1, true) => format!("{} · 无记录", first_day.label),
                    (1, false) => format!("{} · no records", first_day.label),
                    (_, true) => format!("{} – {} · {count} 日无记录", first_day.label, last_day.label),
                    (_, false) => format!(
                        "{} – {} · no records ({count} days)",
                        first_day.label, last_day.label
                    ),
                };
                Some(ExactRowModel::Quiet {
                    id: format!("overview-exact-quiet-{}", first_day.label).into(),
                    description: description.into(),
                })
            }
        })
        .collect()
}

fn build_daily_chart(report: &WorkbenchReport, language: Language) -> DailyChartModel {
    let zh = is_zh(language);
    // 自动收紧到首个有数据日的前一天；查询窗口仍写在页头状态行。
    let start = trimmed_start(&report.days);
    let visible = &report.days[start..];
    let max = visible.iter().map(day_total).max().unwrap_or(0).max(1);
    let since_label = visible.first().filter(|_| start > 0).map(|first| {
        if zh {
            format!("自 {} 起", first.label)
        } else {
            format!("since {}", first.label)
        }
        .into()
    });
    let latest_label = latest_record(&report.days).map(|date| {
        if zh {
            format!("· 最新记录 {date}")
        } else {
            format!("· latest record {date}")
        }
        .into()
    });
    let legend = SERIES
        .into_iter()
        .enumerate()
        .filter(|(index, _)| report.days.iter().any(|day| day_values(day)[*index] > 0))
        .map(|(_, id)| LegendSeriesModel {
            series_id: id,
            title: series_title(id),
        })
        .collect();
    let count = visible.len();
    let buckets = if count <= 7 { count } else { 6 };
    let requests_word = pick(language, "requests", "请求");
    let mut axis_ticks = Vec::with_capacity(buckets);
    let days: Vec<ChartDayModel> = visible
        .iter()
        .enumerate()
        .map(|(index, day)| {
            let values = day_values(day);
            let total: i64 = values.iter().sum();
            let marked = (0..buckets).any(|i| (2 * i + 1) * count / (2 * buckets) == index);
            if marked {
                axis_ticks.push(SharedString::from(day.label.clone()));
            }
            let detail: SharedString =
                format!("{} · {} {requests_word}", day.label, grouped(total)).into();
            let mut segments = Vec::new();
            if total > 0 {
                let mut top = true;
                for (id, value) in SERIES.into_iter().zip(values).rev() {
                    if value > 0 {
                        let segment_detail = format!(
                            "{} · {}: {} {requests_word}",
                            day.label,
                            series_title(id),
                            grouped(value)
                        );
                        segments.push(ChartSegmentModel {
                            series_id: id,
                            height: (value as f32 / max as f32 * theme::OVERVIEW_CHART_HEIGHT)
                                .max(2.),
                            is_top: top,
                            detail: segment_detail.into(),
                        });
                        top = false;
                    }
                }
            }
            ChartDayModel {
                #[cfg(test)]
                label: SharedString::from(day.label.clone()),
                detail,
                segments,
            }
        })
        .collect();
    let empty_message = visible.is_empty().then(|| {
        if report.requests == 0 {
            pick(language, "No requests in this period.", "此时段没有请求。")
        } else {
            pick(
                language,
                "No daily breakdown available.",
                "没有可绘制的逐日明细。",
            )
        }
    });
    let other_requests_note = (report.other_requests > 0).then(|| {
        format!(
            "{} {}",
            grouped(report.other_requests),
            pick(
                language,
                "requests included in the total have no bar in this chart.",
                "条请求计入总数，未画入此图。"
            )
        )
        .into()
    });
    DailyChartModel {
        since_label,
        latest_label,
        legend,
        compact_gap: count > 30,
        days: Arc::from(days),
        axis_ticks,
        empty_message,
        other_requests_note,
        days_empty: report.days.is_empty(),
        exact_rows: Arc::from(build_exact_rows(&report.days, language)),
    }
}

/// Single day cell inside the 53×7 activity heat map.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum HeatCellModel {
    /// 晚于报告日：仅透明占位，不进入无障碍树。
    Future,
    /// 报告窗口内无请求：绘制 0 档色块，不进入无障碍树。
    Empty,
    /// 报告窗口内有请求：保留色阶档位与本地化详情（全格由单画布绘制，悬停按坐标命中）。
    Active { level: u8, detail: SharedString },
}

/// Preformatted summary reading item next to or beneath the heat map.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct HeatReadingModel {
    pub(super) id: &'static str,
    pub(super) label: &'static str,
    pub(super) value: SharedString,
    pub(super) description: SharedString,
}

/// Precomputed 53-week activity heat map and summary readings.
pub(super) struct HeatModel {
    pub(super) scope_label: SharedString,
    pub(super) is_empty: bool,
    pub(super) cells: Arc<[HeatCellModel]>,
    /// Precomputed `(week, day)` grid coordinates for `HeatCellModel::Empty` cells.
    #[cfg(test)]
    pub(super) empty_cells: Arc<[(u8, u8)]>,
    pub(super) readings: Vec<HeatReadingModel>,
    pub(super) summary_sentence: SharedString,
    #[cfg(test)]
    pub(super) thresholds: [f64; 3],
    #[cfg(test)]
    pub(super) active_days: usize,
    #[cfg(test)]
    pub(super) longest_streak: u32,
    #[cfg(test)]
    pub(super) busiest: Option<(NaiveDate, i64)>,
}

impl HeatModel {
    /// Parses dates, computes quartiles and 53-week summaries, and flattens all 53×7 cells once.
    /// Returns `None` when the snapshot's report dates are unreadable.
    pub(super) fn build(activity: &HomeInsightsSnapshot, language: Language) -> Option<Self> {
        let parse = |value: &str| NaiveDate::parse_from_str(value, "%Y-%m-%d").ok();
        let start = parse(&activity.trend_start)?;
        let as_of = parse(&activity.as_of)?;
        let days = activity
            .daily
            .iter()
            .filter(|day| day.requests > 0)
            .map(|day| Some((parse(&day.date)?, day.requests)))
            .collect::<Option<BTreeMap<_, _>>>()?;
        let scope_label = activity_scope(&activity.trend_start, language);
        if days.is_empty() {
            return Some(Self {
                scope_label,
                is_empty: true,
                cells: Arc::from([]),
                #[cfg(test)]
                empty_cells: Arc::from([]),
                readings: Vec::new(),
                summary_sentence: SharedString::new_static(""),
                #[cfg(test)]
                thresholds: [0.; 3],
                #[cfg(test)]
                active_days: 0,
                #[cfg(test)]
                longest_streak: 0,
                #[cfg(test)]
                busiest: None,
            });
        }
        let thresholds = heat_thresholds(days.values().copied().collect());
        let longest_streak = compute_longest_streak(&days);
        let busiest = compute_busiest(&days);
        let (readings, summary_sentence) = build_heat_summary(
            days.len(),
            activity.current_streak,
            longest_streak,
            busiest,
            language,
        );
        let requests_word = pick(language, "requests", "次请求");
        let mut cells = Vec::with_capacity(HEAT_WEEKS * HEAT_DAYS);
        #[cfg(test)]
        let mut empty_cells = Vec::with_capacity(HEAT_WEEKS * HEAT_DAYS);
        for date in start.iter_days().take(HEAT_WEEKS * HEAT_DAYS) {
            if date > as_of {
                cells.push(HeatCellModel::Future);
            } else if let Some(&requests) = days.get(&date) {
                let level = heat_bucket(requests, thresholds);
                cells.push(HeatCellModel::Active {
                    level,
                    detail: format!("{date} · {} {requests_word}", grouped(requests)).into(),
                });
            } else {
                #[cfg(test)]
                {
                    let index = cells.len();
                    empty_cells.push(((index / HEAT_DAYS) as u8, (index % HEAT_DAYS) as u8));
                }
                cells.push(HeatCellModel::Empty);
            }
        }
        Some(Self {
            scope_label,
            is_empty: false,
            cells: Arc::from(cells),
            #[cfg(test)]
            empty_cells: Arc::from(empty_cells),
            readings,
            summary_sentence,
            #[cfg(test)]
            thresholds,
            #[cfg(test)]
            active_days: days.len(),
            #[cfg(test)]
            longest_streak,
            #[cfg(test)]
            busiest,
        })
    }
}

/// Scope label of the heat map. The window starts a year back, so the date
/// keeps its year: "since 11-03" would read as this month.
pub(super) fn activity_scope(trend_start: &str, language: Language) -> SharedString {
    if is_zh(language) {
        format!("最近 53 周 · 自 {trend_start} 起")
    } else {
        format!("Last 53 weeks · since {trend_start}")
    }
    .into()
}

/// 线性插值四分位（与 Tauri 概览同一算法），只统计非零日。
pub(super) fn heat_thresholds(mut values: Vec<i64>) -> [f64; 3] {
    values.sort_unstable();
    [0.25, 0.5, 0.75].map(|quantile| {
        let last = values.len().saturating_sub(1);
        let position = last as f64 * quantile;
        let lower = position.floor() as usize;
        let upper = (lower + 1).min(last);
        match (values.get(lower), values.get(upper)) {
            (Some(low), Some(high)) => {
                *low as f64 + (*high - *low) as f64 * (position - lower as f64)
            }
            _ => 0.,
        }
    })
}

pub(super) fn heat_bucket(requests: i64, thresholds: [f64; 3]) -> u8 {
    let value = requests as f64;
    if requests <= 0 {
        0
    } else if value <= thresholds[0] {
        1
    } else if value <= thresholds[1] {
        2
    } else if value <= thresholds[2] {
        3
    } else {
        4
    }
}

fn compute_longest_streak(days: &BTreeMap<NaiveDate, i64>) -> u32 {
    let (mut longest, mut run) = (0, 0);
    let mut previous: Option<NaiveDate> = None;
    for day in days.keys() {
        run = if previous.and_then(|day| day.succ_opt()) == Some(*day) {
            run + 1
        } else {
            1
        };
        longest = longest.max(run);
        previous = Some(*day);
    }
    longest
}

/// Most requested day; ties resolve to the earlier day.
fn compute_busiest(days: &BTreeMap<NaiveDate, i64>) -> Option<(NaiveDate, i64)> {
    let mut best: Option<(NaiveDate, i64)> = None;
    for (day, requests) in days {
        if best.is_none_or(|(_, top)| *requests > top) {
            best = Some((*day, *requests));
        }
    }
    best
}

fn day_count(value: u32, language: Language) -> String {
    match (value, is_zh(language)) {
        (_, true) => format!("{value} 天"),
        (1, false) => "1 day".into(),
        (_, false) => format!("{value} days"),
    }
}

fn build_heat_summary(
    active_days: usize,
    current_streak: u32,
    longest_streak: u32,
    busiest: Option<(NaiveDate, i64)>,
    language: Language,
) -> (Vec<HeatReadingModel>, SharedString) {
    let mut spoken_parts = Vec::with_capacity(4);
    let mut readings = Vec::with_capacity(4);
    let mut push_plain = |id: &'static str, label: &'static str, value: String| {
        spoken_parts.push(format!("{label} {value}"));
        let description = format!("{label}: {value}").into();
        readings.push(HeatReadingModel {
            id,
            label,
            value: value.into(),
            description,
        });
    };
    push_plain(
        "overview-activity-active-days",
        pick(language, "Active days", "活跃天数"),
        grouped(active_days as i64),
    );
    push_plain(
        "overview-activity-current-streak",
        pick(language, "Current streak", "当前连续"),
        day_count(current_streak, language),
    );
    push_plain(
        "overview-activity-longest-streak",
        pick(language, "Longest streak", "最长连续"),
        day_count(longest_streak, language),
    );
    if let Some((day, requests)) = busiest {
        let label = pick(language, "Busiest day", "最忙日");
        let count = grouped(requests);
        let value = format!("{day} · {count}");
        let spoken = format!("{day} · {count} {}", pick(language, "requests", "次请求"));
        spoken_parts.push(format!("{label} {spoken}"));
        readings.push(HeatReadingModel {
            id: "overview-activity-busiest",
            label,
            value: value.into(),
            description: format!("{label}: {spoken}").into(),
        });
    }
    let body = spoken_parts.join(pick(language, "; ", "；"));
    let sentence = format!(
        "{}{body}",
        pick(language, "Last 53 weeks: ", "最近 53 周：")
    )
    .into();
    (readings, sentence)
}

/// Precomputed right-rail data source report lines.
pub(super) struct DataSourceModel {
    pub(super) report_as_of_line: SharedString,
    pub(super) show_stale_note: bool,
    pub(super) coverage_line: SharedString,
    pub(super) show_archive_unknown_note: bool,
}

fn build_data_source(
    report: &WorkbenchReport,
    language: Language,
    zone: &'static str,
) -> DataSourceModel {
    let zh = is_zh(language);
    let report_as_of_line = if zh {
        format!("报告截至 {}{zone}", report.as_of)
    } else {
        format!("Report as of {}{zone}", report.as_of)
    }
    .into();
    let active = report.days.iter().filter(|day| day_total(day) > 0).count();
    let coverage_line = if report.days.is_empty() {
        SharedString::new_static(pick(
            language,
            "Daily breakdown unavailable",
            "逐日明细不可用",
        ))
    } else if zh {
        format!("图表来源在 {} 日中有 {active} 日活跃", report.days.len()).into()
    } else {
        format!(
            "Chart sources active on {active} of {} days",
            report.days.len()
        )
        .into()
    };
    DataSourceModel {
        report_as_of_line,
        show_stale_note: report.freshness.stale && report.freshness.local.is_some(),
        coverage_line,
        show_archive_unknown_note: matches!(
            report.session_scope,
            SessionScope::Unindexed | SessionScope::Unavailable
        ),
    }
}

/// Precomputed distribution bar column.
pub(super) struct DistributionBarModel {
    pub(super) id: SharedString,
    pub(super) detail: SharedString,
    pub(super) bar_height: Option<f32>,
    pub(super) is_peak: bool,
}

/// Precomputed active request distribution (Hourly or Weekday).
pub(super) struct DistributionBoardModel {
    pub(super) peak_caption: SharedString,
    pub(super) bars: Arc<[DistributionBarModel]>,
    pub(super) ticks: Vec<Option<SharedString>>,
}

/// Both distribution tabs precomputed once so switching tabs does zero formatting.
pub(super) struct DistributionModel {
    pub(super) hourly: Option<DistributionBoardModel>,
    pub(super) weekday: Option<DistributionBoardModel>,
}

/// One precomputed ranked leader row.
pub(super) struct LeaderRowModel {
    pub(super) id: SharedString,
    pub(super) label: SharedString,
    #[cfg(test)]
    pub(super) full: SharedString,
    pub(super) detail: SharedString,
    pub(super) count_text: SharedString,
    pub(super) share: f32,
}

/// One precomputed leaders board (Models, Projects, or Agents).
pub(super) struct LeadersBoardModel {
    pub(super) rows: Vec<LeaderRowModel>,
    pub(super) partial_attribution_note: Option<SharedString>,
    pub(super) empty_message: &'static str,
}

/// All three leader boards precomputed once so tab flips only swap references.
pub(super) struct LeadersModel {
    pub(super) models: LeadersBoardModel,
    pub(super) projects: LeadersBoardModel,
    pub(super) agents: LeadersBoardModel,
}

/// Below-the-fold insights read model (distribution + leaders).
pub(super) struct InsightsModel {
    pub(super) distribution: DistributionModel,
    pub(super) leaders: LeadersModel,
}

impl InsightsModel {
    fn build(activity: &HomeInsightsSnapshot, language: Language) -> Self {
        Self {
            distribution: build_distribution(activity, language),
            leaders: LeadersModel::build(activity, language),
        }
    }
}

/// The highest bucket; ties resolve to the earlier one. `None` when all are zero.
pub(super) fn peak(values: &[i64]) -> Option<(usize, i64)> {
    let mut best: Option<(usize, i64)> = None;
    for (index, value) in values.iter().copied().enumerate() {
        if value > 0 && best.is_none_or(|(_, top)| value > top) {
            best = Some((index, value));
        }
    }
    best
}

fn build_distribution(activity: &HomeInsightsSnapshot, language: Language) -> DistributionModel {
    let hour_labels: Vec<SharedString> =
        (0..24).map(|hour| format!("{hour:02}:00").into()).collect();
    let weekday_labels: Vec<SharedString> = if is_zh(language) {
        ["周一", "周二", "周三", "周四", "周五", "周六", "周日"]
    } else {
        ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
    }
    .into_iter()
    .map(SharedString::new_static)
    .collect();
    DistributionModel {
        hourly: build_distribution_board(&activity.hourly, &hour_labels, false, language),
        weekday: build_distribution_board(&activity.weekday, &weekday_labels, true, language),
    }
}

fn build_distribution_board(
    values: &[i64],
    labels: &[SharedString],
    mark_all_ticks: bool,
    language: Language,
) -> Option<DistributionBoardModel> {
    let (peak_index, max) = peak(values)?;
    let peak_label = labels.get(peak_index).map_or("", AsRef::as_ref);
    let peak_caption = if is_zh(language) {
        format!("峰值 {peak_label} · {} 次请求 · 全历史", grouped(max))
    } else {
        format!(
            "Peak {peak_label} · {} requests · All history",
            grouped(max)
        )
    }
    .into();
    let requests_word = pick(language, "requests", "次请求");
    let bars: Vec<DistributionBarModel> = values
        .iter()
        .copied()
        .enumerate()
        .map(|(index, value)| {
            let label = labels.get(index).map_or("", AsRef::as_ref);
            let bar_height = (value > 0)
                .then(|| (value as f32 / max as f32 * theme::DISTRIBUTION_HEIGHT).max(2.));
            DistributionBarModel {
                id: format!("overview-dist-bar-{index}").into(),
                detail: format!("{label} · {} {requests_word}", grouped(value)).into(),
                bar_height,
                is_peak: index == peak_index,
            }
        })
        .collect();
    let ticks = labels
        .iter()
        .enumerate()
        .map(|(index, label)| (mark_all_ticks || index % 6 == 0).then(|| label.clone()))
        .collect();
    Some(DistributionBoardModel {
        peak_caption,
        bars: Arc::from(bars),
        ticks,
    })
}

/// Last path segment of a project label, for either separator.
pub(super) fn path_leaf(label: &str) -> &str {
    let trimmed = label.trim_end_matches(['/', '\\']);
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|leaf| !leaf.is_empty())
        .unwrap_or(label)
}

impl LeadersModel {
    pub(super) fn build(activity: &HomeInsightsSnapshot, language: Language) -> Self {
        let models = build_leaders_board(
            activity
                .models
                .iter()
                .map(|row| (row.label.clone(), row.label.clone(), row.requests)),
            None,
            pick(language, "No records", "暂无记录"),
            language,
        );
        let project_incomplete = !activity.totals.project_attribution_complete;
        let projects = build_leaders_board(
            activity.projects.iter().map(|row| {
                (
                    path_leaf(&row.label).to_string(),
                    row.label.clone(),
                    row.requests,
                )
            }),
            project_incomplete.then(|| {
                SharedString::new_static(pick(
                    language,
                    "Some usage has no project attribution; only attributed projects are listed.",
                    "部分用量未归属项目；仅列出已归属的项目。",
                ))
            }),
            if project_incomplete {
                pick(language, "No attributed projects", "无已归属项目")
            } else {
                pick(language, "No records", "暂无记录")
            },
            language,
        );
        let agents = build_leaders_board(
            activity.agents.iter().map(|row| {
                let title = platform_title(&row.source);
                (title.clone(), title, row.requests)
            }),
            None,
            pick(language, "No records", "暂无记录"),
            language,
        );
        Self {
            models,
            projects,
            agents,
        }
    }
}

fn build_leaders_board(
    raw: impl Iterator<Item = (String, String, i64)>,
    partial_attribution_note: Option<SharedString>,
    empty_message: &'static str,
    language: Language,
) -> LeadersBoardModel {
    let filtered: Vec<(String, String, i64)> = raw
        .filter(|(_, _, requests)| *requests > 0)
        .take(LEADER_LIMIT)
        .collect();
    let top = filtered
        .first()
        .map_or(1, |(_, _, requests)| (*requests).max(1));
    let requests_word = pick(language, "requests", "次请求");
    let rows = filtered
        .into_iter()
        .enumerate()
        .map(|(index, (label, full, requests))| {
            let detail = format!("{full} · {} {requests_word}", grouped(requests));
            LeaderRowModel {
                id: format!("overview-leader-{index}").into(),
                label: label.into(),
                #[cfg(test)]
                full: full.into(),
                detail: detail.into(),
                count_text: count_reading(requests).into(),
                share: (requests as f32 / top as f32).clamp(0.01, 1.),
            }
        })
        .collect();
    LeadersBoardModel {
        rows,
        partial_attribution_note,
        empty_message,
    }
}
