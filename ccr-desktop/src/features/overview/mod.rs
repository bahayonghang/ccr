//! Home workbench. Numbers come from the captured usage database and session archive.
#[cfg(test)]
use ccr_app::runtime::EnvironmentId;
mod activity;
mod chart;
mod header;
mod hover_tooltip;
mod insights;
mod kpis;
mod model;
mod platforms;
mod rail;

use crate::{
    locales::Language,
    runtime::insights::{InsightsRequests, WorkbenchReport},
    theme,
};
use ccr_app::runtime::{AdmissionError, Completion, Platform, RequestKey, ResponseGate, TaskEvent};
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::ActiveTheme;
use gpui_kit::{
    AnyView, App, Context, FocusHandle, InteractiveElement, IntoElement, ParentElement, Pixels,
    Render, ScrollHandle, Size, StatefulInteractiveElement, Styled, Subscription, Task, Window,
    div, point, px,
};
use model::OverviewReadModel;
use std::sync::Arc;

/// 带稳定测试 id 的节点（`test_support()` 包装后的有状态 div）。
type Node = gpui_kit::base::ObservedElement<gpui_kit::Stateful<gpui_kit::Div>>;

const MISSING: &str = "No local usage source is configured. / 尚未配置本机用量来源。";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OverviewLink {
    Usage,
    Commands,
    Install,
    Sessions,
}

struct CachedReadModel {
    revision: u64,
    language: Language,
    model: Arc<OverviewReadModel>,
}

struct CachedSshKpis {
    remote: Arc<crate::runtime::insights::remote::Overview>,
    language: Language,
    kpis: Arc<model::KpiBandModel>,
}

pub struct OverviewView {
    requests: InsightsRequests,
    fixture: bool,
    days: u16,
    report: Option<Arc<WorkbenchReport>>,
    report_revision: u64,
    read_model: Option<CachedReadModel>,
    #[cfg(test)]
    model_build_count: usize,
    remote: Option<Arc<crate::runtime::insights::remote::Overview>>,
    ssh_kpis: Option<CachedSshKpis>,
    remote_scope: Option<Platform>,
    loading: bool,
    error: Option<&'static str>,
    generation: u64,
    gate: ResponseGate,
    task: Option<Task<()>>,
    pending: Option<OverviewLink>,
    show_exact: bool,
    scroll: ScrollHandle,
    platform_scroll: ScrollHandle,
    exact_scroll: chart::ExactScrollHandle,
    exact_x_scroll: ScrollHandle,
    exact_rows: Vec<(FocusHandle, Subscription)>,
    heat_scroll: ScrollHandle,
    chart_tooltip: hover_tooltip::HoverTooltipController,
    heat_tooltip: hover_tooltip::HoverTooltipController,
    dist_tooltip: hover_tooltip::HoverTooltipController,
    distribution: insights::Distribution,
    leaders: insights::Leaders,
    focus: FocusHandle,
    /// 外壳拥有的 lens 胶囊，嵌入标题行（同一行单一 h1）。
    lens: Option<AnyView>,
    renders: usize,
}

impl OverviewView {
    pub fn new(services: crate::runtime::Services, cx: &mut Context<Self>) -> Self {
        chart::bind_exact_table_keys(cx);
        let requests = InsightsRequests::new(&services);
        Self {
            fixture: services.is_fixture(),
            days: 7,
            error: (!requests.configured()).then_some(MISSING),
            requests,
            report: None,
            report_revision: 0,
            read_model: None,
            #[cfg(test)]
            model_build_count: 0,
            remote: None,
            ssh_kpis: None,
            remote_scope: None,
            loading: false,
            generation: 0,
            gate: ResponseGate::default(),
            task: None,
            pending: None,
            show_exact: false,
            scroll: ScrollHandle::new(),
            platform_scroll: ScrollHandle::new(),
            exact_scroll: chart::ExactScrollHandle::new(),
            exact_x_scroll: ScrollHandle::new(),
            exact_rows: Vec::new(),
            heat_scroll: ScrollHandle::new(),
            chart_tooltip: hover_tooltip::HoverTooltipController::default(),
            heat_tooltip: hover_tooltip::HoverTooltipController::default(),
            dist_tooltip: hover_tooltip::HoverTooltipController::default(),
            distribution: insights::Distribution::Hourly,
            leaders: insights::Leaders::Models,
            focus: cx.focus_handle(),
            lens: None,
            renders: 0,
        }
    }

