//! Appearance Settings tab (search entries + controls; cardized in #355).

use super::controls::{
    DropdownState, ExpanderCardProps, expander_card, expander_sub_row, flat_switch,
};
use super::search::SearchEntry;
use crate::{
    locales::{Language, text},
    material::{self, MaterialDecision, MaterialReason, TransparencyPreference},
    runtime::preferences::{DesktopPreferences, SettingsTab as Section},
    shell::{Shell, font_picker::FontSlot, semantics},
    theme::{self, Preference},
};
use gpui_kit::{
    App, Context, Div, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled,
    assets::IconName,
    base::{Button as Control, TestSupportExt},
    component::{
        ActiveTheme, Icon,
        button::{Button, ButtonVariants},
    },
    div, px,
};

/// Expander keys owned by the Appearance tab.
pub const EXPANDER_BACKDROP: &str = "expander-backdrop";
pub const EXPANDER_UI_FONT: &str = "expander-ui-font";
pub const EXPANDER_MONO_FONT: &str = "expander-mono-font";

/// Dropdown states owned by the Appearance tab (used in #355 card refactor).
#[allow(dead_code)]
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

    pub(super) fn close_all(&mut self, window: &mut gpui_kit::Window, cx: &mut App) {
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
            title: text(cx, "Window backdrop", "窗口材质与透明效果"),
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
            keywords: "accent color preset terracotta emerald violet rose graphite follow os 强调色 主题色 跟随系统",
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
    pub(super) fn appearance_page(&self, _available_width: f32, cx: &mut Context<Self>) -> Div {
        let highlighted = |id: &str| self.settings_nav.is_highlighted(id);
        let backdrop_expanded = self.settings_nav.is_expanded(EXPANDER_BACKDROP);
        let solid_ct = material::request(cx).solid_cleartype;
        let disabled = !self.preferences_loaded || self.preferences_closing;
        let shell_entity = cx.entity();
        let ct_entity = cx.entity();

        let backdrop_expander = expander_card(
            ExpanderCardProps {
                id: "settings-card-backdrop",
                header_id: "settings-card-backdrop-header",
                icon: IconName::Layers,
                title: text(cx, "Window transparency", "窗口透明效果").into(),
                description: Some(
                    text(
                        cx,
                        "Mica lets the desktop color show through the window. Expand for ClearType solid option.",
                        "Mica 让桌面颜色透过窗口。展开可配置 ClearType 实色选项。",
                    )
                    .into(),
                ),
                expanded: backdrop_expanded,
                wrap_header_control: false,
                highlighted: highlighted("settings-card-backdrop"),
            },
            None,
            vec![
                div()
                    .w_full()
                    .children(self.settings_nav.scroll_reveal_marker("settings-sub-cleartype"))
                    .child(expander_sub_row(
                        "settings-sub-cleartype",
                        text(cx, "ClearType solid swap chain", "ClearType 实色文字渲染"),
                        Some(
                            text(
                                cx,
                                "Use an opaque swap chain when Solid is active on Windows 11.",
                                "在 Windows 11 实色模式下改用不透明交换链以启用 ClearType。",
                            )
                            .into(),
                        ),
                        false,
                        highlighted("settings-sub-cleartype"),
                        flat_switch(
                            "settings-solid-cleartype",
                            text(cx, "ClearType solid swap chain", "ClearType 实色文字渲染"),
                            solid_ct,
                            disabled,
                            move |window, cx| {
                                ct_entity.update(cx, |this, cx| {
                                    this.choose_solid_cleartype(!solid_ct, window, cx);
                                });
                            },
                            cx,
                        ),
                        cx,
                    ))
                    .into_any_element(),
            ],
            move |_, cx| {
                shell_entity.update(cx, |this, cx| {
                    this.settings_nav.toggle_expander(EXPANDER_BACKDROP);
                    cx.notify();
                });
            },
            cx,
        );

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(theme::SECTION_GAP))
            .child(
                div()
                    .id("settings-card-theme")
                    .test_support()
                    .when_highlight(highlighted("settings-card-theme"), cx)
                    .child(self.theme_choices(cx)),
            )
            .child(super::badge_heading(
                text(cx, "Fonts & sizes", "字体与字号"),
                cx,
            ))
            .child(self.typography_controls(cx))
            .child(super::badge_heading(text(cx, "Language", "语言"), cx))
            .child(
                div()
                    .id("settings-card-language")
                    .test_support()
                    .when_highlight(highlighted("settings-card-language"), cx)
                    .child(self.language_choices(cx)),
            )
            .child(backdrop_expander)
            .child(self.transparency_choices(cx))
    }

    fn typography_controls(&self, cx: &mut Context<Self>) -> Div {
        let mut content = div().flex().flex_col().gap(px(theme::SECTION_GAP));
        for (slot, id, card_id, en, zh, size, range) in [
            (
                FontSlot::Ui,
                "settings-ui-font",
                "settings-card-ui-font",
                "Interface font",
                "界面字体",
                self.typography.ui_size,
                12..=20,
            ),
            (
                FontSlot::Mono,
                "settings-mono-font",
                "settings-card-mono-font",
                "Code and monospace font",
                "等宽字体",
                self.typography.mono_size,
                11..=20,
            ),
        ] {
            let family = slot.family(&self.typography);
            let mut row = div()
                .id(card_id)
                .test_support()
                .when_highlight(self.settings_nav.is_highlighted(card_id), cx)
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(theme::CONTROL_GAP))
                .child(div().min_w(px(140.)).child(text(cx, en, zh)))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(theme::CONTROL_GAP))
                        .child(self.font_picker(slot, id, text(cx, en, zh), cx))
                        .child(self.font_size_control(slot, size, range, cx)),
                );
            if let Some(missing) =
                family.filter(|name| !cx.global::<theme::FontCatalog>().0.contains(name))
            {
                row = row.child(
                    div()
                        .text_size(theme::text_size(theme::META_SIZE))
                        .text_color(cx.theme().warning)
                        .child(format!(
                            "{}: {missing}",
                            text(
                                cx,
                                "Font unavailable; using system default",
                                "字体不可用，已回退到系统默认"
                            )
                        )),
                );
            }
            content = content.child(row);
            let preview_id = if slot == FontSlot::Ui {
                "settings-ui-preview"
            } else {
                "settings-mono-preview"
            };
            let preview = if slot == FontSlot::Ui {
                div()
                    .id(preview_id)
                    .test_support()
                    .font(theme::body_font(cx))
                    .text_size(cx.theme().font_size)
                    .child(text(
                        cx,
                        "A readable workbench · 中文 / English · 0123456789",
                        "清晰的工作台 · 中文 / English · 0123456789",
                    ))
            } else {
                div()
                    .id(preview_id)
                    .test_support()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_size(cx.theme().mono_font_size)
                    .child("ccr status --platform claude\n0123456789  il1  O0  {} [] =>")
            };
            content = content.child(
                preview
                    .when_highlight(self.settings_nav.is_highlighted(preview_id), cx)
                    .p(px(theme::SECTION_GAP))
                    .rounded(px(theme::INPUT_RADIUS))
                    .bg(cx.theme().muted),
            );
        }
        content
            .child(super::hint(
                text(
                    cx,
                    "Fonts are read from this machine. Code font selection is independent; preview its spacing before choosing.",
                    "字体来自本机。代码字体独立选择，请通过预览确认字符对齐。",
                ),
                cx,
            ))
            .child(super::choice_row().child(semantics::button(
                Button::new("settings-fonts-reset")
                    .label(text(cx, "Reset fonts and sizes", "恢复默认字体与字号"))
                    .ghost()
                    .on_click(cx.listener(|this, _, window, cx| {
                        let mut value = this.preference_snapshot(cx);
                        value.typography = Default::default();
                        this.save_preferences(value, window, cx);
                    })),
                !self.preferences_loaded || self.preferences_closing,
                false,
                cx,
            )))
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
                    .w(px(36.))
                    .h(px(36.))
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
                        .size(px(16.)),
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
                        .child(format!("{size} px")),
                );
            }
        }
        controls
    }

    fn theme_choices(&self, cx: &mut Context<Self>) -> Div {
        let mut row = super::choice_row();
        for (id, preference, icon, en, zh) in [
            (
                "theme-light",
                Preference::Light,
                IconName::Sun,
                "Light",
                "浅色",
            ),
            (
                "theme-dark",
                Preference::Dark,
                IconName::Moon,
                "Dark",
                "深色",
            ),
            (
                "theme-system",
                Preference::System,
                IconName::Settings,
                "System",
                "跟随系统",
            ),
        ] {
            row = row.child(
                self.option(id, text(cx, en, zh), self.preference == preference, cx)
                    .child(Icon::new(icon).size(px(16.)))
                    .child(text(cx, en, zh))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.choose_theme(preference, window, cx)
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(theme::CONTROL_GAP))
            .child(super::hint(
                text(
                    cx,
                    "Follow your system appearance or choose a fixed theme.",
                    "跟随系统明暗，或固定使用浅色或深色。",
                ),
                cx,
            ))
            .child(row)
    }

    fn transparency_choices(&self, cx: &mut Context<Self>) -> Div {
        let selected = material::preference(cx);
        let mut row = super::choice_row()
            .id("settings-transparency")
            .role(gpui_kit::Role::Group)
            .aria_label(text(cx, "Window transparency", "窗口透明效果"));
        for (id, preference, icon, en, zh) in [
            (
                "transparency-system",
                TransparencyPreference::FollowSystem,
                IconName::Settings,
                "System",
                "跟随系统",
            ),
            (
                "transparency-on",
                TransparencyPreference::On,
                IconName::Layers,
                "On",
                "开启",
            ),
            (
                "transparency-off",
                TransparencyPreference::Off,
                IconName::Square,
                "Off",
                "关闭",
            ),
        ] {
            row = row.child(
                self.option(id, text(cx, en, zh), selected == preference, cx)
                    .child(Icon::new(icon).size(px(16.)))
                    .child(text(cx, en, zh))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.choose_transparency(preference, window, cx)
                    })),
            );
        }
        let state = material::state(cx);
        let forced = state.is_some_and(|state| state.decision.reason.overrides_preference());
        let status = transparency_status(state.map(|state| state.decision), cx);
        div()
            .flex()
            .flex_col()
            .gap(px(theme::CONTROL_GAP))
            .child(row)
            .child(
                div()
                    .id("settings-transparency-status")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(status.clone())
                    .text_size(crate::theme::text_size(theme::META_SIZE))
                    .text_color(if forced {
                        cx.theme().warning
                    } else {
                        cx.theme().muted_foreground
                    })
                    .child(status),
            )
    }

    fn language_choices(&self, cx: &mut Context<Self>) -> Div {
        let mut row = super::choice_row();
        for (id, label, language) in [
            ("language-en", "English", Language::English),
            ("language-zh", "中文", Language::Chinese),
        ] {
            row = row.child(
                self.option(id, label, *cx.global::<Language>() == language, cx)
                    .child(label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.save_preferences(
                            DesktopPreferences {
                                language,
                                ..this.preference_snapshot(cx)
                            },
                            window,
                            cx,
                        )
                    })),
            );
        }
        row
    }
}

trait HighlightExt: Styled + Sized {
    fn when_highlight(self, active: bool, cx: &App) -> Self {
        if active {
            self.rounded(px(theme::INPUT_RADIUS))
                .border_1()
                .border_color(cx.theme().primary)
                .bg(theme::layers(cx).nav_selection.color())
                .p(px(4.))
        } else {
            self
        }
    }
}

impl<T: Styled> HighlightExt for T {}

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
