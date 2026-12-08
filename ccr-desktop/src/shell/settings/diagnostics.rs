//! Diagnostics Settings tab (desktop runtime + display/material/accent readouts, #356).

use super::controls::{
    CARD_ICON_SIZE, CARD_MIN_HEIGHT, CARD_RADIUS, SUB_ROW_INDENT, SUB_ROW_MIN_HEIGHT,
};
use super::search::SearchEntry;
use crate::{
    locales::text,
    material::{self, MaterialState, OsTier, PlatformKind},
    runtime::preferences::SettingsTab as Section,
    shell::Shell,
    theme::{
        self, AccentPreset,
        accent::{AccentGuardStatus, AccentResolution},
    },
};
use gpui_kit::{
    App, Context, Div, FontWeight, InteractiveElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled,
    assets::IconName,
    base::TestSupportExt,
    component::{ActiveTheme, Icon},
    div, px,
};

/// Declarative search entries for the Diagnostics tab.
pub fn search_entries(cx: &App) -> Vec<SearchEntry> {
    vec![
        SearchEntry {
            id: "diagnostics-desktop",
            target_id: "settings-diag-desktop",
            tab: Section::Diagnostics,
            parent_expander: None,
            title: text(cx, "Desktop runtime diagnostics", "桌面端运行时诊断"),
            summary: text(
                cx,
                "Inspect tray, background hide and notification capabilities",
                "查看托盘、隐藏到托盘与系统通知能力",
            ),
            keywords: "diagnostics tray hide notifications capability env-notify 诊断 托盘 通知 隐藏",
        },
        SearchEntry {
            id: "diagnostics-material",
            target_id: "settings-diag-material",
            tab: Section::Diagnostics,
            parent_expander: None,
            title: text(cx, "Display & material diagnostics", "显示与材质诊断"),
            summary: text(
                cx,
                "Inspect OS tier, active material plan, accessibility flags and accent guard",
                "查看宿主 OS 分层、生效材质计划、无障碍标志与强调色对比度守卫",
            ),
            keywords: "display material dwm mica acrylic vibrancy high contrast accent guard wcag reduce motion directcomposition os build 材质 诊断 高对比度 强调色 减弱动态 对比度守卫",
        },
    ]
}

fn os_tier_readout(state: Option<MaterialState>, cx: &App) -> String {
    let Some(state) = state else {
        return text(cx, "Unavailable", "未初始化").to_owned();
    };
    match (state.decision.tier, state.system.os_build) {
        (OsTier::Windows11, Some(build)) => format!("Windows 11 (build {build})"),
        (OsTier::Windows11, None) => "Windows 11".to_owned(),
        (OsTier::Windows10, Some(build)) => format!("Windows 10 (build {build})"),
        (OsTier::Windows10, None) => "Windows 10".to_owned(),
        (OsTier::WindowsLegacy, Some(build)) => format!("Windows Legacy (build {build})"),
        (OsTier::WindowsLegacy, None) => text(
            cx,
            "Windows Legacy (build unknown)",
            "旧版 Windows（版本未知）",
        )
        .to_owned(),
        (OsTier::MacOs, _) => "macOS".to_owned(),
        (OsTier::Linux, _) => "Linux".to_owned(),
        (OsTier::Other, _) => text(cx, "Other OS", "其他系统").to_owned(),
    }
}

fn material_plan_readout(state: Option<MaterialState>, cx: &App) -> String {
    let Some(state) = state else {
        return text(cx, "Opaque · Uninitialized", "Opaque · 未初始化").to_owned();
    };
    format!(
        "{} · {:?}",
        state.decision.plan.label(),
        state.decision.reason
    )
}

fn system_flags_readout(state: Option<MaterialState>, cx: &App) -> String {
    let Some(state) = state else {
        return text(cx, "Unavailable", "未初始化").to_owned();
    };
    let sys = state.system;
    let flag = |value: Option<bool>| match value {
        Some(true) => text(cx, "On", "开启"),
        Some(false) => text(cx, "Off", "关闭"),
        None => text(cx, "Unknown", "未知"),
    };
    let transparency = if sys.platform == PlatformKind::MacOs {
        format!(
            "{}: {}",
            text(cx, "Reduce transparency", "减弱透明度"),
            flag(sys.reduce_transparency)
        )
    } else {
        format!(
            "{}: {}",
            text(cx, "Transparency effects", "透明效果"),
            flag(sys.transparency_effects)
        )
    };
    let direct_composition = if sys.platform == PlatformKind::Windows {
        if sys.direct_composition_disabled {
            text(cx, "Disabled", "已禁用")
        } else {
            text(cx, "Enabled", "已启用")
        }
    } else {
        text(cx, "N/A", "不适用")
    };
    format!(
        "{}: {} · {} · DirectComposition: {} · {}: {}",
        text(cx, "High contrast", "高对比度"),
        flag(sys.high_contrast),
        transparency,
        direct_composition,
        text(cx, "Reduce motion", "减弱动态"),
        flag(sys.reduce_motion),
    )
}