    /// Returns the cumulative render count of this view for scroll-isolation tests.
    pub fn render_count(&self) -> usize {
        self.renders
    }

    pub fn embed_lens(&mut self, lens: AnyView) {
        self.lens = Some(lens);
    }

    pub fn focus_main(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        window.focus_next(cx);
    }

    pub fn suspend(&mut self, cx: &mut Context<Self>) {
        self.task = None;
        self.gate.clear();
        self.generation += 1;
        self.loading = false;
        self.pending = None;
        self.clear_hover_tooltips();
        cx.notify();
    }

    pub fn requests_configured(&self) -> bool {
        self.requests.configured()
    }

    pub fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn take_pending(&mut self) -> Option<OverviewLink> {
        self.pending.take()
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.task = None;
        self.gate.clear();
        self.generation += 1;
        self.error = None;
        self.remote = None;
        self.ssh_kpis = None;
        if matches!(
            self.requests.environment(),
            ccr_app::runtime::EnvironmentId::Ssh(_)
        ) {
            self.clear_report();
            self.loading = true;
            let key = RequestKey {
                environment: self.requests.environment(),
                platform: self.remote_scope.unwrap_or(Platform::Claude),
                generation: self.generation,
                request_id: self.generation,
            };
            self.gate.replace(key.clone());
            match self
                .requests
                .load_remote_overview(key.clone(), self.remote_scope, self.days)
            {
                Ok(mut subscription) => {
                    self.task = Some(cx.spawn(async move |weak, cx| {
                        while let Some(event) = subscription.next().await {
                            if let TaskEvent::Terminal(result) = event {
                                let _ = weak.update(cx, |this, cx| {
                                    if !this.gate.accepts(&key) {
                                        return;
                                    }
                                    this.loading = false;
                                    match result.as_ref() {
                                        Completion::Success(report) => {
                                            this.remote = Some(report.clone())
                                        }
                                        _ => {
                                            this.error = Some(
                                                crate::runtime::insights::InsightsError::Remote
                                                    .message(),
                                            )
                                        }
                                    }
                                    cx.notify();
                                });
                                break;
                            }
                        }
                    }))
                }
                Err(_) => {
                    self.loading = false;
                    self.error = Some(crate::runtime::insights::InsightsError::Remote.message());
                }
            }
            cx.notify();
            return;
        }
        if !self.requests.configured() {
            self.loading = false;
            self.clear_report();
            self.error = Some(MISSING);
            cx.notify();
            return;
        }
        let key = RequestKey {
            environment: self.requests.environment(),
            platform: Platform::Claude,
            generation: self.generation,
            request_id: self.generation,
        };
        self.gate.replace(key.clone());
        self.loading = true;
        let days = self.days;
        match self.requests.load_workbench(key.clone(), days) {
            Ok(mut subscription) => {
                self.task = Some(cx.spawn(async move |weak, cx| {
                    while let Some(event) = subscription.next().await {
                        if let TaskEvent::Terminal(result) = event {
                            let _ = weak.update(cx, |this, cx| {
                                if !this.gate.accepts(&key) {
                                    return;
                                }
                                this.loading = false;
                                match result.as_ref() {
                                    Completion::Success(report) => {
                                        this.show_report(report.clone());
                                    }
                                    Completion::Failed(error)
                                    | Completion::CleanupFailed(error) => {
                                        this.error = Some(error.message());
                                    }
                                    Completion::Cancelled => {
                                        this.error = Some("Read cancelled / 已取消读取");
                                    }
                                    Completion::WorkerFailed => {
                                        this.error = Some(
                                            "Read worker stopped. Retry. / 读取线程已停止，请重试",
                                        );
                                    }
                                }
                                cx.notify();
                            });
                            break;
                        }
                    }
                }));
            }
            Err(error) => {
                self.loading = false;
                self.error = Some(match error {
                    AdmissionError::Full => "Read queue busy. Retry. / 读取队列繁忙，请重试",
                    AdmissionError::Stopped => "Application is shutting down / 应用正在退出",
                });
            }
        }
        cx.notify();
    }

