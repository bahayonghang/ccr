//! Side pane: CCR trash, the opened session, or a dashed empty state.
//!
//! 优先级：废纸篓 > 详情 > 空态。决策控件（确认、导出、更早的消息）放在可变高度的
//! 消息列表之前，保证分栏 pane 里主按钮与初始焦点在视口内。
use super::{
    column_size, list::session_title, providers::agent_name, reading_panel,
    state::TranscriptMessage,
};
use crate::features::insights::InsightsView;
use crate::{
    locales::{service_error, text},
    shell::{badge, semantics},
    theme::{self, Tone},
};
use ccr_store::sessions::AgentSessionFidelity;
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{
    ActiveTheme, Icon, IconName, Sizable,
    button::{Button, ButtonVariants},
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, App, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement,
    Role, SharedString, StatefulInteractiveElement, Styled, div, list, px,
};

pub(super) fn pane_column(
    view: &mut InsightsView,
    beside: bool,
    window: &mut gpui_kit::Window,
    cx: &mut Context<InsightsView>,
) -> AnyElement {
    let panel = if view.session_ops_trash_open() {
        let trash = view.render_session_trash(window, cx);
        let panel = pane_panel(view, cx);
        let panel = if view.session_trash_empty() {
            panel.flex_none().flex_shrink(1.)
        } else if beside {
            // 宽窗非空废纸篓在 pane 内独立滚动，不向 session-page 冒泡（E5）。
            panel
                .overflow_y_scroll()
                .on_scroll(|_, _, cx| cx.stop_propagation())
        } else {
            // 窄窗废纸篓按内容高度排在列表上方，由外层 session-page 滚动。
            panel.flex_none()
        };
        panel.child(trash).into_any_element()
    } else if view.detail.archive_id.is_some() {
        detail(view, beside, window, cx)
    } else {
        empty_pane(view, cx)
    };
    column_size(panel, beside, 2., theme::DETAIL_MIN_WIDTH).into_any_element()
}

fn pane_panel(
    view: &InsightsView,
    cx: &App,
) -> gpui_kit::base::ObservedElement<gpui_kit::Stateful<Div>> {
    reading_panel("session-pane", cx)
        .flex_1()
        .track_focus(&view.session_pane_focus)
        .tab_stop(false)
        .p(px(theme::SECTION_GAP))
        .gap(px(theme::CONTROL_GAP))
}

// 宽窗未打开会话：说明下一步，只用本页读到的行数。
fn empty_pane(view: &InsightsView, cx: &mut Context<InsightsView>) -> AnyElement {
    let count = view.row_count();
    let body = if crate::locales::is_chinese(cx) {
        format!("本页列出 {count} 条已索引会话。")
    } else if count == 1 {
        "1 indexed session is listed on this page.".to_string()
    } else {
        format!("{count} indexed sessions are listed on this page.")
    };
    badge::empty_panel(
        "session-pane-empty",
        IconName::BookOpen,
        text(
            cx,
            "Select a session to read its messages.",
            "选择一个会话来阅读消息。",
        ),
        body,
        None,
        cx,
    )
    .test_support()
    .into_any_element()
}

fn detail(
    view: &mut InsightsView,
    beside: bool,
    window: &mut gpui_kit::Window,
    cx: &mut Context<InsightsView>,
) -> AnyElement {
    let has_export = view.session_export_open();
    let decisions = detail_decisions(view, beside, has_export, window, cx);
    let messages = transcript(view, has_export, cx);
    pane_panel(view, cx)
        .overflow_hidden()
        .child(decisions)
        .child(messages)
        .into_any_element()
}

