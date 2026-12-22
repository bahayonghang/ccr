//! Sessions surface state: the list snapshot and a separate detail slot.
//!
//! 只有 `Surface::Sessions` 使用这里的状态；Workbench 与 Usage 仍走单 snapshot 路径。
//! 列表与详情分别捕获当前环境和平台，各有自己的 gate 与 generation，丢弃晚到的旧响应。
use super::transcript_text::{self, TextBlock};
use crate::features::insights::{InsightsPage, InsightsView, Surface};
use crate::runtime::insights::{InsightsError, InsightsQuery, InsightsSnapshot};
use ccr_app::runtime::{AdmissionError, Completion, Platform, RequestKey, ResponseGate, TaskEvent};
use ccr_app::sessions::{SessionDetail, SessionListRequest};
use ccr_db::database::repositories::usage_repo::AgentSessionArchiveRow;
use ccr_store::sessions::{AgentSessionAgentId, AgentSessionMessage};
use gpui_kit::{
    Context, ListAlignment, ListOffset, ListState, Pixels, SharedString, Task, Window, px,
};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

/// Search typing waits this long before querying; Enter queries at once.
pub(in crate::features::insights) const SEARCH_DEBOUNCE: Duration = Duration::from_millis(300);

/// Virtualized transcript overdraw in logical pixels (also bounds keyboard page steps).
const TRANSCRIPT_OVERDRAW: f32 = 320.;
/// Keyboard ArrowUp / ArrowDown scroll step in logical pixels.
const TRANSCRIPT_LINE_STEP: f32 = 64.;
/// Minimum PageUp / PageDown scroll step in logical pixels.
const TRANSCRIPT_MIN_PAGE_STEP: f32 = 120.;

/// 触发默认折叠的显式行数阈值（按行数与字节数取较小者，严格大于任一阈值即默认折叠）。
pub(in crate::features::insights) const FOLD_TRIGGER_LINES: usize = 24;
/// 触发默认折叠的 UTF-8 字节数阈值（4 KiB）。
pub(in crate::features::insights) const FOLD_TRIGGER_BYTES: usize = 4 * 1024;
/// 折叠态最多保留的前导行数。
pub(in crate::features::insights) const FOLD_PREVIEW_LINES: usize = 12;
/// 折叠态预览正文最大 UTF-8 字节数（1 KiB，含省略号，兼顾上下文可读性与单屏内展示切换按钮）。
pub(in crate::features::insights) const FOLD_PREVIEW_MAX_BYTES: usize = 1024;

/// Rows per list page.
const PAGE_LIMIT: usize = 100;

/// Fidelity filter values accepted by `ccr_app::sessions::list_sessions`.
pub(in crate::features::insights) const FIDELITIES: [(&str, &str, &str); 3] = [
    ("full", "Full record", "完整记录"),
    ("partial", "Partial", "部分"),
    ("locked", "Locked", "锁定"),
];

/// Source-state filter values accepted by `ccr_app::sessions::list_sessions`.
pub(in crate::features::insights) const SOURCE_STATES: [(&str, &str, &str); 3] = [
    ("live", "Live", "现存"),
    ("missing", "Missing", "缺失"),
    ("deleted_by_user", "Deleted", "已删除"),
];

/// View-side cached transcript message: body and folded preview precomputed once on arrival.
pub(in crate::features::insights) struct TranscriptMessage {
    pub(in crate::features::insights) ordinal: u32,
    pub(in crate::features::insights) element_id: SharedString,
    pub(in crate::features::insights) toggle_id: SharedString,
    pub(in crate::features::insights) role: SharedString,
    pub(in crate::features::insights) tool_name: Option<SharedString>,
    pub(super) tool_error: bool,
    pub(super) embedded_output: bool,
    pub(in crate::features::insights) when: SharedString,
    pub(in crate::features::insights) clipped: bool,
    content: Vec<TextBlock>,
    /// 只有非工具长消息需要预览，工具收起时不显示正文。
    preview: Option<Vec<TextBlock>>,
    /// 披露目标的显式行数，混合消息只计保留的工具输出。
    pub(in crate::features::insights) line_count: usize,
    /// 预格式化的大小文本（如 `220 KiB` / `4.5 KiB` / `512 B`）。
    pub(in crate::features::insights) size_label: SharedString,
}

