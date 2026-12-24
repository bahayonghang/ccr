//! Decorate the existing Button node; this builder is never rendered.
use gpui_kit::component::{
    ActiveTheme, Disableable, FocusableExt, Selectable,
    button::{Button, ButtonCustomVariant, ButtonRounded, ButtonVariants},
};
use gpui_kit::{
    App, InteractiveElement, Interactivity, IntoElement, MouseMoveEvent, PlatformInput, RenderOnce,
    Role, SharedString, StatefulInteractiveElement, Styled, Window, point, px,
};

/// Exposes an element (usually a Kit `Button`) as a stateful interactive
/// element only to write accessibility properties on its own node; the
/// wrapper itself is never rendered.
pub(crate) struct Builder<T>(pub(crate) T);
impl<T: InteractiveElement> InteractiveElement for Builder<T> {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.0.interactivity()
    }
}
impl<T: InteractiveElement> StatefulInteractiveElement for Builder<T> {}

/// Marks an element as plain text that assistive technology reads as `name`.
///
/// 系统无障碍接口给 `Role::Label` 取名时只读 value，单设 `aria_label` 时读屏器拿到空名称，所以两处同写。
pub(crate) trait NamedText: StatefulInteractiveElement + Sized {
    fn named_text(self, name: impl Into<SharedString>) -> Self {
        let name = name.into();
        self.role(Role::Label)
            .aria_label(name.clone())
            .aria_value(name)
    }
}
impl<T: StatefulInteractiveElement> NamedText for T {}

pub fn button(button: Button, disabled: bool, busy: bool, cx: &App) -> Button {
    let mut button = button.rounded(ButtonRounded::Size(gpui_kit::px(crate::theme::PILL_RADIUS)));
    if disabled {
        button = button
            .text_color(cx.theme().muted_foreground)
            .bg(cx.theme().muted)
            .border_color(cx.theme().input);
    }
    states(button, disabled, busy)
}

/// A ghost header or toolbar action. It has the same disabled and busy semantics
/// as [`button`], but a disabled ghost keeps its transparent background and only
/// mutes its ink, so it never reads as more clickable than an enabled one.
///
/// 用于页头、工具栏和翻页的次要动作；全局 `button` 不变。
pub fn ghost_button(button: Button, disabled: bool, busy: bool, cx: &App) -> Button {
    let mut button = button
        .ghost()
        .rounded(ButtonRounded::Size(gpui_kit::px(crate::theme::PILL_RADIUS)));
    if disabled {
        button = button
            .text_color(cx.theme().muted_foreground)
            .bg(gpui_kit::transparent_black())
            .border_color(gpui_kit::transparent_black());
    }
    states(button, disabled, busy)
}

/// Draws the Kit focus ring only while the last input came from the keyboard,
/// like `focus_visible` on plain elements. Kit buttons otherwise draw it whenever
/// they hold focus, including focus the shell restored without any key press.
/// Focus itself and the Tab order are unchanged. Apply it as the outermost decoration.
pub fn keyboard_ring(button: Button) -> KeyboardRing {
    KeyboardRing(button)
}

/// Hides every keyboard-only focus ring until the next key press.
///
/// 离开窗口前用过键盘时，GPUI 仍记得最后一次输入是按键；窗口重新激活不算键盘操作。
/// GPUI 没有改写输入方式的接口，这里补一次位于窗口之外的指针移动，不会悬停任何元素。
pub(super) fn hide_keyboard_ring(window: &mut Window, cx: &mut App) {
    if window.last_input_was_keyboard() {
        let outside = MouseMoveEvent {
            position: point(px(-1.), px(-1.)),
            pressed_button: None,
            modifiers: window.modifiers(),
        };
        window.dispatch_event(PlatformInput::MouseMove(outside), cx);
    }
}

/// A finished Kit button whose focus ring follows [`keyboard_ring`].
#[derive(IntoElement)]
pub struct KeyboardRing(Button);

impl RenderOnce for KeyboardRing {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        // 输入方式改变时 GPUI 会重绘整个窗口，按绘制时的窗口状态判断即可。
        self.0.focus_ring(window.last_input_was_keyboard())
    }
}

pub fn disclosure(button: Button, expanded: bool) -> Button {
    Builder(button)
        .aria_expanded(expanded)
        .a11y_synthetic_children(move |tree| tree.parent_node().set_expanded(expanded))
        .0
}

// 禁用与忙碌的交互和无障碍语义：两种按钮外观共用。
fn states(button: Button, disabled: bool, busy: bool) -> Button {
    Builder(button.disabled(disabled).tab_stop(!disabled))
        .a11y_synthetic_children(move |tree| {
            let node = tree.parent_node();
            if disabled {
                node.set_disabled();
            } else {
                node.clear_disabled();
            }
            if busy {
                node.set_busy();
            } else {
                node.clear_busy();
            }
        })
        .0
}

