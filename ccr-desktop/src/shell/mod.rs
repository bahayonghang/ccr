//! Native capability shell: one workbench destination per sidebar entry.
pub mod badge;
mod close;
#[cfg(test)]
mod close_tests;
#[cfg(test)]
mod dark_mode_tests;
mod environment;
pub(crate) mod flat_tooltip;
mod flyout;
mod font_picker;
pub(crate) mod lifecycle;
pub(super) mod nav_indicator;
mod navigation_guard;
pub(crate) mod notifications;
pub(crate) mod page_header;
mod platform_navigation;
mod preferences;
pub(crate) mod semantics;
pub mod settings;
mod sidebar;
mod status;
#[cfg(test)]
mod system_settings_tests;
pub(crate) mod window_state;
use crate::{
    app::ConfigurationApp,
    features::{insights::InsightsPage, overview::OverviewLink},
    locales::{Language, text},
    runtime::{Services, platforms::Surface},
    theme::{self, Preference},
};
use ccr_app::runtime::Platform;
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{
    ActiveTheme,
    button::{Button, ButtonVariants},
};
use gpui_kit::{
    AnyElement, AppContext, Context, Entity, FocusHandle, InteractiveElement, IntoElement,
    ParentElement, Render, StatefulInteractiveElement, Styled, Subscription, Window, div, px,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Destination {
    Dashboard,
    AgentSessions,
    McpManager,
    ClaudeCode,
    Codex,
    Grok,
    Antigravity,
    OpenCode,
    Commands,
    Checkin,
    Sync,
    Usage,
    Settings,
}

impl Destination {
    fn page_id(self) -> &'static str {
        match self {
            Self::Dashboard => "page-dashboard",
            Self::AgentSessions => "page-agent-sessions",
            Self::McpManager => "page-mcp-manager",
            Self::ClaudeCode => "page-claude-code",
            Self::Codex => "page-codex",
            Self::Grok => "page-grok",
            Self::Antigravity => "page-antigravity",
            Self::OpenCode => "page-opencode",
            Self::Commands => "page-commands",
            Self::Checkin => "page-checkin",
            Self::Sync => "page-sync",
            Self::Usage => "page-usage",
            Self::Settings => "page-settings",
        }
    }
}

/// One lens option: test id, lens, English and Chinese labels.
type LensItem = (&'static str, Lens, &'static str, &'static str);

/// In-page capability. These are not sidebar entries.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lens {
    Primary,
    Profiles,
    Auth,
    Mcp,
    Usage,
    Sessions,
    Extensions,
    Providers,
    Models,
    Accounts,
    Files,
    Converter,
    Install,
    Monitoring,
}

/// Render counters for shell chrome and the overview page view, used by
/// headless GPUI tests to assert scroll isolation and chrome state sync.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChromeRenderCounts {
    pub sidebar: usize,
    pub status: usize,
    pub lens_bar: usize,
    pub overview: usize,
}

pub struct Shell {
    configurations: Entity<ConfigurationApp>,
    converter: Entity<crate::features::converter::Converter>,
    platforms: Entity<crate::features::platforms::PlatformsView>,
    insights: Entity<crate::features::insights::InsightsView>,
    resources: Entity<crate::features::resources::ResourcesView>,
    mcp: Entity<crate::features::mcp::McpView>,
    jobs: Entity<crate::features::jobs::JobsView>,
    _jobs_navigation: Subscription,
    install: Entity<crate::features::install::InstallView>,
    monitoring: Entity<crate::features::monitoring::MonitoringView>,
    checkin: Entity<crate::features::checkin::CheckinView>,
    sync: Entity<crate::features::sync::SyncView>,
    overview: Entity<crate::features::overview::OverviewView>,
    workbench: Entity<crate::features::workbench::WorkbenchView>,
    environments: Entity<crate::features::environments::EnvironmentView>,
    remote: Entity<crate::features::environments::remote::RemoteView>,
    active_environment: environment::ActiveEnvironment,
    _environment_request: Subscription,
    _remote_observation: Subscription,
    _configuration_observation: Subscription,
    _checkin_preferences: Subscription,
    _checkin_profile_draft: Subscription,
    destination: Destination,
    lens: Lens,
    settings_nav: settings::Navigation,
    preference: Preference,
    accent_preset: theme::AccentPreset,
    accent_follow_os: bool,
    checkin_favorites: Vec<String>,
    checkin_catalog_view: crate::runtime::preferences::CheckinCatalogView,
    typography: crate::runtime::preferences::TypographyPreferences,
    close_guard: close::CloseGuard,
    lifecycle: lifecycle::Lifecycle,
    notifications: notifications::Notifications,
    preferences_requests: crate::runtime::preferences::PreferencesRequests,
    preferences_task: Option<gpui_kit::Task<()>>,
    preferences_busy: bool,
    preferences_loaded: bool,
    preferences_failed: bool,
    preferences_generation: u64,
    preferences_closing: bool,
    window_placement: Option<crate::runtime::preferences::WindowPlacement>,
    window_state_task: Option<gpui_kit::Task<()>>,
    _window_bounds: Subscription,
    reveal_preferences_after_save: bool,
    fixture: bool,
    fixture_settings: bool,
    slow_fixture: bool,
    sidebar: Entity<sidebar::SidebarView>,
    status_bar: Entity<status::StatusBarView>,
    /// 嵌入式目的地放进自己标题行的 lens 胶囊（外壳唯一拥有 lens 状态）。
    lens_bar: Entity<page_header::LensBar>,
    navigation_focus: FocusHandle,
    main_focus: FocusHandle,
    navigation_decision: Option<navigation_guard::Decision>,
    pending_profile_draft: Option<(u64, crate::features::checkin::PlatformProfileDraft)>,
    navigation_generation: u64,
    leave_focus: FocusHandle,
    status_focus: FocusHandle,
    _appearance: Subscription,
    _activation: Subscription,
    /// Window activation and system appearance changes re-query the material.
    _material_requery: [Subscription; 2],
    /// DWM 明暗写入钩子（#328），注册在外壳自身外观观察者之后。
    _dark_mode: theme::dark_mode::WindowSync,
    _system_settings: crate::system_settings::SettingsWatch,
}

