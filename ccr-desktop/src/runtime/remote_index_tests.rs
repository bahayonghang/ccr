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
