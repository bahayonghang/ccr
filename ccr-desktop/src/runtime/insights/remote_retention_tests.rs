use super::*;
use crate::features::insights::{InsightsPage, InsightsView};
use crate::runtime::insights::{InsightsError, RefreshStatus, session_operations::Failure};
use ccr_app::runtime::Platform;
use ccr_app::sessions::refresh::RefreshIssue;
use ccr_store::sessions::AgentSessionAgentId;
use gpui_kit::{
    AnyWindowHandle, AppContext, Entity, TestAppContext, WindowOptions, point, px,
    test::{TestAppContextExt, TestWindowExt},
};
use std::time::Duration;

#[path = "remote_delivery_tests.rs"]
mod delivery;

#[tokio::test]
async fn remote_successful_empty_database_replaces_populated_snapshot() {
    let f = Fixture::new().await;
    let requests = InsightsRequests::new(&f.services);
    for (i, populated) in [true, false].into_iter().enumerate() {
        let db = f.root.path().join(format!("source-{i}.db"));
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch("CREATE TABLE session(id TEXT PRIMARY KEY, title TEXT, directory TEXT, time_created INTEGER, time_updated INTEGER);
            CREATE TABLE message(id TEXT PRIMARY KEY, session_id TEXT, data TEXT, time_created INTEGER);
            CREATE TABLE part(id TEXT PRIMARY KEY, session_id TEXT, message_id TEXT, data TEXT, time_created INTEGER);").unwrap();
        if populated {
            conn.execute_batch("INSERT INTO session VALUES('s','task','',1000,2000);")
                .unwrap();
        }
        drop(conn);
        f.transport.set_bytes(
            "activity.fixture.invalid",
            "/srv/activity/.local/share/opencode/opencode.db",
            &std::fs::read(db).unwrap(),
        );
        let refresh = requests
            .refresh_archive(f.key(10 + i as u64))
            .unwrap()
            .unwrap();
        assert!(
            matches!(done(refresh).await.as_ref(), Completion::Success(r) if r.total.errors == 0 && r.total.upserted == u64::from(populated))
        );
        let query = requests
            .load_for_view(
                f.key(20 + i as u64),
                InsightsQuery::Sessions(Default::default()),
            )
            .unwrap();
        assert!(
            matches!(done(query).await.as_ref(), Completion::Success(s) if matches!(s.as_ref(), InsightsSnapshot::Sessions {page, indexed:true, ..} if page.items.len() == usize::from(populated)))
        );
    }
    f.finish().await;
}

const ROLLOUT: &str = ".codex/sessions/rollout.jsonl";
const TASK: &str = r#"{"type":"session_meta","payload":{"id":"fixture"}}
{"type":"response_item","timestamp":"2025-01-01T00:00:00Z","payload":{"type":"message","role":"user","content":"task"}}"#;

async fn open_remote_detail(
    cx: &mut TestAppContext,
    f: &Fixture,
) -> (AnyWindowHandle, Entity<InsightsView>, String) {
    cx.executor().allow_parking();
    f.set(ROLLOUT, TASK);
    let (handle, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        crate::theme::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| InsightsView::new(f.services.clone(), window, cx))
        })
        .unwrap()
    });
    let before = f.transport.io_started();
    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |this, cx| {
            this.open_platform(InsightsPage::Sessions, Platform::Codex, window, cx)
        });
        window.render_frame(cx);
        assert_eq!(f.transport.io_started(), before);
        window.click("insights-index-refresh", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("session-cards").is_some()
    })
    .await;
    let receipt = cx
        .update_window(handle, |_, window, cx| {
            let receipt = window
                .find("session-index-info")
                .label()
                .unwrap()
                .to_owned();
            assert!(receipt.contains("UTC"));
            window.click_at("session-cards", point(px(25.), px(25.)), cx);
            receipt
        })
        .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("session-export").is_some()
    })
    .await;
    (handle, view, receipt)
}

