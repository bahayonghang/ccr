use super::*;
use crate::runtime::insights::session_operations::tests::fixture;
use gpui_kit::{AnyWindowHandle, ClipboardItem};
use std::{fs, path::Path, sync::mpsc};
use tokio::sync::oneshot;

mod admission;
mod save;
mod writers;

const TIMEOUT: Duration = Duration::from_secs(10);
struct FeedbackLine {
    id: &'static str,
    message: &'static str,
}

const SAVED: FeedbackLine = FeedbackLine {
    id: "session-feedback-outcome",
    message: "Markdown saved to the selected new file.",
};
const CONFLICT: FeedbackLine = FeedbackLine {
    id: "session-feedback-error",
    message: "The session or trash changed, or the destination already exists. Read again or choose a new file.",
};
const RUNNING: FeedbackLine = FeedbackLine {
    id: "session-feedback-running",
    message: "Session operation is running.",
};

async fn expect_feedback(cx: &mut TestAppContext, handle: AnyWindowHandle, expected: FeedbackLine) {
    cx.wait_for(handle, TIMEOUT, |window, _| {
        window.try_find("session-feedback").is_some_and(|status| {
            if expected.id != RUNNING.id && window.try_find(RUNNING.id).is_some() {
                return false;
            }
            assert!(status.visible());
            assert_eq!(status.role(), Some(gpui_kit::Role::Status));
            let line = window.find(expected.id);
            assert!(line.visible());
            assert_eq!(line.role(), Some(gpui_kit::Role::Label));
            assert_eq!(line.label(), Some(expected.message));
            true
        })
    })
    .await;
}

fn choose_save_path(cx: &mut TestAppContext, handle: AnyWindowHandle, target: &Path) {
    click(cx, handle, "session-save-markdown");
    assert!(cx.did_prompt_for_new_path());
    cx.simulate_new_path_selection(|_| Some(target.to_owned()));
}

fn reviewed_preview(cx: &TestAppContext, view: &Entity<InsightsView>) -> Arc<Preview> {
    view.read_with(cx, |v, _| v.session_ops.preview.as_ref().unwrap().1.clone())
}

// 先确认真实校验结果，再让选路和写入通知继续运行；只暂停这一次复制交付。
async fn hold_copy_callback(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<InsightsView>,
    expected: Completion<(), Failure>,
) -> oneshot::Sender<()> {
    let (terminal, mut ready) = oneshot::channel();
    let (release, wait) = oneshot::channel();
    view.update(cx, |v, _| {
        v.session_ops.before_copy_delivery = Some(CopyDeliveryBarrier {
            terminal,
            release: wait,
        });
    });
    click(cx, handle, "session-copy-markdown");
    cx.wait_for(handle, TIMEOUT, |_, _| match ready.try_recv() {
        Ok(result) => {
            assert_eq!(result.as_ref(), &expected);
            true
        }
        Err(oneshot::error::TryRecvError::Empty) => false,
        Err(oneshot::error::TryRecvError::Closed) => {
            panic!("copy callback dropped before terminal")
        }
    })
    .await;
    release
}

async fn pause_save(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<InsightsView>,
    target: &Path,
) -> mpsc::Sender<()> {
    let (ready, release) = view.read_with(cx, |v, _| v.requests.pause_delivery());
    choose_save_path(cx, handle, target);
    // 仅等待选路时复制仍可用；须等实际写入受理后再阻塞测试线程。
    cx.wait_for(handle, TIMEOUT, |window, _| {
        window.find("session-copy-markdown").disabled() == Some(true)
    })
    .await;
    ready.recv_timeout(TIMEOUT).unwrap();
    release
}

async fn save_before_notification(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<InsightsView>,
    owner: &ccr_app::runtime::RuntimeOwner,
    target: &Path,
) {
    let release = pause_save(cx, handle, view, target).await;
    release.send(()).unwrap();
    wait_for_workers(owner);
    // 工作线程已完成，但不泵观察队列；下一帧仍显示写入中，撤权却必须已经生效。
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find(RUNNING.id).label(), Some(RUNNING.message));
    })
    .unwrap();
}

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
        self.session_ops.copy_task.take().unwrap()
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
        reviewed_preview(cx, view).content.clone()
    }

    pub(crate) async fn expect_session_clipboard(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<Self>,
        expected: &str,
    ) {
        cx.wait_for(handle, TIMEOUT, |_, cx| {
            view.read(cx).session_ops.copy_task.is_none()
        })
        .await;
        cx.update(|cx| assert!(cx.read_from_clipboard().unwrap().text().unwrap() == expected));
    }
}

