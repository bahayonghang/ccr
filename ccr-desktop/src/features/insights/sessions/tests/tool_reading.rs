//! Tool disclosure in the real virtualized transcript.
use super::{
    assert_snapshots_exclude_body, dispatch_wheel, displayed_text, open_shell_and_select_session,
    scroll_item_toggle_into_view,
};
use crate::features::insights::sessions::heavy_fixture;
use crate::locales::Language;
use crate::runtime::preferences::DesktopPreferences;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, SharedString, TestAppContext, point, px};

#[gpui_kit::test]
async fn dense_fences_leave_one_plain_tail_within_the_block_limit(cx: &mut TestAppContext) {
    use crate::runtime::insights::session_operations::tests::fixture;
    cx.executor().allow_parking();
    let (_root, owner, services, source, id) = fixture();
    let body = format!(
        "{}plain\n```\ntail\n```\nend",
        "```\ncode\n```\n".repeat(255)
    );
    let data = serde_json::json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":body}});
    std::fs::write(source, data.to_string()).unwrap();
    let (handle, view) = open_shell_and_select_session(
        cx,
        services,
        DesktopPreferences::default(),
        1280.,
        800.,
        Some(&id),
    )
    .await;
    cx.update_window(handle, |_, window, cx| {
        let message = &view.read(cx).detail.messages[0];
        let blocks = message.displayed_blocks(true);
        assert_eq!(blocks.len(), 256);
        assert!(blocks[254].mono && !blocks[255].mono);
        assert_eq!(displayed_text(message, true), body);
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn long_lines_wrap_in_the_transcript_and_previews_stay_bounded(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (_root, owner, services, info) = heavy_fixture::build_in_tempdir(0);
    let mut prefs = DesktopPreferences::default();
    prefs.typography.mono_size = 20;
    let (handle, view) = open_shell_and_select_session(
        cx,
        services,
        prefs,
        1200.,
        800.,
        Some(&info.heavy_archive_id),
    )
    .await;
    cx.update_window(handle, |_, window, cx| {
        let row = SharedString::from("session-message:27");
        let toggle = SharedString::from("session-message-toggle:27");
        scroll_item_toggle_into_view(window, &view, 7, &row, &toggle, cx);
        let folded = window.find(row.clone()).bounds();
        let area = window.find("session-transcript").bounds();
        let before = window.find("session-header").bounds();
        window.click(toggle.clone(), cx);
        window.render_frame(cx);
        let body = window.find(("session-message-body", 27_usize)).bounds();
        assert!(body.left() >= area.left() && body.right() <= area.right());
        assert!(
            body.size.height > area.size.height * 10.,
            "long token was not wrapped"
        );
        assert_eq!(window.find(row.clone()).bounds().top(), folded.top());
        let cached = view.read(cx).detail.messages[7]
            .displayed_blocks(true)
            .as_ptr();
        dispatch_wheel(window, area.center(), -120., cx);
        window.render_frame(cx);
        assert_eq!(window.find("session-header").bounds(), before);
        assert!(
            window
                .find(("session-message-body", 27_usize))
                .bounds()
                .top()
                < body.top()
        );
        assert_eq!(
            view.read(cx).detail.messages[7]
                .displayed_blocks(true)
                .as_ptr(),
            cached
        );
        assert!(displayed_text(&view.read(cx).detail.messages[7], true).ends_with("[line-tail]"));
        scroll_item_toggle_into_view(window, &view, 7, &row, &toggle, cx);
        assert!(window.find(toggle.clone()).visible());
        assert_snapshots_exclude_body(window, &["[line-tail]", "xxxxxxxx"], "long token");
        window.click(toggle.clone(), cx);
        window.render_frame(cx);
        assert_eq!(window.find(row).bounds(), folded);
        assert_eq!(window.find(toggle).expanded(), Some(false));
        let messages = &view.read(cx).detail.messages;
        let lines = displayed_text(&messages[9], false);
        assert_eq!(lines.lines().count(), 12);
        assert!(lines.ends_with('…') && lines.starts_with("  短行\n"));
        let cjk = displayed_text(&messages[10], false);
        assert!(cjk.len() <= 1024 && cjk.ends_with('…'));
        assert!(displayed_text(&messages[10], true).starts_with(cjk.trim_end_matches('…')));
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn only_output_and_closed_fences_follow_the_code_font_size(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (_root, owner, services, info) = heavy_fixture::build_in_tempdir(0);
    let mut measured = Vec::new();
    for size in [12, 20] {
        let mut prefs = DesktopPreferences::default();
        prefs.typography.mono_size = size;
        let (handle, view) = open_shell_and_select_session(
            cx,
            services.clone(),
            prefs,
            960.,
            1440.,
            Some(&info.heavy_archive_id),
        )
        .await;
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("session-message-toggle:22", cx);
            window.render_frame(cx);
            let heights = [21_usize, 22, 24, 26].map(|i| {
                let body = window.find(("session-message-body", i));
                assert!(body.visible());
                body.bounds().size.height
            });
            measured.push(heights);
            let messages = &view.read(cx).session_detail().unwrap().page.messages;
            assert!(messages[2].content == "  [tool-body] ok\n\t行 🧪");
            assert!(
                messages[4].content
                    == "[code-body] before\n```rs\n    let a = 1;\n\n\t// 行 🧪  \n```\nafter"
            );
            for index in [1, 2, 4, 6] {
                let shown = &view.read(cx).detail.messages[index];
                assert!(displayed_text(shown, index == 2) == messages[index].content);
            }
            assert_snapshots_exclude_body(
                window,
                &["[code-body]", "[tool-body]", "example.invalid"],
                "code",
            );
            window.remove_window();
        })
        .unwrap();
    }
    let [prose, terminal, mixed, unclosed] = measured[0];
    let [prose_large, terminal_large, mixed_large, unclosed_large] = measured[1];
    assert!(terminal_large > terminal, "terminal ignored the code size");
    assert!(mixed_large > mixed, "closed fence ignored the code size");
    assert_eq!(prose_large, prose);
    assert_eq!(unclosed_large, unclosed);
    owner.shutdown();
}

#[gpui_kit::test]
async fn consecutive_results_disclose_independently_without_hiding_the_reply(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let (_root, owner, services, info) = heavy_fixture::build_in_tempdir(1);
    for (language, tool, error, show, hide) in [
        (
            Language::English,
            "Tool",
            "Tool error",
            "Show output",
            "Collapse",
        ),
        (Language::Chinese, "工具", "工具报错", "展开输出", "收起"),
    ] {
        let prefs = DesktopPreferences {
            language,
            ..Default::default()
        };
        let (handle, view) = open_shell_and_select_session(
            cx,
            services.clone(),
            prefs,
            960.,
            1100.,
            Some(&info.heavy_archive_id),
        )
        .await;
        cx.update_window(handle, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.render_frame(cx);
            let short = "session-message-toggle:22";
            let long = "session-message-toggle:23";
            assert!(
                window.try_find(short).is_some(),
                "short tool output has no disclosure"
            );
            let label = window.find(short).label().unwrap().to_owned();
            assert!(label.contains(show) && label.contains('2') && label.contains(" B"));
            assert_eq!(window.find(short).expanded(), Some(false));
            assert_eq!(window.find(long).expanded(), Some(false));
            let header = window
                .find("session-message:22")
                .label()
                .unwrap()
                .to_owned();
            assert!(
                header.starts_with(tool) && header.contains(error) && !header.contains("inspect")
            );
            assert!(window.find(("session-message-error", 22_usize)).visible());
            assert!(
                window
                    .find("session-message:23")
                    .label()
                    .unwrap()
                    .contains("cargo_test")
            );
            assert!(
                !window
                    .find("session-message:25")
                    .label()
                    .unwrap()
                    .contains(error)
            );
            let unit = if language == Language::English {
                "1 line,"
            } else {
                "1 行，"
            };
            assert!(
                window
                    .find("session-message-toggle:25")
                    .label()
                    .unwrap()
                    .contains(unit)
            );
            assert!(window.try_find("session-message-toggle:21").is_none());
            assert!(window.find(("session-message-body", 21_usize)).visible());
            assert!(
                window
                    .try_find(("session-message-body", 22_usize))
                    .is_none()
            );
            assert!(
                window
                    .try_find(("session-message-body", 23_usize))
                    .is_none()
            );
            let folded = window.find("session-message:22").bounds();
            window.click_at("session-transcript", point(px(4.), px(4.)), cx);
            window.press("tab", cx);
            window.render_frame(cx);
            assert_eq!(window.find(short).focused(), Some(true));
            window.press("enter", cx);
            window.render_frame(cx);
            assert!(window.find(("session-message-body", 22_usize)).visible());
            assert_eq!(window.find(short).expanded(), Some(true));
            assert!(window.find(short).label().unwrap().contains(hide));
            assert_eq!(window.find(long).expanded(), Some(false));
            assert_eq!(
                window.find("session-message:22").bounds().top(),
                folded.top()
            );
            assert_snapshots_exclude_body(window, &["[tool-body]"], "short tool");
            window.press("space", cx);
            window.render_frame(cx);
            assert_eq!(window.find(short).expanded(), Some(false));
            assert_eq!(window.find("session-message:22").bounds(), folded);
            window.click(short, cx);
            window.render_frame(cx);
            assert_eq!(window.find(short).expanded(), Some(true));

            // 报错但无输出的结果只保留标题和警告，不提供空的展开动作。
            view.update(cx, |this, cx| {
                this.detail
                    .transcript_scroll
                    .scroll_to(gpui_kit::ListOffset {
                        item_ix: 11,
                        offset_in_item: px(0.),
                    });
                cx.notify();
            });
            window.render_frame(cx);
            let empty = window.find("session-message:31");
            assert!(empty.label().unwrap().contains(error));
            assert!(window.find(("session-message-error", 31_usize)).visible());
            assert!(window.try_find("session-message-toggle:31").is_none());
            assert!(
                window
                    .try_find(("session-message-body", 31_usize))
                    .is_none()
            );
            window.remove_window();
        })
        .unwrap();
    }
    owner.shutdown();
}
