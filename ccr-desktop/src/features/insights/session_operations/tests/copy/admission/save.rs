use super::*;

async fn save_new_file(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<InsightsView>,
    target: &std::path::Path,
    content: &str,
) {
    click(cx, handle, "session-save-markdown");
    assert!(cx.did_prompt_for_new_path());
    cx.simulate_new_path_selection(|_| Some(target.to_owned()));
    cx.wait_for(handle, TIMEOUT, |window, cx| {
        window.try_find("session-feedback").is_some_and(|status| status.visible())
            && matches!(&view.read(cx).session_ops.state.result, Some(Ok(v)) if v.action == Action::Save)
    })
    .await;
    assert!(fs::read_to_string(target).unwrap() == content);
}

#[gpui_kit::test]
async fn copy_refusals_survive_cancel_conflict_and_save_on_one_preview(cx: &mut TestAppContext) {
    let (root, owner, services, _, id) = fixture();
    let (handle, view) = open_preview(cx, services, id).await;
    let reviewed = view.read_with(cx, |v, _| v.session_ops.preview.as_ref().unwrap().1.clone());
    let existing = root.path().join("existing.md");
    fs::write(&existing, "untouched").unwrap();
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
    for reason in [AdmissionError::Full, AdmissionError::Stopped] {
        refuse(cx, handle, &view, &owner, reason);
        expect_refusal(cx, handle, reason);
        click(cx, handle, "session-save-markdown");
        assert!(cx.did_prompt_for_new_path());
        cx.simulate_new_path_selection(|_| None);
        cx.wait_for(handle, TIMEOUT, |window, _| {
            window.find("session-save-markdown").disabled() != Some(true)
        })
        .await;
        expect_refusal(cx, handle, reason);

        click(cx, handle, "session-save-markdown");
        assert!(cx.did_prompt_for_new_path());
        cx.simulate_new_path_selection(|_| Some(existing.clone()));
        cx.wait_for(handle, TIMEOUT, |window, cx| {
            window
                .try_find("session-feedback")
                .is_some_and(|status| status.visible())
                && matches!(
                    view.read(cx).session_ops.state.result,
                    Some(Err(Failure::Conflict))
                )
        })
        .await;
        assert_eq!(fs::read_to_string(&existing).unwrap(), "untouched");
        expect_refusal(cx, handle, reason);

        let saved = root.path().join(format!("{reason:?}.md"));
        save_new_file(cx, handle, &view, &saved, &reviewed.content).await;
        expect_refusal(cx, handle, reason);
    }
    let fresh = InsightsView::export_for_copy(cx, handle, &view).await;
    assert!(fresh == reviewed.content);
    expect_clean(cx, handle);
    click(cx, handle, "session-copy-markdown");
    InsightsView::expect_session_clipboard(cx, handle, &view, &fresh).await;
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}

fn expect_clean(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("session-markdown-preview").visible());
        assert!(window.try_find("session-markdown-refused").is_none());
        assert!(window.try_find("session-markdown-readonly").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
async fn save_revocation_overrides_refusal_and_late_copy_only_on_reviewed_preview(
    cx: &mut TestAppContext,
) {
    let (root, owner, services, source, id) = fixture();
    let (a, view) = open_preview(cx, services.clone(), id.clone()).await;
    let (b, other) = open_preview(cx, services, id).await;
    // 第二个视图入页时会重新索引，先让两个视图都核对同一版本。
    cx.wait_for(a, TIMEOUT, |_, cx| {
        let v = view.read(cx);
        !v.loading && v.list_revision == 2
    })
    .await;
    let reviewed = InsightsView::export_for_copy(cx, a, &view).await;
    save_new_file(cx, b, &other, &root.path().join("other.md"), &reviewed).await;
    let original = fs::read_to_string(&source).unwrap();
    let target = root.path().join("rejected.md");
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
    click(cx, a, "session-copy-markdown");
    wait_for_workers(&owner);
    for reason in [AdmissionError::Full, AdmissionError::Stopped] {
        refuse(cx, a, &view, &owner, reason);
        expect_refusal(cx, a, reason);
        expect_clean(cx, b);
    }

    // 先让保存复核失败，再泵 GPUI 队列交付旧复制成功；不能靠回调或重试才变只读。
    fs::write(&source, format!("{original}\n")).unwrap();
    view.read_with(cx, |v, _| {
        let (origin, preview) = v.session_ops.preview.as_ref().unwrap();
        v.requests
            .start_session_save(
                origin.key.clone(),
                origin.archive_id.clone(),
                preview.clone(),
                target.clone(),
            )
            .unwrap();
        wait_for_workers(&owner);
        assert!(matches!(
            v.requests.session_operation_snapshot().result,
            Some(Err(Failure::Conflict))
        ));
    });
    assert!(!target.exists());
    fs::write(&source, original).unwrap();
    expect_revoked(cx, a);
    InsightsView::expect_session_clipboard(cx, a, &view, "sentinel").await;
    expect_revoked(cx, a);
    expect_clean(cx, b);
    cx.update_window(b, |_, window, cx| {
        assert!(window.find("session-feedback").visible());
        assert!(matches!(&other.read(cx).session_ops.state.result, Some(Ok(v)) if v.action == Action::Save));
    })
    .unwrap();
    click(cx, b, "session-copy-markdown");
    InsightsView::expect_session_clipboard(cx, b, &other, &reviewed).await;
    let fresh = InsightsView::export_for_copy(cx, a, &view).await;
    assert!(fresh == reviewed);
    expect_clean(cx, a);
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
    click(cx, a, "session-copy-markdown");
    InsightsView::expect_session_clipboard(cx, a, &view, &fresh).await;
    for handle in [a, b] {
        cx.update_window(handle, |_, window, _| window.remove_window())
            .unwrap();
    }
    owner.shutdown();
}