impl Shell {
    /// Returns the cumulative render counts of the isolated chrome views and overview page.
    pub fn chrome_render_counts(&self, cx: &gpui_kit::App) -> ChromeRenderCounts {
        ChromeRenderCounts {
            sidebar: self.sidebar.read(cx).render_count(),
            status: self.status_bar.read(cx).render_count(),
            lens_bar: self.lens_bar.read(cx).render_count(),
            overview: self.overview.read(cx).render_count(),
        }
    }

    /// Marks the cached chrome sibling views dirty when chrome-visible shell state changes.
    /// Never call during ordinary page scrolling or `Shell::render`.
    pub(super) fn notify_chrome(&self, cx: &mut Context<Self>) {
        let app: &mut gpui_kit::App = cx;
        app.notify(self.sidebar.entity_id());
        app.notify(self.status_bar.entity_id());
        app.notify(self.lens_bar.entity_id());
    }
    #[cfg(test)]
    pub(crate) fn mcp_for_test(&self) -> Entity<crate::features::mcp::McpView> {
        self.mcp.clone()
    }
    #[cfg(test)]
    pub(crate) fn checkin_for_test(&self) -> Entity<crate::features::checkin::CheckinView> {
        self.checkin.clone()
    }
    #[cfg(test)]
    pub(crate) fn configurations_for_test(&self) -> Entity<ConfigurationApp> {
        self.configurations.clone()
    }

    pub fn new(services: Services, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::build(services, None, window, cx)
    }

    pub(crate) fn new_with_preferences(
        services: Services,
        preferences: Result<
            crate::runtime::preferences::DesktopPreferences,
            crate::runtime::preferences::PreferencesError,
        >,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::build(services, Some(preferences), window, cx)
    }

