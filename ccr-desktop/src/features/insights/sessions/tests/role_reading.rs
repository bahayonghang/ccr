//! Reading order and spacing in the mounted, variable-height transcript.
use super::{assert_snapshots_exclude_body, mounted_message_count, open_shell_and_select_session};
use crate::features::insights::sessions::heavy_fixture;
use crate::locales::Language;
use crate::runtime::preferences::DesktopPreferences;
use crate::theme::Preference;
use gpui_kit::test::{TestAppContextExt, TestWindowExt};
use gpui_kit::{AppContext, TestAppContext, px};
use std::time::Duration;

#[gpui_kit::test]
async fn mixed_roles_keep_long_metadata_above_the_body(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    // 大字号下为第二行保留足够的可点击高度，不依赖列表滚动位置。
    let (_root, owner, services, info) = heavy_fixture::build_scenario(2, true);
    let id = info.mixed_archive_id.as_deref().unwrap();
    for (theme, language, size) in [
        (Preference::Light, Language::English, 14),
        (Preference::Dark, Language::Chinese, 12),
        (Preference::Black, Language::Chinese, 20),
    ] {
        let mut prefs = DesktopPreferences {
            theme,
            language,
            ..Default::default()
        };
        prefs.typography.ui_size = size;
        prefs.typography.mono_size = size;
        let (handle, _) =
            open_shell_and_select_session(cx, services.clone(), prefs, 1200., 1680., Some(id))
                .await;
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let zh = language == Language::Chinese;
            let [system, user, assistant, tool] = if zh {
                ["系统", "用户", "助手", "工具"]
            } else {
                ["System", "User", "Assistant", "Tool"]
            };
            let time = chrono::DateTime::from_timestamp(1_793_966_400, 0)
                .unwrap()
                .with_timezone(&chrono::Local)
                .format("%m-%d %H:%M");
            let labels = [
                format!("{system} · #0"),
                format!("{user} · #1"),
                format!("{user} · #2"),
                format!("{assistant} · inspect_workspace_检查构建日志_and_report_each_individual_result_to_the_requester · {time}"),
                format!("{assistant} · #4"),
                format!("{tool} · inspect · #5"),
                format!("{assistant} · #6"),
                "观察员 Observer 额外说明 Extended review role for mixed language sessions · #7".into(),
                format!("{user} · #8"),
            ];
            let area = window.find("session-transcript").bounds();
            let notice = window.find("session-fidelity-notice");
            assert!(notice.visible() && notice.bounds().bottom() <= area.top());
            let partial = if zh { "部分记录" } else { "Partial record" };
            assert!(notice.label().is_some_and(|label| label.starts_with(partial)));
            let mut previous = area.top();
            for (ordinal, expected) in labels.iter().enumerate() {
                let node = window.find(format!("session-message:{ordinal}"));
                assert!(node.label() == Some(expected.as_str()), "metadata #{ordinal}");
                let bounds = node.bounds();
                assert!(bounds.left() >= area.left() && bounds.right() <= area.right());
                let identity = window.find(("session-message-identity", ordinal)).bounds();
                let when = window.find(("session-message-time", ordinal)).bounds();
                assert!(identity.left() >= bounds.left() && identity.right() < when.left());
                assert!(when.size.width > px(0.) && when.right() <= bounds.right());
                if ordinal == 5 {
                    let toggle = window.find("session-message-toggle:5");
                    assert_eq!(toggle.expanded(), Some(false));
                    assert!(toggle.bounds().left() >= bounds.left() && toggle.bounds().right() <= bounds.right());
                    assert!(toggle.bounds().top() >= when.bottom() || toggle.bounds().left() >= when.right());
                } else {
                    let below = bounds.bottom() - identity.bottom().max(when.bottom());
                    assert!(below >= px(f32::from(size) + 4.));
                }
                if ordinal > 0 {
                    let gap = if matches!(ordinal, 1 | 8) { 24. } else { 12. };
                    assert_eq!(bounds.top() - previous, px(gap));
                }
                previous = bounds.bottom();
            }
            // 两条助手消息的正文相同，长工具名应换行增高，不能挤掉时间或被省略。
            let with_tool = window.find("session-message:3").bounds();
            let plain = window.find("session-message:4").bounds();
            assert!(with_tool.size.height >= plain.size.height + px(f32::from(size)));
            let unknown = window.find(("session-message-identity", 7_usize)).bounds();
            let system = window.find(("session-message-identity", 0_usize)).bounds();
            assert!(unknown.size.height > system.size.height);
            window.click("session-message-toggle:5", cx);
            window.render_frame(cx);
            let identity = window.find(("session-message-identity", 5_usize)).bounds();
            let when = window.find(("session-message-time", 5_usize)).bounds();
            let body = window.find(("session-message-body", 5_usize)).bounds();
            assert!(body.top() >= identity.bottom().max(when.bottom()) + px(4.));
            assert!(body.size.height > px(0.));
            assert_snapshots_exclude_body(window, &["[role-body]"], "mixed roles");
            window.remove_window();
        })
        .unwrap();
    }
    owner.shutdown();
}

