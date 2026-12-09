//! Appearance Settings tab: grouped flat cards, OS-stratified window material,
//! contrast-guarded accent colors, expandable font previews and language (#355).

use super::controls::{
    CARD_ICON_SIZE, CARD_LABEL_WRAP_MIN_WIDTH, CARD_MIN_HEIGHT, CARD_RADIUS,
    DROPDOWN_DEFAULT_WIDTH, DropdownHandlers, DropdownOption, DropdownState, ExpanderCardProps,
    SUB_ROW_INDENT, SUB_ROW_MIN_HEIGHT, SettingCardProps, expander_card, expander_sub_row,
    flat_dropdown, flat_switch, setting_card, should_wrap_card_control,
};
use super::search::SearchEntry;
use crate::{
    locales::{Language, text},
    material::{
        self, BackdropPreference, MaterialDecision, MaterialReason, OsTier, TransparencyPreference,
    },
    runtime::preferences::{DesktopPreferences, SettingsTab as Section},
    shell::{Shell, flat_tooltip, font_picker::FontSlot, semantics},
    theme::{self, AccentPreset, Preference, accent::AccentGuardStatus},
};
use gpui_kit::{
    AnyElement, App, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window,
    accesskit::Toggled,
    assets::IconName,
    base::{Button as Control, TestSupportExt},
    component::{ActiveTheme, Icon, button::Button},
    div,
    prelude::FluentBuilder,
    px,
};

/// Expander keys owned by the Appearance tab.
pub const EXPANDER_BACKDROP: &str = "expander-backdrop";
pub const EXPANDER_UI_FONT: &str = "expander-ui-font";
pub const EXPANDER_MONO_FONT: &str = "expander-mono-font";

/// Approximate trailing width of the 6 circular accent swatches (`6 × 28 + 5 × 8`).
const ACCENT_SWATCHES_WIDTH: f32 = 208.;
/// Approximate trailing width of font picker (`240px`) + size stepper + chevron.
const FONT_HEADER_CONTROL_WIDTH: f32 = 420.;
/// Approximate trailing width of the 3-option transparency policy group.
const TRANSPARENCY_POLICY_WIDTH: f32 = 256.;
/// Approximate trailing width of the fonts reset action button.
const FONTS_RESET_BUTTON_WIDTH: f32 = 188.;

/// Dropdown states owned by the Appearance tab.
pub(super) struct AppearanceState {
    pub theme_dd: DropdownState,
    pub backdrop_dd: DropdownState,
    pub language_dd: DropdownState,
}

impl AppearanceState {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            theme_dd: DropdownState::new(cx),
            backdrop_dd: DropdownState::new(cx),
            language_dd: DropdownState::new(cx),
        }
    }

    pub(super) fn close_all(&mut self, window: &mut Window, cx: &mut App) {
        self.theme_dd.close(false, window, cx);
        self.backdrop_dd.close(false, window, cx);
        self.language_dd.close(false, window, cx);
    }
}

/// Declarative search entries for the Appearance tab (including collapsed sub-rows).
pub fn search_entries(cx: &App) -> Vec<SearchEntry> {
    vec![
        SearchEntry {
            id: "appearance-theme",
            target_id: "settings-card-theme",
            tab: Section::Appearance,
            parent_expander: None,
            title: text(cx, "Color mode", "外观主题"),
            summary: text(
                cx,
                "System, Light, Dark, or OLED Pure Black",
                "跟随系统、浅色、深色或 OLED 纯黑",
            ),
            keywords: "theme color mode system light dark oled black 主题 浅色 深色 纯黑 跟随系统",
        },
        SearchEntry {
            id: "appearance-backdrop",
            target_id: "settings-card-backdrop",
            tab: Section::Appearance,
            parent_expander: None,
            title: text(cx, "Window backdrop", "背景材质"),
            summary: text(
                cx,
                "Mica, Mica Alt, Acrylic, Vibrancy, or Solid",
                "Mica、Mica Alt、Acrylic、Vibrancy 磨砂或实色",
            ),
            keywords: "backdrop material transparency mica mica_alt acrylic vibrancy solid 材质 透明 背景",
        },
        SearchEntry {
            id: "appearance-cleartype",
            target_id: "settings-sub-cleartype",
            tab: Section::Appearance,
            parent_expander: Some(EXPANDER_BACKDROP),
            title: text(cx, "ClearType solid swap chain", "ClearType 实色文字渲染"),
            summary: text(
                cx,
                "Use opaque swap chain on Windows 11 Solid mode for subpixel ClearType",
                "Windows 11 实色模式下改用不透明交换链以启用 ClearType 亚像素文字",
            ),
            keywords: "solid_cleartype cleartype subpixel opaque swap chain 实色 清晰 文字 亚像素",
        },
        SearchEntry {
            id: "appearance-transparency-policy",
            target_id: "settings-sub-transparency-policy",
            tab: Section::Appearance,
            parent_expander: Some(EXPANDER_BACKDROP),
            title: text(cx, "Transparency policy", "透明效果策略"),
            summary: text(
                cx,
                "Follow system transparency setting, force translucent on, or keep solid",
                "跟随系统透明开关、强制开启或关闭透明效果",
            ),
            keywords: "transparency policy system on off translucent 透明 策略 跟随系统 开启 关闭",
        },
        SearchEntry {
            id: "appearance-accent",
            target_id: "settings-card-accent",
            tab: Section::Appearance,
            parent_expander: None,
            title: text(cx, "Accent color", "强调色"),
            summary: text(
                cx,
                "Six curated presets or follow OS accent with contrast guard",
                "6 组精选强调色预设或跟随系统强调色（含对比度守卫）",
            ),
            keywords: "accent color preset terracotta emerald violet rose graphite 强调色 主题色 预设",
        },
        SearchEntry {
            id: "appearance-accent-follow-os",
            target_id: "settings-sub-accent-follow-os",
            tab: Section::Appearance,
            parent_expander: None,
            title: text(cx, "Follow OS accent", "跟随系统强调色"),
            summary: text(
                cx,
                "Adopt the system accent color when it passes WCAG AA contrast",
                "在通过 WCAG AA 对比度检查时自动使用系统强调色",
            ),
            keywords: "accent_follow_os follow os system accent contrast guard 跟随系统 强调色 对比度",
        },
        SearchEntry {
            id: "appearance-ui-font",
            target_id: "settings-card-ui-font",
            tab: Section::Appearance,
            parent_expander: None,
            title: text(cx, "Interface font", "界面字体"),
            summary: text(
                cx,
                "Choose UI font family and size (12–20 px)",
                "选择界面字体族与字号（12–20 px）",
            ),
            keywords: "ui_font ui_font_size font typography interface 界面字体 字号 排版",
        },
        SearchEntry {
            id: "appearance-ui-preview",
            target_id: "settings-ui-preview",
            tab: Section::Appearance,
            parent_expander: Some(EXPANDER_UI_FONT),
            title: text(cx, "Interface font preview", "界面字体预览"),
            summary: text(
                cx,
                "Live preview of UI font and tabular digits",
                "实时预览界面字体与等宽数字效果",
            ),
            keywords: "ui font preview sample 界面字体预览 样例",
        },
        SearchEntry {
            id: "appearance-mono-font",
            target_id: "settings-card-mono-font",
            tab: Section::Appearance,
            parent_expander: None,
            title: text(cx, "Code and monospace font", "等宽字体"),
            summary: text(
                cx,
                "Choose monospace font family and size (11–20 px)",
                "选择代码与等宽字体族与字号（11–20 px）",
            ),
            keywords: "mono_font mono_font_size code monospace font 等宽字体 代码字体 字号",
        },
        SearchEntry {
            id: "appearance-mono-preview",
            target_id: "settings-mono-preview",
            tab: Section::Appearance,
            parent_expander: Some(EXPANDER_MONO_FONT),
            title: text(cx, "Monospace font preview", "等宽字体预览"),
            summary: text(
                cx,
                "Live preview of code alignment and character legibility",
                "实时预览代码字符对齐与区分度",
            ),
            keywords: "mono code font preview alignment 等宽字体预览 代码预览",
        },
        SearchEntry {
            id: "appearance-fonts-reset",
            target_id: "settings-card-fonts-reset",
            tab: Section::Appearance,
            parent_expander: None,
            title: text(cx, "Reset fonts and sizes", "恢复默认字体与字号"),
            summary: text(
                cx,
                "Restore system default interface and monospace fonts and sizes",
                "将界面字体与等宽字体及字号恢复为系统默认值",
            ),
            keywords: "reset fonts default typography size 恢复默认 字体 字号 重置",
        },
        SearchEntry {
            id: "appearance-language",
            target_id: "settings-card-language",
            tab: Section::Appearance,
            parent_expander: None,
            title: text(cx, "Language", "语言"),
            summary: text(
                cx,
                "Switch between English and Simplified Chinese",
                "切换界面语言（English / 中文）",
            ),
            keywords: "language locale english chinese zh en 语言 中文 英文",
        },
    ]
}

