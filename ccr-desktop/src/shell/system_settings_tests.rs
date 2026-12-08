#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::Shell;
use crate::material::{
    self, MaterialDecision, MaterialPlan, MaterialReason, SystemConditions, TransparencyPreference,
};
use crate::runtime::preferences::DesktopPreferences;
use crate::runtime::{Services, profiles::tests::fixture};
use crate::theme::dark_mode::{Moment, Write, install_sink};
use ccr_app::runtime::RuntimeOwner;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, TestAppContext, WindowOptions};
use std::{cell::RefCell, rc::Rc};

/// 一台满足 Mica 门槛的 Windows 11；各步只改动被测的系统条件。
fn host(transparency_effects: bool, high_contrast: bool) -> SystemConditions {
    SystemConditions {
        windows: true,
        os_build: Some(26100),
        high_contrast: Some(high_contrast),
        direct_composition_disabled: false,
        transparency_effects: Some(transparency_effects),
    }
}

fn decided(plan: MaterialPlan, reason: MaterialReason) -> MaterialDecision {
    MaterialDecision { plan, reason }
}

/// #324 复核 S1：窗口保持前台（不经过激活）时，系统设置变化也要重新查询并解析材质，
/// 同一批通知只解析一次，并且照常写 DWM 明暗。
#[gpui_kit::test]
fn settings_change_requeries_and_re_resolves_the_material_while_the_window_stays_active(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let (_root, source) = fixture();
    let owner = RuntimeOwner::new().unwrap();
    let writes: Rc<RefCell<Vec<Write>>> = Rc::default();
    let sink = writes.clone();
    cx.update(|cx| {
        crate::init_ui(cx);
        install_sink(
            move |_, write| {
                sink.borrow_mut().push(write);
                Ok(())
            },
            cx,
        );
        material::use_fixed_system(host(false, false), cx);
    });
    let (handle, shell) = cx.update(|cx| {
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| {
                Shell::new_with_preferences(
                    Services::new(owner.handle(), source),
                    Ok(DesktopPreferences::default()),
                    window,
                    cx,
                )
            })
        })
        .unwrap()
    });
    cx.run_until_parked();
    let current = |cx: &mut TestAppContext| cx.update(|cx| material::state(cx).map(|s| s.decision));
    assert_eq!(
        cx.update(|cx| material::preference(cx)),
        TransparencyPreference::FollowSystem
    );
    assert_eq!(
        current(cx),
        Some(decided(
            MaterialPlan::Opaque,
            MaterialReason::SystemTransparencyOff
        ))
    );
    let notifier = shell.read_with(cx, |shell, _| shell._system_settings.notifier());

    // Windows 设置里打开透明效果：只有设置变化通知，没有窗口激活。
    cx.update(|cx| material::use_fixed_system(host(true, false), cx));
    writes.borrow_mut().clear();
    notifier.notify();
    notifier.notify();
    cx.run_until_parked();
    assert_eq!(
        current(cx),
        Some(decided(
            MaterialPlan::Mica,
            MaterialReason::SystemTransparencyOn
        ))
    );
    let settings_writes = writes
        .borrow()
        .iter()
        .filter(|write| write.moment == Moment::SettingsChange)
        .count();
    assert_eq!(
        settings_writes, 1,
        "one burst writes the dark-mode flag once"
    );
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let theme = gpui_kit::component::Theme::global(cx);
        assert!(theme.muted.a < 1., "the Mica token chain is installed");
    })
    .unwrap();

    // 高对比度开启同样经设置变化通知生效：强制实色并给出原因。
    cx.update(|cx| material::use_fixed_system(host(true, true), cx));
    notifier.notify();
    cx.run_until_parked();
    assert_eq!(
        current(cx),
        Some(decided(MaterialPlan::Opaque, MaterialReason::HighContrast))
    );
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}
