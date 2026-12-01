//! KPI band: cost, requests, tokens and sessions in one ruled panel.
use super::{
    Node,
    model::{KpiBandModel, KpiCellModel},
};
use crate::theme;
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{ActiveTheme, tooltip::Tooltip};
use gpui_kit::{
    App, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div, px,
};

/// One panel, four columns separated by hairlines; cost is the primary reading.
pub(super) fn render_kpis(model: &KpiBandModel, stacked: bool, cx: &App) -> Node {
    let cost = kpi_cell(&model.cost, cx);
    let requests = kpi_cell(&model.requests, cx);
    let tokens = kpi_cell(&model.tokens, cx);
    let sessions = kpi_cell(&model.sessions, cx);
    let mut panel = div()
        .id("overview-kpis")
        .test_support()
        .flex_shrink_0()
        .flex()
        .bg(cx.theme().background)
        .border_1()
        .border_color(cx.theme().border)
        .rounded(px(theme::PANEL_RADIUS));
    let hairline = cx.theme().border;
    if stacked {
        // 窄宽 2×2：两行，每行第二格左侧 hairline，第二行顶部 hairline。
        panel = panel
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
            );
    } else {
        panel = panel
            .child(cost)
            .child(requests.border_l_1().border_color(hairline))
            .child(tokens.border_l_1().border_color(hairline))
            .child(sessions.border_l_1().border_color(hairline));
    }
    panel
}

/// A KPI column: 12px muted label, the reading, and a 12px note from real data.
fn kpi_cell(cell: &KpiCellModel, cx: &App) -> gpui_kit::Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(4.))
        .p(px(theme::SECTION_GAP))
        .child(
            div()
                .text_size(crate::theme::text_size(theme::META_SIZE))
                .text_color(cx.theme().muted_foreground)
                .child(cell.label),
        )
        .child(reading(cell))
        .child(
            div()
                .text_size(crate::theme::text_size(theme::META_SIZE))
                .text_color(cx.theme().muted_foreground)
                .child(cell.note.clone()),
        )
}

/// A labelled reading whose exact value stays in its accessible value and tooltip.
fn reading(cell: &KpiCellModel) -> Node {
    let description = cell.description.clone();
    let weight = if cell.semibold {
        gpui_kit::FontWeight::SEMIBOLD
    } else {
        gpui_kit::FontWeight::MEDIUM
    };
    div()
        .id(cell.id)
        .test_support()
        .role(gpui_kit::Role::Label)
        .aria_label(description.clone())
        .aria_value(description.clone())
        .font_features(theme::tabular_figures())
        .font_weight(weight)
        .text_size(theme::text_size(cell.size))
        .line_height(gpui_kit::relative(1.2))
        .child(cell.short.clone())
        .tooltip(move |window, cx| Tooltip::new(description.clone()).build(window, cx))
}
