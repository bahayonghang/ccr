//! Workbench preferences Settings tab (search entries + flat setting cards, #356).

use super::controls::{
    DROPDOWN_DEFAULT_WIDTH, DropdownHandlers, DropdownOption, DropdownState, SettingCardProps,
    flat_dropdown, flat_switch, setting_card, should_wrap_card_control,
};
use super::search::SearchEntry;
use crate::{
    locales::text,
    runtime::preferences::{DesktopPreferences, SettingsTab as Section},
    shell::{Shell, lifecycle::Status, semantics},
    theme,
};
use gpui_kit::{
    App, Context, Div, ParentElement, SharedString, Styled, assets::IconName,
    component::button::Button, div, px,
};
use std::sync::LazyLock;

/// Estimated widths for trailing outline action buttons when computing narrow wrap.
const PREFERENCES_REVEAL_BUTTON_WIDTH: f32 = 180.;
const QUIT_BUTTON_WIDTH: f32 = 120.;

/// Dropdown states owned by the Workbench tab.
pub(super) struct WorkbenchState {
    pub close_dd: DropdownState,
    login_focus: gpui_kit::FocusHandle,
    tray_focus: gpui_kit::FocusHandle,
}

impl WorkbenchState {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            close_dd: DropdownState::new(cx),
            login_focus: cx.focus_handle(),
            tray_focus: cx.focus_handle(),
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
            keywords: "close quit confirm_quit ask direct exit window 关闭 退出 询问 直接退出 窗口",
        },
        SearchEntry {
            id: "workbench-tray",
            target_id: "settings-card-tray",
            tab: Section::Workbench,
            parent_expander: None,
            title: localized(cx, TRAY_TITLE),
            summary: localized(cx, TRAY_SUMMARY),
            keywords: &TRAY_KEYWORDS,
        },
        SearchEntry {
            id: "workbench-autostart",
            target_id: "settings-card-autostart",
            tab: Section::Workbench,
            parent_expander: None,
            title: localized(cx, LOGIN_TITLE),
            summary: localized(cx, LOGIN_SUMMARY),
            keywords: &LOGIN_KEYWORDS,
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
            keywords: "preferences preferences.json json file reveal storage 偏好 文件 路径 存储",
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
    pub(super) fn workbench_page(&self, available_width: f32, cx: &mut Context<Self>) -> Div {
        let close_selected = usize::from(!self.close_guard.confirm.get());
        let close_disabled =
            !self.preferences_loaded || self.preferences_closing || self.lifecycle.hide_on_close();
        let close_dropdown = flat_dropdown(
            self,
            "settings-close-select",
            text(cx, "When closing the window", "关闭窗口时"),
            DROPDOWN_DEFAULT_WIDTH,
            vec![
                DropdownOption::new(
                    "close-confirm",
                    text(cx, "Ask before quitting", "退出前询问"),
                ),
                DropdownOption::new("close-direct", text(cx, "Quit directly", "直接退出")),
            ],
            close_selected,
            close_disabled,
            DropdownHandlers {
                state: |this: &Self| &this.settings_nav.workbench.close_dd,
                state_mut: |this: &mut Self| &mut this.settings_nav.workbench.close_dd,
                on_select: Box::new(|this, index, window, cx| {
                    let confirm_quit = index == 0;
                    this.save_preferences(
                        DesktopPreferences {
                            confirm_quit,
                            ..this.preference_snapshot(cx)
                        },
                        window,
                        cx,
                    );
                }),
                on_before_open: Some(Box::new(|this, window, cx| {
                    this.settings_nav.close_all_dropdowns(window, cx);
                })),
            },
            cx,
        );

        let close_card = div()
            .w_full()
            .min_w_0()
            .children(
                self.settings_nav
                    .scroll_reveal_marker("settings-card-close-behavior"),
            )
            .child(setting_card(
                SettingCardProps {
                    id: "settings-card-close-behavior",
                    icon: IconName::Settings2,
                    title: text(cx, "When closing the window", "关闭窗口时").into(),
                    description: Some(
                        text(
                            cx,
                            "Quitting discards unsaved changes and requests cancellation of running tasks.",
                            "退出会丢弃未保存的更改，并请求取消运行中的任务。",
                        )
                        .into(),
                    ),
                    wrap_control: should_wrap_card_control(available_width, DROPDOWN_DEFAULT_WIDTH),
                    highlighted: self
                        .settings_nav
                        .is_highlighted("settings-card-close-behavior"),
                },
                close_dropdown,
                cx,
            ));

        // 脱敏展示偏好文件相对位置与版本，不暴露本机用户名或绝对磁盘路径。
        let preferences_summary = SharedString::from(format!(
            "desktop-gpui/preferences.json · v{}",
            env!("CARGO_PKG_VERSION")
        ));
        let preferences_card = div()
            .w_full()
            .min_w_0()
            .children(
                self.settings_nav
                    .scroll_reveal_marker("settings-card-preferences-file"),
            )
            .child(setting_card(
                SettingCardProps {
                    id: "settings-card-preferences-file",
                    icon: IconName::Folder,
                    title: text(cx, "Preferences file", "偏好文件").into(),
                    description: Some(preferences_summary),
                    wrap_control: should_wrap_card_control(
                        available_width,
                        PREFERENCES_REVEAL_BUTTON_WIDTH,
                    ),
                    highlighted: self
                        .settings_nav
                        .is_highlighted("settings-card-preferences-file"),
                },
                semantics::button(
                    Button::new("preferences-reveal")
                        .label(text(cx, "Show preferences file", "显示偏好文件"))
                        .outline()
                        .shadow_none()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.reveal_preferences_after_save = true;
                            this.save_preferences(this.preference_snapshot(cx), window, cx);
                        })),
                    !self.preferences_loaded || self.preferences_busy,
                    false,
                    cx,
                ),
                cx,
            ));

        let quit_card = div()
            .w_full()
            .min_w_0()
            .children(self.settings_nav.scroll_reveal_marker("settings-card-quit"))
            .child(setting_card(
                SettingCardProps {
                    id: "settings-card-quit",
                    icon: IconName::Close,
                    title: text(cx, "Quit CCR", "退出 CCR").into(),
                    description: Some(
                        text(
                            cx,
                            "Close the desktop workbench and request cancellation of running tasks.",
                            "关闭桌面端并请求取消运行中的任务。",
                        )
                        .into(),
                    ),
                    wrap_control: should_wrap_card_control(available_width, QUIT_BUTTON_WIDTH),
                    highlighted: self.settings_nav.is_highlighted("settings-card-quit"),
                },
                semantics::button(
                    Button::new("app-quit")
                        .label(text(cx, "Quit CCR", "退出 CCR"))
                        .outline()
                        .shadow_none()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.close_guard.request(window, cx)
                        })),
                    false,
                    false,
                    cx,
                ),
                cx,
            ));

        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(theme::CONTROL_GAP))
            .child(close_card)
            .child(self.tray_card(available_width, cx))
            .child(self.login_card(available_width, cx))
            .child(preferences_card)
            .child(quit_card)
    }

    fn tray_card(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let status = self.lifecycle.tray_status;
        let title = localized(cx, TRAY_TITLE);
        let pending = self.lifecycle.tray_requested && status != Status::On;
        let description = localized(
            cx,
            match status {
                Status::Unavailable if pending => TRAY_RETAINED,
                Status::Unavailable => UNAVAILABLE,
                Status::On => TRAY_ON,
                Status::Off => TRAY_OFF,
                _ => TRAY_FAILED,
            },
        );
        let checked = status == Status::On;
        let disabled =
            self.preferences_closing || !self.preferences_loaded || status == Status::Unavailable;
        let shell = cx.entity();
        let switch = flat_switch(
            "close-to-tray",
            format!("{title} · {description}"),
            checked,
            disabled,
            move |window, cx| {
                shell.update(cx, |this, cx| {
                    this.choose_tray(!checked, window, cx);
                });
            },
            cx,
        )
        .track_focus(&self.settings_nav.workbench.tray_focus);
        let mut control = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(theme::CONTROL_GAP))
            .child(switch);
        if pending {
            let undo = Button::new("cancel-tray-retry")
                .label(localized(cx, TRAY_CANCEL))
                .accessibility_label(text(
                    cx,
                    "Stop retrying close to tray",
                    "取消关闭到托盘的重试",
                ))
                .outline()
                .shadow_none()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.choose_tray(false, window, cx);
                    let focus = if status == Status::Unavailable {
                        &this.settings_nav.focus
                    } else {
                        &this.settings_nav.workbench.tray_focus
                    };
                    window.focus(focus, cx);
                }));
            control = control.child(semantics::button(
                undo,
                self.preferences_closing || !self.preferences_loaded,
                false,
                cx,
            ));
        }
        self.integration_card(
            SettingCardProps {
                id: "settings-card-tray",
                icon: IconName::Layers,
                title: title.into(),
                description: Some(description.into()),
                wrap_control: should_wrap_card_control(width, if pending { 224. } else { 56. }),
                highlighted: self.settings_nav.is_highlighted("settings-card-tray"),
            },
            control,
            cx,
        )
    }

    fn login_card(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let status = self.lifecycle.login_status;
        let busy = self.lifecycle.login_busy;
        let disabled = busy || self.preferences_closing || status == Status::Unavailable;
        let title = localized(cx, LOGIN_TITLE);
        let description = localized(
            cx,
            match status {
                _ if busy => LOGIN_CHECKING,
                Status::Unavailable => UNAVAILABLE,
                Status::On => LOGIN_ON,
                Status::Off => LOGIN_OFF,
                Status::Conflict => LOGIN_CONFLICT,
                Status::Failed => LOGIN_FAILED,
            },
        );
        let props = SettingCardProps {
            id: "settings-card-autostart",
            icon: IconName::Settings2,
            title: title.into(),
            description: Some(description.into()),
            wrap_control: should_wrap_card_control(width, 112.),
            highlighted: self.settings_nav.is_highlighted("settings-card-autostart"),
        };
        let focus = &self.settings_nav.workbench.login_focus;
        if matches!(status, Status::Failed | Status::Conflict) {
            let label = localized(cx, LOGIN_RECHECK);
            let button = semantics::button(
                Button::new("login-recheck")
                    .label(label)
                    .accessibility_label(format!("{label} · {title} · {description}"))
                    .track_focus(focus)
                    .outline()
                    .shadow_none()
                    .on_click(cx.listener(|this, _, _, cx| this.update_startup(None, cx))),
                disabled,
                busy,
                cx,
            );
            self.integration_card(props, button, cx)
        } else {
            let checked = status == Status::On;
            let shell = cx.entity();
            let switch = flat_switch(
                "start-at-login",
                format!("{title} · {description}"),
                checked,
                disabled,
                move |_, cx| {
                    shell.update(cx, |this, cx| {
                        this.update_startup(Some(!checked), cx);
                    })
                },
                cx,
            )
            .track_focus(focus);
            self.integration_card(props, switch, cx)
        }
    }

    fn integration_card(
        &self,
        props: SettingCardProps,
        control: impl gpui_kit::IntoElement,
        cx: &App,
    ) -> Div {
        div()
            .w_full()
            .min_w_0()
            .children(self.settings_nav.scroll_reveal_marker(props.id))
            .child(setting_card(props, control, cx))
    }
}

