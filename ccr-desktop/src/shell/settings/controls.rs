//! Shadow-free Settings primitives (DESIGN.md Global Settings & Elevation, #353).
//!
//! Shared across Appearance, Workbench, Environment, Diagnostics and Search:
//! - [`flat_dropdown`] / [`DropdownState`]: opaque flat `flyout` selector with
//!   full keyboard navigation (`Up`/`Down`/`Home`/`End`/`Enter`/`Space`/`Esc`),
//!   outside-click close and focus return to trigger.
//! - [`flat_switch`]: `40×20` accessible toggle switch (`control-edge` off,
//!   active accent on, `Role::Switch`, `Space`/`Enter`, disabled state).
//! - [`setting_card`]: `64px` min-height flat card with `8px` radius, `1px`
//!   `sheet-edge` border, `18px` left icon, `400/600` weights only, and auto
//!   wrapping when remaining label width drops below `120px`.
//! - [`expander_card`] / [`expander_sub_row`]: whole-row clickable `64px`
//!   header (`aria-expanded`, `Enter`/`Space`, event-stop wrapper for header
//!   controls) expanding to `1px`-divided `56px`-indented `48px` sub-rows.

use crate::shell::{
    flyout::{self, MenuKey},
    semantics,
};
use crate::theme;
use gpui_kit::{
    App, Context, Div, FocusHandle, FontWeight, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, ParentElement, SharedString, StatefulInteractiveElement, Styled,
    Window,
    accesskit::Toggled,
    anchored,
    assets::IconName,
    base::{Button as Control, TestSupportExt},
    component::{
        ActiveTheme, Disableable, Icon,
        button::{Button, ButtonRounded},
    },
    deferred, div,
    prelude::FluentBuilder,
    px,
};

/// Minimum height of a standard setting card or expander header (`64px`).
pub const CARD_MIN_HEIGHT: f32 = 64.;
/// Corner radius of a setting card (`8px`).
pub const CARD_RADIUS: f32 = theme::CARD_RADIUS;
/// Size of the leading monochrome icon in a setting card (`18px`).
pub const CARD_ICON_SIZE: f32 = 18.;
/// Minimum horizontal room kept for title/description before the trailing
/// control wraps below the copy (`120px`).
pub const CARD_LABEL_WRAP_MIN_WIDTH: f32 = 120.;
/// Horizontal padding + icon + gaps inside a setting card (`16*2 + 18 + 16 + 12`).
const CARD_HORIZONTAL_OVERHEAD: f32 = 78.;
/// Minimum height of an expanded sub-row (`48px`).
pub const SUB_ROW_MIN_HEIGHT: f32 = 48.;
/// Left indent of an expanded sub-row aligning with card copy (`56px`).
pub const SUB_ROW_INDENT: f32 = 56.;
/// Dimensions of [`flat_switch`].
pub const SWITCH_WIDTH: f32 = 40.;
pub const SWITCH_HEIGHT: f32 = 20.;
pub const SWITCH_THUMB_SIZE: f32 = 14.;
/// Height of one flat dropdown menu item (`32px`).
pub const DROPDOWN_OPTION_HEIGHT: f32 = 32.;
/// Default width of a settings dropdown trigger and menu (`200px`).
pub const DROPDOWN_DEFAULT_WIDTH: f32 = 200.;

/// Returns `true` when the remaining label width inside a setting card would
/// fall below [`CARD_LABEL_WRAP_MIN_WIDTH`] (`120px`), signaling that the
/// trailing control should wrap below the copy instead of crushing the title.
pub const fn should_wrap_card_control(available_width: f32, control_width: f32) -> bool {
    let remaining = available_width - CARD_HORIZONTAL_OVERHEAD - control_width;
    remaining < CARD_LABEL_WRAP_MIN_WIDTH
}

/// One selectable item in [`flat_dropdown`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropdownOption {
    pub id: &'static str,
    pub label: SharedString,
    pub disabled: bool,
}