    fn build(
        services: Services,
        preferences: Option<
            Result<
                crate::runtime::preferences::DesktopPreferences,
                crate::runtime::preferences::PreferencesError,
            >,
        >,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let shell = cx.weak_entity();
        let on_close = shell.clone();
        window.on_window_should_close(cx, move |window, cx| {
            let shell = on_close.clone();
            window.defer(cx, move |window, cx| {
                let _ = shell.update(cx, |this, cx| this.window_close(window, cx));
            });
            false
        });
        let close_guard = close::install(window, cx, move |window, cx| {
            let shell = shell.clone();
            // A close action can originate inside a Shell listener. Defer the
            // final snapshot so the entity is no longer borrowed by that action.
            window.defer(cx, move |window, cx| {
                let _ = shell.update(cx, |this, cx| this.finish_close(window, cx));
            });
        });
        cx.set_global(Language::English);
        theme::apply(Preference::Light, window, cx);
        let appearance = cx.observe_window_appearance(window, |this, window, cx| {
            if this.preference == Preference::System {
                theme::apply(this.preference, window, cx);
                theme::apply_typography(&this.typography, cx);
                this.notify_chrome(cx);
                cx.notify();
            }
        });
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.close_environment_menu(false, window, cx);
            } else {
                this.refresh_workbench_login(cx);
            }
            if window.is_window_active() && window.focused(cx).is_none() {
                this.focus_main(window, cx);
            }
        });
        // 材质重新查询（R1 高对比度与系统透明效果）：窗口激活、系统明暗变化，
        // 以及下方 system_settings 的系统设置变化；与上面的外壳观察者分开登记。
        let material_requery = [
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.requery_material(window, cx);
                }
            }),
            cx.observe_window_appearance(window, |this, window, cx| {
                this.requery_material(window, cx);
            }),
        ];
        // 必须晚于上面的外观观察者：跟随系统时先重套主题，再写 DWM 明暗。
        let dark_mode = theme::dark_mode::attach(window, cx);
        // 唯一的系统设置源：同一批事件先重新解析材质，再写 DWM 明暗。
        let system_settings = crate::system_settings::watch(window, cx, |this, window, cx| {
            this.requery_material(window, cx);
            theme::dark_mode::on_settings_change(window, cx);
        });
        let remote = cx.new(|cx| {
            crate::features::environments::remote::RemoteView::new(services.clone(), window, cx)
        });
        remote.update(cx, |view, _| view.shell_controlled = true);
        let environment_request = cx.subscribe(
            &remote,
            |this, _, event: &crate::features::environments::remote::EnvironmentRequest, cx| {
                // 原生事件回到 shell 后，复用统一的草稿与作业确认。
                this.active_environment.menu = false;
                this.active_environment.pending_request = Some(event.0.clone());
                this.notify_chrome(cx);
                cx.notify();
            },
        );
        let remote_observation = cx.observe(&remote, |this, _, cx| {
            this.notify_chrome(cx);
            cx.notify();
        });
        let window_bounds = cx.observe_window_bounds(window, |this, window, cx| {
            this.window_bounds_changed(window, cx);
        });
        let weak_shell = cx.weak_entity();
        let sidebar = cx.new(|_| sidebar::SidebarView::new(weak_shell.clone()));
        let status_bar = cx.new(|cx| status::StatusBarView::new(weak_shell.clone(), cx));
        let lens_bar = cx.new(|cx| page_header::LensBar::new(weak_shell, cx));
        let configurations =
            cx.new(|cx| ConfigurationApp::new_deferred(services.clone(), window, cx));
        let mut history_visible = false;
        let configuration_observation =
            cx.observe(&configurations, move |_, configurations, cx| {
                let visible = configurations.read(cx).showing_history(cx);
                if visible != history_visible {
                    history_visible = visible;
                    cx.notify();
                }
            });
        let jobs = cx.new(|cx| crate::features::jobs::JobsView::new(services.clone(), window, cx));
        let jobs_navigation = cx.subscribe_in(
            &jobs,
            window,
            |this, _, _: &crate::features::jobs::InstallRequested, window, cx| {
                this.go(Destination::Usage, Lens::Install, window, cx)
            },
        );
        let overview =
            cx.new(|cx| crate::features::overview::OverviewView::new(services.clone(), cx));
        let checkin =
            cx.new(|cx| crate::features::checkin::CheckinView::new(services.clone(), window, cx));
        let checkin_preferences = cx.subscribe_in(
            &checkin,
            window,
            |this, _, event: &crate::features::checkin::CatalogPreferencesChanged, window, cx| {
                if this.checkin_favorites == event.favorites
                    && this.checkin_catalog_view == event.view
                {
                    return;
                }
                this.checkin_favorites = event.favorites.clone();
                this.checkin_catalog_view = event.view;
                this.save_preferences(this.preference_snapshot(cx), window, cx);
            },
        );
        let checkin_profile_draft = cx.subscribe_in(
            &checkin,
            window,
            |this, _, draft: &crate::features::checkin::PlatformProfileDraft, window, cx| {
                this.request_profile_draft(draft.clone(), window, cx);
            },
        );
        let mut shell = Self {
            active_environment: environment::ActiveEnvironment::new(services.clone(), window, cx),
            _environment_request: environment_request,
            remote,
            _remote_observation: remote_observation,
            configurations,
            _configuration_observation: configuration_observation,
            converter: cx
                .new(|cx| crate::features::converter::Converter::new(services.clone(), window, cx)),
            platforms: cx.new(|cx| {
                crate::features::platforms::PlatformsView::new(services.clone(), window, cx)
            }),
            insights: cx.new(|cx| {
                crate::features::insights::InsightsView::new(services.clone(), window, cx)
            }),
            resources: cx.new(|cx| {
                crate::features::resources::ResourcesView::new(services.clone(), window, cx)
            }),
            mcp: cx.new(|cx| crate::features::mcp::McpView::new(services.clone(), window, cx)),
            jobs,
            _jobs_navigation: jobs_navigation,
            install: cx
                .new(|cx| crate::features::install::InstallView::new(services.clone(), window, cx)),
            monitoring: cx.new(|cx| {
                crate::features::monitoring::MonitoringView::new(services.clone(), window, cx)
            }),
            checkin,
            _checkin_preferences: checkin_preferences,
            _checkin_profile_draft: checkin_profile_draft,
            sync: cx.new(|cx| crate::features::sync::SyncView::new(services.clone(), window, cx)),
            overview,
            workbench: cx
                .new(|cx| crate::features::workbench::WorkbenchView::new(services.clone(), cx)),
            environments: cx.new(|cx| {
                crate::features::environments::EnvironmentView::new(services.clone(), cx)
            }),
            destination: Destination::Dashboard,
            lens: Lens::Primary,
            settings_nav: settings::Navigation::new(window, cx),
            preference: Preference::Light,
            accent_preset: theme::AccentPreset::Default,
            accent_follow_os: false,
            checkin_favorites: Vec::new(),
            checkin_catalog_view: crate::runtime::preferences::CheckinCatalogView::Grid,
            typography: Default::default(),
            close_guard,
            lifecycle: lifecycle::Lifecycle::new(&services, window, cx),
            notifications: notifications::Notifications::new(&services, window, cx),
            preferences_requests: crate::runtime::preferences::PreferencesRequests::new(&services),
            preferences_task: None,
            preferences_busy: false,
            preferences_loaded: false,
            preferences_failed: false,
            preferences_generation: 0,
            preferences_closing: false,
            window_placement: None,
            window_state_task: None,
            _window_bounds: window_bounds,
            reveal_preferences_after_save: false,
            fixture: services.is_fixture(),
            fixture_settings: services.allow_fixture_settings(
                std::env::var_os("CCR_FIXTURE_SETTINGS").is_some_and(|value| value == "1"),
            ),
            slow_fixture: services.is_slow_fixture(),
            sidebar,
            status_bar,
            lens_bar,
            navigation_decision: None,
            pending_profile_draft: None,
            navigation_generation: 0,
            leave_focus: cx.focus_handle().tab_stop(false),
            navigation_focus: cx.focus_handle().tab_stop(false),
            main_focus: cx.focus_handle().tab_stop(false),
            status_focus: cx.focus_handle(),
            _appearance: appearance,
            _activation: activation,
            _material_requery: material_requery,
            _dark_mode: dark_mode,
            _system_settings: system_settings,
        };
        let lens: gpui_kit::AnyView = shell.lens_bar.clone().into();
        shell
            .overview
            .update(cx, |view, _| view.embed_lens(lens.clone()));
        shell
            .monitoring
            .update(cx, |view, _| view.embed_lens(lens.clone()));
        shell
            .mcp
            .update(cx, |view, _| view.embed_lens(lens.clone()));
        shell.converter.update(cx, |view, _| view.embed_lens(lens));
        match preferences {
            Some(preferences) => shell.accept_loaded_preferences(preferences, window, cx),
            None => shell.load_preferences(window, cx),
        }
        shell.publish_tray_status(cx);
        shell.update_startup(None, cx);
        shell.remote.update(cx, |view, cx| view.refresh(cx));

        shell
    }

    #[cfg(test)]
    pub(crate) fn environment_probe(
        &self,
        cx: &Context<Self>,
    ) -> crate::features::environments::EnvironmentProbe {
        self.environments.read(cx).probe()
    }

    #[cfg(test)]
    pub(crate) fn insights_view(&self) -> Entity<crate::features::insights::InsightsView> {
        self.insights.clone()
    }

    fn nav_items() -> [(&'static str, Destination, &'static str, &'static str); 13] {
        [
            (
                "nav-dashboard",
                Destination::Dashboard,
                "Overview",
                "运行概览",
            ),
            (
                "nav-agent-sessions",
                Destination::AgentSessions,
                "Agent sessions",
                "Agent 会话",
            ),
            (
                "nav-mcp-manager",
                Destination::McpManager,
                "MCP Manager",
                "MCP 管理",
            ),
            (
                "nav-claude-code",
                Destination::ClaudeCode,
                "Claude Code",
                "Claude Code",
            ),
            ("nav-codex", Destination::Codex, "Codex", "Codex"),
            ("nav-grok", Destination::Grok, "Grok", "Grok"),
            (
                "nav-antigravity",
                Destination::Antigravity,
                "Antigravity",
                "Antigravity",
            ),
            (
                "nav-opencode",
                Destination::OpenCode,
                "OpenCode",
                "OpenCode",
            ),
            ("nav-commands", Destination::Commands, "Commands", "命令"),
            ("nav-checkin", Destination::Checkin, "Check-ins", "签到管理"),
            ("nav-sync", Destination::Sync, "Sync", "同步"),
            ("nav-usage", Destination::Usage, "Usage", "用量"),
            ("nav-settings", Destination::Settings, "Settings", "设置"),
        ]
    }

    fn go(
        &mut self,
        destination: Destination,
        lens: Lens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_environment_menu(false, window, cx);
        if self.destination == destination && self.lens == lens {
            return;
        }
        self.navigation_generation += 1;
        self.pending_profile_draft = None;
        if (self.lens == Lens::Profiles && self.configurations.read(cx).has_dirty_draft(cx))
            || (self.lens == Lens::Auth && self.platforms.read(cx).account_draft_dirty(cx))
            || (self.destination == Destination::Settings
                && self.remote.read(cx).has_environment_draft(cx))
        {
            self.navigation_decision = Some(navigation_guard::Decision {
                settings_tab: None,
                search_jump: None,
                destination,
                lens,
                generation: self.navigation_generation,
                enter: true,
                return_focus: window.focused(cx),
            });
            self.notify_chrome(cx);
            cx.notify();
            return;
        }
        if self.destination == Destination::Settings && destination != Destination::Settings {
            self.leave_settings(window, cx);
            self.remote.update(cx, |view, cx| {
                view.discard_for_environment_switch(window, cx)
            });
        }
        self.destination = destination;
        self.lens = lens;
        self.park(window, cx);
        self.activate(window, cx);
        self.notify_chrome(cx);
        cx.notify();
    }

    pub(super) fn request_profile_draft(
        &mut self,
        draft: crate::features::checkin::PlatformProfileDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let destination = match draft.platform {
            Platform::Claude => Destination::ClaudeCode,
            Platform::Codex => Destination::Codex,
            _ => return,
        };
        self.close_environment_menu(false, window, cx);
        // 无论当前处于哪个页面，只要配置页或当前页有未保存草稿，先走统一的放弃确认保护。
        if self.configurations.read(cx).has_dirty_draft(cx)
            || (self.lens == Lens::Auth && self.platforms.read(cx).account_draft_dirty(cx))
            || (self.destination == Destination::Settings
                && self.remote.read(cx).has_environment_draft(cx))
        {
            self.navigation_generation += 1;
            self.pending_profile_draft = Some((self.navigation_generation, draft));
            self.navigation_decision = Some(navigation_guard::Decision {
                settings_tab: None,
                search_jump: None,
                destination,
                lens: Lens::Profiles,
                generation: self.navigation_generation,
                enter: true,
                return_focus: window.focused(cx),
            });
            self.notify_chrome(cx);
            cx.notify();
            return;
        }
        self.go(destination, Lens::Profiles, window, cx);
        self.apply_profile_draft(draft, window, cx);
    }

    pub(super) fn apply_profile_draft(
        &mut self,
        draft: crate::features::checkin::PlatformProfileDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let env_label = self.environment_name(cx);
        self.configurations.update(cx, |view, cx| {
            view.open_prefilled_draft(draft, env_label, window, cx);
        });
        self.notify_chrome(cx);
        cx.notify();
    }

    fn park(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.checkin.update(cx, |view, cx| view.suspend(cx));
        self.environments.update(cx, |view, cx| view.suspend(cx));
        self.park_environment(window, cx);
    }
    fn park_environment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.configurations
            .update(cx, |view, cx| view.leave(window, cx));
        self.converter.update(cx, |view, cx| view.leave(window, cx));
        self.platforms.update(cx, |view, cx| view.leave(window, cx));
        self.insights.update(cx, |view, cx| view.suspend(cx));
        self.resources.update(cx, |view, cx| view.leave(window, cx));
        self.mcp.update(cx, |view, cx| view.suspend(cx));
        self.jobs.update(cx, |view, cx| view.suspend(cx));
        self.install.update(cx, |view, cx| view.suspend(cx));
        self.monitoring.update(cx, |view, cx| view.suspend(cx));
        self.sync.update(cx, |view, cx| view.suspend(window, cx));
        self.overview.update(cx, |view, cx| view.suspend(cx));
        self.workbench.update(cx, |view, cx| view.suspend(cx));
    }

    fn activate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.preferences_loaded || self.active_environment.switching {
            return;
        }
        if self.destination == Destination::Settings {
            self.remote.update(cx, |view, cx| view.refresh(cx));
        }
        if self.lens == Lens::Profiles && self.configurations.read(cx).showing_history(cx) {
            return;
        }
        let usage_report = (self.destination == Destination::Usage && self.lens == Lens::Primary)
            || self.lens == Lens::Usage;
        if usage_report && self.active_environment.is_ssh() {
            let environment = self.active_environment.id.clone();
            let name = self.environment_name(cx);
            self.insights.update(cx, |view, _| {
                view.set_import_environment_name(environment, name);
            });
        }
        if self.active_environment.is_ssh()
            && !self.independent_destination()
            && (!self.remote_configuration_destination()
                || self.active_environment.state != environment::ConnectionState::Connected)
        {
            if self.destination == Destination::Usage && self.lens == Lens::Install {
                self.install
                    .update(cx, |view, cx| view.refresh_retained(cx));
            } else if (self.destination == Destination::Usage && self.lens == Lens::Primary)
                || self.lens == Lens::Usage
            {
                self.insights
                    .update(cx, |view, cx| view.observe_retained_import(cx));
            }
            return;
        }
        if self.active_environment.is_ssh()
            && self.lens == Lens::Primary
            && (self.platform().is_some() || self.destination == Destination::Dashboard)
        {
            let scope = self.platform();
            self.overview
                .update(cx, |view, cx| view.open_remote(scope, cx));
            return;
        }
        match self.lens {
            Lens::Extensions => {
                if let Some(platform) = self.platform() {
                    self.resources
                        .update(cx, |view, cx| view.open_extensions(platform, window, cx));
                }
            }
            Lens::Providers | Lens::Models => {
                if let Some(platform) = self.platform() {
                    let surface = if self.lens == Lens::Providers {
                        Surface::Providers
                    } else {
                        Surface::Models
                    };
                    self.platforms
                        .update(cx, |view, cx| view.open(platform, surface, window, cx));
                }
            }
            Lens::Profiles => {
                if let Some(platform) = self.platform() {
                    self.configurations
                        .update(cx, |view, cx| view.open_platform(platform, window, cx));
                }
            }
            Lens::Auth => {
                if let Some(platform) = self.platform() {
                    self.platforms.update(cx, |view, cx| {
                        view.open(platform, Surface::Auth, window, cx)
                    });
                }
            }
            Lens::Mcp => {
                if let Some(platform) = self.platform() {
                    self.mcp
                        .update(cx, |view, cx| view.open_platform(platform, cx));
                }
            }
            Lens::Usage | Lens::Sessions => {
                if let Some(platform) = self.platform() {
                    let page = if self.lens == Lens::Sessions {
                        InsightsPage::Sessions
                    } else {
                        InsightsPage::Usage
                    };
                    self.insights.update(cx, |view, cx| {
                        view.open_platform(page, platform, window, cx)
                    });
                }
            }
            Lens::Converter => {}
            Lens::Install => self.install.update(cx, |view, cx| view.refresh(cx)),
            Lens::Monitoring => self.monitoring.update(cx, |view, cx| view.refresh(cx)),
            Lens::Files => {
                if let Some(platform) = self.files_platform() {
                    self.resources
                        .update(cx, |view, cx| view.open_platform(platform, window, cx));
                }
            }
            Lens::Accounts => {
                if let Some((platform, surface)) = self.account_target() {
                    self.platforms
                        .update(cx, |view, cx| view.open(platform, surface, window, cx));
                }
            }
            Lens::Primary => self.activate_primary(window, cx),
        }
    }

    fn activate_primary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.destination {
            // 平台目的地的首个 tab 一律是工作台。
            Destination::ClaudeCode
            | Destination::Codex
            | Destination::Grok
            | Destination::OpenCode
            | Destination::Antigravity => {
                if let Some(platform) = self.platform() {
                    self.workbench
                        .update(cx, |view, cx| view.open(platform, cx));
                }
            }
            Destination::Dashboard => self.overview.update(cx, |view, cx| view.refresh(cx)),
            Destination::AgentSessions => self.insights.update(cx, |view, cx| {
                view.open_global(InsightsPage::Sessions, window, cx)
            }),
            Destination::Usage => self.insights.update(cx, |view, cx| {
                view.open_global(InsightsPage::Usage, window, cx)
            }),
            Destination::Commands => {
                let environment = self.environment_name(cx);
                self.jobs.update(cx, |view, cx| {
                    view.set_environment_name(environment);
                    view.open(cx);
                });
            }
            Destination::McpManager => self.mcp.update(cx, |view, cx| view.open_global(cx)),
            Destination::Checkin => self.checkin.update(cx, |view, cx| view.refresh(cx)),
            Destination::Sync => {
                let environment = self.environment_name(cx);
                self.sync.update(cx, |view, cx| view.open(environment, cx));
            }
            Destination::Settings => {
                self.refresh_workbench_login(cx);
                self.environments.update(cx, |view, cx| view.refresh(cx));
            }
        }
    }

    fn account_target(&self) -> Option<(Platform, Surface)> {
        match self.destination {
            Destination::ClaudeCode => Some((Platform::Claude, Surface::Settings)),
            Destination::Codex => Some((Platform::Codex, Surface::Settings)),
            Destination::Grok => Some((Platform::Grok, Surface::Settings)),
            Destination::OpenCode => Some((Platform::OpenCode, Surface::Settings)),
            Destination::Antigravity => Some((Platform::Gemini, Surface::LegacySettings)),
            _ => None,
        }
    }

    fn files_platform(&self) -> Option<Platform> {
        match self.destination {
            Destination::ClaudeCode => Some(Platform::Claude),
            Destination::Codex => Some(Platform::Codex),
            Destination::Antigravity => Some(Platform::Gemini),
            Destination::OpenCode => Some(Platform::OpenCode),
            _ => None,
        }
    }

    fn focus_main(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_environment.is_ssh()
            && !self.independent_destination()
            && !self.remote_configuration_destination()
        {
            window.focus(&self.main_focus, cx);
            window.focus_next(cx);
            return;
        }
        if self.active_environment.is_ssh()
            && self.lens == Lens::Primary
            && (self.platform().is_some() || self.destination == Destination::Dashboard)
        {
            self.overview
                .update(cx, |view, cx| view.focus_main(window, cx));
            return;
        }
        match self.lens {
            Lens::Extensions => self
                .resources
                .update(cx, |view, cx| view.focus_main(window, cx)),
            Lens::Providers | Lens::Models => self
                .platforms
                .update(cx, |view, cx| view.focus_main(window, cx)),
            Lens::Profiles => self
                .configurations
                .update(cx, |view, cx| view.focus_main(window, cx)),
            Lens::Auth => self
                .platforms
                .update(cx, |view, cx| view.focus_main(window, cx)),
            Lens::Mcp => self.mcp.update(cx, |view, cx| view.focus_main(window, cx)),
            Lens::Usage | Lens::Sessions => self
                .insights
                .update(cx, |view, cx| view.focus_main(window, cx)),
            Lens::Converter => self
                .converter
                .update(cx, |view, cx| view.focus_main(window, cx)),
            Lens::Install => self
                .install
                .update(cx, |view, cx| view.focus_main(window, cx)),
            Lens::Monitoring => self
                .monitoring
                .update(cx, |view, cx| view.focus_main(window, cx)),
            Lens::Files => self
                .resources
                .update(cx, |view, cx| view.focus_main(window, cx)),
            Lens::Accounts => self
                .platforms
                .update(cx, |view, cx| view.focus_main(window, cx)),
            Lens::Primary => match self.destination {
                Destination::Dashboard => self
                    .overview
                    .update(cx, |view, cx| view.focus_main(window, cx)),
                Destination::AgentSessions | Destination::Usage => self
                    .insights
                    .update(cx, |view, cx| view.focus_main(window, cx)),
                Destination::ClaudeCode
                | Destination::Codex
                | Destination::Grok
                | Destination::OpenCode
                | Destination::Antigravity => self
                    .workbench
                    .update(cx, |view, cx| view.focus_main(window, cx)),
                Destination::Commands => {
                    self.jobs.update(cx, |view, cx| view.focus_main(window, cx));
                }
                Destination::McpManager => {
                    self.mcp.update(cx, |view, cx| view.focus_main(window, cx));
                }
                Destination::Checkin => {
                    self.checkin
                        .update(cx, |view, cx| view.focus_main(window, cx));
                }
                Destination::Sync => {
                    self.sync.update(cx, |view, cx| view.focus_main(window, cx));
                }
                Destination::Settings => {
                    window.focus(&self.main_focus, cx);
                    window.focus_next(cx);
                }
            },
        }
    }

    fn region(&mut self, backward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let in_nav = self.navigation_focus.contains_focused(window, cx);
        let in_status = self.status_focus.contains_focused(window, cx);
        let target = if backward {
            if in_nav {
                2
            } else if in_status {
                1
            } else {
                0
            }
        } else if in_nav {
            1
        } else if in_status {
            0
        } else {
            2
        };
        match target {
            0 => {
                window.focus(&self.navigation_focus, cx);
                window.focus_next(cx);
            }
            1 => {
                if backward
                    && self.destination == Destination::Commands
                    && self.lens == Lens::Primary
                    && (!self.active_environment.is_ssh()
                        || self.active_environment.state == environment::ConnectionState::Connected)
                {
                    self.jobs
                        .update(cx, |view, cx| view.focus_main_end(window, cx));
                } else {
                    self.focus_main(window, cx);
                }
            }
            _ => window.focus(&self.status_focus, cx),
        }
        cx.notify();
    }

    /// 嵌入式目的地：页面把外壳的 [`page_header::LensBar`] 放进自己的标题行。
    /// MCP 管理的两个 lens（MCP 管理 / 配置转换）都有嵌入槽；平台目的地不在此列，
    /// 它们由页头按任务分组渲染自己的文字 tab。
    fn embeds_lens(&self) -> bool {
        matches!(
            self.destination,
            Destination::Dashboard | Destination::McpManager
        )
    }

    /// 非平台目的地但由外壳工具栏渲染 `#lens-navigation` 胶囊（如用量页或 SSH 未连接时的 MCP 管理）。
    pub(super) fn toolbar_capsule(&self) -> bool {
        self.platform().is_none()
            && (!self.embeds_lens()
                || (self.destination == Destination::McpManager
                    && self.active_environment.is_ssh()
                    && (self.active_environment.state != environment::ConnectionState::Connected
                        || self.active_environment.switching)
                    && self.lens == Lens::Primary))
    }

    fn toolbar(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.active_environment.is_ssh()
            && !self.independent_destination()
            && self.destination != Destination::Commands
            && self.destination != Destination::McpManager
            && self.destination != Destination::Usage
            && self.platform().is_none()
        {
            return None;
        }
        let platform_mode = self.platform().is_some();
        if !platform_mode && (!self.toolbar_capsule() || self.lens_items(cx).is_none()) {
            return None;
        }
        let layout_key =
            page_header::ToolbarLayoutKey::for_window(self.destination, platform_mode, window, cx);
        if let Some(height) = self.lens_bar.read(cx).measured_toolbar_height(layout_key) {
            Some(
                self.lens_bar
                    .clone()
                    .cached(
                        gpui_kit::StyleRefinement::default()
                            .w_full()
                            .h(height)
                            .flex_shrink_0(),
                    )
                    .into_any_element(),
            )
        } else {
            Some(self.lens_bar.clone().into_any_element())
        }
    }

    /// Lens options for the current destination: grouped platform tabs, or the
    /// capsule options of a non-platform destination.
    fn lens_items(&self, _cx: &gpui_kit::App) -> Option<Vec<LensItem>> {
        let remote = self.active_environment.is_ssh();
        Some(match self.destination {
            // 平台目的地在远程环境下也保留分组 tab；其余目的地远程时不渲染胶囊。
            Destination::ClaudeCode
            | Destination::Codex
            | Destination::Grok
            | Destination::OpenCode
            | Destination::Antigravity => self.platform_items(),
            _ if remote
                && !self.independent_destination()
                && self.destination != Destination::McpManager
                && self.destination != Destination::Usage
                && self.destination != Destination::Dashboard =>
            {
                return None;
            }
            Destination::Usage => vec![
                ("tool-report", Lens::Primary, "Usage", "用量"),
                (
                    "tool-install",
                    Lens::Install,
                    "Install llmusage",
                    "安装 llmusage",
                ),
            ],
            Destination::McpManager => vec![
                ("tool-mcp", Lens::Primary, "MCP Manager", "MCP 管理"),
                (
                    "tool-converter",
                    Lens::Converter,
                    "Configuration converter",
                    "配置转换",
                ),
            ],
            Destination::Dashboard => vec![
                ("tool-overview", Lens::Primary, "Overview", "运行概览"),
                (
                    "tool-monitoring",
                    Lens::Monitoring,
                    "Monitoring",
                    "全局监控",
                ),
            ],
            Destination::Commands
            | Destination::AgentSessions
            | Destination::Checkin
            | Destination::Sync
            | Destination::Settings => return None,
        })
    }

    fn body(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if !self.preferences_loaded && self.destination != Destination::Settings {
            return div()
                .p(px(24.))
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(text(
                    cx,
                    "Waiting for desktop preferences to resolve the execution environment.",
                    "正在等待桌面偏好，以确定当前执行环境。",
                ))
                .children(self.preferences_failed.then(|| {
                    semantics::button(
                        Button::new("environment-preferences-retry")
                            .label(text(cx, "Retry loading preferences", "重试加载偏好"))
                            .ghost()
                            .on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.load_preferences(window, cx)
                                }),
                            ),
                        false,
                        false,
                        cx,
                    )
                }))
                .into_any_element();
        }
        if self.lens == Lens::Profiles && self.configurations.read(cx).showing_history(cx) {
            return self.configurations.clone().into_any_element();
        }
        if self.active_environment.switching && !self.independent_destination() {
            return div()
                .p(px(24.))
                .child(text(
                    cx,
                    "Waiting for previous jobs to finish cleanup…",
                    "正在等待上一环境的作业完成清理…",
                ))
                .into_any_element();
        }
        if self.active_environment.is_ssh() && !self.independent_destination() {
            if !self.remote_configuration_destination() {
                return div().p(px(theme::CONTENT_PADDING)).flex().flex_col().gap(px(theme::CONTROL_GAP))
                .child(self.environment_status(cx))
                .child(text(cx,"Remote access is not available on this page yet. The selected SSH environment is retained; no local data is shown.","此页面尚未支持远程。当前 SSH 环境仍被保留，不显示本地数据。"))
                .child(self.environment_recovery(cx)).into_any_element();
            }
            if self.active_environment.state != environment::ConnectionState::Connected {
                let installation = (self.destination == Destination::Usage
                    && self.lens == Lens::Install
                    && self.install.read(cx).has_retained_status())
                .then(|| self.install.clone());
                let import = (((self.destination == Destination::Usage
                    && self.lens == Lens::Primary)
                    || self.lens == Lens::Usage)
                    && self.insights.read(cx).has_retained_import())
                .then(|| self.insights.clone());
                return div()
                    .p(px(theme::CONTENT_PADDING))
                    .flex()
                    .flex_col()
                    .gap(px(theme::CONTROL_GAP))
                    .child(self.environment_status(cx))
                    .child(text(
                        cx,
                        "Connect the current SSH host to load its configuration.",
                        "连接当前 SSH 主机后读取其配置。",
                    ))
                    .child(self.environment_recovery(cx))
                    .children(
                        (((self.destination == Destination::Usage && self.lens == Lens::Primary)
                            || self.lens == Lens::Usage)
                            && import.is_none())
                        .then(|| {
                            text(
                                cx,
                                "Usage import is unavailable until this SSH host is connected.",
                                "连接当前 SSH 主机后才能导入用量。",
                            )
                        }),
                    )
                    .children(installation)
                    .children(import)
                    .children((self.lens == Lens::Profiles).then_some(()).and_then(|()| {
                        self.configurations
                            .read(cx)
                            .prefilled_draft_notice(cx)
                            .map(|(source, env_label)| {
                                let line = if crate::locales::is_chinese(cx) {
                                    format!(
                                        "已保留来自 {source} 的未保存方案草稿（当前执行环境：{env_label}），连接此 SSH 主机后可补填密钥并保存。"
                                    )
                                } else {
                                    format!(
                                        "Unsaved profile draft from {source} is retained for active environment {env_label}. Connect this SSH host to enter your key and save."
                                    )
                                };
                                div()
                                    .id("profile-prefilled-draft-offline")
                                    .test_support()
                                    .role(gpui_kit::Role::Status)
                                    .aria_label(line.clone())
                                    .child(line)
                            })
                    }))
                    .children((self.lens == Lens::Profiles).then(|| {
                        let platform = self.platform().unwrap_or(Platform::Claude);
                        semantics::button(
                            Button::new("profile-history")
                                .label(text(
                                    cx,
                                    "Operation records (all platforms)",
                                    "操作记录（跨平台）",
                                ))
                                .ghost()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.configurations.update(cx, |view, cx| {
                                        view.open_history(platform, window, cx)
                                    });
                                    cx.notify();
                                })),
                            false,
                            false,
                            cx,
                        )
                    }))
                    .into_any_element();
            }
        }

        if self.active_environment.is_ssh()
            && self.lens == Lens::Primary
            && (self.platform().is_some() || self.destination == Destination::Dashboard)
        {
            return self.overview.clone().into_any_element();
        }
        match self.lens {
            Lens::Extensions => self.resources.clone().into_any_element(),
            Lens::Providers | Lens::Models => self.platforms.clone().into_any_element(),
            Lens::Profiles => self.configurations.clone().into_any_element(),
            Lens::Auth => self.platforms.clone().into_any_element(),
            Lens::Mcp => self.mcp.clone().into_any_element(),
            Lens::Usage | Lens::Sessions => self.insights.clone().into_any_element(),
            Lens::Converter => self.converter.clone().into_any_element(),
            Lens::Install => self.install.clone().into_any_element(),
            Lens::Monitoring => self.monitoring.clone().into_any_element(),
            Lens::Files => self.resources.clone().into_any_element(),
            Lens::Accounts => self.platforms.clone().into_any_element(),
            Lens::Primary => match self.destination {
                Destination::Dashboard => self.overview.clone().into_any_element(),
                Destination::AgentSessions | Destination::Usage => {
                    self.insights.clone().into_any_element()
                }
                Destination::ClaudeCode
                | Destination::Codex
                | Destination::Grok
                | Destination::OpenCode
                | Destination::Antigravity => self.workbench.clone().into_any_element(),
                Destination::Commands => self.jobs.clone().into_any_element(),
                Destination::Settings => self.settings(window, cx).into_any_element(),
                Destination::McpManager => self.mcp.clone().into_any_element(),
                Destination::Checkin => self.checkin.clone().into_any_element(),
                Destination::Sync => self.sync.clone().into_any_element(),
            },
        }
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame_start = crate::frame_diagnostics::begin_frame();
        window.set_rem_size(cx.theme().font_size);
        if self.overview.read(cx).has_pending() {
            let shell = cx.weak_entity();
            window.on_next_frame(move |window, cx| {
                let _ = shell.update(cx, |this, cx| {
                    let Some(link) = this.overview.update(cx, |view, _| view.take_pending()) else {
                        return;
                    };
                    let (destination, lens) = match link {
                        OverviewLink::Usage => (Destination::Usage, Lens::Primary),
                        OverviewLink::Commands => (Destination::Commands, Lens::Primary),
                        OverviewLink::Install => (Destination::Usage, Lens::Install),
                        OverviewLink::Sessions => (Destination::AgentSessions, Lens::Primary),
                    };
                    this.go(destination, lens, window, cx);
                });
            });
        }
        let diag = crate::frame_diagnostics::overrides();
        let sidebar_width = theme::sidebar_width(window.viewport_size().width);
        // 诊断跳过材质时，材质入口已强制安装不透明链，这里只读当前链。
        let sheet_bg = theme::layers(cx).sheet.color();
        let navigation = self.sidebar.clone().cached(
            gpui_kit::StyleRefinement::default()
                .w(px(sidebar_width))
                .h_full()
                .flex_shrink_0(),
        );
        let tools = if diag.skip_chrome {
            None
        } else {
            self.toolbar(window, cx)
        };
        if let Some(id) = self.active_environment.pending_request.take() {
            self.request_environment(id, window, cx);
        }
        let body = if let Some(panel) = self.environment_panel(window, cx) {
            panel
        } else if self.navigation_decision.is_some() {
            self.confirm_navigation(window, cx)
        } else {
            self.body(window, cx)
        };
        let mut page = div()
            .id(self.destination.page_id())
            .test_support()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col();
        if let Some(tools) = tools {
            page = page.child(tools);
        }
        let content = page.child(div().flex_1().min_h_0().child(body));
        let status_bar = self.status_bar.clone().cached(
            gpui_kit::StyleRefinement::default()
                .w_full()
                .h(px(theme::STATUS_HEIGHT))
                .flex_shrink_0(),
        );
        let workspace = div()
            .id("application-sheet")
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            // 内容区 sheet 与侧栏共用雾面层，顶边与起始边各 1px sheet-edge 细线；顶角齐平，不画阴影。
            .bg(sheet_bg)
            .border_t(px(theme::SHEET_EDGE))
            .border_l(px(theme::SHEET_EDGE))
            .border_color(cx.theme().border)
            .child(
                div()
                    .id("shell-main")
                    .role(gpui_kit::Role::Main)
                    .aria_label(text(cx, "Workspace", "工作区"))
                    .track_focus(&self.main_focus)
                    .tab_stop(false)
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(content),
            )
            .child(status_bar);
        let workspace = workspace.children(self.environment_menu(window, cx));
        let frame = div()
            .id("application-frame")
            .size_full()
            .flex()
            .relative()
            .text_color(cx.theme().foreground)
            .font(theme::body_font(cx))
            .text_size(cx.theme().font_size)
            .on_key_down(
                cx.listener(|this, event: &gpui_kit::KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape"
                        && (this.active_environment.menu
                            || this.active_environment.pending.is_some()
                            || this.active_environment.probe.is_some())
                    {
                        this.dismiss_environment(window, cx);
                        cx.notify();
                        cx.stop_propagation();
                        return;
                    }
                    if event.keystroke.key == "f6" {
                        this.close_environment_menu(true, window, cx);
                        this.region(event.keystroke.modifiers.shift, window, cx);
                        cx.stop_propagation();
                        return;
                    }
                    if this.destination == Destination::Settings
                        && this.navigation_decision.is_none()
                        && this.handle_settings_shortcut(event, window, cx)
                    {
                        cx.stop_propagation();
                    }
                }),
            );
        let frame = frame.child(navigation).child(workspace);
        // 外壳根不画底色：Mica 时窗口材质透出，不透明时由 Root 插件铺 window-bg。
        let root = div().id("ccr-shell").relative().size_full().child(frame);
        if let Some(started_at) = frame_start {
            root.child(crate::frame_diagnostics::end_frame_marker(started_at))
        } else {
            root
        }
    }
}
