use super::*;
use crate::runtime::insights::session_operations::tests::fixture;
use gpui_kit::{AnyWindowHandle, ClipboardItem};
use std::fs;

mod save;
mod writers;

const TIMEOUT: Duration = Duration::from_secs(10);

fn click(cx: &mut TestAppContext, handle: AnyWindowHandle, id: &'static str) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .unwrap();
}

impl InsightsView {
    pub(crate) fn set_fixture_executor(&mut self, executor: ccr_app::runtime::RuntimeHandle) {
        self.requests = self.requests.fixture_on_executor(executor);
    }

    pub(crate) fn fixture_copy_requests(&self) -> crate::runtime::insights::InsightsRequests {
        self.requests.clone()
    }

    // 只接管已完成校验的回调寿命，不替换预览、请求身份或后台结果。
    pub(crate) fn pending_copy_callback(
        &mut self,
        owner: &ccr_app::runtime::RuntimeOwner,
    ) -> Task<()> {
        wait_for_workers(owner);
        let CopyState::Checking { _task, .. } = &mut self.session_ops.copy else {
            panic!("expected pending copy callback")
        };
        std::mem::replace(_task, Task::ready(()))
    }

    pub(crate) async fn export_for_copy(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<Self>,
    ) -> String {
        click(cx, handle, "session-export");
        cx.wait_for(handle, TIMEOUT, |window, _| {
            window.try_find("session-markdown-preview").is_some()
        })
        .await;
        view.read_with(cx, |v, _| {
            v.session_ops.preview.as_ref().unwrap().1.content.clone()
        })
    }

    pub(crate) async fn expect_session_clipboard(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<Self>,
        expected: &str,
    ) {
        cx.wait_for(handle, TIMEOUT, |_, cx| {
            !matches!(view.read(cx).session_ops.copy, CopyState::Checking { .. })
        })
        .await;
        cx.update(|cx| assert!(cx.read_from_clipboard().unwrap().text().unwrap() == expected));
    }
}

async fn open_preview(
    cx: &mut TestAppContext,
    services: Services,
    id: String,
) -> (AnyWindowHandle, Entity<InsightsView>) {
    cx.executor().allow_parking();
    let (handle, view) = open_sessions(cx, services);
    cx.wait_for(handle, TIMEOUT, |_, cx| {
        let view = view.read(cx);
        !view.loading && view.list_revision > 0
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(SharedString::from(format!("insights-row:{id}")), cx);
    })
    .unwrap();
    cx.wait_for(handle, TIMEOUT, |window, _| {
        window.try_find("session-export").is_some()
    })
    .await;
    InsightsView::export_for_copy(cx, handle, &view).await;
    (handle, view)
}

async fn expect_read_only(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<InsightsView>,
) {
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
    click(cx, handle, "session-copy-markdown");
    InsightsView::expect_session_clipboard(cx, handle, view, "sentinel").await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("session-markdown-preview").visible());
        let status = window.find("session-markdown-readonly");
        assert!(status.visible());
        assert_eq!(status.role(), Some(gpui_kit::Role::Status));
        assert!(status.label().unwrap().contains("Read-only preview"));
        window.click("session-save-markdown", cx);
    })
    .unwrap();
    assert!(!cx.did_prompt_for_new_path());
}