#[gpui_kit::test]
async fn remote_parse_failure_keeps_cards_and_disables_open_actions(cx: &mut TestAppContext) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let f = runtime.block_on(Fixture::new());
    let (handle, view, receipt) = open_remote_detail(cx, &f).await;
    let io = (f.transport.io_started(), f.transport.batches().len());
    let markdown = InsightsView::export_for_copy(cx, handle, &view).await;
    assert!(markdown.contains("task"));
    cx.update_window(handle, |_, window, cx| {
        window.click("session-copy-markdown", cx)
    })
    .unwrap();
    InsightsView::expect_session_clipboard(cx, handle, &view, &markdown).await;
    assert_eq!(io, (f.transport.io_started(), f.transport.batches().len()));
    cx.update_window(handle, |_, window, cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("sentinel".into()));
        window.click("session-save-markdown", cx);
    })
    .unwrap();
    assert!(cx.did_prompt_for_new_path());
    cx.simulate_new_path_selection(|_| None);
    cx.run_until_parked();
    f.set(ROLLOUT, "{broken");
    cx.update_window(handle, |_, window, cx| {
        window.click("insights-index-refresh", cx)
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("session-stale-source").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("session-status").label(), Some("Index failed"));
        let info = window.find("session-index-info");
        assert!(
            info.label()
                .is_some_and(|s| s.starts_with(&receipt) && s.contains("Codex: parse"))
        );
        assert!(window.try_find("session-export").is_none());
        assert!(window.find("session-transcript").visible());
        assert!(window.find("session-markdown-preview").visible());
        assert!(view.read(cx).has_environment_draft(cx));
        window.click("session-copy-markdown", cx);
        window.click("session-save-markdown", cx);
        for id in ["session-copy-markdown", "session-save-markdown"] {
            assert_eq!(window.find(id).focused(), None);
        }
    })
    .unwrap();
    InsightsView::expect_session_clipboard(cx, handle, &view, "sentinel").await;
    assert!(!cx.did_prompt_for_new_path());

    // 身份与活动时间未变，补读可恢复新导出入口，不能给失败前的预览续权。
    f.set(ROLLOUT, &TASK.replace("task", "next"));
    cx.update_window(handle, |_, window, cx| {
        window.click("insights-index-refresh", cx)
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("session-export").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        assert!(window.find("session-markdown-preview").visible());
        window.click("session-copy-markdown", cx);
        window.click("session-save-markdown", cx);
    })
    .unwrap();
    InsightsView::expect_session_clipboard(cx, handle, &view, "sentinel").await;
    assert!(!cx.did_prompt_for_new_path());
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    runtime.block_on(f.finish());
}

// 用其他环境的任务占住阻塞池，稳定观察 SSH 的排队态。释放发送端即可继续。
fn hold_workers(f: &Fixture) -> Vec<std::sync::mpsc::Sender<()>> {
    use ccr_app::runtime::{BLOCKING_CONCURRENCY, EnvironmentId};
    let (entered, ready) = std::sync::mpsc::channel();
    let mut held = Vec::new();
    for n in 0..BLOCKING_CONCURRENCY {
        let mut key = f.key(100 + n as u64);
        key.environment = EnvironmentId::Local("fixture".into());
        let (release, wait) = std::sync::mpsc::channel();
        held.push(release);
        let entered = entered.clone();
        f.owner
            .handle()
            .job(key, move |_, _| {
                entered.send(()).unwrap();
                let _ = wait.recv_timeout(Duration::from_secs(30));
                Completion::<(), ()>::Success(())
            })
            .unwrap();
    }
    for _ in 0..BLOCKING_CONCURRENCY {
        ready.recv_timeout(Duration::from_secs(10)).unwrap();
    }
    held
}

