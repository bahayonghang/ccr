//! Two-pane Global Settings shell, narrow icon-strip collapse and live search (#354).

pub mod appearance;
pub mod controls;
pub mod diagnostics;
pub mod environment;
pub mod search;
pub mod workbench;

use super::{
    Destination, Lens, Shell, badge, flat_tooltip, font_picker::FontPickers, nav_indicator,
    semantics,
};
use crate::{
    locales::{Language, text},
    material,
    runtime::preferences::SettingsTab as Section,
    theme::{self, Preference},
};
use gpui_kit::{
    App, AppContext, Context, Div, Entity, FocusHandle, Focusable, FontWeight, Hsla,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Task, Window,
    accesskit::Toggled,
    assets::IconName,
    base::{Button as Control, TestSupportExt},
    canvas,
    component::{
        ActiveTheme, Icon,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
    },
    div,
    prelude::FluentBuilder,
    px,
};
use std::{cell::Cell, collections::HashSet, rc::Rc, time::Duration};

/// Duration of the single-shot highlight after jumping from a search result.
const SEARCH_HIGHLIGHT_DURATION: Duration = Duration::from_millis(1800);

/// Height of one Settings navigation row (`36px`).
const SETTINGS_NAV_ROW_HEIGHT: f32 = 36.;

impl Section {
    pub(super) const ALL: [Self; 4] = [
        Self::Appearance,
        Self::Workbench,
        Self::Environment,
        Self::Diagnostics,
    ];

    pub(super) fn label(self, cx: &App) -> &'static str {
        search::tab_breadcrumb(self, cx)
    }

    pub(super) fn icon(self) -> IconName {
        match self {
            Self::Appearance => IconName::Sun,
            Self::Workbench => IconName::Settings2,
            Self::Environment => IconName::Server,
            Self::Diagnostics => IconName::Info,
        }
    }

    pub(super) fn nav_id(self) -> &'static str {
        match self {
            Self::Appearance => "settings-nav-appearance",
            Self::Workbench => "settings-nav-workbench",
            Self::Environment => "settings-nav-environment",
            Self::Diagnostics => "settings-nav-diagnostics",
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Appearance => 0,
            Self::Workbench => 1,
            Self::Environment => 2,
            Self::Diagnostics => 3,
        }
    }
}

pub(super) struct Navigation {
    pub(super) active: Section,
    pub(super) focus: FocusHandle,
    tab_focus: [FocusHandle; 4],
    pub(super) scroll: ScrollHandle,
    pub(super) fonts: FontPickers,
    appearance: appearance::AppearanceState,
    workbench: workbench::WorkbenchState,
    pub(super) search: Entity<InputState>,
    _search_sub: Subscription,
    search_selected: usize,
    narrow_search_expanded: bool,
    measured_split_width: Rc<Cell<Option<f32>>>,
    expanded_cards: HashSet<&'static str>,
    highlighted_target: Option<&'static str>,
    scroll_pending: Rc<Cell<bool>>,
    highlight_generation: u64,
    highlight_task: Option<Task<()>>,
    status_announcement: Option<SharedString>,
    language: Language,
}