// 顶部固定决策区（始终挂载，不随消息列表滚动），单独成帧以控制 Windows 1 MiB UI 栈帧。
// 无导出预览时保持 `flex_shrink_0()` 绝不压缩重叠；导出预览打开时仅允许预览框在 240px 上限内压缩，
// 保证确认、导出按钮与「更早的消息」始终在折叠线以上且不遮挡转录区。
fn detail_decisions(
    view: &mut InsightsView,
    beside: bool,
    has_export: bool,
    window: &mut gpui_kit::Window,
    cx: &mut Context<InsightsView>,
) -> AnyElement {
    let mut area = div()
        .id("session-pane-decisions")
        .test_support()
        .flex()
        .flex_col()
        .gap(px(theme::CONTROL_GAP));
    area = if has_export {
        area.min_h_0().flex_shrink(1.)
    } else {
        area.flex_shrink_0()
    };
    // 窄窗 drill-in 需要明确的返回。
    if !beside {
        area = area.child(
            semantics::button(
                Button::new("insights-back")
                    .icon(IconName::ArrowLeft)
                    .label(text(cx, "Back to list", "返回列表"))
                    .ghost()
                    .on_click(
                        cx.listener(|this, _, window, cx| this.back_to_session_list(window, cx)),
                    ),
                false,
                false,
                cx,
            )
            .self_start(),
        );
    }
    let heading = detail_heading(view, cx);
    area = area.child(heading);
    if let Some(confirmation) = view.render_session_confirmation(window, cx) {
        area = area.child(confirmation);
    }
    if let Some(notice) = fidelity_notice(view, cx) {
        area = area.child(notice);
    }
    if let Some(export) = view.render_session_export(cx) {
        area = area.child(export);
    }
    area.child(read_state(view, cx)).into_any_element()
}

// 头部：标题（16/600，省略）、mono session id、agent · variant 标签；右侧是 Codex 操作。
fn detail_heading(view: &mut InsightsView, cx: &mut Context<InsightsView>) -> AnyElement {
    let row = view.detail.row.clone();
    let (title, session_id) = match &row {
        Some(row) => (session_title(row), row.session_id.clone()),
        None => (
            text(cx, "Session", "会话").to_string(),
            view.detail.archive_id.clone().unwrap_or_default(),
        ),
    };
    let tip: SharedString = title.clone().into();
    let variant = view
        .session_detail()
        .map(|detail| format!("{} · {}", agent_name(detail.agent), detail.variant));
    let mut ident = div()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(theme::CONTROL_GAP))
        .child(
            div()
                .id("session-detail-id")
                .min_w_0()
                .truncate()
                .text_size(crate::theme::text_size(theme::META_SIZE))
                .text_color(cx.theme().muted_foreground)
                .font_family(cx.theme().mono_font_family.clone())
                .text_size(cx.theme().mono_font_size)
                .child(session_id),
        );
    if let Some(variant) = variant {
        ident = ident
            .child(badge::tag("session-detail-variant", variant, Tone::Neutral, cx).test_support());
    }
    let text_block = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(theme::SELECTION_RADIUS))
        .child(
            div()
                .id("session-detail-title")
                .test_support()
                .role(Role::Heading)
                .aria_level(2)
                .min_w_0()
                .truncate()
                .text_size(crate::theme::text_size(theme::SECTION_TITLE_SIZE))
                .font_weight(FontWeight::SEMIBOLD)
                .tooltip(crate::shell::flat_tooltip::flat(tip))
                .child(title),
        )
        .child(ident);
    let heading = div()
        .id("session-detail-heading")
        .test_support()
        .flex_shrink_0()
        .flex()
        .flex_wrap()
        .items_start()
        .justify_between()
        .gap(px(theme::CONTROL_GAP))
        .child(text_block);
    match view.render_session_actions(cx) {
        Some(actions) => heading.child(actions).into_any_element(),
        None => heading.into_any_element(),
    }
}

