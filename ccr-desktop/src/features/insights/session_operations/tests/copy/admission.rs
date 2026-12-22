use super::*;
use crate::locales::Language;
use ccr_app::runtime::{BLOCKING_CONCURRENCY, MAX_OPERATIONS, RuntimeOwner};
use std::sync::mpsc;

mod save;

// 先等所有阻塞工作线程进入屏障，再用排队任务占满剩余受理名额。
fn hold_workers(owner: &RuntimeOwner, key: &RequestKey) -> Vec<mpsc::Sender<()>> {
    let (entered, ready) = mpsc::channel();
    let mut held = Vec::new();
    for _ in 0..BLOCKING_CONCURRENCY {
        let (release, wait) = mpsc::channel();
        held.push(release);
        let entered = entered.clone();
        owner
            .handle()
            .job(key.clone(), move |_, _| {
                // 只有测试端释放发送器（含断言失败时的栈展开）才能让出工作线程。
                if entered.send(()).is_ok() {
                    let _ = wait.recv();
                }
                Completion::<(), ()>::Success(())
            })
            .unwrap();
    }
    for _ in 0..BLOCKING_CONCURRENCY {
        ready.recv_timeout(TIMEOUT).unwrap();
    }
    held
}

fn refuse(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<InsightsView>,
    owner: &RuntimeOwner,
    reason: AdmissionError,
) {
    let reader = RuntimeOwner::new().unwrap();
    let executor = reader.handle();
    let active = match reason {
        AdmissionError::Full => {
            let key = view.read_with(cx, |v, _| v.session_key());
            let held = hold_workers(&reader, &key);
            for _ in BLOCKING_CONCURRENCY..MAX_OPERATIONS {
                executor
                    .job(key.clone(), |_, _| Completion::<(), ()>::Success(()))
                    .unwrap();
            }
            // 元组按字段顺序析构：即使点击时断言失败，也先放行工作线程再关闭运行时。
            Some((held, reader))
        }
        AdmissionError::Stopped => {
            reader.shutdown();
            None
        }
    };
    view.update(cx, |v, _| v.set_fixture_executor(executor));
    click(cx, handle, "session-copy-markdown");
    view.update(cx, |v, _| v.set_fixture_executor(owner.handle()));
    if let Some((held, reader)) = active {
        drop(held);
        reader.shutdown();
    }
}

