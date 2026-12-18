//! Shared flat surface cards, outlined controls and KPI tiles for the check-in workbench.
//!
//! 所有颜色均来自 `theme` 与 `cx.theme()`，不写任何硬编码十六进制色值，以符合 `style_guard`。
use crate::{
    shell::{flat_tooltip, semantics},
    theme,
};
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{ActiveTheme, button::Button};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, Canvas, Div, FontWeight, Hsla, InteractiveElement, ParentElement, PathBuilder, Role,
    SharedString, StatefulInteractiveElement, Styled, canvas, div, point, px, relative,
};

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

/// One plotted sample along a check-in time series (`value: None` breaks the line across gaps).
pub(super) struct PlotPoint {
    pub id: String,
    pub date_label: String,
    pub tooltip: String,
    pub value: Option<f64>,
    pub dot_color: Hsla,
}

fn format_tick(value: f64) -> String {
    if !value.is_finite() {
        return "—".to_owned();
    }
    let rounded = format!("{value:.4}");
    rounded
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}

fn series_polyline(ys: Vec<Option<f32>>, ink: Hsla) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            if ys.is_empty() {
                return;
            }
            let spacing = bounds.size.width / ys.len() as f32;
            let position = |index: usize, y| {
                point(
                    bounds.left() + spacing * (index as f32 + 0.5),
                    bounds.top() + px(y),
                )
            };
            let mut line = PathBuilder::stroke(px(2.));
            for (index, pair) in ys.windows(2).enumerate() {
                if let [Some(from), Some(to)] = pair {
                    line.move_to(position(index, *from));
                    line.line_to(position(index + 1, *to));
                }
            }
            if let Ok(path) = line.build() {
                window.paint_path(path, ink);
            }
        },
    )
    .absolute()
    .size_full()
}

/// Reusable plotted line chart with Y-axis ticks, gridlines, gap-aware polyline and flat tooltips.
pub(super) fn line_chart(
    id: String,
    aria_label: String,
    points: Vec<PlotPoint>,
    plot_height: f32,
    line_color: Hsla,
    cx: &App,
) -> Div {
    let layers = theme::layers(cx);
    let pad = 8.0_f32;
    let (min, max) = points
        .iter()
        .filter_map(|p| p.value.filter(|v| v.is_finite()))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
            (lo.min(v), hi.max(v))
        });
    let y_of = |v: f64| -> f32 {
        let ratio = if !min.is_finite() || !max.is_finite() || min == max {
            0.5
        } else {
            let scale = min.abs().max(max.abs());
            if scale == 0. {
                0.5
            } else {
                ((max / scale - v / scale) / (max / scale - min / scale)).clamp(0., 1.)
            }
        };
        pad + ratio as f32 * (plot_height - pad * 2.).max(1.)
    };
    let ticks: Vec<(f32, String)> = if !min.is_finite() {
        Vec::new()
    } else if min == max {
        vec![(y_of(min), format_tick(min))]
    } else {
        let mid = min + (max - min) * 0.5;
        vec![
            (y_of(max), format_tick(max)),
            (y_of(mid), format_tick(mid)),
            (y_of(min), format_tick(min)),
        ]
    };
    let mut y_labels = div()
        .relative()
        .w(px(52.))
        .h(px(plot_height))
        .flex_shrink_0();
    let mut grid = div().absolute().size_full();
    for (y, text_val) in ticks {
        y_labels = y_labels.child(
            div()
                .absolute()
                .right(px(6.))
                .top(px((y - 7.).max(0.)))
                .text_size(theme::text_size(theme::META_SIZE - 1.))
                .text_color(cx.theme().muted_foreground)
                .font_features(theme::tabular_figures())
                .child(text_val),
        );
        grid = grid.child(
            div()
                .absolute()
                .top(px(y))
                .w_full()
                .h(px(1.))
                .bg(layers.divider.color()),
        );
    }
    let ys: Vec<Option<f32>> = points
        .iter()
        .map(|p| p.value.filter(|v| v.is_finite()).map(y_of))
        .collect();
    let mut slots = div()
        .id(SharedString::from(id))
        .test_support()
        .role(Role::Group)
        .aria_label(aria_label)
        .relative()
        .h(px(plot_height))
        .w_full()
        .flex()
        .rounded(px(theme::SELECTION_RADIUS))
        .bg(layers.well.color())
        .child(grid)
        .child(series_polyline(ys.clone(), line_color));
    let count = points.len();
    let marks = count.min(4);
    let mut dates = div().flex().pl(px(52.)).pt(px(2.));
    for (index, (pt, y)) in points.into_iter().zip(ys).enumerate() {
        let show_date =
            marks > 0 && (0..marks).any(|mark| (2 * mark + 1) * count / (2 * marks) == index);
        dates = dates.child(div().flex_1().min_w_0().flex().justify_center().when(
            show_date,
            |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .text_size(theme::text_size(theme::META_SIZE - 1.))
                        .text_color(cx.theme().muted_foreground)
                        .font_features(theme::tabular_figures())
                        .child(pt.date_label),
                )
            },
        ));
        let dot_color = pt.dot_color;
        let dot_id = pt.id;
        let tooltip = pt.tooltip;
        slots = slots.child(
            div()
                .id(SharedString::from(format!("slot-{dot_id}")))
                .flex_1()
                .min_w_0()
                .relative()
                .h_full()
                .hover(|style| style.bg(cx.theme().muted.opacity(0.35)))
                .tooltip(flat_tooltip::flat(tooltip.clone()))
                .when_some(y, |slot, y| {
                    slot.child(
                        div()
                            .id(SharedString::from(dot_id))
                            .test_support()
                            .role(Role::Label)
                            .aria_label(tooltip)
                            .absolute()
                            .left(relative(0.5))
                            .ml(px(-3.))
                            .top(px(y - 3.))
                            .size(px(6.))
                            .rounded(px(3.))
                            .bg(dot_color),
                    )
                }),
        );
    }
    div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .child(
            div()
                .flex()
                .w_full()
                .child(y_labels)
                .child(div().flex_1().min_w_0().child(slots)),
        )
        .child(dates)
}
