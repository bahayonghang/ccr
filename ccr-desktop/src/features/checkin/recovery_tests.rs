use super::*;
use ccr_db::models::checkin::{CheckinRecord, CheckinStatus};
use enrollment_tests::{expect_request, reply};
use history_tests::click_control;

const READY: &str = r#"{"success":true,"data":{"id":7,"check_in_today":false}}"#;
const SIGNED: &str = r#"{"success":true,"data":{"reward":"1 USD"}}"#;
const BALANCE: &str = r#"{"success":true,"data":{"id":7,"quota":250000,"used_quota":0}}"#;

#[gpui_kit::test]
fn recovery_unknown_only_reads_status_and_never_duplicates_a_reward_or_alert(
    cx: &mut TestAppContext,
) {
    unknown_user(cx, false);
}

#[gpui_kit::test]
fn recovery_unknown_cookie_user_mismatch_or_omission_is_still_pending(cx: &mut TestAppContext) {
    unknown_user(cx, true);
}

fn unknown_user(cx: &mut TestAppContext, cookie_only: bool) {
    use ccr_checkin::notifications::{Inbox, ResultKind};
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let (listener, db) = job_controls::balance_fixture(root.path());
    if cookie_only {
        db.execute("UPDATE checkin_accounts SET api_user=''", [])
            .unwrap();
    }
    let owner = RuntimeOwner::new().unwrap();
    let svc = services(&owner, root.path()).with_checkin_loopback_fixture();
    let mut notices = svc.subscribe_notifications();
    let h = open_services(cx, svc, 1280., 1100.);
    let click = |cx: &mut TestAppContext, id: &str| click_control(cx, h, id);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-all").is_some());
    click(cx, "checkin-all");
    click(cx, "checkin-entry-confirm");
    reply(expect_request(&listener, "GET /api/user/self "), READY);
    reply(
        expect_request(&listener, "POST /api/user/checkin "),
        r#"{"unexpected":"session=private-reply"}"#,
    );
    reply(expect_request(&listener, "GET /api/user/self "), READY);
    wait(cx, h, |w| w.try_find("result-verify-measured").is_some());
    let pending = checkin_repo::get_today_records(&db, "measured")
        .unwrap()
        .remove(0);
    assert_eq!(pending.error_code.as_deref(), Some("result_unknown"));
    let mut answers = vec![r#"{"success":true,"data":{"id":8,"check_in_today":true}}"#];
    if cookie_only {
        answers.push(r#"{"success":true,"data":{"check_in_today":true}}"#);
    }
    for answer in answers {
        click(cx, "result-verify-measured");
        click(cx, "checkin-entry-confirm");
        reply(expect_request(&listener, "GET /api/user/self "), answer);
        wait(cx, h, |w| {
            w.try_find("checkin-result-measured").is_some_and(|r| {
                let label = r.label().unwrap();
                label.contains("Needs confirmation") || label.contains("Skipped")
            }) && w.try_find("overview-verify-measured").is_some()
        });
        let inbox = Inbox::read(&db).unwrap();
        assert_eq!(inbox.events[0].items[0].result, ResultKind::Unconfirmed);
        assert_eq!(
            checkin_repo::get_today_records(&db, "measured")
                .unwrap()
                .len(),
            1
        );
        cx.update_window(h, |_, w, _| {
            assert!(w.try_find("result-verify-measured").is_some());
            assert!(
                w.find("checkin-result-measured")
                    .label()
                    .unwrap()
                    .contains("Needs confirmation")
            );
        })
        .unwrap();
    }
    cx.update_window(h, |_, w, _| {
        assert!(w.try_find("overview-retry-measured").is_none());
        assert!(
            w.find("overview-open-measured")
                .label()
                .unwrap()
                .contains("Check the site")
        );
        assert!(!labels(w).contains("private-reply"));
    })
    .unwrap();
    click(cx, "overview-verify-measured");
    click(cx, "checkin-entry-confirm");
    reply(
        expect_request(&listener, "GET /api/user/self "),
        r#"{"success":true,"data":{"id":7,"check_in_today":true}}"#,
    );
    wait(cx, h, |w| {
        w.try_find("checkin-balance-summary")
            .is_some_and(|n| n.label().unwrap().contains("Today 1/1"))
    });
    assert!(listener.accept().is_err());
    let records = checkin_repo::get_today_records(&db, "measured").unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].id, pending.id);
    assert_eq!(records[0].status, CheckinStatus::AlreadyCheckedIn);
    assert_eq!(records[0].reward, None);
    let inbox = Inbox::read(&db).unwrap();
    assert_eq!(inbox.events.len(), if cookie_only { 4 } else { 3 });
    assert_eq!(inbox.events[0].items[0].result, ResultKind::Already);
    assert_eq!(inbox.events[1].items[0].result, ResultKind::Unconfirmed);
    assert!(!format!("{inbox:?}").contains("private-reply"));
    assert!(notices.try_recv().is_err());
    cx.update_window(h, |_, w, _| w.remove_window()).unwrap();
    owner.shutdown();
}

