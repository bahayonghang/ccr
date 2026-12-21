use super::*;
use ccr_store::sessions::{AgentSessionAgentId as Agent, ProviderAvailability as Availability};

#[tokio::test]
async fn remote_zero_sources_distinguish_confirmed_roots_from_missing_ones() {
    let f = Fixture::new().await;
    let requests = InsightsRequests::new(&f.services);
    let refresh = |id| done(requests.refresh_archive(f.key(id)).unwrap().unwrap());
    f.transport
        .set_directory("/srv/activity/.codex/archived_sessions");
    f.set(".kimi-code/sessions/ignored.txt", "unrelated");
    let before = f.transport.batches().len();
    assert!(
        matches!(refresh(1).await.as_ref(), Completion::Success(r) if r.total.errors == 0 && r.total.discovered == 0)
    );
    let calls = f.transport.batches();
    assert!(calls[before..].iter().all(|op| op.starts_with("list ")));
    let list = |id| {
        done(
            requests
                .load_for_view(f.key(id), InsightsQuery::Sessions(Default::default()))
                .unwrap(),
        )
    };
    let check = |result: &Completion<std::sync::Arc<InsightsSnapshot>, _>, retained| {
        let Completion::Success(snapshot) = result else {
            panic!("list failed")
        };
        let InsightsSnapshot::Sessions {
            statuses,
            page,
            indexed,
            ..
        } = snapshot.as_ref()
        else {
            panic!("list")
        };
        assert!(*indexed);
        assert_eq!(page.items.len(), usize::from(retained));
        for (agent, expected) in [
            (Agent::Claude, Availability::NotInstalled),
            (Agent::Codex, Availability::NoData),
            (Agent::Kimi, Availability::NoData),
            (
                Agent::Omp,
                if retained {
                    Availability::NoData
                } else {
                    Availability::NotInstalled
                },
            ),
        ] {
            let status = statuses.iter().find(|s| s.agent == agent).unwrap();
            assert_eq!(
                (status.availability, status.source_count),
                (expected, 0),
                "{agent:?}"
            );
        }
    };
    check(list(2).await.as_ref(), false);
    assert_eq!(f.transport.batches().len(), calls.len());

    // 全失败保留旧行，本轮新增的空根仍须按本轮报告展示。
    let path = ".pi/agent/sessions/p/task.jsonl";
    f.set(path, r#"{"role":"user","content":"task"}"#);
    assert!(matches!(refresh(3).await.as_ref(), Completion::Success(r) if r.total.upserted == 1));
    f.transport
        .set_directory("/srv/activity/.omp/agent/sessions");
    f.set(path, "{broken");
    assert!(
        matches!(refresh(4).await.as_ref(), Completion::Success(r) if r.total.errors == 1 && r.total.upserted == 0)
    );
    check(list(5).await.as_ref(), true);
    assert!(
        !f.transport
            .batches()
            .iter()
            .any(|op| op.contains("ignored.txt"))
    );
    f.transport
        .set_unsupported_path("/srv/activity/.codex/archived_sessions/link");
    assert!(matches!(refresh(6).await.as_ref(), Completion::Failed(_)));
    f.finish().await;
}
