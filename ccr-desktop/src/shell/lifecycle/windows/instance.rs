//! One local desktop instance per Windows session.
use ::windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE},
        System::Threading::CreateMutexW,
    },
    core::w,
};

pub(crate) struct Instance(HANDLE);

impl Instance {
    pub(crate) fn acquire() -> Option<(Self, bool)> {
        // 进程保留命名句柄直至运行时收尾。手动和登录入口使用同一个会话名。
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
