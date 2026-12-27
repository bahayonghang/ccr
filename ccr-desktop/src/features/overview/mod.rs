//! Home workbench. Numbers come from the captured usage database and session archive.
mod activity;
mod chart;
mod daily;
mod geometry;
mod header;
mod hover_tooltip;
mod insights;
mod kpis;
mod model;
mod platforms;
mod plot;

use crate::{
    features::{
        data_status::{SessionArchiveCopy, UsageReloaded, UsageStatusAction, UsageStatusCopy},
        workbench,
    },
    locales::Language,
    runtime::insights::{
        INITIAL_DAYS, InitialWorkbench, InsightsError, InsightsRequests, WorkbenchReport,
        data_status::{SessionArchiveStatus, UsageDataStatus},
    },
    theme,
};
use ccr_app::environments::EnvironmentPolicy;
use ccr_app::runtime::{
    AdmissionError, Completion, EnvironmentId, Platform, RequestKey, ResponseGate, TaskEvent,
    TaskSubscription,
};
use chrono::NaiveDate;
use geometry::{CONTENT_MAX_WIDTH, Geometry, KPI_COLUMN_WIDTH, Tier};
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::ActiveTheme;
use gpui_kit::{
    AnyView, App, Context, Div, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    Render, Role, ScrollHandle, StatefulInteractiveElement, Styled, Subscription, Task, Window,
    div, point, px,
};
use kpis::KpiLayout;
use model::OverviewReadModel;
use std::sync::Arc;

/// 带稳定测试 id 的节点（`test_support()` 包装后的有状态 div）。
type Node = gpui_kit::base::ObservedElement<gpui_kit::Stateful<gpui_kit::Div>>;

const MISSING: &str = "No local usage source is configured. / 尚未配置本机用量来源。";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OverviewLink {
    /// The Usage page with its existing sync confirmation open. It starts no import.
    SyncUsage,
    /// The Install page, where llmusage is installed or updated.
    Install,
    /// The Agent sessions page, which decides on its own whether to refresh the archive.
    Sessions,
    /// The workbench of one platform.
    Platform(Platform),
}

struct CachedReadModel {
    revision: u64,
    language: Language,
    model: Arc<OverviewReadModel>,
}

/// 用量数据状态独立于报告：报告读不出时它仍能说明原因和入口。
#[derive(Default)]
struct UsageStatusSlot {
    status: Option<UsageDataStatus>,
    copy: Option<(Language, UsageStatusCopy)>,
    task: Option<Task<()>>,
}

/// 会随后台重读消失的入口，以及接住它们焦点的「重新读取」。
struct EntryFocus {
    reload: FocusHandle,
    sync: FocusHandle,
    install: FocusHandle,
    sessions: FocusHandle,
}

impl EntryFocus {
    fn new(cx: &mut Context<OverviewView>) -> Self {
        Self {
            reload: cx.focus_handle(),
            sync: cx.focus_handle(),
            install: cx.focus_handle(),
            sessions: cx.focus_handle(),
        }
    }
}

/// 会话归档状态同样独立于报告：没有用量库时仍说明归档更新到什么时候。
#[derive(Default)]
struct SessionArchiveSlot {
    status: Option<SessionArchiveStatus>,
    copy: Option<(Language, (NaiveDate, NaiveDate), SessionArchiveCopy)>,
    task: Option<Task<()>>,
}

struct CachedSshKpis {
    remote: Arc<crate::runtime::insights::remote::Overview>,
    language: Language,
    kpis: Arc<model::KpiBandModel>,
}

