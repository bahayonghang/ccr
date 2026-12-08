//! Isolated status bar entity and 30s clock mounted as a GPUI cached view.
use super::*;
use gpui_kit::WeakEntity;

pub(super) struct Clock {
    value: String,
    _tick: gpui_kit::Task<()>,
}

impl Clock {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        Self {
            value: chrono::Local::now().format("%H:%M").to_string(),
            _tick: cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(30))
                        .await;
                    if this
                        .update(cx, |this, cx| {
                            // 分钟文本不变就不重绘：空闲窗口不应每 30 s 多呈现一帧。
                            let value = chrono::Local::now().format("%H:%M").to_string();
                            if value != this.value {
                                this.value = value;
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }),
        }
    }
}

impl Render for Clock {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("status-clock")
            .test_support()
            .aria_label(self.value.clone())
            .font_family(cx.theme().mono_font_family.clone())
            .text_size(cx.theme().mono_font_size)
            .child(self.value.clone())
    }
}

pub(super) struct StatusBarView {
    shell: WeakEntity<Shell>,
    clock: Entity<Clock>,
    renders: usize,
}

impl StatusBarView {
    pub(super) fn new(shell: WeakEntity<Shell>, cx: &mut Context<Self>) -> Self {
        Self {
            shell,
            clock: cx.new(Clock::new),
            renders: 0,
        }
    }

    pub(super) fn render_count(&self) -> usize {
        self.renders
    }
}

struct StatusSnapshot {
    status: String,
    env_name: String,
    env_state_label: &'static str,
    preferences_loaded: bool,
    connection_state: environment::ConnectionState,
    menu_was_open: bool,
    status_focus: FocusHandle,
    trigger_focus: FocusHandle,
}

impl Render for StatusBarView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders = self.renders.wrapping_add(1);
        let Some(shell) = self.shell.upgrade() else {
            return div().size_full().into_any_element();
        };
        let snapshot = {
            let shell = shell.read(cx);
            StatusSnapshot {
                status: shell.environment_status(cx),
                env_name: shell.environment_name(cx),
                env_state_label: shell.environment_connection_label(cx),
                preferences_loaded: shell.preferences_loaded,
                connection_state: shell.active_environment.state,
                menu_was_open: shell.active_environment.menu,
                status_focus: shell.status_focus.clone(),
                trigger_focus: shell.active_environment.trigger_focus.clone(),
            }
        };
        let mut status_bar = div()
            .id("shell-status")
            .test_support()
            .role(gpui_kit::Role::Status)
            .aria_label(snapshot.status.clone())
            .track_focus(&snapshot.status_focus)
            .tab_stop(true)
            .size_full()
            .px(px(theme::SECTION_GAP))
            .flex()
            .items_center()
            .border_t_1()
            .border_color(cx.theme().status_bar_border)
            .focus(|style| style.border_color(cx.theme().ring))
            .text_size(crate::theme::text_size(theme::META_SIZE))
            .text_color(cx.theme().muted_foreground);
        if !crate::frame_diagnostics::skip_chrome() {
            status_bar = status_bar.child(status_contents(&self.shell, &self.clock, &snapshot, cx));
        }
        status_bar.into_any_element()
    }
}