impl Navigation {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(text(cx, "Search settings", "搜索设置"))
        });
        let search_sub = cx.subscribe(&search, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.settings_nav.search_selected = 0;
                cx.notify();
            }
        });
        let tab_focus = [
            cx.focus_handle(),
            cx.focus_handle(),
            cx.focus_handle(),
            cx.focus_handle(),
        ];
        Self {
            active: Section::Appearance,
            focus: cx.focus_handle().tab_stop(false),
            tab_focus,
            scroll: ScrollHandle::new(),
            fonts: FontPickers::new(window, cx),
            appearance: appearance::AppearanceState::new(cx),
            workbench: workbench::WorkbenchState::new(cx),
            search,
            _search_sub: search_sub,
            search_selected: 0,
            narrow_search_expanded: false,
            measured_split_width: Rc::new(Cell::new(None)),
            expanded_cards: HashSet::new(),
            highlighted_target: None,
            scroll_pending: Rc::new(Cell::new(false)),
            highlight_generation: 0,
            highlight_task: None,
            status_announcement: None,
            language: *cx.global::<Language>(),
        }
    }

    /// Relocalize the search placeholder after a language change.
    pub(super) fn sync_language(&mut self, window: &mut Window, cx: &mut App) {
        if self.language != *cx.global::<Language>() {
            self.language = *cx.global::<Language>();
            self.search.update(cx, |input, cx| {
                input.set_placeholder(text(cx, "Search settings", "搜索设置"), window, cx);
            });
        }
    }

    pub(super) fn search_query(&self, cx: &App) -> SharedString {
        self.search.read(cx).value()
    }
    pub(super) fn is_expanded(&self, key: &str) -> bool {
        self.expanded_cards.contains(key)
    }

    pub(super) fn toggle_expander(&mut self, key: &'static str) {
        if !self.expanded_cards.remove(key) {
            self.expanded_cards.insert(key);
        }
    }

    pub(super) fn expand(&mut self, key: &'static str) {
        self.expanded_cards.insert(key);
    }

    pub(super) fn is_highlighted(&self, target_id: &str) -> bool {
        self.highlighted_target == Some(target_id)
    }

    /// One-shot scroll reveal marker mounted ONLY on the currently highlighted
    /// search jump target until it enters `settings-body`'s viewport.
    pub(super) fn scroll_reveal_marker(&self, target_id: &str) -> Option<gpui_kit::AnyElement> {
        if self.highlighted_target != Some(target_id) || !self.scroll_pending.get() {
            return None;
        }
        let scroll = self.scroll.clone();
        let pending = self.scroll_pending.clone();
        Some(
            canvas(
                move |bounds, _, _| {
                    if !pending.get() {
                        return;
                    }
                    let viewport = scroll.bounds();
                    if f32::from(viewport.size.height) <= 0. {
                        return;
                    }
                    pending.set(false);
                    let current = scroll.offset();
                    let top_margin = px(24.);
                    if bounds.bottom() > viewport.bottom() || bounds.top() < viewport.top() {
                        let target_y = current.y - (bounds.top() - viewport.top()) + top_margin;
                        scroll.set_offset(gpui_kit::point(current.x, target_y.min(px(0.))));
                    }
                },
                |_, (), _, _| {},
            )
            .w_0()
            .h_0()
            .into_any_element(),
        )
    }

    pub(super) fn close_all_dropdowns(&mut self, window: &mut Window, cx: &mut App) {
        self.appearance.close_all(window, cx);
        self.workbench.close_all(window, cx);
    }

    /// Resolve effective split-pane width using the non-scrolling probe when
    /// measured, falling back to viewport arithmetic on the very first frame.
    fn effective_split_width(&self, window: &Window) -> f32 {
        let viewport_w = f32::from(window.viewport_size().width);
        let fallback = (viewport_w
            - theme::sidebar_width(window.viewport_size().width)
            - theme::SHEET_EDGE
            - 2. * theme::content_padding(window.viewport_size().width))
        .max(0.);
        self.measured_split_width.get().unwrap_or(fallback)
    }
}

