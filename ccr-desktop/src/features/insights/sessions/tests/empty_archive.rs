use super::*;
use crate::locales::Language;
use ccr_db::database::{create_pool, migrations::run_all_migrations};

#[gpui_kit::test]
async fn complete_empty_scan_is_not_an_uninitialized_archive(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let db = root.path().join("archive.db");
    let (handle, view) = open_view(cx, empty_services(&owner, root.path()), 1280., 800.);
    view.update(cx, |this, cx| this.open_product(InsightsPage::Sessions, cx));
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("session-status").label(), Some("Not indexed"));
        assert_eq!(
            window.find("session-list-empty").label(),
            Some("Sessions are not indexed.")
        );
        assert!(window.find("session-empty-refresh").visible());
        assert!(!db.exists());
    })
    .unwrap();

    let pool = create_pool(&db, None).unwrap();
    run_all_migrations(&pool.get().unwrap(), root.path()).unwrap();
    view.update(cx, |this, cx| this.open_product(InsightsPage::Sessions, cx));
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        let this = view.read(cx);
        !this.loading && this.list_revision == 1
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("session-status").label(), Some("No changes"));
        assert_eq!(
            window.find("session-list-empty").label(),
            Some("No indexed sessions on this page.")
        );
        assert!(window.try_find("session-empty-refresh").is_none());
        assert_eq!(
            window.find("session-page-count").label(),
            Some("0 sessions on this page · Indexed total unknown")
        );
        cx.set_global(Language::Chinese);
        window.click("session-state-live", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("session-status").label(), Some("索引无变化"));
        assert_eq!(
            window.find("session-list-empty").label(),
            Some("没有已索引会话匹配这些筛选。")
        );
        assert_eq!(view.read(cx).requests.index_snapshot().attempt, 1);
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}