pub struct OverviewView {
    requests: InsightsRequests,
    initial: Option<InitialWorkbench>,
    fixture: bool,
    /// 范围胶囊的选择：读取进行中是目标范围，其余时候就是当前内容的范围。
    days: u16,
    /// 当前内容：最近一次成功读取的报告。更新中和更新失败时都继续显示它。
    report: Option<Arc<WorkbenchReport>>,
    /// 当前内容和数据状态所属的执行环境；换环境时一起清空。
    environment: EnvironmentId,
    report_revision: u64,
    read_model: Option<CachedReadModel>,
    usage_status: UsageStatusSlot,
    session_archive: SessionArchiveSlot,
    import_task: Option<Task<()>>,
    index_task: Option<Task<()>>,
    #[cfg(test)]
    model_build_count: usize,
    remote: Option<Arc<crate::runtime::insights::remote::Overview>>,
    ssh_kpis: Option<CachedSshKpis>,
    remote_scope: Option<Platform>,
    /// 有一次读取正在进行；只有 `gate` 认得的响应会结束它。
    loading: bool,
    error: Option<&'static str>,
    generation: u64,
    gate: ResponseGate,
    task: Option<Task<()>>,
    pending: Option<OverviewLink>,
    show_exact: bool,
    scroll: ScrollHandle,
    exact_scroll: chart::ExactScrollHandle,
    exact_x_scroll: ScrollHandle,
    /// 与 `exact_source` 逐行对应的焦点。
    exact_rows: Vec<(FocusHandle, Subscription)>,
    /// 焦点已同步到的行；行按日期 id 识别，不按行号。
    exact_source: Option<Arc<[daily::ExactRowModel]>>,
    exact_toggle: FocusHandle,
    heat_scroll: ScrollHandle,
    chart_tooltip: hover_tooltip::HoverTooltipController,
    heat_tooltip: hover_tooltip::HoverTooltipController,
    dist_tooltip: hover_tooltip::HoverTooltipController,
    distribution: insights::Distribution,
    leaders: insights::Leaders,
    focus: FocusHandle,
    entry_focus: EntryFocus,
    /// 外壳拥有的 lens 胶囊，嵌入标题行（同一行单一 h1）。
    lens: Option<AnyView>,
    renders: usize,
}

impl gpui_kit::EventEmitter<UsageReloaded> for OverviewView {}

impl OverviewView {
    pub fn new(services: crate::runtime::Services, cx: &mut Context<Self>) -> Self {
        Self::with_requests(
            services.is_fixture(),
            InsightsRequests::new(&services),
            None,
            cx,
        )
    }

    pub(crate) fn with_requests(
        fixture: bool,
        requests: InsightsRequests,
        initial: Option<InitialWorkbench>,
        cx: &mut Context<Self>,
    ) -> Self {
        chart::bind_exact_table_keys(cx);
        Self {
            fixture,
            initial,
            days: INITIAL_DAYS,
            error: (!requests.configured()).then_some(MISSING),
            environment: requests.environment(),
            requests,
            report: None,
            report_revision: 0,
            read_model: None,
            usage_status: UsageStatusSlot::default(),
            session_archive: SessionArchiveSlot::default(),
            import_task: None,
            index_task: None,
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
            exact_scroll: chart::ExactScrollHandle::new(),
            exact_x_scroll: ScrollHandle::new(),
            exact_rows: Vec::new(),
            exact_source: None,
            exact_toggle: cx.focus_handle(),
            heat_scroll: ScrollHandle::new(),
            chart_tooltip: hover_tooltip::HoverTooltipController::default(),
            heat_tooltip: hover_tooltip::HoverTooltipController::default(),
            dist_tooltip: hover_tooltip::HoverTooltipController::default(),
            distribution: insights::Distribution::Hourly,
            leaders: insights::Leaders::Models,
            focus: cx.focus_handle(),
            entry_focus: EntryFocus::new(cx),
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
        self.usage_status.task = None;
        self.session_archive.task = None;
        self.import_task = None;
        self.index_task = None;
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
        let environment = self.requests.environment();
        if self.environment != environment {
            // 另一环境的读数、数据状态和监听都不带过来；同一环境内重读则保留当前内容。
            self.clear_report();
            self.usage_status = UsageStatusSlot::default();
            self.session_archive = SessionArchiveSlot::default();
            self.import_task = None;
            self.index_task = None;
            self.environment = environment;
        }
        if self.is_ssh() {
            self.refresh_ssh(cx);
        } else {
            self.refresh_local(cx);
        }
        cx.notify();
    }

    /// 当前执行环境是 SSH：页面只显示远端的只读快照。
    fn is_ssh(&self) -> bool {
        matches!(self.requests.environment(), EnvironmentId::Ssh(_))
    }

    /// 远端快照在 [`Self::refresh`] 里已先清空，读到后整体替换。
    fn refresh_ssh(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        let key = RequestKey {
            platform: self.remote_scope.unwrap_or(Platform::Claude),
            ..self.read_key()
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
                                    _ => this.error = Some(InsightsError::Remote.message()),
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
                self.error = Some(InsightsError::Remote.message());
            }
        }
    }

