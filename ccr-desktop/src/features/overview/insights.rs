//! Below-the-fold insights: the request distribution and the leader boards.
use super::{
    Node, OverviewView,
    hover_tooltip::HoverTooltipController,
    model::{DistributionBarModel, DistributionModel, InsightsModel, LeaderRowModel, LeadersModel},
    panel, reading_area,
};
use crate::{
    locales::text,
    shell::{
        badge, page_header,
        semantics::{self, KeyboardRing, NamedText},
    },
    theme,
};
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{
    ActiveTheme,
    button::{Button, ButtonVariants},
};
use gpui_kit::{
    App, Bounds, Context, Corners, Div, Hsla, InteractiveElement, ParentElement, Pixels, Point,
    Role, SharedString, StatefulInteractiveElement, Styled, canvas, div, fill, point, px, relative,
    rgb, size,
};
use std::rc::Rc;
use std::sync::Arc;

/// 请求数列定宽，让各行比例条的右端对齐。
const LEADER_COUNT_WIDTH: f32 = 64.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Distribution {
    Hourly,
    Weekday,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Leaders {
    Models,
    Projects,
    Agents,
}

impl OverviewView {
    #[inline(never)]
    pub(super) fn insights_row(
        &self,
        insights: &InsightsModel,
        stacked: bool,
        cx: &mut Context<Self>,
    ) -> Node {
        let distribution = self.distribution_panel(&insights.distribution, cx);
        let leaders = self.leaders_panel(&insights.leaders, cx);
        let row = div()
            .id("overview-insights-row")
            .test_support()
            .min_w_0()
            .flex()
            .gap(px(theme::SECTION_GAP));
        if stacked {
            row.flex_col().child(distribution).child(leaders)
        } else {
            row.items_stretch()
                .child(distribution.flex_1())
                .child(leaders.flex_1())
        }
    }

    fn distribution_panel(&self, distribution: &DistributionModel, cx: &mut Context<Self>) -> Node {
        let selected = self.distribution;
        let tabs = page_header::capsule(cx)
            .self_center()
            .child(scope_tab(
                "overview-dist-hourly",
                text(cx, "Hourly", "按小时"),
                selected == Distribution::Hourly,
                |this| {
                    this.distribution = Distribution::Hourly;
                    this.dist_tooltip.clear();
                },
                cx,
            ))
            .child(scope_tab(
                "overview-dist-weekday",
                text(cx, "Weekday", "按星期"),
                selected == Distribution::Weekday,
                |this| {
                    this.distribution = Distribution::Weekday;
                    this.dist_tooltip.clear();
                },
                cx,
            ));
        let title = text(cx, "Request distribution", "请求分布");
        let frame = panel("overview-distribution", title, cx)
            .min_w_0()
            .child(panel_header(title, None, tabs, cx));
        let board = match selected {
            Distribution::Hourly => distribution.hourly.as_ref(),
            Distribution::Weekday => distribution.weekday.as_ref(),
        };
        match board {
            Some(board) => frame
                .child(
                    reading_area("overview-dist-plot", cx)
                        .flex()
                        .flex_col()
                        .gap(px(theme::CONTROL_GAP))
                        .child(bars(&board.bars, &self.dist_tooltip, cx))
                        .child(ticks(&board.ticks, cx)),
                )
                .child(caption_line(
                    "overview-dist-caption",
                    board.peak_caption.clone(),
                    cx,
                )),
            None => {
                frame.child(reading_area("overview-dist-plot", cx).child(empty_distribution(cx)))
            }
        }
    }

    fn leaders_panel(&self, leaders: &LeadersModel, cx: &mut Context<Self>) -> Node {
        let selected = self.leaders;
        let tabs = page_header::capsule(cx)
            .self_center()
            .child(scope_tab(
                "overview-leaders-models",
                text(cx, "Models", "模型"),
                selected == Leaders::Models,
                |this| this.leaders = Leaders::Models,
                cx,
            ))
            .child(scope_tab(
                "overview-leaders-projects",
                text(cx, "Projects", "项目"),
                selected == Leaders::Projects,
                |this| this.leaders = Leaders::Projects,
                cx,
            ))
            .child(scope_tab(
                "overview-leaders-agents",
                text(cx, "Agents", "Agent"),
                selected == Leaders::Agents,
                |this| this.leaders = Leaders::Agents,
                cx,
            ));
        let title = text(cx, "Leaders", "排行");
        let mut frame = panel("overview-leaders", title, cx)
            .min_w_0()
            .child(panel_header(
                title,
                Some(text(cx, "All history", "全历史")),
                tabs,
                cx,
            ));
        let (board, name) = match selected {
            Leaders::Models => (&leaders.models, text(cx, "Top models", "模型排行")),
            Leaders::Projects => (&leaders.projects, text(cx, "Top projects", "项目排行")),
            Leaders::Agents => (&leaders.agents, text(cx, "Top agents", "Agent 排行")),
        };
        if let Some(note) = board.partial_attribution_note.as_ref() {
            frame = frame.child(caption_line("overview-leaders-note", note.clone(), cx));
        }
        if board.rows.is_empty() {
            return frame.child(
                div()
                    .id("overview-leaders-empty")
                    .test_support()
                    .named_text(board.empty_message)
                    .text_color(cx.theme().muted_foreground)
                    .child(board.empty_message),
            );
        }
        let mut list = div()
            .id("overview-leaders-list")
            .test_support()
            .role(Role::List)
            .aria_label(name)
            .flex()
            .flex_col();
        for row in &board.rows {
            list = list.child(leader_row(row, cx));
        }
        frame.child(reading_area("overview-leaders-surface", cx).child(list))
    }
}

// 选项构建放在独立函数中，避免增大 render 栈帧（Windows UI 线程只有 1 MiB）。
#[inline(never)]
fn scope_tab(
    id: &'static str,
    label: &'static str,
    selected: bool,
    select: impl Fn(&mut OverviewView) + 'static,
    cx: &mut Context<OverviewView>,
) -> KeyboardRing {
    semantics::keyboard_ring(semantics::tab(
        semantics::button(
            Button::new(id)
                .label(label)
                .ghost()
                .on_click(cx.listener(move |this, _, _, cx| {
                    select(this);
                    cx.notify();
                })),
            false,
            false,
            cx,
        ),
        selected,
        false,
        cx,
    ))
}

fn panel_header(title: &'static str, scope: Option<&'static str>, tabs: Div, cx: &App) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(theme::CONTROL_GAP))
        .child(badge::section_heading(title, scope.map(Into::into), cx))
        .child(tabs)
}

