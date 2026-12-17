//! Native desktop integrations are scoped to the original, non-fixture window.
use super::Shell;
use ccr_app::runtime::{Completion, EnvironmentId, Platform, RequestKey, RuntimeHandle, TaskEvent};
use gpui_kit::{Context, Task, Window};
use std::sync::Arc;

#[cfg(test)]
mod tests;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::Instance;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Status {
    Unavailable,
    Off,
    On,
    Failed,
    #[cfg_attr(not(any(windows, test)), allow(dead_code))]
    Conflict,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
enum Event {
    Restore,
    Quit,
    Lost,
}

#[derive(Clone, Copy)]
enum Recovery {
    Unverified,
    Restored,
    Failed,
}

#[derive(Clone, Copy)]
pub(crate) struct TrayReport {
    icon: Status,
    recovery: Recovery,
}

impl TrayReport {
    pub(crate) fn lines(self, cx: &gpui_kit::App) -> [&'static str; 2] {
        use crate::locales::text;
        [
            match self.icon {
                Status::On => text(cx, "Tray icon installed.", "托盘图标已安装。"),
                Status::Off => text(cx, "Close to tray is off.", "关闭到托盘已关闭。"),
                Status::Failed => text(cx, "Tray icon unavailable.", "托盘图标不可用。"),
                _ => text(cx, "Tray unsupported.", "不支持托盘。"),
            },
            match self.recovery {
                Recovery::Unverified => text(
                    cx,
                    "Hide and restore not yet verified.",
                    "尚未验证隐藏和恢复。",
                ),
                Recovery::Restored => text(cx, "Window hidden and restored.", "已隐藏并恢复窗口。"),
                Recovery::Failed => text(cx, "Hide or restore failed.", "隐藏或恢复窗口失败。"),
            },
        ]
    }
}

trait Tray {
    fn install(&mut self, chinese: bool) -> bool;
    fn hide(&mut self) -> bool;
    fn restore(&mut self) -> bool;
    fn remove(&mut self);
}

trait Startup: Send + Sync {
    fn read(&self) -> Status;
    fn compare_exchange(&self, previous: Status, enable: bool) -> Result<(), Status>;
}

fn register(startup: &dyn Startup, desired: Option<bool>) -> Status {
    let current = startup.read();
    let Some(enable) = desired else {
        return current;
    };
    let expected = if enable { Status::On } else { Status::Off };
    if current == expected || !matches!(current, Status::On | Status::Off) {
        return current;
    }
    // 不覆盖其他版本或其他程序的值；只有写后复核一致才报告成功。
    if let Err(actual) = startup.compare_exchange(current, enable) {
        return actual;
    }
    match startup.read() {
        status if status == expected => expected,
        Status::Conflict => Status::Conflict,
        _ => Status::Failed,
    }
}

pub(super) struct Lifecycle {
    tray: Option<Box<dyn Tray>>,
    startup: Option<Arc<dyn Startup>>,
    runtime: RuntimeHandle,
    pub(super) tray_requested: bool,
    hidden: bool,
    recovery_pending: bool,
    recovery: Recovery,
    pub(super) tray_status: Status,
    pub(super) login_status: Status,
    pub(super) login_busy: bool,
    login_refresh_pending: bool,
    _events: Option<Task<()>>,
    login_task: Option<Task<()>>,
}

impl Lifecycle {
    pub(super) fn new(
        services: &crate::runtime::Services,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Self {
        let mut state = Self {
            tray: None,
            startup: None,
            runtime: services.executor.clone(),
            tray_requested: false,
            hidden: false,
            recovery_pending: false,
            recovery: Recovery::Unverified,
            tray_status: Status::Unavailable,
            login_status: Status::Unavailable,
            login_busy: false,
            login_refresh_pending: false,
            _events: None,
            login_task: None,
        };
        #[cfg(windows)]
        if !services.is_fixture() {
            state.startup = Some(Arc::new(windows::RunKey));
            let (send, mut events) = tokio::sync::mpsc::unbounded_channel();
            if let Some(native) = windows::NativeTray::new(window, send) {
                state.tray = Some(Box::new(native));
                state.tray_status = Status::Off;
                state._events = Some(cx.spawn_in(window, async move |weak, cx| {
                    while let Some(event) = events.recv().await {
                        if weak
                            .update_in(cx, |shell, window, cx| shell.tray_event(event, window, cx))
                            .is_err()
                        {
                            break;
                        }
                    }
                }));
            }
        }
        #[cfg(not(windows))]
        let _ = (window, cx, &mut state);
        state
    }

    fn set_tray(&mut self, enable: bool, chinese: bool) {
        self.tray_requested = enable;
        let Some(tray) = &mut self.tray else {
            return;
        };
        if enable && tray.install(chinese) {
            self.tray_status = Status::On;
            self.recovery = Recovery::Unverified;
        } else {
            tray.remove();
            self.tray_status = if enable { Status::Failed } else { Status::Off };
        }
    }

    pub(super) fn hide_on_close(&self) -> bool {
        self.tray_status == Status::On
    }
}

impl Shell {
    pub(super) fn apply_tray(&mut self, enable: bool, cx: &mut Context<Self>) {
        self.lifecycle
            .set_tray(enable, crate::locales::is_chinese(cx));
        self.publish_tray_status(cx);
    }

