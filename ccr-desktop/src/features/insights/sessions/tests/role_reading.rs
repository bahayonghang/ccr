//! Reading order and spacing in the mounted, variable-height transcript.
use super::{assert_snapshots_exclude_body, mounted_message_count, open_shell_and_select_session};
use crate::features::insights::sessions::heavy_fixture;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, TestAppContext, px};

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