/// Segmented options and platform text tabs retain Kit keyboard/focus behavior
/// while owning their Gemini-style tonal selection fills (`hover < pressed < selected`).
/// Selected items render a solid primary-tonal fill and primary ink with no drop
/// shadow and no border, keeping a constant medium weight (`500`) across states so
/// option widths never jitter; disabled items retain an opaque control border and
/// muted colors even when selected.
pub fn tab(button: Button, selected: bool, disabled: bool, cx: &App) -> Button {
    let colors = crate::theme::tab_colors(cx);
    let custom = if disabled {
        ButtonCustomVariant::new(cx)
            .color(cx.theme().input)
            .foreground(cx.theme().muted_foreground)
            .hover(cx.theme().muted)
            .active(cx.theme().muted)
    } else {
        ButtonCustomVariant::new(cx)
            .color(gpui_kit::transparent_black())
            .foreground(if selected {
                colors.selected_foreground
            } else {
                colors.foreground
            })
            .hover(if selected {
                colors.selected
            } else {
                colors.hover
            })
            .active(if selected {
                colors.selected
            } else {
                colors.pressed
            })
    };
    button
        .custom(custom)
        .selected(selected)
        .toggled(selected)
        .border_1()
        .rounded(gpui_kit::px(crate::theme::PILL_RADIUS))
        .bg(if disabled {
            cx.theme().muted
        } else if selected {
            colors.selected
        } else {
            gpui_kit::transparent_black()
        })
        .text_color(if disabled {
            cx.theme().muted_foreground
        } else if selected {
            colors.selected_foreground
        } else {
            colors.foreground
        })
        .border_color(if disabled {
            cx.theme().input
        } else {
            gpui_kit::transparent_black()
        })
        .font_weight(gpui_kit::FontWeight::MEDIUM)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{
        AppContext, Context, IntoElement, ParentElement, Render, Styled, TestAppContext, Window,
        WindowOptions, div,
    };
    use std::{cell::Cell, rc::Rc};

    struct Harness {
        clicks: Rc<Cell<usize>>,
    }

    impl Render for Harness {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let clicks = self.clicks.clone();
            div()
                .flex()
                .gap(gpui_kit::px(8.))
                .child(ghost_button(
                    Button::new("ghost-on").label("Reload"),
                    false,
                    false,
                    cx,
                ))
                .child(ghost_button(
                    Button::new("ghost-off")
                        .label("Reload")
                        .on_click(move |_, _, _| clicks.set(clicks.get() + 1)),
                    true,
                    true,
                    cx,
                ))
        }
    }

    #[gpui_kit::test]
    fn disabled_ghost_button_keeps_its_disabled_semantics(cx: &mut TestAppContext) {
        let clicks = Rc::new(Cell::new(0));
        let shared = clicks.clone();
        let (handle, _) = cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| Harness { clicks: shared })
            })
            .unwrap()
        });
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            // 透明底只改外观：禁用按钮没有焦点绑定、点击无效。
            assert_eq!(window.find("ghost-off").focused(), None);
            assert_ne!(window.find("ghost-on").disabled(), Some(true));
            assert_eq!(window.find("ghost-on").focused(), Some(false));
            window.click("ghost-off", cx);
            window.remove_window();
        })
        .unwrap();
        assert_eq!(clicks.get(), 0);
    }

    struct TabHarness {
        active: usize,
        disabled_clicks: Rc<Cell<usize>>,
    }

    impl Render for TabHarness {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let disabled_clicks = self.disabled_clicks.clone();
            let mut capsule = super::super::page_header::capsule(cx);
            for (index, (id, label)) in [
                ("tab-overview", "Overview"),
                ("tab-monitoring", "Global Monitoring"),
                ("tab-window", "90D"),
            ]
            .into_iter()
            .enumerate()
            {
                let mut item = tab(
                    button(Button::new(id).label(label).ghost(), false, false, cx).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.active = index;
                            cx.notify();
                        }),
                    ),
                    self.active == index,
                    false,
                    cx,
                );
                assert!(
                    item.style().box_shadow.is_none(),
                    "tonal tab {id} must not carry a drop shadow"
                );
                capsule = capsule.child(item);
            }
            let mut disabled_selected = tab(
                button(
                    Button::new("tab-disabled-selected")
                        .label("Disabled")
                        .ghost()
                        .on_click(move |_, _, _| {
                            disabled_clicks.set(disabled_clicks.get() + 1);
                        }),
                    true,
                    false,
                    cx,
                ),
                true,
                true,
                cx,
            );
            assert!(
                disabled_selected.style().box_shadow.is_none(),
                "disabled tab must not carry a drop shadow"
            );
            div()
                .flex()
                .flex_col()
                .gap(gpui_kit::px(8.))
                .child(capsule)
                .child(disabled_selected)
        }
    }

    #[gpui_kit::test]
    fn tonal_tab_selection_keeps_option_widths_stable_and_disabled_tab_opaque(
        cx: &mut TestAppContext,
    ) {
        let disabled_clicks = Rc::new(Cell::new(0));
        let shared = disabled_clicks.clone();
        let (handle, _) = cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| TabHarness {
                    active: 0,
                    disabled_clicks: shared,
                })
            })
            .unwrap()
        });
        cx.update_window(handle, |_, window, cx| {
            for preference in [
                crate::theme::Preference::Light,
                crate::theme::Preference::Dark,
            ] {
                window.blur(cx);
                crate::theme::apply(preference, window, cx);
                window.render_frame(cx);
                let ids = ["tab-overview", "tab-monitoring", "tab-window"];
                let initial_widths: Vec<_> = ids
                    .iter()
                    .map(|id| window.find(*id).bounds().size.width)
                    .collect();

                for target in ids {
                    window.click(target, cx);
                    window.render_frame(cx);
                    let current_widths: Vec<_> = ids
                        .iter()
                        .map(|id| window.find(*id).bounds().size.width)
                        .collect();
                    assert_eq!(
                        current_widths, initial_widths,
                        "switching selection to {target} must not jitter tab widths"
                    );
                }

                // 选中项应绘制实色 tonal 填充、无可见边框；禁用+选中项保留 muted 背景与不透明 control 边框。
                let tabs = crate::theme::tab_colors(cx);
                let selected_bounds = window
                    .find("tab-window")
                    .bounds()
                    .scale(window.scale_factor());
                let quads = window.painted_quads();
                assert!(
                    quads.iter().any(|quad| {
                        quad.bounds == selected_bounds
                            && quad.background == gpui_kit::Background::from(tabs.selected)
                    }),
                    "missing selected tonal quad"
                );
                assert!(
                    !quads.iter().any(|quad| {
                        quad.bounds == selected_bounds
                            && quad.border_widths.left.as_f32() > 0.
                            && quad.border_color.a > 0.
                    }),
                    "unfocused selected tonal tab must not paint a visible border"
                );

                // 键盘焦点独立于选中态：选中项获焦时保留 tonal 填充并绘出独立焦点环。
                for _ in 0..4 {
                    window.focus_next(cx);
                    window.render_frame(cx);
                    if window.find("tab-window").focused() == Some(true) {
                        break;
                    }
                }
                assert_eq!(window.find("tab-window").focused(), Some(true));
                let focused_quads = window.painted_quads();
                let ring_pad = gpui_kit::px(12.).scale(window.scale_factor());
                let ring_rgb = gpui_kit::Rgba::from(cx.theme().ring);
                let focus_ring_found = focused_quads.iter().any(|quad| {
                    let is_tight_ring = quad.border_widths.left.as_f32() > 0.
                        && quad.border_color.a > 0.
                        && quad.bounds.left() < selected_bounds.left()
                        && quad.bounds.top() < selected_bounds.top()
                        && quad.bounds.right() > selected_bounds.right()
                        && quad.bounds.bottom() > selected_bounds.bottom()
                        && quad.bounds.size.width <= selected_bounds.size.width + ring_pad
                        && quad.bounds.size.height <= selected_bounds.size.height + ring_pad;
                    if !is_tight_ring {
                        return false;
                    }
                    let q_rgb = gpui_kit::Rgba::from(quad.border_color);
                    let matches_ring = (q_rgb.r - ring_rgb.r).abs() < 0.02
                        && (q_rgb.g - ring_rgb.g).abs() < 0.02
                        && (q_rgb.b - ring_rgb.b).abs() < 0.02;
                    let absent_unfocused = !quads.iter().any(|prev| {
                        prev.bounds == quad.bounds && prev.border_color == quad.border_color
                    });
                    matches_ring && absent_unfocused
                });
                assert!(
                    focus_ring_found,
                    "selected tab keeps independent focus ring"
                );
                assert!(
                    focused_quads.iter().any(|quad| {
                        quad.bounds == selected_bounds
                            && quad.background == gpui_kit::Background::from(tabs.selected)
                    }),
                    "focused selected tab preserves tonal fill"
                );

                let disabled_node = window.find("tab-disabled-selected");
                assert_eq!(disabled_node.focused(), None);
                let disabled_bounds = disabled_node.bounds().scale(window.scale_factor());
                assert!(
                    focused_quads.iter().any(|quad| {
                        quad.bounds == disabled_bounds
                            && quad.background == gpui_kit::Background::from(cx.theme().muted)
                    }),
                    "disabled selected tab lost muted background"
                );
                let disabled_border = focused_quads
                    .iter()
                    .find(|quad| {
                        quad.bounds == disabled_bounds && quad.border_widths.left.as_f32() > 0.
                    })
                    .unwrap_or_else(|| panic!("disabled selected tab missing control border quad"));
                assert_eq!(disabled_border.border_color, cx.theme().input);
                assert_eq!(disabled_border.border_color.a, 1.);

                window.click("tab-disabled-selected", cx);
            }
            window.remove_window();
        })
        .unwrap();
        assert_eq!(disabled_clicks.get(), 0);
    }
}