    fn refresh_local(&mut self, cx: &mut Context<Self>) {
        if !self.requests.configured() {
            self.loading = false;
            self.clear_report();
            self.error = Some(MISSING);
            return;
        }
        // 先订阅再读取：读取期间提交的索引、开始或结束的导入也会触发重读。
        self.observe_session_index(cx);
        self.observe_import(cx);
        self.refresh_data_status(cx);
        cx.emit(UsageReloaded);
        let key = self.read_key();
        self.gate.replace(key.clone());
        self.loading = true;
        let days = self.days;
        // 常驻监听已就绪，首读只交接一次；后续切换和重读仍以当前代次为准。
        let initial = self
            .initial
            .take()
            .and_then(|read| read.take_if_current(&key, days, self.requests.report_clock().date()));
        // 开窗期间已完成的首读直接进入首帧；未完成时仍由原订阅接收，不等、不重发。
        if let Some(result) = initial.as_ref().and_then(TaskSubscription::terminal) {
            self.receive(&key, result.as_ref(), cx);
            return;
        }
        let read = initial.map_or_else(|| self.requests.load_workbench(key.clone(), days), Ok);
        match read {
            Ok(mut subscription) => {
                self.task = Some(cx.spawn(async move |weak, cx| {
                    while let Some(event) = subscription.next().await {
                        if let TaskEvent::Terminal(result) = event {
                            let _ = weak.update(cx, |this, cx| {
                                this.receive(&key, result.as_ref(), cx);
                            });
                            break;
                        }
                    }
                }));
            }
            Err(error) => {
                self.fail(match error {
                    AdmissionError::Full => "Read queue busy. Retry. / 读取队列繁忙，请重试",
                    AdmissionError::Stopped => "Application is shutting down / 应用正在退出",
                });
            }
        }
    }

    /// 报告读取结束。只有最后一次请求的结果生效，迟到的旧响应直接丢弃。
    fn receive(
        &mut self,
        key: &RequestKey,
        result: &Completion<Arc<WorkbenchReport>, InsightsError>,
        cx: &mut Context<Self>,
    ) {
        if !self.gate.accepts(key) {
            return;
        }
        match result {
            Completion::Success(report) => {
                self.loading = false;
                self.show_report(report.clone());
            }
            Completion::Failed(error) | Completion::CleanupFailed(error) => {
                self.fail(error.message());
            }
            Completion::Cancelled => self.fail("Read cancelled / 已取消读取"),
            Completion::WorkerFailed => {
                self.fail("Read worker stopped. Retry. / 读取线程已停止，请重试");
            }
        }
        self.gate.clear();
        cx.notify();
    }

    /// 读取失败：保留上一次的内容，范围胶囊回到该内容的范围。
    fn fail(&mut self, reason: &'static str) {
        self.loading = false;
        self.error = Some(reason);
        if let Some(report) = &self.report {
            self.days = report.window_days;
        }
    }

    fn read_key(&self) -> RequestKey {
        RequestKey {
            environment: self.requests.environment(),
            platform: Platform::Claude,
            generation: self.generation,
            request_id: self.generation,
        }
    }