impl Shell {
    pub(super) fn appearance_page(&self, available_width: f32, cx: &mut Context<Self>) -> Div {
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(theme::SECTION_GAP))
            .child(self.settings_section(
                text(cx, "Theme & material", "主题与材质"),
                vec![
                    self.theme_card(available_width, cx),
                    self.backdrop_card(available_width, cx),
                    self.accent_card(available_width, cx),
                ],
                cx,
            ))
            .child(self.settings_section(
                text(cx, "Text & fonts", "文本与字体"),
                vec![
                    self.font_expander_card(
                        FontSlot::Ui,
                        "settings-card-ui-font",
                        "settings-card-ui-font-header",
                        EXPANDER_UI_FONT,
                        IconName::Type,
                        "settings-ui-font",
                        "settings-ui-preview",
                        text(cx, "Interface font", "界面字体"),
                        text(
                            cx,
                            "UI font family and size (12–20 px). Expand for live preview.",
                            "界面字体族与字号（12–20 px）。展开查看实时预览。",
                        ),
                        self.typography.ui_size,
                        12..=20,
                        available_width,
                        cx,
                    ),
                    self.font_expander_card(
                        FontSlot::Mono,
                        "settings-card-mono-font",
                        "settings-card-mono-font-header",
                        EXPANDER_MONO_FONT,
                        IconName::SquareTerminal,
                        "settings-mono-font",
                        "settings-mono-preview",
                        text(cx, "Code and monospace font", "等宽字体"),
                        text(
                            cx,
                            "Code font family and size (11–20 px). Expand for alignment preview.",
                            "代码字体族与字号（11–20 px）。展开查看字符对齐预览。",
                        ),
                        self.typography.mono_size,
                        11..=20,
                        available_width,
                        cx,
                    ),
                    self.fonts_reset_card(available_width, cx),
                ],
                cx,
            ))
            .child(self.settings_section(
                text(cx, "Language", "语言"),
                vec![self.language_card(available_width, cx)],
                cx,
            ))
    }

    fn settings_section(&self, title: &'static str, cards: Vec<AnyElement>, cx: &App) -> Div {
        let mut stack = div().w_full().flex().flex_col().gap(px(8.));
        for card in cards {
            stack = stack.child(card);
        }
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(super::badge_heading(title, cx))
            .child(stack)
    }

    fn with_reveal(&self, target_id: &'static str, child: AnyElement) -> AnyElement {
        div()
            .w_full()
            .children(self.settings_nav.scroll_reveal_marker(target_id))
            .child(child)
            .into_any_element()
    }

    fn close_appearance_menus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_nav.appearance.close_all(window, cx);
        self.close_font_picker(FontSlot::Ui, false, window, cx);
        self.close_font_picker(FontSlot::Mono, false, window, cx);
    }

    fn theme_card(&self, available_width: f32, cx: &mut Context<Self>) -> AnyElement {
        let disabled = !self.preferences_loaded || self.preferences_closing;
        let options = vec![
            DropdownOption::new("theme-system", text(cx, "System", "跟随系统")),
            DropdownOption::new("theme-light", text(cx, "Light", "浅色")),
            DropdownOption::new("theme-dark", text(cx, "Dark", "深色")),
            DropdownOption::new("theme-black", text(cx, "OLED Pure Black", "OLED 纯黑")),
        ];
        let selected = match self.preference {
            Preference::System => 0,
            Preference::Light => 1,
            Preference::Dark => 2,
            Preference::Black => 3,
        };
        let dropdown = flat_dropdown(
            self,
            "settings-theme-select",
            text(cx, "Color mode", "外观主题"),
            DROPDOWN_DEFAULT_WIDTH,
            options,
            selected,
            disabled,
            DropdownHandlers {
                state: |this| &this.settings_nav.appearance.theme_dd,
                state_mut: |this| &mut this.settings_nav.appearance.theme_dd,
                on_select: Box::new(|this, idx, window, cx| {
                    let pref = match idx {
                        1 => Preference::Light,
                        2 => Preference::Dark,
                        3 => Preference::Black,
                        _ => Preference::System,
                    };
                    this.choose_theme(pref, window, cx);
                }),
                on_before_open: Some(Box::new(|this, window, cx| {
                    this.close_appearance_menus(window, cx);
                })),
            },
            cx,
        );
        let card = setting_card(
            SettingCardProps {
                id: "settings-card-theme",
                icon: IconName::Sun,
                title: text(cx, "Color mode", "外观主题").into(),
                description: Some(
                    text(
                        cx,
                        "Follow system appearance or fix Light, Dark, or OLED Pure Black.",
                        "跟随系统明暗，或固定使用浅色、深色或 OLED 纯黑。",
                    )
                    .into(),
                ),
                wrap_control: should_wrap_card_control(available_width, DROPDOWN_DEFAULT_WIDTH),
                highlighted: self.settings_nav.is_highlighted("settings-card-theme"),
            },
            dropdown,
            cx,
        );
        self.with_reveal("settings-card-theme", card)
    }

    fn backdrop_card(&self, available_width: f32, cx: &mut Context<Self>) -> AnyElement {
        let material_state = material::state(cx);
        let request = material_state.map(|s| s.request).unwrap_or_default();
        let decision = material_state.map(|s| s.decision);
        let tier = decision.map(|d| d.tier).unwrap_or(OsTier::Other);
        let available = material::available_backdrops(tier);
        let effective_backdrop = request
            .backdrop
            .filter(|choice| available.contains(choice))
            .unwrap_or_else(|| material::default_backdrop(tier));
        let disabled = !self.preferences_loaded || self.preferences_closing;
        let expanded = self.settings_nav.is_expanded(EXPANDER_BACKDROP);
        let oled_active = self.preference == Preference::Black;

        let description = backdrop_card_description(tier, decision, oled_active, cx);

        let (header_control, header_control_w): (Option<AnyElement>, f32) = if available.len() > 1 {
            let options: Vec<DropdownOption> = available
                .iter()
                .map(|&choice| backdrop_option(choice, cx))
                .collect();
            let selected = available
                .iter()
                .position(|&choice| choice == effective_backdrop)
                .unwrap_or(0);
            let choices = available;
            let dd = flat_dropdown(
                self,
                "settings-backdrop-select",
                text(cx, "Window backdrop", "背景材质"),
                DROPDOWN_DEFAULT_WIDTH,
                options,
                selected,
                disabled,
                DropdownHandlers {
                    state: |this| &this.settings_nav.appearance.backdrop_dd,
                    state_mut: |this| &mut this.settings_nav.appearance.backdrop_dd,
                    on_select: Box::new(move |this, idx, window, cx| {
                        if let Some(&choice) = choices.get(idx) {
                            this.choose_backdrop(Some(choice), window, cx);
                        }
                    }),
                    on_before_open: Some(Box::new(|this, window, cx| {
                        this.close_appearance_menus(window, cx);
                    })),
                },
                cx,
            );
            (Some(dd.into_any_element()), DROPDOWN_DEFAULT_WIDTH + 28.)
        } else {
            let solid_label = text(cx, "Solid", "实色");
            let layers = theme::layers(cx);
            let badge = div()
                .id("settings-backdrop-readonly")
                .test_support()
                .role(gpui_kit::Role::Status)
                .aria_label(solid_label)
                .h(px(28.))
                .px(px(10.))
                .rounded(px(theme::SELECTION_RADIUS))
                .border_1()
                .border_color(layers.sheet_edge.color())
                .bg(layers.well.color())
                .flex()
                .items_center()
                .text_size(theme::text_size(theme::META_SIZE))
                .font_weight(FontWeight::NORMAL)
                .text_color(cx.theme().muted_foreground)
                .child(solid_label)
                .into_any_element();
            (Some(badge), 96.)
        };

        let mut sub_rows: Vec<AnyElement> = Vec::new();

        // 1. 始终展示真实材质生效状态与覆盖原因（高对比度、OLED、减弱透明度等）。
        let forced = decision.is_some_and(|d| d.reason.overrides_preference());
        let status = transparency_status(decision, cx);
        let status_row = div()
            .w_full()
            .min_h(px(SUB_ROW_MIN_HEIGHT))
            .pl(px(SUB_ROW_INDENT))
            .pr(px(16.))
            .py(px(10.))
            .border_t_1()
            .border_color(theme::layers(cx).divider.color())
            .flex()
            .items_center()
            .child(
                div()
                    .id("settings-transparency-status")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(status.clone())
                    .text_size(theme::text_size(theme::META_SIZE))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(if forced {
                        cx.theme().warning
                    } else {
                        cx.theme().muted_foreground
                    })
                    .child(status),
            )
            .into_any_element();
        sub_rows.push(status_row);

        // 2. 选择半透明材质（Mica / Mica Alt / Acrylic）时提供透明策略子行（系统 / 开启 / 关闭）；
        //    搜索跳转命中时在非 Windows 平台亦展示只读说明，避免跳转无目标行。
        let policy_highlighted = self
            .settings_nav
            .is_highlighted("settings-sub-transparency-policy");
        let is_windows_backdrop = matches!(tier, OsTier::Windows11 | OsTier::Windows10);
        let show_policy = (is_windows_backdrop && effective_backdrop != BackdropPreference::Solid)
            || policy_highlighted;
        if show_policy {
            let policy_desc = if is_windows_backdrop {
                text(
                    cx,
                    "Follow Windows transparency effects, force translucency on, or keep solid.",
                    "跟随 Windows 透明效果开关、强制开启透明或固定实色。",
                )
            } else {
                text(
                    cx,
                    "Transparency policy applies on Windows only; this operating system follows system accessibility settings.",
                    "透明效果策略仅在 Windows 上生效；当前操作系统直接遵循系统无障碍设置。",
                )
            };
            let policy_sub = expander_sub_row(
                "settings-sub-transparency-policy",
                text(cx, "Transparency policy", "透明效果策略"),
                Some(policy_desc.into()),
                should_wrap_card_control(
                    available_width - SUB_ROW_INDENT,
                    TRANSPARENCY_POLICY_WIDTH,
                ),
                policy_highlighted,
                self.transparency_policy_controls(!is_windows_backdrop, cx),
                cx,
            );
            sub_rows.push(self.with_reveal("settings-sub-transparency-policy", policy_sub));
        }

        // 3. Windows 11 实色（或透明策略关闭）时展示 ClearType 实色文字渲染开关；搜索跳转命中时亦始终可见。
        let cleartype_highlighted = self.settings_nav.is_highlighted("settings-sub-cleartype");
        let show_cleartype = (tier == OsTier::Windows11
            && (effective_backdrop == BackdropPreference::Solid
                || request.transparency == TransparencyPreference::Off))
            || cleartype_highlighted;
        if show_cleartype {
            let solid_ct = request.solid_cleartype;
            let ct_disabled = disabled || tier != OsTier::Windows11;
            let ct_desc = if tier == OsTier::Windows11 {
                text(
                    cx,
                    "Use an opaque swap chain when Solid is active on Windows 11 for ClearType subpixel text.",
                    "在 Windows 11 实色模式下改用不透明交换链以启用 ClearType 亚像素文字。",
                )
            } else {
                text(
                    cx,
                    "Only applies on Windows 11 when Solid backdrop is active.",
                    "仅在 Windows 11 实色模式下生效。",
                )
            };
            let ct_entity = cx.entity();
            let ct_sub = expander_sub_row(
                "settings-sub-cleartype",
                text(cx, "ClearType solid swap chain", "ClearType 实色文字渲染"),
                Some(ct_desc.into()),
                should_wrap_card_control(available_width - SUB_ROW_INDENT, 56.),
                cleartype_highlighted,
                flat_switch(
                    "settings-solid-cleartype",
                    text(cx, "ClearType solid swap chain", "ClearType 实色文字渲染"),
                    solid_ct,
                    ct_disabled,
                    move |window, cx| {
                        ct_entity.update(cx, |this, cx| {
                            this.choose_solid_cleartype(!solid_ct, window, cx);
                        });
                    },
                    cx,
                ),
                cx,
            );
            sub_rows.push(self.with_reveal("settings-sub-cleartype", ct_sub));
        }

        let shell_entity = cx.entity();
        let card = expander_card(
            ExpanderCardProps {
                id: "settings-card-backdrop",
                header_id: "settings-card-backdrop-header",
                icon: IconName::Layers,
                title: text(cx, "Window backdrop", "背景材质").into(),
                description: Some(description.into()),
                expanded,
                wrap_header_control: should_wrap_card_control(available_width, header_control_w),
                highlighted: self.settings_nav.is_highlighted("settings-card-backdrop"),
            },
            header_control,
            sub_rows,
            move |_, cx| {
                shell_entity.update(cx, |this, cx| {
                    this.settings_nav.toggle_expander(EXPANDER_BACKDROP);
                    cx.notify();
                });
            },
            cx,
        );
        self.with_reveal("settings-card-backdrop", card)
    }

    fn transparency_policy_controls(
        &self,
        force_disabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let selected = material::preference(cx);
        let disabled = force_disabled || !self.preferences_loaded || self.preferences_closing;
        let colors = cx.theme();
        let mut group = div()
            .id("settings-transparency")
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(text(cx, "Transparency policy", "透明效果策略"))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.));
        for (id, preference, en, zh) in [
            (
                "transparency-system",
                TransparencyPreference::FollowSystem,
                "System",
                "跟随系统",
            ),
            ("transparency-on", TransparencyPreference::On, "On", "开启"),
            (
                "transparency-off",
                TransparencyPreference::Off,
                "Off",
                "关闭",
            ),
        ] {
            let is_selected = selected == preference;
            let fill = super::choice_fill(is_selected, cx);
            let label = text(cx, en, zh);
            group = group.child(
                Control::new(id)
                    .accessibility_label(label)
                    .aria_toggled(if is_selected {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
                    .disabled(disabled)
                    .tab_stop(!disabled)
                    .h(px(32.))
                    .px(px(12.))
                    .rounded(px(theme::INPUT_RADIUS))
                    .border_1()
                    .border_color(colors.input)
                    .bg(fill.rest)
                    .text_size(theme::text_size(theme::META_SIZE))
                    .text_color(fill.ink)
                    .font_weight(fill.weight)
                    .hover(move |s| s.bg(fill.hover))
                    .active(move |s| s.bg(fill.pressed))
                    .focus_visible(|s| s.border_2().border_color(colors.ring))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(4.))
                    .when(is_selected, |el| {
                        el.child(Icon::new(IconName::Check).size(px(14.)))
                    })
                    .child(label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.choose_transparency(preference, window, cx);
                    })),
            );
        }
        group
    }

    fn accent_card(&self, available_width: f32, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme();
        let layers = theme::layers(cx);
        let dark = colors.mode.is_dark();
        let disabled = !self.preferences_loaded || self.preferences_closing;
        let highlighted = self.settings_nav.is_highlighted("settings-card-accent");
        let follow_highlighted = self
            .settings_nav
            .is_highlighted("settings-sub-accent-follow-os");
        let resolution = theme::accent_resolution(cx);
        let wrap_swatches = should_wrap_card_control(available_width, ACCENT_SWATCHES_WIDTH);

        let mut swatches = div()
            .id("settings-accent-swatches")
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(text(cx, "Accent color presets", "强调色预设"))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.));

        for preset in AccentPreset::ALL {
            let id = accent_swatch_id(preset);
            let label = accent_preset_label(preset, cx);
            let active = self.accent_preset == preset;
            let swatch_color = gpui_kit::rgb(theme::accent::swatch_rgb(preset, dark));
            let check_color = gpui_kit::rgb(theme::accent::preset_palette(preset, dark).on_primary);
            let fg = colors.foreground;
            let ring = colors.ring;
            let btn = Control::new(id)
                .accessibility_label(label)
                .aria_toggled(if active {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .disabled(disabled)
                .tab_stop(!disabled)
                .w(px(28.))
                .h(px(28.))
                .p(px(2.))
                .rounded(px(theme::PILL_RADIUS))
                .border_2()
                .border_color(if active {
                    fg
                } else {
                    gpui_kit::transparent_black()
                })
                .shadow_none()
                .focus_visible(move |s| s.border_color(ring))
                .when(disabled, |el| el.opacity(0.45))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .size_full()
                        .rounded(px(theme::PILL_RADIUS))
                        .bg(swatch_color)
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(active, |el| {
                            el.child(
                                Icon::new(IconName::Check)
                                    .size(px(14.))
                                    .text_color(check_color),
                            )
                        }),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.choose_accent_preset(preset, window, cx);
                }));
            swatches = swatches.child(
                div()
                    .id(SharedString::from(format!("{id}-tip")))
                    .tooltip(flat_tooltip::flat(label))
                    .child(btn),
            );
        }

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
                    .child(text(cx, "Accent color", "强调色")),
            )
            .child(
                div()
                    .text_size(theme::text_size(theme::META_SIZE))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(colors.muted_foreground)
                    .child(text(
                        cx,
                        "Pick a curated accent preset verified across Light, Dark, and OLED surfaces.",
                        "选择经浅色、深色与 OLED 表面对比度验证的精选强调色预设。",
                    )),
            );

        let leading = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(16.))
            .child(
                Icon::new(IconName::Palette)
                    .size(px(CARD_ICON_SIZE))
                    .text_color(colors.secondary_foreground),
            )
            .child(copy);

        let header_body = if wrap_swatches {
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(leading)
                .child(div().pl(px(34.)).child(swatches))
        } else {
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .child(leading)
                .child(div().flex_shrink_0().child(swatches))
        };

        let follow_os = self.accent_follow_os;
        let follow_entity = cx.entity();
        let follow_row = expander_sub_row(
            "settings-sub-accent-follow-os",
            text(cx, "Follow OS accent", "跟随系统强调色"),
            Some(
                text(
                    cx,
                    "Read the system accent color and fall back automatically if WCAG AA contrast fails.",
                    "读取系统强调色；若未通过 WCAG AA 对比度守卫则自动回退到当前预设。",
                )
                .into(),
            ),
            should_wrap_card_control(available_width - SUB_ROW_INDENT, 56.),
            follow_highlighted,
            flat_switch(
                "settings-accent-follow-os",
                text(cx, "Follow OS accent", "跟随系统强调色"),
                follow_os,
                disabled,
                move |window, cx| {
                    follow_entity.update(cx, |this, cx| {
                        this.choose_accent_follow_os(!follow_os, window, cx);
                    });
                },
                cx,
            ),
            cx,
        );

        let border = if highlighted {
            colors.primary
        } else {
            layers.sheet_edge.color()
        };
        let bg = if highlighted {
            layers.card_hover.color()
        } else {
            layers.card_bg.color()
        };

        let mut card = div()
            .id("settings-card-accent")
            .test_support()
            .w_full()
            .rounded(px(CARD_RADIUS))
            .border_1()
            .border_color(border)
            .bg(bg)
            .shadow_none()
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .min_h(px(CARD_MIN_HEIGHT))
                    .px(px(16.))
                    .py(px(12.))
                    .flex()
                    .items_center()
                    .child(header_body),
            )
            .child(self.with_reveal("settings-sub-accent-follow-os", follow_row));

        if let Some(notice) = accent_guard_notice(resolution.status, cx) {
            card = card.child(
                div()
                    .w_full()
                    .min_h(px(SUB_ROW_MIN_HEIGHT))
                    .pl(px(SUB_ROW_INDENT))
                    .pr(px(16.))
                    .py(px(10.))
                    .border_t_1()
                    .border_color(layers.divider.color())
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .id("settings-accent-guard-status")
                            .test_support()
                            .role(gpui_kit::Role::Status)
                            .aria_label(notice.clone())
                            .text_size(theme::text_size(theme::META_SIZE))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(colors.warning)
                            .child(notice),
                    ),
            );
        }

        self.with_reveal("settings-card-accent", card.into_any_element())
    }

    #[allow(clippy::too_many_arguments)]
    fn font_expander_card(
        &self,
        slot: FontSlot,
        card_id: &'static str,
        header_id: &'static str,
        expander_key: &'static str,
        icon: IconName,
        picker_id: &'static str,
        preview_id: &'static str,
        title: &'static str,
        description: &'static str,
        size: u8,
        range: std::ops::RangeInclusive<u8>,
        available_width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let expanded = self.settings_nav.is_expanded(expander_key);
        let family = slot.family(&self.typography);
        let missing_family = family
            .filter(|name| !cx.global::<theme::FontCatalog>().0.contains(name))
            .cloned();

        let header_controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(theme::CONTROL_GAP))
            .child(self.font_picker(slot, picker_id, title, cx))
            .child(self.font_size_control(slot, size, range, cx))
            .into_any_element();

        let layers = theme::layers(cx);
        let colors = cx.theme();
        let mut sub_rows: Vec<AnyElement> = Vec::new();

        if let Some(missing) = missing_family {
            let warn = format!(
                "{}: {missing}",
                text(
                    cx,
                    "Font unavailable on this machine; using system default",
                    "本机未安装该字体，已回退到系统默认",
                )
            );
            sub_rows.push(
                div()
                    .id(SharedString::from(format!("{picker_id}-missing")))
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(warn.clone())
                    .w_full()
                    .min_h(px(SUB_ROW_MIN_HEIGHT))
                    .pl(px(SUB_ROW_INDENT))
                    .pr(px(16.))
                    .py(px(10.))
                    .border_t_1()
                    .border_color(layers.divider.color())
                    .flex()
                    .items_center()
                    .text_size(theme::text_size(theme::META_SIZE))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(colors.warning)
                    .child(warn)
                    .into_any_element(),
            );
        }

        let preview_highlighted = self.settings_nav.is_highlighted(preview_id);
        let preview_body = if slot == FontSlot::Ui {
            div()
                .font(theme::body_font(cx))
                .text_size(colors.font_size)
                .font_weight(FontWeight::NORMAL)
                .text_color(colors.foreground)
                .child(text(
                    cx,
                    "A readable workbench · 中文 / English · 0123456789",
                    "清晰的工作台 · 中文 / English · 0123456789",
                ))
        } else {
            div()
                .font_family(colors.mono_font_family.clone())
                .text_size(colors.mono_font_size)
                .font_weight(FontWeight::NORMAL)
                .text_color(colors.foreground)
                .child("ccr status --platform claude\n0123456789  il1  O0  {} [] =>")
        };

        let preview_row = div()
            .id(preview_id)
            .test_support()
            .w_full()
            .min_h(px(SUB_ROW_MIN_HEIGHT))
            .pl(px(SUB_ROW_INDENT))
            .pr(px(16.))
            .py(px(12.))
            .border_t_1()
            .border_color(if preview_highlighted {
                colors.primary
            } else {
                layers.divider.color()
            })
            .when(preview_highlighted, |el| {
                el.bg(layers.nav_selection.color())
            })
            .child(
                div()
                    .w_full()
                    .p(px(12.))
                    .rounded(px(theme::INPUT_RADIUS))
                    .bg(layers.well.color())
                    .child(preview_body),
            )
            .into_any_element();
        sub_rows.push(self.with_reveal(preview_id, preview_row));

        let shell_entity = cx.entity();
        let card = expander_card(
            ExpanderCardProps {
                id: card_id,
                header_id,
                icon,
                title: title.into(),
                description: Some(description.into()),
                expanded,
                wrap_header_control: should_wrap_card_control(
                    available_width,
                    FONT_HEADER_CONTROL_WIDTH,
                ),
                highlighted: self.settings_nav.is_highlighted(card_id),
            },
            Some(header_controls),
            sub_rows,
            move |_, cx| {
                shell_entity.update(cx, |this, cx| {
                    this.settings_nav.toggle_expander(expander_key);
                    cx.notify();
                });
            },
            cx,
        );
        self.with_reveal(card_id, card)
    }

    fn fonts_reset_card(&self, available_width: f32, cx: &mut Context<Self>) -> AnyElement {
        let disabled = !self.preferences_loaded || self.preferences_closing;
        let reset_btn = semantics::button(
            Button::new("settings-fonts-reset")
                .label(text(cx, "Reset fonts and sizes", "恢复默认字体与字号"))
                .outline()
                .on_click(cx.listener(|this, _, window, cx| {
                    let mut value = this.preference_snapshot(cx);
                    value.typography = Default::default();
                    this.save_preferences(value, window, cx);
                })),
            disabled,
            false,
            cx,
        );
        let card = setting_card(
            SettingCardProps {
                id: "settings-card-fonts-reset",
                icon: IconName::RotateCcw,
                title: text(cx, "Reset fonts and sizes", "恢复默认字体与字号").into(),
                description: Some(
                    text(
                        cx,
                        "Fonts are read from this machine. Restore default UI and code fonts and sizes.",
                        "字体来自本机。将界面字体、代码字体与字号恢复为默认值。",
                    )
                    .into(),
                ),
                wrap_control: should_wrap_card_control(available_width, FONTS_RESET_BUTTON_WIDTH),
                highlighted: self
                    .settings_nav
                    .is_highlighted("settings-card-fonts-reset"),
            },
            reset_btn,
            cx,
        );
        self.with_reveal("settings-card-fonts-reset", card)
    }

    fn language_card(&self, available_width: f32, cx: &mut Context<Self>) -> AnyElement {
        let disabled = !self.preferences_loaded || self.preferences_closing;
        let options = vec![
            DropdownOption::new("language-en", "English"),
            DropdownOption::new("language-zh", "中文"),
        ];
        let selected = match *cx.global::<Language>() {
            Language::English => 0,
            Language::Chinese => 1,
        };
        let dropdown = flat_dropdown(
            self,
            "settings-language-select",
            text(cx, "Language", "语言"),
            DROPDOWN_DEFAULT_WIDTH,
            options,
            selected,
            disabled,
            DropdownHandlers {
                state: |this| &this.settings_nav.appearance.language_dd,
                state_mut: |this| &mut this.settings_nav.appearance.language_dd,
                on_select: Box::new(|this, idx, window, cx| {
                    let language = if idx == 1 {
                        Language::Chinese
                    } else {
                        Language::English
                    };
                    this.save_preferences(
                        DesktopPreferences {
                            language,
                            ..this.preference_snapshot(cx)
                        },
                        window,
                        cx,
                    );
                }),
                on_before_open: Some(Box::new(|this, window, cx| {
                    this.close_appearance_menus(window, cx);
                })),
            },
            cx,
        );
        let card = setting_card(
            SettingCardProps {
                id: "settings-card-language",
                icon: IconName::Globe,
                title: text(cx, "Language", "语言").into(),
                description: Some(
                    text(
                        cx,
                        "Choose the display language for navigation, controls, and status text.",
                        "选择导航、控件与状态提示的界面显示语言。",
                    )
                    .into(),
                ),
                wrap_control: should_wrap_card_control(available_width, DROPDOWN_DEFAULT_WIDTH),
                highlighted: self.settings_nav.is_highlighted("settings-card-language"),
            },
            dropdown,
            cx,
        );
        self.with_reveal("settings-card-language", card)
    }

    fn font_size_control(
        &self,
        slot: FontSlot,
        size: u8,
        range: std::ops::RangeInclusive<u8>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut controls = div()
            .id(if slot == FontSlot::Ui {
                "settings-ui-size-controls"
            } else {
                "settings-mono-size-controls"
            })
            .role(gpui_kit::Role::Group)
            .aria_label(if slot == FontSlot::Ui {
                text(cx, "Interface font size", "界面字号")
            } else {
                text(cx, "Code font size", "等宽字号")
            })
            .flex()
            .items_center()
            .gap(px(theme::CONTROL_GAP));
        for (increase, id) in [
            (
                false,
                if slot == FontSlot::Ui {
                    "settings-ui-smaller"
                } else {
                    "settings-mono-smaller"
                },
            ),
            (
                true,
                if slot == FontSlot::Ui {
                    "settings-ui-larger"
                } else {
                    "settings-mono-larger"
                },
            ),
        ] {
            let disabled = !self.preferences_loaded
                || self.preferences_closing
                || if increase {
                    size == *range.end()
                } else {
                    size == *range.start()
                };
            controls = controls.child(
                Control::new(id)
                    .disabled(disabled)
                    .a11y_synthetic_children(move |tree| {
                        if disabled {
                            tree.parent_node().set_disabled();
                        } else {
                            tree.parent_node().clear_disabled();
                        }
                    })
                    .accessibility_label(if increase {
                        text(cx, "Increase font size", "增大字号")
                    } else {
                        text(cx, "Decrease font size", "减小字号")
                    })
                    .w(px(32.))
                    .h(px(32.))
                    .rounded(px(theme::PILL_RADIUS))
                    .border_1()
                    .border_color(cx.theme().input)
                    .flex()
                    .items_center()
                    .justify_center()
                    .focus_visible(|style| style.border_color(cx.theme().ring))
                    .child(
                        Icon::new(if increase {
                            IconName::Plus
                        } else {
                            IconName::Minus
                        })
                        .size(px(14.)),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let mut value = this.preference_snapshot(cx);
                        let current = if slot == FontSlot::Ui {
                            &mut value.typography.ui_size
                        } else {
                            &mut value.typography.mono_size
                        };
                        *current = (if increase {
                            current.saturating_add(1)
                        } else {
                            current.saturating_sub(1)
                        })
                        .clamp(if slot == FontSlot::Ui { 12 } else { 11 }, 20);
                        this.save_preferences(value, window, cx);
                    })),
            );
            if !increase {
                controls = controls.child(
                    div()
                        .id(if slot == FontSlot::Ui {
                            "settings-ui-size"
                        } else {
                            "settings-mono-size"
                        })
                        .test_support()
                        .role(gpui_kit::Role::Label)
                        .aria_label(format!("{size} px"))
                        .aria_value(format!("{size}"))
                        .font_weight(FontWeight::NORMAL)
                        .child(format!("{size} px")),
                );
            }
        }
        controls
    }
}