fn caption_line(id: &'static str, caption: SharedString, cx: &App) -> Node {
    div()
        .id(id)
        .test_support()
        .named_text(caption.clone())
        .mt_auto()
        .text_size(crate::theme::text_size(theme::META_SIZE))
        .text_color(cx.theme().muted_foreground)
        .font_features(theme::tabular_figures())
        .child(caption)
}

const DIST_BAR_GAP: f32 = 2.;

fn hit_dist_bar(
    items: &[DistributionBarModel],
    bounds: Bounds<Pixels>,
    position: Point<Pixels>,
) -> Option<(u64, SharedString)> {
    let count = items.len();
    if count == 0 {
        return None;
    }
    let width = f32::from(bounds.size.width);
    let total_gap = DIST_BAR_GAP * count.saturating_sub(1) as f32;
    let col_w = ((width - total_gap) / count as f32).max(0.);
    if col_w <= 0. {
        return None;
    }
    let step = col_w + DIST_BAR_GAP;
    let rel_x = f32::from(position.x - bounds.origin.x);
    if rel_x < 0. || rel_x > width {
        return None;
    }
    let index = ((rel_x / step).floor() as usize).min(count - 1);
    let in_col_x = rel_x - index as f32 * step;
    if in_col_x > col_w {
        return None;
    }
    items
        .get(index)
        .map(|item| (index as u64, item.detail.clone()))
}

