#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::{Moment, WindowSync, Write, attach, install_sink, on_settings_change, platform};
use crate::system_settings::{self, SettingsWatch};
use crate::theme::{self, Preference};
use gpui_kit::{
    AnyWindowHandle, AppContext, Context, Decorations, IntoElement, Render, TestAppContext, Window,
    WindowOptions, div,
};
use std::{cell::RefCell, rc::Rc};

/// 只挂明暗钩子的最小视图：不经过外壳，只验证时机与写入值。
struct Harness {
    _sync: WindowSync,
    settings: SettingsWatch,
}

impl Render for Harness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

type Log = Rc<RefCell<Vec<Write>>>;

fn recorder(cx: &mut TestAppContext) -> Log {
    let log: Log = Rc::default();
    let sink = log.clone();
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::init(cx);
        install_sink(
            move |_, write| {
                sink.borrow_mut().push(write);
                Ok(())
            },
            cx,
        );
    });
    log
}

fn open(cx: &mut TestAppContext) -> (AnyWindowHandle, gpui_kit::Entity<Harness>) {
    cx.update(|cx| {
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| Harness {
                _sync: attach(window, cx),
                settings: system_settings::watch(window, cx, |_, window, cx| {
                    on_settings_change(window, cx)
                }),
            })
        })
        .unwrap()
    })
}

fn drain(log: &Log) -> Vec<Write> {
    std::mem::take(&mut *log.borrow_mut())
}

fn write(moment: Moment, dark: bool) -> Write {
    Write { moment, dark }
}

#[gpui_kit::test]
fn theme_apply_writes_the_effective_mode_every_time_even_when_unchanged(cx: &mut TestAppContext) {
    let log = recorder(cx);
    let (handle, _) = open(cx);
    drain(&log);
    cx.update_window(handle, |_, window, cx| {
        // 测试平台的系统外观为浅色；跟随系统时实际明暗即浅色。
        for preference in [
            Preference::Light,
            Preference::Light,
            Preference::Dark,
            Preference::Dark,
            Preference::System,
        ] {
            theme::apply(preference, window, cx);
        }
    })
    .unwrap();
    assert_eq!(
        drain(&log),
        [
            write(Moment::ThemeApplied, false),
            write(Moment::ThemeApplied, false),
            write(Moment::ThemeApplied, true),
            write(Moment::ThemeApplied, true),
            write(Moment::ThemeApplied, false),
        ]
    );
}

#[gpui_kit::test]
fn system_appearance_writes_the_app_value_now_and_again_on_a_later_turn(cx: &mut TestAppContext) {
    let log = recorder(cx);
    let (handle, _) = open(cx);
    cx.update_window(handle, |_, window, cx| {
        theme::apply(Preference::Dark, window, cx)
    })
    .unwrap();
    // 开窗期间可能已有外观通知与兜底写入，先全部跑完。
    cx.run_until_parked();
    drain(&log);
    // 测试平台把装饰变化与外观变化交给同一个回调：借它触发外观观察者。
    // 系统仍为浅色，应用固定深色：两次都必须写深色。
    cx.simulate_window_decorations_change(handle, Decorations::Server);
    // GPUI 把外观观察者排进前台任务：平台回调同步写回系统值之后它们才运行。
    cx.run_until_parked();
    assert_eq!(
        drain(&log),
        [
            write(Moment::SystemAppearance, true),
            write(Moment::AfterSystemAppearance, true),
        ]
    );
    // 兜底写入是任务而不是下一帧回调：不留下待运行的帧回调。
    let pending = cx
        .update_window(handle, |_, window, cx| window.simulate_next_frame(cx))
        .unwrap();
    assert_eq!(pending, 0);
    cx.run_until_parked();
    assert!(
        drain(&log).is_empty(),
        "the restore write runs once per change"
    );
}

#[gpui_kit::test]
fn activation_writes_only_when_the_window_becomes_active(cx: &mut TestAppContext) {
    let log = recorder(cx);
    let (handle, _) = open(cx);
    cx.update_window(handle, |_, window, cx| {
        theme::apply(Preference::Dark, window, cx)
    })
    .unwrap();
    let mut visual = gpui_kit::VisualTestContext::from_window(handle, cx);
    visual.deactivate_window();
    drain(&log);
    for _ in 0..2 {
        visual.deactivate_window();
        assert!(drain(&log).is_empty(), "deactivation writes nothing");
        visual.update(|window, _| window.activate_window());
        visual.run_until_parked();
        assert_eq!(drain(&log), [write(Moment::Activation, true)]);
    }
}

#[gpui_kit::test]
fn settings_changes_write_on_the_foreground_once_per_burst(cx: &mut TestAppContext) {
    let log = recorder(cx);
    let (handle, harness) = open(cx);
    cx.update_window(handle, |_, window, cx| {
        theme::apply(Preference::Dark, window, cx)
    })
    .unwrap();
    cx.run_until_parked();
    drain(&log);
    let notifier = harness.read_with(cx, |harness, _| harness.settings.notifier());
    // 真实事件来自后台线程；测试调度器要求确定性，这里在测试线程连发三次。
    notifier.notify();
    notifier.notify();
    notifier.notify();
    cx.run_until_parked();
    assert_eq!(drain(&log), [write(Moment::SettingsChange, true)]);
    cx.update_window(handle, |_, window, cx| {
        theme::apply(Preference::Light, window, cx)
    })
    .unwrap();
    drain(&log);
    notifier.notify();
    cx.run_until_parked();
    assert_eq!(drain(&log), [write(Moment::SettingsChange, false)]);
}

#[gpui_kit::test]
fn closing_the_window_ends_the_settings_writer(cx: &mut TestAppContext) {
    let log = recorder(cx);
    let (handle, harness) = open(cx);
    let notifier = harness.read_with(cx, |harness, _| harness.settings.notifier());
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    drain(&log);
    notifier.notify();
    cx.run_until_parked();
    assert!(drain(&log).is_empty());
}

#[gpui_kit::test]
fn platform_writer_skips_a_window_without_a_native_handle(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::init(cx);
    });
    let (handle, _) = open(cx);
    cx.update_window(handle, |_, window, _| {
        assert_eq!(platform::write(window, true), Ok(()));
        assert_eq!(platform::write(window, false), Ok(()));
    })
    .unwrap();
}
