//! Platform comparison: one row per source on a shared scale, most requests first.
use super::{
    Node, OverviewLink, OverviewView,
    geometry::HeightRange,
    heading,
    model::{PlatformListModel, PlatformReadingModel, PlatformRestModel, PlatformRowModel},
    panel, reading_area,
};
use crate::{locales::text, theme};
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::ActiveTheme;
use gpui_kit::{
    App, Bounds, Context, Div, Hsla, InteractiveElement, IntoElement, ParentElement, Pixels, Role,
    SharedString, StatefulInteractiveElement, Styled, Window, canvas, div, fill, point, px, size,
};
use std::sync::Arc;

const COLUMN_GAP: f32 = theme::CONTROL_GAP;
/// 名称列在 396px 面板的大字号下收窄；下限仍放得下色块与最长的平台名 “Claude Code”。
const NAME_WIDTH: f32 = 112.;
const NAME_MIN_WIDTH: f32 = 92.;
/// 放得下折成两行的“逐日趋势 / Daily trend”。
const TREND_MIN_WIDTH: f32 = 44.;
/// 六位分组数字，百万起缩写。
const REQUESTS_WIDTH: f32 = 60.;
const SHARE_WIDTH: f32 = 36.;
const TREND_BAR_MAX: f32 = 24.;
/// 行上的焦点描边宽度；列标题和说明行留出同样的边距，左右才与行对齐。
const ROW_BORDER: f32 = 2.;

impl OverviewView {
    /// The totals row and the "no records" line keep their height; platform rows
    /// share what is left within `row_height`, and trends follow the painted row.
    #[inline(never)]
    pub(super) fn platform_list(
        &self,
        list: &PlatformListModel,
        row_height: HeightRange,
        cx: &mut Context<Self>,
    ) -> Node {
        let title = text(cx, "Platform comparison", "平台对比");
        // 列标题、各行与“没有记录”同在一块实色区；行内缩于实色区，悬停底和焦点环不碰圆角。
        let mut body = reading_area("overview-platforms-surface", cx)
            .flex_auto()
            .flex()
            .flex_col();
        if !list.rows.is_empty() {
            body = body.child(column_titles(cx));
        }
        for row in &list.rows {
            body = body.child(platform_row(row, list.daily_max, row_height, cx));
        }
        if let Some(rest) = &list.rest {
            body = body.child(rest_row(rest, row_height.min, cx));
        }
        if let Some(unrecorded) = &list.unrecorded {
            body = body.child(unrecorded_line(unrecorded, !list.rows.is_empty(), cx));
        }
        panel("overview-platforms", cx)
            .role(Role::Group)
            .aria_label(title)
            .min_w_0()
            .flex_shrink_0()
            .gap(px(theme::CONTROL_GAP))
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(theme::CONTROL_GAP))
                    .child(heading(title))
                    .children(list.scale_note.as_ref().map(|note| scale_note(note, cx))),
            )
            .child(body)
    }
}

fn scale_note(note: &SharedString, cx: &App) -> Node {
    div()
        .id("overview-platforms-scale")
        .test_support()
        .role(Role::Label)
        .aria_label(note.clone())
        .text_size(theme::text_size(theme::META_SIZE))
        .text_color(cx.theme().muted_foreground)
        .min_w_0()
        .child(note.clone())
}

/// 名称、趋势、请求、占比四列；列标题、平台行与合计行共用同一组宽度。
fn columns(
    name: impl Styled + IntoElement,
    trend: impl IntoElement,
    requests: impl IntoElement,
    share: impl IntoElement,
) -> Div {
    let cell = |width| {
        div()
            .w(theme::text_size(width))
            .flex_shrink_0()
            .text_right()
            .whitespace_nowrap()
    };
    div()
        .size_full()
        .flex()
        .items_center()
        .gap(px(COLUMN_GAP))
        .px(px(theme::CONTROL_GAP))
        // 按钮行默认行高等于字号，名称裁剪时会切掉 g、p 的下伸部；改回正文行高，与只读行一致。
        .line_height(gpui_kit::phi())
        .font_features(theme::tabular_figures())
        .child(
            name.w(theme::text_size(NAME_WIDTH))
                .min_w(theme::text_size(NAME_MIN_WIDTH))
                .flex_shrink(1.),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(TREND_MIN_WIDTH))
                .self_stretch()
                .child(trend),
        )
        .child(cell(REQUESTS_WIDTH).child(requests))
        .child(cell(SHARE_WIDTH).child(share))
}

fn column_titles(cx: &App) -> Div {
    div()
        .flex_shrink_0()
        .px(px(ROW_BORDER))
        .pb(px(4.))
        .text_size(theme::text_size(theme::META_SIZE))
        .text_color(cx.theme().muted_foreground)
        .child(columns(
            div().child(text(cx, "Platform", "平台")),
            text(cx, "Daily trend", "逐日趋势"),
            text(cx, "Requests", "请求"),
            text(cx, "Share", "占比"),
        ))
}

fn row_frame(cx: &App) -> Div {
    div()
        .flex_shrink_0()
        .border_t_1()
        .border_color(cx.theme().border)
}