fn backdrop_option(choice: BackdropPreference, cx: &App) -> DropdownOption {
    match choice {
        BackdropPreference::Mica => DropdownOption::new("backdrop-mica", "Mica"),
        BackdropPreference::MicaAlt => DropdownOption::new("backdrop-mica-alt", "Mica Alt"),
        BackdropPreference::Acrylic => DropdownOption::new("backdrop-acrylic", "Acrylic"),
        BackdropPreference::Vibrancy => DropdownOption::new(
            "backdrop-vibrancy",
            text(cx, "Vibrancy", "磨砂（Vibrancy）"),
        ),
        BackdropPreference::Solid => {
            DropdownOption::new("backdrop-solid", text(cx, "Solid", "实色"))
        }
    }
}

fn backdrop_card_description(
    tier: OsTier,
    decision: Option<MaterialDecision>,
    oled_active: bool,
    cx: &App,
) -> String {
    if oled_active {
        return text(
            cx,
            "OLED Pure Black automatically uses solid pure black while preserving your backdrop choice.",
            "OLED 纯黑主题会自动使用纯黑实色窗口，并保留你原本的材质选择。",
        )
        .to_owned();
    }
    // 任意系统条件强制覆盖为实色时（高对比度、禁用 DirectComposition、系统透明关闭等），
    // 直接在折叠态卡片副标题诚实提示原因，无需展开才能看到。
    if decision.is_some_and(|d| {
        !d.uses_translucent_tokens
            && (d.reason.overrides_preference()
                || matches!(
                    d.reason,
                    MaterialReason::SystemTransparencyOff
                        | MaterialReason::SystemTransparencyUnknown
                ))
    }) {
        return transparency_status(decision, cx);
    }
    match tier {
        OsTier::Windows11 => text(
            cx,
            "Choose Mica, Mica Alt, Acrylic, or Solid. Expand for live status and options.",
            "选择 Mica、Mica Alt、Acrylic 或实色。展开查看实时状态与附加选项。",
        ),
        OsTier::Windows10 => text(
            cx,
            "Windows 10 defaults to Solid; Acrylic is opt-in (main window only; menus and popups stay opaque; Mica requires Windows 11).",
            "Windows 10 默认使用实色，可按需开启 Acrylic（仅作用于主窗口，弹层与菜单保持不透明；Mica 需要 Windows 11）。",
        ),
        OsTier::MacOs => text(
            cx,
            "Choose macOS Vibrancy or Solid. Falls back to Solid under Reduce Transparency or Increase Contrast.",
            "选择 macOS 磨砂（Vibrancy）或实色背景。开启减弱透明度或增强对比度时自动回退实色。",
        ),
        OsTier::WindowsLegacy => text(
            cx,
            "This Windows version uses a solid window background only (native backdrop requires Windows 10 1809+).",
            "当前 Windows 版本仅支持实色窗口背景（原生材质需要 Windows 10 1809 及以上）。",
        ),
        OsTier::Linux | OsTier::Other => text(
            cx,
            "This operating system uses a solid window background only.",
            "当前操作系统仅使用实色窗口背景。",
        ),
    }
    .to_owned()
}