impl TranscriptMessage {
    pub(in crate::features::insights) fn from_archive(message: &AgentSessionMessage) -> Self {
        let when = message
            .timestamp
            .map(|time| {
                time.with_timezone(&chrono::Local)
                    .format("%m-%d %H:%M")
                    .to_string()
            })
            .unwrap_or_else(|| format!("#{}", message.ordinal));
        let embedded_output = message
            .output_ranges
            .as_ref()
            .is_some_and(|ranges| !ranges.is_empty());
        let parts = message.segments();
        let (body, output);
        let (prose, measured) = if embedded_output {
            let join = |is_output| {
                parts
                    .iter()
                    .filter_map(|(text, tool)| (*tool == is_output).then_some(*text))
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            body = join(false);
            output = join(true);
            (body.as_str(), output.as_str())
        } else {
            (message.content.as_str(), message.content.as_str())
        };
        // 工具块末尾的空行也在展开文本中；空结果则没有可展开的行。
        let line_count = if embedded_output || message.role == "tool" {
            measured.split('\n').count() - usize::from(measured.is_empty())
        } else {
            measured.lines().count()
        };
        let byte_len = measured.len();
        let content = transcript_text::prepare_message(&message.content, &parts);
        let preview = if message.role != "tool"
            && (prose.lines().count() > FOLD_TRIGGER_LINES || prose.len() > FOLD_TRIGGER_BYTES)
        {
            Some(transcript_text::prepare(
                &build_folded_preview(prose),
                false,
            ))
        } else if embedded_output {
            Some(transcript_text::prepare(prose, false))
        } else {
            None
        };
        let size_label = format_byte_size(byte_len);
        Self {
            ordinal: message.ordinal,
            element_id: SharedString::from(format!("session-message:{}", message.ordinal)),
            toggle_id: SharedString::from(format!("session-message-toggle:{}", message.ordinal)),
            role: SharedString::from(message.role.clone()),
            tool_name: message
                .tool_name
                .as_deref()
                .filter(|name| !name.trim().is_empty())
                .map(|name| SharedString::from(name.to_owned())),
            tool_error: message.tool_error == Some(true),
            embedded_output,
            when: SharedString::from(when),
            clipped: message.clipped,
            content,
            preview,
            line_count,
            size_label,
        }
    }

    pub(in crate::features::insights) fn is_foldable(&self) -> bool {
        (self.role == "tool" && self.line_count > 0) || self.preview.is_some()
    }

    /// 返回当前折叠/展开态对应的共享正文引用（render 仅克隆引用计数，零切分与分配）。
    pub(super) fn displayed_blocks(&self, expanded: bool) -> &[TextBlock] {
        if expanded {
            &self.content
        } else if self.role == "tool" {
            &[]
        } else {
            self.preview.as_deref().unwrap_or(&self.content)
        }
    }
}

fn build_folded_preview(content: &str) -> String {
    // 省略号也计入预算，紧跟末行，不能单独占第 13 行。
    let end = content.floor_char_boundary(FOLD_PREVIEW_MAX_BYTES - '…'.len_utf8());
    let prefix = &content[..end];
    let last = prefix
        .match_indices('\n')
        .nth(FOLD_PREVIEW_LINES - 1)
        .map_or(prefix, |(index, _)| &prefix[..index]);
    format!("{}…", last.strip_suffix('\r').unwrap_or(last))
}

fn format_byte_size(bytes: usize) -> SharedString {
    const KIB: usize = 1024;
    const MIB: usize = 1024 * 1024;
    if bytes < KIB {
        format!("{bytes} B").into()
    } else if bytes < 10 * KIB {
        format!("{:.1} KiB", bytes as f64 / KIB as f64).into()
    } else if bytes < MIB {
        format!("{} KiB", (bytes + KIB / 2) / KIB).into()
    } else {
        format!("{:.1} MiB", bytes as f64 / MIB as f64).into()
    }
}

/// The opened session on the Sessions surface, independent of the list snapshot.
pub(in crate::features::insights) struct SessionDetailSlot {
    pub(in crate::features::insights) archive_id: Option<String>,
    /// The list row that opened this session: title, ids and counts for the pane
    /// heading. `SessionDetail` itself carries no title.
    pub(in crate::features::insights) row: Option<AgentSessionArchiveRow>,
    /// Last committed index at which this selection was positively identified.
    pub(in crate::features::insights) source_revision: u64,
    pub(in crate::features::insights) before: Option<u32>,
    /// Always an `InsightsSnapshot::Detail`; kept as the loaded `Arc` to avoid a copy.
    pub(in crate::features::insights) detail: Option<Arc<InsightsSnapshot>>,
    /// View-side `SharedString` message cache built once when `detail` arrives.
    pub(in crate::features::insights) messages: Vec<TranscriptMessage>,
    /// 视图侧展开状态（按消息 `ordinal` 索引）；切换会话、翻页、刷新与离页时清空。
    pub(in crate::features::insights) expanded_ordinals: BTreeSet<u32>,
    /// Virtualized scroll state for the transcript `list`.
    pub(in crate::features::insights) transcript_scroll: ListState,
    pub(in crate::features::insights) loading: bool,
    pub(in crate::features::insights) error: Option<&'static str>,
    pub(in crate::features::insights) gate: ResponseGate,
    pub(in crate::features::insights) generation: u64,
    pub(in crate::features::insights) task: Option<Task<()>>,
}

impl Default for SessionDetailSlot {
    fn default() -> Self {
        Self {
            archive_id: None,
            row: None,
            source_revision: 0,
            before: None,
            detail: None,
            messages: Vec::new(),
            expanded_ordinals: BTreeSet::new(),
            transcript_scroll: ListState::new(0, ListAlignment::Top, px(TRANSCRIPT_OVERDRAW)),
            loading: false,
            error: None,
            gate: ResponseGate::default(),
            generation: 0,
            task: None,
        }
    }
}

impl SessionDetailSlot {
    /// 清空并让 generation 前进：在途请求、正文缓存、展开态与延迟焦点回调都随之作废。
    fn reset(&mut self) {
        *self = Self {
            generation: self.generation + 1,
            ..Default::default()
        };
    }

