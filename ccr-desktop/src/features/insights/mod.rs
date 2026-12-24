//! Native read-only Insights workbench, using the shared bounded request adapter.
mod capabilities;
mod import;
mod observer;
mod policies;
mod rows;
mod session_operations;
mod sessions;
mod usage;
mod usage_report;
mod usage_trend;
use crate::{
    locales::{is_chinese, localized_line, service_error, text},
    runtime::{
        Services,
        insights::{
            InsightsError, InsightsQuery, InsightsRequests, InsightsSnapshot, RefreshStatus,
        },
    },
    shell::semantics,
    theme,
};
use ccr_app::{
    runtime::{AdmissionError, Completion, Platform, RequestKey, ResponseGate, TaskEvent},
    sessions::SessionListRequest,
};
use ccr_store::sessions::AgentSessionAgentId;
use ccr_usage::{QueryFilter, ReportTimezone, SourceKind};
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{
    ActiveTheme,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
};
use gpui_kit::{
    AppContext, Context, Entity, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Subscription, Task,
    UniformListScrollHandle, Window, div, px, uniform_list,
};
use std::collections::BTreeSet;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InsightsPage {
    Home,
    Usage,
    Sessions,
    Policies,
    Observer,
    Capabilities,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Sources,
    Trends,
    Models,
    Providers,
    Projects,
    Heatmap,
    Logs,
}
impl Section {
    const ALL: [(Self, &'static str, &'static str); 7] = [
        (Self::Sources, "Sources", "来源"),
        (Self::Trends, "Daily", "逐日"),
        (Self::Models, "Models", "模型"),
        (Self::Providers, "Providers", "提供商"),
        (Self::Projects, "Projects", "项目"),
        (Self::Heatmap, "Heatmap values", "热力数值"),
        (Self::Logs, "Records", "记录"),
    ];
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Surface {
    Workbench,
    Sessions,
    Usage,
}

pub struct InsightsView {
    requests: InsightsRequests,
    policies: Entity<policies::PoliciesView>,
    observer: Entity<observer::ObserverView>,
    capabilities: Entity<capabilities::CapabilitiesView>,
    page: InsightsPage,
    surface: Surface,
    platform_scope: Option<Platform>,
    section: Section,
    snapshot: Option<Arc<InsightsSnapshot>>,
    submitted_usage: Option<QueryFilter>,
    usage_controls: usage::Controls,
    usage_report: usage_report::Navigation,
    usage_trend: usage_trend::State,
    fields: Vec<Entity<InputState>>,
    utc: bool,
    generation: u64,
    gate: ResponseGate,
    task: Option<Task<()>>,
    refresh_task: Option<Task<()>>,
    index_on_entry: Option<u64>,
    list_revision: u64,
    session_scroll_pending: bool,
    import_task: Option<Task<()>>,
    import_error: Option<crate::runtime::insights::import::Failure>,
    import_scope: import::Scope,
    session_ops: session_operations::ViewState,
    loading: bool,
    error: Option<&'static str>,
    selected: Option<String>,
    detail_open: bool,
    archive_id: Option<String>,
    cursor: Option<String>,
    before: Option<u32>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    /// Sessions surface only: the opened session, read beside the list snapshot.
    detail: sessions::SessionDetailSlot,
    /// Provider filter; empty means every provider. A platform scope locks it.
    agents: BTreeSet<AgentSessionAgentId>,
    /// `full` / `partial` / `locked`; `None` means all.
    fidelity: Option<&'static str>,
    /// `live` / `missing` / `deleted_by_user`; `None` means all.
    source_state: Option<&'static str>,
    /// 搜索防抖的 token；每次输入或离页都前进，过期的定时器到期后不执行。
    search_generation: u64,
    search_task: Option<Task<()>>,
    submitted_session_search: Option<String>,
    _search: Subscription,
    /// 会话列表（listbox）、详情 pane、窄窗返回按钮与转录区的焦点锚点，用于窄窗 drill-in、返回与键盘滚动。
    session_list_focus: FocusHandle,
    session_pane_focus: FocusHandle,
    session_back_focus: FocusHandle,
    session_transcript_focus: FocusHandle,
    /// 搜索框 placeholder 当前对应的语言（是否中文）；语言切换后同步一次。
    search_placeholder_chinese: Option<bool>,
    #[cfg(test)]
    rendered_rows: usize,
}
impl gpui_kit::EventEmitter<crate::features::data_status::UsageReloaded> for InsightsView {}

impl InsightsView {
    pub fn has_environment_draft(&self, cx: &gpui_kit::App) -> bool {
        self.session_ops.has_draft()
            || self.policies.read(cx).has_draft(cx)
            || self.observer.read(cx).has_draft(cx)
    }
    pub fn new(services: Services, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let utc = services.benchmark_clock().is_some();
        let requests = InsightsRequests::new(&services);
        let policies = cx.new(|cx| policies::PoliciesView::new(requests.clone(), window, cx));
        let observer = cx.new(|cx| observer::ObserverView::new(requests.clone(), window, cx));
        let capabilities = cx.new(|cx| capabilities::CapabilitiesView::new(requests.clone(), cx));
        let fields: Vec<Entity<InputState>> = (0..8)
            .map(|_| cx.new(|cx| InputState::new(window, cx)))
            .collect();
        // 会话搜索：Enter 立即查询，输入变化后防抖查询；只作用于 Sessions 产品面。
        let search = cx.subscribe(&fields[6], |this, _, event: &InputEvent, cx| match event {
            InputEvent::Change => this.schedule_session_search(cx),
            InputEvent::PressEnter { .. } => this.search_sessions_now(cx),
            _ => {}
        });
        let usage_report = usage_report::Navigation::new(cx);
        let usage_trend = usage_trend::State::new(window, cx, usage_report.scroll.clone());
        Self {
            error: (!requests.configured()).then_some(InsightsError::Unconfigured.message()),
            requests,
            policies,
            observer,
            capabilities,
            page: InsightsPage::Home,
            surface: Surface::Workbench,
            platform_scope: None,
            section: Section::Sources,
            snapshot: None,
            submitted_usage: None,
            usage_controls: Default::default(),
            usage_report,
            usage_trend,
            fields,
            utc,
            generation: 0,
            gate: ResponseGate::default(),
            task: None,
            refresh_task: None,
            index_on_entry: None,
            list_revision: 0,
            session_scroll_pending: false,
            import_task: None,
            import_error: None,
            import_scope: Default::default(),
            session_ops: Default::default(),
            loading: false,
            selected: None,
            detail_open: false,
            archive_id: None,
            cursor: None,
            before: None,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            detail: Default::default(),
            agents: BTreeSet::new(),
            fidelity: None,
            source_state: None,
            search_generation: 0,
            search_task: None,
            submitted_session_search: None,
            _search: search,
            session_list_focus: cx.focus_handle(),
            session_pane_focus: cx.focus_handle().tab_stop(false),
            session_back_focus: cx.focus_handle(),
            session_transcript_focus: cx.focus_handle().tab_stop(true),
            search_placeholder_chinese: None,
            #[cfg(test)]
            rendered_rows: 0,
        }
    }
    pub fn focus_main(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.surface == Surface::Usage && self.page == InsightsPage::Usage {
            self.focus_usage_main(window, cx);
        } else {
            window.focus(&self.focus, cx);
        }
    }
    pub fn clear_environment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.suspend(cx);
        self.requests.clear_remote_index();
        self.policies
            .update(cx, |v, cx| v.clear_environment(window, cx));
        self.observer
            .update(cx, |v, cx| v.clear_environment(window, cx));
    }
    pub fn suspend(&mut self, cx: &mut Context<Self>) {
        self.capabilities.update(cx, |this, cx| this.suspend(cx));
        self.policies.update(cx, |this, cx| this.suspend(cx));
        self.observer.update(cx, |this, cx| this.suspend(cx));
        self.task = None;
        self.refresh_task = None;
        self.index_on_entry = None;
        self.session_scroll_pending = false;
        self.import_task = None;
        self.import_error = None;
        self.session_ops = Default::default();
        self.gate.clear();
        self.generation += 1;
        self.loading = false;
        self.snapshot = None;
        self.submitted_usage = None;
        self.usage_report.suspend();
        self.usage_controls.close_panel();
        self.usage_trend.reset();
        self.selected = None;
        self.archive_id = None;
        self.detail_open = false;
        self.cursor = None;
        self.before = None;
        // 离页清掉详情明文、在途详情请求与未到期的搜索防抖。
        self.detail = sessions::SessionDetailSlot {
            generation: self.detail.generation + 1,
            ..Default::default()
        };
        self.search_task = None;
        self.submitted_session_search = None;
        self.search_generation += 1;
        cx.notify();
    }
    pub fn open_product(&mut self, page: InsightsPage, cx: &mut Context<Self>) {
        self.surface = if page == InsightsPage::Sessions {
            Surface::Sessions
        } else {
            Surface::Usage
        };
        let page = if page == InsightsPage::Home {
            InsightsPage::Usage
        } else {
            page
        };
        if page == InsightsPage::Usage {
            self.usage_controls = usage::Controls::new(
                self.requests.report_clock().timezone,
                self.platform_scope
                    .and_then(crate::features::workbench::source),
            );
            self.section = if self.platform_scope.is_some() {
                Section::Models
            } else {
                Section::Sources
            };
        }
        self.set_page(page, cx);
    }

