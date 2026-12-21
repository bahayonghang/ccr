#![allow(clippy::unwrap_used)]
use super::*;
use ccr_app::runtime::{Platform, TaskEvent};
use std::time::Duration;

#[test]
fn queued_index_cannot_mask_failed_operation_scan() {
    let (root, owner, services, path, id) = tests::fixture();
    let requests = InsightsRequests::new(&services);
    let other = InsightsRequests::new(&services).scoped(Some(Platform::Codex));
    let key = |request_id| RequestKey {
        environment: services.environment(),
        platform: Platform::Codex,
        generation: 1,
        request_id,
    };
    let wait = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let preview = |n| {
        let mut task = other.export_session(key(n), id.clone()).unwrap();
        wait.block_on(async {
            tokio::time::timeout(Duration::from_secs(10), task.next())
                .await
                .unwrap()
                .unwrap()
        })
    };
    let refresh = |n| other.refresh_archive(key(n)).unwrap().unwrap();
    let mut initial = refresh(1);
    assert!(
        matches!(wait.block_on(initial.next()), Some(TaskEvent::Terminal(r)) if matches!(r.as_ref(), Completion::Success(_)))
    );
    let healthy = other.index_snapshot();
    assert!(healthy.last_success.is_some());

    // 与克隆、恢复相同：持写锁时另一视图已获准刷新，当前操作的新成员却未能提交。
    let writer = services.session_index.local_writer();
    let mut queued = refresh(2);
    assert!(
        matches!(preview(3), TaskEvent::Terminal(r) if matches!(r.as_ref(), Completion::Success(_)))
    );
    let db = rusqlite::Connection::open(root.path().join("archive.db")).unwrap();
    db.execute_batch("CREATE TRIGGER fail_write BEFORE INSERT ON usage_session_archive BEGIN SELECT RAISE(ABORT, 'fixture'); END").unwrap();
    std::fs::write(
        path.with_file_name("new.jsonl"),
        r#"{"role":"user","content":"new"}"#,
    )
    .unwrap();
    assert!(!requests.refresh_after_operation());
    db.execute_batch("DROP TRIGGER fail_write").unwrap();
    let pending = other.index_snapshot();
    assert!(matches!(pending.status, RefreshStatus::Running(_)));
    assert_eq!(pending.committed, healthy.committed);
    assert_eq!(pending.last_success, healthy.last_success);
    assert!(other.refresh_archive(key(4)).unwrap().is_none());
    let denied = matches!(preview(5), TaskEvent::Terminal(r) if matches!(r.as_ref(), Completion::Failed(Failure::Unsupported)));
    drop(writer);
    assert!(
        matches!(wait.block_on(queued.next()), Some(TaskEvent::Terminal(r)) if matches!(r.as_ref(), Completion::Success(report) if report.total.upserted == 1))
    );
    assert!(other.index_snapshot().committed > healthy.committed);
    assert!(
        matches!(preview(6), TaskEvent::Terminal(r) if matches!(r.as_ref(), Completion::Success(_)))
    );
    owner.shutdown();
    assert!(
        denied,
        "old report authorized export before queued refresh committed"
    );
}