    fn refresh_data_status(&mut self, cx: &mut Context<Self>) {
        self.refresh_usage_status(cx);
        if let Ok(read) = self.requests.load_session_archive_status(self.read_key()) {
            self.session_archive.task =
                Some(self.read_status(read, Self::show_session_archive, cx));
        }
    }

    fn refresh_usage_status(&mut self, cx: &mut Context<Self>) {
        // 队列已满时报告读取会写明原因，状态保留上一次的读数。
        if let Ok(read) = self.requests.load_usage_status(self.read_key()) {
            self.usage_status.task = Some(self.read_status(read, Self::show_usage_status, cx));
        }
    }

    fn read_status<T: Clone + Send + Sync + 'static>(
        &self,
        mut subscription: TaskSubscription<T, InsightsError>,
        show: fn(&mut Self, T, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let generation = self.generation;
        cx.spawn(async move |weak, cx| {
            while let Some(event) = subscription.next().await {
                if let TaskEvent::Terminal(result) = event {
                    let _ = weak.update(cx, |this, cx| {
                        if this.generation == generation
                            && let Completion::Success(status) = result.as_ref()
                        {
                            show(this, status.clone(), cx);
                        }
                    });
                    break;
                }
            }
        })
    }

    fn show_usage_status(&mut self, status: UsageDataStatus, cx: &mut Context<Self>) {
        if self.usage_status.status.as_ref() == Some(&status) {
            return;
        }
        self.usage_status.status = Some(status);
        self.usage_status.copy = None;
        cx.notify();
    }

    fn show_session_archive(&mut self, status: SessionArchiveStatus, cx: &mut Context<Self>) {
        if self.session_archive.status == Some(status) {
            return;
        }
        self.session_archive.status = Some(status);
        self.session_archive.copy = None;
        cx.notify();
    }

    /// 停留在概览时，本机索引每次提交后重读状态和会话指标；概览自己从不启动索引。
    fn observe_session_index(&mut self, cx: &mut Context<Self>) {
        if self.index_task.is_some() {
            return;
        }
        let mut updates = self.requests.observe_index();
        let mut committed = updates.borrow_and_update().committed;
        self.index_task = Some(cx.spawn(async move |weak, cx| {
            while updates.changed().await.is_ok() {
                let latest = updates.borrow_and_update().committed;
                // 开始、失败和中断都没有写入归档。
                if latest == committed {
                    continue;
                }
                committed = latest;
                let update = weak.update(cx, |this, cx| {
                    if EnvironmentPolicy::LocalOnly
                        .admit(&this.requests.environment())
                        .is_ok()
                    {
                        this.refresh(cx);
                    }
                });
                if update.is_err() {
                    break;
                }
            }
        }));
    }

