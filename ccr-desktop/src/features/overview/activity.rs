//! Activity panel (53-week request heat map) and the seven-day comparison.
use super::{
    Geometry, Node,
    model::{
        HEAT_DAYS, HEAT_WEEKS, HeatCellModel, HeatModel, HeatReadingModel, WeekChangeKind,
        WeekModel, WeekRowModel,
    },
    panel,
};
use crate::{
    locales::{is_chinese, text},
    shell::badge,
    theme::{self, Tone},
};
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{ActiveTheme, Icon, IconName, ThemeMode, tooltip::Tooltip};
use gpui_kit::{
    AnyElement, App, Bounds, Canvas, Corners, Div, Hsla, InteractiveElement, IntoElement,
    ParentElement, Pixels, Point, Role, ScrollHandle, SharedString, StatefulInteractiveElement,
    Styled, canvas, div, fill, point, px, relative, size,
};
use std::sync::Arc;

/// 网格最宽时的周列总宽；用作“滚到最新一周”的偏移，超出部分由布局钳制。
pub(super) const HEAT_MAX_SCROLL: f32 =
    HEAT_WEEKS as f32 * (theme::HEATMAP_CELL_MAX + theme::HEATMAP_GAP);
/// 网格右侧放得下摘要所需的宽度。
const SUMMARY_MIN_WIDTH: f32 = 200.;
const WEEK_VALUE_WIDTH: f32 = 56.;

impl Geometry {
    /// 阅读面板内宽：主列宽减去两侧 1px 边框与 16px 内边距。
    pub(super) fn panel_inner(self) -> f32 {
        self.main_w - 2. * (1. + theme::SECTION_GAP)
    }

    /// Heat-map cell size: as wide as the panel allows within the cell bounds.
    pub(super) fn heat_cell(self) -> f32 {
        let gaps = (HEAT_WEEKS - 1) as f32 * theme::HEATMAP_GAP;
        ((self.panel_inner() - theme::HEATMAP_LABEL_WIDTH - gaps) / HEAT_WEEKS as f32)
            .floor()
            .clamp(theme::HEATMAP_CELL_MIN, theme::HEATMAP_CELL_MAX)
    }

    pub(super) fn heat_width(self) -> f32 {
        theme::HEATMAP_LABEL_WIDTH
            + HEAT_WEEKS as f32 * self.heat_cell()
            + (HEAT_WEEKS - 1) as f32 * theme::HEATMAP_GAP
    }

    pub(super) fn summary_beside(self) -> bool {
        self.heat_width() + SUMMARY_MIN_WIDTH <= self.panel_inner()
    }

    /// 取最小格仍放不下：网格在面板内横向滚动。
    pub(super) fn heat_scrolls(self) -> bool {
        self.heat_width() > self.panel_inner()
    }
}

/// Activity panel. The caller builds it only once a report exists.
pub(super) fn activity_panel(
    heat: Option<&HeatModel>,
    geometry: Geometry,
    scroll: &ScrollHandle,
    cx: &App,
) -> Node {
    let frame = panel("overview-activity", cx).flex_1();
    match heat {
        Some(heat) => frame
            .child(badge::section_heading(
                text(cx, "Activity", "活动"),
                Some(heat.scope_label.clone()),
                cx,
            ))
            .child(activity_body(heat, geometry, scroll, cx)),
        None => frame
            .child(badge::section_heading(
                text(cx, "Activity", "活动"),
                None,
                cx,
            ))
            .child(activity_unavailable(cx)),
    }
}

fn activity_unavailable(cx: &App) -> Node {
    badge::empty_panel(
        "overview-activity-unavailable",
        IconName::CircleAlert,
        text(cx, "Activity unavailable", "活动不可用"),
        text(
            cx,
            "The usage database could not answer the activity query. Check the llmusage version, then refresh.",
            "用量库未能返回活动数据，请检查 llmusage 版本后刷新。",
        ),
        None,
        cx,
    )
    .test_support()
    .flex_1()
}