fn fail(db: &rusqlite::Connection, account: &str, id: &str, code: &str) {
    let mut row = CheckinRecord::failed(
        account.into(),
        "session=secret-value".into(),
        Some(code.into()),
    );
    row.id = id.into();
    checkin_repo::insert_record(db, &row).unwrap();
}

fn change_session(cx: &mut TestAppContext, h: gpui_kit::AnyWindowHandle) {
    wait(cx, h, |w| {
        w.try_find("checkin-save").is_some() && w.try_find("checkin-credential-loading").is_none()
    });
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-input-3", cx);
        w.press("ctrl-a", cx);
        w.input("replacement-secret", cx);
        w.click("checkin-save", cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn recovery_old_job_must_not_authorize_a_newer_failure(cx: &mut TestAppContext) {
    unrelated_job(cx, false);
}

#[gpui_kit::test]
fn recovery_balance_editor_cannot_authorize_a_checkin_attempt(cx: &mut TestAppContext) {
    unrelated_job(cx, true);
}

fn unrelated_job(cx: &mut TestAppContext, balance: bool) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let (listener, db) = job_controls::balance_fixture(root.path());
    let owner = RuntimeOwner::new().unwrap();
    let h = open_services(
        cx,
        services(&owner, root.path()).with_checkin_loopback_fixture(),
        1280.,
        1200.,
    );
    let click = |cx: &mut TestAppContext, id: &str| click_control(cx, h, id);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-all").is_some());
    click(
        cx,
        if balance {
            "checkin-refresh-balances"
        } else {
            "checkin-all"
        },
    );
    click(cx, "checkin-entry-confirm");
    deny_credentials(&listener, "7");
    wait(cx, h, |w| w.try_find("result-edit-measured").is_some());
    fail(&db, "measured", "newer", "cookie_expired");
    db.execute("UPDATE checkin_accounts SET name='Current account'", [])
        .unwrap();
    click(cx, "checkin-read");
    wait(cx, h, |w| {
        w.try_find("result-edit-measured").is_some() && labels(w).contains("Current account")
    });
    click(cx, "result-edit-measured");
    change_session(cx, h);
    // 编辑时整份回执都被隐藏；重读后还要等焦点绑定转到结果行。
    wait(cx, h, |w| {
        w.try_find("checkin-result-measured")
            .is_some_and(|row| row.focused().is_some())
            && w.try_find("result-edit-measured").is_none()
            && w.try_find("checkin-all").is_some()
            && w.try_find("overview-fix-measured").is_some()
    });
    cx.update_window(h, |_, w, cx| {
        assert!(w.try_find("overview-retry-measured").is_none());
        assert!(w.try_find("result-retry-measured").is_none());
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert_eq!(w.find("checkin-result-measured").focused(), Some(true));
        w.remove_window();
    })
    .unwrap();
    assert!(listener.accept().is_err());
    owner.shutdown();
}

#[gpui_kit::test]
fn recovery_masked_edit_returns_focus_to_retry(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let (listener, db) = job_controls::balance_fixture(root.path());
    let id = "session=legacy-cookie-value";
    db.execute("PRAGMA foreign_keys = OFF", []).unwrap();
    db.execute("UPDATE checkin_accounts SET id=?1", [id])
        .unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let h = open_services(
        cx,
        services(&owner, root.path()).with_checkin_loopback_fixture(),
        1280.,
        1200.,
    );
    let click = |cx: &mut TestAppContext, key: &str| click_control(cx, h, key);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-all").is_some());
    click(cx, "checkin-all");
    click(cx, "checkin-entry-confirm");
    deny_credentials(&listener, "7");
    wait(cx, h, |w| w.try_find("masked-result-edit-0").is_some());
    click(cx, "masked-result-edit-0");
    change_session(cx, h);
    let retry = format!("result-retry-{}", account_control_id(id));
    wait(cx, h, |w| w.try_find(retry.clone()).is_some());
    cx.update_window(h, |_, w, cx| {
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert!(!labels(w).contains("legacy-cookie-value"));
        assert_eq!(w.find(retry).focused(), Some(true));
        w.remove_window();
    })
    .unwrap();
    assert!(listener.accept().is_err());
    owner.shutdown();
}

#[gpui_kit::test]
fn recovery_permission_edit_returns_focus_to_account_without_retry(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let (listener, db) = job_controls::balance_fixture(root.path());
    let owner = RuntimeOwner::new().unwrap();
    let h = open_services(
        cx,
        services(&owner, root.path()).with_checkin_loopback_fixture(),
        1280.,
        1200.,
    );
    let click = |cx: &mut TestAppContext, key: &str| click_control(cx, h, key);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-all").is_some());
    click(cx, "checkin-all");
    click(cx, "checkin-entry-confirm");
    deny_credentials(&listener, "7");
    wait(cx, h, |w| w.try_find("overview-fix-measured").is_some());
    db.execute(
        "UPDATE checkin_records SET error_code='wallet_write_denied'",
        [],
    )
    .unwrap();
    click(cx, "checkin-read");
    wait(cx, h, |w| {
        w.try_find("overview-fix-measured")
            .is_some_and(|r| r.label().unwrap().contains("wallet:write"))
    });
    click(cx, "overview-fix-measured");
    change_session(cx, h);
    wait(cx, h, |w| w.try_find("overview-open-measured").is_some());
    cx.update_window(h, |_, w, cx| {
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert!(w.try_find("overview-retry-measured").is_none());
        assert_eq!(w.find("overview-open-measured").focused(), Some(true));
        w.remove_window();
    })
    .unwrap();
    assert!(listener.accept().is_err());
    owner.shutdown();
}

fn deny_credentials(listener: &std::net::TcpListener, user: &str) {
    use std::io::Write;
    let mut request = enrollment_tests::request(
        listener,
        "GET /api/user/self ",
        &format!("new-api-user: {user}"),
    );
    write!(
        request,
        "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
}

#[gpui_kit::test]
fn recovery_signed_failure_cannot_open_replaced_credentials_after_reload(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let (listener, db) = job_controls::balance_fixture(root.path());
    let owner = RuntimeOwner::new().unwrap();
    let h = open_services(
        cx,
        services(&owner, root.path()).with_checkin_loopback_fixture(),
        1280.,
        1100.,
    );
    let click = |cx: &mut TestAppContext, id: &str| click_control(cx, h, id);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-all").is_some());
    click(cx, "checkin-all");
    click(cx, "checkin-entry-confirm");
    deny_credentials(&listener, "7");
    wait(cx, h, |w| {
        w.try_find("result-edit-measured").is_some()
            && w.try_find("overview-fix-measured").is_some()
    });
    let record = checkin_repo::get_today_records(&db, "measured")
        .unwrap()
        .remove(0);
    assert!(record.id.contains('.'));
    let key = account_control_id(&record.id);
    click(cx, "checkin-tab-records");
    wait(cx, h, |w| {
        w.try_find(format!("checkin-record-repair-{key}")).is_some()
    });
    db.execute("UPDATE checkin_accounts SET api_user='8'", [])
        .unwrap();
    click(cx, "checkin-read");
    wait(cx, h, |w| {
        labels(w).contains("Matching records: 1") && w.try_find("result-edit-measured").is_none()
    });
    cx.update_window(h, |_, w, _| {
        assert!(w.try_find(format!("checkin-record-repair-{key}")).is_none());
    })
    .unwrap();
    click(cx, "checkin-tab-overview");
    wait(cx, h, |w| w.try_find("checkin-all").is_some());
    cx.update_window(h, |_, w, _| {
        assert!(w.try_find("overview-fix-measured").is_none());
        assert!(w.try_find("result-edit-measured").is_none());
        assert!(w.try_find("overview-retry-measured").is_none());
        w.remove_window()
    })
    .unwrap();
    assert!(listener.accept().is_err());
    owner.shutdown();
}

#[gpui_kit::test]
fn recovery_keeps_two_repairs_and_retires_each_when_its_attempt_changes(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let (listener, db) = job_controls::balance_fixture(root.path());
    let mut peer = checkin_repo::get_account_by_id(&db, "measured")
        .unwrap()
        .unwrap();
    peer.id = "peer".into();
    peer.api_user = "8".into();
    checkin_repo::insert_account(&db, &peer).unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let svc = services(&owner, root.path()).with_checkin_loopback_fixture();
    let h = open_services(cx, svc.clone(), 1280., 1200.);
    let click = |cx: &mut TestAppContext, id: &str| click_control(cx, h, id);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-all").is_some());
    click(cx, "checkin-all");
    click(cx, "checkin-entry-confirm");
    deny_credentials(&listener, "7");
    deny_credentials(&listener, "8");
    for id in ["measured", "peer"] {
        wait(cx, h, |w| w.try_find(format!("result-edit-{id}")).is_some());
        click(cx, &format!("result-edit-{id}"));
        wait(cx, h, |w| {
            w.try_find("checkin-save").is_some()
                && w.try_find("checkin-credential-loading").is_none()
        });
        cx.update_window(h, |_, w, cx| {
            w.click("checkin-input-3", cx);
            w.press("ctrl-a", cx);
            w.input("replacement-secret", cx);
            w.click("checkin-save", cx);
        })
        .unwrap();
        wait(cx, h, |w| {
            w.try_find(format!("result-retry-{id}")).is_some()
        });
    }
    cx.update_window(h, |_, w, _| {
        for id in ["measured", "peer"] {
            assert!(w.try_find(format!("overview-retry-{id}")).is_some());
            assert!(w.try_find(format!("result-retry-{id}")).is_some());
        }
    })
    .unwrap();
    fail(&db, "measured", "newer", "cookie_expired");
    click(cx, "checkin-read");
    wait(cx, h, |w| {
        w.try_find("overview-retry-peer").is_some()
            && w.try_find("overview-retry-measured").is_none()
    });
    db.execute("DELETE FROM checkin_records WHERE id='newer'", [])
        .unwrap();
    click(cx, "checkin-read");
    wait(cx, h, |w| w.try_find("overview-retry-peer").is_some());
    cx.update_window(h, |_, w, _| {
        assert!(w.try_find("overview-retry-measured").is_none());
        w.remove_window()
    })
    .unwrap();
    assert!(listener.accept().is_err());
    owner.shutdown();
}

#[gpui_kit::test]
fn recovery_history_does_not_retarget_an_editor_after_the_site_changes(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let (listener, db) = job_controls::balance_fixture(root.path());
    fail(&db, "measured", "expired", "cookie_expired");
    let owner = RuntimeOwner::new().unwrap();
    let h = open_services(
        cx,
        services(&owner, root.path()).with_checkin_loopback_fixture(),
        1280.,
        1000.,
    );
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-all").is_some());
    click_control(cx, h, "checkin-tab-records");
    wait(cx, h, |w| {
        w.try_find("checkin-record-repair-expired").is_some()
    });
    db.execute(
        "UPDATE checkin_providers SET base_url='https://changed.invalid'",
        [],
    )
    .unwrap();
    click_control(cx, h, "checkin-record-repair-expired");
    wait(cx, h, |w| {
        w.try_find("checkin-record-unavailable-expired").is_some()
            || w.try_find("checkin-editor").is_some()
    });
    cx.update_window(h, |_, w, _| {
        assert!(w.try_find("checkin-editor").is_none());
        assert!(w.try_find("checkin-record-unavailable-expired").is_some());
        w.remove_window()
    })
    .unwrap();
    assert!(listener.accept().is_err());
    owner.shutdown();
}

#[gpui_kit::test]
fn recovery_overview_retries_only_the_confirmed_transient_failure(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let (listener, db) = job_controls::balance_fixture(root.path());
    let original = checkin_repo::get_account_by_id(&db, "measured")
        .unwrap()
        .unwrap();
    fail(&db, "measured", "first", "temporary");
    for (id, code) in [
        ("denied", "wallet_write_denied"),
        ("unknown", "result_unknown"),
        ("off", "temporary"),
        ("done", "temporary"),
        ("another", "temporary"),
    ] {
        let mut account = original.clone();
        account.id = id.into();
        account.api_user = "8".into();
        account.enabled = id != "off";
        checkin_repo::insert_account(&db, &account).unwrap();
        fail(&db, id, id, code);
    }
    checkin_repo::insert_record(&db, &CheckinRecord::already_checked_in("done".into(), None))
        .unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let h = open_services(
        cx,
        services(&owner, root.path()).with_checkin_loopback_fixture(),
        1280.,
        1200.,
    );
    let click = |cx: &mut TestAppContext, id: &str| click_control(cx, h, id);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("overview-open-measured").is_some());
    cx.update_window(h, |_, w, _| {
        assert!(w.try_find("overview-retry-measured").is_some());
        assert!(w.try_find("overview-verify-unknown").is_some());
        assert!(
            w.try_find("overview-fix-denied")
                .is_some_and(|n| n.label().unwrap().contains("wallet:write"))
        );
        for id in ["denied", "unknown", "off", "done"] {
            assert!(w.try_find(format!("overview-retry-{id}")).is_none());
        }
        assert!(!labels(w).contains("secret-value"));
    })
    .unwrap();
    click(cx, "overview-retry-measured");
    click(cx, "checkin-cancel-delete");
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert_eq!(w.find("overview-retry-measured").focused(), Some(true));
    })
    .unwrap();
    click(cx, "overview-retry-measured");
    cx.update_window(h, |_, w, _| {
        let notice = w.find("checkin-confirmation");
        assert!(notice.label().unwrap().contains("(measured)"));
        assert!(!notice.label().unwrap().contains("(another)"));
    })
    .unwrap();
    assert!(listener.accept().is_err());
    click(cx, "checkin-entry-confirm");
    reply(expect_request(&listener, "GET /api/user/self "), READY);
    reply(expect_request(&listener, "POST /api/user/checkin "), SIGNED);
    reply(expect_request(&listener, "GET /api/user/self "), BALANCE);
    wait(cx, h, |w| {
        w.try_find("overview-retry-another").is_some()
            && w.try_find("overview-retry-measured").is_none()
    });
    let records = checkin_repo::get_today_records(&db, "measured").unwrap();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].status, CheckinStatus::Success);
    assert_eq!(records[1].id, "first");
    assert_eq!(
        checkin_repo::get_today_records(&db, "another")
            .unwrap()
            .len(),
        1
    );
    db.execute(
        "UPDATE checkin_accounts SET enabled=0 WHERE id='another'",
        [],
    )
    .unwrap();
    click(cx, "overview-retry-another");
    click(cx, "checkin-entry-confirm");
    wait(cx, h, |w| {
        w.try_find("overview-open-another")
            .is_some_and(|n| n.label().unwrap().contains("Account disabled"))
    });
    assert_eq!(
        checkin_repo::get_today_records(&db, "another")
            .unwrap()
            .len(),
        1
    );
    assert!(listener.accept().is_err());
    cx.update_window(h, |_, w, _| w.remove_window()).unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn recovery_cookie_challenge_verifies_the_same_site_user_at_each_read(cx: &mut TestAppContext) {
    cookie_review(cx, true);
}