// 不泵 GPUI 队列，等真实后台读取完成，把交错固定在校验成功和交付之间。
fn wait_for_workers(owner: &ccr_app::runtime::RuntimeOwner) {
    let deadline = std::time::Instant::now() + TIMEOUT;
    let executor = owner.handle();
    while executor.active_tasks() != 0 {
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
}

#[gpui_kit::test]
async fn late_copy_is_rejected_after_another_click_new_preview_or_scope(cx: &mut TestAppContext) {
    let (_root, owner, services, source, id) = fixture();
    let (handle, view) = open_preview(cx, services, id).await;
    let bytes = fs::read_to_string(&source).unwrap();
    for change in ["click", "preview", "failed-preview", "scope"] {
        if change == "failed-preview" {
            fs::write(&source, format!("{bytes}\n")).unwrap();
        }
        cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
        click(cx, handle, "session-copy-markdown");
        let late = view.update(cx, |v, _| v.pending_copy_callback(&owner));
        match change {
            "click" => {
                fs::write(&source, format!("{bytes}{{\n")).unwrap();
                click(cx, handle, "session-copy-markdown");
            }
            "preview" | "failed-preview" => {
                fs::write(&source, &bytes).unwrap();
                click(cx, handle, "session-export");
            }
            _ => cx
                .update_window(handle, |_, window, cx| {
                    view.update(cx, |v, cx| {
                        v.open_platform(InsightsPage::Sessions, Platform::Codex, window, cx)
                    });
                })
                .unwrap(),
        }
        late.await;
        InsightsView::expect_session_clipboard(cx, handle, &view, "sentinel").await;
        if change == "click" {
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                assert!(window.find("session-markdown-readonly").visible());
            })
            .unwrap();
            fs::write(&source, &bytes).unwrap();
            InsightsView::export_for_copy(cx, handle, &view).await;
        } else if matches!(change, "preview" | "failed-preview") {
            cx.wait_for(handle, TIMEOUT, |window, _| {
                window.try_find("session-markdown-preview").is_some()
            })
            .await;
            let fresh = view.read_with(cx, |v, _| {
                v.session_ops.preview.as_ref().unwrap().1.content.clone()
            });
            click(cx, handle, "session-copy-markdown");
            InsightsView::expect_session_clipboard(cx, handle, &view, &fresh).await;
        }
    }
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn a_new_copy_supersedes_a_failed_check_on_the_same_preview(cx: &mut TestAppContext) {
    let (_root, owner, services, source, id) = fixture();
    let (handle, view) = open_preview(cx, services, id).await;
    let markdown = view.read_with(cx, |v, _| {
        v.session_ops.preview.as_ref().unwrap().1.content.clone()
    });
    let original = fs::read_to_string(&source).unwrap();
    fs::write(&source, format!("{original}\n")).unwrap();
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
    click(cx, handle, "session-copy-markdown");
    let late_failure = view.update(cx, |v, _| v.pending_copy_callback(&owner));

    // 旧校验已失败但还没回调。还原原件后，在同一份预览上受理新校验。
    fs::write(&source, original).unwrap();
    click(cx, handle, "session-copy-markdown");
    late_failure.await;
    InsightsView::expect_session_clipboard(cx, handle, &view, &markdown).await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("session-markdown-readonly").is_none());
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn late_copy_cannot_outlive_a_save_conflict_on_the_same_preview(cx: &mut TestAppContext) {
    copy_across_save_conflict(cx, false).await;
}

#[gpui_kit::test]
async fn failed_copy_stays_read_only_after_save_conflict_without_another_click(
    cx: &mut TestAppContext,
) {
    copy_across_save_conflict(cx, true).await;
}

async fn copy_across_save_conflict(cx: &mut TestAppContext, change_before_copy: bool) {
    let (root, owner, services, source, id) = fixture();
    let (handle, view) = open_preview(cx, services, id).await;
    let bytes = fs::read_to_string(&source).unwrap();
    let change = || fs::write(&source, format!("{bytes}\n")).unwrap();
    if change_before_copy {
        change();
    }
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
    click(cx, handle, "session-copy-markdown");
    wait_for_workers(&owner);
    assert!(view.read_with(cx, |v, _| matches!(
        v.session_ops.copy,
        CopyState::Checking { .. }
    )));
    if !change_before_copy {
        change();
    }
    let target = root.path().join("denied.md");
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
    InsightsView::expect_session_clipboard(cx, handle, &view, "sentinel").await;
    assert!(view.read_with(cx, |v, _| !matches!(v.session_ops.copy, CopyState::Copied)));
    // 先检查只读提示，再次点击复制不能成为本次撤权的原因。
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("session-markdown-preview").visible());
        assert!(window.try_find("session-markdown-readonly").is_some());
        window.click("session-save-markdown", cx);
    })
    .unwrap();
    assert!(!cx.did_prompt_for_new_path());
    fs::write(&source, bytes).unwrap();
    expect_read_only(cx, handle, &view).await;
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn second_copy_during_a_busy_writer_keeps_the_failed_validation(cx: &mut TestAppContext) {
    copy_during_writer(cx, true).await;
}

#[gpui_kit::test]
async fn second_copy_during_a_busy_writer_retires_the_first_click(cx: &mut TestAppContext) {
    copy_during_writer(cx, false).await;
}