fn accent_swatch_id(preset: AccentPreset) -> &'static str {
    match preset {
        AccentPreset::Default => "accent-default",
        AccentPreset::Terracotta => "accent-terracotta",
        AccentPreset::Emerald => "accent-emerald",
        AccentPreset::Violet => "accent-violet",
        AccentPreset::Rose => "accent-rose",
        AccentPreset::Graphite => "accent-graphite",
    }
}

pub(super) fn accent_preset_label(preset: AccentPreset, cx: &App) -> &'static str {
    match preset {
        AccentPreset::Default => text(cx, "CCR Blue (Default)", "CCR 蓝（默认）"),
        AccentPreset::Terracotta => text(cx, "Terracotta", "陶土橙"),
        AccentPreset::Emerald => text(cx, "Emerald", "翡翠绿"),
        AccentPreset::Violet => text(cx, "Violet", "紫罗兰"),
        AccentPreset::Rose => text(cx, "Rose", "玫瑰红"),
        AccentPreset::Graphite => text(cx, "Graphite", "石墨灰"),
    }
}

fn accent_guard_notice(status: AccentGuardStatus, cx: &App) -> Option<String> {
    match status {
        AccentGuardStatus::ActivePreset(_) | AccentGuardStatus::ActiveOsAccent { .. } => None,
        AccentGuardStatus::FallbackUnavailable { preset } => Some(format!(
            "{} ({})",
            text(
                cx,
                "OS accent is unavailable on this host; keeping curated preset",
                "当前系统未提供可读的强调色，已回退为精选预设",
            ),
            accent_preset_label(preset, cx),
        )),
        AccentGuardStatus::FallbackContrastRejected {
            preset,
            min_ratio_hundredths,
            ..
        } => {
            let ratio = f64::from(min_ratio_hundredths) / 100.;
            Some(format!(
                "{} ({ratio:.2}:1 < 4.50:1) — {}",
                text(
                    cx,
                    "OS accent failed WCAG AA contrast; keeping curated preset",
                    "系统强调色未通过 WCAG AA 对比度检查，已回退为精选预设",
                ),
                accent_preset_label(preset, cx),
            ))
        }
    }
}