#[gpui_kit::test]
fn recovery_cookie_first_challenge_pins_the_manually_verified_user(cx: &mut TestAppContext) {
    cookie_review(cx, false);
}

fn cookie_review(cx: &mut TestAppContext, post: bool) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let (listener, db) = job_controls::balance_fixture(root.path());
    db.execute("UPDATE checkin_accounts SET api_user=''", [])
        .unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let svc = services(&owner, root.path()).with_checkin_browser(move |url| url == origin);
    let h = open_services(cx, svc, 1280., 1100.);
    let click = |cx: &mut TestAppContext, id: &str| click_control(cx, h, id);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-all").is_some());
    click(cx, "checkin-all");
    click(cx, "checkin-entry-confirm");
    let profile = |body: &str| reply(expect_request(&listener, "GET /api/user/self "), body);
    let challenge = r#"{"success":false,"message":"Turnstile token is empty"}"#;
    if post {
        profile(READY);
        reply(
            expect_request(&listener, "POST /api/user/checkin "),
            challenge,
        );
    } else {
        profile(challenge);
    }
    wait(cx, h, |w| w.try_find("overview-human-measured").is_some());
    click(cx, "overview-human-measured");
    click(cx, "human-open");
    wait(cx, h, |w| w.try_find("human-recheck").is_some());
    let other = r#"{"success":true,"data":{"id":8,"check_in_today":false}}"#;
    if post {
        click(cx, "human-recheck");
        profile(other);
        wait(cx, h, |w| {
            w.try_find("human-retry").is_some() || w.try_find("human-expired").is_some()
        });
        cx.update_window(h, |_, w, _| {
            assert!(w.try_find("human-retry").is_none());
            assert!(w.try_find("human-expired").is_some());
        })
        .unwrap();
    }
    click(cx, "human-recheck");
    profile(READY);
    wait(cx, h, |w| w.try_find("human-retry").is_some());
    if !post {
        click(cx, "human-open");
        wait(cx, h, |w| w.try_find("human-recheck").is_some());
        click(cx, "human-recheck");
        profile(other);
        wait(cx, h, |w| w.try_find("human-expired").is_some());
        click(cx, "human-recheck");
        profile(READY);
        wait(cx, h, |w| w.try_find("human-retry").is_some());
    }
    click(cx, "human-retry");
    click(cx, "checkin-entry-confirm");
    profile(other);
    wait(cx, h, |w| {
        w.try_find("overview-human-measured").is_some()
            && w.try_find("checkin-result-measured")
                .is_some_and(|r| r.label().unwrap().contains("Skipped"))
    });
    assert!(listener.accept().is_err());
    let records = checkin_repo::get_today_records(&db, "measured").unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].error_code.as_deref(), Some("cf_blocked"));
    cx.update_window(h, |_, w, _| w.remove_window()).unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn recovery_history_requires_fresh_manual_verification_and_restores_the_filtered_row(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let (listener, db) = job_controls::balance_fixture(root.path());
    fail(&db, "measured", "older", "temporary");
    fail(&db, "measured", "verify", "cf_blocked");
    let owner = RuntimeOwner::new().unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let service = services(&owner, root.path()).with_checkin_browser(move |url| url == origin);
    let h = open_services(cx, service, 1280., 1000.);
    let click = |cx: &mut TestAppContext, id: &str| click_control(cx, h, id);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-all").is_some());
    click(cx, "checkin-tab-records");
    click(cx, "checkin-filter-failed");
    wait(cx, h, |w| {
        w.try_find("checkin-record-detail-verify").is_some()
    });
    cx.update_window(h, |_, w, _| {
        assert!(w.try_find("checkin-record-retry-older").is_none());
        assert!(w.try_find("checkin-record-human-verify").is_some());
        assert!(!labels(w).contains("secret-value"));
    })
    .unwrap();
    click(cx, "checkin-record-human-verify");
    click(cx, "human-cancel");
    cx.update_window(h, |_, w, cx| {
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert!(labels(w).contains("Matching records: 2"));
        assert_eq!(w.find("checkin-record-human-verify").focused(), Some(true));
    })
    .unwrap();
    click(cx, "checkin-record-human-verify");
    click(cx, "human-open");
    wait(cx, h, |w| w.try_find("human-recheck").is_some());
    assert!(listener.accept().is_err());
    click(cx, "human-recheck");
    reply(
        expect_request(&listener, "GET /api/user/self "),
        r#"{"success":true,"data":{"id":8}}"#,
    );
    wait(cx, h, |w| w.try_find("human-expired").is_some());
    cx.update_window(h, |_, w, _| assert!(w.try_find("human-retry").is_none()))
        .unwrap();
    click(cx, "human-recheck");
    reply(expect_request(&listener, "GET /api/user/self "), READY);
    wait(cx, h, |w| w.try_find("human-retry").is_some());
    click(cx, "human-retry");
    assert!(listener.accept().is_err());
    click(cx, "checkin-entry-confirm");
    reply(
        expect_request(&listener, "GET /api/user/self "),
        r#"{"success":true,"data":{"id":7,"check_in_today":true}}"#,
    );
    reply(expect_request(&listener, "GET /api/user/self "), BALANCE);
    wait(cx, h, |w| {
        w.try_find("checkin-result-measured")
            .is_some_and(|n| n.label().unwrap().contains("Already checked in"))
            && w.try_find("checkin-record-detail-verify").is_some()
    });
    let records = checkin_repo::get_today_records(&db, "measured").unwrap();
    assert_eq!(records.len(), 3);
    assert!(records.iter().all(|r| r.reward.is_none()));
    assert!(listener.accept().is_err());
    cx.update_window(h, |_, w, _| {
        assert!(w.try_find("checkin-record-human-verify").is_none());
        assert!(labels(w).contains("Matching records: 2"));
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn recovery_batch_repairs_one_credential_and_keeps_the_original_attempt(cx: &mut TestAppContext) {
    use std::io::Write;
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let (listener, db) = job_controls::balance_fixture(root.path());
    let mut peer = checkin_repo::get_account_by_id(&db, "measured")
        .unwrap()
        .unwrap();
    peer.id = "peer".into();
    peer.api_user = "8".into();
    checkin_repo::insert_account(&db, &peer).unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let svc = services(&owner, root.path()).with_checkin_loopback_fixture();
    let h = open_services(cx, svc.clone(), 1280., 1200.);
    let click = |cx: &mut TestAppContext, id: &str| click_control(cx, h, id);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-all").is_some());
    click(cx, "checkin-all");
    click(cx, "checkin-entry-confirm");
    for (id, status) in [("7", "401 Unauthorized"), ("8", "503 Unavailable")] {
        let mut stream = enrollment_tests::request(
            &listener,
            "GET /api/user/self ",
            &format!("new-api-user: {id}"),
        );
        write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
    }
    wait(cx, h, |w| w.try_find("result-edit-measured").is_some());
    cx.update_window(h, |_, w, _| {
        assert!(w.try_find("result-retry-measured").is_none());
        assert!(w.try_find("result-retry-peer").is_some());
    })
    .unwrap();
    click(cx, "result-edit-measured");
    wait(cx, h, |w| {
        w.try_find("checkin-save").is_some() && w.try_find("checkin-credential-loading").is_none()
    });
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-input-3", cx);
        w.press("ctrl-a", cx);
        w.input("replacement-secret", cx);
        w.render_frame(cx);
        assert!(!labels(w).contains("replacement-secret"));
        w.click("checkin-save", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("result-retry-measured").is_some());
    cx.update_window(h, |_, w, cx| {
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert_eq!(w.find("result-retry-measured").focused(), Some(true));
    })
    .unwrap();
    click(cx, "result-retry-measured");
    assert!(listener.accept().is_err());
    click(cx, "checkin-entry-confirm");
    for (route, body) in [
        ("GET /api/user/self ", READY),
        ("POST /api/user/checkin ", SIGNED),
        ("GET /api/user/self ", BALANCE),
    ] {
        reply(
            enrollment_tests::request(&listener, route, "cookie: session=replacement-secret"),
            body,
        );
    }
    wait(cx, h, |w| {
        w.try_find("checkin-balance-summary")
            .is_some_and(|n| n.label().unwrap().contains("Today 1/2"))
    });
    let attempts = checkin_repo::get_today_records(&db, "measured").unwrap();
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[1].error_code.as_deref(), Some("cookie_expired"));
    assert_eq!(attempts[0].reward.as_deref(), Some("1 USD"));
    assert_eq!(
        checkin_repo::get_today_records(&db, "peer").unwrap().len(),
        1
    );
    assert_eq!(
        checkin_repo::get_account_by_id(&db, "peer")
            .unwrap()
            .unwrap()
            .cookies_json_encrypted,
        peer.cookies_json_encrypted
    );
    assert!(listener.accept().is_err());
    cx.update_window(h, |_, w, _| {
        let summary = w.find("checkin-balance-summary");
        assert!(summary.label().unwrap().contains("USD 1"));
        assert!(!labels(w).contains("replacement-secret"));
        assert!(
            !format!("{:?}", svc.checkin_operation_state().last_job).contains("replacement-secret")
        );
        w.remove_window()
    })
    .unwrap();
    owner.shutdown();
}
