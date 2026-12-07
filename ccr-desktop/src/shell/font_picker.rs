//! Interface and monospace font pickers on a self-drawn, shadow-free flyout menu
//! (DESIGN.md Elevation & Depth, ticket #330).
//!
//! 取代 Kit `Select`：它的弹层经 `popover_style` 写死阴影。触发控件保留 ComboBox
//! 角色、名称与当前值；弹层为菜单角色，焦点留在菜单容器上，高亮项以 active descendant
//! 报给读屏。直接键入即筛选；筛选词为空时 Space 选择高亮项，否则作为空格输入。
use super::{
    Shell,
    flyout::{self, MenuKey},
};
use crate::{locales::text, theme};
use gpui_kit::{
    App, Context, Div, FocusHandle, InteractiveElement, Interactivity, IntoElement, KeyDownEvent,
    MouseDownEvent, ParentElement, ScrollStrategy, SharedString, StatefulInteractiveElement,
    Styled, Subscription, UniformListScrollHandle, Window,
    accesskit::Toggled,
    anchored,
    base::TestSupportExt,
    component::{
        ActiveTheme, Disableable,
        button::{Button, ButtonRounded},
    },
    deferred, div,
    prelude::FluentBuilder,
    px, uniform_list,
};

/// Width of the trigger and its menu.
const PICKER_WIDTH: f32 = 240.;
/// Height of one menu row.
const OPTION_HEIGHT: f32 = 32.;
/// Rows the menu shows before it scrolls.
const VISIBLE_OPTIONS: usize = 8;

#[derive(Clone)]
pub(super) struct FontChoice(Option<String>, SharedString);

impl FontChoice {
    fn title(&self) -> SharedString {
        self.0
            .clone()
            .map(SharedString::from)
            .unwrap_or_else(|| self.1.clone())
    }
}

/// "System default" followed by the installed families.
pub(super) fn font_choices(cx: &App) -> Vec<FontChoice> {
    std::iter::once(FontChoice(
        None,
        text(cx, "System default", "系统默认").into(),
    ))
    .chain(
        cx.global::<theme::FontCatalog>()
            .0
            .iter()
            .cloned()
            .map(|name| FontChoice(Some(name), SharedString::default())),
    )
    .collect()
}

/// Indices of the choices whose title contains `query`, ignoring case.
fn matching(items: &[FontChoice], query: &str) -> Vec<usize> {
    let needle = query.to_lowercase();
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| needle.is_empty() || item.title().to_lowercase().contains(&needle))
        .map(|(index, _)| index)
        .collect()
}

pub(super) struct FontPicker {
    open: bool,
    press_was_open: bool,
    query: String,
    highlight: Option<usize>,
    trigger: FocusHandle,
    menu: FocusHandle,
    scroll: UniformListScrollHandle,
}

impl FontPicker {
    fn new(cx: &mut App) -> Self {
        Self {
            open: false,
            press_was_open: false,
            query: String::new(),
            highlight: None,
            trigger: cx.focus_handle(),
            menu: cx.focus_handle().tab_stop(false),
            scroll: UniformListScrollHandle::new(),
        }
    }
}

/// Both pickers plus the shared choice list.
pub(super) struct FontPickers {
    pickers: [FontPicker; 2],
    items: Vec<FontChoice>,
    _focus_out: Vec<Subscription>,
}

impl FontPickers {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let pickers = [FontPicker::new(cx), FontPicker::new(cx)];
        // 焦点离开菜单（Tab 或别处取得焦点）时关闭，不抢回焦点。
        let focus_out = pickers
            .iter()
            .enumerate()
            .map(|(index, picker)| {
                cx.on_focus_out(&picker.menu, window, move |this, _, window, cx| {
                    this.close_font_picker(index, false, window, cx)
                })
            })
            .collect();
        Self {
            pickers,
            items: font_choices(cx),
            _focus_out: focus_out,
        }
    }

    /// Rebuild the localized "System default" entry.
    pub(super) fn relocalize(&mut self, cx: &App) {
        self.items = font_choices(cx);
    }

    /// Row of the current family, or "System default" when it is not installed.
    fn current(&self, family: Option<&String>) -> usize {
        family
            .and_then(|name| {
                self.items
                    .iter()
                    .position(|item| item.0.as_ref() == Some(name))
            })
            .unwrap_or(0)
    }
}

// 把按钮节点暴露为 StatefulInteractiveElement，只为写入无障碍值；不会单独渲染。
struct Valued(Button);
impl InteractiveElement for Valued {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.0.interactivity()
    }
}
impl StatefulInteractiveElement for Valued {}

impl Shell {
    fn font_family(&self, index: usize) -> Option<&String> {
        if index == 0 {
            self.typography.ui_font.as_ref()
        } else {
            self.typography.mono_font.as_ref()
        }
    }

