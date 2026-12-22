use super::*;

fn expect_no_feedback(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("session-feedback").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
async fn independent_views_reject_a_copy_across_a_completed_writer(cx: &mut TestAppContext) {
    let (root, owner, services, source, id) = fixture();
    let ((a, reader), (b, writer), content) = open_matching_previews(cx, services, id).await;
    let bytes = fs::read_to_string(&source).unwrap();
    for source_changed in [false, true] {
        cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
        let late = hold_copy_callback(cx, a, &reader, Completion::Success(())).await;
        let target = if source_changed {
            fs::write(&source, format!("{bytes}\n")).unwrap();
            root.path().join("denied.md")
        } else {
            let existing = root.path().join("existing.md");
            fs::write(&existing, "untouched").unwrap();
            existing
        };
        save_before_notification(cx, b, &writer, &owner, &target).await;
        assert_eq!(
            writer.read_with(cx, |v, _| v.requests.index_snapshot().committed),
            2
        );
        // 还原原件后再交付旧复制。两种冲突都跨过了一次已结束的写入，只有来源冲突撤权。
        if source_changed {
            assert!(!target.exists());
            fs::write(&source, &bytes).unwrap();
        } else {
            assert_eq!(fs::read_to_string(target).unwrap(), "untouched");
        }
        late.send(()).unwrap();
        InsightsView::expect_session_clipboard(cx, a, &reader, "sentinel").await;
        expect_feedback(cx, b, CONFLICT).await;
        cx.update_window(b, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.try_find("session-markdown-readonly").is_some(),
                source_changed
            );
        })
        .unwrap();
        expect_no_feedback(cx, a);
        // 另一视图不接收失败反馈，也不继承对方预览的撤权；新点击仍需重新校验。
        click(cx, a, "session-copy-markdown");
        InsightsView::expect_session_clipboard(cx, a, &reader, &content).await;
    }
    // 另一视图已经受理但尚未完成保存时，新点击也不能复制。
    assert!(InsightsView::export_for_copy(cx, b, &writer).await == content);
    let saved = root.path().join("saved.md");
    let release = pause_save(cx, b, &writer, &saved).await;
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
    click(cx, a, "session-copy-markdown");
    InsightsView::expect_session_clipboard(cx, a, &reader, "sentinel").await;
    release.send(()).unwrap();
    expect_feedback(cx, b, SAVED).await;
    assert!(fs::read_to_string(saved).unwrap() == content);
    expect_no_feedback(cx, a);
    click(cx, a, "session-copy-markdown");
    InsightsView::expect_session_clipboard(cx, a, &reader, &content).await;
    for handle in [a, b] {
        cx.update_window(handle, |_, window, _| window.remove_window())
            .unwrap();
    }
    owner.shutdown();
}
