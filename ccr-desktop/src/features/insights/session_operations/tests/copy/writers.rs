use super::*;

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
        click(cx, a, "session-copy-markdown");
        let late = reader.update(cx, |v, _| v.pending_copy_callback(&owner));
        let target = if source_changed {
            fs::write(&source, format!("{bytes}\n")).unwrap();
            root.path().join("denied.md")
        } else {
            let existing = root.path().join("existing.md");
            fs::write(&existing, "untouched").unwrap();
            existing
        };
        writer.read_with(cx, |v, _| {
            let (origin, preview) = v.session_ops.preview.as_ref().unwrap();
            v.requests
                .start_session_save(
                    origin.key.clone(),
                    id.clone(),
                    preview.clone(),
                    target.clone(),
                )
                .unwrap();
            wait_for_workers(&owner);
            assert!(matches!(
                v.requests.session_operation_snapshot().result,
                Some(Err(Failure::Conflict))
            ));
            assert_eq!(v.requests.index_snapshot().committed, 2);
        });
        // 还原原件后再交付旧复制。两种冲突都跨过了一次已结束的写入，只有来源冲突撤权。
        if source_changed {
            assert!(!target.exists());
            fs::write(&source, &bytes).unwrap();
        } else {
            assert_eq!(fs::read_to_string(target).unwrap(), "untouched");
        }
        late.await;
        InsightsView::expect_session_clipboard(cx, a, &reader, "sentinel").await;
        cx.update_window(b, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.try_find("session-markdown-readonly").is_some(),
                source_changed
            );
        })
        .unwrap();
        reader.read_with(cx, |v, _| {
            assert!(v.requests.session_operation_snapshot().result.is_none());
            assert!(v.session_ops.state.result.is_none());
        });
        // 另一视图不接收失败反馈，也不继承对方预览的撤权；新点击仍需重新校验。
        click(cx, a, "session-copy-markdown");
        InsightsView::expect_session_clipboard(cx, a, &reader, &content).await;
    }
    // 另一视图已经受理但尚未完成保存时，新点击也不能复制。
    assert!(InsightsView::export_for_copy(cx, b, &writer).await == content);
    let (ready, release) = writer.read_with(cx, |v, _| v.requests.pause_delivery());
    click(cx, b, "session-save-markdown");
    assert!(cx.did_prompt_for_new_path());
    let saved = root.path().join("saved.md");
    cx.simulate_new_path_selection(|_| Some(saved.clone()));
    cx.wait_for(b, TIMEOUT, |_, cx| writer.read(cx).session_ops.state.busy)
        .await;
    ready.recv_timeout(TIMEOUT).unwrap();
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
    click(cx, a, "session-copy-markdown");
    InsightsView::expect_session_clipboard(cx, a, &reader, "sentinel").await;
    release.send(()).unwrap();
    cx.wait_for(b, TIMEOUT, |_, cx| {
        matches!(&writer.read(cx).session_ops.state.result, Some(Ok(v)) if v.action == Action::Save)
    })
    .await;
    assert!(fs::read_to_string(saved).unwrap() == content);
    assert!(reader.read_with(cx, |v, _| v.session_ops.state.result.is_none()));
    click(cx, a, "session-copy-markdown");
    InsightsView::expect_session_clipboard(cx, a, &reader, &content).await;
    for handle in [a, b] {
        cx.update_window(handle, |_, window, _| window.remove_window())
            .unwrap();
    }
    owner.shutdown();
}