    fn clear_loaded(&mut self) {
        self.detail = None;
        self.messages.clear();
        self.expanded_ordinals.clear();
        self.transcript_scroll.reset(0);
    }

    fn set_detail(&mut self, snapshot: Arc<InsightsSnapshot>, detail: &SessionDetail) {
        self.expanded_ordinals.clear();
        self.messages = detail
            .page
            .messages
            .iter()
            .map(TranscriptMessage::from_archive)
            .collect();
        self.transcript_scroll.reset(self.messages.len());
        self.detail = Some(snapshot);
    }

    pub(in crate::features::insights) fn is_message_expanded(&self, ordinal: u32) -> bool {
        self.expanded_ordinals.contains(&ordinal)
    }
}

/// Session family shown for a platform-scoped page; `None` keeps all providers.
pub(in crate::features::insights) fn platform_agent(
    platform: Platform,
) -> Option<AgentSessionAgentId> {
    match platform {
        Platform::Claude => Some(AgentSessionAgentId::Claude),
        Platform::Codex => Some(AgentSessionAgentId::Codex),
        _ => None,
    }
}

impl InsightsView {
    /// The loaded detail of the opened session on the Sessions surface.
    pub(in crate::features::insights) fn session_detail(&self) -> Option<&SessionDetail> {
        match self.detail.detail.as_deref() {
            Some(InsightsSnapshot::Detail(detail)) => Some(detail),
            _ => None,
        }
    }