    /// Reuse the full reports in platform context; clear the previous scope's
    /// filters before querying so a hidden page cannot bleed another platform.
    pub fn open_platform(
        &mut self,
        page: InsightsPage,
        platform: Platform,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.platform_scope = Some(platform);
        self.requests = self.requests.clone().scoped(Some(platform));
        for field in &self.fields {
            field.update(cx, |state, cx| state.set_value("", window, cx));
        }
        if let Some(source) = crate::features::workbench::source(platform) {
            self.fields[0].update(cx, |state, cx| state.set_value(source.as_str(), window, cx));
        }
        if matches!(platform, Platform::Claude | Platform::Codex) {
            let family = if platform == Platform::Claude {
                "claude"
            } else {
                "codex"
            };
            self.fields[7].update(cx, |state, cx| state.set_value(family, window, cx));
        }
        self.reset_session_filters();
        self.open_product(page, cx);
    }
    pub fn open_global(&mut self, page: InsightsPage, window: &mut Window, cx: &mut Context<Self>) {
        self.platform_scope = None;
        self.requests = self.requests.clone().scoped(None);
        for field in &self.fields {
            field.update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.reset_session_filters();
        self.open_product(page, cx);
    }

    pub fn set_page(&mut self, page: InsightsPage, cx: &mut Context<Self>) {
        self.suspend(cx);
        self.page = page;
        if page == InsightsPage::Capabilities {
            self.capabilities.update(cx, |this, cx| this.refresh(cx));
            return;
        }
        if page == InsightsPage::Observer {
            self.observer.update(cx, |this, cx| this.open(cx));
            return;
        }
        if page == InsightsPage::Policies {
            self.policies.update(cx, |this, cx| {
                this.load(
                    crate::runtime::insights::policies::PolicyCommand::Budgets,
                    cx,
                )
            });
            return;
        }
        if page == InsightsPage::Sessions {
            self.observe_archive(cx);
        }
        self.refresh(cx);
        if page == InsightsPage::Usage {
            self.observe_import(cx);
        }
    }
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let new_usage =
            (self.surface == Surface::Usage && self.page == InsightsPage::Usage).then(|| {
                let clock = self.requests.report_clock();
                let filter = self.usage_controls.filter(clock);
                self.reset_usage_data(&filter);
                (filter, clock.as_of)
            });
        if self.page == InsightsPage::Sessions {
            self.observe_session_operations(cx);
        }
        if self.page == InsightsPage::Usage {
            cx.emit(crate::features::data_status::UsageReloaded);
        }
        self.cursor = None;
        self.before = None;
        self.archive_id = None;
        if self.surface == Surface::Sessions {
            self.reset_session_detail();
        }
        self.submit_query(new_usage, false, cx);
    }
    fn filter(&self, cx: &Context<Self>) -> Result<QueryFilter, InsightsError> {
        let value = |i: usize| self.fields[i].read(cx).value().trim().to_string();
        let optional = |i| {
            let value = value(i);
            (!value.is_empty()).then_some(value)
        };
        let mut filter = ccr_usage::build_filter(None, optional(1), optional(4), optional(5))
            .map_err(|_| InsightsError::Query)?;
        filter.source = optional(0)
            .map(|value| SourceKind::parse_id(&value).ok_or(InsightsError::Query))
            .transpose()?;
        filter.provider = optional(2);
        if let Some(platform) = self.platform_scope {
            filter.source = crate::features::workbench::source(platform);
        }
        filter.project_hash = optional(3);
        filter.timezone = if self.utc {
            ReportTimezone::Utc
        } else {
            ReportTimezone::Local
        };
        if filter
            .since
            .zip(filter.until)
            .is_some_and(|(start, end)| start > end)
        {
            return Err(InsightsError::Query);
        }
        Ok(filter)
    }
    fn query(
        &self,
        new_usage: Option<(QueryFilter, chrono::DateTime<chrono::Utc>)>,
        cx: &Context<Self>,
    ) -> Result<InsightsQuery, InsightsError> {
        match self.page {
            InsightsPage::Policies | InsightsPage::Observer | InsightsPage::Capabilities => {
                Err(InsightsError::Query)
            }
            InsightsPage::Home => {
                let clock = self.requests.report_clock();
                Ok(InsightsQuery::Home {
                    as_of: clock.date(),
                    generated_at: clock.as_of,
                })
            }
            InsightsPage::Usage => {
                let usage_page = self.surface == Surface::Usage;
                let (filter, as_of) = if let Some(usage) = new_usage {
                    usage
                } else {
                    let clock = self.requests.report_clock();
                    let filter = if usage_page {
                        self.submitted_usage
                            .clone()
                            .unwrap_or_else(|| self.usage_controls.filter(clock))
                    } else {
                        self.filter(cx)?
                    };
                    (filter, clock.as_of)
                };
                Ok(if self.section == Section::Logs {
                    InsightsQuery::Logs {
                        filter,
                        cursor: self.cursor.clone(),
                        usage_page,
                    }
                } else if usage_page {
                    InsightsQuery::UsagePage { filter, as_of }
                } else {
                    InsightsQuery::Usage(filter)
                })
            }
            InsightsPage::Sessions if self.surface == Surface::Sessions => {
                Ok(InsightsQuery::Sessions(self.session_list_request(cx)?))
            }
            InsightsPage::Sessions => {
                if let Some(archive_id) = &self.archive_id {
                    return Ok(InsightsQuery::Detail {
                        archive_id: archive_id.clone(),
                        before: self.before,
                    });
                }
                let family = self.fields[7].read(cx).value().trim().to_string();
                let agents = if family.is_empty() {
                    None
                } else {
                    Some(vec![
                        AgentSessionAgentId::parse(&family).ok_or(InsightsError::Query)?,
                    ])
                };
                let query = self.fields[6].read(cx).value().trim().to_string();
                Ok(InsightsQuery::Sessions(SessionListRequest {
                    agents,
                    query: (!query.is_empty()).then_some(query),
                    cursor: self.cursor.clone(),
                    limit: Some(100),
                    ..Default::default()
                }))
            }
        }
    }
    fn submit(&mut self, cx: &mut Context<Self>) {
        self.submit_query(None, false, cx);
    }

