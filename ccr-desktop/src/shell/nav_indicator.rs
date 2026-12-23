//! Shared Fluent navigation selection visual language (DESIGN.md Sidebar & Settings).
//!
//! Renders the neutral `6px`-rounded selection row together with the `3px`-wide
//! left-edge rounded accent indicator pill (`1.5px` radius, `8px` vertical inset)
//! shared by the main app sidebar and the Settings inner navigation rail.

use crate::theme;
use gpui_kit::component::ActiveTheme;
use gpui_kit::{App, Div, Styled, div, px};

/// Corner radius of a Fluent navigation row (`6px`).
pub const NAV_SELECTION_RADIUS: f32 = 6.;
/// Width of the left-edge active accent pill (`3px`).
pub const NAV_INDICATOR_WIDTH: f32 = 3.;
/// End-cap corner radius of the active accent pill (`1.5px`).
pub const NAV_INDICATOR_RADIUS: f32 = 1.5;
/// Vertical inset from top and bottom edges of the navigation row (`8px`).
pub const NAV_INDICATOR_INSET_Y: f32 = 8.;

/// Build the `3px` left-edge rounded accent indicator pill. Positioned
/// absolutely at `left(0)` inside a `relative()` navigation row so sibling icon
/// horizontal alignment (`10px` inset in the main sidebar) stays invariant.
pub fn left_pill(cx: &App) -> Div {
    let style = row_style(cx);
    div()
        .absolute()
        .left(px(0.))
        .top(px(NAV_INDICATOR_INSET_Y))
        .bottom(px(NAV_INDICATOR_INSET_Y))
        .w(px(NAV_INDICATOR_WIDTH))
        .rounded(px(NAV_INDICATOR_RADIUS))
        .bg(style.indicator)
}

/// Neutral fill palette for Fluent navigation rows (`hover`, `pressed`,
/// `selected`) plus the active accent pill color.
#[derive(Clone, Copy)]
pub struct NavRowStyle {
    pub hover: gpui_kit::Hsla,
    pub pressed: gpui_kit::Hsla,
    pub selected: gpui_kit::Hsla,
    pub indicator: gpui_kit::Hsla,
}

/// Row style on the content `sheet` (the Settings rail and in-page lists).
pub fn row_style(cx: &App) -> NavRowStyle {
    style(theme::nav_colors(cx), cx)
}

/// Row style of the main sidebar, which paints directly on the window material.
pub fn sidebar_row_style(cx: &App) -> NavRowStyle {
    style(theme::sidebar_nav_colors(cx), cx)
}

fn style(nav: theme::NavColors, cx: &App) -> NavRowStyle {
    NavRowStyle {
        hover: nav.hover,
        pressed: nav.pressed,
        selected: nav.selected,
        indicator: cx.theme().primary,
    }
}