fn activity_body(
    heat: &HeatModel,
    geometry: Geometry,
    scroll: &ScrollHandle,
    cx: &App,
) -> AnyElement {
    // 53 周内没有记录：直接写明，网格不铺 0 格。
    if heat.is_empty {
        let message = text(cx, "No requests in the last 53 weeks", "最近 53 周没有请求");
        return div()
            .id("overview-activity-empty")
            .test_support()
            .role(Role::Label)
            .aria_label(message)
            .text_color(cx.theme().muted_foreground)
            .child(message)
            .into_any_element();
    }
    let beside = geometry.summary_beside();
    // 图例紧贴网格并与网格右缘对齐（同一列），不再沉到面板底部悬空。
    let map = div()
        .flex()
        .flex_col()
        .gap(px(theme::CONTROL_GAP))
        .child(heatmap(heat, geometry, scroll, cx))
        .child(legend(geometry.heat_cell(), cx));
    let details = summary(&heat.readings, geometry, cx);
    let block = div()
        .id("overview-activity-block")
        .test_support()
        .flex()
        .gap(px(theme::SECTION_GAP));
    let block = if beside {
        block
            .items_start()
            .child(map.flex_shrink_0().w(px(geometry.heat_width())))
            .child(details.flex_1())
    } else {
        // 网格不横滚时列宽收到网格宽，让图例仍与网格右缘对齐。
        let map = if geometry.heat_scrolls() {
            map.w_full()
        } else {
            map.flex_shrink_0()
                .w(px(geometry.heat_width()))
                .max_w_full()
        };
        block.flex_col().child(map).child(details.w_full())
    };
    // 面板为与右栏等高而吸收的余量均分在内容上下，而不是全部堆在底部形成死区。
    div()
        .id("overview-activity-body")
        .test_support()
        .flex_1()
        .flex()
        .flex_col()
        .justify_center()
        .child(block)
        .into_any_element()
}

fn heatmap(heat: &HeatModel, geometry: Geometry, scroll: &ScrollHandle, cx: &App) -> Node {
    let cell = geometry.heat_cell();
    let mode = cx.theme().mode;
    let step = cell + theme::HEATMAP_GAP;
    let grid_w = HEAT_WEEKS as f32 * cell + (HEAT_WEEKS - 1) as f32 * theme::HEATMAP_GAP;
    let grid_h = HEAT_DAYS as f32 * cell + (HEAT_DAYS - 1) as f32 * theme::HEATMAP_GAP;
    // 53×7 中的无记录格合并到单个 canvas 绘制，未来占位格不生成元素；
    // 仅保留有记录格为定位元素，维持稳定 id、tooltip 与无障碍名称。
    let mut grid = div().relative().flex_shrink_0().w(px(grid_w)).h(px(grid_h));
    if !heat.empty_cells.is_empty() {
        grid = grid.child(empty_cells_canvas(
            Arc::clone(&heat.empty_cells),
            cell,
            theme::heat_level(0, mode),
        ));
    }
    for (index, day_cell) in heat.cells.iter().enumerate() {
        if let HeatCellModel::Active { level, id, detail } = day_cell {
            let week = index / HEAT_DAYS;
            let day = index % HEAT_DAYS;
            let origin = point(px(week as f32 * step), px(day as f32 * step));
            grid = grid.child(active_heat_cell(origin, cell, *level, id, detail, mode));
        }
    }
    let weeks = div()
        .id("overview-heat-weeks")
        .test_support()
        .flex_1()
        .min_w_0()
        .flex()
        .overflow_x_scroll()
        // 竖向滚轮只滚整页，不顺带横移网格。
        .restrict_scroll_to_axis()
        .track_scroll(scroll)
        .child(grid);
    // 星期标签列在滚动区之外，横滚时始终可见。
    div()
        .id("overview-heatmap")
        .test_support()
        .role(Role::Group)
        .aria_label(heat.summary_sentence.clone())
        .min_w_0()
        .flex()
        .child(weekday_labels(cell, cx))
        .child(weeks)
}

