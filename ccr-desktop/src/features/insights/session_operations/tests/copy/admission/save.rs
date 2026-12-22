use super::*;

async fn save_new_file(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    target: &Path,
    content: &str,
) {
    choose_save_path(cx, handle, target);
    expect_feedback(cx, handle, SAVED).await;
    assert!(fs::read_to_string(target).unwrap() == content);
}

#[gpui_kit::test]
async fn copy_refusals_survive_cancel_conflict_and_save_on_one_preview(cx: &mut TestAppContext) {
    let (root, owner, services, _, id) = fixture();
    let (handle, view) = open_preview(cx, services, id).await;
    let reviewed = reviewed_preview(cx, &view);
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

        choose_save_path(cx, handle, &existing);
        expect_feedback(cx, handle, CONFLICT).await;
        assert_eq!(fs::read_to_string(&existing).unwrap(), "untouched");
        expect_refusal(cx, handle, reason);

        let saved = root.path().join(format!("{reason:?}.md"));
        save_new_file(cx, handle, &saved, &reviewed.content).await;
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
    save_new_file(cx, b, &root.path().join("other.md"), &reviewed).await;
    let original = fs::read_to_string(&source).unwrap();
    let target = root.path().join("rejected.md");
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
    let late = hold_copy_callback(cx, a, &view, &owner);
    for reason in [AdmissionError::Full, AdmissionError::Stopped] {
        refuse(cx, a, &view, &owner, reason);
        expect_refusal(cx, a, reason);
        expect_clean(cx, b);
    }

    // 在保存结果通知和复制回调之前验证撤权，恢复原件也不得续权。
    fs::write(&source, format!("{original}\n")).unwrap();
    save_before_notification(cx, a, &view, &owner, &target).await;
    assert!(!target.exists());
    fs::write(&source, original).unwrap();
    expect_revoked(cx, a);
    late.send(()).unwrap();
    InsightsView::expect_session_clipboard(cx, a, &view, "sentinel").await;
    expect_feedback(cx, a, CONFLICT).await;
    expect_revoked(cx, a);
    expect_clean(cx, b);
    expect_feedback(cx, b, SAVED).await;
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
