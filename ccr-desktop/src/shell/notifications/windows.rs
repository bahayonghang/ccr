//! Short-lived Windows Shell balloons, separate from the resident lifecycle tray.
use super::{Channel, Delivery, Open};
use ::windows::{
    Win32::{
        Foundation::{E_ACCESSDENIED, E_NOTIMPL, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::PCWSTR,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{cell::RefCell, collections::HashMap};

const SUBCLASS: usize = 0x4344;
const CALLBACK: u32 = WM_APP + 0x344;
thread_local! {
    static PENDING:RefCell<HashMap<(isize,u32),Open>>=RefCell::new(HashMap::new());
}

pub(super) struct Native {
    window: HWND,
    next: u32,
    registered: bool,
}

impl Native {
    pub(super) fn for_window(window: &gpui_kit::Window) -> Option<Box<dyn Channel>> {
        let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw()
        else {
            return None;
        };
        Some(Box::new(Self {
            window: HWND(handle.hwnd.get() as *mut _),
            next: 0x43440000,
            registered: false,
        }))
    }
}

fn icon(hwnd: HWND, id: u32) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: id,
        ..Default::default()
    }
}

fn take(hwnd: HWND, id: u32) -> Option<Open> {
    let open = PENDING.with(|routes| routes.borrow_mut().remove(&(hwnd.0 as isize, id)))?;
    unsafe {
        let _ = KillTimer(Some(hwnd), id as usize);
        let _ = Shell_NotifyIconW(NIM_DELETE, &icon(hwnd, id));
    }
    Some(open)
}

fn clear(hwnd: HWND) {
    let ids = PENDING.with(|routes| {
        routes
            .borrow()
            .keys()
            .filter_map(|(h, id)| (*h == hwnd.0 as isize).then_some(*id))
            .collect::<Vec<_>>()
    });
    for id in ids {
        take(hwnd, id);
    }
    unsafe {
        let _ = RemoveWindowSubclass(hwnd, Some(callback), SUBCLASS);
    }
}

unsafe extern "system" fn callback(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        clear(hwnd);
    }
    // v3 回调的 wParam 保留完整图标 ID。不复用 ID，避免迟到的点击打开另一份回执。
    let event = lp.0 as u32;
    if ((msg == CALLBACK
        && matches!(
            event,
            NIN_BALLOONUSERCLICK | NIN_BALLOONHIDE | NIN_BALLOONTIMEOUT | WM_LBUTTONUP
        ))
        || msg == WM_TIMER)
        && let Ok(id) = u32::try_from(wp.0)
        && let Some(open) = take(hwnd, id)
    {
        if msg == CALLBACK && matches!(event, NIN_BALLOONUSERCLICK | WM_LBUTTONUP) {
            open.activate();
        }
        return LRESULT(0);
    }
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}

impl Channel for Native {
    fn request(&mut self, title: &str, body: &str, open: Open) -> Delivery {
        let hwnd = self.window;
        unsafe {
            match SHQueryUserNotificationState() {
                Ok(QUNS_ACCEPTS_NOTIFICATIONS) => {}
                Ok(_) => return Delivery::Restricted,
                Err(e) if e.code() == E_ACCESSDENIED => return Delivery::Denied,
                Err(e) if e.code() == E_NOTIMPL => return Delivery::Unavailable,
                Err(_) => return Delivery::Failed,
            }
            if !self.registered {
                if !SetWindowSubclass(hwnd, Some(callback), SUBCLASS, 0).as_bool() {
                    return Delivery::Failed;
                }
                self.registered = true;
            }
            let Some(id) = self.next.checked_add(1) else {
                return Delivery::Failed;
            };
            self.next = id;
            let Ok(module) = GetModuleHandleW(None) else {
                return Delivery::Failed;
            };
            let Ok(image) = LoadIconW(
                Some(HINSTANCE(module.0)),
                PCWSTR(std::ptr::without_provenance(1)),
            ) else {
                return Delivery::Failed;
            };
            let mut data = icon(hwnd, id);
            data.uFlags = NIF_ICON | NIF_MESSAGE;
            data.hIcon = image;
            data.uCallbackMessage = CALLBACK;
            if !Shell_NotifyIconW(NIM_ADD, &data).as_bool() {
                return Delivery::Failed;
            }
            PENDING.with(|routes| routes.borrow_mut().insert((hwnd.0 as isize, id), open));
            data.uFlags = NIF_INFO | NIF_REALTIME;
            data.dwInfoFlags = NIIF_INFO | NIIF_RESPECT_QUIET_TIME;
            let mut caption = [0; 64];
            let mut detail = [0; 256];
            for (out, c) in caption[..63].iter_mut().zip(title.encode_utf16()) {
                *out = c;
            }
            for (out, c) in detail[..255].iter_mut().zip(body.encode_utf16()) {
                *out = c;
            }
            data.szInfoTitle = caption;
            data.szInfo = detail;
            // 即使系统没有回调，也不能留下永久托盘图标或可重用的点击目标。
            if SetTimer(Some(hwnd), id as usize, 120_000, None) == 0
                || !Shell_NotifyIconW(NIM_MODIFY, &data).as_bool()
            {
                take(hwnd, id);
                return Delivery::Failed;
            }
            Delivery::Requested
        }
    }
}

impl Drop for Native {
    fn drop(&mut self) {
        if self.registered {
            clear(self.window);
        }
    }
}