impl DropdownOption {
    pub fn new(id: &'static str, label: impl Into<SharedString>) -> Self {
        Self {
            id,
            label: label.into(),
            disabled: false,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

/// Focus and open/highlight state for one [`flat_dropdown`] instance.
pub struct DropdownState {
    pub open: bool,
    pub press_was_open: bool,
    pub highlight: Option<usize>,
    pub trigger: FocusHandle,
    pub menu: FocusHandle,
}

impl DropdownState {
    pub fn new(cx: &mut App) -> Self {
        Self {
            open: false,
            press_was_open: false,
            highlight: None,
            trigger: cx.focus_handle(),
            menu: cx.focus_handle().tab_stop(false),
        }
    }

    /// Open the dropdown highlighting `current`, moving keyboard focus to the menu.
    pub fn open(&mut self, current: usize, count: usize, window: &mut Window, cx: &mut App) {
        self.open = true;
        self.highlight = if count == 0 {
            None
        } else {
            Some(current.min(count - 1))
        };
        window.focus(&self.menu, cx);
    }

    /// Close the dropdown; when `restore_focus` is true, focus returns to the trigger.
    pub fn close(&mut self, restore_focus: bool, window: &mut Window, cx: &mut App) -> bool {
        if !self.open {
            return false;
        }
        self.open = false;
        self.highlight = None;
        if restore_focus {
            window.focus(&self.trigger, cx);
        }
        true
    }

    /// Toggle open state from a trigger click (accounting for outside-mouse-down
    /// dismissal that ran just before the click handler).
    pub fn toggle(&mut self, current: usize, count: usize, window: &mut Window, cx: &mut App) {
        let was_open = if window.last_input_was_keyboard() {
            self.open
        } else {
            self.press_was_open
        };
        if was_open {
            self.close(true, window, cx);
        } else {
            self.open(current, count, window, cx);
        }
    }

    /// Handle a keyboard event while the menu is focused.
    pub fn handle_key(&mut self, event: &KeyDownEvent, options: &[DropdownOption]) -> MenuKey {
        let key = event.keystroke.key.as_str();
        let raw = flyout::menu_key(key, self.highlight, options.len(), true);
        match raw {
            MenuKey::Move(mut index) => {
                // 跳过禁用项，避免键盘高亮停在不可选项上。
                if options.get(index).is_some_and(|opt| opt.disabled) && !options.is_empty() {
                    let step = if key == "up" || key == "end" {
                        options.len() - 1
                    } else {
                        1
                    };
                    for _ in 0..options.len() {
                        index = (index + step) % options.len();
                        if !options[index].disabled {
                            break;
                        }
                    }
                }
                if options.get(index).is_some_and(|opt| !opt.disabled) {
                    self.highlight = Some(index);
                    MenuKey::Move(index)
                } else {
                    MenuKey::Ignore
                }
            }
            MenuKey::Activate(index) => {
                if options.get(index).is_some_and(|opt| !opt.disabled) {
                    MenuKey::Activate(index)
                } else {
                    MenuKey::Ignore
                }
            }
            other => other,
        }
    }
}

/// Callback invoked when a dropdown item is chosen.
pub type DropdownSelectFn<V> = Box<dyn Fn(&mut V, usize, &mut Window, &mut Context<V>)>;
/// Optional callback invoked just before opening a dropdown (e.g. closing sibling menus).
pub type DropdownBeforeOpenFn<V> = Box<dyn Fn(&mut V, &mut Window, &mut Context<V>)>;

/// Callbacks driving a [`flat_dropdown`] inside any GPUI view `V`.
pub struct DropdownHandlers<V: 'static> {
    pub state: fn(&V) -> &DropdownState,
    pub state_mut: fn(&mut V) -> &mut DropdownState,
    pub on_select: DropdownSelectFn<V>,
    pub on_before_open: Option<DropdownBeforeOpenFn<V>>,
}

/// Shadow-free generic dropdown built on [`flyout::surface`] + zero-height anchor.
#[allow(clippy::too_many_arguments)]
pub fn flat_dropdown<V: 'static>(
    view: &V,
    id: &'static str,
    label: impl Into<SharedString>,
    width: f32,
    options: Vec<DropdownOption>,
    selected: usize,
    disabled: bool,
    handlers: DropdownHandlers<V>,
    cx: &mut Context<V>,
) -> Div {
    let label = label.into();
    let state = (handlers.state)(view);
    let current_label = options
        .get(selected)
        .map(|opt| opt.label.clone())
        .unwrap_or_default();
    let count = options.len();
    let state_get = handlers.state;
    let state_mut = handlers.state_mut;
    let on_select = std::rc::Rc::new(handlers.on_select);
    let on_before_open = handlers.on_before_open.map(std::rc::Rc::new);

    let before_open_key = on_before_open.clone();
    let before_open_click = on_before_open;
    let trigger = Button::new(id)
        .role(gpui_kit::Role::ComboBox)
        .label(current_label.clone())
        .accessibility_label(label.clone())
        .outline()
        .dropdown_caret(true)
        .rounded(ButtonRounded::Size(px(theme::INPUT_RADIUS)))
        .border_color(cx.theme().input)
        .shadow_none()
        .w_full()
        .track_focus(&state.trigger)
        .aria_expanded(state.open)
        .disabled(disabled)
        .tab_stop(!disabled)
        .capture_any_mouse_down(cx.listener(move |this, _: &MouseDownEvent, _, _| {
            let dd = state_mut(this);
            dd.press_was_open = dd.open;
        }))
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            if disabled {
                return;
            }
            let key = event.keystroke.key.as_str();
            if matches!(key, "down" | "up" | "space" | "enter") && !state_get(this).open {
                if let Some(before) = &before_open_key {
                    before(this, window, cx);
                }
                state_mut(this).open(selected, count, window, cx);
                cx.stop_propagation();
                cx.notify();
            }
        }))
        .on_click(cx.listener(move |this, _, window, cx| {
            if disabled {
                return;
            }
            let will_open = if window.last_input_was_keyboard() {
                !state_get(this).open
            } else {
                !state_get(this).press_was_open
            };
            if will_open && let Some(before) = &before_open_click {
                before(this, window, cx);
            }
            state_mut(this).toggle(selected, count, window, cx);
            cx.stop_propagation();
            cx.notify();
        }));
    let trigger = semantics::Builder(trigger).aria_value(current_label).0;

    let open = state.open;
    let highlight = state.highlight;
    let menu_focus = state.menu.clone();
    let options_for_key = options.clone();
    let select_for_key = on_select.clone();
    let layers = theme::layers(cx);
    let fg = cx.theme().foreground;
    let muted_fg = cx.theme().muted_foreground;
    let accent = cx.theme().primary;

    let mut menu = flyout::surface(div(), cx)
        .id(SharedString::from(format!("{id}-menu")))
        .test_support()
        .role(gpui_kit::Role::Menu)
        .aria_label(label)
        .track_focus(&menu_focus)
        .occlude()
        .on_mouse_down_out(cx.listener(move |this, _: &MouseDownEvent, window, cx| {
            if state_mut(this).close(false, window, cx) {
                cx.notify();
            }
        }))
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            match state_mut(this).handle_key(event, &options_for_key) {
                MenuKey::Move(_) => {
                    cx.stop_propagation();
                    cx.notify();
                }
                MenuKey::Activate(index) => {
                    state_mut(this).close(true, window, cx);
                    select_for_key(this, index, window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
                MenuKey::Close => {
                    state_mut(this).close(true, window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
                MenuKey::Ignore => {}
            }
        }))
        .mt(px(4.))
        .w(px(width))
        .p(px(4.))
        .flex()
        .flex_col()
        .gap(px(2.))
        .text_size(theme::text_size(theme::BODY_SIZE));

    for (index, option) in options.into_iter().enumerate() {
        let is_current = index == selected;
        let is_highlighted = highlight == Some(index);
        let is_disabled = option.disabled;
        let select_click = on_select.clone();
        let hover_bg = layers.hover.color();
        let press_bg = layers.press.color();
        let mut row = div()
            .id(option.id)
            .test_support()
            .role(gpui_kit::Role::MenuItem)
            .aria_label(option.label.clone())
            .aria_toggled(if is_current {
                Toggled::True
            } else {
                Toggled::False
            })
            .h(px(DROPDOWN_OPTION_HEIGHT))
            .px(px(8.))
            .rounded(px(theme::SELECTION_RADIUS))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(theme::CONTROL_GAP))
            .font_weight(if is_current {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            })
            .text_color(if is_disabled { muted_fg } else { fg })
            .when(is_highlighted && !is_disabled, |el| {
                el.bg(press_bg).aria_active_descendant()
            })
            .when(!is_disabled, |el| {
                el.hover(move |s| s.bg(hover_bg)).on_click(cx.listener(
                    move |this, _, window, cx| {
                        state_mut(this).close(true, window, cx);
                        select_click(this, index, window, cx);
                        cx.stop_propagation();
                        cx.notify();
                    },
                ))
            })
            .child(
                div()
                    .min_w_0()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(option.label),
            );
        if is_current {
            row = row.child(Icon::new(IconName::Check).size(px(14.)).text_color(accent));
        }
        menu = menu.child(row);
    }

    div()
        .w(px(width))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .child(trigger)
        .when(open && !disabled, |this| {
            this.child(
                div().w_full().h_0().child(
                    deferred(anchored().snap_to_window_with_margin(px(8.)).child(menu))
                        .with_priority(1),
                ),
            )
        })
}

