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
use gpui_kit::{App, Context, Global, Subscription, Window};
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

/// Test seam: replace the platform writer for this process, so headless tests
/// record the writes instead of calling DWM. Not for production use.
#[doc(hidden)]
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

/// System settings-change handler: write after a burst of `UISettings`
/// colour or transparency-effects changes, delivered by
/// [`crate::system_settings::watch`] on the window's foreground task.
pub fn on_settings_change(window: &Window, cx: &App) {
    sync(Moment::SettingsChange, window, cx);
}

/// The window hooks that keep the dark-mode flag on the application value:
/// system appearance and activation. Dropping it unsubscribes both. System
/// settings changes arrive through the shell's single settings source, which
/// calls [`on_settings_change`].
pub struct WindowSync {
    _appearance: Subscription,
    _activation: Subscription,
}

/// Attach the dark-mode hooks to `window`. Register them after the view's own
/// appearance observer, so a following-system theme is re-applied (tokens and
/// material chain) before the flag is written.
pub fn attach<V: 'static>(window: &mut Window, cx: &mut Context<V>) -> WindowSync {
    let appearance =
        cx.observe_window_appearance(window, |_, window, cx| on_system_appearance(window, cx));
    let activation =
        cx.observe_window_activation(window, |_, window, cx| on_activation(window, cx));
    WindowSync {
        _appearance: appearance,
        _activation: activation,
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::WriteError;
    use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle};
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
}

#[cfg(not(target_os = "windows"))]
mod platform {
    use super::WriteError;

    /// Only Windows has a DWM dark-mode flag.
    pub(super) fn write(_window: &gpui_kit::Window, _dark: bool) -> Result<(), WriteError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
