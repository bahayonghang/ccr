//! KPI band: cost, requests, tokens and sessions in one ruled panel.
use super::{
    Node, OverviewLink, OverviewView, card,
    model::{KpiBandModel, KpiCellModel, KpiDirection, KpiNoteModel},
};
use crate::{locales::text, shell::semantics, theme};
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{
    ActiveTheme, Icon, IconName, Sizable,
    button::{Button, ButtonVariants},
};
use gpui_kit::{
    App, Context, Div, FocusHandle, InteractiveElement, ParentElement, Pixels,
    StatefulInteractiveElement, Styled, div, px,
};

/// 一格至少放得下这么多字宽（读数字号的倍数）：最长的状态词 “Unavailable” 在 Segoe UI
/// Semibold 下为 5.28em，六位数费用为 5.41em。
const READING_EMS: f32 = 5.5;

/// Arrangement of the four readings.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum KpiLayout {
    /// 2×2。
    Grid,
    /// 一行四格。
    Row,
    /// 竖排四格，平分面板高度。
    Column,
}

/// 四格共用的读数字号：随界面字号缩放，格子放不下时一起收小，但不因此小于默认字号的 28px。
/// 只看格宽，不看当前读数，所以数据变化时字号不变。
fn reading_size(layout: KpiLayout, panel_width: f32, cx: &App) -> Pixels {
    let columns = match layout {
        KpiLayout::Grid => 2.,
        KpiLayout::Row => 4.,
        KpiLayout::Column => 1.,
    };
    // 面板两侧 1px 边框、格间 1px 分隔线、格内两侧 16px 内边距。
    let cell = (panel_width - 2.) / columns - 1. - 2. * theme::SECTION_GAP;
    let scaled = theme::text_size(theme::OVERVIEW_KPI_SIZE).to_pixels(cx.theme().font_size);
    scaled.min(px((cell / READING_EMS).max(theme::OVERVIEW_KPI_SIZE)))
}

/// One panel of `panel_width`, four equal readings separated by hairlines.
#[inline(never)]
pub(super) fn render_kpis(
    model: &KpiBandModel,
    layout: KpiLayout,
    panel_width: f32,
    sessions_focus: &FocusHandle,
    cx: &mut Context<OverviewView>,
) -> Node {
    let size = reading_size(layout, panel_width, cx);
    let cost = kpi_cell(&model.cost, size, sessions_focus, cx);
    let requests = kpi_cell(&model.requests, size, sessions_focus, cx);
    let tokens = kpi_cell(&model.tokens, size, sessions_focus, cx);
    let sessions = kpi_cell(&model.sessions, size, sessions_focus, cx);
    let title = text(cx, "Key figures", "指标");
    let panel = card("overview-kpis", title, cx).flex_shrink_0().flex();
    let hairline = cx.theme().border;
    match layout {
        // 两行，每行第二格左侧 hairline，第二行顶部 hairline。
        KpiLayout::Grid => panel
            .flex_col()
            .child(
                div()
                    .flex()
                    .child(cost)
                    .child(requests.border_l_1().border_color(hairline)),
            )
            .child(
                div()
                    .flex()
                    .border_t_1()
                    .border_color(hairline)
                    .child(tokens)
                    .child(sessions.border_l_1().border_color(hairline)),
            ),
        KpiLayout::Row => panel
            .child(cost)
            .child(requests.border_l_1().border_color(hairline))
            .child(tokens.border_l_1().border_color(hairline))
            .child(sessions.border_l_1().border_color(hairline)),
        // 上下内边距由面板与单元格各出一半：首格标签仍与同一行其他面板的标题齐顶，四格总高
        // 也不会高出绘图区基准太多。
        KpiLayout::Column => {
            let cell = |cell: Div| cell.py(px(theme::SECTION_GAP / 2.));
            let ruled = |next: Div| cell(next).border_t_1().border_color(hairline);
            panel
                .flex_col()
                .py(px(theme::SECTION_GAP / 2.))
                .child(cell(cost))
                .child(ruled(requests))
                .child(ruled(tokens))
                .child(ruled(sessions))
        }
    }
}

/// One read-only cell: 12px muted label, the shared-size reading, and one 12px note.
/// 三行的行高都固定，数字与文字状态混排时基线仍然对齐。
fn kpi_cell(
    cell: &KpiCellModel,
    size: Pixels,
    sessions_focus: &FocusHandle,
    cx: &mut Context<OverviewView>,
) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(4.))
        .p(px(theme::SECTION_GAP))
        .child(
            div()
                .text_size(theme::text_size(theme::META_SIZE))
                .text_color(cx.theme().muted_foreground)
                .child(cell.label),
        )
        .child(reading(cell, size, cx))
        .child(note(&cell.note, sessions_focus, cx))
}

/// A labelled reading whose exact value stays in its accessible value and tooltip.
fn reading(cell: &KpiCellModel, size: Pixels, cx: &App) -> Node {
    let element = div()
        .id(cell.id)
        .test_support()
        .role(gpui_kit::Role::Label)
        .aria_label(cell.detail.clone())
        .aria_value(cell.description.clone())
        .font_features(theme::tabular_figures())
        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
        .text_size(size)
        .line_height(gpui_kit::relative(1.2))
        .whitespace_nowrap()
        .child(cell.reading.clone())
        .tooltip(crate::shell::flat_tooltip::flat(cell.detail.clone()));
    if cell.is_state {
        element.text_color(cx.theme().muted_foreground)
    } else {
        element
    }
}

/// 说明位：原因为纯文字；对比在“较前 N 天”后接中性色的方向符号与百分比。
/// 只有会话归档未更新时带一个链接，指标格本身仍然只读。
fn note(note: &KpiNoteModel, sessions_focus: &FocusHandle, cx: &mut Context<OverviewView>) -> Node {
    let ink = cx.theme().secondary_foreground;
    let element = div()
        .id(note.id.clone())
        .test_support()
        .role(gpui_kit::Role::Label)
        .aria_label(note.description.clone())
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(4.))
        .text_size(theme::text_size(theme::META_SIZE))
        .text_color(cx.theme().muted_foreground)
        .font_features(theme::tabular_figures())
        .child(note.text.clone());
    if let Some(label) = note.sessions_link {
        return element.child(semantics::keyboard_ring(
            Button::new("overview-open-sessions")
                .track_focus(sessions_focus)
                .label(label)
                .link()
                .xsmall()
                .on_click(cx.listener(|this, _, _, cx| this.open(OverviewLink::Sessions, cx))),
        ));
    }
    let Some(change) = &note.change else {
        return element;
    };
    let arrow = change.direction.map(|direction| {
        Icon::new(match direction {
            KpiDirection::Up => IconName::ArrowUp,
            KpiDirection::Down => IconName::ArrowDown,
        })
        .size(theme::text_size(theme::META_SIZE))
        .text_color(ink)
    });
    element.child(
        div()
            .flex()
            .items_center()
            .gap(px(2.))
            .text_color(ink)
            .children(arrow)
            .child(change.amount.clone()),
    )
}