    pub fn open_remote(&mut self, scope: Option<Platform>, cx: &mut Context<Self>) {
        self.remote_scope = scope;
        self.refresh(cx);
    }

    fn clear_hover_tooltips(&self) {
        self.chart_tooltip.clear();
        self.heat_tooltip.clear();
        self.dist_tooltip.clear();
    }

    fn clear_report(&mut self) {
        self.report = None;
        self.read_model = None;
        self.clear_hover_tooltips();
    }

    /// 接受新报告。热力图放不下时默认露出最新一周：偏移由布局钳制到可滚范围，
    /// 放得下时自然归零。
    fn show_report(&mut self, report: Arc<WorkbenchReport>) {
        self.report = Some(report);
        self.report_revision = self.report_revision.wrapping_add(1);
        self.read_model = None;
        self.error = None;
        self.clear_hover_tooltips();
        self.exact_scroll.set_offset(Default::default());
        self.exact_x_scroll.set_offset(Default::default());
        self.platform_scroll.set_offset(Default::default());
        self.heat_scroll
            .set_offset(point(px(-activity::HEAT_MAX_SCROLL), px(0.)));
    }

    fn set_days(&mut self, days: u16, cx: &mut Context<Self>) {
        if self.days == days {
            return;
        }
        self.days = days;
        self.clear_report();
        self.refresh(cx);
    }

    fn ensure_read_model(&mut self, language: Language) -> Option<Arc<OverviewReadModel>> {
        let Some(report) = self.report.as_deref() else {
            self.read_model = None;
            return None;
        };
        if let Some(cached) = self.read_model.as_ref()
            && cached.revision == self.report_revision
            && cached.language == language
        {
            return Some(Arc::clone(&cached.model));
        }
        let built = Arc::new(OverviewReadModel::build(report, language, self.zone()));
        self.clear_hover_tooltips();
        #[cfg(test)]
        {
            self.model_build_count += 1;
        }
        self.read_model = Some(CachedReadModel {
            revision: self.report_revision,
            language,
            model: Arc::clone(&built),
        });
        Some(built)
    }

    fn ensure_ssh_kpis(
        &mut self,
        remote: &Arc<crate::runtime::insights::remote::Overview>,
        report: &WorkbenchReport,
        language: Language,
    ) -> Arc<model::KpiBandModel> {
        if let Some(cached) = self.ssh_kpis.as_ref()
            && Arc::ptr_eq(&cached.remote, remote)
            && cached.language == language
        {
            return Arc::clone(&cached.kpis);
        }
        let built = Arc::new(model::KpiBandModel::build(report, language));
        self.ssh_kpis = Some(CachedSshKpis {
            remote: Arc::clone(remote),
            language,
            kpis: Arc::clone(&built),
        });
        built
    }

    #[cfg(test)]
    pub(super) fn model_build_count(&self) -> usize {
        self.model_build_count
    }

    fn open(&mut self, link: OverviewLink, cx: &mut Context<Self>) {
        self.pending = Some(link);
        cx.notify();
    }

    fn zone(&self) -> &'static str {
        if self.requests.report_clock().timezone == ccr_usage::ReportTimezone::Utc {
            " UTC"
        } else {
            ""
        }
    }
}

