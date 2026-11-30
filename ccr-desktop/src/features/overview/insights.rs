//! Below-the-fold insights: the request distribution and the leader boards.
use super::{
    Node, OverviewView,
    model::{DistributionBarModel, DistributionModel, InsightsModel, LeaderRowModel, LeadersModel},
    panel,
};
use crate::{
    locales::text,
    shell::{badge, page_header, semantics},
    theme,
};
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{
    ActiveTheme,
    button::{Button, ButtonVariants},
    tooltip::Tooltip,
};
use gpui_kit::{
    App, Context, Div, Hsla, InteractiveElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, div, px, relative, rgb,
};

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
            .flex()
            .flex_shrink_0()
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
                |this| this.distribution = Distribution::Hourly,
                cx,
            ))
            .child(scope_tab(
                "overview-dist-weekday",
                text(cx, "Weekday", "按星期"),
                selected == Distribution::Weekday,
                |this| this.distribution = Distribution::Weekday,
                cx,
            ));
        let frame = panel("overview-distribution", cx)
            .min_w_0()
            .child(panel_header(
                text(cx, "Request distribution", "请求分布"),
                None,
                tabs,
                cx,
            ));
        let board = match selected {
            Distribution::Hourly => distribution.hourly.as_ref(),
            Distribution::Weekday => distribution.weekday.as_ref(),
        };
        match board {
            Some(board) => frame
                .child(bars(&board.bars, cx))
                .child(ticks(&board.ticks, cx))
                .child(caption_line(board.peak_caption.clone(), cx)),
            None => frame.child(empty_distribution(cx)),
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
        let mut frame = panel("overview-leaders", cx).min_w_0().child(panel_header(
            text(cx, "Leaders", "排行"),
            Some(text(cx, "All history", "全历史")),
            tabs,
            cx,
        ));
        let board = match selected {
            Leaders::Models => &leaders.models,
            Leaders::Projects => &leaders.projects,
            Leaders::Agents => &leaders.agents,
        };
        if let Some(note) = board.partial_attribution_note.as_ref() {
            frame = frame.child(caption_line(note.clone(), cx));
        }
        if board.rows.is_empty() {
            return frame.child(
                div()
                    .id("overview-leaders-empty")
                    .test_support()
                    .role(Role::Label)
                    .aria_label(board.empty_message)
                    .text_color(cx.theme().muted_foreground)
                    .child(board.empty_message),
            );
        }
        let mut list = div()
            .id("overview-leaders-list")
            .test_support()
            .role(Role::List)
            .flex()
            .flex_col();
        for row in &board.rows {
            list = list.child(leader_row(row, cx));
        }
        frame.child(list)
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
) -> Button {
    semantics::tab(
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
    )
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

fn caption_line(caption: SharedString, cx: &App) -> Node {
    div()
        .id("overview-dist-caption")
        .test_support()
        .role(Role::Label)
        .aria_label(caption.clone())
        .mt_auto()
        .text_size(crate::theme::text_size(theme::META_SIZE))
        .text_color(cx.theme().muted_foreground)
        .font_features(theme::tabular_figures())
        .child(caption)
}

fn bars(items: &[DistributionBarModel], cx: &App) -> Node {
    let neutral = Hsla::from(rgb(theme::palette(cx.theme().mode).subtle));
    let primary = cx.theme().primary;
    let mut plot = div()
        .id("overview-dist-bars")
        .test_support()
        .flex()
        .items_end()
        .gap(px(2.))
        .h(px(theme::DISTRIBUTION_HEIGHT))
        .border_b_1()
        .border_color(cx.theme().border);
    for item in items {
        plot = plot.child(bar(item, primary, neutral));
    }
    plot
}

// 整列都是悬停目标，矮柱也能读到 tooltip。
fn bar(item: &DistributionBarModel, primary: Hsla, neutral: Hsla) -> Node {
    let detail = item.detail.clone();
    let column = div()
        .id(item.id.clone())
        .test_support()
        .role(Role::Label)
        .aria_label(detail.clone())
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .flex_col()
        .justify_end()
        .tooltip(move |window, cx| Tooltip::new(detail.clone()).build(window, cx));
    let Some(height) = item.bar_height else {
        return column;
    };
    column.child(
        div()
            .w_full()
            .h(px(height))
            .rounded_t(px(theme::CHART_BAR_RADIUS))
            .bg(if item.is_peak { primary } else { neutral }),
    )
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
        .role(Role::Label)
        .aria_label(message)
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
        .tooltip(move |window, cx| Tooltip::new(detail.clone()).build(window, cx))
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
                .w(px(LEADER_COUNT_WIDTH))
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