async fn copy_during_writer(cx: &mut TestAppContext, fail_first: bool) {
    let (root, owner, services, source, id) = fixture();
    let (handle, view) = open_preview(cx, services, id).await;
    let bytes = fs::read_to_string(&source).unwrap();
    if fail_first {
        fs::write(&source, format!("{bytes}\n")).unwrap();
    }
    let target = root.path().join("accepted.md");
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into()));
        window.click("session-copy-markdown", cx);
        wait_for_workers(&owner);
        if fail_first {
            fs::write(&source, &bytes).unwrap();
        }
        let v = view.read(cx);
        let (origin, preview) = v.session_ops.preview.as_ref().unwrap();
        let (ready, release) = v.requests.pause_delivery();
        v.requests
            .start_session_save(
                origin.key.clone(),
                origin.archive_id.clone(),
                preview.clone(),
                target.clone(),
            )
            .unwrap();
        ready.recv_timeout(TIMEOUT).unwrap();
        // 写任务刚受理，界面尚未重绘，第二次点击确实到达守卫。
        assert!(v.requests.session_operation_snapshot().busy && !v.session_ops.state.busy);
        window.click("session-copy-markdown", cx);
        release.send(()).unwrap();
        wait_for_workers(&owner);
    })
    .unwrap();
    InsightsView::expect_session_clipboard(cx, handle, &view, "sentinel").await;
    cx.wait_for(handle, TIMEOUT, |_, cx| matches!(&view.read(cx).session_ops.state.result, Some(Ok(v)) if v.action == Action::Save)).await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.try_find("session-markdown-readonly").is_some(),
            fail_first
        );
        if fail_first {
            window.click("session-save-markdown", cx);
        }
    })
    .unwrap();
    assert!(!cx.did_prompt_for_new_path());
    let fresh = InsightsView::export_for_copy(cx, handle, &view).await;
    click(cx, handle, "session-copy-markdown");
    InsightsView::expect_session_clipboard(cx, handle, &view, &fresh).await;
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn copy_does_not_compete_with_an_admitted_save(cx: &mut TestAppContext) {
    let (root, owner, services, source, id) = fixture();
    let (handle, view) = open_preview(cx, services, id).await;
    let (ready, release) = view.read_with(cx, |v, _| v.requests.pause_delivery());
    let target = root.path().join("accepted.md");
    click(cx, handle, "session-save-markdown");
    assert!(cx.did_prompt_for_new_path());
    cx.simulate_new_path_selection(|_| Some(target.clone()));
    cx.wait_for(handle, TIMEOUT, |_, cx| {
        view.read(cx).session_ops.state.busy
    })
    .await;
    ready.recv_timeout(TIMEOUT).unwrap();
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
    click(cx, handle, "session-copy-markdown");
    InsightsView::expect_session_clipboard(cx, handle, &view, "sentinel").await;
    assert!(view.read_with(cx, |v, _| v.session_ops.state.busy));
    release.send(()).unwrap();
    cx.wait_for(handle, TIMEOUT, |_, cx| {
        matches!(&view.read(cx).session_ops.state.result, Some(Ok(v)) if v.action == Action::Save)
    })
    .await;
    click(cx, handle, "session-copy-markdown");
    let saved = fs::read_to_string(target).unwrap();
    InsightsView::expect_session_clipboard(cx, handle, &view, &saved).await;

    // 同一草稿再次选路时原件换版。等保存明确报告冲突，再尝试复制。
    click(cx, handle, "session-save-markdown");
    assert!(cx.did_prompt_for_new_path());
    let bytes = fs::read_to_string(&source).unwrap();
    fs::write(&source, format!("{bytes}\n")).unwrap();
    let denied = root.path().join("denied.md");
    cx.simulate_new_path_selection(|_| Some(denied.clone()));
    cx.wait_for(handle, TIMEOUT, |_, cx| {
        matches!(
            view.read(cx).session_ops.state.result,
            Some(Err(Failure::Conflict))
        )
    })
    .await;
    assert!(!denied.exists());
    expect_read_only(cx, handle, &view).await;
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn copy_requires_the_original_version_even_when_markdown_is_unchanged(
    cx: &mut TestAppContext,
) {
    let (root, owner, services, source, id) = fixture();
    let (handle, view) = open_preview(cx, services, id).await;
    let service = ccr_codex::CodexSessionService::new(root.path().join("home/.codex"));
    let original = service.export_session_markdown(&source, None).unwrap();
    click(cx, handle, "session-copy-markdown");
    InsightsView::expect_session_clipboard(cx, handle, &view, &original.content).await;
    let bytes = fs::read_to_string(&source).unwrap();
    fs::write(&source, format!("{bytes}\n")).unwrap();
    assert!(
        service
            .export_session_markdown(&source, None)
            .unwrap()
            .content
            == original.content
    );
    expect_read_only(cx, handle, &view).await;
    assert_eq!(
        view.read_with(cx, |v, _| v.requests.index_snapshot().attempt),
        1
    );
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}
