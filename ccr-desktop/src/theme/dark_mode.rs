//! Window dark-mode sync (DESIGN.md Colors, window light/dark).
//!
//! On Windows the Mica tint and the native title bar follow the DWM attribute
//! `DWMWA_USE_IMMERSIVE_DARK_MODE`. GPUI writes the *system* appearance into it
//! when a window opens, and again on every system light/dark change: its
//! `WM_SETTINGCHANGE` handler queues the application's appearance observers on
//! a foreground task, then writes the system value synchronously. The
//! application therefore re-asserts its *effective* light/dark (the Kit theme mode) at fixed
//! [`Moment`]s, unconditionally, whether or not any token changed.
//!
//! [`sync`] is the only writer. The platform adapter is a thin
//! `DwmSetWindowAttribute` call; tests replace it with [`install_sink`] and
//! record which moment wrote which value. A failed write is only logged, and
//! non-Windows platforms do nothing.

use gpui_kit::component::Theme;
use gpui_kit::{App, Context, Global, Subscription, Task, Window};
use std::rc::Rc;

/// The moment at which the application writes its window dark-mode flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moment {
    /// `theme::apply` ran: before the first frame and after every in-app
    /// theme switch.
    ThemeApplied,
    /// Inside the window's system-appearance observer.
    SystemAppearance,
    /// A later foreground turn after a system-appearance observer: a second
    /// restore of the app value in case a platform write lands after the
    /// observer.
    AfterSystemAppearance,
    /// The window became active.
    Activation,
    /// The system reported a color or transparency-effects settings change.
    SettingsChange,
}

/// One dark-mode write: the moment and the value written (`true` = dark).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Write {
    pub moment: Moment,
    pub dark: bool,
}

/// Why a dark-mode write did not reach the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WriteError {
    /// The window handle could not be read.
    Handle(String),
    /// The platform call failed.
    Platform(String),
}

impl std::fmt::Display for WriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Handle(message) => write!(f, "window handle unavailable: {message}"),
            Self::Platform(message) => write!(f, "platform write failed: {message}"),
        }
    }
}

type SinkFn = dyn Fn(&Window, Write) -> Result<(), WriteError>;

/// Replacement for the platform writer, installed by [`install_sink`].
struct Sink(Rc<SinkFn>);

impl Global for Sink {}

/// Replace the platform writer for this process (headless tests record the
/// writes instead of calling DWM).
pub fn install_sink(
    sink: impl Fn(&Window, Write) -> Result<(), WriteError> + 'static,
    cx: &mut App,
) {
    cx.set_global(Sink(Rc::new(sink)));
}

/// Write the application's effective light/dark for `window` at `moment`.
/// Always writes; a failure is logged and otherwise ignored.
pub fn sync(moment: Moment, window: &Window, cx: &App) -> Write {
    let write = Write {
        moment,
        dark: Theme::global(cx).mode.is_dark(),
    };
    let result = match cx.try_global::<Sink>() {
        Some(sink) => (sink.0)(window, write),
        None => platform::write(window, write.dark),
    };
    if let Err(error) = result {
        eprintln!("CCR window dark mode: {moment:?} write failed: {error}");
    }
    write
}

/// System-appearance observer: write now (GPUI has already written the system
/// value when queued observers run), and again on a later foreground turn as a
/// guard. The guard is a task, not a next-frame callback, so it adds no frame
/// demand.
pub fn on_system_appearance(window: &mut Window, cx: &App) {
    sync(Moment::SystemAppearance, window, cx);
    window
        .spawn(cx, async move |cx| {
            // 窗口已关闭时无需兜底。
            let _ = cx.update(|window, cx| {
                sync(Moment::AfterSystemAppearance, window, cx);
            });
        })
        .detach();
}

/// Window-activation observer: write when the window becomes active.
pub fn on_activation(window: &Window, cx: &App) {
    if window.is_window_active() {
        sync(Moment::Activation, window, cx);
    }
}

/// Wakes the settings watcher; cloneable and sendable to any thread.
#[derive(Clone)]
pub struct SettingsNotifier(tokio::sync::mpsc::UnboundedSender<()>);

impl SettingsNotifier {
    /// Report a system settings change; the write happens on the window's
    /// foreground task.
    pub fn notify(&self) {
        // 接收端随窗口关闭而结束时，丢弃通知即可。
        let _ = self.0.send(());
    }
}

/// The window hooks that keep the dark-mode flag on the application value:
/// system appearance, activation and system settings changes. Dropping it
/// unsubscribes all three.
pub struct WindowSync {
    notifier: SettingsNotifier,
    _appearance: Subscription,
    _activation: Subscription,
    _settings_task: Task<()>,
    _settings_source: Option<platform::SettingsSource>,
}

impl WindowSync {
    /// The notifier the system settings subscription uses; tests drive it
    /// directly.
    pub fn settings_notifier(&self) -> SettingsNotifier {
        self.notifier.clone()
    }
}