fn empty_cells_canvas(empty_cells: Arc<[(u8, u8)]>, cell: f32, empty_color: Hsla) -> Canvas<()> {
    let step = cell + theme::HEATMAP_GAP;
    let cell_size = size(px(cell), px(cell));
    let radii = Corners::all(px(theme::CHART_BAR_RADIUS));
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let clip = window.content_mask().bounds;
            if !bounds.intersects(&clip) {
                return;
            }
            for &(week, day) in empty_cells.iter() {
                let cell_bounds = Bounds::new(
                    point(
                        bounds.origin.x + px(f32::from(week) * step),
                        bounds.origin.y + px(f32::from(day) * step),
                    ),
                    cell_size,
                );
                if cell_bounds.intersects(&clip) {
                    window.paint_quad(fill(cell_bounds, empty_color).corner_radii(radii));
                }
            }
        },
    )
    .absolute()
    .size_full()
}

// 只有有记录的格子带 id 和 tooltip：371 格里多数是静态色块，不进入无障碍树。
fn active_heat_cell(
    origin: Point<Pixels>,
    cell: f32,
    level: u8,
    id: &SharedString,
    detail: &SharedString,
    mode: ThemeMode,
) -> Node {
    let tooltip_text = detail.clone();
    div()
        .absolute()
        .left(origin.x)
        .top(origin.y)
        .size(px(cell))
        .rounded(px(theme::CHART_BAR_RADIUS))
        .id(id.clone())
        .test_support()
        .role(Role::Label)
        .aria_label(detail.clone())
        .bg(theme::heat_level(level, mode))
        .tooltip(move |window, cx| Tooltip::new(tooltip_text.clone()).build(window, cx))
}

fn weekday_labels(cell: f32, cx: &App) -> Node {
    let names = if is_chinese(cx) {
        ["周一", "周三", "周五"]
    } else {
        ["Mon", "Wed", "Fri"]
    };
    let mut column = div()
        .id("overview-heat-weekdays")
        .test_support()
        .flex_shrink_0()
        .w(px(theme::HEATMAP_LABEL_WIDTH))
        .flex()
        .flex_col()
        .gap(px(theme::HEATMAP_GAP))
        .text_size(crate::theme::text_size(theme::META_SIZE))
        .text_color(cx.theme().muted_foreground);
    for row in 0..HEAT_DAYS {
        // 行高等于格子高，文字以格子中线为准居中；相邻行没有标签，不会重叠。
        let label = (row % 2 == 0)
            .then(|| names.get(row / 2))
            .flatten()
            .copied();
        column = column.child(
            div()
                .h(px(cell))
                .line_height(px(cell))
                .whitespace_nowrap()
                .children(label),
        );
    }
    column
}

fn legend(cell: f32, cx: &App) -> Node {
    let mode = cx.theme().mode;
    let mut row = div()
        .id("overview-heat-legend")
        .test_support()
        .role(Role::Label)
        .aria_label(text(
            cx,
            "Colour scale: fewer to more requests",
            "色阶：请求由少到多",
        ))
        .flex()
        .items_center()
        .justify_end()
        .gap(px(theme::HEATMAP_GAP))
        .text_size(crate::theme::text_size(theme::META_SIZE))
        .text_color(cx.theme().muted_foreground)
        .child(div().mr(px(4.)).child(text(cx, "Less", "少")));
    for level in 0..=4 {
        row = row.child(
            div()
                .size(px(cell))
                .rounded(px(theme::CHART_BAR_RADIUS))
                .bg(theme::heat_level(level, mode)),
        );
    }
    row.child(div().ml(px(4.)).child(text(cx, "More", "多")))
}

fn summary(readings: &[HeatReadingModel], geometry: Geometry, cx: &App) -> Node {
    // 网格右侧或很窄时 2×2，其余一行四格。
    let share = if geometry.summary_beside() || geometry.heat_scrolls() {
        0.5
    } else {
        0.25
    };
    let mut summary = div()
        .id("overview-activity-summary")
        .test_support()
        .min_w_0()
        .flex()
        .flex_wrap()
        .gap_y(px(12.));
    for reading in readings {
        summary = summary.child(summary_reading(reading, share, cx));
    }
    summary
}