/// 有工作台的行是按钮；其他行只读，没有悬停、焦点或点击。
#[inline(never)]
fn platform_row(
    row: &PlatformRowModel,
    daily_max: i64,
    height: HeightRange,
    cx: &mut Context<OverviewView>,
) -> Div {
    let ink = theme::chart_series(&row.source, cx.theme().mode);
    let name = div()
        .flex()
        .items_center()
        .gap(px(theme::CONTROL_GAP))
        .child(
            div()
                .size(px(theme::DOT_SIZE))
                .flex_shrink_0()
                .rounded(px(theme::CHART_BAR_RADIUS))
                .bg(ink),
        )
        .child(
            div()
                .id(row.name_id.clone())
                .test_support()
                .min_w_0()
                .truncate()
                .child(row.title.clone()),
        );
    let content = columns(
        name,
        trend(row, daily_max, ink, cx),
        reading_cell(&row.id, "requests", &row.reading.requests),
        reading_cell(&row.id, "share", &row.reading.share),
    );
    let frame = row_frame(cx)
        .flex_1()
        .min_h(px(height.min))
        .max_h(px(height.max));
    let Some(platform) = row.destination else {
        return frame.child(read_only(row.id.clone(), &row.reading).child(content));
    };
    frame.child(
        gpui_kit::base::Button::new(row.id.clone())
            .accessibility_label(row.reading.description.clone())
            .size_full()
            .rounded(px(theme::SELECTION_RADIUS))
            .border(px(ROW_BORDER))
            .border_color(gpui_kit::transparent_black())
            .hover(|style| style.bg(cx.theme().muted))
            .focus_visible(|style| style.border_color(cx.theme().ring))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open(OverviewLink::Platform(platform), cx);
            }))
            .child(content),
    )
}

/// 透明描边与按钮行等宽，两种行的列因此对齐。
fn read_only(id: SharedString, reading: &PlatformReadingModel) -> Node {
    div()
        .id(id)
        .test_support()
        .role(Role::Label)
        .aria_label(reading.description.clone())
        .size_full()
        .border(px(ROW_BORDER))
        .border_color(gpui_kit::transparent_black())
}

/// 数字所在的格子。
fn reading_cell(row: &SharedString, column: &str, text: &SharedString) -> Node {
    div()
        .id(SharedString::from(format!("{row}-{column}")))
        .test_support()
        .child(text.clone())
}

fn rest_row(rest: &PlatformRestModel, height: f32, cx: &App) -> Div {
    row_frame(cx)
        .h(px(height))
        .text_color(cx.theme().secondary_foreground)
        .child(
            read_only("overview-platforms-rest".into(), &rest.reading).child(columns(
                div()
                    .id("overview-platforms-rest-name")
                    .test_support()
                    .whitespace_nowrap()
                    .child(rest.title.clone()),
                div(),
                rest.reading.requests.clone(),
                rest.reading.share.clone(),
            )),
        )
}

fn unrecorded_line(line: &SharedString, divided: bool, cx: &App) -> Node {
    let element = div()
        .id("overview-platforms-none")
        .test_support()
        .role(Role::Label)
        .aria_label(line.clone())
        .flex_shrink_0()
        .text_size(theme::text_size(theme::META_SIZE))
        .text_color(cx.theme().muted_foreground)
        .child(line.clone());
    if divided {
        element
            .border_t_1()
            .border_color(cx.theme().border)
            .px(px(theme::CONTROL_GAP + ROW_BORDER))
            .pt(px(theme::CONTROL_GAP))
    } else {
        element
    }
}

pub(super) fn trend(
    row: &PlatformRowModel,
    daily_max: i64,
    ink: Hsla,
    cx: &App,
) -> impl IntoElement + use<> {
    let daily = Arc::clone(&row.daily);
    div().size_full().py(px(theme::CONTROL_GAP)).child(
        div()
            .size_full()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .id(row.trend_id.clone())
                    .test_support()
                    .size_full()
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, (), window, _| {
                                paint_trend(&daily, daily_max, ink, bounds, window);
                            },
                        )
                        .size_full(),
                    ),
            ),
    )
}

/// 柱高按绘制时的实际高度和共用最大值计算；非零值至少 1px，避免看起来像 0。
fn paint_trend(
    daily: &[i64],
    daily_max: i64,
    ink: Hsla,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) {
    let clip = window.content_mask().bounds;
    if daily.is_empty() || daily_max <= 0 || !bounds.intersects(&clip) {
        return;
    }
    let slot = f32::from(bounds.size.width) / daily.len() as f32;
    let gap = if slot >= 3. { 1. } else { 0. };
    let width = (slot - gap).min(TREND_BAR_MAX);
    if width <= 0. {
        return;
    }
    let height = f32::from(bounds.size.height);
    for (index, value) in daily.iter().enumerate() {
        if *value <= 0 {
            continue;
        }
        let bar = px((*value as f32 / daily_max as f32 * height).max(1.));
        let x = bounds.left() + px(slot * index as f32 + (slot - width) / 2.);
        let bar = Bounds::new(point(x, bounds.bottom() - bar), size(px(width), bar));
        if bar.intersects(&clip) {
            window.paint_quad(fill(bar, ink));
        }
    }
}
