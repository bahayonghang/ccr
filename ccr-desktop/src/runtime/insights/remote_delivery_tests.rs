use super::*;
use ccr_app::runtime::RuntimeOwner;

#[tokio::test]
async fn queued_ssh_save_requires_the_reviewed_publication_at_delivery() {
    let f = Fixture::new().await;
    let requests = InsightsRequests::new(&f.services);
    let scanner = RuntimeOwner::new().unwrap();
    let concurrent = requests.fixture_on_executor(scanner.handle());
    let refresh = |n| done(concurrent.refresh_archive(f.key(n)).unwrap().unwrap());
    let original = r#"{"type":"session_meta","payload":{"id":"fixture"}}
{"type":"response_item","payload":{"type":"message","role":"user","content":"task"}}"#;
    let mut delivered = Vec::new();
    for (n, change) in [
        "none",
        "empty",
        "replaced",
        "identical",
        "reconnect",
        "before-admission",
        "late-publication",
        "late-failure",
        "late-reconnect",
        "late-contention",
    ]
    .into_iter()
    .enumerate()
    {
        f.set(ROLLOUT, original);
        assert!(
            matches!(refresh(1).await.as_ref(), Completion::Success(r) if r.total.errors == 0 && r.total.upserted == 1)
        );
        let list = done(
            requests
                .load_for_view(f.key(2), InsightsQuery::Sessions(Default::default()))
                .unwrap(),
        )
        .await;
        let Completion::Success(snapshot) = list.as_ref() else {
            panic!("list failed")
        };
        let InsightsSnapshot::Sessions { page, .. } = snapshot.as_ref() else {
            panic!("list")
        };
        let id = page.items[0].archive_id.clone();
        let result = done(requests.export_session(f.key(3), id.clone()).unwrap()).await;
        let Completion::Success(preview) = result.as_ref() else {
            panic!("preview failed")
        };
        let target = f.root.path().join(format!("queued-{n}.md"));
        let mut updates = requests.observe_session_operations();
        let before = requests.index_snapshot().committed;
        if change == "before-admission" {
            assert!(
                matches!(refresh(7).await.as_ref(), Completion::Success(r) if r.total.errors == 0)
            );
            assert!(requests.index_snapshot().committed > before);
        }
        // 分别停在阻塞池队列和目标目录检查之后，换版时不占用快照锁。
        let pause = change
            .starts_with("late-")
            .then(|| requests.pause_delivery());
        let held = pause.is_none().then(|| hold_workers(&f));
        requests
            .start_session_save(f.key(4), id, preview.clone(), target.clone())
            .unwrap();
        if let Some((ready, _)) = &pause {
            ready.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        assert!(updates.borrow().busy && !target.exists());
        match change {
            "none" | "before-admission" | "late-contention" => (),
            "late-failure" => {
                f.transport.fail_with("get-session", "ssh_file_too_large");
                assert!(matches!(
                    refresh(6).await.as_ref(),
                    Completion::Failed(InsightsError::Remote)
                ));
                assert_eq!(requests.index_snapshot().committed, before);
            }
            "reconnect" | "late-reconnect" => {
                f.workspace.disconnect().await;
                f.workspace
                    .connect(&f.id, Default::default())
                    .await
                    .unwrap();
            }
            _ => {
                if change == "empty" {
                    // 仅在内存传输夹具内撤去合成输入，保留同一连接。
                    assert!(f.workspace.is_fixture());
                    let io = f
                        .services
                        .remote_configuration_io(&f.key(5).environment)
                        .unwrap();
                    let file = io.read_bytes(ROLLOUT, Default::default()).await.unwrap();
                    io.write_bytes(&file, None, Default::default())
                        .await
                        .unwrap();
                } else if change == "replaced" {
                    f.set(ROLLOUT, &original.replace("task", "next"));
                }
                assert!(
                    matches!(refresh(6).await.as_ref(), Completion::Success(r) if r.total.errors == 0 && r.total.upserted == u64::from(change != "empty"))
                );
                assert!(requests.index_snapshot().committed > before);
            }
        }
        let io = f.transport.batches().len();
        drop(held);
        if let Some((_, release)) = pause {
            if change == "late-contention" {
                // 已通过选址和初次绑定，单独让写任务复核时争不到已发布的快照。
                requests.during_snapshot_publication(|| {
                    release.send(()).unwrap();
                    let deadline = std::time::Instant::now() + Duration::from_secs(10);
                    while updates.borrow().busy {
                        assert!(std::time::Instant::now() < deadline);
                        std::thread::yield_now();
                    }
                });
            } else {
                release.send(()).unwrap();
            }
        }
        tokio::time::timeout(Duration::from_secs(10), async {
            while updates.borrow_and_update().busy {
                updates.changed().await.unwrap();
            }
        })
        .await
        .unwrap();
        if change == "late-contention" {
            assert!(preview.current(&requests));
            let copy = requests.validate_session_copy(f.key(8), preview).unwrap();
            assert!(matches!(done(copy).await.as_ref(), Completion::Success(())));
        }
        assert_eq!(io, f.transport.batches().len());
        match updates.borrow().result.as_ref().unwrap() {
            Ok(_) => {
                assert!(std::fs::read_to_string(&target).unwrap() == preview.content);
                delivered.push(change);
            }
            Err(error) => {
                let expected = if change == "late-failure" {
                    Failure::Unsupported
                } else {
                    Failure::Conflict
                };
                assert_eq!(*error, expected, "{change}");
                assert!(!target.exists());
            }
        }
    }
    tokio::task::spawn_blocking(move || scanner.shutdown())
        .await
        .unwrap();
    f.finish().await;
    assert_eq!(delivered, ["none"]);
}