/// Attach the dark-mode hooks to `window`. Register them after the view's own
/// appearance observer, so a following-system theme is re-applied (tokens and
/// material chain) before the flag is written.
pub fn attach<V: 'static>(window: &mut Window, cx: &mut Context<V>) -> WindowSync {
    let appearance =
        cx.observe_window_appearance(window, |_, window, cx| on_system_appearance(window, cx));
    let activation =
        cx.observe_window_activation(window, |_, window, cx| on_activation(window, cx));
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel::<()>();
    let settings_task = cx.spawn_in(window, async move |_, cx| {
        while receiver.recv().await.is_some() {
            // 同一批系统事件只写一次。
            while receiver.try_recv().is_ok() {}
            let written = cx.update(|window, cx| {
                sync(Moment::SettingsChange, window, cx);
            });
            if written.is_err() {
                break;
            }
        }
    });
    let notifier = SettingsNotifier(sender);
    let settings_source = match platform::SettingsSource::subscribe(window, notifier.clone()) {
        Ok(source) => source,
        Err(error) => {
            eprintln!("CCR window dark mode: settings subscription failed: {error}");
            None
        }
    };
    WindowSync {
        notifier,
        _appearance: appearance,
        _activation: activation,
        _settings_task: settings_task,
        _settings_source: settings_source,
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::{SettingsNotifier, WriteError};
    use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle};
    use windows::Foundation::TypedEventHandler;
    use windows::UI::ViewManagement::UISettings;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
    use windows::core::BOOL;

    /// The window's Win32 `HWND`; `Ok(None)` for a window without one (the
    /// test platform).
    fn hwnd(window: &gpui_kit::Window) -> Result<Option<HWND>, WriteError> {
        // Window 自身也有返回 AnyWindowHandle 的同名方法，这里显式走 raw-window-handle 的 trait。
        let handle = match HasWindowHandle::window_handle(window) {
            Ok(handle) => handle,
            Err(HandleError::NotSupported) => return Ok(None),
            Err(error) => return Err(WriteError::Handle(error.to_string())),
        };
        Ok(match handle.as_raw() {
            RawWindowHandle::Win32(handle) => {
                Some(HWND(handle.hwnd.get() as *mut core::ffi::c_void))
            }
            _ => None,
        })
    }

    /// `DwmSetWindowAttribute(DWMWA_USE_IMMERSIVE_DARK_MODE)` on the window's
    /// HWND. A window without a Win32 handle (the test platform) is skipped.
    pub(super) fn write(window: &gpui_kit::Window, dark: bool) -> Result<(), WriteError> {
        // 测试平台没有原生窗口，无可写对象。
        let Some(hwnd) = hwnd(window)? else {
            return Ok(());
        };
        let value = BOOL::from(dark);
        // SAFETY: hwnd 来自 GPUI 当前持有的窗口句柄，在本次借用期间有效；
        // pvattribute 指向栈上的 BOOL，cbattribute 正是它的大小，DWM 只读取该缓冲区。
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&raw const value).cast(),
                std::mem::size_of::<BOOL>() as u32,
            )
        }
        .map_err(|error| WriteError::Platform(error.to_string()))
    }

    /// `UISettings.ColorValuesChanged` and `AdvancedEffectsEnabledChanged`,
    /// both raised on a background thread and forwarded to the notifier.
    pub(crate) struct SettingsSource {
        settings: UISettings,
        colors: i64,
        effects: i64,
    }

    impl SettingsSource {
        /// Subscribe for a native window only: the test platform must not
        /// receive real system events on a background thread.
        pub(super) fn subscribe(
            window: &gpui_kit::Window,
            notifier: SettingsNotifier,
        ) -> Result<Option<Self>, String> {
            if !matches!(hwnd(window), Ok(Some(_))) {
                return Ok(None);
            }
            Self::register(notifier)
                .map(Some)
                .map_err(|error| error.to_string())
        }

        fn register(notifier: SettingsNotifier) -> windows::core::Result<Self> {
            let settings = UISettings::new()?;
            let on_colors = notifier.clone();
            let colors = settings.ColorValuesChanged(&TypedEventHandler::new(move |_, _| {
                on_colors.notify();
                Ok(())
            }))?;
            let effects = match settings.AdvancedEffectsEnabledChanged(&TypedEventHandler::new(
                move |_, _| {
                    notifier.notify();
                    Ok(())
                },
            )) {
                Ok(token) => token,
                Err(error) => {
                    let _ = settings.RemoveColorValuesChanged(colors);
                    return Err(error);
                }
            };
            Ok(Self {
                settings,
                colors,
                effects,
            })
        }
    }

    impl Drop for SettingsSource {
        fn drop(&mut self) {
            // 退订失败无可恢复动作；对象释放后事件也不再投递。
            let _ = self.settings.RemoveColorValuesChanged(self.colors);
            let _ = self
                .settings
                .RemoveAdvancedEffectsEnabledChanged(self.effects);
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod platform {
    use super::{SettingsNotifier, WriteError};

    /// Only Windows has a DWM dark-mode flag.
    pub(super) fn write(_window: &gpui_kit::Window, _dark: bool) -> Result<(), WriteError> {
        Ok(())
    }

    pub(crate) struct SettingsSource;

    impl SettingsSource {
        pub(super) fn subscribe(
            _window: &gpui_kit::Window,
            _notifier: SettingsNotifier,
        ) -> Result<Option<Self>, String> {
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests;