fn bars(items: &Arc<[DistributionBarModel]>, tooltip: &HoverTooltipController, cx: &App) -> Node {
    let neutral = Hsla::from(rgb(theme::palette(cx.theme().mode).subtle));
    let primary = cx.theme().primary;
    let radii = Corners {
        top_left: px(theme::CHART_BAR_RADIUS),
        top_right: px(theme::CHART_BAR_RADIUS),
        bottom_left: px(0.),
        bottom_right: px(0.),
    };
    let paint_items = Arc::clone(items);
    let prepaint_tooltip = tooltip.clone();
    let paint_tooltip = tooltip.clone();
    let bars_canvas = canvas(
        move |bounds, window, _| prepaint_tooltip.prepaint(bounds, window),
        move |bounds, (hitbox, visible_bounds), window, _| {
            let hit_items = Arc::clone(&paint_items);
            paint_tooltip.register_listeners(
                bounds,
                visible_bounds,
                hitbox,
                Rc::new(move |bounds, pos| hit_dist_bar(&hit_items, bounds, pos)),
                window,
            );
            let clip = window.content_mask().bounds;
            if !bounds.intersects(&clip) || paint_items.is_empty() {
                return;
            }
            let count = paint_items.len();
            let total_gap = DIST_BAR_GAP * count.saturating_sub(1) as f32;
            let col_w = ((f32::from(bounds.size.width) - total_gap) / count as f32).max(0.);
            if col_w <= 0. {
                return;
            }
            let step = col_w + DIST_BAR_GAP;
            let bottom = bounds.bottom();
            for (index, item) in paint_items.iter().enumerate() {
                let Some(height) = item.bar_height else {
                    continue;
                };
                let x = bounds.origin.x + px(index as f32 * step);
                let h = px(height);
                let bar_bounds = Bounds::new(point(x, bottom - h), size(px(col_w), h));
                if bar_bounds.intersects(&clip) {
                    window.paint_quad(
                        fill(bar_bounds, if item.is_peak { primary } else { neutral })
                            .corner_radii(radii),
                    );
                }
            }
        },
    )
    .absolute()
    .size_full();

    let mut plot = div()
        .id("overview-dist-bars")
        .test_support()
        .relative()
        .flex()
        .items_end()
        .gap(px(DIST_BAR_GAP))
        .h(px(theme::DISTRIBUTION_HEIGHT))
        .border_b_1()
        .border_color(cx.theme().border)
        .child(bars_canvas);
    for item in items.iter() {
        plot = plot.child(bar_a11y_slot(item));
    }
    plot
}

// 整列保留轻量无障碍占位，实际柱体绘制与悬停 tooltip 由单画布承载。
fn bar_a11y_slot(item: &DistributionBarModel) -> Node {
    div()
        .id(item.id.clone())
        .test_support()
        .named_text(item.detail.clone())
        .flex_1()
        .min_w_0()
        .h_full()
}

fn ticks(labels: &[Option<SharedString>], cx: &App) -> Div {
    let mut row = div()
        .flex()
        .gap(px(2.))
        .text_size(crate::theme::text_size(theme::META_SIZE))
        .text_color(cx.theme().muted_foreground);
    for label in labels {
        let slot = div().flex_1().min_w_0().flex().justify_center();
        row = row.child(match label.as_ref() {
            Some(label) => slot.child(div().flex_shrink_0().child(label.clone())),
            None => slot,
        });
    }
    row
}

fn empty_distribution(cx: &App) -> Node {
    let message = text(
        cx,
        "No requests recorded · All history",
        "没有请求记录 · 全历史",
    );
    div()
        .id("overview-dist-empty")
        .test_support()
        .named_text(message)
        .h(px(theme::DISTRIBUTION_HEIGHT))
        .flex()
        .items_center()
        .justify_center()
        .border_b_1()
        .border_dashed()
        .border_color(cx.theme().border)
        .text_color(cx.theme().muted_foreground)
        .child(message)
}

fn leader_row(row: &LeaderRowModel, cx: &App) -> Node {
    let detail = row.detail.clone();
    div()
        .id(row.id.clone())
        .test_support()
        .role(Role::ListItem)
        .aria_label(detail.clone())
        .tooltip(crate::shell::flat_tooltip::flat(detail))
        .h(px(theme::OVERVIEW_LEADER_ROW_HEIGHT))
        .flex()
        .items_center()
        .gap(px(theme::CONTROL_GAP))
        .child(
            div()
                .w(relative(0.4))
                .min_w_0()
                .truncate()
                .child(row.label.clone()),
        )
        .child(ratio_bar(row.share, cx))
        .child(
            div()
                .flex_shrink_0()
                .w(theme::text_size(LEADER_COUNT_WIDTH))
                .text_right()
                .font_features(theme::tabular_figures())
                .child(row.count_text.clone()),
        )
}

fn ratio_bar(share: f32, cx: &App) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .h(px(6.))
        .rounded(px(3.))
        .bg(cx.theme().muted)
        .child(
            div()
                .h_full()
                .w(relative(share))
                .rounded(px(3.))
                .bg(cx.theme().primary),
        )
}