    /// 停留在概览时，本应用启动的导入一开始就重读用量状态，结束后连报告一起重读；
    /// 进度更新不触发读取，也不启动、不重试导入。
    fn observe_import(&mut self, cx: &mut Context<Self>) {
        if self.import_task.is_some() {
            return;
        }
        let mut updates = self.requests.observe_import();
        let mut importing = updates.borrow_and_update().status.active();
        self.import_task = Some(cx.spawn(async move |weak, cx| {
            while updates.changed().await.is_ok() {
                cx.background_executor()
                    .timer(ccr_app::runtime::PROGRESS_INTERVAL)
                    .await;
                let snapshot = updates.borrow_and_update().clone();
                let active = snapshot.status.active();
                if active && importing {
                    continue;
                }
                importing = active;
                let update = weak.update(cx, |this, cx| {
                    if snapshot.environment.as_ref() != Some(&this.requests.environment()) {
                        return;
                    }
                    if active {
                        this.refresh_usage_status(cx);
                    } else {
                        this.refresh(cx);
                    }
                });
                if update.is_err() {
                    break;
                }
            }
        }));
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

    /// 接受新报告。各处滚动保持原位，超出新内容时由布局钳制到可滚范围；只有范围改变时
    /// 精确数值表回到顶部。热力图第一次出现时露出最新一周，放得下时自然归零。
    fn show_report(&mut self, report: Arc<WorkbenchReport>) {
        let previous = self.report.as_deref();
        if previous.map(|old| old.window_days) != Some(report.window_days) {
            self.exact_scroll.set_offset(Default::default());
            self.exact_x_scroll.set_offset(Default::default());
        }
        if previous.is_none_or(|old| old.activity.is_none()) {
            self.heat_scroll
                .set_offset(point(px(-activity::HEAT_MAX_SCROLL), px(0.)));
        }
        self.days = report.window_days;
        self.report = Some(report);
        self.report_revision = self.report_revision.wrapping_add(1);
        self.read_model = None;
        self.error = None;
        self.clear_hover_tooltips();
    }

    fn set_days(&mut self, days: u16, cx: &mut Context<Self>) {
        if self.days == days {
            return;
        }
        self.days = days;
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

    fn ensure_usage_status(&mut self, language: Language) -> Option<UsageStatusCopy> {
        let zone = self.zone();
        let slot = &mut self.usage_status;
        let status = slot.status.as_ref()?;
        if slot
            .copy
            .as_ref()
            .is_none_or(|(cached, _)| *cached != language)
        {
            slot.copy = Some((language, UsageStatusCopy::new(status, language, zone)));
        }
        slot.copy.as_ref().map(|(_, copy)| copy.clone())
    }

    fn ensure_session_archive(&mut self, language: Language) -> Option<SessionArchiveCopy> {
        let status = self.session_archive.status?;
        // 过期按当前内容的首尾日期判断，与会话指标是同一条规则；跨过午夜后，在重读之前两处
        // 仍以报告的截止日为准。还没有报告时才按今天判断。
        let clock = self.requests.report_clock();
        let dates = self
            .report
            .as_ref()
            .and_then(|report| report.dates())
            .unwrap_or_else(|| clock.window(i64::from(self.days)));
        if let Some((cached, range, copy)) = &self.session_archive.copy
            && (*cached, *range) == (language, dates)
        {
            return Some(copy.clone());
        }
        let copy = SessionArchiveCopy::new(status, clock, dates, language, self.zone());
        self.session_archive.copy = Some((language, dates, copy.clone()));
        Some(copy)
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

    /// 本帧不再显示的入口若仍持有焦点，键盘操作会失去落点：把焦点交给「重新读取」。
    /// 读取期间该按钮不可用，但持有焦点的按钮仍留在 Tab 顺序里。
    fn hand_off_entry_focus(
        &self,
        action: Option<UsageStatusAction>,
        sessions_link: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let focus = &self.entry_focus;
        let gone = [
            (&focus.sync, action == Some(UsageStatusAction::Sync)),
            (&focus.install, action == Some(UsageStatusAction::Install)),
            (&focus.sessions, sessions_link),
        ]
        .into_iter()
        .find(|(entry, shown)| !shown && entry.is_focused(window));
        let Some((entry, _)) = gone else {
            return;
        };
        let (entry, reload) = (entry.clone(), focus.reload.clone());
        // 绘制期间不改焦点；其间用户已经移走焦点时不抢回来。
        window.defer(cx, move |window, cx| {
            if entry.is_focused(window) {
                window.focus(&reload, cx);
            }
        });
    }

    /// 正在读取时「重新读取」不可用。
    #[cfg(test)]
    pub(crate) fn is_loading(&self) -> bool {
        self.loading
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
        let usage_status = self.ensure_usage_status(language);
        let session_archive = self.ensure_session_archive(language);
        let exact_source = model_ref
            .filter(|_| self.show_exact)
            .map(|model| Arc::clone(&model.chart.exact_rows));
        self.sync_exact_focus(exact_source, window, cx);
        self.hand_off_entry_focus(
            usage_status.as_ref().and_then(|usage| usage.action),
            model_ref.is_some_and(|model| model.kpis.sessions.note.sessions_link.is_some()),
            window,
            cx,
        );
        let geometry = Geometry::new(window.viewport_size());
        let mut root = div()
            .id("overview-root")
            .test_support()
            .track_focus(&self.focus)
            .tab_stop(false)
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .overflow_y_scroll()
            // 仅响应纵轴滚轮，避免横向滚动热力图时事件冒泡带动整页纵滚。
            .restrict_scroll_to_axis()
            .track_scroll(&self.scroll)
            .p(px(geometry.padding))
            .gap(px(theme::SECTION_GAP))
            .child(column(self.header(
                model_ref,
                usage_status.as_ref(),
                session_archive.as_ref(),
                cx,
            )));
        if self.is_ssh() {
            root = root.child(column(
                div().child(div().id("ssh-overview-source").test_support().child(
                    crate::locales::text(
                        cx,
                        "Current SSH environment · consistent read-only llmusage snapshot.",
                        "当前 SSH 环境 · llmusage 一致性只读快照。",
                    ),
                )),
            ));
            if let Some(summary) = self.remote.clone() {
                let lines = self.remote_summary(&summary, geometry, language, cx);
                root = root.children(lines.into_iter().map(|line| column(line).flex_shrink_0()));
            }
            return root;
        }
        root.child(column(self.readings(model_ref, geometry, cx)))
            .children(model_ref.map(|model| column(self.patterns(model, geometry, cx))))
    }
}

/// 一行远端平台事实。
fn remote_platform(row: &crate::runtime::insights::remote::PlatformSummary, cx: &App) -> Node {
    div()
        .id(format!("ssh-overview-{}", row.platform.short_name()))
        .test_support()
        .child(format!(
            "{} · CLI: {} · {}: {} · {}: {}",
            workbench::name(row.platform),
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
                .unwrap_or_else(|| crate::locales::text(cx, "unknown", "未知").into())
        ))
}

impl OverviewView {
    /// 第一组：指标、图表、平台对比。各档只改变没有 id 的外层排列，面板自身的 id 路径不变，
    /// 所以跨档时按钮焦点、滚动位置等元素状态都保留。
    #[inline(never)]
    fn readings(
        &self,
        model: Option<&OverviewReadModel>,
        geometry: Geometry,
        cx: &mut Context<Self>,
    ) -> Div {
        let usage = self.usage_panel(model, geometry.plot, cx);
        let Some(model) = model else {
            return stack().flex_shrink_0().child(usage);
        };
        let platforms = self.platform_list(&model.platforms, geometry.platform_row, cx);
        let (layout, width) = match geometry.tier {
            Tier::Single => (KpiLayout::Grid, geometry.content_w),
            Tier::Double => (KpiLayout::Row, geometry.content_w),
            Tier::Wide => (KpiLayout::Column, KPI_COLUMN_WIDTH),
        };
        let sessions = &self.entry_focus.sessions;
        let kpis = kpis::render_kpis(&model.kpis, layout, width, sessions, cx);
        match geometry.tier {
            Tier::Single => stack()
                .flex_shrink_0()
                .child(kpis)
                .child(usage)
                .child(platforms),
            Tier::Double => stack().flex_shrink_0().child(kpis).child(
                beside()
                    .child(usage.flex_1())
                    .child(platforms.w(px(geometry.platforms_w)).flex_shrink_0()),
            ),
            // 只有这一行可收缩：自然高度取绘图区上限，页面放不下时收到下限，再放不下才滚动。
            Tier::Wide => beside()
                .flex_shrink(1.)
                .child(kpis.w(px(width)))
                .child(usage.flex_1())
                .child(platforms.w(px(geometry.platforms_w)).flex_shrink_0()),
        }
    }

    /// 第二组：活动、请求分布、排行。高度只由内容决定。
    #[inline(never)]
    fn patterns(
        &self,
        model: &OverviewReadModel,
        geometry: Geometry,
        cx: &mut Context<Self>,
    ) -> Div {
        let activity = if crate::frame_diagnostics::skip_heatmap() {
            div().id("overview-activity").test_support()
        } else {
            activity::activity_panel(
                model.heat.as_ref(),
                geometry,
                &self.heat_scroll,
                &self.heat_tooltip,
                cx,
            )
        };
        let insights = model
            .insights
            .as_ref()
            .filter(|_| !crate::frame_diagnostics::skip_insights())
            .map(|insights| self.insights_row(insights, geometry.tier == Tier::Single, cx));
        let group = match (geometry.tier, insights) {
            (Tier::Wide, Some(insights)) => beside()
                .child(activity.w(px(geometry.activity_w)).flex_shrink_0())
                .child(insights.flex_1()),
            (_, insights) => stack().child(activity).children(insights),
        };
        group.flex_shrink_0()
    }

    #[inline(never)]
    fn remote_summary(
        &mut self,
        summary: &Arc<crate::runtime::insights::remote::Overview>,
        geometry: Geometry,
        language: Language,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let mut lines = Vec::with_capacity(summary.platforms.len() + 1);
        lines.push(match &summary.usage {
            Ok(report) => {
                let kpis = self.ensure_ssh_kpis(summary, report, language);
                // 旁边没有图表，宽屏也保持一行四格。
                let layout = if geometry.tier == Tier::Single {
                    KpiLayout::Grid
                } else {
                    KpiLayout::Row
                };
                let sessions = &self.entry_focus.sessions;
                let width = geometry.content_w;
                div().child(kpis::render_kpis(&kpis, layout, width, sessions, cx))
            }
            Err(error) => div().child(crate::locales::localized_line(cx, error.message())),
        });
        lines.extend(
            summary
                .platforms
                .iter()
                .map(|row| div().child(remote_platform(row, cx))),
        );
        lines
    }
}

/// 上下依次排列的面板。
fn stack() -> Div {
    div().w_full().flex().flex_col().gap(px(theme::SECTION_GAP))
}

/// 并排的面板：上下边对齐，高度取最高的一个。
fn beside() -> Div {
    div()
        .w_full()
        .flex()
        .items_stretch()
        .gap(px(theme::SECTION_GAP))
}

/// 内容最宽 2000px，超出后居中。
fn column(child: Div) -> Div {
    child.w_full().max_w(px(CONTENT_MAX_WIDTH))
}

/// 概览面板的底面：与设置页相同的 `card-bg` 卡片，也是最后一层半透明面。里面的绘图区、表格和
/// 列表放进 [`reading_area`]，不再叠第二层卡片。亮度不受控的材质（Acrylic、Vibrancy）上半透明卡片
/// 压不住背后的内容，改用不透明的 `sheet-solid`。
/// 每张卡片是一个以 `label` 命名的分组；面板标题只是文字，不另进无障碍树，名称不会播报两遍。
fn card(id: &'static str, label: &'static str, cx: &App) -> Node {
    let layers = theme::layers(cx);
    let fill = if theme::installed_plan(cx).has_fixed_luminance() {
        layers.card_bg
    } else {
        layers.sheet_solid
    };
    div()
        .id(id)
        .test_support()
        .role(Role::Group)
        .aria_label(label)
        .bg(fill.color())
        .border_1()
        .border_color(cx.theme().border)
        .rounded(px(theme::CARD_RADIUS))
}

/// 带统一内边距与纵向间距的卡片，概览的普通面板都用它。
fn panel(id: &'static str, label: &'static str, cx: &App) -> Node {
    card(id, label, cx)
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

/// 有工作台的平台沿用工作台的名称，这里只补没有工作台的来源。
fn platform_title(id: &str) -> String {
    if let Some(platform) = workbench::from_source(id) {
        return workbench::name(platform).into();
    }
    match id {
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