impl Render for OverviewView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders = self.renders.wrapping_add(1);
        let language = Language::current(cx);
        let model = self.ensure_read_model(language);
        let model_ref = model.as_deref();
        let exact_count = if self.show_exact {
            model_ref.map_or(0, |model| model.chart.exact_rows.len())
        } else {
            0
        };
        if self.exact_rows.len() != exact_count {
            self.sync_exact_focus(exact_count, window, cx);
        }
        let geometry = Geometry::new(window.viewport_size());
        let mut root = div()
            .id("overview-root")
            .test_support()
            .track_focus(&self.focus)
            .tab_stop(false)
            .size_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            // 仅响应纵轴滚轮，避免横向滚动平台带或热力图时事件冒泡带动整页纵滚。
            .restrict_scroll_to_axis()
            .track_scroll(&self.scroll)
            .p(px(geometry.padding))
            .gap(px(theme::SECTION_GAP))
            .child(self.header(model_ref, cx));
        if matches!(
            self.requests.environment(),
            ccr_app::runtime::EnvironmentId::Ssh(_)
        ) {
            root = root.child(div().id("ssh-overview-source").test_support().child(
                crate::locales::text(
                    cx,
                    "Current SSH environment · consistent read-only llmusage snapshot.",
                    "当前 SSH 环境 · llmusage 一致性只读快照。",
                ),
            ));
            if let Some(summary) = self.remote.clone() {
                match &summary.usage {
                    Ok(report) => {
                        let ssh_kpis = self.ensure_ssh_kpis(&summary, report, language);
                        root = root.child(kpis::render_kpis(&ssh_kpis, geometry.stacked, cx));
                    }
                    Err(error) => {
                        root = root.child(crate::locales::localized_line(cx, error.message()));
                    }
                }
                for row in &summary.platforms {
                    root = root.child(
                        div()
                            .id(format!("ssh-overview-{}", row.platform.short_name()))
                            .test_support()
                            .child(format!(
                                "{} · CLI: {} · {}: {} · {}: {}",
                                crate::features::workbench::name(row.platform),
                                if row.cli {
                                    crate::locales::text(cx, "available", "已安装")
                                } else {
                                    crate::locales::text(
                                        cx,
                                        "missing; install on this SSH host",
                                        "缺失，请在此 SSH 主机安装",
                                    )
                                },
                                crate::locales::text(cx, "Configuration", "配置"),
                                if row.configuration {
                                    crate::locales::text(cx, "present", "存在")
                                } else {
                                    crate::locales::text(cx, "absent", "不存在")
                                },
                                crate::locales::text(cx, "Session sources indexed", "已索引会话源"),
                                row.session_sources
                                    .map(|n| n.to_string())
                                    .unwrap_or_else(
                                        || crate::locales::text(cx, "unknown", "未知").into()
                                    )
                            )),
                    );
                }
            }
            return root;
        }
        if let Some(model) = model_ref {
            root = root.child(kpis::render_kpis(&model.kpis, geometry.stacked, cx));
            if let Some(band) = model.platforms.as_ref() {
                root = root.child(platforms::render_platforms(band, &self.platform_scroll, cx));
            }
        }
        root = root.child(self.lower(model_ref, geometry, cx));
        if crate::frame_diagnostics::skip_insights() {
            return root;
        }
        match model_ref.and_then(|model| model.insights.as_ref()) {
            Some(insights) => root.child(self.insights_row(insights, geometry.stacked, cx)),
            None => root,
        }
    }
}

impl OverviewView {
    /// 主列与右栏等高；窄宽时右栏排到主列之下，整页不横向滚动。
    fn lower(
        &self,
        model: Option<&OverviewReadModel>,
        geometry: Geometry,
        cx: &mut Context<Self>,
    ) -> Node {
        let row = div()
            .id("overview-lower")
            .test_support()
            .flex()
            .flex_shrink_0()
            .gap(px(theme::SECTION_GAP));
        let row = if geometry.stacked {
            row.flex_col()
        } else {
            row.items_stretch()
        };
        let main = self.main_column(model, geometry, cx);
        row.child(main).child(self.rail(model, geometry, cx))
    }

    fn main_column(
        &self,
        model: Option<&OverviewReadModel>,
        geometry: Geometry,
        cx: &mut Context<Self>,
    ) -> Node {
        let column = div()
            .id("overview-main")
            .test_support()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(theme::SECTION_GAP));
        let column = if geometry.stacked {
            column.w_full()
        } else {
            column.flex_1()
        };
        let column = column.child(self.usage_panel(model, cx));
        if crate::frame_diagnostics::skip_heatmap() {
            return column.child(div().id("overview-activity").test_support().flex_1());
        }
        match model {
            Some(model) => column.child(activity::activity_panel(
                model.heat.as_ref(),
                geometry,
                &self.heat_scroll,
                &self.heat_tooltip,
                cx,
            )),
            None => column,
        }
    }
}

/// Page layout numbers derived from the viewport. Pure, so tests can assert the
/// formula itself instead of a rendered side effect.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Geometry {
    /// 窄窗整页单列。
    stacked: bool,
    padding: f32,
    rail_w: f32,
    main_w: f32,
}

