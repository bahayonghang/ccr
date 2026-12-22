#![allow(clippy::unwrap_used)]
use super::*;
use ccr_app::runtime::{Platform, TaskEvent};
use std::{sync::mpsc, time::Duration};

impl InsightsRequests {
    pub(crate) fn pause_delivery(&self) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (reached, ready) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        *self.session_operations.before_delivery.lock().unwrap() = Some(Box::new(move || {
            if reached.send(()).is_ok() {
                // 显式放行或栈展开导致发送端断开；超时只由等候就绪的测试端处理。
                let _ = wait.recv();
            }
        }));
        (ready, release)
    }
}

fn key(services: &Services, request_id: u64) -> RequestKey {
    RequestKey {
        environment: services.environment(),
        platform: Platform::Codex,
        generation: 1,
        request_id,
    }
}

#[tokio::test]
async fn local_save_rechecks_authority_after_destination_preparation() {
    let (root, owner, services, path, id) = tests::fixture();
    let requests = InsightsRequests::new(&services);
    let original = std::fs::read_to_string(&path).unwrap();
    let mut delivered = Vec::new();
    for change in ["none", "bytes", "report", "failed"] {
        std::fs::write(&path, &original).unwrap();
        let mut task = requests
            .export_session(key(&services, 1), id.clone())
            .unwrap();
        let Some(TaskEvent::Terminal(result)) = task.next().await else {
            panic!("terminal")
        };
        let Completion::Success(preview) = result.as_ref() else {
            panic!("preview")
        };
        let target = root.path().join(format!("handoff-{change}.md"));
        let mut updates = requests.observe_session_operations();
        let (ready, release) = requests.pause_delivery();
        requests
            .start_session_save(
                key(&services, 2),
                id.clone(),
                preview.clone(),
                target.clone(),
            )
            .unwrap();
        ready.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(updates.borrow().busy && !target.exists());
        match change {
            "bytes" => std::fs::write(&path, format!("{original}\n")).unwrap(),
            "report" | "failed" => {
                if change == "failed" {
                    rusqlite::Connection::open(root.path().join("archive.db")).unwrap().execute_batch("CREATE TRIGGER fail_write BEFORE INSERT ON usage_session_archive BEGIN SELECT RAISE(ABORT, 'fixture'); END").unwrap();
                    std::fs::write(
                        path.with_file_name("new.jsonl"),
                        r#"{"role":"user","content":"new"}"#,
                    )
                    .unwrap();
                }
                let mut scan = requests
                    .refresh_archive(key(&services, 3))
                    .unwrap()
                    .unwrap();
                let Some(TaskEvent::Terminal(result)) =
                    tokio::time::timeout(Duration::from_secs(10), scan.next())
                        .await
                        .unwrap()
                else {
                    panic!("scan")
                };
                match change {
                    "report" => assert!(matches!(result.as_ref(), Completion::Success(_))),
                    _ => assert!(matches!(
                        result.as_ref(),
                        Completion::Failed(InsightsError::Archive)
                    )),
                }
            }
            _ => (),
        }
        release.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(10), async {
            while updates.borrow_and_update().busy {
                updates.changed().await.unwrap();
            }
        })
        .await
        .unwrap();
        let saved = updates.borrow().result.as_ref().unwrap().is_ok();
        assert_eq!(saved, target.exists());
        if saved {
            delivered.push(change);
        }
    }
    tokio::task::spawn_blocking(move || owner.shutdown())
        .await
        .unwrap();
    assert_eq!(delivered, ["none"]);
}

#[tokio::test]
async fn local_delivery_requires_the_preview_source_even_when_markdown_is_unchanged() {
    let (root, owner, services, path, id) = tests::fixture();
    let requests = InsightsRequests::new(&services);
    let mut task = requests
        .export_session(key(&services, 1), id.clone())
        .unwrap();
    let Some(TaskEvent::Terminal(result)) = task.next().await else {
        panic!("terminal")
    };
    let Completion::Success(preview) = result.as_ref() else {
        panic!("preview")
    };
    let original = std::fs::read_to_string(&path).unwrap();
    let mut delivered = Vec::new();
    for (i, change) in ["none", "bytes", "report"].into_iter().enumerate() {
        match change {
            "bytes" => std::fs::write(&path, format!("{original}\n")).unwrap(),
            "report" => {
                std::fs::write(&path, &original).unwrap();
                let mut scan = requests
                    .refresh_archive(key(&services, 2))
                    .unwrap()
                    .unwrap();
                assert!(
                    matches!(scan.next().await, Some(TaskEvent::Terminal(r)) if matches!(r.as_ref(), Completion::Success(report) if report.total.errors == 0))
                );
                assert!(requests.index_snapshot().committed > 0);
            }
            _ => (),
        }
        let target = root.path().join(format!("review-{i}.md"));
        let mut updates = requests.observe_session_operations();
        requests
            .start_session_save(
                key(&services, i as u64 + 3),
                id.clone(),
                preview.clone(),
                target.clone(),
            )
            .unwrap();
        tokio::time::timeout(Duration::from_secs(10), async {
            while updates.borrow_and_update().busy {
                updates.changed().await.unwrap();
            }
        })
        .await
        .unwrap();
        match updates.borrow().result.as_ref().unwrap() {
            Ok(_) => {
                assert!(std::fs::read_to_string(&target).unwrap() == preview.content);
                delivered.push(change);
            }
            Err(error) => {
                assert_eq!(*error, Failure::Conflict);
                assert!(!target.exists());
            }
        }
    }
    tokio::task::spawn_blocking(move || owner.shutdown())
        .await
        .unwrap();
    assert_eq!(delivered, ["none"]);
}
