//! System settings-change source (DESIGN.md Elevation & Depth and Colors).
//!
//! GPUI forwards only the system light/dark change to the application. On
//! Windows this module subscribes to `UISettings.ColorValuesChanged` (system
//! colours, including high contrast) and `AdvancedEffectsEnabledChanged` (the
//! transparency-effects switch), both raised on a background thread, and
//! brings them back to the window's foreground task. A burst of events runs the
//! handler once. It is the only settings source: the shell re-resolves the
//! window material and re-writes the DWM dark-mode flag from the same handler.
//! Windows without a native handle (the test platform) and other platforms
//! receive no system events; tests drive [`SettingsWatch::notifier`] directly.

use gpui_kit::{Context, Task, Window};

/// Wakes a [`SettingsWatch`]; cloneable and sendable to any thread.
#[derive(Clone)]
pub struct SettingsNotifier(tokio::sync::mpsc::UnboundedSender<()>);

impl SettingsNotifier {
    /// Report a system settings change; the handler runs on the window's
    /// foreground task.
    pub fn notify(&self) {
        // 接收端随窗口关闭而结束时，丢弃通知即可。
        let _ = self.0.send(());
    }
}

/// The system settings subscription of one window. Dropping it unsubscribes.
pub struct SettingsWatch {
    notifier: SettingsNotifier,
    _task: Task<()>,
    _source: Option<platform::SettingsSource>,
}

impl SettingsWatch {
    /// The notifier the platform subscription uses; tests drive it directly.
    pub fn notifier(&self) -> SettingsNotifier {
        self.notifier.clone()
    }
}

/// Run `on_change` for `window`'s view after every burst of system settings
/// changes. The handler stops when the view or the window is released.
pub fn watch<V: 'static>(
    window: &mut Window,
    cx: &mut Context<V>,
    on_change: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> SettingsWatch {
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel::<()>();
    let task = cx.spawn_in(window, async move |view, cx| {
        while receiver.recv().await.is_some() {
            // 同一批系统事件只处理一次。
            while receiver.try_recv().is_ok() {}
            if view
                .update_in(cx, |view, window, cx| on_change(view, window, cx))
                .is_err()
            {
                break;
            }
        }
    });
    let notifier = SettingsNotifier(sender);
    let source = match platform::SettingsSource::subscribe(window, notifier.clone()) {
        Ok(source) => source,
        Err(error) => {
            eprintln!("CCR system settings: subscription failed: {error}");
            None
        }
    };
    SettingsWatch {
        notifier,
        _task: task,
        _source: source,
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::SettingsNotifier;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Foundation::TypedEventHandler;
    use windows::UI::ViewManagement::UISettings;

    /// `UISettings.ColorValuesChanged` and `AdvancedEffectsEnabledChanged`,
    /// both raised on a background thread and forwarded to the notifier.
    pub(super) struct SettingsSource {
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
            // Window 自身也有返回 AnyWindowHandle 的同名方法，这里显式走 raw-window-handle 的 trait。
            let native = HasWindowHandle::window_handle(window)
                .is_ok_and(|handle| matches!(handle.as_raw(), RawWindowHandle::Win32(_)));
            if !native {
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
    use super::SettingsNotifier;

    pub(super) struct SettingsSource;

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
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::{SettingsWatch, watch};
    use gpui_kit::{AppContext, Context, IntoElement, Render, TestAppContext, Window, div};

    /// 只计数的最小视图：验证合并与窗口关闭后停止。
    struct Counter {
        watch: SettingsWatch,
        runs: usize,
    }

    impl Render for Counter {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    fn open(cx: &mut TestAppContext) -> (gpui_kit::AnyWindowHandle, gpui_kit::Entity<Counter>) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(gpui_kit::WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Counter {
                    watch: watch(window, cx, |counter: &mut Counter, _, _| counter.runs += 1),
                    runs: 0,
                })
            })
            .unwrap()
        })
    }

    #[gpui_kit::test]
    fn a_burst_of_settings_changes_runs_the_handler_once_on_the_foreground(
        cx: &mut TestAppContext,
    ) {
        let (_, counter) = open(cx);
        let notifier = counter.read_with(cx, |counter, _| counter.watch.notifier());
        // 真实事件来自后台线程；测试调度器要求确定性，这里在测试线程连发三次。
        notifier.notify();
        notifier.notify();
        notifier.notify();
        cx.run_until_parked();
        assert_eq!(counter.read_with(cx, |counter, _| counter.runs), 1);
        notifier.notify();
        cx.run_until_parked();
        assert_eq!(counter.read_with(cx, |counter, _| counter.runs), 2);
    }

    #[gpui_kit::test]
    fn closing_the_window_ends_the_handler(cx: &mut TestAppContext) {
        let (handle, counter) = open(cx);
        let notifier = counter.read_with(cx, |counter, _| counter.watch.notifier());
        cx.update_window(handle, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
        notifier.notify();
        cx.run_until_parked();
        assert_eq!(counter.read_with(cx, |counter, _| counter.runs), 0);
    }
}