/// Shadow-free accessible toggle switch (`40×20` pill track inside a zero-shift
/// `2px` focus ring wrapper).
pub fn flat_switch(
    id: &'static str,
    label: impl Into<SharedString>,
    checked: bool,
    disabled: bool,
    on_toggle: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> Control {
    let label = label.into();
    let colors = cx.theme();
    let layers = theme::layers(cx);
    let track_bg = if checked {
        colors.primary
    } else {
        layers.control_face.color()
    };
    let track_border = if checked {
        colors.primary
    } else {
        layers.control_edge.color()
    };
    let thumb_color = if checked {
        colors.primary_foreground
    } else {
        layers.control_edge.color()
    };
    let mut control = Control::new(id)
        .role(gpui_kit::Role::Switch)
        .accessibility_label(label)
        .aria_toggled(if checked {
            Toggled::True
        } else {
            Toggled::False
        })
        .disabled(disabled)
        .tab_stop(!disabled)
        .a11y_synthetic_children(move |tree| {
            if disabled {
                tree.parent_node().set_disabled();
            } else {
                tree.parent_node().clear_disabled();
            }
        })
        .p(px(1.))
        .rounded(px(theme::PILL_RADIUS))
        .border_2()
        .border_color(gpui_kit::transparent_black())
        .shadow_none()
        .focus_visible(|style| style.border_color(colors.ring))
        .when(disabled, |el| el.opacity(0.45))
        .child(
            div()
                .w(px(SWITCH_WIDTH))
                .h(px(SWITCH_HEIGHT))
                .px(px(2.))
                .rounded(px(theme::PILL_RADIUS))
                .border_1()
                .border_color(track_border)
                .bg(track_bg)
                .flex()
                .items_center()
                .when(checked, |el| el.justify_end())
                .when(!checked, |el| el.justify_start())
                .child(
                    div()
                        .size(px(SWITCH_THUMB_SIZE))
                        .rounded(px(theme::PILL_RADIUS))
                        .bg(thumb_color),
                ),
        );
    if !disabled {
        control = control.on_click(move |_, window, cx| {
            on_toggle(window, cx);
        });
    }
    control
}

/// Properties for [`setting_card`].
pub struct SettingCardProps {
    pub id: &'static str,
    pub icon: IconName,
    pub title: SharedString,
    pub description: Option<SharedString>,
    pub wrap_control: bool,
    pub highlighted: bool,
}

/// Standard `64px` flat setting card (`8px` radius, `1px` `sheet-edge`, `18px`
/// monochrome icon, `400/600` weights, no shadow, no nested cards).
pub fn setting_card(
    props: SettingCardProps,
    trailing: impl IntoElement,
    cx: &App,
) -> gpui_kit::AnyElement {
    let colors = cx.theme();
    let layers = theme::layers(cx);
    let border = if props.highlighted {
        colors.primary
    } else {
        layers.sheet_edge.color()
    };
    let bg = if props.highlighted {
        layers.card_hover.color()
    } else {
        layers.card_bg.color()
    };

    let copy = div()
        .flex_1()
        .min_w(px(CARD_LABEL_WRAP_MIN_WIDTH))
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .text_size(theme::text_size(theme::BODY_SIZE))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors.foreground)
                .child(props.title),
        )
        .when_some(props.description, |el, desc| {
            el.child(
                div()
                    .text_size(theme::text_size(theme::META_SIZE))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(colors.muted_foreground)
                    .child(desc),
            )
        });

    let leading = div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(16.))
        .child(
            Icon::new(props.icon)
                .size(px(CARD_ICON_SIZE))
                .text_color(colors.secondary_foreground),
        )
        .child(copy);

    let body = if props.wrap_control {
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(leading)
            .child(div().pl(px(34.)).child(trailing))
    } else {
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(leading)
            .child(div().flex_shrink_0().child(trailing))
    };

    div()
        .id(props.id)
        .test_support()
        .w_full()
        .min_h(px(CARD_MIN_HEIGHT))
        .px(px(16.))
        .py(px(12.))
        .rounded(px(CARD_RADIUS))
        .border_1()
        .border_color(border)
        .bg(bg)
        .shadow_none()
        .flex()
        .items_center()
        .child(body)
        .into_any_element()
}

