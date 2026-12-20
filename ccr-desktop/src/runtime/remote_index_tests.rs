use super::Fixture;
use crate::features::insights::{InsightsPage, InsightsView};
use crate::runtime::insights::{InsightsQuery, InsightsRequests, InsightsSnapshot, RefreshStatus};
use ccr_app::{
    runtime::{Completion, Platform},
    sessions::SessionListRequest,
};
use gpui_kit::{
    AppContext, TestAppContext, WindowOptions,
    test::{TestAppContextExt, TestWindowExt},
};
use std::time::Duration;

#[gpui_kit::test]
async fn connected_session_entry_requires_explicit_capture_and_reuses_only_current_authority(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let f = runtime.block_on(Fixture::new());
    f.set(".codex/sessions/rollout.jsonl", r#"{"type":"response_item","payload":{"type":"message","role":"user","content":"fixture"}}"#);
    let before = f.transport.batches().len();
    let (handle, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        crate::theme::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| InsightsView::new(f.services.clone(), window, cx))
        })
        .unwrap()
    });
    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |this, cx| {
            this.open_platform(InsightsPage::Sessions, Platform::Codex, window, cx)
        });
        window.render_frame(cx);
        assert!(
            window
                .find("session-index-info")
                .label()
                .unwrap()
                .contains("unknown")
        );
        assert_eq!(f.transport.batches().len(), before);
        assert!(!f.root.path().join("session-cache-v1").exists());
        window.click("insights-index-refresh", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("session-cards").is_some()
    })
    .await;
    assert!(f.transport.batches().len() > before);
    let captured = f.transport.batches().len();
    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |this, cx| {
            this.open_global(InsightsPage::Sessions, window, cx)
        });
        window.render_frame(cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("session-cards").is_some()
    })
    .await;
    assert_eq!(f.transport.batches().len(), captured);
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    runtime.block_on(f.finish());
}

