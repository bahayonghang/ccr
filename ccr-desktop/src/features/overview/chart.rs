//! Daily request chart, its legend and the folded exact-value table.
use super::{
    Node, OverviewView, heading,
    model::{ChartDayModel, DailyChartModel, ExactRowModel, OverviewReadModel},
    panel,
};
use crate::{locales::text, shell::semantics, theme};
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{ActiveTheme, Selectable, button::Button, tooltip::Tooltip};
use gpui_kit::{
    App, Context, FocusHandle, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};

impl OverviewView {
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
                // 表头是第一个直接子项，显示行 index 对应子项 index + 1；先在表格内
                // reveal 当前行，再把表格视口 reveal 到外层页面滚动区中。
                this.exact_scroll.scroll_to_item(index + 1);
                let table = this.exact_scroll.bounds();
                let page = this.scroll.bounds();
                let mut offset = this.scroll.offset();
                if table.top() < page.top() {
                    offset.y += page.top() - table.top();
                } else if table.bottom() > page.bottom() {
                    offset.y += page.bottom() - table.bottom();
                }
                this.scroll.set_offset(offset);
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
            root = root.child(bars(chart, cx)).child(ticks(chart, cx));
        }
        root = root.when(self.show_exact, |el| el.child(self.exact_table(chart, cx)));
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

    fn exact_table(&self, chart: &DailyChartModel, cx: &Context<Self>) -> impl IntoElement {
        let exact_scroll = self.exact_scroll.clone();
        let mut table = div()
            .id("overview-exact-table")
            .test_support()
            .role(gpui_kit::Role::Table)
            .aria_label(text(
                cx,
                "Daily requests by chart source",
                "图表来源逐日请求",
            ))
            .max_h(px(240.))
            .overflow_x_scroll()
            .overflow_y_scroll()
            .track_scroll(&self.exact_scroll)
            .on_scroll_wheel(move |event, _, cx| {
                // 内层精确值表在对应方向存在溢出时截断滚轮冒泡，避免与外层 overview-root 双层同向滚动。
                let max = exact_scroll.max_offset();
                let delta = event.delta.pixel_delta(px(20.));
                let vertical = delta.y.abs() >= delta.x.abs();
                if (vertical && max.y > px(0.)) || (!vertical && max.x > px(0.)) {
                    cx.stop_propagation();
                }
            })
            .font_features(theme::tabular_figures());
        let mut header = div().flex().min_w(px(640.)).py(px(4.));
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
        table = table.child(header);
        if chart.days_empty {
            table = table.child(div().text_color(cx.theme().muted_foreground).child(text(
                cx,
                "Daily breakdown unavailable",
                "逐日明细不可用",
            )));
        }
        // 最新在上；连续全零日折叠为一行。显示行与焦点句柄按同一顺序一一对应。
        for (index, row) in chart.exact_rows.iter().enumerate() {
            let Some((focus, _)) = self.exact_rows.get(index) else {
                break;
            };
            table = table.child(match row {
                ExactRowModel::Day {
                    id,
                    description,
                    cells,
                } => day_row(id, description, cells, focus, cx),
                ExactRowModel::Quiet { id, description } => quiet_row(id, description, focus, cx),
            });
        }
        table
    }
}

fn exact_row(id: SharedString, description: SharedString, focus: &FocusHandle, cx: &App) -> Node {
    div()
        .id(id)
        .test_support()
        .role(gpui_kit::Role::Row)
        .aria_label(description.clone())
        .aria_value(description)
        .track_focus(focus)
        .tab_stop(true)
        .flex()
        .min_w(px(640.))
        .py(px(4.))
        .border_2()
        .border_color(gpui_kit::transparent_black())
        .focus(|style| style.border_color(cx.theme().ring))
}

fn day_row(
    id: &SharedString,
    description: &SharedString,
    cells: &[SharedString; 6],
    focus: &FocusHandle,
    cx: &App,
) -> gpui_kit::AnyElement {
    let mut row = exact_row(id.clone(), description.clone(), focus, cx);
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
    cx: &App,
) -> gpui_kit::AnyElement {
    exact_row(id.clone(), description.clone(), focus, cx)
        .text_color(cx.theme().muted_foreground)
        .child(div().flex_1().min_w_0().child(description.clone()))
        .into_any_element()
}

fn bars(chart: &DailyChartModel, cx: &App) -> gpui_kit::Div {
    let mut plot = div()
        .relative()
        .flex()
        .items_end()
        .h(px(theme::OVERVIEW_CHART_HEIGHT))
        .border_b_1()
        .border_color(cx.theme().border)
        .gap(px(if chart.compact_gap { 1. } else { 3. }));
    for fraction in [0.25, 0.5, 0.75] {
        plot = plot.child(
            div()
                .absolute()
                .top(px(theme::OVERVIEW_CHART_HEIGHT * fraction))
                .w_full()
                .h(px(1.))
                .bg(cx.theme().border),
        );
    }
    for day in &chart.days {
        plot = plot.child(day_stack(day, cx));
    }
    plot
}

// 与绘图区等宽日槽对齐；长窗口标注每段中点，使两端日期落在绘图区内。
fn ticks(chart: &DailyChartModel, cx: &App) -> Node {
    let mut row = div()
        .id("overview-chart-axis")
        .test_support()
        .flex()
        .gap(px(if chart.compact_gap { 1. } else { 3. }))
        .text_size(crate::theme::text_size(theme::META_SIZE))
        .text_color(cx.theme().muted_foreground);
    for day in &chart.days {
        let slot = div().flex_1().min_w_0().flex().justify_center();
        row = row.child(match day.tick_label.as_ref() {
            Some(label) => slot.child(div().flex_shrink_0().child(label.clone())),
            None => slot,
        });
    }
    row
}

fn day_stack(day: &ChartDayModel, cx: &App) -> impl IntoElement {
    let detail = day.detail.clone();
    let column = div()
        .id(day.id.clone())
        .test_support()
        .flex_1()
        .min_w_0()
        .h(px(theme::OVERVIEW_CHART_HEIGHT))
        .flex()
        .flex_col()
        .justify_end();
    if day.segments.is_empty() {
        return column
            .child(
                div()
                    .w_full()
                    .border_b_1()
                    .border_dashed()
                    .border_color(cx.theme().border),
            )
            .tooltip(move |window, cx| Tooltip::new(detail.clone()).build(window, cx));
    }
    let mode = cx.theme().mode;
    let background = cx.theme().background;
    let mut column = column;
    for segment in &day.segments {
        let segment_detail = segment.detail.clone();
        column = column.child(
            div()
                .id(segment.id.clone())
                .w_full()
                // 段间保留 1px 阅读面间隙，其下至少 1px 墨色；仅最上段做小圆角。
                .h(px(segment.height))
                .border_t_1()
                .border_color(background)
                .when(segment.is_top, |el| {
                    el.rounded_t(px(theme::CHART_BAR_RADIUS))
                })
                .bg(theme::chart_series(segment.series_id, mode))
                .tooltip(move |window, cx| Tooltip::new(segment_detail.clone()).build(window, cx)),
        );
    }
    column.tooltip(move |window, cx| Tooltip::new(detail.clone()).build(window, cx))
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
