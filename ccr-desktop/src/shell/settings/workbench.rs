//! Workbench preferences Settings tab (search entries + controls; cardized in #356).

use super::controls::DropdownState;
use super::search::SearchEntry;
use crate::{
    locales::text,
    runtime::preferences::{DesktopPreferences, SettingsTab as Section},
    shell::{Shell, semantics},
    theme,
};
use gpui_kit::{
    App, Context, Div, InteractiveElement, ParentElement, Styled,
    base::TestSupportExt,
    component::{ActiveTheme, button::Button},
    div,
    prelude::FluentBuilder,
    px,
};

/// Dropdown states owned by the Workbench tab (used in #356 card refactor).
#[allow(dead_code)]
pub(super) struct WorkbenchState {
    pub close_dd: DropdownState,
}

impl WorkbenchState {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            close_dd: DropdownState::new(cx),
        }
    }

    pub(super) fn close_all(&mut self, window: &mut gpui_kit::Window, cx: &mut App) {
        self.close_dd.close(false, window, cx);
    }
}

/// Declarative search entries for the Workbench tab.
pub fn search_entries(cx: &App) -> Vec<SearchEntry> {
    vec![
        SearchEntry {
            id: "workbench-close-behavior",
            target_id: "settings-card-close-behavior",
            tab: Section::Workbench,
            parent_expander: None,
            title: text(cx, "When closing the window", "关闭窗口时"),
            summary: text(
                cx,
                "Ask before quitting or quit directly",
                "退出前询问或直接退出",
            ),
            keywords: "close quit confirm_quit ask direct exit 关闭 退出 询问 直接退出",
        },
        SearchEntry {
            id: "workbench-preferences-file",
            target_id: "settings-card-preferences-file",
            tab: Section::Workbench,
            parent_expander: None,
            title: text(cx, "Preferences file", "偏好文件"),
            summary: text(
                cx,
                "Locate desktop-gpui/preferences.json on disk",
                "在文件管理器中显示 desktop-gpui/preferences.json",
            ),
            keywords: "preferences json file reveal storage 偏好 文件 路径 存储",
        },
        SearchEntry {
            id: "workbench-quit",
            target_id: "settings-card-quit",
            tab: Section::Workbench,
            parent_expander: None,
            title: text(cx, "Quit CCR", "退出 CCR"),
            summary: text(
                cx,
                "Close the desktop workbench and cancel running tasks",
                "关闭桌面端并请求取消运行中的任务",
            ),
            keywords: "quit exit shutdown app-quit 退出 关闭应用",
        },
    ]
}

impl Shell {
    pub(super) fn workbench_page(&self, _available_width: f32, cx: &mut Context<Self>) -> Div {
        let mut row = super::choice_row();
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
        let hl_close = self
            .settings_nav
            .is_highlighted("settings-card-close-behavior");
        let hl_prefs = self
            .settings_nav
            .is_highlighted("settings-card-preferences-file");
        let hl_quit = self.settings_nav.is_highlighted("settings-card-quit");
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(theme::CONTROL_GAP))
            .child(
                div()
                    .id("settings-card-close-behavior")
                    .test_support()
                    .when(hl_close, |el| {
                        el.rounded(px(theme::INPUT_RADIUS))
                            .border_1()
                            .border_color(cx.theme().primary)
                            .bg(theme::layers(cx).nav_selection.color())
                            .p(px(4.))
                    })
                    .flex()
                    .flex_col()
                    .gap(px(theme::CONTROL_GAP))
                    .child(text(cx, "When closing the window", "关闭窗口时"))
                    .child(row)
                    .child(super::hint(
                        text(
                            cx,
                            "Quitting discards unsaved changes and requests cancellation of running tasks.",
                            "退出会丢弃未保存的更改，并请求取消运行中的任务。",
                        ),
                        cx,
                    )),
            )
            .child(
                div()
                    .flex()
                    .gap(px(theme::CONTROL_GAP))
                    .mt(px(theme::CONTROL_GAP))
                    .child(
                        div()
                            .id("settings-card-preferences-file")
                            .test_support()
                            .when(hl_prefs, |el| {
                                el.rounded(px(theme::INPUT_RADIUS))
                                    .border_1()
                                    .border_color(cx.theme().primary)
                            })
                            .child(semantics::button(
                                Button::new("preferences-reveal")
                                    .label(text(cx, "Show preferences file", "显示偏好文件"))
                                    .outline()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.reveal_preferences_after_save = true;
                                        this.save_preferences(
                                            this.preference_snapshot(cx),
                                            window,
                                            cx,
                                        );
                                    })),
                                !self.preferences_loaded || self.preferences_busy,
                                false,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .id("settings-card-quit")
                            .test_support()
                            .when(hl_quit, |el| {
                                el.rounded(px(theme::INPUT_RADIUS))
                                    .border_1()
                                    .border_color(cx.theme().primary)
                            })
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
                    ),
            )
    }
}
