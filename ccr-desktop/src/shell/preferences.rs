use super::{Shell, close};
use crate::{
    locales::{Language, text},
    material::{self, TransparencyPreference},
    runtime::preferences::{CloseChange, DesktopPreferences, PreferencesError},
    theme::{self, Preference},
};
use ccr_app::runtime::{Completion, TaskEvent, TaskSubscription};
use gpui_kit::{AppContext, Context, Window};

impl Shell {
    pub(super) fn load_preferences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.preferences_busy || self.preferences_closing {
            return;
        }
        match self.preferences_requests.load() {
            Ok(subscription) => self.watch_preferences(subscription, true, window, cx),
            Err(_) => {
                self.preferences_failed = true;
                self.reveal_preferences_after_save = false;
                self.notify_chrome(cx);
                cx.notify();
            }
        }
    }

    pub(super) fn save_preferences(
        &mut self,
        mut value: DesktopPreferences,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.preferences_loaded || self.preferences_closing {
            return;
        }
        value.close_to_tray = self.lifecycle.tray_requested;
        value.confirm_quit = self.close_guard.confirm.get();
        self.apply_preferences(value.clone(), window, cx);
        self.persist_preferences(value, window, cx);
    }

    pub(super) fn choose_tray(&mut self, enabled: bool, window: &Window, cx: &mut Context<Self>) {
        if !self.preferences_loaded || self.preferences_closing {
            return;
        }
        self.apply_tray(enabled, cx);
        self.submit_preferences(
            self.preference_snapshot(cx),
            Some(CloseChange::Tray),
            window,
            cx,
        );
    }

    pub(super) fn choose_confirm_quit(
        &mut self,
        confirm: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.preferences_loaded || self.preferences_closing {
            return;
        }
        self.close_guard.confirm.set(confirm);
        self.submit_preferences(
            self.preference_snapshot(cx),
            Some(CloseChange::ConfirmQuit),
            window,
            cx,
        );
    }

    pub(super) fn retry_preferences(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.preferences_loaded && !self.preferences_closing && self.preferences_failed {
            self.submit_preferences(
                self.preference_snapshot(cx),
                Some(CloseChange::Retry),
                window,
                cx,
            );
        }
    }

    pub(super) fn persist_preferences(
        &mut self,
        value: DesktopPreferences,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.submit_preferences(value, None, window, cx);
    }

    fn submit_preferences(
        &mut self,
        value: DesktopPreferences,
        change: Option<CloseChange>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.preferences_generation = self.preferences_generation.saturating_add(1);
        let generation = self.preferences_generation;
        let request = match change {
            Some(choice) => self
                .preferences_requests
                .save_close_change(value, generation, choice),
            None => self.preferences_requests.save(value, generation),
        };
        match request {
            Ok(subscription) => self.watch_preferences(subscription, false, window, cx),
            Err(_) => {
                self.preferences_task = None;
                self.preferences_busy = false;
                self.preferences_failed = true;
                self.reveal_preferences_after_save = false;
                self.notify_chrome(cx);
                cx.notify();
            }
        }
    }

    pub(super) fn accept_loaded_preferences(
        &mut self,
        result: Result<DesktopPreferences, PreferencesError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(value) => {
                self.preferences_loaded = true;
                self.preferences_failed = false;
                self.window_placement =
                    Some(super::window_state::placement(window.window_bounds()));
                self.restore_environment(value.environment.clone(), window, cx);
                self.apply_preferences(value, window, cx);
                // 仅显式隔离 fixture 可在偏好与启动环境恢复后直达设置，用于原生截图。
                if std::mem::take(&mut self.fixture_settings) {
                    self.go(
                        super::Destination::Settings,
                        super::Lens::Primary,
                        window,
                        cx,
                    );
                    self.environments.update(cx, |view, cx| view.refresh(cx));
                }
            }
            Err(_) => {
                self.preferences_failed = true;
                self.reveal_preferences_after_save = false;
            }
        }
        self.notify_chrome(cx);
        cx.notify();
    }

    fn apply_preferences(
        &mut self,
        value: DesktopPreferences,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let material_request = value.material_request();
        self.preference = value.theme;
        self.accent_preset = value.accent_preset;
        self.accent_follow_os = value.accent_follow_os;
        self.checkin_favorites = value.checkin_favorites.clone();
        self.checkin_catalog_view = value.checkin_catalog_view;
        self.checkin.update(cx, |view, cx| {
            view.apply_catalog_preferences(
                value.checkin_favorites.clone(),
                value.checkin_catalog_view,
                cx,
            );
        });
        self.settings_nav.active = value.settings_tab;
        self.typography = value.typography;
        self.close_guard.confirm.set(value.confirm_quit);
        let language_changed = *cx.global::<Language>() != value.language;
        cx.set_global(value.language);
        if value.close_to_tray != self.lifecycle.tray_requested
            || (language_changed && self.lifecycle.hide_on_close())
        {
            self.apply_tray(value.close_to_tray, cx);
        }
        theme::set_accent_preference(value.accent_preset, value.accent_follow_os, cx);
        theme::apply(value.theme, window, cx);
        // 只在解析结果变化时切换窗口背景；重装 token 链后再恢复字体与字号。
        material::refresh(material_request, window, cx);
        theme::apply_typography(&self.typography, cx);
        self.settings_nav.sync_language(window, cx);
        // Menu labels follow the same language owner as the window.
        cx.set_menus(vec![gpui_kit::Menu::new("CCR").items([
            gpui_kit::MenuItem::action(text(cx, "Quit CCR", "退出 CCR"), close::Quit),
        ])]);
        self.notify_chrome(cx);
        cx.refresh_windows();
    }

    fn watch_preferences(
        &mut self,
        mut subscription: TaskSubscription<DesktopPreferences, PreferencesError>,
        loading: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.preferences_busy = true;
        self.preferences_failed = false;
        let handle = window.window_handle();
        self.preferences_task = Some(cx.spawn(async move |weak, cx| {
            while let Some(event) = subscription.next().await {
                if let TaskEvent::Terminal(result) = event {
                    let _ = cx.update_window(handle, |_, window, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.preferences_busy = false;
                            match result.as_ref() {
                                Completion::Success(value) => {
                                    this.preferences_loaded = true;
                                    this.preferences_failed =
                                        this.preferences_requests.close_choice_failed();
                                    if loading {
                                        this.accept_loaded_preferences(
                                            Ok(value.clone()),
                                            window,
                                            cx,
                                        );
                                    }
                                    if this.reveal_preferences_after_save {
                                        this.reveal_preferences_after_save = false;
                                        if let Some(path) = this.preferences_requests.path() {
                                            cx.reveal_path(path);
                                        }
                                    }
                                }
                                _ => {
                                    this.preferences_failed = true;
                                    this.reveal_preferences_after_save = false;
                                }
                            }
                            this.notify_chrome(cx);
                            cx.notify();
                        });
                    });
                    break;
                }
            }
        }));
        cx.notify();
    }

    pub(super) fn preference_snapshot(&self, cx: &Context<Self>) -> DesktopPreferences {
        let current_material = material::request(cx);
        DesktopPreferences {
            settings_tab: self.settings_nav.active,
            environment: self.active_environment.id.clone(),
            theme: self.preference,
            transparency: current_material.transparency,
            backdrop: current_material.backdrop,
            solid_cleartype: current_material.solid_cleartype,
            accent_preset: self.accent_preset,
            accent_follow_os: self.accent_follow_os,
            checkin_favorites: self.checkin_favorites.clone(),
            checkin_catalog_view: self.checkin_catalog_view,
            language: *cx.global::<Language>(),
            confirm_quit: self.close_guard.confirm.get(),
            close_to_tray: self.lifecycle.tray_requested,
            window: self.window_placement,
            typography: self.typography.clone(),
        }
    }

    pub(super) fn choose_transparency(
        &mut self,
        transparency: TransparencyPreference,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_preferences(
            DesktopPreferences {
                transparency,
                ..self.preference_snapshot(cx)
            },
            window,
            cx,
        );
    }

    /// 窗口激活或系统设置变化后重新查询高对比度、系统透明效果与系统强调色，并按当前偏好重新解析。
    pub(super) fn requery_material(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let before = material::state(cx);
        let before_accent = theme::accent_resolution(cx);
        material::refresh(material::request(cx), window, cx);
        theme::refresh_os_accent(cx);
        let after = material::state(cx);
        let after_accent = theme::accent_resolution(cx);
        if after == before && after_accent == before_accent {
            return;
        }
        if before.map(|state| state.decision.uses_translucent_tokens)
            != after.map(|state| state.decision.uses_translucent_tokens)
            || before.map(|state| state.decision.plan) != after.map(|state| state.decision.plan)
            || after_accent != before_accent
        {
            // token 链重装会写回默认字体与字号。
            theme::apply_typography(&self.typography, cx);
        }
        self.notify_chrome(cx);
        cx.notify();
    }

    pub(super) fn choose_theme(
        &mut self,
        preference: Preference,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_preferences(
            DesktopPreferences {
                theme: preference,
                ..self.preference_snapshot(cx)
            },
            window,
            cx,
        );
    }

    pub(super) fn choose_backdrop(
        &mut self,
        backdrop: Option<material::BackdropPreference>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut value = self.preference_snapshot(cx);
        value.backdrop = backdrop;
        // 显式选择非实色材质时，若之前旧开关为 Off，则切回 FollowSystem 以让新选择生效。
        if backdrop.is_some_and(|b| b != material::BackdropPreference::Solid)
            && value.transparency == TransparencyPreference::Off
        {
            value.transparency = TransparencyPreference::FollowSystem;
        }
        self.save_preferences(value, window, cx);
    }

    pub(super) fn choose_solid_cleartype(
        &mut self,
        solid_cleartype: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_preferences(
            DesktopPreferences {
                solid_cleartype,
                ..self.preference_snapshot(cx)
            },
            window,
            cx,
        );
    }

    pub(super) fn choose_accent_preset(
        &mut self,
        accent_preset: theme::AccentPreset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_preferences(
            DesktopPreferences {
                accent_preset,
                ..self.preference_snapshot(cx)
            },
            window,
            cx,
        );
    }

    pub(super) fn choose_accent_follow_os(
        &mut self,
        accent_follow_os: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_preferences(
            DesktopPreferences {
                accent_follow_os,
                ..self.preference_snapshot(cx)
            },
            window,
            cx,
        );
    }
}
