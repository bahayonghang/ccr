//! Daily request chart, its legend and the virtualized exact-value table.
use super::{
    Node, OverviewView, heading,
    hover_tooltip::HoverTooltipController,
    model::{ChartDayModel, DailyChartModel, ExactRowModel, OverviewReadModel},
    panel, reading_area,
};
use crate::{locales::text, shell::semantics, theme};
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{ActiveTheme, Selectable, button::Button};
use gpui_kit::{
    AnyElement, App, BorderStyle, Bounds, Context, Corners, Edges, FocusHandle, Global,
    InteractiveElement, IntoElement, KeyBinding, ParentElement, Pixels, Point, ScrollStrategy,
    SharedString, StatefulInteractiveElement, Styled, UniformListScrollHandle, Window, actions,
    canvas, div, fill, point, prelude::FluentBuilder, px, quad, size, transparent_black,
    uniform_list,
};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

actions!(overview_exact_table, [ExactNextRow, ExactPrevRow]);

const EXACT_ROW_CONTEXT: &str = "OverviewExactRow";

struct ExactTableKeysBound;
impl Global for ExactTableKeysBound {}

/// Registers `Tab` / `Shift-Tab` navigation bindings for virtualized exact-value rows once per `App`.
pub(super) fn bind_exact_table_keys(cx: &mut App) {
    if cx.has_global::<ExactTableKeysBound>() {
        return;
    }
    cx.set_global(ExactTableKeysBound);
    cx.bind_keys([
        KeyBinding::new("tab", ExactNextRow, Some(EXACT_ROW_CONTEXT)),
        KeyBinding::new("shift-tab", ExactPrevRow, Some(EXACT_ROW_CONTEXT)),
    ]);
}

/// Thin wrapper around `UniformListScrollHandle` preserving familiar scroll accessors.
#[derive(Clone, Default)]
pub(super) struct ExactScrollHandle(UniformListScrollHandle);

impl ExactScrollHandle {
    pub(super) fn new() -> Self {
        Self(UniformListScrollHandle::new())
    }

    pub(super) fn uniform_handle(&self) -> &UniformListScrollHandle {
        &self.0
    }

    pub(super) fn scroll_to_item(&self, index: usize) {
        self.0.scroll_to_item(index, ScrollStrategy::Nearest);
    }

    #[cfg(test)]
    pub(super) fn offset(&self) -> Point<Pixels> {
        self.0.0.borrow().base_handle.offset()
    }

    pub(super) fn max_offset(&self) -> Point<Pixels> {
        self.0.0.borrow().base_handle.max_offset()
    }

    pub(super) fn set_offset(&self, offset: Point<Pixels>) {
        self.0.0.borrow().base_handle.set_offset(offset);
    }
}

/// Fixed row height scaling with the active UI font size (line height 1.5× + 8px padding + 4px focus ring).
fn exact_row_height(cx: &App) -> f32 {
    (f32::from(cx.theme().font_size) * 1.5 + 12.).ceil()
}

fn exact_header_height(cx: &App) -> f32 {
    let meta = f32::from(theme::text_size(theme::META_SIZE).to_pixels(cx.theme().font_size));
    (meta * 1.5 + 8.).ceil()
}

impl OverviewView {
    fn reveal_exact_table_in_page(&self) {
        let table = self.exact_x_scroll.bounds();
        let page = self.scroll.bounds();
        if table.size.height <= px(0.) || page.size.height <= px(0.) {
            return;
        }
        let mut offset = self.scroll.offset();
        if table.top() < page.top() {
            offset.y += page.top() - table.top();
        } else if table.bottom() > page.bottom() {
            offset.y += page.bottom() - table.bottom();
        }
        self.scroll.set_offset(offset);
    }

    fn focus_exact_row(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((focus, _)) = self.exact_rows.get(index) else {
            return;
        };
        let focus = focus.clone();
        self.exact_scroll.scroll_to_item(index);
        self.reveal_exact_table_in_page();
        window.focus(&focus, cx);
        cx.notify();
    }