impl Shell {
    /// Clean up open Settings overlays and transient search-jump highlights when leaving Settings.
    pub(super) fn leave_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_nav.close_all_dropdowns(window, cx);
        self.close_font_picker(super::font_picker::FontSlot::Ui, false, window, cx);
        self.close_font_picker(super::font_picker::FontSlot::Mono, false, window, cx);
        self.settings_nav.highlight_task = None;
        self.settings_nav.highlighted_target = None;
        self.settings_nav.status_announcement = None;
        self.settings_nav.scroll_pending.set(false);
    }

    pub(super) fn refresh_workbench_login(&mut self, cx: &mut Context<Self>) {
        if self.destination == Destination::Settings
            && self.settings_nav.active == Section::Workbench
        {
            self.update_startup(None, cx);
        }
    }

    pub(super) fn locate(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_nav.close_all_dropdowns(window, cx);
        self.close_font_picker(super::font_picker::FontSlot::Ui, false, window, cx);
        self.close_font_picker(super::font_picker::FontSlot::Mono, false, window, cx);
        self.settings_nav.highlight_task = None;
        self.settings_nav.highlighted_target = None;
        self.settings_nav.status_announcement = None;
        self.settings_nav.scroll_pending.set(false);
        if self.settings_nav.active == section {
            self.refresh_workbench_login(cx);
            window.focus(&self.settings_nav.focus, cx);
            return;
        }
        if self.settings_nav.active == Section::Environment
            && self.remote.read(cx).has_environment_draft(cx)
        {
            self.navigation_generation += 1;
            self.navigation_decision = Some(super::navigation_guard::Decision {
                settings_tab: Some(section),
                search_jump: None,
                destination: Destination::Settings,
                lens: Lens::Primary,
                generation: self.navigation_generation,
                enter: true,
                return_focus: window.focused(cx),
            });
            self.notify_chrome(cx);
            cx.notify();
            return;
        }
        if self.settings_nav.active == Section::Environment {
            self.remote.update(cx, |view, cx| {
                view.discard_for_environment_switch(window, cx)
            });
        }
        let mut value = self.preference_snapshot(cx);
        value.settings_tab = section;
        self.settings_nav.active = section;
        self.refresh_workbench_login(cx);
        self.settings_nav
            .scroll
            .set_offset(gpui_kit::point(px(0.), px(0.)));
        self.save_preferences(value, window, cx);
        window.focus(&self.settings_nav.focus, cx);
        cx.notify();
    }

    pub(super) fn open_environment_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.go(Destination::Settings, Lens::Primary, window, cx);
        if let Some(decision) = &mut self.navigation_decision {
            decision.settings_tab = Some(Section::Environment);
            return;
        }
        let shell = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let _ = shell.update(cx, |this, cx| {
                if this.destination == Destination::Settings {
                    this.locate(Section::Environment, window, cx);
                }
            });
        });
    }

    /// Global Settings shortcuts (`/` and `Ctrl+F` focus search; `Esc` clears search).
    pub(super) fn handle_settings_shortcut(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        let search_focused = self
            .settings_nav
            .search
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);

        if key == "escape"
            && (!self.settings_nav.search_query(cx).is_empty()
                || self.settings_nav.narrow_search_expanded)
        {
            self.clear_settings_search(window, cx);
            return true;
        }
        if ((mods.control || mods.platform) && key == "f")
            || (!mods.control
                && !mods.alt
                && !mods.platform
                && key == "/"
                && !search_focused
                && !self.settings_nav.fonts.any_open()
                && !self.remote.read(cx).has_environment_draft(cx))
        {
            self.focus_settings_search(window, cx);
            return true;
        }
        false
    }

    pub(super) fn focus_settings_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_nav.narrow_search_expanded = true;
        let search = self.settings_nav.search.clone();
        search.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    pub(super) fn clear_settings_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_nav.search_selected = 0;
        self.settings_nav.narrow_search_expanded = false;
        let search = self.settings_nav.search.clone();
        search.update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    /// Jump from a Settings search result, enforcing the SSH unsaved-draft guard.
    pub(super) fn jump_to_setting(
        &mut self,
        jump: search::SearchJump,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_nav.active == Section::Environment
            && jump.tab != Section::Environment
            && self.remote.read(cx).has_environment_draft(cx)
        {
            self.navigation_generation += 1;
            self.navigation_decision = Some(super::navigation_guard::Decision {
                settings_tab: Some(jump.tab),
                search_jump: Some(jump),
                destination: Destination::Settings,
                lens: Lens::Primary,
                generation: self.navigation_generation,
                enter: true,
                return_focus: window.focused(cx),
            });
            self.notify_chrome(cx);
            cx.notify();
            return;
        }
        self.complete_search_jump(jump, window, cx);
    }

    /// Execute a confirmed search jump: clear query, switch tab, expand parent
    /// card, scroll, announce politely, and start the single-shot 1.8s highlight.
    pub(super) fn complete_search_jump(
        &mut self,
        jump: search::SearchJump,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_settings_search(window, cx);
        if self.settings_nav.active != jump.tab {
            if self.settings_nav.active == Section::Environment {
                self.remote.update(cx, |view, cx| {
                    view.discard_for_environment_switch(window, cx)
                });
            }
            let mut value = self.preference_snapshot(cx);
            value.settings_tab = jump.tab;
            self.settings_nav.active = jump.tab;
            self.save_preferences(value, window, cx);
        }
        self.refresh_workbench_login(cx);
        if let Some(expander) = jump.parent_expander {
            self.settings_nav.expand(expander);
        }
        self.settings_nav
            .scroll
            .set_offset(gpui_kit::point(px(0.), px(0.)));
        self.settings_nav.highlighted_target = Some(jump.target_id);
        self.settings_nav.scroll_pending.set(true);
        self.settings_nav.highlight_generation =
            self.settings_nav.highlight_generation.wrapping_add(1);
        let generation = self.settings_nav.highlight_generation;
        self.settings_nav.status_announcement = Some(SharedString::from(format!(
            "{}: {}",
            text(cx, "Jumped to setting", "已定位到设置项"),
            jump.label
        )));
        // 系统减弱动态开启时呈现稳态高亮，不启动定时器动画。
        if material::reduce_motion(cx) {
            self.settings_nav.highlight_task = None;
        } else {
            let handle = window.window_handle();
            self.settings_nav.highlight_task = Some(cx.spawn(async move |weak, cx| {
                cx.background_executor()
                    .timer(SEARCH_HIGHLIGHT_DURATION)
                    .await;
                let _ = cx.update_window(handle, |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        if this.settings_nav.highlight_generation == generation {
                            this.settings_nav.highlighted_target = None;
                            this.settings_nav.highlight_task = None;
                            cx.notify();
                        }
                    });
                });
            }));
        }
        window.focus(&self.settings_nav.focus, cx);
        cx.notify();
    }

    pub(super) fn settings(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let padding = theme::content_padding(window.viewport_size().width);
        let split_width = self.settings_nav.effective_split_width(window);
        let narrow = split_width <= theme::SETTINGS_NARROW_THRESHOLD;
        let rail_width = if narrow {
            theme::SETTINGS_NAV_COLLAPSED_WIDTH
        } else {
            theme::SETTINGS_NAV_WIDTH
        };
        let content_width = (split_width - rail_width - theme::SECTION_GAP)
            .clamp(240., theme::SETTINGS_CONTENT_MAX_WIDTH);

        let effective = match theme::color_scheme(cx) {
            theme::ColorScheme::Oled => text(cx, "OLED", "纯黑"),
            theme::ColorScheme::Dark => text(cx, "Dark", "深色"),
            theme::ColorScheme::Light => text(cx, "Light", "浅色"),
        };
        let mode = if self.preference == Preference::System {
            format!("{} ({effective})", text(cx, "System", "跟随系统"))
        } else {
            effective.to_string()
        };
        let meta = format!(
            "GPUI  ·  v{}  ·  {mode}  ·  {}",
            env!("CARGO_PKG_VERSION"),
            text(cx, "English", "中文")
        );

        let rail = self.settings_rail(narrow, &meta, cx);
        let searching = !self.settings_nav.search_query(cx).trim().is_empty();

        let mut right_inner = div()
            .w_full()
            .max_w(px(theme::SETTINGS_CONTENT_MAX_WIDTH))
            .flex()
            .flex_col()
            .gap(px(theme::SECTION_GAP));

        if narrow && self.settings_nav.narrow_search_expanded {
            right_inner = right_inner.child(self.settings_search_box(cx));
        }

        if let Some(announcement) = &self.settings_nav.status_announcement {
            right_inner = right_inner.child(
                div()
                    .id("settings-search-status")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(announcement.clone())
                    .text_size(theme::text_size(theme::META_SIZE))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(cx.theme().muted_foreground)
                    .child(announcement.clone()),
            );
        }

        if self.preferences_busy || self.preferences_failed {
            right_inner = right_inner.child(self.preference_status(cx));
        }

        if searching {
            right_inner = right_inner.child(self.settings_search_results(cx));
        } else {
            let section = self.settings_nav.active;
            let page_body = match section {
                Section::Appearance => self.appearance_page(content_width, cx),
                Section::Workbench => self.workbench_page(content_width, cx),
                Section::Environment => self.environment_page(cx),
                Section::Diagnostics => self.diagnostics_page(cx),
            };
            right_inner = right_inner.child(
                div()
                    .id(SharedString::from(format!(
                        "settings-page-{}",
                        section.as_str()
                    )))
                    .test_support()
                    .role(gpui_kit::Role::TabPanel)
                    .aria_label(section.label(cx))
                    .track_focus(&self.settings_nav.focus)
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(theme::SECTION_GAP))
                    .child(
                        div()
                            .text_size(theme::text_size(theme::TITLE_SIZE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().foreground)
                            .child(section.label(cx)),
                    )
                    .child(page_body),
            );
        }

        // 右侧直接落在半透明 sheet 上，不再套整块实色外盒；独立纵向滚动。
        let right_pane = div()
            .id("settings-body")
            .track_scroll(&self.settings_nav.scroll)
            .test_support()
            .min_h_0()
            .min_w_0()
            .flex_1()
            .overflow_y_scroll()
            .pr(px(4.))
            .flex()
            .flex_col()
            .child(right_inner);

        // 非滚动外层容器宽度测量探针（绝不放入 settings-body 滚动容器内）。
        let measured = self.settings_nav.measured_split_width.clone();
        let weak_shell = cx.weak_entity();
        let width_probe = canvas(
            move |bounds, window, _cx| {
                let width = f32::from(bounds.size.width);
                if width > 0. {
                    let prev = measured.get();
                    let prev_narrow = prev.map(|w| w <= theme::SETTINGS_NARROW_THRESHOLD);
                    let next_narrow = width <= theme::SETTINGS_NARROW_THRESHOLD;
                    measured.set(Some(width));
                    if prev_narrow.is_some_and(|was| was != next_narrow) {
                        let shell = weak_shell.clone();
                        window.on_next_frame(move |_, cx| {
                            let _ = shell.update(cx, |_, cx| cx.notify());
                        });
                    }
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0();

        div()
            .id("settings-root")
            .size_full()
            .p(px(padding))
            .flex()
            .flex_col()
            .min_h_0()
            .min_w_0()
            .child(
                div()
                    .id("settings-split")
                    .test_support()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .gap(px(theme::SECTION_GAP))
                    .child(width_probe)
                    .child(rail)
                    .child(right_pane),
            )
    }

    fn settings_rail(
        &self,
        narrow: bool,
        meta: &str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let rail_width = if narrow {
            theme::SETTINGS_NAV_COLLAPSED_WIDTH
        } else {
            theme::SETTINGS_NAV_WIDTH
        };
        let row_style = nav_indicator::row_style(cx);
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let primary = cx.theme().primary;
        let ring = cx.theme().ring;

        let mut rail = div()
            .id("settings-rail")
            .test_support()
            .w(px(rail_width))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(12.));

        if !narrow {
            rail = rail
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(theme::text_size(theme::TITLE_SIZE))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(fg)
                                .child(text(cx, "Global settings", "全局设置")),
                        )
                        .child(
                            div()
                                .id("settings-summary")
                                .test_support()
                                .role(gpui_kit::Role::Label)
                                .aria_label(meta.to_owned())
                                .aria_value(meta.to_owned())
                                .text_size(theme::text_size(theme::META_SIZE))
                                .font_weight(FontWeight::NORMAL)
                                .text_color(muted_fg)
                                .child(meta.to_owned()),
                        ),
                )
                .child(self.settings_search_box(cx));
        } else {
            let search_label = text(cx, "Search settings", "搜索设置");
            let trigger = Control::new("settings-search-trigger")
                .accessibility_label(search_label)
                .w(px(SETTINGS_NAV_ROW_HEIGHT))
                .h(px(SETTINGS_NAV_ROW_HEIGHT))
                .mx_auto()
                .rounded(px(nav_indicator::NAV_SELECTION_RADIUS))
                .border_2()
                .border_color(gpui_kit::transparent_black())
                .hover(move |s| s.bg(row_style.hover))
                .active(move |s| s.bg(row_style.pressed))
                .focus_visible(move |s| s.border_color(ring))
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(IconName::Search).size(px(16.)))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.focus_settings_search(window, cx);
                }));
            rail = rail
                .child(
                    div()
                        .id("settings-search-trigger-tip")
                        .flex()
                        .justify_center()
                        .tooltip(flat_tooltip::flat(search_label))
                        .child(trigger),
                )
                // 窄窗折叠时保留隐藏的 #settings-summary 供读屏与既有语义检查。
                .child(
                    div()
                        .id("settings-summary")
                        .test_support()
                        .role(gpui_kit::Role::Label)
                        .aria_label(meta.to_owned())
                        .aria_value(meta.to_owned())
                        .h_0()
                        .overflow_hidden(),
                );
        }

        let mut tabs = div()
            .id("settings-tabs")
            .test_support()
            .role(gpui_kit::Role::TabList)
            .aria_label(text(cx, "Settings pages", "设置分页"))
            .flex()
            .flex_col()
            .gap(px(4.));

        for section in Section::ALL {
            let idx = section.index();
            let active = self.settings_nav.active == section;
            let label = section.label(cx);
            let mut item = Control::new(section.nav_id())
                .accessibility_label(label)
                .role(gpui_kit::Role::Tab)
                .aria_selected(active)
                .aria_toggled(if active {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .track_focus(&self.settings_nav.tab_focus[idx])
                .relative()
                .w_full()
                .h(px(SETTINGS_NAV_ROW_HEIGHT))
                .px(px(if narrow { 0. } else { 12. }))
                .rounded(px(nav_indicator::NAV_SELECTION_RADIUS))
                .border_2()
                .border_color(gpui_kit::transparent_black())
                .shadow_none()
                .bg(if active {
                    row_style.selected
                } else {
                    gpui_kit::transparent_black()
                })
                .text_color(fg)
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .hover(move |s| {
                    s.bg(if active {
                        row_style.selected
                    } else {
                        row_style.hover
                    })
                })
                .active(move |s| {
                    s.bg(if active {
                        row_style.selected
                    } else {
                        row_style.pressed
                    })
                })
                .focus_visible(move |s| s.border_color(ring))
                .flex()
                .items_center()
                .when(narrow, |el| el.justify_center())
                .when(!narrow, |el| el.justify_start().gap(px(10.)))
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                    let count = Section::ALL.len();
                    let next = match event.keystroke.key.as_str() {
                        "down" => Some((idx + 1) % count),
                        "up" => Some((idx + count - 1) % count),
                        "home" => Some(0),
                        "end" => Some(count - 1),
                        "enter" | "space" => {
                            this.locate(section, window, cx);
                            cx.stop_propagation();
                            return;
                        }
                        _ => None,
                    };
                    if let Some(target_idx) = next {
                        window.focus(&this.settings_nav.tab_focus[target_idx], cx);
                        cx.stop_propagation();
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| this.locate(section, window, cx)));

            if active {
                item = item.child(nav_indicator::left_pill(cx));
            }
            item = item.child(
                Icon::new(section.icon())
                    .size(px(16.))
                    .text_color(if active { primary } else { muted_fg }),
            );
            if !narrow {
                item = item.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(label),
                );
                tabs = tabs.child(item);
            } else {
                tabs = tabs.child(
                    div()
                        .id(SharedString::from(format!("{}-tip", section.nav_id())))
                        .w_full()
                        .tooltip(flat_tooltip::flat(label))
                        .child(item),
                );
            }
        }

        rail.child(tabs)
    }

    fn settings_search_box(&self, cx: &mut Context<Self>) -> Div {
        let has_query = !self.settings_nav.search_query(cx).is_empty();
        let search_label = text(cx, "Search settings", "搜索设置");
        let input = Input::new(&self.settings_nav.search)
            .id("settings-search")
            .aria_label(search_label)
            .prefix(
                Icon::new(IconName::Search)
                    .size(px(theme::NAV_ICON_SIZE))
                    .text_color(cx.theme().muted_foreground),
            )
            .w_full()
            .rounded(px(theme::SELECTION_RADIUS))
            .border_color(cx.theme().input);

        let mut row = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(4.))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape"
                    && (!this.settings_nav.search_query(cx).is_empty()
                        || this.settings_nav.narrow_search_expanded)
                {
                    this.clear_settings_search(window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let raw_query = this.settings_nav.search_query(cx);
                let query = raw_query.trim();
                if query.is_empty() {
                    return;
                }
                let matches = search::filter_entries(&search::all_entries(cx), query, cx);
                if matches.is_empty() {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "down" => {
                        this.settings_nav.search_selected =
                            (this.settings_nav.search_selected + 1) % matches.len();
                        cx.stop_propagation();
                        cx.notify();
                    }
                    "up" => {
                        this.settings_nav.search_selected =
                            (this.settings_nav.search_selected + matches.len() - 1) % matches.len();
                        cx.stop_propagation();
                        cx.notify();
                    }
                    "enter" => {
                        if let Some(entry) = matches.get(this.settings_nav.search_selected) {
                            let jump = entry.to_jump();
                            this.jump_to_setting(jump, window, cx);
                            cx.stop_propagation();
                        }
                    }
                    _ => {}
                }
            }))
            .child(div().flex_1().min_w_0().child(input));

        if has_query {
            let clear_label = text(cx, "Clear search", "清空搜索");
            row = row.child(
                Control::new("settings-search-clear")
                    .accessibility_label(clear_label)
                    .w(px(28.))
                    .h(px(28.))
                    .flex_shrink_0()
                    .rounded(px(theme::SELECTION_RADIUS))
                    .border_1()
                    .border_color(cx.theme().input)
                    .flex()
                    .items_center()
                    .justify_center()
                    .focus_visible(|s| s.border_color(cx.theme().ring))
                    .child(Icon::new(IconName::Close).size(px(14.)))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.clear_settings_search(window, cx);
                    })),
            );
        }
        row
    }

    fn settings_search_results(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let raw_query = self.settings_nav.search_query(cx);
        let query = raw_query.trim();
        let all = search::all_entries(cx);
        let matches = search::filter_entries(&all, query, cx);
        let colors = cx.theme();
        let layers = theme::layers(cx);
        let selected_idx = self.settings_nav.search_selected;

        let mut container = div()
            .id("settings-search-results")
            .test_support()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .text_size(theme::text_size(theme::TITLE_SIZE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colors.foreground)
                    .child(format!(
                        "{} ({})",
                        text(cx, "Search results", "搜索结果"),
                        matches.len()
                    )),
            );

        if matches.is_empty() {
            return container.child(
                div()
                    .id("settings-search-empty")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .p(px(16.))
                    .rounded(px(controls::CARD_RADIUS))
                    .border_1()
                    .border_color(layers.sheet_edge.color())
                    .bg(layers.card_bg.color())
                    .text_size(theme::text_size(theme::BODY_SIZE))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(colors.muted_foreground)
                    .child(text(
                        cx,
                        "No matching settings found. Try another keyword or press Esc to clear.",
                        "未找到匹配的设置项。请更换关键词或按 Esc 清空搜索。",
                    )),
            );
        }

        for (index, entry) in matches.into_iter().enumerate() {
            let breadcrumb = search::tab_breadcrumb(entry.tab, cx);
            let jump = entry.to_jump();
            let is_selected = index == selected_idx;
            let hover_bg = layers.card_hover.color();
            let card_bg = if is_selected {
                layers.card_hover.color()
            } else {
                layers.card_bg.color()
            };
            container = container.child(
                Control::new(SharedString::from(format!(
                    "settings-search-result-{}",
                    entry.id
                )))
                .accessibility_label(format!("{} — {}", entry.title, breadcrumb))
                .w_full()
                .min_h(px(controls::CARD_MIN_HEIGHT))
                .px(px(16.))
                .py(px(12.))
                .rounded(px(controls::CARD_RADIUS))
                .border_1()
                .border_color(if is_selected {
                    colors.primary
                } else {
                    layers.sheet_edge.color()
                })
                .bg(card_bg)
                .shadow_none()
                .hover(move |s| s.bg(hover_bg))
                .focus_visible(|s| s.border_2().border_color(colors.ring))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(theme::text_size(theme::BODY_SIZE))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(colors.foreground)
                                .child(entry.title),
                        )
                        .child(
                            div()
                                .text_size(theme::text_size(theme::META_SIZE))
                                .font_weight(FontWeight::NORMAL)
                                .text_color(colors.muted_foreground)
                                .child(entry.summary),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(theme::text_size(theme::META_SIZE))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(colors.muted_foreground)
                        .child(breadcrumb),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.jump_to_setting(jump.clone(), window, cx);
                })),
            );
        }
        container
    }

    fn preference_status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (status, retry_label) = match (self.preferences_failed, self.preferences_loaded) {
            (true, true) => (
                text(
                    cx,
                    "Preferences could not be saved. Changes apply to this session.",
                    "无法保存偏好，更改仅在当前会话生效。",
                ),
                text(cx, "Retry save", "重试保存"),
            ),
            (true, false) => (
                text(
                    cx,
                    "Saved preferences could not be loaded. Defaults are active.",
                    "无法加载已保存偏好，当前使用默认设置。",
                ),
                text(cx, "Retry load", "重试加载"),
            ),
            (false, _) => (text(cx, "Saving preferences…", "正在保存偏好…"), ""),
        };
        div()
            .id("preferences-status")
            .test_support()
            .role(gpui_kit::Role::Status)
            .aria_label(status)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(theme::CONTROL_GAP))
            .px(px(theme::SECTION_GAP))
            .py(px(theme::CONTROL_GAP))
            .rounded(px(theme::INPUT_RADIUS))
            .bg(cx.theme().muted)
            .text_size(theme::text_size(theme::META_SIZE))
            .font_weight(FontWeight::NORMAL)
            .text_color(if self.preferences_failed {
                cx.theme().danger
            } else {
                cx.theme().muted_foreground
            })
            .child(status)
            .when(self.preferences_failed, |el| {
                el.child(semantics::button(
                    Button::new("preferences-retry")
                        .label(retry_label)
                        .ghost()
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.preferences_loaded {
                                this.retry_preferences(window, cx);
                            } else {
                                this.load_preferences(window, cx);
                            }
                        })),
                    self.preferences_busy,
                    false,
                    cx,
                ))
            })
    }
}

