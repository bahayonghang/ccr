use super::*;

#[gpui_kit::test]
async fn expanded_output_keeps_empty_lines_and_measures_only_result_bytes(cx: &mut TestAppContext) {
    check_expanded_output(
        cx,
        r#"{"role":"assistant","content":["task",{"type":"tool_result","output":[{"content":""},{"content":"字"},{"content":""}]},""]}
{"role":"user","content":["",{"type":"tool_result","content":["","y"]},"z","",{"type":"tool_result","text":"end"},""]}
{"message":{"type":"ToolResult","payload":{"return_value":{"type":"tool_result"}}}}"#,
        [
            ("task\n", "task\n\n字\n\n", "Collapse output, 3 lines, 5 B"),
            ("\nz\n\n", "\n\ny\nz\n\nend\n", "Collapse output, 3 lines, 6 B"),
        ],
        false,
    )
    .await;
}

#[gpui_kit::test]
async fn expanded_output_keeps_empty_lines_around_results_without_prose(cx: &mut TestAppContext) {
    check_expanded_output(
        cx,
        r#"{"role":"user","content":[{"type":"tool_result","text":"x"},""]}
{"role":"assistant","content":["",{"type":"tool_result","text":"  "},"\t",""]}
{"role":"user","content":[" ",{"type":"tool_result","is_error":true},""]}"#,
        [
            ("", "x\n", "Collapse output, 2 lines, 2 B"),
            ("", "\n  \n\t\n", "Collapse output, 4 lines, 6 B"),
        ],
        false,
    )
    .await;
}

#[gpui_kit::test]
async fn clipped_blank_prose_keeps_the_result_in_the_disclosure(cx: &mut TestAppContext) {
    const LIMIT: usize = 256 * 1024;
    let blank = " ".repeat(LIMIT);
    let events = format!(
        r#"{{"role":"user","content":[{{"type":"tool_result","text":"x"}},"{blank}"]}}
{{"role":"assistant","content":["{blank}",{{"type":"tool_result","text":"字"}}]}}
{{"role":"user","content":["{blank}",{{"type":"tool_result","is_error":true}}]}}"#
    );
    let label = "Collapse output, 2 lines, 256 KiB";
    check_expanded_output(
        cx,
        &events,
        [
            ("", &format!("x\n{}", &blank[..LIMIT - 2]), label),
            ("", &format!("{}\n字", &blank[..LIMIT - 4]), label),
        ],
        true,
    )
    .await;
}

async fn check_expanded_output(
    cx: &mut TestAppContext,
    events: &str,
    cases: [(&str, &str, &str); 2],
    clipped: bool,
) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let dir = root.path().join("home/.kimi/sessions/p");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("wire.jsonl"), events).unwrap();
    let pool = index(root.path());
    let row = sessions::list_sessions(&pool, Default::default())
        .unwrap()
        .items
        .remove(0);
    let (handle, view) = open_counts(cx, empty_services(&owner, root.path()), row).await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let empty = &view.read(cx).detail.messages[2];
        assert_eq!((empty.line_count, empty.size_label.as_ref()), (0, "0 B"));
        assert!(displayed_text(empty, true).is_empty());
        assert!(window.try_find("session-message-toggle:2").is_none());
        for (i, (prose, expanded, label)) in cases.into_iter().enumerate() {
            let toggle = SharedString::from(format!("session-message-toggle:{i}"));
            let id = SharedString::from(format!("session-message:{i}"));
            assert_eq!(
                window
                    .find(id.clone())
                    .label()
                    .unwrap()
                    .contains("Clipped in archive"),
                clipped
            );
            window.click(toggle.clone(), cx);
            window.render_frame(cx);
            scroll_item_toggle_into_view(window, &view, i, &id, &toggle, cx);
            assert_eq!(window.find(toggle.clone()).expanded(), Some(true));
            let message = &view.read(cx).detail.messages[i];
            assert!(displayed_text(message, true) == expanded);
            assert_eq!(window.find(toggle.clone()).label(), Some(label));
            window.click(toggle, cx);
            window.render_frame(cx);
            assert!(displayed_text(&view.read(cx).detail.messages[i], false) == prose);
        }
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}