    /// One focus handle per displayed exact-value row (days and folded quiet runs).
    pub(super) fn sync_exact_focus(
        &mut self,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.exact_rows.truncate(count);
        while self.exact_rows.len() < count {
            let index = self.exact_rows.len();
            let focus = cx.focus_handle().tab_stop(true);
            let subscription = cx.on_focus(&focus, window, move |this, _, cx| {
                // 先在虚拟列表内 reveal 当前行，再把表格视口 reveal 到外层页面滚动区中。
                this.exact_scroll.scroll_to_item(index);
                this.reveal_exact_table_in_page();
                cx.notify();
            });
            self.exact_rows.push((focus, subscription));
        }
    }

    /// The chart panel never stretches. Without a report it is the column's only
    /// panel, so it takes the height difference with the rail.
    pub(super) fn usage_panel(
        &self,
        model: Option<&OverviewReadModel>,
        cx: &mut Context<Self>,
    ) -> Node {
        let frame = panel("overview-usage", cx).min_w_0();
        let Some(model) = model else {
            return frame
                .flex_1()
                .child(heading(text(cx, "Usage and cost", "用量与成本")))
                .child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(if self.loading {
                            text(cx, "Reading the selected period…", "正在读取所选时段…")
                        } else {
                            text(cx, "No report available", "暂无可用报告")
                        }),
                );
        };
        frame.flex_shrink_0().child(self.chart(&model.chart, cx))
    }

    fn chart(&self, chart: &DailyChartModel, cx: &mut Context<Self>) -> gpui_kit::Div {
        let mut title = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(theme::CONTROL_GAP))
            .child(heading(text(cx, "Daily requests", "逐日请求")));
        if let Some(since) = chart.since_label.as_ref() {
            title = title.child(
                div()
                    .id("overview-chart-since")
                    .test_support()
                    .aria_label(since.clone())
                    .text_size(crate::theme::text_size(theme::META_SIZE))
                    .text_color(cx.theme().muted_foreground)
                    .child(since.clone()),
            );
        }
        if let Some(latest) = chart.latest_label.as_ref() {
            title = title.child(
                div()
                    .id("overview-chart-latest")
                    .test_support()
                    .aria_label(latest.clone())
                    .text_size(crate::theme::text_size(theme::META_SIZE))
                    .text_color(cx.theme().muted_foreground)
                    .child(latest.clone()),
            );
        }
        let mut root = div().flex().flex_col().gap(px(theme::CONTROL_GAP)).child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(theme::CONTROL_GAP))
                .child(title)
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(theme::SECTION_GAP))
                        .child(legend(chart, cx))
                        .child(semantics::button(
                            Button::new("overview-exact-toggle")
                                .label(text(cx, "Exact values", "精确数值"))
                                .selected(self.show_exact)
                                .toggled(self.show_exact)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_exact = !this.show_exact;
                                    this.exact_scroll.set_offset(Default::default());
                                    this.exact_x_scroll.set_offset(Default::default());
                                    cx.notify();
                                })),
                            false,
                            false,
                            cx,
                        )),
                ),
        );
        if let Some(empty) = chart.empty_message {
            root = root.child(
                div()
                    .py(px(theme::SECTION_GAP))
                    .text_color(cx.theme().muted_foreground)
                    .child(empty),
            );
        } else {
            root = root.child(
                reading_area("overview-chart-plot", cx)
                    .flex()
                    .flex_col()
                    .gap(px(theme::CONTROL_GAP))
                    .child(bars(chart, &self.chart_tooltip, cx))
                    .child(ticks(chart, cx)),
            );
        }
        root = root.when(self.show_exact, |el| {
            el.child(
                // 不向上外扩，与上方的绘图区实色面留出间隙。
                reading_area("overview-exact-surface", cx)
                    .mt(px(0.))
                    .child(self.exact_table(chart, cx)),
            )
        });
        if let Some(note) = chart.other_requests_note.as_ref() {
            root = root.child(
                div()
                    .text_size(crate::theme::text_size(theme::META_SIZE))
                    .text_color(cx.theme().muted_foreground)
                    .child(note.clone()),
            );
        }
        root
    }

    fn exact_table(&self, chart: &DailyChartModel, cx: &mut Context<Self>) -> impl IntoElement {
        let exact_scroll = self.exact_scroll.clone();
        let exact_x_scroll = self.exact_x_scroll.clone();
        let header_h = exact_header_height(cx);
        let row_h = exact_row_height(cx);
        // 向下取整为整行高度倍数，避免虚拟视口底缘把最后一行数字腰斩裁切。
        let visible_rows = ((240. - header_h) / row_h).floor().max(1.);
        let max_body_h = visible_rows * row_h;
        let row_count = chart.exact_rows.len();
        let body_h = (row_h * row_count as f32).min(max_body_h);

        let mut header = div().flex().items_center().h(px(header_h)).min_w(px(640.));
        for (index, label) in [
            text(cx, "Date", "日期"),
            "Claude Code",
            "Codex",
            "Antigravity",
            "OpenCode",
            text(cx, "Chart total", "图中合计"),
        ]
        .into_iter()
        .enumerate()
        {
            header = header.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(crate::theme::text_size(theme::META_SIZE))
                    .when(index > 0, |cell| cell.text_right())
                    .child(label),
            );
        }

        let mut inner = div().min_w(px(640.)).flex().flex_col().child(header);
        if chart.days_empty {
            inner = inner.child(div().text_color(cx.theme().muted_foreground).child(text(
                cx,
                "Daily breakdown unavailable",
                "逐日明细不可用",
            )));
        } else if row_count > 0 {
            let rows_model = Arc::clone(&chart.exact_rows);
            let list = uniform_list(
                "overview-exact-rows",
                row_count,
                cx.processor(move |this, range: Range<usize>, _, cx| {
                    let row_height = exact_row_height(cx);
                    let total_rows = this.exact_rows.len();
                    let mut out = Vec::with_capacity(range.len());
                    for index in range {
                        let (Some(row), Some((focus, _))) =
                            (rows_model.get(index), this.exact_rows.get(index))
                        else {
                            continue;
                        };
                        let focus = focus.clone();
                        let on_next = cx.listener(move |this, _: &ExactNextRow, window, cx| {
                            if index + 1 < total_rows {
                                this.focus_exact_row(index + 1, window, cx);
                            } else {
                                cx.propagate();
                            }
                        });
                        let on_prev = cx.listener(move |this, _: &ExactPrevRow, window, cx| {
                            if index > 0 {
                                this.focus_exact_row(index - 1, window, cx);
                            } else {
                                cx.propagate();
                            }
                        });
                        out.push(match row {
                            ExactRowModel::Day {
                                id,
                                description,
                                cells,
                            } => day_row(
                                id,
                                description,
                                cells,
                                &focus,
                                row_height,
                                on_next,
                                on_prev,
                                cx,
                            ),
                            ExactRowModel::Quiet { id, description } => {
                                quiet_row(id, description, &focus, row_height, on_next, on_prev, cx)
                            }
                        });
                    }
                    out
                }),
            )
            .track_scroll(self.exact_scroll.uniform_handle())
            .h(px(body_h))
            .w_full();
            inner = inner.child(list);
        }

        div()
            .id("overview-exact-table")
            .test_support()
            .role(gpui_kit::Role::Table)
            .aria_label(text(
                cx,
                "Daily requests by chart source",
                "图表来源逐日请求",
            ))
            .max_h(px(header_h + max_body_h))
            .overflow_x_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.exact_x_scroll)
            .on_scroll(move |event, _, cx| {
                // 内层精确值表在对应方向存在溢出时截断滚轮冒泡，避免与外层 overview-root 双层同向滚动。
                let max_y = exact_scroll.max_offset().y;
                let max_x = exact_x_scroll.max_offset().x;
                let delta = event.delta.pixel_delta(px(20.));
                let vertical = delta.y.abs() >= delta.x.abs();
                if (vertical && max_y > px(0.)) || (!vertical && max_x > px(0.)) {
                    cx.stop_propagation();
                }
            })
            .font_features(theme::tabular_figures())
            .child(inner)
    }
}