    /// The trigger and, while open, its flyout menu.
    pub(super) fn font_picker(
        &self,
        index: usize,
        id: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let fonts = &self.settings_nav.fonts;
        let picker = &fonts.pickers[index];
        let current = fonts.current(self.font_family(index));
        let value = fonts
            .items
            .get(current)
            .map(FontChoice::title)
            .unwrap_or_default();
        let disabled = !self.preferences_loaded || self.preferences_closing;
        let trigger = Button::new(id)
            .role(gpui_kit::Role::ComboBox)
            .label(value.clone())
            .accessibility_label(label)
            .outline()
            .dropdown_caret(true)
            .rounded(ButtonRounded::Size(px(theme::INPUT_RADIUS)))
            .border_color(cx.theme().input)
            .w_full()
            .track_focus(&picker.trigger)
            .aria_expanded(picker.open)
            .disabled(disabled)
            .tab_stop(!disabled)
            .capture_any_mouse_down(cx.listener(move |this, _: &MouseDownEvent, _, _| {
                let picker = &mut this.settings_nav.fonts.pickers[index];
                picker.press_was_open = picker.open;
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "down" && !this.settings_nav.fonts.pickers[index].open {
                    this.open_font_picker(index, window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_click(
                cx.listener(move |this, _, window, cx| this.toggle_font_picker(index, window, cx)),
            );
        let trigger = Valued(trigger).aria_value(value).0;
        div()
            .w(px(PICKER_WIDTH))
            .flex()
            .flex_col()
            .child(trigger)
            .when(picker.open, |this| {
                // `anchored` 是绝对定位、无偏移的子元素，锚点取它在父容器里的起点；
                // 放进触发控件之后的零高度槽，锚点才是触发控件底边而不是容器顶边。
                this.child(
                    div().w_full().h_0().child(
                        deferred(
                            anchored()
                                .snap_to_window_with_margin(px(8.))
                                .child(self.font_menu(index, id, label, current, cx)),
                        )
                        .with_priority(1),
                    ),
                )
            })
    }

    fn font_menu(
        &self,
        index: usize,
        id: &'static str,
        label: &'static str,
        current: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let fonts = &self.settings_nav.fonts;
        let picker = &fonts.pickers[index];
        let matches = matching(&fonts.items, &picker.query);
        let rows = matches.len();
        let highlight = picker.highlight;
        let filter = if picker.query.is_empty() {
            div().text_color(cx.theme().muted_foreground).child(text(
                cx,
                "Type to search installed fonts",
                "键入以搜索本机字体",
            ))
        } else {
            div()
                .text_color(cx.theme().foreground)
                .child(picker.query.clone())
        };
        let list = if rows == 0 {
            div()
                .h(px(OPTION_HEIGHT))
                .px(px(8.))
                .flex()
                .items_center()
                .text_color(cx.theme().muted_foreground)
                .child(text(cx, "No matching fonts", "没有匹配的字体"))
                .into_any_element()
        } else {
            uniform_list(
                SharedString::from(format!("{id}-options")),
                rows,
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|row| matches.get(row).map(|item| (row, *item)))
                        .map(|(row, item)| {
                            this.font_option(
                                index,
                                id,
                                item,
                                highlight == Some(row),
                                item == current,
                                cx,
                            )
                        })
                        .collect()
                }),
            )
            .track_scroll(&picker.scroll)
            .h(px(OPTION_HEIGHT * rows.min(VISIBLE_OPTIONS) as f32))
            .w_full()
            .into_any_element()
        };
        flyout::surface(div(), cx)
            .id(SharedString::from(format!("{id}-menu")))
            .test_support()
            .role(gpui_kit::Role::Menu)
            .aria_label(label)
            .track_focus(&picker.menu)
            .occlude()
            .on_mouse_down_out(cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                this.close_font_picker(index, false, window, cx)
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                this.font_picker_key(index, event, window, cx)
            }))
            .mt(px(4.))
            .w(px(PICKER_WIDTH))
            .p(px(4.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .text_size(theme::text_size(theme::BODY_SIZE))
            .child(
                filter
                    .px(px(8.))
                    .py(px(4.))
                    .text_size(theme::text_size(theme::META_SIZE))
                    .whitespace_nowrap()
                    .text_ellipsis(),
            )
            .child(list)
    }

    fn font_option(
        &self,
        index: usize,
        id: &'static str,
        item: usize,
        highlighted: bool,
        current: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let title = self
            .settings_nav
            .fonts
            .items
            .get(item)
            .map(FontChoice::title)
            .unwrap_or_default();
        let layers = theme::layers(cx);
        div()
            .id(SharedString::from(format!("{id}-option-{item}")))
            .test_support()
            .role(gpui_kit::Role::MenuItem)
            .aria_label(title.clone())
            // MenuItem 上的 aria_selected 不生成 UIA SelectionItem（accesskit_windows 只给
            // 单选 / 列表类角色），当前项改以 toggled 暴露为 Toggle 模式，角色仍是菜单项。
            .aria_toggled(if current {
                Toggled::True
            } else {
                Toggled::False
            })
            .when(highlighted, |this| {
                this.bg(layers.press.color()).aria_active_descendant()
            })
            .hover(|style| style.bg(layers.hover.color()))
            .h(px(OPTION_HEIGHT))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(theme::CONTROL_GAP))
            .rounded(px(theme::SELECTION_RADIUS))
            .text_color(cx.theme().foreground)
            .when(current, |this| {
                this.font_weight(gpui_kit::FontWeight::SEMIBOLD)
            })
            .on_click(
                cx.listener(move |this, _, window, cx| this.choose_font(index, item, window, cx)),
            )
            .child(
                div()
                    .min_w_0()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(title),
            )
    }

    fn toggle_font_picker(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let picker = &self.settings_nav.fonts.pickers[index];
        // 指针点击时，按下前菜单已被“点外部关闭”收起，按按下时的状态判断。
        let was_open = if window.last_input_was_keyboard() {
            picker.open
        } else {
            picker.press_was_open
        };
        if was_open {
            self.close_font_picker(index, true, window, cx);
        } else {
            self.open_font_picker(index, window, cx);
        }
    }

    fn open_font_picker(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.preferences_loaded || self.preferences_closing {
            return;
        }
        self.close_font_picker(1 - index, false, window, cx);
        let current = self.settings_nav.fonts.current(self.font_family(index));
        let picker = &mut self.settings_nav.fonts.pickers[index];
        picker.open = true;
        picker.query.clear();
        picker.highlight = Some(current);
        picker
            .scroll
            .scroll_to_item(current, ScrollStrategy::Nearest);
        window.focus(&picker.menu, cx);
        cx.notify();
    }

    /// Close the menu; `restore` returns focus to its trigger.
    pub(super) fn close_font_picker(
        &mut self,
        index: usize,
        restore: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = self.settings_nav.fonts.pickers.get_mut(index) else {
            return;
        };
        if !picker.open {
            return;
        }
        picker.open = false;
        picker.query.clear();
        picker.highlight = None;
        if restore {
            window.focus(&picker.trigger, cx);
        }
        cx.notify();
    }

    fn choose_font(
        &mut self,
        index: usize,
        item: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(font) = self
            .settings_nav
            .fonts
            .items
            .get(item)
            .map(|item| item.0.clone())
        else {
            return;
        };
        self.close_font_picker(index, true, window, cx);
        let mut value = self.preference_snapshot(cx);
        if index == 0 {
            value.typography.ui_font = font;
        } else {
            value.typography.mono_font = font;
        }
        self.save_preferences(value, window, cx);
    }

    fn font_picker_key(
        &mut self,
        index: usize,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let fonts = &self.settings_nav.fonts;
        let picker = &fonts.pickers[index];
        let matches = matching(&fonts.items, &picker.query);
        let key = event.keystroke.key.as_str();
        match flyout::menu_key(
            key,
            picker.highlight,
            matches.len(),
            picker.query.is_empty(),
        ) {
            MenuKey::Move(row) => {
                let picker = &mut self.settings_nav.fonts.pickers[index];
                picker.highlight = Some(row);
                picker.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            }
            MenuKey::Activate(row) => {
                if let Some(item) = matches.get(row) {
                    self.choose_font(index, *item, window, cx);
                }
            }
            MenuKey::Close => self.close_font_picker(index, true, window, cx),
            MenuKey::Ignore => {
                let modifiers = &event.keystroke.modifiers;
                if modifiers.control || modifiers.alt || modifiers.platform || modifiers.function {
                    return;
                }
                let mut query = picker.query.clone();
                if key == "backspace" {
                    if query.pop().is_none() {
                        return;
                    }
                } else if let Some(typed) = event
                    .keystroke
                    .key_char
                    .as_deref()
                    .filter(|typed| !typed.is_empty() && !typed.chars().any(char::is_control))
                {
                    query.push_str(typed);
                } else {
                    return;
                }
                let found = !matching(&fonts.items, &query).is_empty();
                let picker = &mut self.settings_nav.fonts.pickers[index];
                picker.query = query;
                picker.highlight = found.then_some(0);
                picker.scroll.scroll_to_item(0, ScrollStrategy::Top);
            }
        }
        cx.stop_propagation();
        cx.notify();
    }
}
