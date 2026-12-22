use super::*;

#[gpui_kit::test]
async fn a_path_choice_is_not_a_writer_and_cannot_outlive_copy_revocation(cx: &mut TestAppContext) {
    let (root, owner, services, source, id) = fixture();
    let (handle, view) = open_preview(cx, services, id).await;
    let writes = view.read_with(cx, |v, _| v.requests.observe_session_operations());
    let markdown = reviewed_preview(cx, &view);
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
    click(cx, handle, "session-save-markdown");
    assert!(cx.did_prompt_for_new_path());
    click(cx, handle, "session-copy-markdown");
    InsightsView::expect_session_clipboard(cx, handle, &view, &markdown.content).await;
    cx.simulate_new_path_selection(|_| None);
    cx.wait_for(handle, TIMEOUT, |_, cx| !view.read(cx).session_ops_active())
        .await;
    assert!(writes.writer_unchanged());

    // 打开第二次选路后，已受理的复制复核失败。原件还原也不能授权这次选路。
    click(cx, handle, "session-save-markdown");
    assert!(cx.did_prompt_for_new_path());
    let original = fs::read_to_string(&source).unwrap();
    fs::write(&source, format!("{original}\n")).unwrap();
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
    click(cx, handle, "session-copy-markdown");
    InsightsView::expect_session_clipboard(cx, handle, &view, "sentinel").await;
    fs::write(&source, original).unwrap();
    let target = root.path().join("stale-choice.md");
    cx.simulate_new_path_selection(|_| Some(target.clone()));
    cx.wait_for(handle, TIMEOUT, |_, cx| !view.read(cx).session_ops_active())
        .await;
    assert!(writes.writer_unchanged());
    assert!(!target.exists());
    expect_read_only(cx, handle, &view).await;
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn wrong_environment_rejects_save_without_revoking_the_local_source(cx: &mut TestAppContext) {
    let (root, owner, services, _, id) = fixture();
    let local = services.environment();
    let (handle, view) = open_preview(cx, services.clone(), id).await;
    let requests = view.read_with(cx, |v, _| v.fixture_copy_requests());
    let target = root.path().join("wrong-environment.md");
    let release = pause_save(cx, handle, &view, &target).await;
    // 只改变请求的环境守卫，不触发外壳切换、连接或捕获。
    services.select_environment(ccr_app::runtime::EnvironmentId::Ssh("offline".into()));
    release.send(()).unwrap();
    wait_for_workers(&owner);
    assert!(requests.session_operation_snapshot().result.is_none());
    assert!(!target.exists());
    services.select_environment(local);
    assert!(matches!(
        requests.session_operation_snapshot().result,
        Some(Err(Failure::Conflict))
    ));
    expect_feedback(cx, handle, CONFLICT).await;
    let reviewed = reviewed_preview(cx, &view);
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
    click(cx, handle, "session-copy-markdown");
    InsightsView::expect_session_clipboard(cx, handle, &view, &reviewed.content).await;
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn destination_conflict_keeps_copy_and_save_available(cx: &mut TestAppContext) {
    let (root, owner, services, _, id) = fixture();
    let (handle, view) = open_preview(cx, services, id).await;
    let target = root.path().join("existing.md");
    fs::write(&target, "untouched").unwrap();
    choose_save_path(cx, handle, &target);
    expect_feedback(cx, handle, CONFLICT).await;
    assert!(fs::read_to_string(target).unwrap() == "untouched");
    let reviewed = reviewed_preview(cx, &view);
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
    click(cx, handle, "session-copy-markdown");
    InsightsView::expect_session_clipboard(cx, handle, &view, &reviewed.content).await;
    let retry = root.path().join("retry.md");
    choose_save_path(cx, handle, &retry);
    expect_feedback(cx, handle, SAVED).await;
    assert!(fs::read_to_string(retry).unwrap() == reviewed.content);
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn late_save_rejection_does_not_revoke_an_identical_new_export(cx: &mut TestAppContext) {
    let (root, owner, services, source, id) = fixture();
    let (handle, view) = open_preview(cx, services, id).await;
    let target = root.path().join("late.md");
    let (origin, old) = view.read_with(cx, |v, _| v.session_ops.preview.clone().unwrap());
    let requests = view.read_with(cx, |v, _| v.fixture_copy_requests());
    let (ready, release) = requests.pause_delivery();
    requests
        .start_session_save(
            origin.key.clone(),
            origin.archive_id.clone(),
            old.clone(),
            target.clone(),
        )
        .unwrap();
    ready.recv_timeout(TIMEOUT).unwrap();
    // 写任务已受理，界面尚未收到忙碌态。在旧保存复核之前完成新导出。
    let original = fs::read_to_string(&source).unwrap();
    fs::write(&source, format!("{original}\n")).unwrap();
    let fresh = InsightsView::export_for_copy(cx, handle, &view).await;
    assert!(fresh == old.content);
    assert!(!Arc::ptr_eq(&reviewed_preview(cx, &view), &old));
    release.send(()).unwrap();
    expect_feedback(cx, handle, CONFLICT).await;
    assert!(!target.exists());
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
    click(cx, handle, "session-copy-markdown");
    InsightsView::expect_session_clipboard(cx, handle, &view, &fresh).await;
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn rejected_save_revokes_only_the_reviewed_preview(cx: &mut TestAppContext) {
    let (root, owner, services, source, id) = fixture();
    let (handle, view) = open_preview(cx, services, id).await;
    let reviewed = reviewed_preview(cx, &view);
    let original = fs::read_to_string(&source).unwrap();
    let target = root.path().join("rejected.md");
    let release = pause_save(cx, handle, &view, &target).await;
    fs::write(&source, format!("{original}\n")).unwrap();
    let service = ccr_codex::CodexSessionService::new(root.path().join("home/.codex"));
    assert!(
        service
            .export_session_markdown(&source, None)
            .unwrap()
            .content
            == reviewed.content
    );
    release.send(()).unwrap();
    // 不泵 GPUI 观察队列：还原原件后，下一帧就必须只读，不能靠收到冲突通知才撤权。
    wait_for_workers(&owner);
    fs::write(&source, original).unwrap();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find(RUNNING.id).label(), Some(RUNNING.message));
        assert!(window.find("session-markdown-preview").visible());
        assert!(window.find("session-markdown-readonly").visible());
    })
    .unwrap();
    expect_feedback(cx, handle, CONFLICT).await;
    assert!(!target.exists());
    expect_read_only(cx, handle, &view).await;
    let fresh = InsightsView::export_for_copy(cx, handle, &view).await;
    assert!(fresh == reviewed.content);
    click(cx, handle, "session-copy-markdown");
    InsightsView::expect_session_clipboard(cx, handle, &view, &fresh).await;
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}
