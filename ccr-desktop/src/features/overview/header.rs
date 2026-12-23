//! Heading row: title with the embedded lens, range capsule, reload and status line.
use super::{
    Node, OverviewLink, OverviewView, SessionArchiveCopy, UsageStatusAction, UsageStatusCopy,
    model::OverviewReadModel,
};
use crate::{
    locales::{service_error, text},
    shell::{badge, page_header, semantics},
    theme::{self, Tone},
};
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{
    ActiveTheme, IconName, Sizable,
    button::{Button, ButtonVariants},
};
use gpui_kit::{
    App, Context, Div, InteractiveElement, ParentElement, SharedString, StatefulInteractiveElement,
    Styled, div, prelude::FluentBuilder, px,
};

impl OverviewView {
    fn status_text(&self, model: Option<&OverviewReadModel>, cx: &App) -> SharedString {
        if matches!(
            self.requests.environment(),
            ccr_app::runtime::EnvironmentId::Ssh(_)
        ) {
            return SharedString::new_static(if self.loading {
                text(
                    cx,
                    "Reading current SSH environment…",
                    "正在读取当前 SSH 环境…",
                )
            } else {
                self.error
                    .map(|error| service_error(cx, error))
                    .unwrap_or_else(|| {
                        text(
                            cx,
                            "Read-only SSH session snapshot and remote configuration facts",
                            "SSH 只读会话快照与远端配置事实",
                        )
                    })
            });
        }
        let Some(model) = model else {
            let state = if self.loading {
                Some(text(cx, "Reading local usage…", "正在读取本机用量…"))
            } else {
                self.error.map(|error| service_error(cx, error))
            };
            return SharedString::new_static(
                state.unwrap_or_else(|| text(cx, "Usage has not been read yet.", "尚未读取用量。")),
            );
        };
        if self.loading {
            model.header.loading_status.clone()
        } else if let Some(error) = self.error {
            format!(
                "{}{} · {}",
                text(cx, "Update failed: ", "更新失败："),
                service_error(cx, error),
                model.header.shown_status
            )
            .into()
        } else {
            model.header.window_status.clone()
        }
    }

