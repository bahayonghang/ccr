use super::*;
use crate::runtime::insights::{InsightsError, RefreshStatus, session_operations::Failure};
use ccr_app::runtime::Platform;
use ccr_app::sessions::refresh::RefreshIssue;
use ccr_store::sessions::AgentSessionAgentId;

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

#[gpui_kit::test]
async fn remote_parse_failure_keeps_cards_and_disables_open_actions(
    cx: &mut gpui_kit::TestAppContext,
) {
    use crate::features::insights::{InsightsPage, InsightsView};
    use gpui_kit::{
        AppContext, WindowOptions, point, px,
        test::{TestAppContextExt, TestWindowExt},
    };
    use std::time::Duration;
    cx.executor().allow_parking();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let f = runtime.block_on(Fixture::new());
    let path = ".codex/sessions/rollout.jsonl";
    f.set(path, r#"{"role":"user","content":"task"}"#);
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
    f.set(path, "{broken");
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
        window.remove_window();
    })
    .unwrap();
    runtime.block_on(f.finish());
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