/// 当前实际材质及原因；系统条件强制实色时说明原因，不把用户的选择说成已生效。
pub(super) fn transparency_status(decision: Option<MaterialDecision>, cx: &App) -> String {
    let solid = text(cx, "Current: solid background.", "当前：实色背景。");
    let Some(decision) = decision else {
        return solid.to_owned();
    };
    if decision.uses_translucent_tokens {
        return match decision.plan {
            material::MaterialPlan::Mica => text(cx, "Current: Mica.", "当前：Mica 材质。"),
            material::MaterialPlan::MicaAlt => {
                text(cx, "Current: Mica Alt.", "当前：Mica Alt 材质。")
            }
            material::MaterialPlan::Acrylic => {
                text(cx, "Current: Acrylic.", "当前：Acrylic 材质。")
            }
            material::MaterialPlan::Vibrancy => {
                text(cx, "Current: Vibrancy.", "当前：Vibrancy 磨砂材质。")
            }
            material::MaterialPlan::Opaque | material::MaterialPlan::SolidInstantMica => solid,
        }
        .to_owned();
    }
    let reason = decision.reason;
    match reason_detail(reason) {
        Some((en, zh)) if reason.overrides_preference() => format!(
            "{solid} {}{}{}",
            text(cx, "Transparency is unavailable: ", "透明效果不可用："),
            text(cx, en, zh),
            text(
                cx,
                ". Your choice applies when transparency becomes available.",
                "。条件满足后按你的选择生效。",
            )
        ),
        Some((en, zh)) => format!("{solid} {}", text(cx, en, zh)),
        None => solid.to_owned(),
    }
}