fn preset_label(preset: AccentPreset, cx: &App) -> &'static str {
    match preset {
        AccentPreset::Default => text(cx, "Default", "默认"),
        AccentPreset::Terracotta => text(cx, "Terracotta", "赤陶"),
        AccentPreset::Emerald => text(cx, "Emerald", "翡翠"),
        AccentPreset::Violet => text(cx, "Violet", "紫罗兰"),
        AccentPreset::Rose => text(cx, "Rose", "玫瑰"),
        AccentPreset::Graphite => text(cx, "Graphite", "石墨"),
    }
}

fn accent_guard_readout(resolution: AccentResolution, cx: &App) -> String {
    let active_hex = format!("#{:06X}", resolution.palette.primary);
    match resolution.status {
        AccentGuardStatus::ActivePreset(preset) => format!(
            "{}: {} ({active_hex}) · {}",
            text(cx, "Preset", "预设"),
            preset_label(preset, cx),
            text(cx, "WCAG AA verified", "WCAG AA 通过"),
        ),
        AccentGuardStatus::ActiveOsAccent { rgb } => format!(
            "{} (#{rgb:06X}) · {}",
            text(cx, "OS accent", "系统强调色"),
            text(cx, "WCAG AA passed", "WCAG AA 通过"),
        ),
        AccentGuardStatus::FallbackUnavailable { preset } => format!(
            "{} · {}: {} ({active_hex})",
            text(cx, "OS accent unavailable", "系统强调色不可用"),
            text(cx, "Fallback preset", "回退预设"),
            preset_label(preset, cx),
        ),
        AccentGuardStatus::FallbackContrastRejected {
            preset,
            os_rgb,
            min_ratio_hundredths,
        } => {
            let ratio = f64::from(min_ratio_hundredths) / 100.;
            format!(
                "{} (#{os_rgb:06X}, {ratio:.2}:1 < 4.5:1) · {}: {} ({active_hex})",
                text(
                    cx,
                    "OS accent rejected by WCAG AA guard",
                    "系统强调色未通过 WCAG AA 守卫"
                ),
                text(cx, "Fallback preset", "回退预设"),
                preset_label(preset, cx),
            )
        }
    }
}

fn diagnostic_card_header(
    icon: IconName,
    title: &'static str,
    description: &'static str,
    cx: &App,
) -> Div {
    let colors = cx.theme();
    div()
        .w_full()
        .min_h(px(CARD_MIN_HEIGHT))
        .px(px(16.))
        .py(px(12.))
        .flex()
        .items_center()
        .gap(px(16.))
        .child(
            Icon::new(icon)
                .size(px(CARD_ICON_SIZE))
                .text_color(colors.secondary_foreground),
        )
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
                        .child(title),
                )
                .child(
                    div()
                        .text_size(theme::text_size(theme::META_SIZE))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(colors.muted_foreground)
                        .child(description),
                ),
        )
}

fn diagnostic_row(
    id: &'static str,
    label: &'static str,
    value: String,
    warn: bool,
    cx: &App,
) -> Div {
    let colors = cx.theme();
    let layers = theme::layers(cx);
    let value_color = if warn {
        colors.warning
    } else {
        colors.foreground
    };
    let aria_label = SharedString::from(format!("{label}: {value}"));
    let aria_value = SharedString::from(value.clone());

    div()
        .w_full()
        .min_w_0()
        .min_h(px(SUB_ROW_MIN_HEIGHT))
        .pl(px(SUB_ROW_INDENT))
        .pr(px(16.))
        .py(px(10.))
        .border_t_1()
        .border_color(layers.divider.color())
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(theme::CONTROL_GAP))
        .child(
            div()
                .text_size(theme::text_size(theme::META_SIZE))
                .font_weight(FontWeight::NORMAL)
                .text_color(colors.muted_foreground)
                .child(label),
        )
        .child(
            div()
                .id(id)
                .test_support()
                .role(gpui_kit::Role::Label)
                .aria_label(aria_label)
                .aria_value(aria_value)
                .min_w_0()
                .text_size(theme::text_size(theme::BODY_SIZE))
                .font_weight(FontWeight::NORMAL)
                .text_color(value_color)
                .child(value),
        )
}

