//! Headless checks at the Kit accessibility listener boundary, not the Windows adapter.
use super::{assert_snapshots_exclude_body, open_shell_and_select_session};
use gpui_kit::component::button::Button;
use gpui_kit::test::{TestAppContextExt, TestWindowExt};
use gpui_kit::{
    AccessibleAction, App, AppContext, Element, Global, InteractiveElement, Role, TestAppContext,
    Window, accesskit::Node, div,
};
use std::rc::Rc;

const TOGGLE: &str = "session-message-toggle:22";
type Listener = Rc<dyn Fn(&mut Window, &mut App)>;

// GPUI 的 Window::handle_a11y_action 不公开。仅在本测试的 App 内保留交给 Kit 的回调，
// 不模拟展收逻辑，也不把点击或按键当作无障碍动作。
#[derive(Default)]
struct DisclosureActions(Option<(Node, Listener)>);
impl Global for DisclosureActions {}

pub(in crate::features::insights::sessions) fn observe(
    cx: &mut App,
    id: &str,
    mut button: Button,
    listener: impl Fn(Option<&gpui_kit::accesskit::ActionData>, &mut Window, &mut App) + 'static,
) -> Button {
    if id == TOGGLE && cx.has_global::<DisclosureActions>() {
        // Button 是 RenderOnce，用 Div 的公开 Element 接口读取同一份 Interactivity 后归还。
        let mut element = div();
        std::mem::swap(button.interactivity(), element.interactivity());
        let mut node = Node::new(Role::Button);
        element.write_a11y_info(&mut node);
        std::mem::swap(button.interactivity(), element.interactivity());
        cx.global_mut::<DisclosureActions>().0 =
            Some((node, Rc::new(move |window, cx| listener(None, window, cx))));
    }
    button
}

fn request(action: AccessibleAction, cx: &App) -> Listener {
    let (node, listener) = cx.global::<DisclosureActions>().0.as_ref().unwrap();
    assert!(node.supports_action(action), "{TOGGLE} lacks {action:?}");
    assert_ne!(
        node.supports_action(AccessibleAction::Expand),
        node.supports_action(AccessibleAction::Collapse)
    );
    listener.clone()
}

fn check_output(window: &Window, expanded: bool) {
    let toggle = window.find(TOGGLE);
    assert_eq!(toggle.expanded(), Some(expanded));
    assert_eq!(toggle.focused(), Some(true));
    let label = if expanded { "Collapse" } else { "Show output" };
    assert!(toggle.label().unwrap().contains(label));
    assert_eq!(
        window
            .try_find(("session-message-body", 22_usize))
            .is_some_and(|body| body.visible()),
        expanded
    );
    assert_eq!(
        window.find("session-message-toggle:23").expanded(),
        Some(false)
    );
    assert_snapshots_exclude_body(window, &["[tool-body]"], "accessible disclosure");
}

#[gpui_kit::test]
async fn accessible_disclosure_rejects_old_requests_after_reopening_the_same_ordinal(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    cx.update(|cx| cx.set_global(DisclosureActions::default()));
    let (_root, owner, services, info) = super::super::heavy_fixture::build_in_tempdir(1);
    let (handle, _) = open_shell_and_select_session(
        cx,
        services,
        Default::default(),
        960.,
        1100.,
        Some(&info.heavy_archive_id),
    )
    .await;
    let (expand, path) = cx
        .update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let path = window.find(TOGGLE).path().to_vec();
            let expand = request(AccessibleAction::Expand, cx);
            window.click("insights-back", cx);
            window.render_frame(cx);
            let row =
                gpui_kit::SharedString::from(format!("insights-row:{}", info.heavy_archive_id));
            window.click(row, cx);
            (expand, path)
        })
        .unwrap();
    cx.wait_for(handle, super::Duration::from_secs(10), |window, _| {
        window.try_find(TOGGLE).is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        expand(window, cx);
        window.render_frame(cx);
        assert_eq!(window.find(TOGGLE).expanded(), Some(false));
        assert!(window.find(TOGGLE).path() != path);
        request(AccessibleAction::Expand, cx)(window, cx);
        window.render_frame(cx);
        assert_eq!(window.find(TOGGLE).expanded(), Some(true));
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn accessible_disclosure_sets_the_requested_state_once(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    cx.update(|cx| cx.set_global(DisclosureActions::default()));
    let (_root, owner, services, info) = super::super::heavy_fixture::build_in_tempdir(1);
    let (handle, _) = open_shell_and_select_session(
        cx,
        services,
        Default::default(),
        960.,
        1100.,
        Some(&info.heavy_archive_id),
    )
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        window.click_at(
            "session-transcript",
            gpui_kit::point(gpui_kit::px(4.), gpui_kit::px(4.)),
            cx,
        );
        window.press("tab", cx);
        window.render_frame(cx);
        check_output(window, false);
        let top = window.find("session-message:22").bounds().top();
        let path = window.find(TOGGLE).path().to_vec();
        for (action, expanded) in [
            (AccessibleAction::Expand, true),
            (AccessibleAction::Collapse, false),
        ] {
            let apply = request(action, cx);
            let click = request(AccessibleAction::Click, cx);
            apply(window, cx);
            apply(window, cx);
            window.render_frame(cx);
            check_output(window, expanded);
            click(window, cx);
            window.render_frame(cx);
            check_output(window, expanded);
            apply(window, cx);
            window.render_frame(cx);
            check_output(window, expanded);
            assert_eq!(window.find("session-message:22").bounds().top(), top);
            assert!(window.find(TOGGLE).path() == path);
        }
        request(AccessibleAction::Click, cx)(window, cx);
        window.render_frame(cx);
        check_output(window, true);
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}