    fn submit_query(
        &mut self,
        new_usage: Option<(QueryFilter, chrono::DateTime<chrono::Utc>)>,
        index_update: bool,
        cx: &mut Context<Self>,
    ) {
        // Sessions 产品面：列表请求不碰详情槽与会话操作；旧页保留到新页到达，
        // 避免防抖搜索时整列闪空。其他产品面维持单 snapshot 路径。
        let sessions = self.surface == Surface::Sessions;
        // 资格属于首次提交本身，替换、失败或未准入都不能转给下一次查询。
        let entry_attempt = self.index_on_entry.take();
        if !sessions {
            self.clear_session_draft();
        }
        self.task = None;
        self.gate.clear();
        self.generation += 1;
        if !index_update {
            // 页首复位属于用户导航，不能被同一筛选下替换在途请求的索引补读吃掉。
            self.session_scroll_pending = sessions;
            self.selected = if sessions {
                self.detail.archive_id.clone()
            } else {
                None
            };
        }
        self.detail_open = false;
        self.error = None;
        let mut query = match self.query(new_usage, cx) {
            Ok(query) => query,
            Err(error) => {
                if !sessions {
                    self.snapshot = None;
                }
                self.error = Some(error.message());
                self.loading = false;
                cx.notify();
                return;
            }
        };
        if let InsightsQuery::Sessions(request) = &mut query {
            if index_update {
                // 防抖中的新关键词尚未提交，当前游标只能配原查询。
                request.query.clone_from(&self.submitted_session_search);
            } else {
                self.submitted_session_search.clone_from(&request.query);
            }
        }
        let opened_for_query = self.detail.archive_id.clone();
        let query = match (query, opened_for_query.as_ref()) {
            (InsightsQuery::Sessions(request), Some(id)) if sessions => {
                InsightsQuery::SessionsWithOpened(request, id.clone())
            }
            (query, _) => query,
        };
        let same_usage_report = matches!(&query, InsightsQuery::UsagePage { filter, .. }
            if self.submitted_usage.as_ref() == Some(filter)
                && matches!(self.snapshot.as_deref(), Some(InsightsSnapshot::Usage(_))));
        if !sessions && !same_usage_report {
            self.snapshot = None;
        }
        if let InsightsQuery::UsagePage { filter, .. }
        | InsightsQuery::Logs {
            filter,
            usage_page: true,
            ..
        } = &query
        {
            if self.submitted_usage.as_ref() != Some(filter) {
                self.usage_trend.reset_range();
            }
            self.submitted_usage = Some(filter.clone());
        }
        let key = RequestKey {
            environment: self.requests.environment(),
            platform: self.platform_scope.unwrap_or(Platform::Claude),
            generation: self.generation,
            request_id: self.generation,
        };
        let revision = self.requests.index_snapshot().committed;
        if self.page == InsightsPage::Sessions
            && matches!(key.environment, ccr_app::runtime::EnvironmentId::Ssh(_))
            && revision == 0
        {
            self.loading = false;
            cx.notify();
            return;
        }
        self.gate.replace(key.clone());
        self.loading = true;
        match self.requests.load_for_view(key.clone(), query) {
            Ok(mut subscription) => {
                self.task = Some(cx.spawn(async move |weak, cx| {
                    while let Some(event) = subscription.next().await {
                        if let TaskEvent::Terminal(result) = event {
                            let _ = weak.update(cx, |this, cx| {
                                if !this.gate.accepts(&key)
                                    || this.requests.environment() != key.environment
                                {
                                    return;
                                }
                                this.loading = false;
                                match result.as_ref() {
                                    Completion::Success(snapshot) => {
                                        // 读取期间打开了缓存行且它已移出本页：按新身份重读一次，
                                        // 让标题和列表仍来自同一快照，不替换详情或续授操作权限。
                                        if sessions
                                            && let InsightsSnapshot::Sessions { page, .. } =
                                                snapshot.as_ref()
                                            && let Some(id) = this.detail.archive_id.as_deref()
                                            && opened_for_query.as_deref() != Some(id)
                                            && !page.items.iter().any(|row| row.archive_id == id)
                                        {
                                            this.submit_query(None, true, cx);
                                            return;
                                        }
                                        if this.surface == Surface::Usage
                                            && let InsightsSnapshot::Usage(report) =
                                                snapshot.as_ref()
                                        {
                                            this.usage_controls.update_capabilities(report);
                                            this.usage_trend.read_composition(report);
                                        }
                                        this.snapshot = Some(snapshot.clone());
                                        if let InsightsSnapshot::Sessions {
                                            archive_present, ..
                                        } = snapshot.as_ref()
                                        {
                                            this.index_after_cache(
                                                *archive_present,
                                                revision,
                                                entry_attempt,
                                                cx,
                                            );
                                        }
                                    }
                                    Completion::Failed(error)
                                    | Completion::CleanupFailed(error) => {
                                        if this.surface != Surface::Sessions {
                                            this.snapshot = None;
                                        }
                                        this.error = Some(error.message())
                                    }
                                    Completion::Cancelled => {
                                        if this.surface != Surface::Sessions {
                                            this.snapshot = None;
                                        }
                                        this.error = Some("Read cancelled / 已取消读取")
                                    }
                                    Completion::WorkerFailed => {
                                        if this.surface != Surface::Sessions {
                                            this.snapshot = None;
                                        }
                                        this.error = Some(
                                            "Read worker stopped. Retry. / 读取线程已停止，请重试",
                                        )
                                    }
                                }
                                if !index_update || this.session_scroll_pending {
                                    this.scroll.scroll_to_item(0, gpui_kit::ScrollStrategy::Top);
                                    this.session_scroll_pending = false;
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
    fn next(&mut self, cx: &mut Context<Self>) {
        // Sessions 产品面的“更早的会话”只翻列表，详情槽保留；详情翻页另走
        // `older_session_messages`。
        if self.surface == Surface::Sessions {
            // 输入可能已变而 Change 事件尚未送达；旧页游标只适用于已提交的关键词。
            if self.session_search_changed(cx) {
                self.apply_session_filters(cx);
                return;
            }
            if let Some(InsightsSnapshot::Sessions { page, .. }) = self.snapshot.as_deref()
                && let Some(cursor) = page.next_cursor.clone()
            {
                self.cursor = Some(cursor);
                self.submit(cx);
            }
            return;
        }
        match self.snapshot.as_deref() {
            Some(InsightsSnapshot::Logs(page, _)) => {
                let Some(cursor) = page.next_cursor.clone() else {
                    return;
                };
                if self.surface == Surface::Usage {
                    self.usage_report.earlier_cursors.push(self.cursor.clone());
                }
                self.cursor = Some(cursor);
            }
            Some(InsightsSnapshot::Sessions { page, .. }) => {
                let Some(cursor) = page.next_cursor.clone() else {
                    return;
                };
                self.cursor = Some(cursor);
            }
            Some(InsightsSnapshot::Detail(detail)) => {
                let Some(before) = detail.page.next_before else {
                    return;
                };
                self.before = Some(before);
            }
            _ => return,
        }
        self.submit(cx);
    }
    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.surface == Surface::Sessions {
            // 打开详情：列表快照保留，详情进入独立的槽。
            let Some(InsightsSnapshot::Sessions { page, .. }) = self.snapshot.as_deref() else {
                return;
            };
            let Some(row) = page.items.get(index).cloned() else {
                return;
            };
            self.selected = Some(row.archive_id.clone());
            self.detail.archive_id = Some(row.archive_id.clone());
            self.detail.source_revision = self.list_revision;
            self.detail.row = Some(row);
            self.detail.before = None;
            self.submit_detail(cx);
            return;
        }
        if let Some(InsightsSnapshot::Sessions { page, .. }) = self.snapshot.as_deref() {
            self.archive_id = Some(page.items[index].archive_id.clone());
            self.before = None;
            self.submit(cx);
            return;
        }
        self.selected = self.row(index).map(|row| row.key);
        self.detail_open = true;
        cx.notify();
    }
    fn select_offset(&mut self, down: bool, cx: &mut Context<Self>) {
        let count = self.row_count();
        if count == 0 {
            return;
        }
        let index = (0..count).find(|&index| self.row_key(index) == self.selected.as_deref());
        let next = match (index, down) {
            (Some(i), true) => (i + 1).min(count - 1),
            (Some(i), false) => i.saturating_sub(1),
            _ => 0,
        };
        self.selected = self.row(next).map(|row| row.key);
        self.scroll
            .scroll_to_item(next, gpui_kit::ScrollStrategy::Top);
        cx.notify();
    }
    fn has_next(&self) -> bool {
        match self.snapshot.as_deref() {
            Some(InsightsSnapshot::Logs(page, _)) => page.next_cursor.is_some(),
            Some(InsightsSnapshot::Sessions { page, .. }) => page.next_cursor.is_some(),
            Some(InsightsSnapshot::Detail(detail)) => detail.page.has_older,
            _ => false,
        }
    }
}
impl InsightsView {
    fn product_status(&self, cx: &Context<Self>) -> String {
        let Some(InsightsSnapshot::Usage(report)) = self.snapshot.as_deref() else {
            return text(cx, "This report has not been read.", "还没有读到这份报告。").to_string();
        };
        let sync =
            report
                .overview
                .last_sync_at
                .as_deref()
                .unwrap_or(text(cx, "not recorded", "未记录"));
        let providers = if report.providers_supported {
            text(cx, "Provider dimension available", "提供商维度可用")
        } else {
            text(
                cx,
                "Provider dimension unsupported, not measured zero",
                "提供商维度不支持，不是实测零值",
            )
        };
        if is_chinese(cx) {
            format!(
                "请求 {} · 令牌 {} · 美元 {} · 最近成功同步（任意来源）{} · {}",
                report.overview.total_events,
                report.overview.total.total_tokens,
                report.overview.total_cost_usd,
                sync,
                providers
            )
        } else {
            format!(
                "Requests {} · Tokens {} · USD {} · Last successful sync (any source) {} · {}",
                report.overview.total_events,
                report.overview.total.total_tokens,
                report.overview.total_cost_usd,
                sync,
                providers
            )
        }
    }

    fn header_text(&self, cx: &Context<Self>) -> (String, String, String) {
        match self.section {
            Section::Heatmap => (
                text(cx, "Date", "日期").into(),
                text(cx, "Requests", "请求").into(),
                String::new(),
            ),
            Section::Logs => (
                text(cx, "Time", "时间").into(),
                text(cx, "Input", "输入").into(),
                text(cx, "Output", "输出").into(),
            ),
            _ => (
                text(cx, "Label", "名称").into(),
                text(cx, "Tokens", "令牌").into(),
                text(cx, "Requests", "请求").into(),
            ),
        }
    }
}

impl InsightsView {
    // Keep selector builder temporaries out of the large render frame;
    // Windows native UI threads have a 1 MiB stack.
    fn product_tabs(&self, cx: &mut Context<Self>) -> gpui_kit::Div {
        let mut tabs = crate::shell::page_header::capsule(cx);
        if matches!(self.surface, Surface::Workbench | Surface::Usage) {
            for (page, id, en, zh) in [
                (InsightsPage::Usage, "insights-usage", "Usage", "用量"),
                (
                    InsightsPage::Capabilities,
                    "insights-capabilities",
                    "Storage capabilities",
                    "存储能力",
                ),
                (
                    InsightsPage::Sessions,
                    "insights-sessions",
                    "Sessions",
                    "会话",
                ),
                (
                    InsightsPage::Policies,
                    "insights-policies-tab",
                    "Budget and pricing",
                    "预算与定价",
                ),
                (
                    InsightsPage::Observer,
                    "insights-observer-tab",
                    "Claude Observer",
                    "Claude 观测",
                ),
            ] {
                if self.platform_scope.is_some()
                    && matches!(
                        page,
                        InsightsPage::Policies
                            | InsightsPage::Capabilities
                            | InsightsPage::Observer
                            | InsightsPage::Usage
                            | InsightsPage::Sessions
                    )
                {
                    continue;
                }
                if self
                    .platform_scope
                    .is_some_and(|platform| platform != Platform::Claude)
                    && page == InsightsPage::Observer
                {
                    continue;
                }
                if self.surface == Surface::Usage && page == InsightsPage::Sessions {
                    continue;
                }
                if self.surface == Surface::Usage
                    && self.page == InsightsPage::Usage
                    && page == InsightsPage::Usage
                {
                    continue;
                }
                tabs = tabs.child(semantics::tab(
                    semantics::button(
                        Button::new(id)
                            .label(text(cx, en, zh))
                            .ghost()
                            .on_click(cx.listener(move |this, _, _, cx| this.set_page(page, cx))),
                        false,
                        false,
                        cx,
                    ),
                    self.page == page,
                    false,
                    cx,
                ));
            }
        }
        tabs
    }

    fn usage_sections(&self, cx: &mut Context<Self>) -> gpui_kit::Div {
        let mut sections = crate::shell::page_header::capsule(cx);
        for (section, en, zh) in Section::ALL {
            sections = sections.child(semantics::tab(
                semantics::button(
                    Button::new(SharedString::from(format!("insights-section-{en}")))
                        .label(text(cx, en, zh))
                        .ghost()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.section = section;
                            this.refresh(cx);
                        })),
                    self.loading,
                    false,
                    cx,
                ),
                self.section == section,
                self.loading,
                cx,
            ));
        }
        sections = sections.child(semantics::tab(
            semantics::button(
                Button::new("insights-timezone")
                    .label(if self.utc {
                        "UTC"
                    } else {
                        text(cx, "Local", "本地")
                    })
                    .ghost()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.utc = !this.utc;
                        this.refresh(cx);
                    })),
                self.loading,
                false,
                cx,
            ),
            self.utc,
            self.loading,
            cx,
        ));
        sections
    }
}

impl Render for InsightsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.requests.ssh_offline() {
            return div()
                .flex()
                .flex_col()
                .children(
                    self.has_retained_import()
                        .then(|| self.retained_import_controls(cx)),
                )
                .into_any_element();
        }
        if self.surface == Surface::Sessions {
            return sessions::sessions(self, window, cx).into_any_element();
        }
        let mut root = div()
            .id("insights-root")
            .test_support()
            .size_full()
            .flex()
            .flex_col()
            .min_h_0()
            .gap(px(theme::CONTROL_GAP))
            .p(px(theme::SECTION_GAP))
            .bg(cx.theme().background);
        let mut tabs = self.product_tabs(cx);
        // 平台内嵌时页头已提供唯一 h1，这里不再重复标题。
        if self.surface == Surface::Usage && self.platform_scope.is_none() {
            root = root.child(usage::heading(cx));
        }
        if self.page == InsightsPage::Capabilities {
            return root
                .child(tabs)
                .child(self.capabilities.clone())
                .into_any_element();
        }
        if self.page == InsightsPage::Policies {
            return root
                .child(tabs)
                .child(self.policies.clone())
                .into_any_element();
        }
        if self.page == InsightsPage::Observer {
            return root
                .child(tabs)
                .child(self.observer.clone())
                .into_any_element();
        }
        if self.surface == Surface::Usage && self.page == InsightsPage::Usage {
            return self.render_usage_page(root, tabs, window, cx);
        }
        tabs = tabs.child(semantics::button(
            Button::new("insights-refresh")
                .label(text(cx, "Refresh", "刷新"))
                .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            self.loading,
            self.loading,
            cx,
        ));
        root = root.child(tabs);
        if self.page == InsightsPage::Usage {
            root = root.child(self.import_controls(cx));
        }
        if self.page == InsightsPage::Sessions {
            let status = self.requests.refresh_status();
            let running = matches!(status, RefreshStatus::Running(_));
            let chinese = is_chinese(cx);
            let status_text = match status {
                RefreshStatus::Idle => {
                    text(cx, "Archive refresh has not run.", "尚未刷新归档。").to_string()
                }
                RefreshStatus::Running(id) => {
                    if chinese {
                        format!("归档刷新 {id} 进行中。离开页面后仍由应用持有。")
                    } else {
                        format!(
                            "Archive refresh {id} is running. Leaving this page keeps it with the application."
                        )
                    }
                }
                RefreshStatus::Finished(id, report) => {
                    if chinese {
                        format!(
                            "刷新 {id}：发现 {}，未变 {}，已解析 {}，写入 {}，部分 {}，锁定 {}，错误 {}",
                            report.total.discovered,
                            report.total.unchanged,
                            report.total.parsed,
                            report.total.upserted,
                            report.total.partial,
                            report.total.locked,
                            report.total.errors
                        )
                    } else {
                        format!(
                            "Refresh {id}: discovered {}, unchanged {}, parsed {}, upserted {}, partial {}, locked {}, errors {}",
                            report.total.discovered,
                            report.total.unchanged,
                            report.total.parsed,
                            report.total.upserted,
                            report.total.partial,
                            report.total.locked,
                            report.total.errors
                        )
                    }
                }
                RefreshStatus::Failed(id, error) => format!(
                    "Refresh {id}: {}",
                    crate::locales::localized_line(cx, error.message())
                ),
                RefreshStatus::Interrupted(id) => {
                    if chinese {
                        format!("刷新 {id} 没有结果。请重试。")
                    } else {
                        format!("Refresh {id} stopped before a result. Retry.")
                    }
                }
            };
            root = root.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(theme::CONTROL_GAP))
                    .child(semantics::button(
                        Button::new("insights-index-refresh")
                            .label(text(cx, "Refresh archive", "刷新归档"))
                            .on_click(cx.listener(|this, _, _, cx| this.start_archive_refresh(cx))),
                        running,
                        running,
                        cx,
                    ))
                    .child(semantics::button(
                        Button::new("insights-index-status")
                            .label(text(cx, "Refresh status", "刷新状态"))
                            .ghost()
                            .on_click(cx.listener(|_, _, _, cx| cx.notify())),
                        false,
                        false,
                        cx,
                    ))
                    .child(
                        div()
                            .id("insights-index-status-text")
                            .test_support()
                            .text_size(crate::theme::text_size(theme::META_SIZE))
                            .child(status_text),
                    ),
            );
        }
        if self.page != InsightsPage::Home {
            let mut filters = div().flex().flex_wrap().gap(px(theme::CONTROL_GAP));
            let indices: &[usize] = if self.page == InsightsPage::Usage {
                &[0, 1, 2, 3, 4, 5]
            } else {
                &[7, 6]
            };
            for &index in indices {
                let label = match index {
                    0 => text(cx, "Source id (blank = all)", "来源 ID（空为全部）"),
                    7 => text(
                        cx,
                        "Agent id (pi and omp distinct)",
                        "会话家族（pi 与 omp 独立）",
                    ),
                    1 => text(cx, "Model", "模型"),
                    2 => text(cx, "Provider", "提供商"),
                    3 => text(cx, "Project hash", "项目哈希"),
                    4 => text(cx, "Since YYYY-MM-DD", "开始 YYYY-MM-DD"),
                    5 => text(cx, "Until YYYY-MM-DD", "结束 YYYY-MM-DD"),
                    _ => text(cx, "Session title search", "会话标题搜索"),
                };
                filters = filters.child(
                    div()
                        .w(px(184.))
                        .child(
                            div()
                                .text_size(crate::theme::text_size(theme::META_SIZE))
                                .child(label),
                        )
                        .child(
                            Input::new(&self.fields[index])
                                .readonly(
                                    self.platform_scope.is_some() && (index == 0 || index == 7),
                                )
                                .id(SharedString::from(format!("insights-filter-{index}")))
                                .aria_label(label),
                        ),
                );
            }
            root = root.child(filters);
        }
        if self.page == InsightsPage::Usage {
            root = root.child(self.usage_sections(cx));
        }
        if self.page == InsightsPage::Home {
            root=root.child(div().text_size(crate::theme::text_size(theme::META_SIZE)).child(text(cx,"All-history usage and indexed sessions; seven-day windows use the local reporting date. Usage filters do not affect this join.","全历史用量与已索引会话；七日窗口按本地报告日期。用量筛选不影响此联合报告。")));
        }
        if self.page == InsightsPage::Sessions {
            root=root.child(div().text_size(crate::theme::text_size(theme::META_SIZE)).child(text(cx,"Archive refresh reads explicit provider roots into CCR summaries; no usage sync/import is started. Transcript plaintext stays scoped to this view; leave to clear it.","归档刷新只读指定提供方并更新 CCR 摘要，不启动用量同步或导入。正文仅在本页临时显示，不写日志，离页清除。")));
        }
        let status = if self.loading {
            Some(text(cx, "Reading on background worker", "正在后台读取").to_string())
        } else if let Some(error) = self.error {
            Some(service_error(cx, error).to_string())
        } else if self.surface == Surface::Workbench {
            Some(self.summary())
        } else {
            Some(self.product_status(cx))
        };
        root = root.children(status.map(|status| {
            div()
                .id("insights-status")
                .test_support()
                .role(gpui_kit::Role::Status)
                .aria_label(status.clone())
                .text_color(cx.theme().muted_foreground)
                .child(status)
        }));
        if let Some(InsightsSnapshot::Sessions { statuses, .. }) = self.snapshot.as_deref() {
            root = root.child(
                div()
                    .text_size(crate::theme::text_size(theme::META_SIZE))
                    .child(
                        statuses
                            .iter()
                            .map(|status| {
                                format!(
                                    "{}: {:?}/{}",
                                    status.agent.as_str(),
                                    status.availability,
                                    status
                                        .fidelity
                                        .map(|f| f.as_str())
                                        .unwrap_or("not measured")
                                )
                            })
                            .collect::<Vec<_>>()
                            .join(" · "),
                    ),
            );
        }
        if self.page == InsightsPage::Home
            || (self.page == InsightsPage::Usage && self.section == Section::Sources)
        {
            root = root.child(self.comparison(cx));
        }
        let count = self.row_count();
        let list = uniform_list(
            "insights-rows",
            count,
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                #[cfg(test)]
                {
                    this.rendered_rows = range.len();
                }
                range
                    .filter_map(|index| this.row(index).map(|row| (index, row)))
                    .map(|(index, row)| {
                        let label = localized_line(cx, &row.label);
                        // 会话标题可能由首条请求推导，辅助标签只读平台、活动时间和统计。
                        let accessible = match this.snapshot.as_deref() {
                            Some(InsightsSnapshot::Sessions { page, .. }) => {
                                let item = &page.items[index];
                                format!(
                                    "{} {} {} {}",
                                    item.platform,
                                    if item.activity_known {
                                        item.updated_at.to_rfc3339()
                                    } else {
                                        localized_line(cx, "unknown / 未知").to_string()
                                    },
                                    row.left,
                                    row.right
                                )
                            }
                            _ => format!("{label} {} {}", row.left, row.right),
                        };
                        let selected = this.selected.as_ref() == Some(&row.key);
                        let weak = cx.weak_entity();
                        div()
                            .id(SharedString::from(format!("insights-row:{}", row.key)))
                            .test_support()
                            .role(gpui_kit::Role::ListBoxOption)
                            .aria_label(accessible)
                            .aria_selected(selected)
                            .aria_position_in_set(index + 1)
                            .aria_size_of_set(this.row_count())
                            .on_a11y_action(gpui_kit::AccessibleAction::Click, move |_, _, cx| {
                                let _ = weak.update(cx, |this, cx| this.select(index, cx));
                            })
                            .w_full()
                            .h(crate::theme::text_size(theme::ROW_HEIGHT))
                            .px(px(theme::CONTROL_GAP))
                            .flex()
                            .items_center()
                            .gap(px(theme::SECTION_GAP))
                            .bg(if selected {
                                cx.theme().secondary
                            } else {
                                cx.theme().background
                            })
                            .hover(|style| style.bg(cx.theme().muted))
                            .on_click(cx.listener(move |this, _, _, cx| this.select(index, cx)))
                            .child(div().flex_1().overflow_hidden().child(label))
                            .child(
                                div()
                                    .min_w(px(100.))
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_size(cx.theme().mono_font_size)
                                    .text_right()
                                    .child(row.left),
                            )
                            .child(
                                div()
                                    .min_w(px(100.))
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_size(cx.theme().mono_font_size)
                                    .text_right()
                                    .child(row.right),
                            )
                            .into_any_element()
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.scroll)
        .flex_1()
        .size_full();
        let headers = self.header_text(cx);
        root = root.child(
            div()
                .flex()
                .gap(px(theme::SECTION_GAP))
                .text_size(crate::theme::text_size(theme::META_SIZE))
                .child(div().flex_1().child(headers.0.clone()))
                .child(div().min_w(px(100.)).text_right().child(headers.1.clone()))
                .child(div().min_w(px(100.)).text_right().child(headers.2.clone())),
        );
        let row_list = div()
            .id("insights-list-focus")
            .test_support()
            .track_focus(&self.focus)
            .tab_stop(true)
            .role(gpui_kit::Role::ListBox)
            .aria_label(text(cx, "Exact-value report rows", "精确数值报告行"))
            .min_h_0()
            .on_key_down(cx.listener(|this, event: &gpui_kit::KeyDownEvent, _, cx| {
                match event.keystroke.key.as_str() {
                    "down" => this.select_offset(true, cx),
                    "up" => this.select_offset(false, cx),
                    "enter" => {
                        if let Some(index) = (0..this.row_count())
                            .find(|&i| this.row_key(i) == this.selected.as_deref())
                        {
                            this.select(index, cx);
                        }
                    }
                    "escape" => {
                        this.detail_open = false;
                        this.selected = None;
                        cx.notify();
                    }
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(list);
        root = root.child(row_list.flex_1());
        if !self.loading && self.error.is_none() && self.snapshot.is_some() && count == 0 {
            root = root.child(if self.surface == Surface::Usage {
                text(
                    cx,
                    "This report has no rows.",
                    "这份报告没有记录。",
                )
            } else {
                text(
                    cx,
                    "No rows in this report. This is not proof that history or sessions were imported.",
                    "此报告没有记录，不代表历史或会话已完成导入。",
                )
            });
        }
        if self.detail_open
            && let Some(index) =
                (0..count).find(|&index| self.row_key(index) == self.selected.as_deref())
        {
            let lines: Vec<_> = self
                .details(index)
                .iter()
                .map(|line| localized_line(cx, line))
                .collect();
            let mut detail = div().id("insights-exact-detail").test_support();
            if self.page == InsightsPage::Usage && self.section == Section::Trends {
                let description = lines.join(" · ");
                detail = detail
                    .role(gpui_kit::Role::Label)
                    .aria_label(description.clone())
                    .aria_value(description);
            }
            root = root.child(
                detail
                    .h(px(160.))
                    .overflow_y_scroll()
                    .bg(cx.theme().secondary)
                    .p(px(theme::CONTROL_GAP))
                    .children(lines.into_iter().map(|line| div().child(line))),
            );
        }
        let mut paging = div().flex().gap(px(theme::CONTROL_GAP));
        if self.archive_id.is_some() {
            paging = paging.child(semantics::button(
                Button::new("insights-back")
                    .label(text(cx, "Back to archive", "返回归档"))
                    .ghost()
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                self.loading,
                false,
                cx,
            ));
        }
        if self.has_next() {
            paging = paging.child(semantics::button(
                Button::new("insights-next")
                    .label(text(cx, "Older page", "更早一页"))
                    .on_click(cx.listener(|this, _, _, cx| this.next(cx))),
                self.loading,
                false,
                cx,
            ));
        }
        root.child(paging).into_any_element()
    }
}
#[cfg(test)]
mod tests;

#[cfg(test)]
mod usage_trend_tests;
