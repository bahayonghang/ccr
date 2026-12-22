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
    let (a, reader) = open_preview(cx, services.clone(), id.clone()).await;
    let (b, writer) = open_sessions(cx, services);
    // 两个独立 new 的视图都完成第二轮入页索引的补读，再核对同一版本。
    cx.wait_for(b, TIMEOUT, |_, cx| {
        [&reader, &writer].into_iter().all(|view| {
            let v = view.read(cx);
            !v.loading && v.list_revision == 2
        })
    })
    .await;
    let content = InsightsView::export_for_copy(cx, a, &reader).await;
    cx.update_window(b, |_, window, cx| {
        window.render_frame(cx);
        window.click(SharedString::from(format!("insights-row:{id}")), cx);
    })
    .unwrap();
    cx.wait_for(b, TIMEOUT, |window, _| {
        window.try_find("session-export").is_some()
    })
    .await;
    assert!(InsightsView::export_for_copy(cx, b, &writer).await == content);
    let bytes = fs::read_to_string(&source).unwrap();
    for source_changed in [false, true] {
        cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
        let late = hold_copy_callback(cx, a, &reader, &owner);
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
