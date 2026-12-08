pub mod controls;

use super::{
    Destination, Lens, Shell,
    font_picker::{FontPickers, FontSlot},
    semantics,
};
use crate::{
    locales::{Language, text},
    material::{self, MaterialDecision, MaterialReason, TransparencyPreference},
    runtime::preferences::{DesktopPreferences, SettingsTab as Section},
    theme::{self, Preference},
};
use gpui_kit::{
    App, Context, Div, FocusHandle, FontWeight, Hsla, InteractiveElement, IntoElement,
    ParentElement, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Window,
    accesskit::Toggled,
    assets::IconName,
    base::{Button as Control, TestSupportExt},
    component::{
        ActiveTheme, Icon,
        button::{Button, ButtonVariants},
    },
    div,
    prelude::FluentBuilder,
    px,
};

impl Section {
    const ALL: [Self; 4] = [
        Self::Appearance,
        Self::Workbench,
        Self::Environment,
        Self::Diagnostics,
    ];

    fn label(self, cx: &App) -> &'static str {
        match self {
            Self::Appearance => text(cx, "Appearance", "外观"),
            Self::Workbench => text(cx, "Workbench preferences", "工作台偏好"),
            Self::Environment => text(cx, "Execution environment", "执行环境"),
            Self::Diagnostics => text(cx, "Diagnostics", "诊断"),
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::Appearance => IconName::Sun,
            Self::Workbench => IconName::Settings2,
            Self::Environment => IconName::Server,
            Self::Diagnostics => IconName::Info,
        }
    }

    fn nav_id(self) -> &'static str {
        match self {
            Self::Appearance => "settings-nav-appearance",
            Self::Workbench => "settings-nav-workbench",
            Self::Environment => "settings-nav-environment",
            Self::Diagnostics => "settings-nav-diagnostics",
        }
    }
}

pub(super) struct Navigation {
    pub(super) active: Section,
    focus: FocusHandle,
    scroll: ScrollHandle,
    pub(super) fonts: FontPickers,
    language: Language,
}

impl Navigation {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        Self {
            active: Section::Appearance,
            focus: cx.focus_handle().tab_stop(false),
            scroll: ScrollHandle::new(),
            fonts: FontPickers::new(window, cx),
            language: *cx.global::<Language>(),
        }
    }

    /// Relocalize the font pickers' "System default" entry after a language change.
    pub(super) fn sync_fonts(&mut self, cx: &App) {
        if self.language != *cx.global::<Language>() {
            self.language = *cx.global::<Language>();
            self.fonts.relocalize(cx);
        }
    }
}