fn expect_refusal(cx: &mut TestAppContext, handle: AnyWindowHandle, reason: AdmissionError) {
    let (en, zh) = match reason {
        AdmissionError::Full => ("Read queue busy. Retry.", "读取队列繁忙，请重试"),
        AdmissionError::Stopped => ("Application is shutting down", "应用正在退出"),
    };
    cx.update_window(handle, |_, window, cx| {
        for (language, expected) in [(Language::Chinese, zh), (Language::English, en)] {
            cx.set_global(language);
            window.render_frame(cx);
            assert!(window.try_find("session-markdown-readonly").is_none());
            let status = window.find("session-markdown-refused");
            assert!(status.visible());
            assert_eq!(status.role(), Some(gpui_kit::Role::Status));
            assert_eq!(status.label(), Some(expected));
            assert!(
                status.bounds().top() >= window.find("session-markdown-preview").bounds().bottom()
            );
            for id in ["session-copy-markdown", "session-save-markdown"] {
                assert_ne!(window.find(id).disabled(), Some(true));
            }
        }
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "sentinel"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
async fn full_queue_keeps_preview_available_for_manual_retry(cx: &mut TestAppContext) {
    manual_retry(cx, AdmissionError::Full).await;
}

#[gpui_kit::test]
async fn stopped_reader_reports_shutdown_without_revoking_preview(cx: &mut TestAppContext) {
    manual_retry(cx, AdmissionError::Stopped).await;
}

async fn manual_retry(cx: &mut TestAppContext, reason: AdmissionError) {
    let (_root, owner, services, _, id) = fixture();
    let (handle, view) = open_preview(cx, services, id).await;
    let reviewed = reviewed_preview(cx, &view);
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
    refuse(cx, handle, &view, &owner, reason);
    InsightsView::expect_session_clipboard(cx, handle, &view, "sentinel").await;
    expect_refusal(cx, handle, reason);
    click(cx, handle, "session-copy-markdown");
    InsightsView::expect_session_clipboard(cx, handle, &view, &reviewed.content).await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("session-markdown-refused").is_none());
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn refusal_blocks_late_success_but_keeps_late_failure(cx: &mut TestAppContext) {
    let (_root, owner, services, source, id) = fixture();
    let (handle, view) = open_preview(cx, services, id).await;
    let original = fs::read_to_string(&source).unwrap();
    for reason in [AdmissionError::Full, AdmissionError::Stopped] {
        cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
        click(cx, handle, "session-copy-markdown");
        // 等真实校验结束，但不泵 GPUI 队列，也不取走回调，验证拒绝没有取消旧任务。
        wait_for_workers(&owner);
        refuse(cx, handle, &view, &owner, reason);
        InsightsView::expect_session_clipboard(cx, handle, &view, "sentinel").await;
        expect_refusal(cx, handle, reason);

        fs::write(&source, format!("{original}\n")).unwrap();
        click(cx, handle, "session-copy-markdown");
        wait_for_workers(&owner);
        fs::write(&source, &original).unwrap();
        refuse(cx, handle, &view, &owner, reason);
        expect_refusal(cx, handle, reason);
        InsightsView::expect_session_clipboard(cx, handle, &view, "sentinel").await;
        expect_revoked(cx, handle);
        InsightsView::export_for_copy(cx, handle, &view).await;
    }
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}

fn expect_revoked(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("session-markdown-refused").is_none());
        let status = window.find("session-markdown-readonly");
        assert!(status.visible());
        assert_eq!(status.role(), Some(gpui_kit::Role::Status));
        assert!(status.label().unwrap().contains("Read-only preview"));
        assert_eq!(window.find("session-copy-markdown").disabled(), Some(true));
        window.click("session-save-markdown", cx);
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "sentinel"
        );
    })
    .unwrap();
    assert!(!cx.did_prompt_for_new_path());
}

#[gpui_kit::test]
async fn cancelled_after_admission_is_not_a_retryable_refusal(cx: &mut TestAppContext) {
    let (_root, owner, services, _, id) = fixture();
    let (handle, view) = open_preview(cx, services, id).await;
    let reader = RuntimeOwner::new().unwrap();
    let key = view.read_with(cx, |v, _| v.session_key());
    let held = hold_workers(
        &reader,
        &RequestKey {
            environment: ccr_app::runtime::EnvironmentId::Local("barrier".into()),
            ..key.clone()
        },
    );
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
    view.update(cx, |v, _| v.set_fixture_executor(reader.handle()));
    click(cx, handle, "session-copy-markdown");
    view.update(cx, |v, _| v.set_fixture_executor(owner.handle()));
    reader
        .handle()
        .begin_environment_drain(key.environment)
        .recv()
        .await
        .unwrap();
    drop(held);
    reader.shutdown();
    InsightsView::expect_session_clipboard(cx, handle, &view, "sentinel").await;
    expect_revoked(cx, handle);
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn retry_checks_the_source_again_even_if_markdown_did_not_change(cx: &mut TestAppContext) {
    let (_root, owner, services, source, id) = fixture();
    let (handle, view) = open_preview(cx, services, id).await;
    let original = fs::read_to_string(&source).unwrap();
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
    refuse(cx, handle, &view, &owner, AdmissionError::Full);
    expect_refusal(cx, handle, AdmissionError::Full);
    fs::write(&source, format!("{original}\n")).unwrap();
    let held = hold_workers(&owner, &view.read_with(cx, |v, _| v.session_key()));
    click(cx, handle, "session-copy-markdown");
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("session-markdown-refused").is_none());
        assert!(window.try_find("session-markdown-readonly").is_none());
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "sentinel"
        );
    })
    .unwrap();
    drop(held);
    InsightsView::expect_session_clipboard(cx, handle, &view, "sentinel").await;
    expect_revoked(cx, handle);
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}
