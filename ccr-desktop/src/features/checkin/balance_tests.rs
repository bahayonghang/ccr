use super::*;
use history_tests::click_control;

#[gpui_kit::test]
async fn balance_plan_and_limit_require_explicit_confirmation_and_persist(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let owner = RuntimeOwner::new().unwrap();
    let handle = open(cx, &owner, root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, handle, |w| w.try_find("checkin-all").is_some());
    let click = |cx: &mut TestAppContext, id| click_control(cx, handle, id);
    click(cx, "balance-enable");
    cx.update_window(handle, |_, w, _| {
        assert!(
            w.find("checkin-confirmation")
                .label()
                .unwrap()
                .contains("6 h")
        );
    })
    .unwrap();
    click(cx, "checkin-cancel-delete");
    assert_eq!(checkin_repo::balance_policy::schedule(&db).unwrap(), None);
    click(cx, "balance-enable");
    click(cx, "checkin-entry-confirm");
    wait(cx, handle, |w| w.try_find("balance-pause").is_some());
    click(cx, "balance-pause");
    wait(cx, handle, |w| {
        w.try_find("balance-pause").is_none() && w.try_find("balance-enable").is_some()
    });
    assert!(
        ccr_checkin::balance_policy::Plan::read(&db)
            .unwrap()
            .due()
            .is_none()
    );
    enter_accounts(cx, handle);
    click(cx, "checkin-account-1");
    click(cx, "balance-rule-add");
    click(cx, "balance-limit-input");
    cx.update_window(handle, |_, w, cx| {
        w.input("10.5", cx);
        w.render_frame(cx);
    })
    .unwrap();
    click(cx, "balance-limit-save");
    wait(cx, handle, |w| labels(w).contains("10.5 USD"));
    let saved = checkin_repo::balance_policy::limits(&db, Some("measured")).unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].amount, 10.5);
    assert_eq!(saved[0].since, None);
    assert!(!root.path().join("checkin-crypto").exists());
    cx.update_window(handle, |_, w, _| w.remove_window())
        .unwrap();
    owner.shutdown();
}