impl Shell {
    pub(super) fn locate(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_nav.active == section {
            window.focus(&self.settings_nav.focus, cx);
            return;
        }
        if self.settings_nav.active == Section::Environment
            && self.remote.read(cx).has_environment_draft(cx)
        {
            self.navigation_generation += 1;
            self.navigation_decision = Some(super::navigation_guard::Decision {
                settings_tab: Some(section),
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

    pub(super) fn settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let effective = if cx.theme().mode.is_dark() {
            text(cx, "Dark", "深色")
        } else {
            text(cx, "Light", "浅色")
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
        let mut nav = div()
            .id("settings-tabs")
            .role(gpui_kit::Role::TabList)
            .aria_label(text(cx, "Settings pages", "设置分页"))
            .flex()
            .flex_col()
            .w(px(theme::SETTINGS_NAV_WIDTH))
            .flex_shrink_0()
            .gap(px(theme::CONTROL_GAP));
        for section in Section::ALL {
            let active = self.settings_nav.active == section;
            nav = nav.child(
                settings_tab(section.nav_id(), section.label(cx), active, cx)
                    .child(Icon::new(section.icon()).size(px(16.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .child(section.label(cx)),
                    )
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.locate(section, window, cx)),
                    ),
            );
        }
        let section = self.settings_nav.active;
        let mut panel = div()
            .id(SharedString::from(format!(
                "settings-page-{}",
                section.as_str()
            )))
            .test_support()
            .role(gpui_kit::Role::TabPanel)
            .aria_label(section.label(cx))
            .track_focus(&self.settings_nav.focus)
            .flex_shrink_0()
            .min_w_0()
            .flex()
            .flex_col()
            .p(px(theme::SECTION_GAP))
            .gap(px(theme::SECTION_GAP))
            .child(
                div()
                    .text_size(theme::text_size(theme::SECTION_TITLE_SIZE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(section.label(cx)),
            );
        panel = match section {
            Section::Appearance => panel
                .child(self.theme_choices(cx))
                .child(super::badge::section_heading(
                    text(cx, "Fonts & sizes", "字体与字号"),
                    None,
                    cx,
                ))
                .child(self.typography_controls(cx))
                .child(super::badge::section_heading(
                    text(cx, "Language", "语言"),
                    None,
                    cx,
                ))
                .child(self.language_choices(cx))
                // 放在页末，不把字体与语言推出常用窗口高度。
                .child(super::badge::section_heading(
                    text(cx, "Window transparency", "窗口透明效果"),
                    None,
                    cx,
                ))
                .child(self.transparency_choices(cx)),
            Section::Workbench => panel.child(self.workbench_controls(cx)),
            Section::Environment => {
                self.environments
                    .update(cx, |view, _| view.diagnostics = false);
                self.remote.update(cx, |view, cx| {
                    view.set_connection_status(self.active_environment.state.label(cx), cx)
                });
                panel
                    .child(self.environments.clone())
                    .child(self.remote.clone())
            }
            Section::Diagnostics => {
                self.environments
                    .update(cx, |view, _| view.diagnostics = true);
                panel.child(self.environments.clone())
            }
        };
        let content = div()
            .id("settings-body")
            .track_scroll(&self.settings_nav.scroll)
            .test_support()
            .min_h_0()
            .min_w_0()
            .flex_1()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .child(panel);
        div()
            .size_full()
            .flex()
            .flex_col()
            .p(px(theme::CONTENT_PADDING))
            .gap(px(theme::SECTION_GAP))
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .justify_between()
                    .gap(px(theme::CONTROL_GAP))
                    .child(
                        div()
                            .text_size(crate::theme::text_size(theme::DISPLAY_SIZE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(text(cx, "Global settings", "全局设置")),
                    )
                    .child(
                        div()
                            .id("settings-summary")
                            .test_support()
                            .role(gpui_kit::Role::Label)
                            .aria_label(meta.clone())
                            .aria_value(meta.clone())
                            .text_size(crate::theme::text_size(theme::META_SIZE))
                            .text_color(cx.theme().muted_foreground)
                            .child(meta),
                    ),
            )
            .when(self.preferences_busy || self.preferences_failed, |el| {
                el.child(self.preference_status(cx))
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .gap(px(theme::SECTION_GAP))
                    .child(nav)
                    .child(
                        content
                            .rounded(px(theme::PANEL_RADIUS))
                            .bg(cx.theme().background),
                    ),
            )
    }

    fn typography_controls(&self, cx: &mut Context<Self>) -> Div {
        let mut content = div().flex().flex_col().gap(px(theme::SECTION_GAP));
        for (slot, id, en, zh, size, range) in [
            (
                FontSlot::Ui,
                "settings-ui-font",
                "Interface font",
                "界面字体",
                self.typography.ui_size,
                12..=20,
            ),
            (
                FontSlot::Mono,
                "settings-mono-font",
                "Code and monospace font",
                "等宽字体",
                self.typography.mono_size,
                11..=20,
            ),
        ] {
            let family = slot.family(&self.typography);
            let mut row = div()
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
            let preview = if slot == FontSlot::Ui {
                div()
                    .id("settings-ui-preview")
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
                    .id("settings-mono-preview")
                    .test_support()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_size(cx.theme().mono_font_size)
                    .child("ccr status --platform claude\n0123456789  il1  O0  {} [] =>")
            };
            content = content.child(
                preview
                    .p(px(theme::SECTION_GAP))
                    .rounded(px(theme::INPUT_RADIUS))
                    .bg(cx.theme().muted),
            );
        }
        content
            .child(hint(
                text(
                    cx,
                    "Fonts are read from this machine. Code font selection is independent; preview its spacing before choosing.",
                    "字体来自本机。代码字体独立选择，请通过预览确认字符对齐。",
                ),
                cx,
            ))
            .child(choice_row().child(semantics::button(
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
        let mut row = choice_row();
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
            .child(hint(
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
        let mut row = choice_row()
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
            .child(hint(
                text(
                    cx,
                    "Mica lets the desktop color show through the window. System follows the Windows transparency effects setting.",
                    "Mica 让桌面颜色透过窗口。跟随系统时使用 Windows 的“透明效果”设置。",
                ),
                cx,
            ))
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
        let mut row = choice_row();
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

    fn workbench_controls(&self, cx: &mut Context<Self>) -> Div {
        let mut row = choice_row();
        for (id, confirm, en, zh) in [
            ("close-confirm", true, "Ask before quitting", "退出前询问"),
            ("close-direct", false, "Quit directly", "直接退出"),
        ] {
            row = row.child(
                self.option(
                    id,
                    text(cx, en, zh),
                    self.close_guard.confirm.get() == confirm,
                    cx,
                )
                .child(text(cx, en, zh))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.save_preferences(
                        DesktopPreferences {
                            confirm_quit: confirm,
                            ..this.preference_snapshot(cx)
                        },
                        window,
                        cx,
                    )
                })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(theme::CONTROL_GAP))
            .child(text(cx, "When closing the window", "关闭窗口时"))
            .child(row)
            .child(hint(
                text(
                    cx,
                    "Quitting discards unsaved changes and requests cancellation of running tasks.",
                    "退出会丢弃未保存的更改，并请求取消运行中的任务。",
                ),
                cx,
            ))
            .child(
                div()
                    .flex()
                    .gap(px(theme::CONTROL_GAP))
                    .mt(px(theme::CONTROL_GAP))
                    .child(semantics::button(
                        Button::new("preferences-reveal")
                            .label(text(cx, "Show preferences file", "显示偏好文件"))
                            .outline()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.reveal_preferences_after_save = true;
                                this.save_preferences(this.preference_snapshot(cx), window, cx);
                            })),
                        !self.preferences_loaded || self.preferences_busy,
                        false,
                        cx,
                    ))
                    .child(semantics::button(
                        Button::new("app-quit")
                            .label(text(cx, "Quit CCR", "退出 CCR"))
                            .outline()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_guard.request(window, cx)
                            })),
                        false,
                        false,
                        cx,
                    )),
            )
    }

    fn option(
        &self,
        id: &'static str,
        label: &'static str,
        selected: bool,
        cx: &Context<Self>,
    ) -> Control {
        control(id, label, selected, cx)
            .min_w(px(120.))
            .h(px(44.))
            .disabled(!self.preferences_loaded || self.preferences_closing)
            .child(div().w(px(16.)).flex_shrink_0().when(selected, |el| {
                el.child(Icon::new(IconName::Check).size(px(16.)))
            }))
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
                    "Preferences could not be read. The existing file was preserved.",
                    "无法读取偏好，已有文件已保留。",
                ),
                text(cx, "Reload preferences", "重新读取偏好"),
            ),
            (false, _) => (
                text(cx, "Updating desktop preferences…", "正在更新桌面偏好…"),
                "",
            ),
        };
        div()
            .id("preferences-status")
            .test_support()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .role(gpui_kit::Role::Status)
            .aria_label(status)
            .text_size(crate::theme::text_size(theme::META_SIZE))
            .text_color(if self.preferences_failed {
                cx.theme().warning
            } else {
                cx.theme().muted_foreground
            })
            .child(status)
            .when(self.preferences_failed, |el| {
                el.child(semantics::button(
                    Button::new("preferences-retry")
                        .label(retry_label)
                        .outline()
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.preferences_loaded {
                                this.persist_preferences(this.preference_snapshot(cx), window, cx);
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

/// 当前实际材质及原因；系统条件强制实色时说明原因，不把用户的选择说成已生效。
/// 哪些原因算“强制”只由 [`MaterialReason::overrides_preference`] 决定。
fn transparency_status(decision: Option<MaterialDecision>, cx: &App) -> String {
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

/// 不透明原因的说明文字（英文、中文）；用户自己的选择不需要额外说明。
fn reason_detail(reason: MaterialReason) -> Option<(&'static str, &'static str)> {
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

fn choice_row() -> Div {
    div().flex().flex_wrap().gap(px(theme::CONTROL_GAP))
}

fn hint(label: &'static str, cx: &App) -> Div {
    div()
        .text_color(cx.theme().muted_foreground)
        .text_size(crate::theme::text_size(theme::META_SIZE))
        .child(label)
}

fn settings_tab(id: &'static str, label: &'static str, selected: bool, cx: &App) -> Control {
    let colors = cx.theme();
    let tabs = theme::tab_colors(cx);
    Control::new(id)
        .accessibility_label(label)
        .role(gpui_kit::Role::Tab)
        .aria_selected(selected)
        .aria_toggled(if selected {
            Toggled::True
        } else {
            Toggled::False
        })
        .flex()
        .items_center()
        .justify_start()
        .gap(px(theme::CONTROL_GAP))
        .min_h(px(40.))
        .px(px(theme::SECTION_GAP))
        .rounded(px(theme::PILL_RADIUS))
        .border_2()
        .border_color(gpui_kit::transparent_black())
        .bg(if selected {
            tabs.selected
        } else {
            gpui_kit::transparent_black()
        })
        .text_color(if selected {
            tabs.selected_foreground
        } else {
            tabs.foreground
        })
        .font_weight(FontWeight::MEDIUM)
        .hover(move |s| s.bg(if selected { tabs.selected } else { tabs.hover }))
        .active(move |s| {
            s.bg(if selected {
                tabs.selected
            } else {
                tabs.pressed
            })
        })
        .focus_visible(|s| s.border_color(colors.ring))
}

/// 外观页选项（主题、语言、窗口透明效果）的填充、墨水与字重。
pub(super) struct ChoiceFill {
    pub(super) rest: Hsla,
    pub(super) hover: Hsla,
    pub(super) pressed: Hsla,
    pub(super) ink: Hsla,
    pub(super) weight: FontWeight,
}

pub(super) fn choice_fill(selected: bool, cx: &App) -> ChoiceFill {
    // 与左侧分页同用预合成到 sheet-solid 的不透明 tonal 三态；`sidebar` 自 #327 起是透明的，不能当填充。
    let tabs = theme::tab_colors(cx);
    if selected {
        ChoiceFill {
            rest: tabs.selected,
            hover: tabs.selected,
            pressed: tabs.selected,
            ink: tabs.selected_foreground,
            weight: FontWeight::MEDIUM,
        }
    } else {
        ChoiceFill {
            rest: cx.theme().background,
            hover: tabs.hover,
            pressed: tabs.pressed,
            ink: cx.theme().foreground,
            weight: FontWeight::MEDIUM,
        }
    }
}

fn control(id: &'static str, label: &'static str, selected: bool, cx: &App) -> Control {
    let colors = cx.theme();
    let fill = choice_fill(selected, cx);
    Control::new(id)
        .accessibility_label(label)
        .aria_toggled(if selected {
            Toggled::True
        } else {
            Toggled::False
        })
        .flex()
        .items_center()
        .gap(px(theme::CONTROL_GAP))
        .px(px(12.))
        .rounded(px(theme::SELECTION_RADIUS))
        .border_2()
        .border_color(colors.border)
        .bg(fill.rest)
        .text_color(fill.ink)
        .font_weight(fill.weight)
        .hover(move |s| s.bg(fill.hover))
        .active(move |s| s.bg(fill.pressed))
        .focus_visible(|s| s.border_color(colors.ring))
}

#[cfg(test)]
mod choice_tests {
    use super::{choice_fill, control};
    use gpui_kit::component::ThemeMode;
    use gpui_kit::{Fill, FontWeight, Styled, TestAppContext};

    /// 外观页选项落在不透明 `sheet-solid` 上：选中与悬停 / 按下必须是不透明的 tonal 填充，
    /// 且与未选中不同；选中用主色墨水；两种状态同为 500 字重，切换不改变文字宽度。
    #[gpui_kit::test]
    fn appearance_choices_use_opaque_tonal_fills_primary_ink_and_one_weight(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::init(cx);
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                gpui_kit::component::Theme::global_mut(cx).mode = mode;
                let off = choice_fill(false, cx);
                let on = choice_fill(true, cx);
                for (name, color) in [
                    ("unselected rest", off.rest),
                    ("unselected hover", off.hover),
                    ("unselected pressed", off.pressed),
                    ("selected rest", on.rest),
                    ("selected hover", on.hover),
                    ("selected pressed", on.pressed),
                ] {
                    assert_eq!(color.a, 1., "{mode:?}: {name} must be opaque");
                }
                assert_ne!(
                    on.rest, off.rest,
                    "{mode:?}: selected fill equals unselected"
                );
                assert_ne!(off.hover, off.rest, "{mode:?}: hover adds no step");
                assert_ne!(off.pressed, off.hover, "{mode:?}: pressed equals hover");
                assert_ne!(on.ink, off.ink, "{mode:?}: selected ink is not primary");
                assert_eq!(on.weight, FontWeight::MEDIUM, "{mode:?}");
                assert_eq!(off.weight, FontWeight::MEDIUM, "{mode:?}");
                for selected in [false, true] {
                    let fill = choice_fill(selected, cx);
                    let mut button = control("choice", "Choice", selected, cx);
                    let style = button.style();
                    assert_eq!(style.background, Some(Fill::from(fill.rest)), "{mode:?}");
                    assert_eq!(style.text.font_weight, Some(fill.weight), "{mode:?}");
                }
            }
        });
    }
}
