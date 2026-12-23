//! Platform band: a sparkline cell per platform with daily records, one cell for the rest.
use super::{
    Node, card,
    model::{
        InlineMetricModel, PlatformBandModel, QuietPlatformModel, RecordedPlatformModel,
        SparklineBarModel,
    },
    reading_area,
};
use crate::theme;
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::ActiveTheme;
use gpui_kit::{
    App, Bounds, InteractiveElement, IntoElement, ParentElement, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, canvas, div, fill, point, prelude::FluentBuilder, px, size,
};
use std::sync::Arc;

/// Platforms with daily records get a sparkline cell; the rest share one
/// compact "Other sources" cell with their reason (never zero-filled).
pub(super) fn render_platforms(
    band: &PlatformBandModel,
    scroll: &ScrollHandle,
    cx: &App,
) -> gpui_kit::AnyElement {
    let mut container = card("overview-platform-band", cx)
        .w_full()
        .flex_shrink_0()
        .flex()
        .overflow_x_scroll()
        // 竖向滚轮只滚整页，不顺带横移平台带。
        .restrict_scroll_to_axis()
        .track_scroll(scroll);
    for (index, platform) in band.recorded.iter().enumerate() {
        container = container.child(platform_cell(platform, index > 0, cx));
    }
    if !band.quiet.is_empty() {
        container = container.child(other_sources(
            &band.quiet,
            band.other_sources_heading,
            !band.recorded.is_empty(),
            cx,
        ));
    }
    container.into_any_element()
}

/// Compact label/value row used inside platform cells.
fn inline_metric(metric: &InlineMetricModel, cx: &App) -> gpui_kit::Div {
    let description = metric.description.clone();
    div()
        .min_w_0()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(theme::CONTROL_GAP))
        .child(
            div()
                .text_size(crate::theme::text_size(theme::META_SIZE))
                .text_color(cx.theme().muted_foreground)
                .child(metric.label),
        )
        .child(
            div()
                .id(metric.id.clone())
                .test_support()
                .role(gpui_kit::Role::Label)
                .aria_label(description.clone())
                .aria_value(description.clone())
                .font_features(theme::tabular_figures())
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .text_right()
                .child(metric.short.clone())
                .tooltip(crate::shell::flat_tooltip::flat(description)),
        )
}

fn platform_cell(platform: &RecordedPlatformModel, divided: bool, cx: &App) -> gpui_kit::Div {
    let ink = theme::platform_color(&platform.platform_id, cx.theme().mode);
    div()
        .relative()
        .min_w(px(theme::SPARK_CELL_MIN_WIDTH))
        .flex_1()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(theme::CONTROL_GAP))
        .p(px(theme::SECTION_GAP))
        .when(divided, |cell| {
            cell.border_l_1().border_color(cx.theme().border)
        })
        .child(
            div()
                .absolute()
                .top_0()
                // 身份色条避开卡片圆角。
                .left(px(theme::CARD_RADIUS))
                .right(px(theme::CARD_RADIUS))
                .h(px(2.))
                .bg(ink),
        )
        .child(
            div()
                .text_size(crate::theme::text_size(theme::META_SIZE))
                .text_color(cx.theme().muted_foreground)
                .child(platform.title.clone()),
        )
        .child(
            reading_area(
                SharedString::from(format!("overview-sparkline-{}", platform.platform_id)),
                cx,
            )
            .child(sparkline(
                &platform.sparkline_bars,
                platform.sparkline_compact_gap,
                ink,
                cx,
            )),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(theme::CONTROL_GAP))
                .child(inline_metric(&platform.requests, cx))
                .child(inline_metric(&platform.tokens, cx)),
        )
}

fn other_sources(
    quiet: &[QuietPlatformModel],
    heading: &'static str,
    divided: bool,
    cx: &App,
) -> Node {
    let mut cell = div()
        .id("overview-other-sources")
        .test_support()
        .min_w(px(theme::SPARK_CELL_MIN_WIDTH))
        .flex_1()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(4.))
        .p(px(theme::SECTION_GAP))
        .text_size(crate::theme::text_size(theme::META_SIZE))
        .when(divided, |cell| {
            cell.border_l_1().border_color(cx.theme().border)
        })
        .child(div().text_color(cx.theme().muted_foreground).child(heading));
    for platform in quiet {
        cell = cell.child(
            div()
                .id(platform.id.clone())
                .test_support()
                .aria_label(platform.description.clone())
                .text_color(cx.theme().secondary_foreground)
                .child(platform.description.clone()),
        );
    }
    cell
}

fn sparkline(
    bars: &Arc<[SparklineBarModel]>,
    compact_gap: bool,
    ink: gpui_kit::Hsla,
    cx: &App,
) -> gpui_kit::Div {
    let row = div()
        .h(px(theme::SPARK_HEIGHT))
        .w_full()
        .min_w_0()
        .border_b_1()
        .border_color(cx.theme().border);
    if bars.is_empty() {
        // 只有有逐日记录的平台才单独成格；此分支仅作防御，绘制虚线空基线。
        return row.border_dashed();
    }
    let subtle = theme::sparkline_neutral(cx.theme().mode);
    let bars = Arc::clone(bars);
    row.child(
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let clip = window.content_mask().bounds;
                if !bounds.intersects(&clip) || bars.is_empty() {
                    return;
                }
                let count = bars.len();
                let gap = if compact_gap { 0. } else { 1. };
                let total_gap = gap * count.saturating_sub(1) as f32;
                let width = f32::from(bounds.size.width);
                let bar_w = ((width - total_gap) / count as f32).max(0.);
                if bar_w <= 0. {
                    return;
                }
                let step = bar_w + gap;
                let bottom = bounds.bottom();
                for (index, bar) in bars.iter().enumerate() {
                    if bar.height <= 0. {
                        continue;
                    }
                    let x = bounds.origin.x + px(index as f32 * step);
                    let h = px(bar.height);
                    let bar_bounds = Bounds::new(point(x, bottom - h), size(px(bar_w), h));
                    if bar_bounds.intersects(&clip) {
                        window.paint_quad(fill(bar_bounds, if bar.is_peak { ink } else { subtle }));
                    }
                }
            },
        )
        .size_full(),
    )
}