    /// The opened session id: the detail slot on the Sessions surface, else the
    /// workbench drill-in id.
    pub(in crate::features::insights) fn opened_session(&self) -> Option<&str> {
        if self.surface == Surface::Sessions {
            self.detail.archive_id.as_deref()
        } else {
            self.archive_id.as_deref()
        }
    }

    /// Provider family locked by the platform scope.
    pub(in crate::features::insights) fn locked_agent(&self) -> Option<AgentSessionAgentId> {
        self.platform_scope.and_then(platform_agent)
    }

    /// Clears the session filters; a platform scope locks its own family.
    pub(in crate::features::insights) fn reset_session_filters(&mut self) {
        self.agents = self.locked_agent().into_iter().collect();
        self.fidelity = None;
        self.source_state = None;
    }

    pub(in crate::features::insights) fn session_list_request(
        &self,
        cx: &Context<Self>,
    ) -> Result<SessionListRequest, InsightsError> {
        let agents = match self.locked_agent() {
            Some(agent) => Some(vec![agent]),
            None if self.agents.is_empty() => None,
            None => Some(self.agents.iter().copied().collect()),
        };
        let query = self.fields[6].read(cx).value().trim().to_string();
        Ok(SessionListRequest {
            agents,
            query: (!query.is_empty()).then_some(query),
            fidelity: self.fidelity.map(str::to_string),
            source_state: self.source_state.map(str::to_string),
            cursor: self.cursor.clone(),
            limit: Some(PAGE_LIMIT),
            ..Default::default()
        })
    }

    /// 关闭详情槽。废纸篓打开时只关详情，不清废纸篓与它在途的恢复核对。
    pub(in crate::features::insights) fn reset_session_detail(&mut self) {
        self.detail.reset();
        if !self.session_ops_trash_open() {
            self.clear_session_draft();
        }
    }

    /// Filters changed: drop the opened detail and read the first list page.
    pub(in crate::features::insights) fn apply_session_filters(&mut self, cx: &mut Context<Self>) {
        self.search_generation += 1;
        self.search_task = None;
        self.reset_session_detail();
        self.cursor = None;
        self.submit(cx);
    }

    pub(in crate::features::insights) fn toggle_session_agent(
        &mut self,
        agent: AgentSessionAgentId,
        cx: &mut Context<Self>,
    ) {
        if self.locked_agent().is_some() {
            return;
        }
        if !self.agents.remove(&agent) {
            self.agents.insert(agent);
        }
        self.apply_session_filters(cx);
    }

    pub(in crate::features::insights) fn set_session_fidelity(
        &mut self,
        value: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        self.fidelity = value;
        self.apply_session_filters(cx);
    }

    pub(in crate::features::insights) fn set_session_source_state(
        &mut self,
        value: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        self.source_state = value;
        self.apply_session_filters(cx);
    }

    pub(in crate::features::insights) fn session_search_changed(&self, cx: &Context<Self>) -> bool {
        self.fields[6].read(cx).value().trim()
            != self.submitted_session_search.as_deref().unwrap_or_default()
    }

