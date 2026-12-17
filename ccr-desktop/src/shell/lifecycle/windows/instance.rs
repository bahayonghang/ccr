//! Track the first local launch for the lifetime of a Windows session's desktop instances.
use crate::{LaunchOrigin, SessionSlot};
use ::windows::{
    Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::{CreateEventW, WaitForSingleObject},
    },
    core::{Owned, w},
};

pub(crate) fn acquire_instance(origin: LaunchOrigin) -> SessionSlot<Owned<HANDLE>> {
    // 命名手动重置事件只在首次创建时设置初值。后续进程零等待读取，
    // 不消耗信号；最后一个实例收尾并释放句柄后，下一次启动重新决定来源。
    unsafe {
        let Ok(handle) = CreateEventW(
            None,
            true,
            origin == LaunchOrigin::Manual,
            w!("Local\\io.github.ccr.gpui.launch-origin"),
        ) else {
            return SessionSlot::Unavailable;
        };
        let existing = GetLastError() == ERROR_ALREADY_EXISTS;
        let guard = Owned::new(handle);
        if !existing {
            return SessionSlot::First(guard);
        }
        match WaitForSingleObject(handle, 0) {
            WAIT_OBJECT_0 => SessionSlot::Occupied(LaunchOrigin::Manual, guard),
            WAIT_TIMEOUT => SessionSlot::Occupied(LaunchOrigin::Login, guard),
            _ => SessionSlot::Unavailable,
        }
    }
}