impl Shell {
    pub(super) fn diagnostics_page(&self, cx: &mut Context<Self>) -> Div {
        self.environments
            .update(cx, |view, _| view.diagnostics = true);

        let colors = cx.theme();
        let layers = theme::layers(cx);
        let hl_desktop = self.settings_nav.is_highlighted("settings-diag-desktop");
        let hl_material = self.settings_nav.is_highlighted("settings-diag-material");

        let desktop_card = div()
            .w_full()
            .min_w_0()
            .children(
                self.settings_nav
                    .scroll_reveal_marker("settings-diag-desktop"),
            )
            .child(
                div()
                    .id("settings-diag-desktop")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .rounded(px(CARD_RADIUS))
                    .border_1()
                    .border_color(if hl_desktop {
                        colors.primary
                    } else {
                        layers.sheet_edge.color()
                    })
                    .bg(if hl_desktop {
                        layers.card_hover.color()
                    } else {
                        layers.card_bg.color()
                    })
                    .shadow_none()
                    .flex()
                    .flex_col()
                    .child(diagnostic_card_header(
                        IconName::Info,
                        text(cx, "Desktop runtime diagnostics", "桌面端运行时诊断"),
                        text(
                            cx,
                            "Inspect tray, background hide, and system notification capabilities.",
                            "查看托盘、隐藏到托盘与系统通知能力。",
                        ),
                        cx,
                    ))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .pl(px(SUB_ROW_INDENT))
                            .pr(px(16.))
                            .py(px(12.))
                            .border_t_1()
                            .border_color(layers.divider.color())
                            .child(self.environments.clone()),
                    ),
            );

        let mat_state = material::state(cx);
        let accent_res = theme::accent_resolution(cx);
        let material_forced =
            mat_state.is_some_and(|state| state.decision.reason.overrides_preference());

