//! Windows tray and per-user login registration. No shell commands or services.
use super::{Event, Tray};
use ::windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, w},
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{cell::RefCell, collections::HashMap};
use tokio::sync::mpsc::UnboundedSender;

const TRAY_ID: usize = 0x4343;
const CALLBACK: u32 = WM_APP + 0x343;
const KEY_SELECT: u32 = NIN_SELECT + 1;

#[derive(Clone)]
struct Route {
    events: UnboundedSender<Event>,
    chinese: bool,
    taskbar_created: u32,
}

// 同线程窗口子类不保存 Rust 裸指针。弹出菜单可重入，调用 Win32 前先释放借用。
thread_local! {
    static ROUTES: RefCell<HashMap<isize, Route>> = RefCell::new(HashMap::new());
}

pub(super) struct NativeTray {
    hwnd: HWND,
    events: UnboundedSender<Event>,
    installed: bool,
}

impl NativeTray {
    pub(super) fn new(window: &gpui_kit::Window, events: UnboundedSender<Event>) -> Option<Self> {
        let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw()
        else {
            return None;
        };
        Some(Self {
            hwnd: HWND(handle.hwnd.get() as *mut _),
            events,
            installed: false,
        })
    }
}

fn identity(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ID as u32,
        ..Default::default()
    }
}

fn show(hwnd: HWND) -> bool {
    // 使用原窗口；非最小化时保留最大化状态。
    unsafe {
        let _ = ShowWindow(
            hwnd,
            if IsIconic(hwnd).as_bool() {
                SW_RESTORE
            } else {
                SW_SHOW
            },
        );
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return false;
        }
        let _ = KillTimer(Some(hwnd), TRAY_ID);
        let _ = SetForegroundWindow(hwnd);
        true
    }
}

fn menu(hwnd: HWND, chinese: bool, pos: WPARAM) -> Option<Event> {
    // v4 通知使用屏幕坐标，包含键盘打开菜单时的图标位置。
    unsafe {
        let popup = CreatePopupMenu().ok()?;
        let restore = if chinese {
            w!("恢复窗口(&R)")
        } else {
            w!("&Restore CCR")
        };
        let quit = if chinese {
            w!("退出 CCR(&Q)")
        } else {
            w!("&Quit CCR")
        };
        let mut selection = 0;
        if AppendMenuW(popup, MF_STRING, 1, restore).is_ok()
            && AppendMenuW(popup, MF_STRING, 2, quit).is_ok()
        {
            let mut point = POINT {
                x: pos.0 as i16 as i32,
                y: (pos.0 >> 16) as i16 as i32,
            };
            if point.x == -1 && point.y == -1 {
                let _ = GetCursorPos(&mut point);
            }
            let _ = SetForegroundWindow(hwnd);
            selection = TrackPopupMenu(
                popup,
                TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
                point.x,
                point.y,
                None,
                hwnd,
                None,
            )
            .0;
            let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        }
        let _ = DestroyMenu(popup);
        match selection {
            1 => Some(Event::Restore),
            2 => Some(Event::Quit),
            _ => None,
        }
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
    let route = ROUTES.with(|routes| routes.borrow().get(&(hwnd.0 as isize)).cloned());
    if let Some(route) = route {
        if msg == CALLBACK && (lp.0 as u32 >> 16) == TRAY_ID as u32 {
            let event = match lp.0 as u32 & 0xffff {
                NIN_SELECT | KEY_SELECT => Some(Event::Restore),
                WM_CONTEXTMENU => menu(hwnd, route.chinese, wp),
                _ => None,
            };
            if let Some(event) = event
                && route.events.send(event).is_err()
            {
                show(hwnd);
            }
            return LRESULT(0);
        }
        // 仅隐藏期间验证图标，不驱动页面重绘。恢复失败时继续保留计时器。
        let lost = msg == route.taskbar_created
            || (msg == WM_TIMER
                && wp.0 == TRAY_ID
                && !unsafe { Shell_NotifyIconW(NIM_MODIFY, &identity(hwnd)) }.as_bool());
        if lost
            && route.events.send(Event::Lost).is_err()
            && !unsafe { IsWindowVisible(hwnd) }.as_bool()
        {
            show(hwnd);
        }
        if msg == WM_NCDESTROY {
            ROUTES.with(|routes| routes.borrow_mut().remove(&(hwnd.0 as isize)));
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &identity(hwnd));
            }
        }
    }
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}

impl NativeTray {
    fn add_icon(&self) -> bool {
        // 资源 1 由 build.rs 嵌入，LoadIconW 返回共享图标，不能 DestroyIcon。
        unsafe {
            let Ok(module) = GetModuleHandleW(None) else {
                return false;
            };
            let Ok(icon) = LoadIconW(
                Some(HINSTANCE(module.0)),
                PCWSTR(std::ptr::without_provenance(1)),
            ) else {
                return false;
            };
            let mut data = identity(self.hwnd);
            data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
            data.uCallbackMessage = CALLBACK;
            data.hIcon = icon;
            let mut tip = [0; 128];
            for (out, c) in tip.iter_mut().zip("CCR Desktop".encode_utf16()) {
                *out = c;
            }
            data.szTip = tip;
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            if !Shell_NotifyIconW(NIM_ADD, &data).as_bool() {
                return false;
            }
            if !Shell_NotifyIconW(NIM_SETVERSION, &data).as_bool() {
                let _ = Shell_NotifyIconW(NIM_DELETE, &data);
                return false;
            }
            true
        }
    }
}

impl Tray for NativeTray {
    fn install(&mut self, chinese: bool) -> bool {
        self.remove();
        let hwnd = self.hwnd;
        unsafe {
            let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
            if taskbar_created == 0
                || !SetWindowSubclass(hwnd, Some(callback), TRAY_ID, 0).as_bool()
            {
                return false;
            }
            ROUTES.with(|routes| {
                routes.borrow_mut().insert(
                    hwnd.0 as isize,
                    Route {
                        events: self.events.clone(),
                        chinese,
                        taskbar_created,
                    },
                )
            });
            self.installed = true;
            self.add_icon()
        }
    }
    fn repair_icon(&mut self) {
        // 重建图标时保留原有窗口子类、回调和隐藏监视器。
        if !unsafe { Shell_NotifyIconW(NIM_MODIFY, &identity(self.hwnd)) }.as_bool() {
            self.add_icon();
        }
    }
    fn hide(&mut self) -> bool {
        if !self.installed || self.events.is_closed() {
            return false;
        }
        unsafe {
            if !Shell_NotifyIconW(NIM_MODIFY, &identity(self.hwnd)).as_bool()
                || SetTimer(Some(self.hwnd), TRAY_ID, 5000, None) == 0
            {
                return false;
            }
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            !IsWindowVisible(self.hwnd).as_bool()
        }
    }
    fn restore(&mut self) -> bool {
        show(self.hwnd)
    }
    fn remove(&mut self) {
        if !std::mem::take(&mut self.installed) {
            return;
        }
        if ROUTES
            .with(|routes| routes.borrow_mut().remove(&(self.hwnd.0 as isize)))
            .is_some()
        {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TRAY_ID);
                let _ = Shell_NotifyIconW(NIM_DELETE, &identity(self.hwnd));
                let _ = RemoveWindowSubclass(self.hwnd, Some(callback), TRAY_ID);
            }
        }
    }
}
impl Drop for NativeTray {
    fn drop(&mut self) {
        self.remove();
    }
}

mod instance;
mod startup;
pub(crate) use instance::acquire_instance;
pub(super) use startup::RunKey;