fn exact_row(
    id: SharedString,
    description: SharedString,
    focus: &FocusHandle,
    row_height: f32,
    on_next: impl Fn(&ExactNextRow, &mut Window, &mut App) + 'static,
    on_prev: impl Fn(&ExactPrevRow, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Node {
    div()
        .id(id)
        .test_support()
        .key_context(EXACT_ROW_CONTEXT)
        .role(gpui_kit::Role::Row)
        .aria_label(description.clone())
        .aria_value(description)
        .track_focus(focus)
        .tab_stop(true)
        .on_action(on_next)
        .on_action(on_prev)
        .flex()
        .items_center()
        .w_full()
        .min_w(px(640.))
        .h(px(row_height))
        .border_2()
        .border_color(transparent_black())
        .focus(|style| style.border_color(cx.theme().ring))
}

#[allow(clippy::too_many_arguments)]
fn day_row(
    id: &SharedString,
    description: &SharedString,
    cells: &[SharedString; 6],
    focus: &FocusHandle,
    row_height: f32,
    on_next: impl Fn(&ExactNextRow, &mut Window, &mut App) + 'static,
    on_prev: impl Fn(&ExactPrevRow, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let mut row = exact_row(
        id.clone(),
        description.clone(),
        focus,
        row_height,
        on_next,
        on_prev,
        cx,
    );
    for (index, value) in cells.iter().enumerate() {
        row = row.child(
            div()
                .flex_1()
                .min_w_0()
                .when(index > 0, |cell| cell.text_right())
                .child(value.clone()),
        );
    }
    row.into_any_element()
}

fn quiet_row(
    id: &SharedString,
    description: &SharedString,
    focus: &FocusHandle,
    row_height: f32,
    on_next: impl Fn(&ExactNextRow, &mut Window, &mut App) + 'static,
    on_prev: impl Fn(&ExactPrevRow, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    exact_row(
        id.clone(),
        description.clone(),
        focus,
        row_height,
        on_next,
        on_prev,
        cx,
    )
    .text_color(cx.theme().muted_foreground)
    .child(div().flex_1().min_w_0().child(description.clone()))
    .into_any_element()
}

pub(super) fn hit_daily_chart(
    days: &[ChartDayModel],
    compact_gap: bool,
    bounds: Bounds<Pixels>,
    position: Point<Pixels>,
) -> Option<(u64, SharedString)> {
    let count = days.len();
    if count == 0 {
        return None;
    }
    let width = f32::from(bounds.size.width);
    let gap = if compact_gap { 1. } else { 3. };
    let total_gap = gap * count.saturating_sub(1) as f32;
    let col_w = ((width - total_gap) / count as f32).max(0.);
    if col_w <= 0. {
        return None;
    }
    let step = col_w + gap;
    let rel_x = f32::from(position.x - bounds.origin.x);
    if rel_x < 0. || rel_x > width {
        return None;
    }
    let day_index = ((rel_x / step).floor() as usize).min(count - 1);
    let in_col_x = rel_x - day_index as f32 * step;
    if in_col_x > col_w {
        return None;
    }
    let day = days.get(day_index)?;
    let mut cursor_y = f32::from(bounds.bottom());
    let mouse_y = f32::from(position.y);
    for (rev_idx, segment) in day.segments.iter().rev().enumerate() {
        let seg_top = cursor_y - segment.height;
        if mouse_y >= seg_top && mouse_y <= cursor_y {
            let key = ((day_index as u64) << 8) | (rev_idx as u64 + 1);
            return Some((key, segment.detail.clone()));
        }
        cursor_y = seg_top;
    }
    Some(((day_index as u64) << 8, day.detail.clone()))
}

fn bars(chart: &DailyChartModel, tooltip: &HoverTooltipController, cx: &App) -> Node {
    let mode = cx.theme().mode;
    let background = cx.theme().background;
    let border = cx.theme().border;
    let compact_gap = chart.compact_gap;
    let days = Arc::clone(&chart.days);
    let prepaint_tooltip = tooltip.clone();
    let paint_tooltip = tooltip.clone();
    let top_radii = Corners {
        top_left: px(theme::CHART_BAR_RADIUS),
        top_right: px(theme::CHART_BAR_RADIUS),
        bottom_left: px(0.),
        bottom_right: px(0.),
    };
    let top_sep_border = Edges {
        top: px(1.),
        right: px(0.),
        bottom: px(0.),
        left: px(0.),
    };
    let dashed_bottom = Edges {
        top: px(0.),
        right: px(0.),
        bottom: px(1.),
        left: px(0.),
    };
    let chart_canvas = canvas(
        move |bounds, window, _| prepaint_tooltip.prepaint(bounds, window),
        move |bounds, (hitbox, visible_bounds), window, _| {
            let hit_days = Arc::clone(&days);
            paint_tooltip.register_listeners(
                bounds,
                visible_bounds,
                hitbox,
                Rc::new(move |bounds, pos| hit_daily_chart(&hit_days, compact_gap, bounds, pos)),
                window,
            );
            let clip = window.content_mask().bounds;
            if !bounds.intersects(&clip) {
                return;
            }
            for fraction in [0.25_f32, 0.5, 0.75] {
                let line_bounds = Bounds::new(
                    point(
                        bounds.origin.x,
                        bounds.origin.y + px(theme::OVERVIEW_CHART_HEIGHT * fraction),
                    ),
                    size(bounds.size.width, px(1.)),
                );
                if line_bounds.intersects(&clip) {
                    window.paint_quad(fill(line_bounds, border));
                }
            }
            let count = days.len();
            if count == 0 {
                return;
            }
            let gap = if compact_gap { 1. } else { 3. };
            let total_gap = gap * count.saturating_sub(1) as f32;
            let col_w = ((f32::from(bounds.size.width) - total_gap) / count as f32).max(0.);
            if col_w <= 0. {
                return;
            }
            let step = col_w + gap;
            let bottom = bounds.bottom();
            for (index, day) in days.iter().enumerate() {
                let col_x = bounds.origin.x + px(index as f32 * step);
                if day.segments.is_empty() {
                    let dash_bounds =
                        Bounds::new(point(col_x, bottom - px(1.)), size(px(col_w), px(1.)));
                    if dash_bounds.intersects(&clip) {
                        window.paint_quad(quad(
                            dash_bounds,
                            Corners::default(),
                            transparent_black(),
                            dashed_bottom,
                            border,
                            BorderStyle::Dashed,
                        ));
                    }
                    continue;
                }
                let mut cursor_y = bottom;
                for segment in day.segments.iter().rev() {
                    let h = px(segment.height);
                    let seg_top = cursor_y - h;
                    let seg_bounds = Bounds::new(point(col_x, seg_top), size(px(col_w), h));
                    if seg_bounds.intersects(&clip) {
                        // 段间保留 1px 阅读面间隙，其下至少 1px 墨色；仅最上段做小圆角。
                        let radii = if segment.is_top {
                            top_radii
                        } else {
                            Corners::default()
                        };
                        window.paint_quad(quad(
                            seg_bounds,
                            radii,
                            theme::chart_series(segment.series_id, mode),
                            top_sep_border,
                            background,
                            BorderStyle::Solid,
                        ));
                    }
                    cursor_y = seg_top;
                }
            }
        },
    )
    .size_full();

    div()
        .id("overview-chart-bars")
        .test_support()
        .relative()
        .h(px(theme::OVERVIEW_CHART_HEIGHT))
        .border_b_1()
        .border_color(border)
        .child(chart_canvas)
}

// 仅挂载 ≤7 个等宽分桶标签（7D 逐日、长窗口 6 段中点），与原 90 槽几何中心完全一致。
fn ticks(chart: &DailyChartModel, cx: &App) -> Node {
    let mut row = div()
        .id("overview-chart-axis")
        .test_support()
        .flex()
        .gap(px(if chart.compact_gap { 1. } else { 3. }))
        .text_size(crate::theme::text_size(theme::META_SIZE))
        .text_color(cx.theme().muted_foreground);
    for label in &chart.axis_ticks {
        row = row.child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .justify_center()
                .child(div().flex_shrink_0().child(label.clone())),
        );
    }
    row
}

fn legend(chart: &DailyChartModel, cx: &App) -> impl IntoElement {
    let mode = cx.theme().mode;
    let mut row = div()
        .flex()
        .flex_wrap()
        .gap(px(theme::CONTROL_GAP))
        .text_size(crate::theme::text_size(theme::META_SIZE));
    for entry in &chart.legend {
        row = row.child(
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(
                    div()
                        .w(px(8.))
                        .h(px(8.))
                        .rounded(px(theme::CHART_BAR_RADIUS))
                        .bg(theme::chart_series(entry.series_id, mode)),
                )
                .child(entry.title),
        );
    }
    row
}
