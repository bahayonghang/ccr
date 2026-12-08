#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::Shell;
use crate::runtime::preferences::DesktopPreferences;
use crate::runtime::{Services, profiles::tests::fixture};
use crate::theme::Preference;
use crate::theme::dark_mode::{Moment, Write, install_sink};
use ccr_app::runtime::RuntimeOwner;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, Decorations, TestAppContext, WindowOptions};
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

type Log = Rc<RefCell<Vec<Write>>>;

fn drain(log: &Log) -> Vec<Write> {
    std::mem::take(&mut *log.borrow_mut())
}

fn write(moment: Moment, dark: bool) -> Write {
    Write { moment, dark }
}

/// 应用固定深色、测试平台系统外观为浅色：这正是 #327 发现的“应用与系统相反”的情形。
#[gpui_kit::test]
fn shell_writes_the_app_mode_before_the_first_frame_and_at_every_moment(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (_root, source) = fixture();
    let owner = RuntimeOwner::new().unwrap();
    let log: Log = Rc::default();
    let sink = log.clone();
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_sink(
            move |_, write| {
                sink.borrow_mut().push(write);
                Ok(())
            },
            cx,
        );
    });
    let before_first_frame: Log = Rc::default();
    let snapshot = before_first_frame.clone();
    let recorded = log.clone();
    let preferences = DesktopPreferences {
        theme: Preference::Dark,
        ..Default::default()
    };
    let (handle, shell) = cx.update(|cx| {
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            let shell = cx.new(|cx| {
                Shell::new_with_preferences(
                    Services::new(owner.handle(), source),
                    Ok(preferences),
                    window,
                    cx,
                )
            });
            // 仍在开窗的构建闭包里，任何一帧都还没有绘制。
            *snapshot.borrow_mut() = recorded.borrow().clone();
            shell
        })
        .unwrap()
    });
    assert_eq!(
        before_first_frame.borrow().last(),
        Some(&write(Moment::ThemeApplied, true)),
        "the loaded Dark preference must be written before the first frame"
    );
    cx.run_until_parked();
    drain(&log);

    // 系统外观回调（测试平台借装饰变化触发同一回调）：观察者内与随后的前台轮次都写应用值。
    cx.simulate_window_decorations_change(handle, Decorations::Server);
    cx.run_until_parked();
    assert_eq!(
        drain(&log),
        [
            write(Moment::SystemAppearance, true),
            write(Moment::AfterSystemAppearance, true),
        ]
    );

    // 窗口激活。
    let mut visual = gpui_kit::VisualTestContext::from_window(handle, cx);
    visual.deactivate_window();
    drain(&log);
    visual.update(|window, _| window.activate_window());
    visual.run_until_parked();
    assert_eq!(drain(&log), [write(Moment::Activation, true)]);

    // 系统设置变化。
    let notifier = shell.read_with(cx, |shell, _| shell._system_settings.notifier());
    notifier.notify();
    cx.run_until_parked();
    assert_eq!(drain(&log), [write(Moment::SettingsChange, true)]);

    // 设置里切换主题立即写入，无需重启。
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-settings", cx);
    })
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.run_until_parked();
        let ready = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window
                    .try_find("settings-theme-select")
                    .is_some_and(|node| node.disabled() != Some(true))
            })
            .unwrap();
        if ready {
            break;
        }
        assert!(Instant::now() < deadline, "theme controls never enabled");
        cx.executor().advance_clock(Duration::from_millis(10));
        std::thread::yield_now();
    }
    drain(&log);
    for (id, dark) in [
        ("theme-light", false),
        ("theme-dark", true),
        ("theme-black", true),
        ("theme-system", false),
    ] {
        cx.update_window(handle, |_, window, cx| {
            window.click("settings-theme-select", cx);
            window.render_frame(cx);
            drain(&log);
            window.click(id, cx);
            window.render_frame(cx);
        })
        .unwrap();
        let writes = drain(&log);
        assert_eq!(
            writes.last(),
            Some(&write(Moment::ThemeApplied, dark)),
            "{id} must write the new mode immediately: {writes:?}"
        );
    }

    // 跟随系统时，外观回调先重新套用主题（token 与材质链），再写 DWM。
    cx.run_until_parked();
    drain(&log);
    cx.simulate_window_decorations_change(handle, Decorations::Server);
    cx.run_until_parked();
    assert_eq!(
        drain(&log),
        [
            write(Moment::ThemeApplied, false),
            write(Moment::SystemAppearance, false),
            write(Moment::AfterSystemAppearance, false),
        ]
    );
}

/// OLED 纯黑主题（`Preference::Black`）同样在四个时机无条件写入深色标志 `1`。
#[gpui_kit::test]
fn oled_pure_black_writes_dark_flag_at_all_four_moments(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (_root, source) = fixture();
    let owner = RuntimeOwner::new().unwrap();
    let log: Log = Rc::default();
    let sink = log.clone();
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_sink(
            move |_, write| {
                sink.borrow_mut().push(write);
                Ok(())
            },
            cx,
        );
    });
    let preferences = DesktopPreferences {
        theme: Preference::Black,
        ..Default::default()
    };
    let before_first_frame: Log = Rc::default();
    let snapshot = before_first_frame.clone();
    let recorded = log.clone();
    let (handle, shell) = cx.update(|cx| {
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            let shell = cx.new(|cx| {
                Shell::new_with_preferences(
                    Services::new(owner.handle(), source),
                    Ok(preferences),
                    window,
                    cx,
                )
            });
            *snapshot.borrow_mut() = recorded.borrow().clone();
            shell
        })
        .unwrap()
    });
    assert_eq!(
        before_first_frame.borrow().last(),
        Some(&write(Moment::ThemeApplied, true)),
        "OLED must write dark=true before first frame"
    );
    assert_eq!(
        cx.update(|cx| crate::theme::color_scheme(cx)),
        crate::theme::ColorScheme::Oled
    );
    cx.run_until_parked();
    drain(&log);

    cx.simulate_window_decorations_change(handle, Decorations::Server);
    cx.run_until_parked();
    assert_eq!(
        drain(&log),
        [
            write(Moment::SystemAppearance, true),
            write(Moment::AfterSystemAppearance, true),
        ]
    );

    let mut visual = gpui_kit::VisualTestContext::from_window(handle, cx);
    visual.deactivate_window();
    drain(&log);
    visual.update(|window, _| window.activate_window());
    visual.run_until_parked();
    assert_eq!(drain(&log), [write(Moment::Activation, true)]);

    let notifier = shell.read_with(cx, |shell, _| shell._system_settings.notifier());
    notifier.notify();
    cx.run_until_parked();
    assert_eq!(drain(&log), [write(Moment::SettingsChange, true)]);

    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}
