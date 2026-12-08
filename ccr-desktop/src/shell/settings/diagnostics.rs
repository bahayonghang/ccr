//! Diagnostics Settings tab (search entries + diagnostics cards; expanded in #356).

use super::search::SearchEntry;
use crate::{locales::text, runtime::preferences::SettingsTab as Section, shell::Shell, theme};
use gpui_kit::{
    App, Context, Div, InteractiveElement, ParentElement, Styled, base::TestSupportExt,
    component::ActiveTheme, div, prelude::FluentBuilder, px,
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
            keywords: "diagnostics tray hide notifications capability 诊断 托盘 通知 隐藏",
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
            keywords: "display material dwm mica acrylic vibrancy high contrast accent guard 材质 诊断 高对比度 强调色",
        },
    ]
}

impl Shell {
    pub(super) fn diagnostics_page(&self, cx: &mut Context<Self>) -> Div {
        self.environments
            .update(cx, |view, _| view.diagnostics = true);
        let hl_desktop = self.settings_nav.is_highlighted("settings-diag-desktop");
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(theme::SECTION_GAP))
            .child(
                div()
                    .id("settings-diag-desktop")
                    .test_support()
                    .when(hl_desktop, |el| {
                        el.rounded(px(theme::INPUT_RADIUS))
                            .border_1()
                            .border_color(cx.theme().primary)
                    })
                    .child(self.environments.clone()),
            )
    }
}