impl Geometry {
    fn new(viewport: Size<Pixels>) -> Self {
        let padding = theme::content_padding(viewport.width);
        // 侧栏宽度与内容区起始侧细线都取外壳实际使用的主题函数。
        let content = f32::from(viewport.width)
            - theme::sidebar_width(viewport.width)
            - theme::SHEET_EDGE
            - 2. * padding;
        let stacked = viewport.width < px(theme::NARROW_WIDTH);
        let rail_w = ((content * theme::OVERVIEW_RAIL_SHARE / 8.).round() * 8.)
            .clamp(theme::OVERVIEW_RAIL_MIN, theme::OVERVIEW_RAIL_MAX);
        Self {
            stacked,
            padding,
            rail_w,
            main_w: if stacked {
                content
            } else {
                content - rail_w - theme::SECTION_GAP
            },
        }
    }
}

/// 概览面板的底面：与设置页相同的 `card-bg` 卡片，也是最后一层半透明面。里面的绘图区、表格和
/// 列表放进 [`reading_area`]，不再叠第二层卡片。
fn card(id: &'static str, cx: &App) -> Node {
    div()
        .id(id)
        .test_support()
        .bg(theme::layers(cx).card_bg.color())
        .border_1()
        .border_color(cx.theme().border)
        .rounded(px(theme::CARD_RADIUS))
}

/// 带统一内边距与纵向间距的卡片，概览的普通面板都用它。
fn panel(id: &'static str, cx: &App) -> Node {
    card(id, cx)
        .flex()
        .flex_col()
        .gap(px(theme::SECTION_GAP))
        .p(px(theme::SECTION_GAP))
}

/// 实色区左右与上下的外扩量；都不小于 4px 圆角，柱子、色块和焦点环不会伸出圆角。
const READING_BLEED_X: f32 = theme::CONTROL_GAP;
const READING_BLEED_Y: f32 = theme::SELECTION_RADIUS;

/// 卡片内的实色阅读区：绘图区、表格和列表在任何材质下都不透明。
/// 内边距与等量的负外边距相抵，底面借用卡片已有的留白，内容的位置和尺寸不变。
fn reading_area(id: impl Into<gpui_kit::ElementId>, cx: &App) -> Node {
    div()
        .id(id)
        .test_support()
        .min_w_0()
        .px(px(READING_BLEED_X))
        .mx(px(-READING_BLEED_X))
        .py(px(READING_BLEED_Y))
        .my(px(-READING_BLEED_Y))
        .bg(cx.theme().background)
        .rounded(px(theme::SELECTION_RADIUS))
}

fn heading(label: &'static str) -> gpui_kit::Div {
    div()
        .text_size(crate::theme::text_size(theme::SECTION_TITLE_SIZE))
        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
        .child(label)
}

pub(super) fn compact_count(value: i64) -> String {
    let n = value.unsigned_abs();
    for (threshold, suffix) in [
        (1_000_000_000_000, "T"),
        (1_000_000_000, "B"),
        (1_000_000, "M"),
        (1_000, "K"),
    ] {
        if n >= threshold {
            return format!("{:.1}{suffix}", value as f64 / threshold as f64);
        }
    }
    value.to_string()
}

fn platform_title(id: &str) -> String {
    match id {
        "claude" => "Claude Code",
        "codex" => "Codex",
        "antigravity" => "Antigravity",
        "opencode" => "OpenCode",
        "grok" => "Grok",
        "kimi_code" => "Kimi",
        "pi" => "Pi",
        "zcode" => "Zcode",
        "deepseek_harness" => "DeepSeek",
        other => other,
    }
    .to_string()
}

pub(super) fn grouped(value: i64) -> String {
    let digits = value.unsigned_abs().to_string();
    let mut reversed = String::new();
    for (index, ch) in digits.chars().rev().enumerate() {
        if index > 0 && index % 3 == 0 {
            reversed.push(',');
        }
        reversed.push(ch);
    }
    let mut text: String = reversed.chars().rev().collect();
    if value < 0 {
        text.insert(0, '-');
    }
    text
}

#[cfg(test)]
pub(crate) mod dense_fixture;

#[cfg(test)]
mod tests;