pub(super) fn badge_heading(title: &'static str, cx: &App) -> Div {
    badge::section_heading(title, None, cx)
}

/// 外观/工作台选项的填充、墨水与字重（仅用 400 / 600）。
pub(super) struct ChoiceFill {
    pub(super) rest: Hsla,
    pub(super) hover: Hsla,
    pub(super) pressed: Hsla,
    pub(super) ink: Hsla,
    pub(super) weight: FontWeight,
}

pub(super) fn choice_fill(selected: bool, cx: &App) -> ChoiceFill {
    let tabs = theme::tab_colors(cx);
    if selected {
        ChoiceFill {
            rest: tabs.selected,
            hover: tabs.selected,
            pressed: tabs.selected,
            ink: tabs.selected_foreground,
            weight: FontWeight::SEMIBOLD,
        }
    } else {
        ChoiceFill {
            rest: cx.theme().background,
            hover: tabs.hover,
            pressed: tabs.pressed,
            ink: cx.theme().foreground,
            weight: FontWeight::NORMAL,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::runtime::{Services, preferences::DesktopPreferences, profiles::tests::fixture};
    use ccr_app::runtime::RuntimeOwner;
    use gpui_kit::test::{TestAppContextExt, TestWindowExt};
    use gpui_kit::{Bounds, TestAppContext, WindowBounds, WindowOptions, point, size};

    fn open_settings_shell(
        cx: &mut TestAppContext,
        width: f32,
        height: f32,
    ) -> (
        gpui_kit::AnyWindowHandle,
        Entity<Shell>,
        tempfile::TempDir,
        RuntimeOwner,
    ) {
        cx.executor().allow_parking();
        let (root, source) = fixture();
        let owner = RuntimeOwner::new().unwrap();
        let (handle, shell) = cx.update(|cx| {
            crate::init_ui(cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(width), px(height)),
                    ))),
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    cx.new(|cx| {
                        Shell::new_with_preferences(
                            Services::new(owner.handle(), source),
                            Ok(DesktopPreferences::default()),
                            window,
                            cx,
                        )
                    })
                },
            )
            .unwrap()
        });
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("nav-settings", cx);
            window.render_frame(cx);
        })
        .unwrap();
        (handle, shell, root, owner)
    }

    #[gpui_kit::test]
    fn choice_fill_uses_solid_tonal_selection_and_400_600_weights(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::init_ui(cx);
            for mode in [
                gpui_kit::component::ThemeMode::Light,
                gpui_kit::component::ThemeMode::Dark,
            ] {
                gpui_kit::component::Theme::change(mode, None, cx);
                theme::install_chain(cx);
                let selected = choice_fill(true, cx);
                let idle = choice_fill(false, cx);
                assert_eq!(selected.rest.a, 1.);
                assert_eq!(selected.weight, FontWeight::SEMIBOLD);
                assert_eq!(idle.weight, FontWeight::NORMAL);
            }
        });
    }

    #[gpui_kit::test]
    fn two_pane_shell_collapses_rail_at_960x640_and_supports_keyboard_nav(cx: &mut TestAppContext) {
        // Wide 1280x800: 232px rail with visible search box.
        let (wide_h, _shell_w, _root_w, owner_w) = open_settings_shell(cx, 1280., 800.);
        cx.update_window(wide_h, |_, window, cx| {
            window.render_frame(cx);
            let rail_w = f32::from(window.find("settings-rail").bounds().size.width);
            assert!(
                (rail_w - theme::SETTINGS_NAV_WIDTH).abs() <= 1.,
                "wide rail should be 232px, got {rail_w}"
            );
            assert!(window.try_find("settings-search").is_some());
            assert!(window.try_find("settings-search-trigger").is_none());
            window.remove_window();
        })
        .unwrap();
        owner_w.shutdown();

        // Narrow 960x640: auto-collapses to 56px icon strip + search trigger icon.
        let (narrow_h, _shell_n, _root_n, owner_n) = open_settings_shell(cx, 960., 640.);
        cx.update_window(narrow_h, |_, window, cx| {
            window.render_frame(cx);
            let rail_w = f32::from(window.find("settings-rail").bounds().size.width);
            assert!(
                (rail_w - theme::SETTINGS_NAV_COLLAPSED_WIDTH).abs() <= 1.,
                "narrow rail should collapse to 56px, got {rail_w}"
            );
            assert!(window.try_find("settings-search-trigger").is_some());
            // Clicking search trigger expands search input cleanly.
            window.click("settings-search-trigger", cx);
            window.render_frame(cx);
            assert!(window.try_find("settings-search").is_some());
            window.remove_window();
        })
        .unwrap();
        owner_n.shutdown();
    }

    #[gpui_kit::test]
    fn rail_keyboard_nav_and_live_search_jump_auto_expand_and_highlight(cx: &mut TestAppContext) {
        let (handle, shell, _root, owner) = open_settings_shell(cx, 1280., 800.);
        cx.update_window(handle, |_, window, cx| {
            // Focus first tab and move via End + Enter to Diagnostics.
            let first_tab = shell.read(cx).settings_nav.tab_focus[0].clone();
            window.focus(&first_tab, cx);
            window.render_frame(cx);
            window.press("end", cx);
            window.press("enter", cx);
            window.render_frame(cx);
            assert_eq!(shell.read(cx).settings_nav.active, Section::Diagnostics);

            // Live search matches collapsed ClearType sub-row on Appearance tab.
            shell.update(cx, |this, cx| {
                this.settings_nav
                    .search
                    .update(cx, |input, cx| input.set_value("ClearType", window, cx));
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("settings-search-results").is_some());
            assert!(
                window
                    .try_find("settings-search-result-appearance-cleartype")
                    .is_some()
            );

            // Clicking search result switches tab, auto-expands backdrop card, highlights sub-row.
            window.click("settings-search-result-appearance-cleartype", cx);
            window.render_frame(cx);
            assert_eq!(shell.read(cx).settings_nav.active, Section::Appearance);
            assert!(
                shell
                    .read(cx)
                    .settings_nav
                    .is_expanded(appearance::EXPANDER_BACKDROP)
            );
            assert!(
                shell
                    .read(cx)
                    .settings_nav
                    .is_highlighted("settings-sub-cleartype")
            );
            assert!(window.try_find("settings-sub-cleartype").is_some());
            assert!(window.try_find("settings-search-status").is_some());

            // Empty search query shows empty state, Esc clears it while search is focused.
            shell.update(cx, |this, cx| {
                this.focus_settings_search(window, cx);
                this.settings_nav
                    .search
                    .update(cx, |input, cx| input.set_value("zzznomatch", window, cx));
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("settings-search-empty").is_some());
            window.press("escape", cx);
            window.render_frame(cx);
            assert!(shell.read(cx).settings_nav.search_query(cx).is_empty());

            window.remove_window();
        })
        .unwrap();
        owner.shutdown();
    }

    #[gpui_kit::test]
    async fn search_jump_out_of_environment_triggers_unsaved_ssh_draft_guard(
        cx: &mut TestAppContext,
    ) {
        let (handle, shell, _root, owner) = open_settings_shell(cx, 1280., 800.);
        cx.update_window(handle, |_, window, cx| {
            window.click("settings-nav-environment", cx);
        })
        .unwrap();
        // 主机列表未读完时添加按钮禁用，不能把一次无效点击当作建立草稿。
        cx.wait_for(handle, std::time::Duration::from_secs(10), |_, cx| {
            !shell.read(cx).remote.read(cx).is_busy()
        })
        .await;
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("ssh-add-host", cx);
            window.render_frame(cx);
            assert!(
                shell.read(cx).remote.read(cx).has_environment_draft(cx),
                "ssh-add-host should create an unsaved environment draft"
            );

            // Search for ClearType (on Appearance tab) and try to jump.
            shell.update(cx, |this, cx| {
                this.settings_nav
                    .search
                    .update(cx, |input, cx| input.set_value("ClearType", window, cx));
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("settings-search-result-appearance-cleartype", cx);
            window.render_frame(cx);
            // Guard dialog blocks leaving Environment tab until confirmed.
            assert!(window.try_find("profile-navigation-confirmation").is_some());
            assert_eq!(shell.read(cx).settings_nav.active, Section::Environment);

            // Confirming discard completes the search jump and auto-expands target card.
            window.click("profile-navigation-discard", cx);
            window.render_frame(cx);
            assert_eq!(shell.read(cx).settings_nav.active, Section::Appearance);
            assert!(
                shell
                    .read(cx)
                    .settings_nav
                    .is_expanded(appearance::EXPANDER_BACKDROP)
            );
            assert!(window.try_find("settings-sub-cleartype").is_some());
            window.remove_window();
        })
        .unwrap();
        owner.shutdown();
    }
}