#[tokio::test]
async fn session_read_during_capture_binds_the_snapshot_at_admission() {
    let f = Fixture::new().await;
    let requests = InsightsRequests::new(&f.services);
    let data = r#"{"type":"response_item","payload":{"type":"message","role":"user","content":"fixture"}}"#;
    f.set(".codex/sessions/rollout-a.jsonl", data);
    let refresh = |id| requests.refresh_archive(f.key(id)).unwrap().unwrap();
    assert!(matches!(
        super::done(refresh(1)).await.as_ref(),
        Completion::Success(_)
    ));
    f.set(".codex/sessions/rollout-b.jsonl", data);
    let calls = f.transport.io_started();
    f.transport.delay_io(Duration::from_millis(300));
    let replacing = refresh(2);
    tokio::time::timeout(Duration::from_secs(5), async {
        while f.transport.io_started() == calls {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap();
    let list = |id| {
        requests
            .load_for_view(f.key(id), InsightsQuery::Sessions(Default::default()))
            .unwrap()
    };
    let during = list(3);
    f.transport.delay_io(Duration::ZERO);
    let count = |snapshot: &InsightsSnapshot| match snapshot {
        InsightsSnapshot::Sessions { page, .. } => page.items.len(),
        _ => panic!("wrong snapshot"),
    };
    assert!(
        matches!(super::done(during).await.as_ref(), Completion::Success(value) if count(value) == 1)
    );
    assert!(matches!(
        super::done(replacing).await.as_ref(),
        Completion::Success(_)
    ));
    assert!(
        matches!(super::done(list(4)).await.as_ref(), Completion::Success(value) if count(value) == 2)
    );
    f.finish().await;
}

#[tokio::test]
async fn remote_refresh_preserves_archive_identity_and_checks_scope_before_source() {
    use crate::runtime::insights::InsightsError;
    let f = Fixture::new().await;
    let requests = InsightsRequests::new(&f.services);
    let relative = ".codex/sessions/rollout-a.jsonl";
    f.set(relative, r#"{"type":"response_item","payload":{"type":"message","role":"user","content":"fixture"}}"#);
    let mut ids = Vec::new();
    for id in [1, 3] {
        let refresh = requests.refresh_archive(f.key(id)).unwrap().unwrap();
        assert!(matches!(
            super::done(refresh).await.as_ref(),
            Completion::Success(_)
        ));
        let list = requests
            .load_for_view(f.key(id + 1), InsightsQuery::Sessions(Default::default()))
            .unwrap();
        let value = super::done(list).await;
        let Completion::Success(snapshot) = value.as_ref() else {
            panic!("list failed")
        };
        let InsightsSnapshot::Sessions { page, .. } = snapshot.as_ref() else {
            panic!("wrong snapshot")
        };
        ids.push(page.items[0].archive_id.clone());
    }
    assert_eq!(ids[0], ids[1]);
    let detail = || InsightsQuery::Detail {
        archive_id: ids[0].clone(),
        before: None,
    };
    let read = requests.load_for_view(f.key(5), detail()).unwrap();
    assert!(matches!(
        super::done(read).await.as_ref(),
        Completion::Success(_)
    ));
    let host = std::fs::read_dir(f.root.path().join("session-cache-v1/ssh"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    for dir in std::fs::read_dir(host).unwrap() {
        std::fs::write(dir.unwrap().path().join(relative), "invalid").unwrap();
    }
    let scoped = requests.scoped(Some(Platform::Claude));
    let read = scoped.load_for_view(f.key(6), detail()).unwrap();
    assert!(matches!(
        super::done(read).await.as_ref(),
        Completion::Failed(InsightsError::Unsupported)
    ));
    f.finish().await;
}

fn snapshot_dir(root: &std::path::Path) -> std::path::PathBuf {
    let first = |dir| {
        std::fs::read_dir(dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path()
    };
    first(first(root.join("session-cache-v1/ssh")))
}

#[tokio::test]
async fn remote_detail_rejects_replaced_companions_even_with_original_size_and_time() {
    use crate::runtime::insights::InsightsError;
    let f = Fixture::new().await;
    let requests = InsightsRequests::new(&f.services);
    let grok = ".grok/sessions/demo/chat_history.jsonl";
    let part = ".local/share/opencode/storage/part/m/p.json";
    let history = ".gemini/antigravity/history.jsonl";
    f.set(".grok/sessions/demo/summary.json", "{}");
    f.set(grok, r#"{"role":"user","content":"message"}"#);
    f.set(
        ".local/share/opencode/storage/session/a/s.json",
        r#"{"id":"s"}"#,
    );
    f.set(
        ".local/share/opencode/storage/message/s/m.json",
        r#"{"role":"user"}"#,
    );
    f.set(part, r#"{"type":"text","text":"message"}"#);
    f.set(".gemini/antigravity/conversations/a.pb", "fixture");
    f.set(
        history,
        r#"{"conversationId":"a","role":"user","content":"message"}"#,
    );
    let refresh = requests.refresh_archive(f.key(1)).unwrap().unwrap();
    assert!(matches!(
        super::done(refresh).await.as_ref(),
        Completion::Success(_)
    ));
    let before = f.transport.batches().len();
    let dir = snapshot_dir(f.root.path());
    let conn = rusqlite::Connection::open(dir.join("archive.db")).unwrap();
    for (platform, path) in [("grok", grok), ("opencode", part), ("antigravity", history)] {
        let archive_id: String = conn
            .query_row(
                "SELECT archive_id FROM usage_session_archive WHERE platform=?1",
                [platform],
                |r| r.get(0),
            )
            .unwrap();
        let read = |n| {
            requests
                .load_for_view(
                    f.key(n),
                    InsightsQuery::Detail {
                        archive_id: archive_id.clone(),
                        before: None,
                    },
                )
                .unwrap()
        };
        assert!(
            matches!(super::done(read(2)).await.as_ref(), Completion::Success(s) if matches!(s.as_ref(), InsightsSnapshot::Detail(d) if d.page.messages.len()==1)),
            "{platform}"
        );
        let file = dir.join(path);
        let time = file.metadata().unwrap().modified().unwrap();
        let changed = std::fs::read_to_string(&file)
            .unwrap()
            .replace("message", "changed");
        std::fs::write(&file, changed).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(time)
            .unwrap();
        assert!(
            matches!(
                super::done(read(3)).await.as_ref(),
                Completion::Failed(InsightsError::Remote)
            ),
            "{platform}"
        );
    }
    assert_eq!(before, f.transport.batches().len());
    drop(conn);
    f.finish().await;
}

#[tokio::test]
async fn ssh_export_requires_live_archive_state_even_when_snapshot_file_exists() {
    use crate::runtime::insights::session_operations::Failure;
    let f = Fixture::new().await;
    let requests = InsightsRequests::new(&f.services);
    f.set(
        ".codex/sessions/rollout.jsonl",
        r#"{"type":"session_meta","payload":{"id":"test"}}
{"type":"response_item","payload":{"type":"message","role":"user","content":"fixture"}}"#,
    );
    let task = requests.refresh_archive(f.key(1)).unwrap().unwrap();
    assert!(matches!(
        super::done(task).await.as_ref(),
        Completion::Success(_)
    ));
    let dir = snapshot_dir(f.root.path());
    let conn = rusqlite::Connection::open(dir.join("archive.db")).unwrap();
    let id: String = conn
        .query_row("SELECT archive_id FROM usage_session_archive", [], |r| {
            r.get(0)
        })
        .unwrap();
    let before = f.transport.batches().len();
    let export = || requests.export_session(f.key(2), id.clone()).unwrap();
    let result = super::done(export()).await;
    let Completion::Success(preview) = result.as_ref() else {
        panic!("expected live preview")
    };
    for state in ["missing", "deleted_by_user"] {
        conn.execute("UPDATE usage_session_archive SET source_state=?1", [state])
            .unwrap();
        assert!(matches!(
            super::done(export()).await.as_ref(),
            Completion::Failed(Failure::Unsupported)
        ));
        let dest = f.root.path().join("denied.md");
        let mut updates = requests.observe_session_operations();
        requests
            .start_session_save(f.key(3), id.clone(), preview.clone(), dest.clone())
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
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
    }
    assert_eq!(before, f.transport.batches().len());
    drop(conn);
    f.finish().await;
}

#[tokio::test]
async fn ssh_export_rejects_wrong_scope_and_variant_before_reading_a_damaged_snapshot() {
    use crate::runtime::insights::session_operations::Failure;
    let f = Fixture::new().await;
    let requests = InsightsRequests::new(&f.services);
    let live = ".codex/sessions/live.jsonl";
    let archived = ".codex/archived_sessions/old.jsonl";
    for name in [live, archived] {
        f.set(name, r#"{"type":"response_item","payload":{"type":"message","role":"user","content":"fixture"}}"#);
    }
    let task = requests.refresh_archive(f.key(1)).unwrap().unwrap();
    assert!(matches!(
        super::done(task).await.as_ref(),
        Completion::Success(_)
    ));
    let list = requests
        .load_for_view(f.key(2), InsightsQuery::Sessions(Default::default()))
        .unwrap();
    let value = super::done(list).await;
    let Completion::Success(snapshot) = value.as_ref() else {
        panic!("list failed")
    };
    let InsightsSnapshot::Sessions { page, .. } = snapshot.as_ref() else {
        panic!("wrong snapshot")
    };
    assert_eq!(page.items.len(), 2);
    let host = std::fs::read_dir(f.root.path().join("session-cache-v1/ssh"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    for dir in std::fs::read_dir(host).unwrap() {
        let dir = dir.unwrap().path();
        std::fs::write(dir.join(live), "changed").unwrap();
        std::fs::remove_file(dir.join(archived)).unwrap();
    }
    let before = f.transport.batches().len();
    let claude = requests.clone().scoped(Some(Platform::Claude));
    for row in &page.items {
        let owner = if row.source_variant == "codex-live" {
            let allowed = requests
                .export_session(f.key(3), row.archive_id.clone())
                .unwrap();
            assert!(matches!(
                super::done(allowed).await.as_ref(),
                Completion::Failed(Failure::Conflict)
            ));
            &claude
        } else {
            &requests
        };
        let denied = owner
            .export_session(f.key(4), row.archive_id.clone())
            .unwrap();
        assert!(matches!(
            super::done(denied).await.as_ref(),
            Completion::Failed(Failure::Unsupported)
        ));
    }
    assert_eq!(before, f.transport.batches().len());
    f.finish().await;
}

#[tokio::test]
async fn direct_session_load_cannot_turn_snapshot_contention_into_capture() {
    let f = Fixture::new().await;
    let requests = InsightsRequests::new(&f.services);
    let task = requests.refresh_archive(f.key(1)).unwrap().unwrap();
    assert!(matches!(
        super::done(task).await.as_ref(),
        Completion::Success(_)
    ));
    let batches = f.transport.batches().len();
    let read = requests.during_snapshot_publication(|| {
        requests
            .load(f.key(2), InsightsQuery::Sessions(Default::default()))
            .unwrap()
    });
    assert!(matches!(
        super::done(read).await.as_ref(),
        Completion::Failed(crate::runtime::insights::InsightsError::Remote)
    ));
    assert_eq!(f.transport.batches().len(), batches);
    f.finish().await;
}

#[tokio::test]
async fn detached_snapshot_read_after_reconnect_cannot_recapture() {
    let f = Fixture::new().await;
    let requests = InsightsRequests::new(&f.services);
    let task = requests.refresh_archive(f.key(1)).unwrap().unwrap();
    assert!(matches!(
        super::done(task).await.as_ref(),
        Completion::Success(_)
    ));
    assert!(matches!(
        requests.refresh_status(),
        RefreshStatus::Finished(..)
    ));
    let read = || {
        requests
            .load_for_view(
                f.key(2),
                InsightsQuery::Sessions(SessionListRequest::default()),
            )
            .unwrap()
    };
    assert!(
        matches!(super::done(read()).await.as_ref(), Completion::Success(snapshot) if matches!(snapshot.as_ref(), InsightsSnapshot::Sessions { .. }))
    );
    f.workspace.disconnect().await;
    f.workspace
        .connect(&f.id, tokio_util::sync::CancellationToken::new())
        .await
        .unwrap();
    let before = f.transport.batches().len();
    assert!(matches!(
        super::done(read()).await.as_ref(),
        Completion::Failed(_)
    ));
    assert_eq!(f.transport.batches().len(), before);
    assert!(matches!(requests.refresh_status(), RefreshStatus::Idle));
    assert!(requests.index_snapshot().last_success.is_none());
    f.finish().await;
}