fn summary_reading(reading: &HeatReadingModel, share: f32, cx: &App) -> Node {
    div()
        .id(reading.id)
        .test_support()
        .role(Role::Label)
        .aria_label(reading.description.clone())
        .aria_value(reading.description.clone())
        .w(relative(share))
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .text_size(crate::theme::text_size(theme::META_SIZE))
                .text_color(cx.theme().muted_foreground)
                .child(reading.label),
        )
        .child(
            div()
                .font_features(theme::tabular_figures())
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .child(reading.value.clone()),
        )
}

/// Seven-day comparison. Sessions follow the honesty rule: an unknown count is
/// named as unknown and never drawn as zero.
pub(super) fn week_panel(week: Option<&WeekModel>, cx: &App) -> Node {
    let frame = panel("overview-week", cx)
        .flex_shrink_0()
        .gap(px(theme::CONTROL_GAP))
        .text_size(crate::theme::text_size(theme::META_SIZE))
        .font_features(theme::tabular_figures())
        .child(badge::section_heading(
            text(cx, "7-day comparison", "近 7 日对比"),
            None,
            cx,
        ));
    let Some(week) = week else {
        return frame.child(
            div()
                .id("overview-week-unavailable")
                .test_support()
                .text_color(cx.theme().muted_foreground)
                .child(text(cx, "Comparison unavailable", "对比不可用")),
        );
    };
    let mut table = div()
        .id("overview-week-table")
        .test_support()
        .role(Role::Table)
        .aria_label(text(cx, "7-day comparison", "近 7 日对比"))
        .flex()
        .flex_col()
        .gap(px(theme::CONTROL_GAP))
        .child(week_header(cx));
    for row in &week.rows {
        table = table.child(week_row(row, cx));
    }
    frame.child(table)
}

fn value_cell(content: impl IntoElement) -> Div {
    div()
        .flex_shrink_0()
        .w(px(WEEK_VALUE_WIDTH))
        .flex()
        .items_center()
        .justify_end()
        .gap(px(2.))
        .whitespace_nowrap()
        .child(content)
}

fn week_header(cx: &App) -> Div {
    div()
        .flex()
        .gap(px(4.))
        .text_color(cx.theme().muted_foreground)
        .child(div().flex_1().min_w_0())
        .child(value_cell(text(cx, "Last 7", "近 7 日")))
        .child(value_cell(text(cx, "Prior 7", "前 7 日")))
        .child(value_cell(text(cx, "Change", "变化")))
}

fn week_row(row: &WeekRowModel, cx: &App) -> Node {
    match row {
        WeekRowModel::Numeric {
            id,
            label,
            description,
            current_text,
            previous_text,
            change_kind,
            change_text,
        } => div()
            .id(*id)
            .test_support()
            .role(Role::Row)
            .aria_label(description.clone())
            .aria_value(description.clone())
            .flex()
            .items_center()
            .gap(px(4.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(cx.theme().muted_foreground)
                    .child(*label),
            )
            .child(value_cell(current_text.clone()))
            .child(value_cell(previous_text.clone()))
            .child(change_cell(*change_kind, change_text.clone(), cx)),
        WeekRowModel::State {
            id,
            label,
            state,
            description,
        } => div()
            .id(*id)
            .test_support()
            .role(Role::Row)
            .aria_label(description.clone())
            .aria_value(description.clone())
            .flex()
            .items_center()
            .justify_between()
            .gap(px(4.))
            .child(div().text_color(cx.theme().muted_foreground).child(*label))
            .child(
                div()
                    .text_color(cx.theme().secondary_foreground)
                    .child(*state),
            ),
    }
}

// 变化方向只用形状表达，墨色保持中性，不用红绿暗示好坏。
fn change_cell(kind: WeekChangeKind, text: SharedString, cx: &App) -> Div {
    let ink = theme::tone_colors(Tone::Neutral, cx.theme().mode).ink;
    let arrow = |name: IconName| Icon::new(name).size(px(theme::META_SIZE)).text_color(ink);
    let cell = value_cell(div()).text_color(ink);
    match kind {
        WeekChangeKind::New | WeekChangeKind::Same => cell.child(text),
        WeekChangeKind::Up => cell.child(arrow(IconName::ArrowUp)).child(text),
        WeekChangeKind::Down => cell.child(arrow(IconName::ArrowDown)).child(text),
    }
}