type Bilingual = [&'static str; 2];

fn localized(cx: &App, [en, zh]: Bilingual) -> &'static str {
    text(cx, en, zh)
}

const UNAVAILABLE: Bilingual = [
    "Unavailable on this platform or in demo mode.",
    "此平台或演示模式下不可用。",
];
const TRAY_TITLE: Bilingual = ["Close to tray", "关闭到托盘"];
const TRAY_SUMMARY: Bilingual = [
    "Keep CCR running when closing the window",
    "关闭窗口时保持 CCR 运行",
];
const TRAY_CANCEL: Bilingual = ["Stop retrying", "取消重试"];
const TRAY_RETAINED: Bilingual = [
    "Unavailable here. The close policy applies. Your tray preference is retained for the next supported launch.",
    "此处托盘不可用，窗口仍按原策略关闭。已保留偏好，下次在支持的平台启动时重试。",
];
const TRAY_ON: Bilingual = [
    "Tray ready. Closing keeps tasks running. Use the tray to restore or quit. Turn off to restore the close policy.",
    "托盘已就绪。关闭窗口后任务继续，可从托盘恢复或退出。关闭此项恢复原关闭行为。",
];
const TRAY_OFF: Bilingual = [
    "Off. Enable to keep CCR running after closing the window.",
    "已关闭。开启后关闭窗口仍保持 CCR 运行。",
];
const TRAY_FAILED: Bilingual = [
    "Tray unavailable. The close policy applies. Turn on to retry now or CCR will retry at next launch.",
    "托盘不可用，窗口仍按原策略关闭。开启可立即重试，或等下次启动自动重试。",
];

