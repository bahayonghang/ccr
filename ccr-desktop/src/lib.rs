pub mod app;
pub mod assets;
pub mod features;
pub mod frame_diagnostics;
pub mod locales;
pub mod material;
pub mod probe;
pub mod runtime;
pub mod shell;
pub mod system_settings;
#[cfg(test)]
mod test_window;
pub mod theme;

use ccr_app::runtime::{Completion, TaskEvent, TaskSubscription};
use gpui_kit::{AppContext, QuitMode, TitlebarOptions, WindowOptions, px, size};
use runtime::{
    insights::{InitialWorkbench, InsightsRequests},
    preferences::{DesktopPreferences, PreferencesError, PreferencesRequests},
};

fn window_options(preferences: Option<&DesktopPreferences>, cx: &gpui_kit::App) -> WindowOptions {
    WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some("CCR Desktop (GPUI)".into()),
            ..Default::default()
        }),
        window_bounds: Some(shell::window_state::restore(
            preferences.and_then(|value| value.window),
            cx,
        )),
        window_min_size: Some(size(px(theme::MIN_WIDTH), px(theme::MIN_HEIGHT))),
        // 首帧之前就按材质计划设定窗口背景，避免先白后 Mica 的闪烁。
        window_background: material::window_background(material::plan(cx)),
        app_id: Some("io.github.ccr.gpui".into()),
        ..Default::default()
    }
}

type InitialOverview = (InsightsRequests, InitialWorkbench);
type WindowInput = (DesktopPreferences, Option<InitialOverview>);
// 运行时共享终态，只有创建窗口的消费者能取走首读订阅。
type WindowRead = TaskSubscription<std::sync::Mutex<Option<WindowInput>>, PreferencesError>;

struct PendingWindow {
    services: runtime::Services,
    read: Option<WindowRead>,
}

impl PendingWindow {
    fn start(services: runtime::Services) -> Self {
        let source = services.clone();
        let read = PreferencesRequests::new(&services)
            .load_with(move |preferences| {
                let requests = InsightsRequests::new(&source);
                let initial = InitialWorkbench::start(&requests, &preferences.environment)
                    .map(|read| (requests, read));
                std::sync::Mutex::new(Some((preferences, initial)))
            })
            .ok();
        Self { services, read }
    }

    async fn input(&mut self) -> Result<WindowInput, PreferencesError> {
        let read = self.read.as_mut().ok_or(PreferencesError::Storage)?;
        while let Some(event) = read.next().await {
            if let TaskEvent::Terminal(result) = event {
                return match result.as_ref() {
                    Completion::Success(input) => input
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .take()
                        .ok_or(PreferencesError::Storage),
                    Completion::Failed(error) => Err(*error),
                    _ => Err(PreferencesError::Storage),
                };
            }
        }
        Err(PreferencesError::Storage)
    }
}

async fn open_app_window(
    mut pending: PendingWindow,
    cx: &mut gpui_kit::AsyncApp,
) -> Result<(gpui_kit::AnyWindowHandle, gpui_kit::Entity<shell::Shell>), String> {
    let (loaded, initial) = match pending.input().await {
        Ok((preferences, initial)) => (Ok(preferences), initial),
        Err(error) => (Err(error), None),
    };
    let services = pending.services;
    cx.update(|cx| {
        // 开窗前按已保存的材质与 OLED 偏好解析材质，首帧即为正确的背景与 token 链。
        let material_request = loaded
            .as_ref()
            .map(runtime::preferences::DesktopPreferences::material_request)
            .unwrap_or_default();
        material::init_with_request(material_request, cx);
        let mut options = window_options(loaded.as_ref().ok(), cx);
        if let Some(title) = services.benchmark_title()
            && let Some(titlebar) = &mut options.titlebar
        {
            titlebar.title = Some(title.into());
        }
        gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| shell::Shell::build(services, Some(loaded), initial, window, cx))
        })
    })
    .await
    .map_err(|error| error.to_string())
}

/// Initialize GPUI Kit and the application theme for this process.
///
/// The interface is always laid out left to right; this application does not
/// support right-to-left locales.
pub fn init_ui(cx: &mut gpui_kit::App) {
    init_kit(cx);
    material::init(cx);
}

