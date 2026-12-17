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

/// Estimated widths for trailing outline action buttons when computing narrow wrap.
const PREFERENCES_REVEAL_BUTTON_WIDTH: f32 = 180.;
const QUIT_BUTTON_WIDTH: f32 = 120.;

/// Dropdown states owned by the Workbench tab.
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
            keywords: "close quit confirm_quit ask direct exit window 关闭 退出 询问 直接退出 窗口",
        },
        SearchEntry {
            id: "workbench-tray",
            target_id: "settings-card-tray",
            tab: Section::Workbench,
            parent_expander: None,
            title: text(cx, "Close to tray", "关闭到托盘"),
            summary: text(
                cx,
                "Keep CCR running when closing the window",
                "关闭窗口时保持 CCR 运行",
            ),
            keywords: "tray hide restore close 托盘 隐藏 恢复 常驻",
        },
        SearchEntry {
            id: "workbench-autostart",
            target_id: "settings-card-autostart",
            tab: Section::Workbench,
            parent_expander: None,
            title: text(cx, "Start at sign-in", "登录时自动启动"),
            summary: text(cx, "Register CCR for this user", "为当前用户注册开机自启"),
            keywords: "autostart startup login 开机 自启 登录",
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
            .child(self.integration_card(true, available_width, cx))
            .child(self.integration_card(false, available_width, cx))
            .child(preferences_card)
            .child(quit_card)
    }

    fn integration_card(&self, tray: bool, width: f32, cx: &mut Context<Self>) -> Div {
        let (id, control, title, status) = if tray {
            (
                "settings-card-tray",
                "close-to-tray",
                text(cx, "Close to tray", "关闭到托盘"),
                self.lifecycle.tray_status,
            )
        } else {
            (
                "settings-card-autostart",
                "start-at-login",
                text(cx, "Start at sign-in", "登录时自动启动"),
                self.lifecycle.login_status,
            )
        };
        let busy = !tray && self.lifecycle.login_busy;
        let description = integration_description(tray, status, busy, cx);
        let checked = status == Status::On;
        let disabled = busy
            || self.preferences_closing
            || !self.preferences_loaded
            || status == Status::Unavailable;
        let shell = cx.entity();
        let props = SettingCardProps {
            id,
            icon: if tray {
                IconName::Layers
            } else {
                IconName::Settings2
            },
            title: title.into(),
            description: Some(description.into()),
            wrap_control: should_wrap_card_control(width, 112.),
            highlighted: self.settings_nav.is_highlighted(id),
        };
        let card = if !tray && matches!(status, Status::Failed | Status::Conflict) {
            setting_card(
                props,
                semantics::button(
                    Button::new("login-recheck")
                        .label(text(cx, "Recheck", "重新核对"))
                        .outline()
                        .shadow_none()
                        .on_click(cx.listener(|this, _, _, cx| this.update_startup(None, cx))),
                    disabled,
                    busy,
                    cx,
                ),
                cx,
            )
        } else {
            setting_card(
                props,
                flat_switch(
                    control,
                    format!("{title} · {description}"),
                    checked,
                    disabled,
                    move |window, cx| {
                        shell.update(cx, |this, cx| {
                            if tray {
                                this.apply_tray(!checked, cx);
                                this.persist_preferences(this.preference_snapshot(cx), window, cx);
                            } else {
                                this.update_startup(Some(!checked), cx);
                            }
                        });
                    },
                    cx,
                ),
                cx,
            )
        };
        div()
            .w_full()
            .min_w_0()
            .children(self.settings_nav.scroll_reveal_marker(id))
            .child(card)
    }
}

fn integration_description(tray: bool, status: Status, busy: bool, cx: &App) -> &'static str {
    if busy {
        text(
            cx,
            "Checking Windows registration…",
            "正在核对 Windows 注册状态…",
        )
    } else {
        match (tray, status) {
            (_, Status::Unavailable) => text(
                cx,
                "Unavailable on this platform or in demo mode.",
                "此平台或演示模式下不可用。",
            ),
            (true, Status::On) => text(
                cx,
                "Tray ready. Closing keeps tasks running. Use the tray to restore or quit. Turn off to restore the close policy.",
                "托盘已就绪。关闭窗口后任务继续，可从托盘恢复或退出。关闭此项恢复原关闭行为。",
            ),
            (true, Status::Off) => text(
                cx,
                "Off. Enable to keep CCR running after closing the window.",
                "已关闭。开启后关闭窗口仍保持 CCR 运行。",
            ),
            (true, _) => text(
                cx,
                "Tray unavailable. The window stays accessible. Turn on to retry.",
                "托盘失败，窗口保留在前台。重新开启可重试。",
            ),
            (false, Status::On) => text(
                cx,
                "Registered for this user. Windows may block launch. Turn off to unregister.",
                "已为当前用户注册，实际启动仍受 Windows 策略限制。关闭此项可注销。",
            ),
            (false, Status::Off) => text(
                cx,
                "Not registered. Starts CCR in the foreground after you sign in.",
                "未注册。开启后登录系统时在前台启动 CCR。",
            ),
            (false, Status::Conflict) => text(
                cx,
                "Another registration exists. It was left untouched. Review Windows startup settings.",
                "检测到其他注册项，未改动。请核查 Windows 启动设置。",
            ),
            (false, Status::Failed) => text(
                cx,
                "Registration not verified. Check permissions and retry.",
                "未能核实注册状态。请检查权限并重试。",
            ),
        }
    }
}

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
    fn fixture_never_enables_system_integrations(cx: &mut TestAppContext) {
        use crate::{locales::Language, theme::Preference};
        let (handle, shell, root, owner) = open_workbench_settings(cx, 960., 640.);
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
                    prefs.close_to_tray = true;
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