// 搜索使用各状态的完整双语文案，另保留配置键和常用别称。
static TRAY_KEYWORDS: LazyLock<String> = LazyLock::new(|| {
    [
        ["close_to_tray hide", "隐藏 常驻"],
        TRAY_TITLE,
        TRAY_SUMMARY,
        TRAY_CANCEL,
        TRAY_ON,
        TRAY_OFF,
        TRAY_FAILED,
        TRAY_RETAINED,
        UNAVAILABLE,
    ]
    .as_flattened()
    .join(" ")
});

const LOGIN_TITLE: Bilingual = ["Start at sign-in", "登录时自动启动"];
const LOGIN_SUMMARY: Bilingual = ["Register CCR for this user", "为当前用户注册开机自启"];
const LOGIN_RECHECK: Bilingual = ["Recheck", "重新核对"];
const LOGIN_CHECKING: Bilingual = [
    "Checking Windows registration…",
    "正在核对 Windows 注册状态…",
];
const LOGIN_ON: Bilingual = [
    "Registered for this user. Windows may block launch. Turn off to unregister.",
    "已为当前用户注册，实际启动仍受 Windows 策略限制。关闭此项可注销。",
];
const LOGIN_OFF: Bilingual = [
    "Not registered. Starts CCR in the foreground after you sign in.",
    "未注册。开启后登录系统时在前台启动 CCR。",
];
const LOGIN_CONFLICT: Bilingual = [
    "Another registration exists. It was left untouched. Review Windows startup settings.",
    "检测到其他注册项，未改动。请核查 Windows 启动设置。",
];
const LOGIN_FAILED: Bilingual = [
    "Registration not verified. Check permissions and retry.",
    "未能核实注册状态。请检查权限并重试。",
];
static LOGIN_KEYWORDS: LazyLock<String> = LazyLock::new(|| {
    [
        ["autostart startup login", "开机自启"],
        LOGIN_TITLE,
        LOGIN_SUMMARY,
        LOGIN_RECHECK,
        LOGIN_CHECKING,
        LOGIN_ON,
        LOGIN_OFF,
        LOGIN_CONFLICT,
        LOGIN_FAILED,
        UNAVAILABLE,
    ]
    .as_flattened()
    .join(" ")
});

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::runtime::{Services, preferences::DesktopPreferences, profiles::tests::fixture};
    use ccr_app::runtime::RuntimeOwner;
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{
        AppContext, Bounds, Entity, TestAppContext, WindowBounds, WindowOptions, point, size,
    };
    use std::time::{Duration, Instant};

    fn open_workbench_settings(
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
            window.click("settings-nav-workbench", cx);
            window.render_frame(cx);
        })
        .unwrap();
        (handle, shell, root, owner)
    }

    fn wait_idle(cx: &mut TestAppContext, handle: gpui_kit::AnyWindowHandle) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            cx.run_until_parked();
            let idle = cx
                .update_window(handle, |_, window, cx| {
                    window.render_frame(cx);
                    window.try_find("preferences-status").is_none()
                        && window
                            .try_find("preferences-reveal")
                            .is_some_and(|node| node.disabled() != Some(true))
                })
                .unwrap();
            if idle {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "workbench preference save timed out"
            );
            cx.executor().advance_clock(Duration::from_millis(10));
            std::thread::yield_now();
        }
    }

    #[gpui_kit::test]
    fn integration_search_supports_both_titles_and_saved_key(cx: &mut TestAppContext) {
        use crate::{locales::Language, shell::settings::search};
        cx.update(|cx| {
            crate::init_ui(cx);
            for language in [Language::Chinese, Language::English] {
                cx.set_global(language);
                let entries = search::all_entries(cx);
                for (query, target) in [
                    ("close_to_tray", "settings-card-tray"),
                    ("Close to tray", "settings-card-tray"),
                    ("关闭到托盘", "settings-card-tray"),
                    ("取消重试", "settings-card-tray"),
                    ("Stop retrying", "settings-card-tray"),
                    ("下次启动自动重试", "settings-card-tray"),
                    ("keep tasks running", "settings-card-tray"),
                    ("Closing keeps tasks running", "settings-card-tray"),
                    ("Start at sign-in", "settings-card-autostart"),
                    ("登录时自动启动", "settings-card-autostart"),
                    ("重新核对", "settings-card-autostart"),
                    ("Recheck", "settings-card-autostart"),
                    ("检查权限", "settings-card-autostart"),
                    ("check permissions", "settings-card-autostart"),
                    ("其他注册项", "settings-card-autostart"),
                    ("Review Windows startup settings", "settings-card-autostart"),
                    ("left untouched", "settings-card-autostart"),
                    ("Windows may block launch", "settings-card-autostart"),
                ] {
                    let results = search::filter_entries(&entries, query, cx);
                    assert_eq!(
                        results.first().map(|entry| entry.target_id),
                        Some(target),
                        "{query}"
                    );
                }
            }
        });
    }

    #[gpui_kit::test]
    fn fixture_never_enables_system_integrations(cx: &mut TestAppContext) {
        use crate::{locales::Language, theme::Preference};
        let (handle, shell, root, owner) = open_workbench_settings(cx, 960., 640.);
        wait_idle(cx, handle);
        // 由支持托盘的旧会话保存，演示窗口只允许撤销该选择。
        let path = root.path().join("desktop-gpui/preferences.json");
        let mut saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        saved["close_to_tray"] = true.into();
        std::fs::write(&path, saved.to_string()).unwrap();
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |this, cx| this.load_preferences(window, cx));
        })
        .unwrap();
        wait_idle(cx, handle);
        for (theme, language, unavailable, confirm) in [
            (
                Preference::Light,
                Language::English,
                "Unavailable",
                "Ask before quitting",
            ),
            (Preference::Dark, Language::Chinese, "不可用", "退出前询问"),
            (
                Preference::Black,
                Language::English,
                "Unavailable",
                "Ask before quitting",
            ),
        ] {
            cx.update_window(handle, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    let mut prefs = shell.preference_snapshot(cx);
                    prefs.theme = theme;
                    prefs.language = language;
                    prefs.typography.ui_size = 20;
                    shell.save_preferences(prefs, window, cx);
                });
            })
            .unwrap();
            wait_idle(cx, handle);
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                let viewport = window.find("settings-body").bounds();
                for id in ["close-to-tray", "start-at-login"] {
                    let switch = window.find(id);
                    assert_eq!(switch.disabled(), Some(true));
                    assert_eq!(switch.checked(), Some(false));
                    assert!(switch.label().unwrap().contains(unavailable));
                    assert!(switch.bounds().right() <= viewport.right());
                }
                assert_eq!(window.find("settings-close-select").value(), Some(confirm));
            })
            .unwrap();
        }
        cx.update_window(handle, |_, window, cx| {
            window.click("settings-close-select", cx);
            window.render_frame(cx);
            window.click("close-direct", cx);
        })
        .unwrap();
        wait_idle(cx, handle);
        let saved: serde_json::Value = serde_json::from_slice(
            &std::fs::read(root.path().join("desktop-gpui/preferences.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(saved["close_to_tray"], true);
        cx.update_window(handle, |_, w, cx| {
            w.click("cancel-tray-retry", cx);
            w.render_frame(cx);
            assert!(w.try_find("cancel-tray-retry").is_none());
            assert_eq!(w.find("close-to-tray").disabled(), Some(true));
        })
        .unwrap();
        wait_idle(cx, handle);
        let saved: serde_json::Value = serde_json::from_slice(
            &std::fs::read(root.path().join("desktop-gpui/preferences.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(saved["close_to_tray"], false);
        cx.update_window(handle, |_, w, _| w.remove_window())
            .unwrap();
        owner.shutdown();
    }

    #[gpui_kit::test]
    fn close_dropdown_updates_confirm_quit_and_persists_cleanly(cx: &mut TestAppContext) {
        let (handle, shell, root, owner) = open_workbench_settings(cx, 1280., 800.);
        wait_idle(cx, handle);

        cx.update_window(handle, |_, window, cx| {
            assert!(window.try_find("settings-card-close-behavior").is_some());
            assert!(window.try_find("settings-card-preferences-file").is_some());
            assert!(window.try_find("settings-card-quit").is_some());
            assert!(shell.read(cx).close_guard.confirm.get());
            assert_eq!(
                window.find("settings-close-select").value(),
                Some("Ask before quitting")
            );

            // Switch to Quit directly via flat dropdown.
            window.click("settings-close-select", cx);
            window.render_frame(cx);
            assert!(window.try_find("close-direct").is_some());
            window.click("close-direct", cx);
            window.render_frame(cx);
            assert!(!shell.read(cx).close_guard.confirm.get());
            assert_eq!(
                window.find("settings-close-select").value(),
                Some("Quit directly")
            );
        })
        .unwrap();
        wait_idle(cx, handle);

        let persisted: serde_json::Value = serde_json::from_slice(
            &std::fs::read(root.path().join("desktop-gpui/preferences.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(persisted["confirm_quit"], false);

        // Switch back to Ask before quitting.
        cx.update_window(handle, |_, window, cx| {
            window.click("settings-close-select", cx);
            window.render_frame(cx);
            window.click("close-confirm", cx);
            window.render_frame(cx);
            assert!(shell.read(cx).close_guard.confirm.get());
            assert_eq!(
                window.find("settings-close-select").value(),
                Some("Ask before quitting")
            );
        })
        .unwrap();
        wait_idle(cx, handle);

        let persisted: serde_json::Value = serde_json::from_slice(
            &std::fs::read(root.path().join("desktop-gpui/preferences.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(persisted["confirm_quit"], true);

        cx.update_window(handle, |_, window, _| window.remove_window())
            .unwrap();
        owner.shutdown();
    }

    #[gpui_kit::test]
    fn search_jumps_directly_to_workbench_close_behavior_card(cx: &mut TestAppContext) {
        let (handle, shell, _root, owner) = open_workbench_settings(cx, 1280., 800.);
        cx.update_window(handle, |_, window, cx| {
            window.click("settings-nav-appearance", cx);
            window.render_frame(cx);
            assert_eq!(shell.read(cx).settings_nav.active, Section::Appearance);

            shell.update(cx, |this, cx| {
                this.settings_nav
                    .search
                    .update(cx, |input, cx| input.set_value("confirm_quit", window, cx));
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window
                    .try_find("settings-search-result-workbench-close-behavior")
                    .is_some()
            );
            window.click("settings-search-result-workbench-close-behavior", cx);
            window.render_frame(cx);
            assert_eq!(shell.read(cx).settings_nav.active, Section::Workbench);
            assert!(
                shell
                    .read(cx)
                    .settings_nav
                    .is_highlighted("settings-card-close-behavior")
            );
            assert!(window.try_find("settings-card-close-behavior").is_some());
            assert!(window.try_find("settings-close-select").is_some());
            window.remove_window();
        })
        .unwrap();
        owner.shutdown();
    }
}