#[tokio::test]
async fn remote_retry_requires_a_new_publication_before_export() {
    let f = Fixture::new().await;
    let requests = InsightsRequests::new(&f.services);
    f.set(
        ROLLOUT,
        r#"{"type":"session_meta","payload":{"id":"test"}}
{"role":"user","timestamp":1735689600,"content":"task"}"#,
    );
    let refresh = |n| requests.refresh_archive(f.key(n)).unwrap().unwrap();
    assert!(matches!(
        done(refresh(1)).await.as_ref(),
        Completion::Success(_)
    ));
    let published = requests.index_snapshot();
    let list = requests
        .load_for_view(f.key(2), InsightsQuery::Sessions(Default::default()))
        .unwrap();
    let result = done(list).await;
    let Completion::Success(snapshot) = result.as_ref() else {
        panic!("initial read")
    };
    let InsightsSnapshot::Sessions { page, .. } = snapshot.as_ref() else {
        panic!("list")
    };
    let id = &page.items[0].archive_id;
    let export = |n| done(requests.export_session(f.key(n), id.clone()).unwrap());
    assert!(published.committed > 0 && published.codex_verified(id));
    assert!(matches!(export(3).await.as_ref(), Completion::Success(_)));
    f.transport.fail_with("get-session", "ssh_file_too_large");
    assert!(matches!(
        done(refresh(4)).await.as_ref(),
        Completion::Failed(InsightsError::Remote)
    ));
    assert!(matches!(
        export(5).await.as_ref(),
        Completion::Failed(Failure::Unsupported)
    ));
    let held = hold_workers(&f);
    let check_pending = || {
        let state = requests.index_snapshot();
        assert_eq!(state.committed, published.committed);
        assert_eq!(state.last_success, published.last_success);
        assert!(!state.codex_verified(id));
        state.status
    };
    let cancelled = refresh(6);
    assert!(matches!(check_pending(), RefreshStatus::Running(_)));
    cancelled.request_cancel();
    assert!(matches!(
        done(cancelled).await.as_ref(),
        Completion::Cancelled
    ));
    assert!(matches!(check_pending(), RefreshStatus::Interrupted(_)));
    let retry = refresh(7);
    assert!(matches!(check_pending(), RefreshStatus::Running(_)));
    drop(held);
    assert!(matches!(done(retry).await.as_ref(), Completion::Success(_)));
    assert!(requests.index_snapshot().committed > published.committed);
    assert!(matches!(export(8).await.as_ref(), Completion::Success(_)));
    f.finish().await;
}

#[gpui_kit::test]
async fn remote_retry_after_capture_error_keeps_preview_read_only(cx: &mut TestAppContext) {
    check_remote_retry(cx, false).await;
}

#[gpui_kit::test]
async fn remote_retry_after_interruption_keeps_preview_read_only(cx: &mut TestAppContext) {
    check_remote_retry(cx, true).await;
}

async fn check_remote_retry(cx: &mut TestAppContext, interrupt: bool) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let f = runtime.block_on(Fixture::new());
    let (handle, view, receipt) = open_remote_detail(cx, &f).await;
    let markdown = InsightsView::export_for_copy(cx, handle, &view).await;
    assert!(markdown.contains("task"));
    let held = hold_workers(&f);
    // 刷新卡在原阻塞池，复制用独立队列，仍核实同一连接、已发布快照和预览。
    let reader = ccr_app::runtime::RuntimeOwner::new().unwrap();
    let io = (f.transport.io_started(), f.transport.batches().len());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("insights-index-refresh", cx);
        window.render_frame(cx);
        assert_eq!(window.find("session-status").label(), Some("Indexing…"));
        assert!(window.find("session-export").visible());
        view.update(cx, |v, _| v.set_fixture_executor(reader.handle()));
        window.click("session-copy-markdown", cx);
    })
    .unwrap();
    InsightsView::expect_session_clipboard(cx, handle, &view, &markdown).await;
    assert_eq!(io, (f.transport.io_started(), f.transport.batches().len()));
    view.update(cx, |v, _| v.set_fixture_executor(f.owner.handle()));
    reader.shutdown();
    cx.update(|cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("sentinel".into())));
    let failed = if interrupt {
        runtime.block_on(f.owner.handle().drain_environment(&f.key(1).environment));
        "Index interrupted"
    } else {
        // 读取超限使捕获直接失败，但不像网络断开那样撤销整个连接。
        f.transport.fail_with("get-session", "ssh_file_too_large");
        "Index failed"
    };
    drop(held);
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window
            .try_find("session-status")
            .is_some_and(|node| node.label() == Some(failed))
    })
    .await;
    f.set(ROLLOUT, &TASK.replace("task", "next"));
    let check_draft = async |cx: &mut TestAppContext, status: &str, recovered: bool| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("session-status").label(), Some(status));
            assert!(window.find("session-transcript").visible());
            assert!(window.find("session-markdown-preview").visible());
            assert!(view.read(cx).has_environment_draft(cx));
            window.click("session-copy-markdown", cx);
            window.click("session-save-markdown", cx);
            if !recovered {
                let info = window.find("session-index-info");
                assert!(info.label().unwrap().starts_with(&receipt));
                assert!(window.try_find("session-export").is_none());
                assert!(window.find("session-stale-source").visible());
            }
        })
        .unwrap();
        InsightsView::expect_session_clipboard(cx, handle, &view, "sentinel").await;
        assert!(!cx.did_prompt_for_new_path());
    };
    check_draft(cx, failed, false).await;
    let held = hold_workers(&f);
    cx.update_window(handle, |_, window, cx| {
        window.click("insights-index-refresh", cx);
    })
    .unwrap();
    check_draft(cx, "Indexing…", false).await;
    drop(held);
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("session-export").is_some()
    })
    .await;
    check_draft(cx, "Index updated", true).await;
    let fresh = InsightsView::export_for_copy(cx, handle, &view).await;
    assert!(fresh.contains("next"));
    cx.update_window(handle, |_, window, cx| {
        window.click("session-copy-markdown", cx)
    })
    .unwrap();
    InsightsView::expect_session_clipboard(cx, handle, &view, &fresh).await;
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    runtime.block_on(f.finish());
}