// partial / locked 时的 Warning 提示条；完整记录不提示。
fn fidelity_notice(view: &InsightsView, cx: &App) -> Option<AnyElement> {
    let fidelity = view.session_detail()?.page.fidelity;
    let line = match fidelity {
        AgentSessionFidelity::Full => return None,
        AgentSessionFidelity::Partial => text(
            cx,
            "Partial record: the provider exposes only part of this transcript.",
            "部分记录：提供方只给出了这段记录的一部分。",
        ),
        AgentSessionFidelity::Locked => text(
            cx,
            "Locked: the provider keeps this transcript unreadable; only the indexed summary is shown.",
            "锁定：提供方的这段记录不可读，这里只显示索引摘要。",
        ),
    };
    let colors = theme::tone_colors(Tone::Warning, cx.theme().mode);
    Some(
        div()
            .id("session-fidelity-notice")
            .test_support()
            .role(Role::Note)
            .aria_label(line)
            .flex_shrink_0()
            .flex()
            .items_start()
            .gap(px(theme::CONTROL_GAP))
            .px(px(theme::CONTROL_GAP + 4.))
            .py(px(theme::CONTROL_GAP))
            .rounded(px(theme::SELECTION_RADIUS))
            .border_1()
            .border_color(colors.edge)
            .bg(colors.fill)
            .text_color(colors.ink)
            .text_size(crate::theme::text_size(theme::META_SIZE))
            .child(
                Icon::new(IconName::TriangleAlert)
                    .size(px(theme::NAV_ICON_SIZE))
                    .text_color(colors.ink),
            )
            .child(div().min_w_0().child(line))
            .into_any_element(),
    )
}

// 读取中 / 失败 / 更早的消息。按钮在消息之前，长记录不会把它挤出视口。
fn read_state(view: &InsightsView, cx: &mut Context<InsightsView>) -> AnyElement {
    let row = div()
        .flex_shrink_0()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(theme::CONTROL_GAP))
        .text_size(crate::theme::text_size(theme::META_SIZE))
        .text_color(cx.theme().muted_foreground);
    if view.detail.loading {
        return row
            .child(text(cx, "Reading the session.", "正在读取会话。"))
            .into_any_element();
    }
    if let Some(error) = view.detail.error {
        return row
            .child(
                div()
                    .text_color(theme::tone_colors(Tone::Danger, cx.theme().mode).ink)
                    .child(service_error(cx, error)),
            )
            .into_any_element();
    }
    let Some(detail) = view.session_detail() else {
        return row.into_any_element();
    };
    let count = detail.page.messages.len();
    let total = view
        .detail
        .row
        .as_ref()
        .map_or(count as u64, |row| row.message_count as u64);
    let tools = view.detail.row.as_ref().map_or(0, |row| row.tool_use_count);
    let counts = if crate::locales::is_chinese(cx) {
        format!("显示 {count} / {total} 条消息 · {tools} 次工具")
    } else {
        format!("{count} of {total} messages shown · {tools} tools")
    };
    let row = row.child(
        div()
            .id("session-detail-counts")
            .test_support()
            .aria_label(counts.clone())
            .font_features(theme::tabular_figures())
            .child(counts),
    );
    if !detail.page.has_older {
        return row.into_any_element();
    }
    row.child(semantics::button(
        Button::new("session-older-messages")
            .label(text(cx, "Earlier messages", "更早的消息"))
            .ghost()
            .small()
            .on_click(cx.listener(|this, _, _, cx| this.older_session_messages(cx))),
        view.detail.loading,
        false,
        cx,
    ))
    .into_any_element()
}

fn transcript(view: &InsightsView, has_export: bool, cx: &mut Context<InsightsView>) -> AnyElement {
    if view.session_detail().is_none() {
        return div().flex_1().min_h_0().into_any_element();
    }
    let virtual_messages = list(
        view.detail.transcript_scroll.clone(),
        cx.processor(|this, index: usize, _, cx| {
            let Some(message) = this.detail.messages.get(index) else {
                return div().into_any_element();
            };
            let expanded = this.detail.is_message_expanded(message.ordinal);
            // 只看相邻角色决定留白，不合并条目；间距由虚拟列表一起测量。
            let gap = if index == 0 {
                0.
            } else if message.role == "user" && this.detail.messages[index - 1].role != "user" {
                theme::TRANSCRIPT_TURN_GAP
            } else {
                theme::TRANSCRIPT_MESSAGE_GAP
            };
            div()
                .w_full()
                .pt(px(gap))
                .child(message_block(index, message, expanded, cx))
                .into_any_element()
        }),
    )
    .size_full();
    let container = div()
        .id("session-transcript")
        .test_support()
        .role(Role::List)
        .aria_label(text(cx, "Session messages", "会话消息"))
        .track_focus(&view.session_transcript_focus)
        .tab_stop(true)
        .flex_1()
        .w_full()
        .rounded(px(theme::SELECTION_RADIUS))
        .border_1()
        .border_color(gpui_kit::transparent_black())
        .focus_visible(|style| style.border_color(cx.theme().ring))
        // 转录区独占滚动所有权：内层 `list` 先在冒泡阶段滚动，随后此处截断冒泡，避免带动外层 session-page（E5）。
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .on_key_down(cx.listener(|this, event: &gpui_kit::KeyDownEvent, _, cx| {
            if event.keystroke.modifiers.modified() {
                return;
            }
            if this.handle_transcript_key(event.keystroke.key.as_str(), cx) {
                cx.stop_propagation();
            }
        }))
        .child(virtual_messages);
    if has_export {
        container.min_h(px(80.)).into_any_element()
    } else {
        container.min_h_0().into_any_element()
    }
}

