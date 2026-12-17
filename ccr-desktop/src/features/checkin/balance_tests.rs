use super::*;
use history_tests::click_control;

#[gpui_kit::test]
fn balance_warning_uses_the_saved_sample_without_exposing_a_legacy_id(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let owner = RuntimeOwner::new().unwrap();
    let path = root.path().join("checkin.db");
    let db = rusqlite::Connection::open(&path).unwrap();
    let id = "session=old-private-token";
    db.execute(
        "UPDATE checkin_accounts SET id=?1 WHERE id='unmeasured'",
        [id],
    )
    .unwrap();
    let account = checkin_repo::get_account_by_id(&db, id).unwrap().unwrap();
    let provider = checkin_repo::get_provider_by_id(&db, &account.provider_id).unwrap();
    let identity =
        ccr_checkin::account_manager::AccountIdentity::capture(&account, provider.as_ref());
    let storage = database::DbAccess::Pool(database::create_pool(&path, None).unwrap());
    ccr_checkin::balance_policy::Policy::default()
        .threshold(id, &identity, "USD", Some(4.))
        .unwrap()
        .save(&storage)
        .unwrap();
    let sample = BalanceSnapshot::new(id.into(), 10., 10., 0., "USD".into());
    checkin_repo::insert_balance(&db, &sample).unwrap();
    db.execute(
        "UPDATE checkin_balance_limits SET low_since=?1, sample=?2",
        [sample.recorded_at.to_rfc3339(), sample.id],
    )
    .unwrap();
    let handle = open(cx, &owner, root.path());
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, handle, |w| w.try_find("checkin-all").is_some());
    cx.update_window(handle, |_, w, _| {
        assert!(w.try_find(format!("balance-low-{id}")).is_none());
        let label = w.find("balance-low-0").label().unwrap().to_owned();
        assert!(label.contains("Unmeasured account") && label.contains("Fixture provider"));
        assert!(label.contains("0 USD < 4 USD") && label.contains("Saved sample"));
        assert!(!label.contains("old-private-token"));
    })
    .unwrap();
    db.execute_batch(
        "CREATE TABLE checkin_balance_schedule(id INTEGER, plan TEXT);
        INSERT INTO checkin_balance_schedule VALUES(1, 'malformed');",
    )
    .unwrap();
    click_control(cx, handle, "checkin-read");
    wait(cx, handle, |w| {
        w.try_find("balance-plan-unavailable").is_some()
    });
    cx.update_window(handle, |_, w, _| {
        assert!(w.try_find("balance-enable").is_none());
        assert!(
            w.find("balance-low-0")
                .label()
                .unwrap()
                .contains("0 USD < 4 USD")
        );
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn balance_can_be_paused_after_the_last_account_is_deleted(cx: &mut TestAppContext) {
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
    wait(cx, handle, |w| w.try_find("balance-enable").is_some());
    let click = |cx: &mut TestAppContext, id| click_control(cx, handle, id);
    click(cx, "balance-enable");
    click(cx, "checkin-entry-confirm");
    wait(cx, handle, |w| w.try_find("balance-pause").is_some());
    db.execute("DELETE FROM checkin_accounts", []).unwrap();
    click(cx, "checkin-read");
    wait(cx, handle, |w| w.try_find("checkin-empty").is_some());
    cx.update_window(handle, |_, w, _| {
        assert!(w.try_find("balance-pause").is_some());
    })
    .unwrap();
    click(cx, "balance-pause");
    wait(cx, handle, |w| {
        w.try_find("checkin-empty").is_some() && w.try_find("balance-pause").is_none()
    });
    assert!(
        ccr_checkin::balance_policy::Plan::read(&db)
            .unwrap()
            .due()
            .is_none()
    );
    cx.update_window(handle, |_, w, _| w.remove_window())
        .unwrap();
    owner.shutdown();
}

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
