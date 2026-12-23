//! 焦点环只在键盘操作时显示，精确数值行例外；页头胶囊的名称。
use super::*;
use gpui_kit::VisualTestContext;

/// 元素四周是否画出了焦点环颜色的边框（描边或外侧环带）。
fn ring_painted(window: &Window, id: &'static str, cx: &gpui_kit::App) -> bool {
    let bounds = window.find(id).bounds().scale(window.scale_factor());
    let slack = px(4.).scale(window.scale_factor()).as_f32();
    let near = |a: gpui_kit::ScaledPixels, b: gpui_kit::ScaledPixels| {
        (a.as_f32() - b.as_f32()).abs() <= slack
    };
    let ring = gpui_kit::Rgba::from(cx.theme().ring);
    window.painted_quads().iter().any(|quad| {
        let ink = gpui_kit::Rgba::from(quad.border_color);
        // 直角实色描边画成带裁剪的填充边带，其余描边画成带宽度的边框。
        (quad.border_widths.left.as_f32() > 0.
            || quad.background == gpui_kit::Background::from(cx.theme().ring))
            && ink.a > 0.
            && (ink.r - ring.r).abs() < 0.02
            && (ink.g - ring.g).abs() < 0.02
            && (ink.b - ring.b).abs() < 0.02
            && near(quad.bounds.left(), bounds.left())
            && near(quad.bounds.top(), bounds.top())
            && near(quad.bounds.right(), bounds.right())
            && near(quad.bounds.bottom(), bounds.bottom())
    })
}

fn focused(window: &Window, id: &'static str) -> bool {
    window.find(id).focused() == Some(true)
}

/// 已读到（空的）报告的概览，由真实外壳打开并激活。
async fn open_shell(stage: &Stage, cx: &mut TestAppContext) -> AnyWindowHandle {
    ccr_usage::fixtures::create_projection_db(&stage.root.path().join("missing-usage"));
    let services = stage.services();
    let (handle, _) = cx.update(|cx| {
        theme::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| {
                crate::shell::Shell::new_with_preferences(
                    services,
                    Ok(Default::default()),
                    window,
                    cx,
                )
            })
        })
        .unwrap_or_else(|e| panic!("shell: {e}"))
    });
    cx.update_window(handle, |_, window, _| window.activate_window())
        .unwrap_or_else(|e| panic!("activate: {e}"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("overview-kpis").is_some()
    })
    .await;
    cx.run_until_parked();
    handle
}

fn reactivate(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    let mut visual = VisualTestContext::from_window(handle, cx);
    visual.deactivate_window();
    visual.update(|window, _| window.activate_window());
    visual.run_until_parked();
}