#[inline(never)]
fn status_contents(
    shell: &WeakEntity<Shell>,
    clock: &Entity<Clock>,
    snapshot: &StatusSnapshot,
    cx: &gpui_kit::App,
) -> impl IntoElement {
    let colors = cx.theme();
    let menu_was_open = snapshot.menu_was_open;
    let state = if !snapshot.preferences_loaded {
        colors.muted_foreground
    } else {
        match snapshot.connection_state {
            environment::ConnectionState::Connected => colors.success,
            environment::ConnectionState::Connecting => colors.info,
            _ => colors.warning,
        }
    };
    let mut routes = div().flex().items_center().gap(px(theme::NAV_ROW_GAP));
    for (id, destination, en, zh) in [
        (
            "status-overview",
            Destination::Dashboard,
            "01 Overview",
            "01 概览",
        ),
        ("status-usage", Destination::Usage, "02 Usage", "02 用量"),
        (
            "status-sessions",
            Destination::AgentSessions,
            "03 Sessions",
            "03 会话",
        ),
        (
            "status-commands",
            Destination::Commands,
            "04 Commands",
            "04 命令",
        ),
    ] {
        let route_shell = shell.clone();
        routes = routes.child(
            gpui_kit::base::Button::new(id)
                .accessibility_label(text(cx, en, zh))
                .h(px(22.))
                .px(px(4.))
                .rounded(px(theme::SELECTION_RADIUS))
                .border_2()
                .border_color(gpui_kit::transparent_black())
                .hover(|style| style.bg(colors.secondary_hover))
                .active(|style| style.bg(colors.secondary_active))
                .focus_visible(|style| style.border_color(colors.ring))
                .child(text(cx, en, zh))
                .on_click(move |_, window, cx| {
                    if let Some(shell) = route_shell.upgrade() {
                        shell.update(cx, |shell, cx| {
                            shell.go(destination, Lens::Primary, window, cx)
                        });
                    }
                }),
        );
    }
    let press_shell = shell.clone();
    let click_shell = shell.clone();
    div()
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(theme::CONTROL_GAP))
        .child(div().size(px(6.)).flex_shrink_0().rounded_full().bg(state))
        .child(
            gpui_kit::base::Button::new("environment-switcher")
                .track_focus(&snapshot.trigger_focus)
                .capture_any_mouse_down(move |_, _, cx| {
                    if let Some(shell) = press_shell.upgrade() {
                        shell.update(cx, |shell, _| {
                            shell.active_environment.menu_press = menu_was_open;
                        });
                    }
                })
                .accessibility_label(snapshot.status.clone())
                .flex_1()
                .min_w_0()
                .justify_start()
                .h(px(24.))
                .px(px(4.))
                .rounded(px(theme::SELECTION_RADIUS))
                .border_2()
                .border_color(gpui_kit::transparent_black())
                .hover(|style| style.bg(colors.secondary_hover))
                .focus_visible(|style| style.border_color(colors.ring))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .id("environment-current-name")
                                .test_support()
                                .aria_label(snapshot.env_name.clone())
                                .min_w_0()
                                .max_w(px(320.))
                                .text_ellipsis()
                                .child(snapshot.env_name.clone()),
                        )
                        .child(
                            div()
                                .id("environment-current-state")
                                .test_support()
                                .aria_label(snapshot.env_state_label)
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .child(format!("· {}", snapshot.env_state_label)),
                        ),
                )
                .on_click(move |_, window, cx| {
                    if let Some(shell) = click_shell.upgrade() {
                        shell.update(cx, |shell, cx| shell.toggle_environment_menu(window, cx));
                    }
                }),
        )
        .child(div().h(px(14.)).border_l_1().border_color(colors.border))
        .child(routes)
        .child(div().h(px(14.)).border_l_1().border_color(colors.border))
        .child(clock.clone())
}

#[cfg(test)]
mod clock_tests {
    #![allow(clippy::unwrap_used)]
    use super::Clock;
    use gpui_kit::{AppContext, TestAppContext};
    use std::{cell::Cell, rc::Rc, time::Duration};

    /// The 30 s tick must not repaint when the minute text is unchanged:
    /// an idle window would otherwise present two frames per minute.
    #[gpui_kit::test]
    async fn clock_tick_repaints_only_when_the_minute_text_changes(cx: &mut TestAppContext) {
        let clock = cx.new(Clock::new);
        let notified = Rc::new(Cell::new(0usize));
        let seen = notified.clone();
        let _sub = cx.update(|cx| cx.observe(&clock, move |_, _| seen.set(seen.get() + 1)));
        for _ in 0..2 {
            cx.executor().advance_clock(Duration::from_secs(30));
            cx.run_until_parked();
        }
        // 两次 30 s 节拍之间分钟最多跨越一次（真实时间只过去几毫秒），所以至多一次重绘。
        assert!(
            notified.get() < 2,
            "clock repainted {} times in two ticks",
            notified.get()
        );
    }
}