    /// 输入变化后防抖查询；带 generation token，过期的 token 到期后不执行。
    pub(in crate::features::insights) fn schedule_session_search(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        if self.surface != Surface::Sessions || self.page != InsightsPage::Sessions {
            return;
        }
        self.search_generation += 1;
        if !self.session_search_changed(cx) {
            self.search_task = None;
            return;
        }
        let token = self.search_generation;
        self.search_task = Some(cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(SEARCH_DEBOUNCE).await;
            let _ = weak.update(cx, |this, cx| {
                if this.search_generation == token {
                    this.apply_session_filters(cx);
                }
            });
        }));
    }

    /// Enter in the search field queries immediately and cancels a pending debounce.
    pub(in crate::features::insights) fn search_sessions_now(&mut self, cx: &mut Context<Self>) {
        if self.surface != Surface::Sessions || self.page != InsightsPage::Sessions {
            return;
        }
        self.apply_session_filters(cx);
    }

    /// Back to the newest list page; the opened detail stays.
    pub(in crate::features::insights) fn first_session_page(&mut self, cx: &mut Context<Self>) {
        if self.cursor.is_none() {
            return;
        }
        if self.session_search_changed(cx) {
            self.apply_session_filters(cx);
            return;
        }
        self.cursor = None;
        self.submit(cx);
    }

    /// Opens a list row from a pointer or keyboard; a narrow window drills in.
    pub(in crate::features::insights) fn open_session(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select(index, cx);
        if self.detail.archive_id.is_some() {
            self.reveal_session_pane(window, cx);
        }
    }

    /// Loads one page of the opened session into the detail slot.
    pub(in crate::features::insights) fn submit_detail(&mut self, cx: &mut Context<Self>) {
        let Some(archive_id) = self.detail.archive_id.clone() else {
            return;
        };
        // 详情变化后，旧的导出、确认与废纸篓都不再适用。
        self.clear_session_draft();
        self.detail.task = None;
        self.detail.gate.clear();
        self.detail.generation += 1;
        self.detail.clear_loaded();
        self.detail.error = None;
        let key = RequestKey {
            environment: self.requests.environment(),
            platform: self.platform_scope.unwrap_or(Platform::Claude),
            generation: self.detail.generation,
            request_id: self.detail.generation,
        };
        self.detail.gate.replace(key.clone());
        self.detail.loading = true;
        let query = InsightsQuery::Detail {
            archive_id,
            before: self.detail.before,
        };
        match self.requests.load_for_view(key.clone(), query) {
            Ok(mut subscription) => {
                self.detail.task = Some(cx.spawn(async move |weak, cx| {
                    while let Some(event) = subscription.next().await {
                        if let TaskEvent::Terminal(result) = event {
                            let _ = weak.update(cx, |this, cx| {
                                if !this.detail.gate.accepts(&key)
                                    || this.requests.environment() != key.environment
                                {
                                    return;
                                }
                                this.detail.loading = false;
                                this.detail.error = match result.as_ref() {
                                    Completion::Success(snapshot) => {
                                        if let InsightsSnapshot::Detail(detail) = snapshot.as_ref()
                                        {
                                            this.detail.set_detail(snapshot.clone(), detail);
                                            None
                                        } else {
                                            Some(InsightsError::Query.message())
                                        }
                                    }
                                    Completion::Failed(error)
                                    | Completion::CleanupFailed(error) => Some(error.message()),
                                    Completion::Cancelled => Some("Read cancelled / 已取消读取"),
                                    Completion::WorkerFailed => {
                                        Some("Read worker stopped. Retry. / 读取线程已停止，请重试")
                                    }
                                };
                                cx.notify();
                            });
                            break;
                        }
                    }
                }));
            }
            Err(error) => {
                self.detail.loading = false;
                self.detail.error = Some(match error {
                    AdmissionError::Full => "Read queue busy. Retry. / 读取队列繁忙，请重试",
                    AdmissionError::Stopped => "Application is shutting down / 应用正在退出",
                });
            }
        }
        cx.notify();
    }

    /// "Earlier messages": the next older page of the opened session.
    pub(in crate::features::insights) fn older_session_messages(&mut self, cx: &mut Context<Self>) {
        let Some(before) = self
            .session_detail()
            .filter(|detail| detail.page.has_older)
            .and_then(|detail| detail.page.next_before)
        else {
            return;
        };
        self.detail.before = Some(before);
        self.submit_detail(cx);
    }

    /// 展收工具输出或长消息，仅重测该条目并保持视口锚点在该消息附近。
    pub(super) fn toggle_session_message_fold(
        &mut self,
        index: usize,
        ordinal: u32,
        cx: &mut Context<Self>,
    ) {
        let Some(message) = self.detail.messages.get(index) else {
            return;
        };
        if message.ordinal != ordinal || !message.is_foldable() {
            return;
        }
        let expanded = if self.detail.expanded_ordinals.remove(&ordinal) {
            false
        } else {
            self.detail.expanded_ordinals.insert(ordinal);
            true
        };
        let scroll_top = self.detail.transcript_scroll.logical_scroll_top();
        self.detail
            .transcript_scroll
            .remeasure_items(index..index + 1);
        // 若用户在展开后的超长消息内部滚到底部点击「收起」，将锚点对回该条顶部，
        // 避免 offset_in_item 夹紧到折叠后整条高度而把该条顶出视口上方。
        if (!expanded && scroll_top.item_ix == index && scroll_top.offset_in_item > px(0.))
            || scroll_top.item_ix > index
        {
            self.detail.transcript_scroll.scroll_to(ListOffset {
                item_ix: index,
                offset_in_item: px(0.),
            });
        }
        cx.notify();
    }

    /// 键盘滚动虚拟化转录区；步长受 overdraw 约束，避免跨越未测量条目跳位。
    pub(super) fn handle_transcript_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let list_state = &self.detail.transcript_scroll;
        if list_state.item_count() == 0 {
            return false;
        }
        let viewport_h = f32::from(list_state.viewport_bounds().size.height);
        let page_step = (viewport_h * 0.85).clamp(TRANSCRIPT_MIN_PAGE_STEP, TRANSCRIPT_OVERDRAW);
        match key {
            "down" => self.scroll_transcript_by(px(TRANSCRIPT_LINE_STEP), cx),
            "up" => self.scroll_transcript_by(px(-TRANSCRIPT_LINE_STEP), cx),
            "pagedown" => self.scroll_transcript_by(px(page_step), cx),
            "pageup" => self.scroll_transcript_by(px(-page_step), cx),
            "home" => {
                list_state.scroll_to(ListOffset {
                    item_ix: 0,
                    offset_in_item: px(0.),
                });
                cx.notify();
            }
            "end" => {
                list_state.scroll_to_end();
                cx.notify();
            }
            _ => return false,
        }
        true
    }

    fn scroll_transcript_by(&mut self, distance: Pixels, cx: &mut Context<Self>) {
        let list_state = &self.detail.transcript_scroll;
        let current = -list_state.scroll_px_offset_for_scrollbar().y;
        let max = list_state.max_offset_for_scrollbar().y;
        let target = (current + distance).clamp(px(0.), max);
        let clamped = target - current;
        if clamped != px(0.) {
            list_state.scroll_by(clamped);
            cx.notify();
        }
    }

    /// 窄窗 drill-in：pane 在下一帧取代列表后，把焦点移到 pane 的第一个控件。
    fn reveal_session_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.viewport_size().width >= px(crate::theme::SPLIT_WIDTH) {
            return;
        }
        // 离页、重置详情或换会话都会推进详情代次，后台重读列表不应取消焦点转移。
        let guard = self.detail.generation;
        let view = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let _ = view.update(cx, |this, cx| {
                if this.detail.generation != guard
                    || window.viewport_size().width >= px(crate::theme::SPLIT_WIDTH)
                    || this.session_ops_trash_open()
                {
                    return;
                }
                // 原生帧循环中 next_frame 回调早于 draw 执行，直接聚焦返回按钮的专用句柄，
                // 避免在旧帧 tab_stops 中查不到新挂载的 pane 而回卷到侧栏首控件。
                window.focus(&this.session_back_focus, cx);
            });
        });
    }

    /// 窄窗从详情返回列表；下一帧焦点回到列表，选中项仍是原来的行。
    pub(in crate::features::insights) fn back_to_session_list(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let row = self.detail.archive_id.clone();
        self.reset_session_detail();
        self.selected = row;
        let guard = self.detail.generation;
        let view = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let _ = view.update(cx, |this, cx| {
                if this.detail.generation != guard {
                    return;
                }
                window.focus(&this.session_list_focus, cx);
            });
        });
        cx.notify();
    }
}