#[gpui_kit::test]
async fn remote_preview_rejects_a_late_result_after_reconnect(cx: &mut TestAppContext) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let f = runtime.block_on(Fixture::new());
    let (handle, view, _) = open_remote_detail(cx, &f).await;
    let late = view.update(cx, InsightsView::fixture_session_export);
    runtime.block_on(f.workspace.disconnect());
    runtime
        .block_on(
            f.workspace
                .connect(&f.id, tokio_util::sync::CancellationToken::new()),
        )
        .unwrap();
    let before = f.transport.io_started();
    view.update(cx, late);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("session-stale-source").visible());
        assert!(window.try_find("session-markdown-preview").is_none());
        assert!(!view.read(cx).has_environment_draft(cx));
        window.remove_window();
    })
    .unwrap();
    assert_eq!(f.transport.io_started(), before);
    runtime.block_on(f.finish());
}

#[gpui_kit::test]
async fn second_copy_during_snapshot_publication_retires_the_first_click(cx: &mut TestAppContext) {
    copy_during_publication(cx, false).await;
}

#[gpui_kit::test]
async fn second_copy_during_snapshot_publication_keeps_the_failed_validation(
    cx: &mut TestAppContext,
) {
    copy_during_publication(cx, true).await;
}

async fn copy_during_publication(cx: &mut TestAppContext, fail_first: bool) {
    use gpui_kit::{InputEvent, MouseButton, MouseDownEvent, MouseUpEvent};
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let f = runtime.block_on(Fixture::new());
    let (handle, view, _) = open_remote_detail(cx, &f).await;
    let markdown = InsightsView::export_for_copy(cx, handle, &view).await;
    let io = (f.transport.io_started(), f.transport.batches().len());
    let requests = view.read_with(cx, |v, _| v.fixture_copy_requests());
    let held = fail_first.then(|| hold_workers(&f));
    let late = cx
        .update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("sentinel".into()));
            window.click("session-copy-markdown", cx);
            // 校验任务已经受理；仅在读取发布槽时制造争锁，等真实失败终态发布再松锁。
            let completed = || {
                drop(held);
                view.update(cx, |v, _| v.pending_copy_callback(&f.owner))
            };
            let late = if fail_first {
                requests.during_snapshot_publication(completed)
            } else {
                completed()
            };
            // 第二次按下时可用；只在释放时占住已发布快照，不重绘、不切换连接。
            let position = window.find("session-copy-markdown").bounds().center();
            window.dispatch_event(
                MouseDownEvent {
                    button: MouseButton::Left,
                    position,
                    modifiers: Default::default(),
                    click_count: 1,
                    first_mouse: false,
                }
                .to_platform_input(),
                cx,
            );
            requests.during_snapshot_publication(|| {
                window.dispatch_event(
                    MouseUpEvent {
                        button: MouseButton::Left,
                        position,
                        modifiers: Default::default(),
                        click_count: 1,
                    }
                    .to_platform_input(),
                    cx,
                );
            });
            late
        })
        .unwrap();
    late.await;
    InsightsView::expect_session_clipboard(cx, handle, &view, "sentinel").await;
    if fail_first {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("session-markdown-readonly").is_some());
            window.click("session-save-markdown", cx);
        })
        .unwrap();
        assert!(!cx.did_prompt_for_new_path());
        InsightsView::export_for_copy(cx, handle, &view).await;
    }
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("session-copy-markdown", cx);
    })
    .unwrap();
    InsightsView::expect_session_clipboard(cx, handle, &view, &markdown).await;
    assert_eq!(io, (f.transport.io_started(), f.transport.batches().len()));
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    runtime.block_on(f.finish());
}

