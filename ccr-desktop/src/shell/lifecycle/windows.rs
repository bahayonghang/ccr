//! Windows tray and per-user login registration. No shell commands or services.
use super::{Event, Startup, Status, Tray};
use ::windows::{
    Win32::{
        Foundation::{
            CloseHandle, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, GetLastError,
            HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM,
        },
        System::{LibraryLoader::GetModuleHandleW, Registry::*, Threading::CreateMutexW},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, w},
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{cell::RefCell, collections::HashMap, os::windows::ffi::OsStrExt};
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
        if msg == route.taskbar_created
            || (msg == WM_TIMER
                && wp.0 == TRAY_ID
                && !unsafe { Shell_NotifyIconW(NIM_MODIFY, &identity(hwnd)) }.as_bool())
        {
            if route.events.send(Event::Lost).is_err()
                && !unsafe { IsWindowVisible(hwnd) }.as_bool()
            {
                show(hwnd);
            }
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

impl Tray for NativeTray {
    fn install(&mut self, chinese: bool) -> bool {
        self.remove();
        let hwnd = self.hwnd;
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
            let mut data = identity(hwnd);
            data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
            data.uCallbackMessage = CALLBACK;
            data.hIcon = icon;
            let mut tip = [0; 128];
            for (out, c) in tip.iter_mut().zip("CCR Desktop".encode_utf16()) {
                *out = c;
            }
            data.szTip = tip;
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            Shell_NotifyIconW(NIM_ADD, &data).as_bool()
                && Shell_NotifyIconW(NIM_SETVERSION, &data).as_bool()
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

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const VALUE: PCWSTR = w!("io.github.ccr.gpui");
pub(super) struct RunKey;

fn command() -> Option<Vec<u16>> {
    let path = std::env::current_exe().ok()?;
    let command = "\""
        .encode_utf16()
        .chain(path.as_os_str().encode_wide())
        .chain("\" --autostart\0".encode_utf16())
        .collect::<Vec<_>>();
    (command.len() <= 260).then_some(command)
}

impl Startup for RunKey {
    fn read(&self) -> Status {
        let Some(expected) = command() else {
            return Status::Failed;
        };
        let mut data = [0_u16; 261];
        let mut bytes = size_of_val(&data) as u32;
        // 仅读取当前用户的单个专属值，严格核对类型、参数、长度和路径，不输出真实路径。
        let result = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                RUN,
                VALUE,
                RRF_RT_REG_SZ | RRF_NOEXPAND,
                None,
                Some(data.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        match result {
            ERROR_FILE_NOT_FOUND => Status::Off,
            ERROR_SUCCESS
                if bytes as usize == expected.len() * 2 && data[..expected.len()] == expected =>
            {
                Status::On
            }
            ERROR_SUCCESS => Status::Conflict,
            _ => Status::Failed,
        }
    }
    fn write(&self, enable: bool) -> bool {
        let Some(value) = command() else {
            return false;
        };
        // 不获取管理员权限，也不修改用户在启动应用列表中的批准策略。
        unsafe {
            if enable {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    RUN,
                    VALUE,
                    REG_SZ.0,
                    Some(value.as_ptr().cast()),
                    (value.len() * 2) as u32,
                ) == ERROR_SUCCESS
            } else {
                RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, VALUE) == ERROR_SUCCESS
            }
        }
    }
}

pub(crate) struct Instance(HANDLE);
impl Instance {
    pub(crate) fn acquire() -> Option<(Self, bool)> {
        // 本会话中的前台实例也持有句柄；只有登录启动请求在已有实例时退出。
        unsafe {
            let handle =
                CreateMutexW(None, false, w!("Local\\io.github.ccr.gpui.instance")).ok()?;
            Some((Self(handle), GetLastError() == ERROR_ALREADY_EXISTS))
        }
    }
}
impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