    pub(super) fn header(
        &self,
        model: Option<&OverviewReadModel>,
        usage: Option<&UsageStatusCopy>,
        sessions: Option<&SessionArchiveCopy>,
        cx: &mut Context<Self>,
    ) -> Div {
        let remote = matches!(
            self.requests.environment(),
            ccr_app::runtime::EnvironmentId::Ssh(_)
        );
        let status = self.status_text(model, cx);
        let announced = match model {
            Some(model) if !remote && self.loading => model.header.loading_label.clone(),
            Some(model) if !remote && self.error.is_none() => model.header.done_label.clone(),
            _ => status.clone(),
        };
        let ink = if self.error.is_some() {
            cx.theme().warning
        } else {
            cx.theme().muted_foreground
        };
        let mut title = div()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(theme::SECTION_GAP))
            .when(!remote || self.remote_scope.is_none(), |title| {
                title.child(
                    div()
                        .id("overview-heading")
                        .test_support()
                        .role(gpui_kit::Role::Heading)
                        .aria_level(1)
                        .text_size(crate::theme::text_size(theme::TITLE_SIZE))
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child(text(cx, "Overview", "运行概览")),
                )
            });
        if self.remote_scope.is_none()
            && !crate::frame_diagnostics::skip_chrome()
            && let Some(lens) = &self.lens
        {
            title = title.child(lens.clone());
        }
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(px(theme::CONTROL_GAP))
            .child(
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
                            .items_center()
                            .gap(px(theme::CONTROL_GAP))
                            .when(!remote, |row| row.child(self.windows(cx)))
                            .child(semantics::keyboard_ring(semantics::ghost_button(
                                Button::new("overview-refresh")
                                    .track_focus(&self.entry_focus.reload)
                                    .icon(IconName::RefreshCw)
                                    .label(if remote {
                                        text(cx, "Refresh SSH facts", "刷新 SSH 状态")
                                    } else {
                                        text(cx, "Reload", "重新读取")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                                self.loading || !self.requests.configured(),
                                self.loading,
                                cx,
                            ))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(theme::CONTROL_GAP))
                    .child(badge::dot(if self.error.is_some() {
                        ink
                    } else if model.is_some() && !self.loading {
                        cx.theme().primary
                    } else {
                        cx.theme().input
                    }))
                    .child(
                        div()
                            .id("overview-status")
                            .test_support()
                            .role(gpui_kit::Role::Status)
                            .aria_label(announced)
                            // 正在更新、更新完成和更新失败都由这一处播报。
                            .a11y_synthetic_children(|tree| {
                                tree.parent_node()
                                    .set_live(gpui_kit::accesskit::Live::Polite)
                            })
                            .text_size(crate::theme::text_size(theme::META_SIZE))
                            .text_color(ink)
                            .child(status),
                    )
                    .children(usage.map(|usage| self.usage_status(usage, cx)))
                    .children(sessions.map(|sessions| {
                        data_status_line(
                            "overview-session-archive",
                            "overview-session-archive-stale",
                            &sessions.line,
                            sessions.warning,
                            cx,
                        )
                    }))
                    .when(self.fixture, |row| {
                        row.child(
                            div()
                                .text_size(crate::theme::text_size(theme::META_SIZE))
                                .text_color(cx.theme().warning)
                                .child(text(cx, "Isolated demo", "隔离演示")),
                        )
                    }),
            )
    }

    /// 用量数据状态与它唯一的处理入口。换行时文字先折行，入口整体移到下一行。
    #[inline(never)]
    fn usage_status(&self, usage: &UsageStatusCopy, cx: &mut Context<Self>) -> gpui_kit::Div {
        let action = usage.action.map(|action| {
            let (id, label, link, focus) = match action {
                UsageStatusAction::Sync => (
                    "overview-sync-usage",
                    text(cx, "Sync usage", "同步用量"),
                    OverviewLink::SyncUsage,
                    &self.entry_focus.sync,
                ),
                UsageStatusAction::Install => (
                    "overview-open-install",
                    text(cx, "Install or update llmusage", "安装或更新 llmusage"),
                    OverviewLink::Install,
                    &self.entry_focus.install,
                ),
            };
            semantics::keyboard_ring(semantics::ghost_button(
                Button::new(id)
                    .track_focus(focus)
                    .label(label)
                    .small()
                    .on_click(cx.listener(move |this, _, _, cx| this.open(link, cx))),
                false,
                false,
                cx,
            ))
        });
        div()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(theme::CONTROL_GAP))
            .children(usage.line.as_ref().map(|line| {
                data_status_line(
                    "overview-last-sync",
                    "overview-last-sync-stale",
                    line,
                    usage.warning,
                    cx,
                )
            }))
            .children(action)
    }

    /// Page-level 7D/30D/90D range capsule; it applies to the whole page.
    fn windows(&self, cx: &mut Context<Self>) -> gpui_kit::Div {
        let disabled = !self.requests.configured();
        let mut group = page_header::capsule(cx).self_center();
        for (id, days, label) in [
            ("overview-window-7", 7_u16, "7D"),
            ("overview-window-30", 30, "30D"),
            ("overview-window-90", 90, "90D"),
        ] {
            group = group.child(semantics::keyboard_ring(semantics::tab(
                semantics::button(
                    Button::new(id)
                        .label(label)
                        .ghost()
                        .on_click(cx.listener(move |this, _, _, cx| this.set_days(days, cx))),
                    disabled,
                    false,
                    cx,
                ),
                self.days == days,
                disabled,
                cx,
            )));
        }
        group
    }
}

// 圆点旁的文字写明它标记的是什么，不只靠颜色。
fn data_status_line(
    id: &'static str,
    warning_id: &'static str,
    line: &SharedString,
    warning: bool,
    cx: &App,
) -> Node {
    div()
        .id(id)
        .test_support()
        .role(gpui_kit::Role::Label)
        .aria_label(line.clone())
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(theme::CONTROL_GAP))
        .text_size(crate::theme::text_size(theme::META_SIZE))
        .text_color(cx.theme().muted_foreground)
        .child("·")
        .when(warning, |row| {
            row.child(
                badge::dot(theme::tone_colors(Tone::Warning, cx.theme().mode).ink)
                    .id(warning_id)
                    .test_support(),
            )
        })
        .child(div().min_w_0().child(line.clone()))
}
