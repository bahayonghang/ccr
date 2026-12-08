//! Windows DWM transition helpers owned exclusively by the material module.
//!
//! GPUI's `Opaque` and `Blurred` branches use `SetWindowCompositionAttribute`
//! without clearing `DWMWA_SYSTEMBACKDROP_TYPE` or restoring rounded corners
//! after `ACCENT_ENABLE_ACRYLICBLURBEHIND`. This adapter closes both gaps via
//! documented `DwmSetWindowAttribute` calls and exposes [`install_dwm_sink`]
//! for headless transition tests.

use gpui_kit::{App, Global, Window};
use std::rc::Rc;

/// One DWM attribute write performed during a material plan transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DwmOp {
    /// `DWMWA_SYSTEMBACKDROP_TYPE = DWMSBT_NONE (1)`.
    ClearSystemBackdrop,
    /// `DWMWA_WINDOW_CORNER_PREFERENCE = DWMWCP_DEFAULT (0)`.
    RestoreDefaultCorners,
}

type DwmSinkFn = dyn Fn(&Window, DwmOp) -> Result<(), String>;

struct DwmSink(Rc<DwmSinkFn>);

impl Global for DwmSink {}

/// Test seam: replace the platform DWM transition writer so headless tests
/// assert transition ordering without a Win32 HWND. Not for production use.
#[doc(hidden)]
pub fn install_dwm_sink(
    sink: impl Fn(&Window, DwmOp) -> Result<(), String> + 'static,
    cx: &mut App,
) {
    cx.set_global(DwmSink(Rc::new(sink)));
}

/// Apply one DWM transition op for `window`; errors are logged, never panicked.
pub(super) fn apply_op(op: DwmOp, window: &Window, cx: &App) {
    let result = match cx.try_global::<DwmSink>() {
        Some(sink) => (sink.0)(window, op),
        None => platform::write(window, op),
    };
    if let Err(error) = result {
        eprintln!("CCR window material DWM op {op:?} failed: {error}");
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::DwmOp;
    use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DWM_SYSTEMBACKDROP_TYPE, DWM_WINDOW_CORNER_PREFERENCE, DWMSBT_NONE,
        DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DEFAULT,
        DwmSetWindowAttribute,
    };

    fn hwnd(window: &gpui_kit::Window) -> Result<Option<HWND>, String> {
        let handle = match HasWindowHandle::window_handle(window) {
            Ok(handle) => handle,
            Err(HandleError::NotSupported) => return Ok(None),
            Err(error) => return Err(format!("window handle unavailable: {error}")),
        };
        Ok(match handle.as_raw() {
            RawWindowHandle::Win32(handle) => {
                Some(HWND(handle.hwnd.get() as *mut core::ffi::c_void))
            }
            _ => None,
        })
    }

    pub(super) fn write(window: &gpui_kit::Window, op: DwmOp) -> Result<(), String> {
        let Some(hwnd) = hwnd(window)? else {
            return Ok(());
        };
        match op {
            DwmOp::ClearSystemBackdrop => {
                let value: DWM_SYSTEMBACKDROP_TYPE = DWMSBT_NONE;
                // SAFETY: `hwnd` is owned by GPUI for this call; `value` is a
                // valid stack `DWM_SYSTEMBACKDROP_TYPE` read-only by DWM.
                unsafe {
                    DwmSetWindowAttribute(
                        hwnd,
                        DWMWA_SYSTEMBACKDROP_TYPE,
                        (&raw const value).cast(),
                        std::mem::size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
                    )
                }
                .map_err(|error| error.to_string())
            }
            DwmOp::RestoreDefaultCorners => {
                let value: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_DEFAULT;
                // SAFETY: `hwnd` is owned by GPUI for this call; `value` is a
                // valid stack `DWM_WINDOW_CORNER_PREFERENCE` read-only by DWM.
                unsafe {
                    DwmSetWindowAttribute(
                        hwnd,
                        DWMWA_WINDOW_CORNER_PREFERENCE,
                        (&raw const value).cast(),
                        std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
                    )
                }
                .map_err(|error| error.to_string())
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod platform {
    use super::DwmOp;

    /// Only Windows exposes DWM system-backdrop and corner attributes.
    pub(super) fn write(_window: &gpui_kit::Window, _op: DwmOp) -> Result<(), String> {
        Ok(())
    }
}