// 元数据同时生成可见头部与读屏名称；正文不进入标签或提示。
fn message_heading(
    message: &TranscriptMessage,
    primary: bool,
    ink: gpui_kit::Hsla,
    cx: &App,
) -> (AnyElement, String) {
    let colors = cx.theme();
    let (icon, role) = match message.role.as_ref() {
        "user" => (IconName::User, text(cx, "User", "用户").into()),
        "assistant" => (IconName::Bot, text(cx, "Assistant", "助手").into()),
        "tool" => (IconName::SquareTerminal, text(cx, "Tool", "工具").into()),
        "system" => (IconName::Info, text(cx, "System", "系统").into()),
        _ => (IconName::BookOpen, message.role.clone()),
    };
    let clipped_text = message
        .clipped
        .then(|| text(cx, "Clipped in archive", "归档中已截断"));
    let mut a11y_label = role.to_string();
    if let Some(tool) = &message.tool_name {
        a11y_label.push_str(" · ");
        a11y_label.push_str(tool.as_ref());
    }
    if let Some(clipped) = clipped_text {
        a11y_label.push_str(" · ");
        a11y_label.push_str(clipped);
    }
    a11y_label.push_str(" · ");
    a11y_label.push_str(message.when.as_ref());

    // 时间独占右侧，左侧角色与工具名在剩余宽度内换行，警告另起一行。
    let mut names = div()
        .id(("session-message-identity", message.ordinal as usize))
        .test_support()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_wrap()
        .items_start()
        .gap(px(theme::TRANSCRIPT_DETAIL_GAP))
        .child(
            div()
                .min_w_0()
                .max_w_full()
                .text_color(ink)
                .when(primary, |el| {
                    el.text_size(theme::text_size(theme::BODY_SIZE))
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .child(role),
        );
    if let Some(tool) = &message.tool_name {
        names = names.child(
            div()
                .min_w_0()
                .max_w_full()
                .text_color(colors.muted_foreground)
                .font_family(colors.mono_font_family.clone())
                .text_size(colors.mono_font_size)
                .child(tool.clone()),
        );
    }
    let line = div()
        .flex()
        .items_start()
        .gap(px(theme::TRANSCRIPT_DETAIL_GAP))
        .child(
            Icon::new(icon)
                .size(px(theme::NAV_ICON_SIZE))
                .text_color(ink),
        )
        .child(names)
        .child(
            div()
                .id(("session-message-time", message.ordinal as usize))
                .test_support()
                .flex_shrink_0()
                .text_color(colors.muted_foreground)
                .font_features(theme::tabular_figures())
                .child(message.when.clone()),
        );
    let mut head = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(theme::TRANSCRIPT_DETAIL_GAP))
        .text_size(theme::text_size(theme::META_SIZE))
        .whitespace_normal()
        .child(line);
    if let Some(clipped) = clipped_text {
        head = head.child(
            div()
                .id(SharedString::from(format!(
                    "session-message-clipped:{}",
                    message.ordinal
                )))
                .test_support()
                .flex_shrink_0()
                .text_color(theme::tone_colors(Tone::Warning, colors.mode).ink)
                .child(clipped),
        );
    }
    (head.into_any_element(), a11y_label)
}

// 消息和头部独立成帧，控制 Windows UI 栈。正文与预览均只克隆预计算的共享引用。
fn message_block(
    index: usize,
    message: &TranscriptMessage,
    expanded: bool,
    cx: &mut Context<InsightsView>,
) -> AnyElement {
    let primary = matches!(message.role.as_ref(), "user" | "assistant");
    let ink = if primary {
        cx.theme().foreground
    } else {
        cx.theme().muted_foreground
    };
    let (head, a11y_label) = message_heading(message, primary, ink, cx);
    let body = message.displayed_content(expanded);
    let fold_bar = message
        .is_foldable()
        .then(|| message_fold_bar(index, message, expanded, cx));
    div()
        .id(message.element_id.clone())
        .test_support()
        .role(Role::ListItem)
        .aria_label(a11y_label)
        .w_full()
        .flex()
        .flex_col()
        .when(message.role == "user", |el| {
            el.p(px(theme::CONTROL_GAP))
                .rounded(px(theme::INPUT_RADIUS))
                .bg(theme::transcript_prompt_fill(cx))
        })
        .gap(px(theme::TRANSCRIPT_DETAIL_GAP))
        .child(head)
        .child(
            div()
                .min_w_0()
                .w_full()
                .text_size(theme::text_size(theme::BODY_SIZE))
                .text_color(ink)
                .line_height(gpui_kit::relative(if primary { 1.6 } else { 1.4 }))
                .child(body),
        )
        .when_some(fold_bar, |el, bar| el.child(bar))
        .into_any_element()
}

fn fold_toggle_texts(
    expanded: bool,
    is_zh: bool,
    clipped: bool,
    line_count: usize,
    size_label: &str,
) -> (SharedString, SharedString) {
    let (action, aria_action) = match (expanded, is_zh, clipped) {
        (true, true, _) => ("收起", "收起消息"),
        (true, false, _) => ("Collapse", "Collapse message"),
        (false, true, true) => ("展开全文", "展开全文（归档保留部分）"),
        (false, true, false) => ("展开全文", "展开全文"),
        (false, false, true) => ("Expand full message", "Expand full archived message"),
        (false, false, false) => ("Expand full message", "Expand full message"),
    };
    if is_zh {
        (
            format!("{action} · {line_count} 行 · {size_label}").into(),
            format!("{aria_action}，共 {line_count} 行，{size_label}").into(),
        )
    } else {
        (
            format!("{action} · {line_count} lines · {size_label}").into(),
            format!("{aria_action}, {line_count} lines, {size_label}").into(),
        )
    }
}

// 折叠切换条独立成帧：只承载动作与行数/大小规模说明，正文绝不进入按钮标签或无障碍名称。
fn message_fold_bar(
    index: usize,
    message: &TranscriptMessage,
    expanded: bool,
    cx: &mut Context<InsightsView>,
) -> AnyElement {
    let ordinal = message.ordinal;
    let (label, aria) = fold_toggle_texts(
        expanded,
        crate::locales::is_chinese(cx),
        message.clipped,
        message.line_count,
        message.size_label.as_ref(),
    );
    let icon = if expanded {
        IconName::ChevronUp
    } else {
        IconName::ChevronDown
    };
    let toggle = semantics::disclosure(
        semantics::ghost_button(
            Button::new(message.toggle_id.clone())
                .icon(icon)
                .label(label)
                .accessibility_label(aria)
                .small()
                .max_w_full()
                .text_color(cx.theme().primary)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_session_message_fold(index, ordinal, cx);
                })),
            false,
            false,
            cx,
        ),
        expanded,
    );
    let mut bar = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(theme::CONTROL_GAP))
        .child(toggle);
    if message.clipped {
        bar = bar.child(
            div()
                .id(SharedString::from(format!(
                    "session-message-fold-archive-note:{ordinal}"
                )))
                .test_support()
                .text_size(crate::theme::text_size(theme::META_SIZE))
                .text_color(cx.theme().muted_foreground)
                .child(text(cx, "Expands archived copy only", "仅展开归档保留部分")),
        );
    }
    bar.into_any_element()
}