        let material_card = div()
            .w_full()
            .min_w_0()
            .children(
                self.settings_nav
                    .scroll_reveal_marker("settings-diag-material"),
            )
            .child(
                div()
                    .id("settings-diag-material")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .rounded(px(CARD_RADIUS))
                    .border_1()
                    .border_color(if hl_material {
                        colors.primary
                    } else {
                        layers.sheet_edge.color()
                    })
                    .bg(if hl_material {
                        layers.card_hover.color()
                    } else {
                        layers.card_bg.color()
                    })
                    .shadow_none()
                    .flex()
                    .flex_col()
                    .child(diagnostic_card_header(
                        IconName::Layers,
                        text(cx, "Display & material diagnostics", "显示与材质诊断"),
                        text(
                            cx,
                            "Live read-only values from OS capability probe, material resolver, and WCAG AA accent guard.",
                            "实时只读呈现系统能力探测、材质解析与 WCAG AA 强调色守卫结果。",
                        ),
                        cx,
                    ))
                    .child(diagnostic_row(
                        "settings-diag-os-tier",
                        text(cx, "OS capability tier", "系统能力分层"),
                        os_tier_readout(mat_state, cx),
                        false,
                        cx,
                    ))
                    .child(diagnostic_row(
                        "settings-diag-material-plan",
                        text(cx, "Active material plan", "当前生效材质"),
                        material_plan_readout(mat_state, cx),
                        material_forced,
                        cx,
                    ))
                    .child(diagnostic_row(
                        "settings-diag-system-flags",
                        text(cx, "System accessibility & compositor", "系统无障碍与合成器"),
                        system_flags_readout(mat_state, cx),
                        false,
                        cx,
                    ))
                    .child(diagnostic_row(
                        "settings-diag-accent-guard",
                        text(cx, "Accent source & WCAG AA guard", "强调色来源与对比度守卫"),
                        accent_guard_readout(accent_res, cx),
                        accent_res.status.is_fallback(),
                        cx,
                    )),
            );

        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(theme::SECTION_GAP))
            .child(desktop_card)
            .child(material_card)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::material::{SystemConditions, TransparencyPreference};
    use crate::runtime::{Services, preferences::DesktopPreferences, profiles::tests::fixture};
    use ccr_app::runtime::RuntimeOwner;
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{
        AppContext, Bounds, Entity, TestAppContext, WindowBounds, WindowOptions, point, size,
    };

    fn win11_mica_conditions() -> SystemConditions {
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

    fn open_diagnostics_shell(
        cx: &mut TestAppContext,
        system: SystemConditions,
        os_accent: Option<u32>,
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
            material::use_fixed_system(system, cx);
            theme::accent::use_fixed_os_accent(os_accent, cx);
            crate::init_ui(cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(1280.), px(800.)),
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
            window.click("settings-nav-diagnostics", cx);
            window.render_frame(cx);
        })
        .unwrap();
        (handle, shell, root, owner)
    }

    #[gpui_kit::test]
    fn diagnostics_material_card_reports_win11_mica_and_passing_os_accent(cx: &mut TestAppContext) {
        let prefs = DesktopPreferences {
            theme: theme::Preference::Light,
            transparency: TransparencyPreference::FollowSystem,
            accent_preset: AccentPreset::Default,
            accent_follow_os: true,
            ..DesktopPreferences::default()
        };
        let (handle, _shell, _root, owner) =
            open_diagnostics_shell(cx, win11_mica_conditions(), Some(0x1f6cb0), prefs);

        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("settings-diag-desktop").is_some());
            assert!(window.try_find("env-notify").is_some());
            assert!(window.try_find("settings-diag-material").is_some());

            let os_tier = window
                .find("settings-diag-os-tier")
                .value()
                .unwrap()
                .to_owned();
            assert_eq!(os_tier, "Windows 11 (build 26100)");

            let plan = window
                .find("settings-diag-material-plan")
                .value()
                .unwrap()
                .to_owned();
            assert_eq!(plan, "Mica · SystemTransparencyOn");

            let flags = window
                .find("settings-diag-system-flags")
                .value()
                .unwrap()
                .to_owned();
            assert!(flags.contains("High contrast: Off"), "got: {flags}");
            assert!(flags.contains("Transparency effects: On"), "got: {flags}");
            assert!(flags.contains("DirectComposition: Enabled"), "got: {flags}");
            assert!(flags.contains("Reduce motion: Off"), "got: {flags}");

            let accent = window
                .find("settings-diag-accent-guard")
                .value()
                .unwrap()
                .to_owned();
            assert!(accent.contains("OS accent (#1F6CB0)"), "got: {accent}");
            assert!(accent.contains("WCAG AA passed"), "got: {accent}");

            window.remove_window();
        })
        .unwrap();
        owner.shutdown();
    }

    #[gpui_kit::test]
    fn diagnostics_material_card_reports_high_contrast_override_and_accent_fallback(
        cx: &mut TestAppContext,
    ) {
        let system = SystemConditions {
            high_contrast: Some(true),
            reduce_motion: Some(true),
            ..win11_mica_conditions()
        };
        let prefs = DesktopPreferences {
            theme: theme::Preference::Light,
            accent_preset: AccentPreset::Emerald,
            accent_follow_os: true,
            ..DesktopPreferences::default()
        };
        // Pale yellow fails WCAG AA contrast on Light surfaces -> rejects and falls back to Emerald.
        let (handle, _shell, _root, owner) =
            open_diagnostics_shell(cx, system, Some(0xffe066), prefs);

        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let plan = window
                .find("settings-diag-material-plan")
                .value()
                .unwrap()
                .to_owned();
            assert_eq!(plan, "Opaque · HighContrast");

            let flags = window
                .find("settings-diag-system-flags")
                .value()
                .unwrap()
                .to_owned();
            assert!(flags.contains("High contrast: On"), "got: {flags}");
            assert!(flags.contains("Reduce motion: On"), "got: {flags}");

            let accent = window
                .find("settings-diag-accent-guard")
                .value()
                .unwrap()
                .to_owned();
            assert!(accent.contains("#FFE066"), "got: {accent}");
            assert!(accent.contains("< 4.5:1"), "got: {accent}");
            assert!(accent.contains("Emerald"), "got: {accent}");

            window.remove_window();
        })
        .unwrap();
        owner.shutdown();
    }

    #[gpui_kit::test]
    fn search_jumps_directly_to_diagnostics_material_card(cx: &mut TestAppContext) {
        let (handle, shell, _root, owner) = open_diagnostics_shell(
            cx,
            win11_mica_conditions(),
            None,
            DesktopPreferences::default(),
        );
        cx.update_window(handle, |_, window, cx| {
            window.click("settings-nav-appearance", cx);
            window.render_frame(cx);
            assert_eq!(shell.read(cx).settings_nav.active, Section::Appearance);

            shell.update(cx, |this, cx| {
                this.settings_nav
                    .search
                    .update(cx, |input, cx| input.set_value("accent guard", window, cx));
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window
                    .try_find("settings-search-result-diagnostics-material")
                    .is_some()
            );
            window.click("settings-search-result-diagnostics-material", cx);
            window.render_frame(cx);
            assert_eq!(shell.read(cx).settings_nav.active, Section::Diagnostics);
            assert!(
                shell
                    .read(cx)
                    .settings_nav
                    .is_highlighted("settings-diag-material")
            );
            assert!(window.try_find("settings-diag-material").is_some());
            assert!(window.try_find("settings-diag-os-tier").is_some());
            window.remove_window();
        })
        .unwrap();
        owner.shutdown();
    }
}