/// Wrap an interactive control placed inside an expander card header so pointer
/// clicks on that control do not bubble up and toggle the expander.
pub fn stop_header_propagation(child: impl IntoElement) -> Div {
    div()
        .flex_shrink_0()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_key_down(|event: &KeyDownEvent, _, cx| {
            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
            }
        })
        .child(child)
}

/// Properties for [`expander_card`].
pub struct ExpanderCardProps {
    pub id: &'static str,
    pub header_id: &'static str,
    pub icon: IconName,
    pub title: SharedString,
    pub description: Option<SharedString>,
    pub expanded: bool,
    pub wrap_header_control: bool,
    pub highlighted: bool,
}

/// Whole-row clickable `64px` expander card with optional header trailing
/// control (propagation-isolated) and `1px`-divided `56px`-indented sub-rows.
pub fn expander_card(
    props: ExpanderCardProps,
    header_control: Option<gpui_kit::AnyElement>,
    sub_rows: Vec<gpui_kit::AnyElement>,
    on_toggle: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> gpui_kit::AnyElement {
    let colors = cx.theme();
    let layers = theme::layers(cx);
    let border = if props.highlighted {
        colors.primary
    } else {
        layers.sheet_edge.color()
    };
    let bg = if props.highlighted {
        layers.card_hover.color()
    } else {
        layers.card_bg.color()
    };
    let hover_bg = layers.card_hover.color();

    let copy = div()
        .flex_1()
        .min_w(px(CARD_LABEL_WRAP_MIN_WIDTH))
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .text_size(theme::text_size(theme::BODY_SIZE))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors.foreground)
                .child(props.title.clone()),
        )
        .when_some(props.description, |el, desc| {
            el.child(
                div()
                    .text_size(theme::text_size(theme::META_SIZE))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(colors.muted_foreground)
                    .child(desc),
            )
        });

    let leading = div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(16.))
        .child(
            Icon::new(props.icon)
                .size(px(CARD_ICON_SIZE))
                .text_color(colors.secondary_foreground),
        )
        .child(copy);

    let chevron = Icon::new(if props.expanded {
        IconName::ChevronUp
    } else {
        IconName::ChevronDown
    })
    .size(px(16.))
    .text_color(colors.muted_foreground);

    let header_body = if props.wrap_header_control {
        let mut col = div().w_full().flex().flex_col().gap(px(10.)).child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .child(leading)
                .child(chevron),
        );
        if let Some(ctrl) = header_control {
            col = col.child(div().pl(px(34.)).child(stop_header_propagation(ctrl)));
        }
        col
    } else {
        let mut right = div().flex_shrink_0().flex().items_center().gap(px(12.));
        if let Some(ctrl) = header_control {
            right = right.child(stop_header_propagation(ctrl));
        }
        right = right.child(chevron);
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(leading)
            .child(right)
    };

    let header = Control::new(props.header_id)
        .accessibility_label(props.title)
        .aria_expanded(props.expanded)
        .w_full()
        .min_h(px(CARD_MIN_HEIGHT))
        .px(px(16.))
        .py(px(12.))
        .rounded(px(CARD_RADIUS))
        .border_2()
        .border_color(gpui_kit::transparent_black())
        .shadow_none()
        .hover(move |s| s.bg(hover_bg))
        .focus_visible(|s| s.border_color(colors.ring))
        .flex()
        .items_center()
        .on_click(move |_, window, cx| on_toggle(window, cx))
        .child(header_body);

    let mut card = div()
        .id(props.id)
        .test_support()
        .w_full()
        .rounded(px(CARD_RADIUS))
        .border_1()
        .border_color(border)
        .bg(bg)
        .shadow_none()
        .flex()
        .flex_col()
        .child(header);

    if props.expanded {
        for sub_row in sub_rows {
            card = card.child(sub_row);
        }
    }
    card.into_any_element()
}