type PreviewWindow = (AnyWindowHandle, Entity<InsightsView>);

async fn select_and_export(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<InsightsView>,
    id: &str,
) -> String {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(SharedString::from(format!("insights-row:{id}")), cx);
    })
    .unwrap();
    cx.wait_for(handle, TIMEOUT, |window, _| {
        window.try_find("session-export").is_some()
    })
    .await;
    InsightsView::export_for_copy(cx, handle, view).await
}

async fn open_preview(cx: &mut TestAppContext, services: Services, id: String) -> PreviewWindow {
    cx.executor().allow_parking();
    let (handle, view) = open_sessions(cx, services);
    cx.wait_for(handle, TIMEOUT, |_, cx| {
        let view = view.read(cx);
        !view.loading && view.list_revision > 0
    })
    .await;
    select_and_export(cx, handle, &view, &id).await;
    (handle, view)
}

async fn open_matching_previews(
    cx: &mut TestAppContext,
    services: Services,
    id: String,
) -> (PreviewWindow, PreviewWindow, String) {
    let (a, first) = open_preview(cx, services.clone(), id.clone()).await;
    let (b, second) = open_sessions(cx, services);
    // 第二个视图可能先显示版本 1 的缓存。等两个列表都补读版本 2，再重新导出并在第二个视图选中同一原件。
    cx.wait_for(b, TIMEOUT, |_, cx| {
        [&first, &second].into_iter().all(|view| {
            let v = view.read(cx);
            !v.loading && v.list_revision == 2
        })
    })
    .await;
    let content = InsightsView::export_for_copy(cx, a, &first).await;
    assert!(select_and_export(cx, b, &second, &id).await == content);
    ((a, first), (b, second), content)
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
            let fresh = reviewed_preview(cx, &view);
            click(cx, handle, "session-copy-markdown");
            InsightsView::expect_session_clipboard(cx, handle, &view, &fresh.content).await;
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
    let markdown = reviewed_preview(cx, &view);
    let original = fs::read_to_string(&source).unwrap();
    fs::write(&source, format!("{original}\n")).unwrap();
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
    click(cx, handle, "session-copy-markdown");
    let late_failure = view.update(cx, |v, _| v.pending_copy_callback(&owner));

    // 旧校验已失败但还没回调。还原原件后，在同一份预览上受理新校验。
    fs::write(&source, original).unwrap();
    click(cx, handle, "session-copy-markdown");
    late_failure.await;
    InsightsView::expect_session_clipboard(cx, handle, &view, &markdown.content).await;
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
    let expected = if change_before_copy {
        Completion::Failed(Failure::Conflict)
    } else {
        Completion::Success(())
    };
    let late = hold_copy_callback(cx, handle, &view, expected).await;
    if !change_before_copy {
        change();
    }
    let target = root.path().join("denied.md");
    save_before_notification(cx, handle, &view, &owner, &target).await;
    assert!(!target.exists());
    late.send(()).unwrap();
    InsightsView::expect_session_clipboard(cx, handle, &view, "sentinel").await;
    expect_feedback(cx, handle, CONFLICT).await;
    // 先检查只读提示，再次点击复制不能成为本次撤权的原因。
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("session-markdown-preview").visible());
        assert!(window.find("session-markdown-readonly").visible());
        assert!(window.try_find("session-markdown-refused").is_none());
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
    expect_feedback(cx, handle, SAVED).await;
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
    let target = root.path().join("accepted.md");
    let release = pause_save(cx, handle, &view, &target).await;
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
    click(cx, handle, "session-copy-markdown");
    InsightsView::expect_session_clipboard(cx, handle, &view, "sentinel").await;
    expect_feedback(cx, handle, RUNNING).await;
    release.send(()).unwrap();
    expect_feedback(cx, handle, SAVED).await;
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
    expect_feedback(cx, handle, CONFLICT).await;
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