#[gpui_kit::test]
async fn header_rings_appear_only_for_keyboard_focus(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let handle = open_shell(&stage, cx).await;
    let header = [
        "tool-overview",
        "tool-monitoring",
        "overview-window-7",
        "overview-window-30",
        "overview-window-90",
        "overview-refresh",
    ];
    cx.update_window(handle, |_, window, cx| {
        cx.set_global(Language::English);
        window.render_frame(cx);
        // 刚打开：外壳把焦点放在第一个胶囊上，但不显示焦点环。
        assert!(focused(window, "tool-overview"));
        assert!(!ring_painted(window, "tool-overview", cx));

        // Tab 依次经过页头的胶囊和按钮，每一站都显示，且只显示当前一处。
        for (index, id) in header.into_iter().enumerate() {
            if index > 0 {
                window.press("tab", cx);
            }
            if index == 0 {
                // 方向键也是键盘操作。
                window.press("right", cx);
            }
            assert!(focused(window, id), "tab order skipped {id}");
            for other in header {
                assert_eq!(
                    ring_painted(window, other, cx),
                    other == id,
                    "{id}: {other}"
                );
            }
        }

        // 鼠标点击：焦点不动，焦点环消失。
        window.click("overview-window-30", cx);
        window.render_frame(cx);
        for id in header {
            assert!(!ring_painted(window, id, cx), "click left a ring on {id}");
        }

        // F6 一圈回到主内容区：焦点环重新出现。
        for _ in 0..6 {
            window.press("f6", cx);
            if focused(window, "tool-overview") {
                break;
            }
        }
        assert!(focused(window, "tool-overview"));
        assert!(ring_painted(window, "tool-overview", cx));
    })
    .unwrap_or_else(|e| panic!("header rings: {e}"));

    // 用键盘离开再回到窗口：焦点保留，焦点环不主动出现，下一次按键才显示。
    reactivate(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(focused(window, "tool-overview"));
        assert!(!ring_painted(window, "tool-overview", cx));
        window.press("tab", cx);
        assert!(focused(window, "tool-monitoring"));
        assert!(ring_painted(window, "tool-monitoring", cx));
        window.press("f6", cx);
        window.press("f6", cx);
        assert!(focused(window, "nav-dashboard"));
        assert!(ring_painted(window, "nav-dashboard", cx));
    })
    .unwrap_or_else(|e| panic!("returned: {e}"));

    // 同一条规则也适用于侧栏。
    reactivate(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(focused(window, "nav-dashboard"));
        assert!(!ring_painted(window, "nav-dashboard", cx));
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("sidebar returned: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn page_buttons_hide_the_ring_but_exact_rows_never_do(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 1600.);
    cx.update_window(handle, |_, window, cx| {
        let report = WorkbenchReport {
            session_scope: SessionScope::Stale(None),
            session_count: None,
            ..report_fixture(Some(activity_fixture()))
        };
        show(&view, report, window, cx);
        show_status(&view, stale_status(), window, cx);
        window.click("overview-exact-toggle", cx);
        view.update(cx, |this, cx| this.focus_main(window, cx));
        window.render_frame(cx);
        let away = point(px(2.), px(2.));
        let buttons = [
            "overview-sync-usage",
            "overview-open-sessions",
            "overview-exact-toggle",
            "overview-dist-weekday",
            "overview-leaders-agents",
        ];
        for id in buttons {
            for _ in 0..30 {
                if focused(window, id) {
                    break;
                }
                window.press("tab", cx);
            }
            assert!(focused(window, id), "{id} is not a tab stop");
            assert!(
                ring_painted(window, id, cx),
                "keyboard shows no ring on {id}"
            );
            dispatch_wheel(window, away, gpui_kit::ScrollDelta::default(), cx);
            window.render_frame(cx);
            assert!(focused(window, id));
            assert!(!ring_painted(window, id, cx), "mouse keeps a ring on {id}");
        }

        // 精确数值行：键盘移入后，鼠标操作也不隐藏它的焦点环。
        view.update(cx, |this, cx| this.focus_main(window, cx));
        for _ in 0..30 {
            if focused(window, "overview-exact-11-05") {
                break;
            }
            window.press("tab", cx);
        }
        assert!(focused(window, "overview-exact-11-05"));
        assert!(ring_painted(window, "overview-exact-11-05", cx));
        dispatch_wheel(window, away, gpui_kit::ScrollDelta::default(), cx);
        window.render_frame(cx);
        assert!(ring_painted(window, "overview-exact-11-05", cx));
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("page rings: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
async fn the_capsule_says_summary_while_the_page_stays_overview(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let handle = open_shell(&stage, cx).await;
    cx.update_window(handle, |_, window, cx| {
        for (language, summary, monitoring, page) in [
            (Language::English, "Summary", "Monitoring", "Overview"),
            (Language::Chinese, "汇总", "监控", "运行概览"),
        ] {
            cx.set_global(language);
            window.refresh();
            window.render_frame(cx);
            assert_eq!(window.find("tool-overview").label(), Some(summary));
            assert_eq!(window.find("tool-monitoring").label(), Some(monitoring));
            assert_eq!(window.find("nav-dashboard").label(), Some(page));
            assert!(window.find("overview-heading").visible());
        }
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("capsule names: {e}"));
    stage.owner.shutdown();
}