/// Indented `48px` sub-row rendered inside an expanded [`expander_card`],
/// separated by a `1px` `divider` line with `56px` left indent.
pub fn expander_sub_row(
    id: &'static str,
    title: impl Into<SharedString>,
    description: Option<SharedString>,
    wrap_control: bool,
    highlighted: bool,
    trailing: impl IntoElement,
    cx: &App,
) -> gpui_kit::AnyElement {
    let colors = cx.theme();
    let layers = theme::layers(cx);
    let copy = div()
        .flex_1()
        .min_w(px(CARD_LABEL_WRAP_MIN_WIDTH))
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .text_size(theme::text_size(theme::BODY_SIZE))
                .font_weight(FontWeight::NORMAL)
                .text_color(colors.foreground)
                .child(title.into()),
        )
        .when_some(description, |el, desc| {
            el.child(
                div()
                    .text_size(theme::text_size(theme::META_SIZE))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(colors.muted_foreground)
                    .child(desc),
            )
        });

    let body = if wrap_control {
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(copy)
            .child(trailing)
    } else {
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(copy)
            .child(div().flex_shrink_0().child(trailing))
    };

    div()
        .id(id)
        .test_support()
        .w_full()
        .min_h(px(SUB_ROW_MIN_HEIGHT))
        .pl(px(SUB_ROW_INDENT))
        .pr(px(16.))
        .py(px(10.))
        .border_t_1()
        .border_color(if highlighted {
            colors.primary
        } else {
            layers.divider.color()
        })
        .when(highlighted, |el| el.bg(layers.nav_selection.color()))
        .flex()
        .items_center()
        .child(body)
        .into_any_element()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{AppContext, Render, TestAppContext, WindowOptions};

    struct PrimitivesHarness {
        dropdown: DropdownState,
        selected: usize,
        switch_on: bool,
        expanded: bool,
        header_clicks: usize,
        wrap: bool,
    }

    impl PrimitivesHarness {
        fn new(cx: &mut Context<Self>) -> Self {
            Self {
                dropdown: DropdownState::new(cx),
                selected: 0,
                switch_on: false,
                expanded: false,
                header_clicks: 0,
                wrap: false,
            }
        }
    }

    impl Render for PrimitivesHarness {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let dd = flat_dropdown(
                self,
                "probe-dd",
                "Backdrop",
                DROPDOWN_DEFAULT_WIDTH,
                vec![
                    DropdownOption::new("opt-mica", "Mica"),
                    DropdownOption::new("opt-alt", "Mica Alt"),
                    DropdownOption::new("opt-solid", "Solid"),
                ],
                self.selected,
                false,
                DropdownHandlers {
                    state: |this| &this.dropdown,
                    state_mut: |this| &mut this.dropdown,
                    on_select: Box::new(|this, idx, _, _| {
                        this.selected = idx;
                    }),
                    on_before_open: None,
                },
                cx,
            );

            let sw_entity = cx.entity();
            let sw = flat_switch(
                "probe-switch",
                "ClearType solid",
                self.switch_on,
                false,
                move |_, cx| {
                    sw_entity.update(cx, |this, cx| {
                        this.switch_on = !this.switch_on;
                        cx.notify();
                    });
                },
                cx,
            );
            let sw_disabled = flat_switch(
                "probe-switch-disabled",
                "Disabled switch",
                false,
                true,
                |_, _| {},
                cx,
            );

            let card = setting_card(
                SettingCardProps {
                    id: "probe-card",
                    icon: IconName::Settings,
                    title: "Theme".into(),
                    description: Some("Switch appearance".into()),
                    wrap_control: self.wrap,
                    highlighted: false,
                },
                dd,
                cx,
            );

            let exp_entity = cx.entity();
            let header_btn_entity = cx.entity();
            let header_btn = Control::new("probe-header-btn")
                .accessibility_label("Quick action")
                .px(px(8.))
                .h(px(28.))
                .child("Quick")
                .on_click(move |_, _, cx| {
                    header_btn_entity.update(cx, |this, cx| {
                        this.header_clicks += 1;
                        cx.notify();
                    });
                });

            let sub = expander_sub_row(
                "probe-sub-row",
                "ClearType solid",
                Some("Sub-row description".into()),
                false,
                false,
                sw,
                cx,
            )
            .into_any_element();

            let exp = expander_card(
                ExpanderCardProps {
                    id: "probe-expander",
                    header_id: "probe-expander-header",
                    icon: IconName::Layers,
                    title: "Window backdrop".into(),
                    description: Some("Choose native material".into()),
                    expanded: self.expanded,
                    wrap_header_control: false,
                    highlighted: false,
                },
                Some(header_btn.into_any_element()),
                vec![sub],
                move |_, cx| {
                    exp_entity.update(cx, |this, cx| {
                        this.expanded = !this.expanded;
                        cx.notify();
                    });
                },
                cx,
            );

            div()
                .size_full()
                .p(px(16.))
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(card)
                .child(exp)
                .child(sw_disabled)
        }
    }

    #[test]
    fn card_wraps_control_whenever_remaining_label_width_is_below_120px() {
        // 78px overhead + 200px control = 278px; threshold is 278 + 120 = 398px.
        assert!(should_wrap_card_control(397., 200.));
        assert!(!should_wrap_card_control(398., 200.));
        assert!(should_wrap_card_control(240., 60.));
        assert!(!should_wrap_card_control(600., 200.));
    }

    #[gpui_kit::test]
    fn dropdown_keyboard_nav_focus_return_switch_and_expander_isolation_work(
        cx: &mut TestAppContext,
    ) {
        let (handle, view) = cx.update(|cx| {
            crate::init_ui(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(PrimitivesHarness::new)
            })
            .unwrap()
        });

        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            // 1. Setting card & expander start collapsed with >= 64px height and zero shadows.
            let card_h = f32::from(window.find("probe-card").bounds().size.height);
            assert!(card_h >= CARD_MIN_HEIGHT, "card height {card_h} < 64");
            assert!(window.try_find("probe-sub-row").is_none());

            // 2. Clicking header child stops propagation and does NOT expand the card.
            window.click("probe-header-btn", cx);
            window.render_frame(cx);
            assert_eq!(view.read(cx).header_clicks, 1);
            assert!(!view.read(cx).expanded);
            assert!(window.try_find("probe-sub-row").is_none());

            // 3. Clicking expander header expands sub-row with 56px indent and >= 48px height.
            window.click("probe-expander-header", cx);
            window.render_frame(cx);
            assert!(view.read(cx).expanded);
            let sub_bounds = window.find("probe-sub-row").bounds();
            assert!(f32::from(sub_bounds.size.height) >= SUB_ROW_MIN_HEIGHT);

            // 4. Flat switch toggles via click and Space; disabled switch stays off.
            assert_eq!(window.find("probe-switch").checked(), Some(false));
            window.click("probe-switch", cx);
            window.render_frame(cx);
            assert_eq!(window.find("probe-switch").checked(), Some(true));
            window.press("space", cx);
            window.render_frame(cx);
            assert_eq!(window.find("probe-switch").checked(), Some(false));
            assert_eq!(window.find("probe-switch-disabled").disabled(), Some(true));
            window.click("probe-switch-disabled", cx);
            window.render_frame(cx);
            assert_eq!(window.find("probe-switch-disabled").checked(), Some(false));

            // 5. Flat dropdown opens, navigates with Down/End/Enter, selects and returns focus.
            window.click("probe-dd", cx);
            window.render_frame(cx);
            assert!(window.try_find("probe-dd-menu").is_some());
            assert_eq!(window.find("probe-dd").expanded(), Some(true));
            window.press("end", cx);
            window.press("enter", cx);
            window.render_frame(cx);
            assert_eq!(view.read(cx).selected, 2);
            assert!(window.try_find("probe-dd-menu").is_none());
            assert_eq!(window.find("probe-dd").focused(), Some(true));

            // 6. Escape closes dropdown and restores trigger focus without changing selection.
            window.press("down", cx);
            window.render_frame(cx);
            assert!(window.try_find("probe-dd-menu").is_some());
            window.press("escape", cx);
            window.render_frame(cx);
            assert!(window.try_find("probe-dd-menu").is_none());
            assert_eq!(view.read(cx).selected, 2);
            assert_eq!(window.find("probe-dd").focused(), Some(true));

            // 7. Wrapping mode stacks control below card title cleanly.
            view.update(cx, |this, cx| {
                this.wrap = true;
                cx.notify();
            });
            window.render_frame(cx);
            let wrapped_h = f32::from(window.find("probe-card").bounds().size.height);
            assert!(
                wrapped_h > card_h,
                "wrapped card height {wrapped_h} should grow over {card_h}"
            );

            window.remove_window();
        })
        .unwrap();
    }
}
