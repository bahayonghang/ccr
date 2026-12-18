//! Shared flat surface cards, outlined controls and KPI tiles for the check-in workbench.
//!
//! 所有颜色均来自 `theme` 与 `cx.theme()`，不写任何硬编码十六进制色值，以符合 `style_guard`。
use crate::{shell::semantics, theme};
use gpui_kit::component::{ActiveTheme, button::Button};
use gpui_kit::{App, Div, FontWeight, Hsla, ParentElement, Styled, div, px};

/// Opaque flat reading card with 1px `divider` border and `PANEL_RADIUS`.
pub(super) fn surface_card(cx: &App) -> Div {
    let layers = theme::layers(cx);
    div()
        .min_w_0()
        .rounded(px(theme::PANEL_RADIUS))
        .bg(layers.sheet_solid.color())
        .border_1()
        .border_color(layers.divider.color())
}

/// Bordered secondary button without shadow, keeping ghost buttons reserved for low-emphasis links.
pub(super) fn outlined_button(button: Button, disabled: bool, busy: bool, cx: &App) -> Button {
    semantics::button(
        button
            .outline()
            .border_color(cx.theme().input)
            .shadow_none(),
        disabled,
        busy,
        cx,
    )
}

/// Compact KPI tile with muted label and large tabular numeral colored by semantic ink.
pub(super) fn kpi_tile(label: &str, value: String, ink: Hsla, cx: &App) -> Div {
    let layers = theme::layers(cx);
    div()
        .flex_1()
        .min_w(px(108.))
        .flex()
        .flex_col()
        .gap(px(1.))
        .px(px(10.))
        .py(px(4.))
        .rounded(px(theme::INPUT_RADIUS))
        .bg(layers.well.color())
        .border_1()
        .border_color(layers.divider.color())
        .child(
            div()
                .text_size(theme::text_size(theme::META_SIZE))
                .text_color(cx.theme().muted_foreground)
                .child(label.to_owned()),
        )
        .child(
            div()
                .text_size(theme::text_size(18.))
                .font_weight(FontWeight::SEMIBOLD)
                .font_features(theme::tabular_figures())
                .text_color(ink)
                .child(value),
        )
}
