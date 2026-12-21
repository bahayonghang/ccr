use super::{Completion, Fixture, SessionListRequest, done};
use crate::runtime::insights::{InsightsQuery, InsightsRequests, InsightsSnapshot};

#[path = "remote_presence_tests.rs"]
mod presence;
#[path = "remote_retention_tests.rs"]
mod retention;

#[tokio::test]
async fn remote_empty_page_needs_a_complete_snapshot_or_an_indexed_sibling() {
    for (broken, healthy, expected) in [
        (true, false, false),
        (false, false, true),
        (true, true, true),
    ] {
        let fixture = Fixture::new().await;
        let requests = InsightsRequests::new(&fixture.services);
        if broken {
            fixture.set(".pi/agent/sessions/p/bad.jsonl", "{broken");
        }
        if healthy {
            fixture.set(
                ".omp/agent/sessions/p/good.jsonl",
                r#"{"role":"user","content":"task"}"#,
            );
        }
        let refresh = requests.refresh_archive(fixture.key(1)).unwrap().unwrap();
        let result = done(refresh).await;
        let Completion::Success(report) = result.as_ref() else {
            panic!("snapshot was not published");
        };
        assert_eq!(report.total.errors > 0, broken);
        assert_eq!(report.total.upserted, u64::from(healthy));
        assert_eq!(requests.index_snapshot().last_success.is_none(), broken);
        let batches = fixture.transport.batches().len();
        let calls = fixture.transport.io_started();
        for query in [None, Some("unmatched".to_owned())] {
            let filtered = query.is_some();
            let list = requests
                .load_for_view(
                    fixture.key(2 + u64::from(filtered)),
                    InsightsQuery::Sessions(SessionListRequest {
                        query,
                        ..Default::default()
                    }),
                )
                .unwrap();
            let result = done(list).await;
            let Completion::Success(snapshot) = result.as_ref() else {
                panic!("snapshot read failed");
            };
            let InsightsSnapshot::Sessions {
                page,
                archive_present,
                indexed,
                ..
            } = snapshot.as_ref()
            else {
                panic!("wrong snapshot");
            };
            assert!(*archive_present);
            assert_eq!(page.items.len(), usize::from(healthy && !filtered));
            assert_eq!(*indexed, expected);
        }
        assert_eq!(fixture.transport.batches().len(), batches);
        assert_eq!(fixture.transport.io_started(), calls);
        fixture.finish().await;
    }
}