fn init_kit(cx: &mut gpui_kit::App) {
    gpui_kit::init(cx);
    // kit 0.10 起 Base 按系统首选语言推导布局方向，RTL 系统会镜像整个界面；本应用不支持 RTL，显式锁回 LTR。
    gpui_kit::base::LayoutDirection::Ltr.set_global(cx);
    theme::init(cx);
}

fn install_shutdown(cx: &mut gpui_kit::App, runtime: ccr_app::runtime::RuntimeHandle) {
    cx.set_quit_mode(QuitMode::LastWindowClosed);
    cx.on_app_quit(move |_| {
        let runtime = runtime.clone();
        async move { runtime.shutdown().await }
    })
    .detach();
}

fn finish_shutdown(owner: ccr_app::runtime::RuntimeOwner, services: Option<runtime::Services>) {
    // GPUI 的退出观察者只有 200ms。事件循环结束后仍需等已派发的任务返回实际终态。
    owner.shutdown_after(async move {
        if let Some(services) = services {
            services.disconnect_ssh().await;
        }
    });
}

#[cfg(any(test, windows))]
#[derive(Clone, Copy, PartialEq, Eq)]
enum LaunchOrigin {
    Manual,
    Login,
}

#[cfg(any(test, windows))]
enum SessionSlot<T> {
    First(T),
    Occupied(LaunchOrigin, T),
    Unavailable,
}

#[cfg(any(test, windows))]
enum LaunchDecision<T> {
    Hold(T),
    Independent,
    Skip,
}

#[cfg(any(test, windows))]
fn reserve_instance<T>(
    mode: &runtime::LaunchMode,
    origin: LaunchOrigin,
    acquire: impl FnOnce(LaunchOrigin) -> SessionSlot<T>,
) -> LaunchDecision<T> {
    use LaunchDecision::{Hold, Independent, Skip};
    use LaunchOrigin::Manual;
    use SessionSlot::{First, Occupied, Unavailable};
    use runtime::{ConfigSource::Local, LaunchMode};
    match mode {
        LaunchMode::App(Local) | LaunchMode::AppWithInsights { source: Local, .. } => {
            match (origin, acquire(origin)) {
                (_, First(guard)) | (Manual, Occupied(Manual, guard)) => Hold(guard),
                (Manual, Unavailable) => Independent,
                _ => Skip,
            }
        }
        _ => Independent,
    }
}

pub fn run() {
    if let Some(code) = runtime::jobs::fixture_child_mode(std::env::args_os().skip(1)) {
        std::process::exit(code);
    }
    run_desktop(
        std::env::args_os().skip(1).collect(),
        runtime::Services::new,
    );
}

/// Launch the marked Windows lifecycle fixture without a local configuration fallback.
#[cfg(all(windows, feature = "native-lifecycle-fixture"))]
pub fn run_lifecycle_fixture() {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let Some(fixture) = std::env::current_exe()
        .ok()
        .and_then(|exe| runtime::lifecycle_fixture::LifecycleFixture::prepare(&exe, &args))
    else {
        eprintln!("Invalid or missing CCR lifecycle fixture.");
        std::process::exit(2);
    };
    // 两个入口共用登录参数解析和会话去重。此入口只能构造隔离的夹具服务。
    run_desktop(args, move |executor, _| fixture.services(executor));
}