#[gpui_kit::test]
async fn narrow_mixed_transcript_folds_and_returns_to_the_selected_session(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let (_root, owner, services, info) = heavy_fixture::build_scenario(0, true);
    let (handle, view) = open_shell_and_select_session(
        cx,
        services,
        Default::default(),
        960.,
        640.,
        Some(info.mixed_archive_id.as_deref().unwrap()),
    )
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        assert!(window.try_find("session-list").is_none());
        assert_eq!(window.find("insights-back").focused(), Some(true));
        let fixed = window.find("session-pane-decisions").bounds();
        let detail = view.read(cx).session_detail().unwrap();
        assert!(detail.page.messages[6].content == "[role-body] 一\n\n  Second paragraph");
        for _ in 0..8 {
            window.press("tab", cx);
            window.render_frame(cx);
            if window.find("session-transcript").focused() == Some(true) {
                break;
            }
        }
        assert_eq!(window.find("session-transcript").focused(), Some(true));
        window.press("end", cx);
        window.render_frame(cx);
        let toggle = "session-message-toggle:9";
        assert!(window.find(toggle).visible());
        let folded = window.find("session-message:9").bounds();
        window.press("tab", cx);
        window.render_frame(cx);
        assert_eq!(window.find(toggle).focused(), Some(true));
        window.press("enter", cx);
        window.render_frame(cx);
        let expanded = window.find("session-message:9").bounds();
        assert!(expanded.size.height > folded.size.height);
        assert_eq!(expanded.top(), folded.top());
        assert_snapshots_exclude_body(window, &["[role-body]"], "expanded reply");
        window.press("end", cx);
        window.render_frame(cx);
        assert_eq!(window.find(toggle).expanded(), Some(true));
        window.press("space", cx);
        window.render_frame(cx);
        assert_eq!(window.find(toggle).expanded(), Some(false));
        assert_eq!(window.find("session-message:9").bounds().size, folded.size);
        assert_eq!(window.find("session-pane-decisions").bounds(), fixed);
        window.click("insights-back", cx);
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        assert_eq!(window.find("session-listbox").focused(), Some(true));
        assert_eq!(view.read(cx).selected, info.mixed_archive_id);
        window.press("up", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("session-message:20").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("session-message:20").visible());
        assert!(window.try_find("session-fidelity-notice").is_none());
        assert!(window.try_find("session-message:9").is_none());
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

// 锁定态直接提供空正文详情快照，不探测提供方密钥。
#[gpui_kit::test]
fn locked_detail_keeps_its_notice_above_the_empty_transcript(cx: &mut TestAppContext) {
    use crate::runtime::insights::InsightsSnapshot;
    use ccr_app::{runtime::RuntimeOwner, sessions::SessionDetail};
    use ccr_store::sessions::{AgentSessionAgentId, AgentSessionFidelity, AgentSessionMessagePage};
    use std::sync::Arc;

    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let services = super::empty_services(&owner, root.path());
    let (handle, view) = super::open_view(cx, services, 960., 640.);
    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |this, cx| {
            super::inject(this, vec![], vec![], None);
            this.detail.archive_id = Some("synthetic-locked".into());
            this.detail.detail = Some(Arc::new(InsightsSnapshot::Detail(SessionDetail {
                archive_id: "synthetic-locked".into(),
                agent: AgentSessionAgentId::Antigravity,
                variant: "synthetic".into(),
                total_messages: None,
                page_tool_messages: 0,
                page: AgentSessionMessagePage {
                    messages: vec![],
                    next_before: None,
                    has_older: false,
                    fidelity: AgentSessionFidelity::Locked,
                },
            })));
            cx.notify();
        });
        window.render_frame(cx);
        let notice = window.find("session-fidelity-notice");
        assert!(notice.visible());
        assert!(notice.label().is_some_and(|s| s.starts_with("Locked:")));
        assert!(notice.bounds().bottom() <= window.find("session-transcript").bounds().top());
        assert_eq!(mounted_message_count(window), 0);
        assert_eq!(
            window.find("session-detail-counts").label(),
            Some("Message count unavailable")
        );
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn heavy_transcript_separates_new_prompts_without_breaking_the_timeline(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let (_root, owner, services, info) = heavy_fixture::build_in_tempdir(1);
    let (handle, _) = open_shell_and_select_session(
        cx,
        services,
        Default::default(),
        1600.,
        1440.,
        Some(&info.heavy_archive_id),
    )
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let fixed = window.find("session-pane-decisions").bounds();
        window.click_at("session-transcript", gpui_kit::point(px(4.), px(4.)), cx);
        window.press("end", cx);
        window.render_frame(cx);
        let [prompt, reply, tool, next] = [
            ("session-message:116", "User · "),
            ("session-message:117", "Assistant · "),
            ("session-message:118", "Tool · read_file · "),
            ("session-message:119", "User · "),
        ]
        .map(|(id, role)| {
            let node = window.find(id);
            assert!(node.visible());
            assert!(node.label().is_some_and(|label| label.starts_with(role)));
            node.bounds()
        });
        assert_eq!(reply.top() - prompt.bottom(), px(12.));
        assert_eq!(tool.top() - reply.bottom(), px(12.));
        assert_eq!(next.top() - tool.bottom(), px(24.));
        assert_eq!(prompt.left(), reply.left());
        assert_eq!(prompt.right(), reply.right());
        assert_eq!(fixed, window.find("session-pane-decisions").bounds());
        assert!(mounted_message_count(window) < 20);
        assert_snapshots_exclude_body(window, &[], "end");
        window.press("home", cx);
        window.render_frame(cx);
        assert!(window.find("session-message:20").visible());
        assert!(window.try_find("session-message:119").is_none());
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

/// 按原生事件路径仅派发 `KeyDown(enter)`（`KeyUp` 在下一帧绘制后才到达），复现 `gpui-pre`
/// 真实帧序：`pending_next_frame_callbacks` 先于 `window.draw` 执行。
fn dispatch_enter_key_down(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    let keystroke = gpui_kit::Keystroke::parse("enter").unwrap();
    window.dispatch_event(
        gpui_kit::PlatformInput::KeyDown(gpui_kit::KeyDownEvent {
            keystroke,
            is_held: false,
            prefer_character_input: false,
        }),
        cx,
    );
}

fn dispatch_enter_key_up(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    let keystroke = gpui_kit::Keystroke::parse("enter").unwrap();
    window.dispatch_event(
        gpui_kit::PlatformInput::KeyUp(gpui_kit::KeyUpEvent { keystroke }),
        cx,
    );
}

/// 按原生事件路径点击目标中心点且不插入 `render_frame`，保持 `rendered_frame.tab_stops`
/// 停留在点击前的旧帧，直到显式调用 `simulate_next_frame` 与 `render_frame`。
fn dispatch_click_without_draw(
    window: &mut gpui_kit::Window,
    id: impl Into<gpui_kit::ElementId>,
    cx: &mut gpui_kit::App,
) {
    let target = window.find(id);
    assert!(target.visible());
    let position = target.bounds().center();
    let modifiers = window.modifiers();
    window.dispatch_event(
        gpui_kit::PlatformInput::MouseMove(gpui_kit::MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers,
        }),
        cx,
    );
    window.dispatch_event(
        gpui_kit::PlatformInput::MouseDown(gpui_kit::MouseDownEvent {
            button: gpui_kit::MouseButton::Left,
            position,
            modifiers,
            click_count: 1,
            first_mouse: false,
        }),
        cx,
    );
    window.dispatch_event(
        gpui_kit::PlatformInput::MouseUp(gpui_kit::MouseUpEvent {
            button: gpui_kit::MouseButton::Left,
            position,
            modifiers,
            click_count: 1,
        }),
        cx,
    );
}

#[gpui_kit::test]
async fn narrow_drill_in_focuses_back_button_before_next_draw_in_shell(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (_root, owner, services, info) = heavy_fixture::build_scenario(0, true);
    let mixed_id = info.mixed_archive_id.as_deref().unwrap().to_string();
    let (handle, view) = open_shell_and_select_session(
        cx,
        services,
        Default::default(),
        960.,
        640.,
        Some(&mixed_id),
    )
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        // 先返回列表，确保上一帧 tab_stops 中未挂载 session-pane。
        window.click("insights-back", cx);
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        assert!(window.try_find("session-pane").is_none());
        assert_eq!(window.find("session-listbox").focused(), Some(true));
        assert_eq!(view.read(cx).selected.as_deref(), Some(mixed_id.as_str()));

        // 键盘 up + enter 钻入：按原生 GPUI 帧序先派发 next_frame 回调再绘制。
        window.press("up", cx);
        dispatch_enter_key_down(window, cx);
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        dispatch_enter_key_up(window, cx);
        assert!(window.try_find("session-list").is_none());
        assert_eq!(
            window.find("nav-dashboard").focused(),
            Some(false),
            "keyboard drill-in must not wrap focus to sidebar Overview"
        );
        assert_eq!(
            window.find("insights-back").focused(),
            Some(true),
            "keyboard drill-in must focus Back to list"
        );

        // 再次返回列表卸载 session-pane，验证鼠标点击行在同样原生帧序下聚焦返回按钮。
        window.click("insights-back", cx);
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        assert!(window.try_find("session-pane").is_none());

        dispatch_click_without_draw(
            window,
            gpui_kit::SharedString::from(format!("insights-row:{mixed_id}")),
            cx,
        );
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        assert!(window.try_find("session-list").is_none());
        assert_eq!(
            window.find("nav-dashboard").focused(),
            Some(false),
            "pointer drill-in must not wrap focus to sidebar Overview"
        );
        assert_eq!(
            window.find("insights-back").focused(),
            Some(true),
            "pointer drill-in must focus Back to list"
        );

        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn narrow_drill_in_deferred_focus_guards_wide_reset_and_trash(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (_root, owner, services, info) = heavy_fixture::build_scenario(0, true);
    let mixed_id = info.mixed_archive_id.as_deref().unwrap().to_string();
    let (handle, view) = open_shell_and_select_session(
        cx,
        services,
        Default::default(),
        960.,
        640.,
        Some(&mixed_id),
    )
    .await;

    cx.update_window(handle, |_, window, cx| {
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        window.click("insights-back", cx);
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        assert!(window.try_find("session-pane").is_none());
        assert_eq!(window.find("session-listbox").focused(), Some(true));

        // 守卫 1：延迟回调执行前已重置详情，不抢走列表焦点。
        dispatch_enter_key_down(window, cx);
        view.update(cx, |this, cx| {
            this.reset_session_detail();
            cx.notify();
        });
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        dispatch_enter_key_up(window, cx);
        assert!(window.try_find("session-pane").is_none());
        assert_eq!(
            window.find("session-listbox").focused(),
            Some(true),
            "resetting detail before next_frame must preserve listbox focus"
        );
        assert_eq!(window.find("nav-dashboard").focused(), Some(false));

        // 守卫 2：延迟回调执行前已打开废纸篓（详情代次不变且仍为窄窗），不抢走当前焦点。
        dispatch_enter_key_down(window, cx);
        window.click("session-open-trash", cx);
        window.click("nav-agent-sessions", cx);
        assert_eq!(window.find("nav-agent-sessions").focused(), Some(true));
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        dispatch_enter_key_up(window, cx);
        assert!(window.find("session-trash-panel").visible());
        assert!(window.try_find("insights-back").is_none());
        assert_eq!(
            window.find("nav-agent-sessions").focused(),
            Some(true),
            "opening CCR trash before next_frame must not steal focus"
        );
        assert_eq!(window.find("nav-dashboard").focused(), Some(false));

        // 关闭废纸篓并返回列表，准备验证切回宽窗守卫。
        window.click("session-trash-close", cx);
        window.render_frame(cx);
        window.click("insights-back", cx);
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        assert!(window.try_find("session-pane").is_none());
        assert_eq!(window.find("session-listbox").focused(), Some(true));

        // 守卫 3：窄窗触发 drill-in，但在延迟回调执行前已切回宽窗（>= SPLIT_WIDTH），不抢走列表焦点。
        dispatch_enter_key_down(window, cx);
    })
    .unwrap();

    cx.simulate_window_resize(handle, gpui_kit::size(px(1280.), px(800.)));

    cx.update_window(handle, |_, window, cx| {
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        dispatch_enter_key_up(window, cx);
        assert!(window.find("session-list").visible());
        assert!(window.find("session-pane").visible());
        assert!(window.try_find("insights-back").is_none());
        assert_eq!(
            window.find("session-listbox").focused(),
            Some(true),
            "resizing to wide split before next_frame must not steal listbox focus"
        );
        assert_eq!(window.find("nav-dashboard").focused(), Some(false));
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}