#[gpui_kit::test]
async fn remote_preview_rechecks_the_rendered_copy_and_pending_save_on_disconnect(
    cx: &mut TestAppContext,
) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let f = runtime.block_on(Fixture::new());
    let (handle, view, _) = open_remote_detail(cx, &f).await;
    let markdown = InsightsView::export_for_copy(cx, handle, &view).await;
    assert!(markdown.contains("task"));
    cx.update_window(handle, |_, window, cx| {
        window.click("session-save-markdown", cx)
    })
    .unwrap();
    // 保留选路对话框。每次按下与释放都在同一帧，第二次中途失权，不靠重绘禁用按钮。
    for revoke in [false, true] {
        cx.update_window(handle, |_, window, cx| {
            use gpui_kit::{InputEvent, MouseButton, MouseDownEvent, MouseUpEvent};
            window.render_frame(cx);
            let position = window.find("session-copy-markdown").bounds().center();
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("sentinel".into()));
            window.dispatch_event(
                MouseDownEvent {
                    button: MouseButton::Left,
                    position,
                    modifiers: Default::default(),
                    click_count: 1,
                    first_mouse: false,
                }
                .to_platform_input(),
                cx,
            );
            if revoke {
                runtime.block_on(f.workspace.disconnect());
            }
            window.dispatch_event(
                MouseUpEvent {
                    button: MouseButton::Left,
                    position,
                    modifiers: Default::default(),
                    click_count: 1,
                }
                .to_platform_input(),
                cx,
            );
        })
        .unwrap();
        let expected = if revoke { "sentinel" } else { &markdown };
        InsightsView::expect_session_clipboard(cx, handle, &view, expected).await;
    }
    assert!(cx.did_prompt_for_new_path());
    let destination = f.root.path().join("denied.md");
    cx.simulate_new_path_selection(|_| Some(destination.clone()));
    cx.run_until_parked();
    cx.wait_for(handle, Duration::from_secs(10), |_, _| {
        f.owner.handle().active_tasks() == 0
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        // 离线时整个会话页都不挂载，不能依赖页内提示来证明动作已拦截。
        assert!(window.try_find("session-markdown-preview").is_none());
        assert!(!destination.exists());
        window.remove_window();
    })
    .unwrap();
    runtime.block_on(f.finish());
}

