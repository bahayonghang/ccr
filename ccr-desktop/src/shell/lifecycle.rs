//! Native integrations use the original window in local mode and in the
//! explicitly marked Windows lifecycle fixture. Other fixtures stay isolated.
use super::Shell;
use ccr_app::runtime::{Completion, EnvironmentId, Platform, RequestKey, RuntimeHandle, TaskEvent};
use gpui_kit::{Context, Task, Window};
use std::sync::Arc;

#[cfg(test)]
mod tests;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::acquire_instance;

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
    fn repair_icon(&mut self) -> bool;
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
    recovery_prompt: Option<Event>,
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
            recovery_prompt: None,
            recovery: Recovery::Unverified,
            tray_status: Status::Unavailable,
            login_status: Status::Unavailable,
            login_busy: false,
            login_refresh_pending: false,
            _events: None,
            login_task: None,
        };
        #[cfg(windows)]
        if services.native_lifecycle_enabled() {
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

    fn repair_icon(&mut self) {
        self.tray_status = if self.tray.as_mut().is_some_and(|tray| tray.repair_icon()) {
            Status::On
        } else {
            Status::Failed
        };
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

    pub(super) fn activate_notification(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.lifecycle.hidden {
            self.tray_event(Event::Restore, window, cx);
        } else {
            window.activate_window();
        }
    }

    fn tray_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        // 图标重建失败后，隐藏窗口仍需响应恢复提示和丢失监视器。
        if self.preferences_closing || (!self.lifecycle.hidden && !self.lifecycle.hide_on_close()) {
            return;
        }
        if let Some(retry) = &mut self.lifecycle.recovery_prompt {
            if event == Event::Lost {
                *retry = Event::Lost;
                self.lifecycle.repair_icon();
                self.publish_tray_status(cx);
            }
            return;
        }
        if event == Event::Quit && !self.close_guard.confirm.get() {
            self.close_guard.request(window, cx);
            return;
        }
        let Some(tray) = self.lifecycle.tray.as_mut() else {
            return;
        };
        // Explorer 重启时，仅恢复确实由托盘隐藏的窗口，不唤起最小化窗口。
        if event != Event::Lost || self.lifecycle.hidden {
            if !tray.restore() {
                if event == Event::Lost {
                    self.lifecycle.repair_icon();
                }
                self.lifecycle.recovery = Recovery::Failed;
                self.prompt_recovery(event, window, cx);
                self.publish_tray_status(cx);
                return;
            }
            if self.lifecycle.hidden {
                self.lifecycle.recovery = Recovery::Restored;
            }
            self.lifecycle.hidden = false;
            window.activate_window();
        }
        if event == Event::Lost {
            tray.remove();
            self.lifecycle.tray_status = Status::Failed;
        }
        self.publish_tray_status(cx);
        match event {
            Event::Lost => {}
            Event::Quit => self.close_guard.request(window, cx),
            Event::Restore => self.focus_main(window, cx),
        }
    }

    fn prompt_recovery(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        use crate::locales::text;
        use gpui_kit::{PromptButton, PromptLevel};
        // Windows 的系统提示框独立于隐藏窗口的绘制面。关闭或选择第一项均保留草稿。
        self.lifecycle.recovery_prompt = Some(if event == Event::Lost {
            Event::Lost
        } else {
            Event::Restore
        });
        let response = window.prompt(
            PromptLevel::Warning,
            text(cx, "CCR could not restore the window.", "CCR 无法恢复窗口。"),
            Some(text(
                cx,
                "Retry to keep working. Unsaved changes will be lost if you quit. CCR will request cancellation and wait for running tasks to finish.",
                "可重试恢复并继续工作。退出将丢失未保存的更改，CCR 会请求取消运行中的任务并等待它们结束。",
            )),
            &[
                PromptButton::cancel(text(cx, "Retry restore", "重试恢复")),
                PromptButton::new(text(cx, "Quit CCR", "退出 CCR")),
            ],
            cx,
        );
        cx.spawn_in(window, async move |weak, cx| {
            let answer = response.await;
            let _ = weak.update_in(cx, |shell, window, cx| {
                let Some(retry) = shell.lifecycle.recovery_prompt.take() else {
                    return;
                };
                match answer {
                    Ok(1) => shell.finish_close(window, cx),
                    Ok(_) => shell.tray_event(retry, window, cx),
                    // 提示框未能建立时不推断用户意图，保留托盘或图标丢失监视器。
                    Err(_) => {}
                }
            });
        })
        .detach();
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
