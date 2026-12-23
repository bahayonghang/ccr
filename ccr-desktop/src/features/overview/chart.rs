//! Daily request chart, its legend and the virtualized exact-value table.
use super::{
    Node, OverviewView,
    daily::{DailyChartModel, ExactRowModel, total_title},
    geometry::{HeightRange, HeightSpan},
    heading,
    model::OverviewReadModel,
    panel,
    plot::plot,
    reading_area,
};
use crate::{
    locales::{Language, text},
    shell::semantics,
    theme,
};
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{ActiveTheme, Selectable, button::Button};
use gpui_kit::{
    AnyElement, App, Context, FocusHandle, Global, InteractiveElement, IntoElement, KeyBinding,
    ParentElement, Pixels, Point, ScrollStrategy, SharedString, StatefulInteractiveElement, Styled,
    Subscription, UniformListScrollHandle, Window, actions, div, prelude::FluentBuilder, px,
    transparent_black, uniform_list,
};
use std::{collections::HashMap, ops::Range, sync::Arc};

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
    /// 内容更新后，同一日期的行沿用原来的焦点；聚焦的行不再存在时交给展开按钮。
    pub(super) fn sync_exact_focus(
        &mut self,
        source: Option<Arc<[ExactRowModel]>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let unchanged = match (&self.exact_source, &source) {
            (Some(old), Some(new)) => Arc::ptr_eq(old, new),
            (None, None) => true,
            _ => false,
        };
        if unchanged {
            return;
        }
        let updated = self.exact_source.is_some() && source.is_some();
        let mut old: HashMap<SharedString, (FocusHandle, Subscription)> = self
            .exact_source
            .take()
            .iter()
            .flat_map(|rows| rows.iter().map(|row| row.id().clone()))
            .zip(self.exact_rows.drain(..))
            .collect();
        for row in source.iter().flat_map(|rows| rows.iter()) {
            let kept = old.remove(row.id());
            self.exact_rows
                .push(kept.unwrap_or_else(|| Self::exact_row_focus(row.id().clone(), window, cx)));
        }
        self.exact_source = source;
        if updated && let Some((gone, _)) = old.into_values().find(|row| row.0.is_focused(window)) {
            let toggle = self.exact_toggle.clone();
            // 绘制期间不改焦点；其间用户已经移走焦点时不抢回来。
            window.defer(cx, move |window, cx| {
                if gone.is_focused(window) {
                    window.focus(&toggle, cx);
                }
            });
        }
    }

    fn exact_row_focus(
        id: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (FocusHandle, Subscription) {
        let focus = cx.focus_handle().tab_stop(true);
        let subscription = cx.on_focus(&focus, window, move |this, _, cx| {
            let rows = this.exact_source.iter().flat_map(|rows| rows.iter());
            let Some(index) = rows.map(ExactRowModel::id).position(|row| *row == id) else {
                return;
            };
            // 先在虚拟列表内 reveal 当前行，再把表格视口 reveal 到外层页面滚动区中。
            this.exact_scroll.scroll_to_item(index);
            this.reveal_exact_table_in_page();
            cx.notify();
        });
        (focus, subscription)
    }

    /// The chart panel. Any extra panel height goes to the plot.
    pub(super) fn usage_panel(
        &self,
        model: Option<&OverviewReadModel>,
        plot_height: HeightRange,
        cx: &mut Context<Self>,
    ) -> Node {
        let frame = panel("overview-usage", cx).min_w_0();
        let Some(model) = model else {
            return frame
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
        frame.child(self.chart(&model.chart, plot_height, cx))
    }

    fn chart(
        &self,
        chart: &DailyChartModel,
        plot_height: HeightRange,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let mut title = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(theme::CONTROL_GAP))
            .child(heading(text(cx, "Daily requests", "逐日请求")));
        if let Some(coverage) = chart.coverage.as_ref() {
            title = title.child(
                div()
                    .id("overview-chart-coverage")
                    .test_support()
                    .aria_label(coverage.clone())
                    .text_size(crate::theme::text_size(theme::META_SIZE))
                    .text_color(cx.theme().muted_foreground)
                    .child(coverage.clone()),
            );
        }
        let mut root = div()
            .flex_auto()
            .flex()
            .flex_col()
            .gap(px(theme::CONTROL_GAP))
            .child(
                div()
                    .flex_shrink_0()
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
                            .child(semantics::keyboard_ring(semantics::button(
                                Button::new("overview-exact-toggle")
                                    .track_focus(&self.exact_toggle)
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
                            ))),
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
                // 图表的尺寸只在这里给出；柱子、刻度和日期都按它计算。
                reading_area("overview-chart-plot", cx)
                    .flex_auto()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("overview-chart-bars")
                            .test_support()
                            .relative()
                            .min_w_0()
                            .flex_auto()
                            .flex()
                            .flex_col()
                            .child(HeightSpan(plot_height))
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .child(plot(&chart.plot, &self.chart_tooltip)),
                            ),
                    ),
            );
        }
        root.when(self.show_exact, |el| {
            el.child(
                // 不向上外扩，与上方的绘图区实色面留出间隙。
                reading_area("overview-exact-surface", cx)
                    .mt(px(0.))
                    .flex_shrink_0()
                    .child(self.exact_table(chart, cx)),
            )
        })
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
        let columns = std::iter::once(text(cx, "Date", "日期").into())
            .chain(chart.plot.series.iter().map(|series| series.title.clone()))
            .chain([total_title(Language::current(cx)).into()]);
        for (index, label) in columns.enumerate() {
            header = header.child(
                div()
                    .id(("overview-exact-column", index))
                    .test_support()
                    .role(gpui_kit::Role::ColumnHeader)
                    .aria_label(label.clone())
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
    cells: &[SharedString],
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

/// 图例与柱子读同一组系列；顺序就是自下而上的堆叠顺序。
fn legend(chart: &DailyChartModel, cx: &App) -> Node {
    let mode = cx.theme().mode;
    let mut row = div()
        .id("overview-chart-legend")
        .test_support()
        .flex()
        .flex_wrap()
        .gap(px(theme::CONTROL_GAP))
        .text_size(crate::theme::text_size(theme::META_SIZE));
    for series in &chart.plot.series {
        row = row.child(
            div()
                .id(SharedString::from(format!(
                    "overview-chart-legend-{}",
                    series.source
                )))
                .test_support()
                .aria_label(series.title.clone())
                .flex()
                .items_center()
                .gap(px(4.))
                .child(
                    div()
                        .w(px(8.))
                        .h(px(8.))
                        .rounded(px(theme::CHART_BAR_RADIUS))
                        .bg(theme::chart_series(&series.source, mode)),
                )
                .child(series.title.clone()),
        );
    }
    row
}