#[tokio::test]
async fn remote_failed_capture_reports_its_own_empty_provider_alongside_retained_rows() {
    use ccr_store::sessions::ProviderAvailability;

    let f = Fixture::new().await;
    let requests = InsightsRequests::new(&f.services);
    f.set(ROLLOUT, r#"{"role":"user","content":"task"}"#);
    let refresh = |id| done(requests.refresh_archive(f.key(id)).unwrap().unwrap());
    assert!(matches!(refresh(1).await.as_ref(), Completion::Success(r) if r.total.upserted == 1));
    let db = f.root.path().join("empty.db");
    rusqlite::Connection::open(&db).unwrap().execute_batch(
        "CREATE TABLE session(id TEXT PRIMARY KEY, title TEXT, directory TEXT, time_created INTEGER, time_updated INTEGER);",
    ).unwrap();
    f.transport.set_bytes(
        "activity.fixture.invalid",
        "/srv/activity/.local/share/opencode/opencode.db",
        &std::fs::read(db).unwrap(),
    );
    f.set(ROLLOUT, "{broken");
    assert!(
        matches!(refresh(2).await.as_ref(), Completion::Success(r) if r.total.errors == 1 && r.total.upserted == 0)
    );
    let io = f.transport.io_started();
    let result = done(
        requests
            .load_for_view(f.key(3), InsightsQuery::Sessions(Default::default()))
            .unwrap(),
    )
    .await;
    let Completion::Success(snapshot) = result.as_ref() else {
        panic!("retained read")
    };
    let InsightsSnapshot::Sessions {
        page,
        indexed,
        statuses,
        ..
    } = snapshot.as_ref()
    else {
        panic!("list")
    };
    assert!(*indexed && page.items.len() == 1);
    assert!(
        !requests
            .index_snapshot()
            .codex_verified(&page.items[0].archive_id)
    );
    let status = statuses
        .iter()
        .find(|s| s.agent == AgentSessionAgentId::OpenCode)
        .unwrap();
    assert_eq!(
        (status.availability, status.source_count),
        (ProviderAvailability::NoData, 0)
    );
    assert_eq!(f.transport.io_started(), io);
    f.finish().await;
}

#[tokio::test]
async fn remote_recapture_failure_keeps_only_authorized_read_only_history() {
    let f = Fixture::new().await;
    let requests = InsightsRequests::new(&f.services);
    let path = ".codex/sessions/rollout.jsonl";
    let good = r#"{"type":"session_meta","payload":{"id":"test"}}
{"type":"response_item","payload":{"type":"message","role":"user","content":"task"}}"#;
    f.set(path, good);
    let refresh = |id| done(requests.refresh_archive(f.key(id)).unwrap().unwrap());
    let list = |id| {
        done(
            requests
                .load_for_view(f.key(id), InsightsQuery::Sessions(Default::default()))
                .unwrap(),
        )
    };
    assert!(matches!(refresh(1).await.as_ref(), Completion::Success(r) if r.total.errors == 0));
    let success = requests.index_snapshot().last_success.unwrap();
    let initial = list(2).await;
    let Completion::Success(snapshot) = initial.as_ref() else {
        panic!("initial read")
    };
    let InsightsSnapshot::Sessions { page, .. } = snapshot.as_ref() else {
        panic!("list")
    };
    let id = page.items[0].archive_id.clone();
    let export = |n| done(requests.export_session(f.key(n), id.clone()).unwrap());
    let preview = export(3).await;
    let Completion::Success(preview) = preview.as_ref() else {
        panic!("live preview")
    };
    f.set(path, "{broken");
    for attempt in [4, 5] {
        assert!(
            matches!(refresh(attempt).await.as_ref(), Completion::Success(r) if r.total.errors == 1 && r.total.upserted == 0)
        );
        let state = requests.index_snapshot();
        assert_eq!(state.last_success, Some(success));
        assert!(
            matches!(state.status, RefreshStatus::Finished(_, ref r) if r.providers.iter().any(|p| p.agent == AgentSessionAgentId::Codex && p.issues.contains(&RefreshIssue::Parse)))
        );
        assert!(!state.codex_verified(&id));
        let after = list(10 + attempt).await;
        let Completion::Success(snapshot) = after.as_ref() else {
            panic!("retained read")
        };
        let InsightsSnapshot::Sessions { page, indexed, .. } = snapshot.as_ref() else {
            panic!("list")
        };
        assert!(*indexed && page.items.len() == 1 && page.items[0].archive_id == id);
    }
    let io = || (f.transport.io_started(), f.transport.batches().len());
    let before = io();
    let detail = || InsightsQuery::Detail {
        archive_id: id.clone(),
        before: None,
    };
    let opened = done(requests.load_for_view(f.key(20), detail()).unwrap()).await;
    assert!(
        matches!(opened.as_ref(), Completion::Success(s) if matches!(s.as_ref(), InsightsSnapshot::Detail(d) if d.page.messages[0].content == "task"))
    );
    let scoped = requests.clone().scoped(Some(Platform::Claude));
    assert!(matches!(
        done(scoped.load_for_view(f.key(21), detail()).unwrap())
            .await
            .as_ref(),
        Completion::Failed(InsightsError::Unsupported)
    ));
    assert!(matches!(
        export(22).await.as_ref(),
        Completion::Failed(Failure::Unsupported)
    ));
    let dest = f.root.path().join("denied.md");
    let mut updates = requests.observe_session_operations();
    requests
        .start_session_save(f.key(23), id.clone(), preview.clone(), dest.clone())
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while updates.borrow_and_update().busy {
            updates.changed().await.unwrap();
        }
    })
    .await
    .unwrap();
    assert!(matches!(
        requests.session_operation_snapshot().result,
        Some(Err(Failure::Unsupported))
    ));
    assert!(!dest.exists());
    assert_eq!(io(), before);
    f.workspace.disconnect().await;
    f.workspace
        .connect(&f.id, tokio_util::sync::CancellationToken::new())
        .await
        .unwrap();
    let before = io();
    assert!(matches!(list(24).await.as_ref(), Completion::Failed(_)));
    assert_eq!(io(), before);
    assert!(requests.index_snapshot().last_success.is_none());
    assert!(matches!(refresh(25).await.as_ref(), Completion::Success(r) if r.total.errors == 1));
    assert!(
        matches!(list(26).await.as_ref(), Completion::Success(s) if matches!(s.as_ref(), InsightsSnapshot::Sessions {page, indexed:false, ..} if page.items.is_empty()))
    );
    f.set(path, good);
    assert!(matches!(refresh(27).await.as_ref(), Completion::Success(r) if r.total.errors == 0));
    assert!(requests.index_snapshot().last_success.is_some());
    assert!(matches!(export(28).await.as_ref(), Completion::Success(_)));
    f.finish().await;
}