fn run_desktop(
    mut arguments: Vec<std::ffi::OsString>,
    app_services: impl FnOnce(
        ccr_app::runtime::RuntimeHandle,
        runtime::ConfigSource,
    ) -> runtime::Services
    + 'static,
) {
    let autostart = cfg!(windows) && arguments.len() == 1 && arguments[0] == "--autostart";
    if autostart {
        arguments.clear();
    }
    let mode = match runtime::LaunchMode::parse(arguments) {
        Ok(mode) => mode,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(2);
        }
    };
    #[cfg(windows)]
    let instance = reserve_instance(
        &mode,
        if autostart {
            LaunchOrigin::Login
        } else {
            LaunchOrigin::Manual
        },
        shell::lifecycle::acquire_instance,
    );
    #[cfg(windows)]
    if matches!(instance, LaunchDecision::Skip) {
        return;
    }
    let owner = match ccr_app::runtime::RuntimeOwner::new() {
        Ok(owner) => owner,
        Err(_) => {
            eprintln!("Unable to start the application runtime");
            std::process::exit(1);
        }
    };
    let executor = owner.handle();
    let ssh_cleanup = std::sync::Arc::new(std::sync::Mutex::new(None::<runtime::Services>));
    let ssh_services = ssh_cleanup.clone();
    let failed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let window_failed = failed.clone();
    // 在图形后端初始化前派发偏好读取；只有成功解析出的本地环境才能预读概览。
    enum Launch {
        Probe,
        Benchmark(std::path::PathBuf),
        Window(Box<PendingWindow>),
    }
    let window = |services| Launch::Window(Box::new(PendingWindow::start(services)));
    let launch = match mode {
        runtime::LaunchMode::Probe => Launch::Probe,
        runtime::LaunchMode::Benchmark(root) => Launch::Benchmark(root),
        #[cfg(feature = "native-checkin-fixture")]
        runtime::LaunchMode::CheckinFixture(source) => {
            window(runtime::Services::new(executor.clone(), source).with_checkin_loopback_fixture())
        }
        #[cfg(feature = "native-sync-fixture")]
        runtime::LaunchMode::SyncFixture(source) => {
            window(runtime::Services::new(executor.clone(), source).with_sync_loopback_fixture())
        }
        runtime::LaunchMode::App(source) => {
            let mut services = app_services(executor.clone(), source);
            if !services.is_fixture()
                && let Some(paths) = runtime::insights::local_insights_paths()
            {
                services = services.with_insights_paths(paths);
            }
            window(services)
        }
        runtime::LaunchMode::AppWithInsights {
            source,
            paths,
            import_fixture,
        } => window(
            runtime::Services::new(executor.clone(), source)
                .with_insights_paths(paths)
                .with_import_fixture(import_fixture),
        ),
    };
    gpui_kit::application()
        .with_assets(assets::AppAssets)
        .run(move |cx| {
            // 常规窗口拿到偏好后再装材质，避免先查询系统并安装一次默认背景。
            init_kit(cx);
            cx.set_app_identity("io.github.ccr.gpui", "CCR Desktop (GPUI)");
            install_shutdown(cx, executor.clone());
            let pending = match launch {
                Launch::Benchmark(root) => {
                    cx.spawn(async move |cx| {
                        let result = match runtime::benchmark::load_services(executor, root).await {
                            Ok(services) => open_app_window(PendingWindow::start(services), cx)
                                .await
                                .map(|_| ())
                                .map_err(|_| "Benchmark window cannot open"),
                            Err(error) => Err(error),
                        };
                        if let Err(error) = result {
                            window_failed.store(true, std::sync::atomic::Ordering::Relaxed);
                            eprintln!("Unable to open CCR benchmark: {error}");
                            cx.update(|cx| cx.quit());
                        } else {
                            cx.update(|cx| cx.activate(true));
                        }
                    })
                    .detach();
                    return;
                }
                Launch::Probe => {
                    material::init(cx);
                    let options = window_options(None, cx);
                    let opening = gpui_kit::open_window(options, cx, |window, cx| {
                        cx.new(|cx| probe::Probe::new(window, cx))
                    });
                    cx.spawn(async move |cx| {
                        if let Err(error) = opening.await {
                            window_failed.store(true, std::sync::atomic::Ordering::Relaxed);
                            eprintln!("Unable to open CCR Desktop (GPUI): {error}");
                            cx.update(|cx| cx.quit());
                        } else {
                            cx.update(|cx| cx.activate(true));
                        }
                    })
                    .detach();
                    return;
                }
                Launch::Window(pending) => *pending,
            };
            *ssh_services.lock().unwrap_or_else(|p| p.into_inner()) =
                Some(pending.services.clone());
            cx.spawn(async move |cx| {
                if let Err(error) = open_app_window(pending, cx).await {
                    window_failed.store(true, std::sync::atomic::Ordering::Relaxed);
                    eprintln!("Unable to open CCR Desktop (GPUI): {error}");
                    cx.update(|cx| cx.quit());
                } else {
                    cx.update(|cx| cx.activate(true));
                }
            })
            .detach();
        });
    frame_diagnostics::flush();
    let services = ssh_cleanup.lock().unwrap_or_else(|p| p.into_inner()).take();
    finish_shutdown(owner, services);
    if failed.load(std::sync::atomic::Ordering::Relaxed) {
        std::process::exit(1);
    }
}