pub(super) fn reason_detail(reason: MaterialReason) -> Option<(&'static str, &'static str)> {
    Some(match reason {
        MaterialReason::AppOn
        | MaterialReason::AppMica
        | MaterialReason::AppMicaAlt
        | MaterialReason::AppAcrylic
        | MaterialReason::AppVibrancy
        | MaterialReason::SystemTransparencyOn
        | MaterialReason::AppOff
        | MaterialReason::AppSolid
        | MaterialReason::AppSolidClearType
        | MaterialReason::IncompatibleBackdropFallback => {
            return None;
        }
        MaterialReason::SystemTransparencyOff => (
            "Windows transparency effects are off.",
            "Windows 透明效果已关闭。",
        ),
        MaterialReason::SystemTransparencyUnknown => (
            "The system transparency effects setting could not be read.",
            "无法读取系统透明效果设置。",
        ),
        MaterialReason::ReduceTransparency => (
            "system Reduce Transparency is enabled",
            "系统已开启减弱透明度",
        ),
        MaterialReason::OledPureBlack => (
            "OLED Pure Black keeps the window solid black",
            "OLED 纯黑主题固定使用纯黑实色窗口",
        ),
        MaterialReason::NotSupportedOs => (
            "this operating system uses solid windows only",
            "当前操作系统仅使用实色窗口",
        ),
        MaterialReason::BuildUnknown => (
            "the Windows version could not be read",
            "无法读取 Windows 版本",
        ),
        MaterialReason::BuildBelowBackdrop => (
            "native backdrop requires Windows 10 1809 (build 17763) or later",
            "原生材质需要 Windows 10 1809（版本 17763）或更高版本",
        ),
        MaterialReason::HighContrastUnknown => (
            "the high contrast setting could not be read",
            "无法读取高对比度设置",
        ),
        MaterialReason::HighContrast => ("high contrast is on", "高对比度已开启"),
        MaterialReason::DirectCompositionDisabled => (
            "DirectComposition is disabled (GPUI_DISABLE_DIRECT_COMPOSITION)",
            "DirectComposition 已禁用（GPUI_DISABLE_DIRECT_COMPOSITION）",
        ),
        MaterialReason::DiagnosticsSkipMaterial => (
            "frame diagnostics skip the window material",
            "帧诊断已跳过窗口材质",
        ),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::material::{MaterialPlan, PlatformKind, SystemConditions};
    use crate::runtime::{Services, profiles::tests::fixture};
    use ccr_app::runtime::RuntimeOwner;
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{
        AppContext, Bounds, Entity, InputEvent, TestAppContext, WindowBounds, WindowOptions, point,
        size,
    };

    fn win11_system() -> SystemConditions {
        SystemConditions {
            platform: PlatformKind::Windows,
            os_build: Some(26100),
            high_contrast: Some(false),
            direct_composition_disabled: false,
            transparency_effects: Some(true),
            reduce_transparency: Some(false),
            reduce_motion: Some(false),
        }
    }

    fn win10_system() -> SystemConditions {
        SystemConditions {
            os_build: Some(19045),
            ..win11_system()
        }
    }

    fn open_appearance_shell(
        cx: &mut TestAppContext,
        system: SystemConditions,
        prefs: DesktopPreferences,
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
            material::use_fixed_system(system, cx);
            material::prepare(prefs.material_request(), cx);
            cx.set_global(theme::FontCatalog(vec![
                "Fixture Mono".into(),
                "Fixture UI".into(),
            ]));
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(1280.), px(900.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    cx.new(|cx| {
                        Shell::new_with_preferences(
                            Services::new(owner.handle(), source),
                            Ok(prefs),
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
    fn theme_dropdown_switches_to_oled_pure_black_and_preserves_backdrop(cx: &mut TestAppContext) {
        let (handle, _shell, _root, owner) =
            open_appearance_shell(cx, win11_system(), DesktopPreferences::default());
        cx.update_window(handle, |_, window, cx| {
            // 1. 先选中 Mica Alt，作为待保留的原材质偏好。
            window.click("settings-backdrop-select", cx);
            window.render_frame(cx);
            window.click("backdrop-mica-alt", cx);
            window.render_frame(cx);
            assert_eq!(
                material::request(cx).backdrop,
                Some(BackdropPreference::MicaAlt)
            );
            assert_eq!(material::plan(cx), MaterialPlan::MicaAlt);

            // 2. 通过主题下拉切到 OLED 纯黑：验证 ColorScheme::Oled、纯黑不透明与材质保留。
            window.click("settings-theme-select", cx);
            window.render_frame(cx);
            assert!(window.try_find("theme-system").is_some());
            assert!(window.try_find("theme-light").is_some());
            assert!(window.try_find("theme-dark").is_some());
            assert!(window.try_find("theme-black").is_some());
            window.click("theme-black", cx);
            window.render_frame(cx);

            assert_eq!(theme::color_scheme(cx), theme::ColorScheme::Oled);
            let layers = theme::layers(cx);
            assert_eq!(layers.window_bg, theme::Tint::solid(0x000000));
            let state = material::state(cx).unwrap();
            assert_eq!(state.decision.plan, MaterialPlan::Opaque);
            assert_eq!(state.decision.reason, MaterialReason::OledPureBlack);
            assert_eq!(state.request.backdrop, Some(BackdropPreference::MicaAlt));

            // 展开背景材质卡确认状态行诚实报出 OLED 强制纯黑。
            window.click("settings-card-backdrop-header", cx);
            window.render_frame(cx);
            let status = window
                .find("settings-transparency-status")
                .label()
                .unwrap_or_default()
                .to_owned();
            assert!(
                status.contains("OLED Pure Black"),
                "unexpected status: {status:?}"
            );

            // 3. 切回 Dark 后，保留的 Mica Alt 材质自动恢复生效。
            window.click("settings-theme-select", cx);
            window.render_frame(cx);
            window.click("theme-dark", cx);
            window.render_frame(cx);
            assert_eq!(theme::color_scheme(cx), theme::ColorScheme::Dark);
            assert_eq!(material::plan(cx), MaterialPlan::MicaAlt);

            window.remove_window();
        })
        .unwrap();
        owner.shutdown();
    }

    #[gpui_kit::test]
    fn backdrop_options_stratify_strictly_by_os_tier(cx: &mut TestAppContext) {
        // 1. Windows 11: 4 options + Solid ClearType switch.
        let (h11, _s11, _r11, owner11) =
            open_appearance_shell(cx, win11_system(), DesktopPreferences::default());
        cx.update_window(h11, |_, window, cx| {
            window.click("settings-backdrop-select", cx);
            window.render_frame(cx);
            for id in [
                "backdrop-mica",
                "backdrop-mica-alt",
                "backdrop-acrylic",
                "backdrop-solid",
            ] {
                assert!(window.try_find(id).is_some(), "Win11 missing {id}");
            }
            assert!(window.try_find("backdrop-vibrancy").is_none());
            window.click("backdrop-solid", cx);
            window.render_frame(cx);
            window.click("settings-card-backdrop-header", cx);
            window.render_frame(cx);
            assert!(window.try_find("settings-sub-cleartype").is_some());
            window.click("settings-solid-cleartype", cx);
            window.render_frame(cx);
            assert!(material::request(cx).solid_cleartype);
            assert_eq!(material::plan(cx), MaterialPlan::Opaque);
            assert_eq!(
                material::state(cx).unwrap().decision.reason,
                MaterialReason::AppSolidClearType
            );
            window.remove_window();
        })
        .unwrap();
        owner11.shutdown();

        // 2. Windows 10: ONLY Solid & Acrylic (no Mica / Mica Alt).
        let (h10, _s10, _r10, owner10) =
            open_appearance_shell(cx, win10_system(), DesktopPreferences::default());
        cx.update_window(h10, |_, window, cx| {
            window.click("settings-backdrop-select", cx);
            window.render_frame(cx);
            assert!(window.try_find("backdrop-solid").is_some());
            assert!(window.try_find("backdrop-acrylic").is_some());
            assert!(window.try_find("backdrop-mica").is_none());
            assert!(window.try_find("backdrop-mica-alt").is_none());
            assert!(window.try_find("backdrop-vibrancy").is_none());
            window.remove_window();
        })
        .unwrap();
        owner10.shutdown();

        // 3. macOS: ONLY Vibrancy & Solid; Reduce Transparency fallback notice is honest.
        let (hmac, _smac, _rmac, owner_mac) = open_appearance_shell(
            cx,
            SystemConditions::macos(Some(false), Some(true), Some(false)),
            DesktopPreferences::default(),
        );
        cx.update_window(hmac, |_, window, cx| {
            window.click("settings-backdrop-select", cx);
            window.render_frame(cx);
            assert!(window.try_find("backdrop-vibrancy").is_some());
            assert!(window.try_find("backdrop-solid").is_some());
            assert!(window.try_find("backdrop-mica").is_none());
            assert!(window.try_find("backdrop-acrylic").is_none());
            window.press("escape", cx);
            window.render_frame(cx);
            window.click("settings-card-backdrop-header", cx);
            window.render_frame(cx);
            let status = window
                .find("settings-transparency-status")
                .label()
                .unwrap_or_default()
                .to_owned();
            assert!(
                status.contains("Reduce Transparency"),
                "macOS Reduce Transparency must report override: {status:?}"
            );
            window.remove_window();
        })
        .unwrap();
        owner_mac.shutdown();

        // 4. Linux: hides dropdown selector and shows honest read-only Solid badge.
        let (hlin, _slin, _rlin, owner_lin) =
            open_appearance_shell(cx, SystemConditions::linux(), DesktopPreferences::default());
        cx.update_window(hlin, |_, window, _cx| {
            assert!(window.try_find("settings-backdrop-select").is_none());
            assert_eq!(
                window.find("settings-backdrop-readonly").label(),
                Some("Solid")
            );
            window.remove_window();
        })
        .unwrap();
        owner_lin.shutdown();
    }

    #[gpui_kit::test]
    fn accent_presets_and_follow_os_contrast_guard_work(cx: &mut TestAppContext) {
        let prefs = DesktopPreferences {
            theme: Preference::Light,
            ..Default::default()
        };
        let (handle, shell, _root, owner) = open_appearance_shell(cx, win11_system(), prefs);
        cx.update_window(handle, |_, window, cx| {
            // 1. 点击精选预设 Emerald，生效且无回退警告。
            window.click("accent-emerald", cx);
            window.render_frame(cx);
            assert_eq!(window.find("accent-emerald").checked(), Some(true));
            assert_eq!(
                theme::accent_resolution(cx).status,
                AccentGuardStatus::ActivePreset(AccentPreset::Emerald)
            );
            assert!(window.try_find("settings-accent-guard-status").is_none());

            // 2. 注入高对比度系统蓝 + 开启跟随系统强调色 -> 接受系统色且无回退警告。
            theme::accent::use_fixed_os_accent(Some(0x1f6cb0), cx);
            window.click("settings-accent-follow-os", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find("settings-accent-follow-os").checked(),
                Some(true)
            );
            assert_eq!(
                theme::accent_resolution(cx).status,
                AccentGuardStatus::ActiveOsAccent { rgb: 0x1f6cb0 }
            );
            assert!(window.try_find("settings-accent-guard-status").is_none());

            // 3. 注入浅色背景下不达标的浅黄 -> 自动回退到 Emerald 并展示对比度警告。
            theme::accent::use_fixed_os_accent(Some(0xffe066), cx);
            shell.update(cx, |this, cx| this.requery_material(window, cx));
            window.render_frame(cx);
            assert!(matches!(
                theme::accent_resolution(cx).status,
                AccentGuardStatus::FallbackContrastRejected {
                    preset: AccentPreset::Emerald,
                    os_rgb: 0xffe066,
                    ..
                }
            ));
            let notice = window
                .find("settings-accent-guard-status")
                .label()
                .unwrap_or_default()
                .to_owned();
            assert!(
                notice.contains("WCAG AA") && notice.contains("Emerald"),
                "expected WCAG AA fallback notice, got {notice:?}"
            );

            // 4. 系统色不可用 -> FallbackUnavailable 并展示说明。
            theme::accent::use_fixed_os_accent(None, cx);
            shell.update(cx, |this, cx| this.requery_material(window, cx));
            window.render_frame(cx);
            assert_eq!(
                theme::accent_resolution(cx).status,
                AccentGuardStatus::FallbackUnavailable {
                    preset: AccentPreset::Emerald
                }
            );
            let unavail = window
                .find("settings-accent-guard-status")
                .label()
                .unwrap_or_default()
                .to_owned();
            assert!(
                unavail.contains("unavailable") && unavail.contains("Emerald"),
                "expected unavailable notice, got {unavail:?}"
            );

            window.remove_window();
        })
        .unwrap();
        owner.shutdown();
    }

    fn click_header_title(
        window: &mut gpui_kit::Window,
        header_id: &'static str,
        cx: &mut gpui_kit::App,
    ) {
        let bounds = window.find(header_id).bounds();
        let pos = point(bounds.left() + px(48.), bounds.center().y);
        window.dispatch_event(
            gpui_kit::MouseDownEvent {
                position: pos,
                button: gpui_kit::MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(
            gpui_kit::MouseUpEvent {
                position: pos,
                button: gpui_kit::MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
    }

    #[gpui_kit::test]
    fn font_expander_header_toggles_preview_while_header_controls_stay_isolated(
        cx: &mut TestAppContext,
    ) {
        let (handle, shell, _root, owner) =
            open_appearance_shell(cx, win11_system(), DesktopPreferences::default());
        cx.update_window(handle, |_, window, cx| {
            // 初始收起：预览隐藏。
            assert!(!shell.read(cx).settings_nav.is_expanded(EXPANDER_UI_FONT));
            assert!(window.try_find("settings-ui-preview").is_none());
            assert!(window.try_find("settings-mono-preview").is_none());

            // 点击标题栏内的字号加号与字体选择器不应意外展开预览。
            window.click("settings-ui-larger", cx);
            window.render_frame(cx);
            assert_eq!(window.find("settings-ui-size").value(), Some("15"));
            assert!(!shell.read(cx).settings_nav.is_expanded(EXPANDER_UI_FONT));
            assert!(window.try_find("settings-ui-preview").is_none());

            window.click("settings-ui-font", cx);
            window.render_frame(cx);
            assert!(window.try_find("settings-ui-font-menu").is_some());
            assert!(!shell.read(cx).settings_nav.is_expanded(EXPANDER_UI_FONT));
            window.press("escape", cx);
            window.render_frame(cx);

            // 点击整行标题区（避开右侧控件）展开实时预览。
            click_header_title(window, "settings-card-ui-font-header", cx);
            window.render_frame(cx);
            assert!(shell.read(cx).settings_nav.is_expanded(EXPANDER_UI_FONT));
            assert!(window.try_find("settings-ui-preview").is_some());

            // 展开状态下点击字号减号不应折叠预览。
            window.click("settings-ui-smaller", cx);
            window.render_frame(cx);
            assert_eq!(window.find("settings-ui-size").value(), Some("14"));
            assert!(shell.read(cx).settings_nav.is_expanded(EXPANDER_UI_FONT));
            assert!(window.try_find("settings-ui-preview").is_some());

            // 再次点击整行标题区折叠。
            click_header_title(window, "settings-card-ui-font-header", cx);
            window.render_frame(cx);
            assert!(!shell.read(cx).settings_nav.is_expanded(EXPANDER_UI_FONT));
            assert!(window.try_find("settings-ui-preview").is_none());

            window.remove_window();
        })
        .unwrap();
        owner.shutdown();
    }
}