    pub(super) fn publish_tray_status(&self, cx: &mut Context<Self>) {
        let state = self.lifecycle.tray.as_ref().map(|_| TrayReport {
            icon: self.lifecycle.tray_status,
            recovery: self.lifecycle.recovery,
        });
        self.environments.update(cx, |view, cx| {
            view.tray_override = state;
            cx.notify();
        });
        cx.notify();
    }

    pub(super) fn window_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.preferences_closing || self.close_guard.is_pending() || self.lifecycle.hidden {
            return;
        }
        if self.lifecycle.hide_on_close() {
            if self.lifecycle.tray.as_mut().is_some_and(|tray| tray.hide()) {
                self.lifecycle.hidden = true;
                return;
            }
            // 恢复路径丢失时保留前台，不把一次隐藏请求解释成放弃未保存内容。
            self.lifecycle.recovery = Recovery::Failed;
            self.tray_event(Event::Lost, window, cx);
            return;
        }
        self.close_guard.request(window, cx);
    }

    fn tray_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        if self.preferences_closing || !self.lifecycle.hide_on_close() {
            return;
        }
        let Some(tray) = self.lifecycle.tray.as_mut() else {
            return;
        };
        // Explorer 重启时，仅恢复确实由托盘隐藏的窗口，不唤起最小化窗口。
        if event != Event::Lost || self.lifecycle.hidden {
            if !tray.restore() {
                self.lifecycle.recovery = Recovery::Failed;
                // 图标丢失且原窗口仍不可见，保留监视器重试。再次失败则保存并收尾，
                // 避免在不可见的确认框后无限等待。
                if event == Event::Lost
                    && std::mem::replace(&mut self.lifecycle.recovery_pending, true)
                {
                    self.finish_close(window, cx);
                }
                self.publish_tray_status(cx);
                return;
            }
            if self.lifecycle.hidden {
                self.lifecycle.recovery = Recovery::Restored;
            }
            self.lifecycle.hidden = false;
            self.lifecycle.recovery_pending = false;
            window.activate_window();
        }
        match event {
            Event::Lost => {
                tray.remove();
                self.lifecycle.tray_status = Status::Failed;
                self.publish_tray_status(cx);
            }
            Event::Quit => self.close_guard.request(window, cx),
            Event::Restore => {
                self.publish_tray_status(cx);
                self.focus_main(window, cx);
            }
        }
    }

    pub(super) fn update_startup(&mut self, desired: Option<bool>, cx: &mut Context<Self>) {
        if self.preferences_closing {
            return;
        }
        if self.lifecycle.login_busy {
            self.lifecycle.login_refresh_pending |= desired.is_none();
            return;
        }
        let Some(startup) = self.lifecycle.startup.clone() else {
            return;
        };
        let key = RequestKey {
            environment: EnvironmentId::Local("desktop-login".into()),
            platform: Platform::Claude,
            generation: 0,
            request_id: 0,
        };
        let Ok(mut subscription) = self.lifecycle.runtime.job(key, move |cancel, _| {
            if cancel.is_cancelled() {
                return Completion::Cancelled;
            }
            Completion::<Status, ()>::Success(register(startup.as_ref(), desired))
        }) else {
            self.lifecycle.login_status = Status::Failed;
            cx.notify();
            return;
        };
        self.lifecycle.login_busy = true;
        self.lifecycle.login_task = Some(cx.spawn(async move |weak, cx| {
            let mut status = Status::Failed;
            while let Some(event) = subscription.next().await {
                if let TaskEvent::Terminal(result) = event {
                    if let Completion::Success(actual) = result.as_ref() {
                        status = *actual;
                    }
                    break;
                }
            }
            let _ = weak.update(cx, |shell, cx| {
                shell.lifecycle.login_status = status;
                shell.lifecycle.login_busy = false;
                if std::mem::take(&mut shell.lifecycle.login_refresh_pending) {
                    shell.refresh_workbench_login(cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}
