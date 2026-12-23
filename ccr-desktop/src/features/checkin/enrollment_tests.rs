use super::*;
use ccr_db::models::checkin::CheckinStatus;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};

pub(super) fn expect_request(listener: &TcpListener, expected: &str) -> TcpStream {
    request(listener, expected, "cookie: session=fixture-session")
}
pub(super) fn request(listener: &TcpListener, expected: &str, header: &str) -> TcpStream {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(std::time::Instant::now() < deadline, "Missing {expected}");
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(_) => panic!("Loopback unavailable"),
        }
    };
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut lines = BufReader::new(&stream).lines().map(Result::unwrap);
    assert!(lines.next().unwrap().starts_with(expected));
    assert!(
        lines
            .take_while(|line| !line.is_empty())
            .any(|line| line.eq_ignore_ascii_case(header))
    );
    stream
}

#[gpui_kit::test]
fn human_review_never_submits_and_discards_a_late_response(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let site = CheckinProvider::new("Review".into(), origin.clone());
    let db = catalog_tests::configured(root.path(), &site);
    let key =
        ccr_core::core::LockManager::with_scoped_directory(&root.path().join("locks"), || {
            Ok(ccr_checkin::CryptoManager::new(&root.path().join("checkin-crypto")).unwrap())
        })
        .unwrap();
    let encrypted = key.encrypt(r#"{"session":"fixture-session"}"#).unwrap();
    let account = CheckinAccount::new(site.id.clone(), "Account".into(), encrypted, "7".into());
    checkin_repo::insert_account(&db, &account).unwrap();
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let calls = seen.clone();
    let services = services(&owner, root.path()).with_checkin_browser(move |url| {
        let mut calls = calls.lock().unwrap();
        calls.push(url.to_owned());
        calls.len() != 1
    });
    let h = open_services(cx, services, 1280., 1000.);
    let click = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(h, |_, w, cx| {
            w.render_frame(cx);
            w.click(id, cx);
            w.render_frame(cx);
        })
        .unwrap()
    };
    click(cx, "nav-checkin");
    enter_accounts(cx, h);
    wait(cx, h, |w| w.try_find("checkin-account-0").is_some());
    click(cx, "checkin-account-0");
    click(cx, "human-review");
    assert!(
        cx.update_window(h, |_, w, _| labels(w).contains(&origin))
            .unwrap()
    );
    click(cx, "human-cancel");
    assert!(seen.lock().unwrap().is_empty());
    click(cx, "human-review");
    click(cx, "human-open");
    wait(cx, h, |w| w.try_find("human-launch-failed").is_some());
    click(cx, "human-open");
    wait(cx, h, |w| w.try_find("human-recheck").is_some());
    assert_eq!(*seen.lock().unwrap(), [origin.clone(), origin]);
    assert!(listener.accept().is_err());
    cx.executor().advance_clock(Duration::from_secs(600));
    wait(cx, h, |w| w.try_find("human-expired").is_some());
    cx.update_window(h, |_, w, _| assert!(w.try_find("human-recheck").is_none()))
        .unwrap();
    assert!(listener.accept().is_err());
    click(cx, "human-open");
    wait(cx, h, |w| w.try_find("human-recheck").is_some());
    for (response, notice) in [
        ("<!DOCTYPE html> Just a moment", "human-challenge"),
        (
            r#"{"success":true,"message":"Turnstile token is empty","data":{"id":7}}"#,
            "human-challenge",
        ),
        (
            r#"{"success":false,"message":"Turnstile verification failed, please refresh and try again!"}"#,
            "human-challenge",
        ),
        (r#"{"success":false,"message":"expired"}"#, "human-expired"),
        (
            r#"{"success":true,"data":{"id":7,"nickname":"turnstile"}}"#,
            "human-identity",
        ),
    ] {
        click(cx, "human-recheck");
        reply(expect_request(&listener, "GET /api/user/self "), response);
        wait(cx, h, |w| w.try_find(notice).is_some());
    }
    click(cx, "human-recheck");
    let late = expect_request(&listener, "GET /api/user/self ");
    db.execute("UPDATE checkin_accounts SET api_user='9'", [])
        .unwrap();
    reply(late, r#"{"success":true,"data":{"id":7}}"#);
    wait(cx, h, |w| w.try_find("human-stale").is_some());
    click(cx, "human-cancel");
    cx.update_window(h, |_, w, cx| {
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert_eq!(w.find("human-review").focused(), Some(true));
    })
    .unwrap();
    assert!(listener.accept().is_err());
    assert!(
        checkin_repo::get_records_by_account(&db, &account.id, 5)
            .unwrap()
            .is_empty()
    );
    owner.shutdown();
}

#[gpui_kit::test]
fn saved_identity_checks_the_deadline_even_before_the_timer_runs(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let site = CheckinProvider::new("Review".into(), origin.clone());
    let db = catalog_tests::configured(root.path(), &site);
    let key =
        ccr_core::core::LockManager::with_scoped_directory(&root.path().join("locks"), || {
            Ok(ccr_checkin::CryptoManager::new(&root.path().join("checkin-crypto")).unwrap())
        })
        .unwrap();
    let encrypted = key.encrypt(r#"{"session":"fixture-session"}"#).unwrap();
    let account = CheckinAccount::new(site.id.clone(), "Account".into(), encrypted, "7".into());
    checkin_repo::insert_account(&db, &account).unwrap();
    let services = services(&owner, root.path()).with_checkin_browser(move |url| url == origin);
    let (h, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        theme::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |w, cx| {
            cx.new(|cx| {
                let mut view = CheckinView::new(services, w, cx);
                view.refresh(cx);
                view
            })
        })
        .unwrap()
    });
    let click = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(h, |_, w, cx| {
            w.render_frame(cx);
            w.click(id, cx);
            w.render_frame(cx);
        })
        .unwrap()
    };
    enter_accounts(cx, h);
    wait(cx, h, |w| w.try_find("checkin-account-0").is_some());
    click(cx, "checkin-account-0");
    click(cx, "human-review");
    click(cx, "human-open");
    wait(cx, h, |w| w.try_find("human-recheck").is_some());
    let version = || {
        db.query_row("PRAGMA data_version", [], |row| row.get::<_, i64>(0))
            .unwrap()
    };
    let before = version();
    for late in [false, true] {
        click(cx, "human-recheck");
        let stream = expect_request(&listener, "GET /api/user/self ");
        // 只推进回执所见的单调时间，模拟界面尚未调度超时回调。
        if late {
            assert!(cx.update(|cx| {
                view.update(cx, |view, _| view.set_review_elapsed(human::REVIEW_LIMIT))
            }));
        }
        reply(stream, r#"{"success":true,"data":{"id":7}}"#);
        wait(cx, h, |w| w.try_find("human-wait").is_none());
        cx.update_window(h, |_, w, _| {
            assert_eq!(w.try_find("human-identity").is_some(), !late);
            assert_eq!(w.try_find("human-expired").is_some(), late);
            assert_eq!(w.try_find("human-recheck").is_some(), !late);
        })
        .unwrap();
        assert_eq!(version(), before);
        assert!(listener.accept().is_err());
    }
    owner.shutdown();
}

#[gpui_kit::test]
fn new_api_enrollment_drops_a_recheck_started_at_nine_minutes_fifty_nine_seconds(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let site = CheckinProvider::new("Fixture".into(), origin.clone());
    let db = catalog_tests::configured(root.path(), &site);
    let services = services(&owner, root.path()).with_checkin_browser(move |url| url == origin);
    let h = open_services(cx, services, 1280., 1000.);
    let click = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(h, |_, w, cx| {
            w.render_frame(cx);
            w.click(id, cx);
            w.render_frame(cx);
        })
        .unwrap()
    };
    click(cx, "nav-checkin");
    wait(cx, h, |w| w.try_find("checkin-new-account").is_some());
    click(cx, "checkin-tab-providers");
    click(cx, "checkin-provider-add-0");
    click(cx, "enroll-token");
    let token = format!("nap_{}", "a".repeat(43));
    cx.update_window(h, |_, w, cx| {
        w.input("Fixture account", cx);
        w.press("tab", cx);
        w.input(&token, cx);
        w.press("tab", cx);
        w.input("123456", cx);
    })
    .unwrap();
    let profile = || {
        request(
            &listener,
            "GET /api/user/self ",
            &format!("authorization: Bearer {token}"),
        )
    };
    for body in [
        r#"{"success":false,"message":"Turnstile verification required"}"#,
        r#"{"success":true,"message":"Turnstile token is empty","data":{"id":123456}}"#,
    ] {
        click(cx, "enroll-test");
        reply(profile(), body);
        wait(cx, h, |w| {
            w.try_find("enroll-failed").is_some() || w.try_find("enroll-verified").is_some()
        });
        cx.update_window(h, |_, w, _| {
            assert!(w.try_find("human-enroll").is_some());
            assert!(w.try_find("checkin-save").is_none());
        })
        .unwrap();
    }
    click(cx, "human-enroll");
    click(cx, "human-open");
    wait(cx, h, |w| w.try_find("human-recheck").is_some());
    cx.executor().advance_clock(Duration::from_secs(599));
    click(cx, "human-recheck");
    let mut late = profile();
    cx.executor().advance_clock(Duration::from_secs(2));
    let body = r#"{"success":true,"data":{"id":123456}}"#;
    let _ = write!(
        late,
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    wait(cx, h, |w| {
        w.try_find("enroll-failed").is_some() || w.try_find("enroll-verified").is_some()
    });
    cx.update_window(h, |_, w, _| {
        assert!(w.try_find("enroll-verified").is_none());
        assert!(w.try_find("checkin-save").is_none());
        assert!(labels(w).contains("timed out"));
    })
    .unwrap();
    assert!(checkin_repo::get_all_accounts(&db).unwrap().is_empty());
    click(cx, "enroll-test");
    reply(profile(), body);
    wait(cx, h, |w| w.try_find("enroll-verified").is_some());
    owner.shutdown();
}

#[gpui_kit::test]
fn new_api_personal_token_stays_masked_and_separate_through_repair(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let site = CheckinProvider::new(
        "Fixture".into(),
        format!("http://{}", listener.local_addr().unwrap()),
    );
    let db = catalog_tests::configured(root.path(), &site);
    let services = services(&owner, root.path()).with_checkin_loopback_fixture();
    let h = open_services(cx, services.clone(), 1280., 1000.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-new-account").is_some());
    let token = format!("nap_{}", "z".repeat(43));
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-tab-providers", cx);
        w.render_frame(cx);
        w.click("checkin-provider-add-0", cx);
        w.render_frame(cx);
        w.click("enroll-token", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-advanced-cookies").is_none());
        w.input("Fixture account", cx);
        w.press("tab", cx);
        w.input(&token, cx);
        w.press("tab", cx);
        w.input("123456", cx);
        assert!(listener.accept().is_err());
        w.click("enroll-test", cx);
    })
    .unwrap();
    reply(
        request(
            &listener,
            "GET /api/user/self ",
            &format!("authorization: Bearer {token}"),
        ),
        r#"{"success":false,"message":"private-reply"}"#,
    );
    wait(cx, h, |w| w.try_find("enroll-failed").is_some());
    cx.update_window(h, |_, w, cx| {
        let visible = labels(w);
        assert!(visible.contains("Check the provider's response"));
        assert!(!visible.contains("private-reply"));
        w.click("enroll-test", cx)
    })
    .unwrap();
    reply(
        request(
            &listener,
            "GET /api/user/self ",
            &format!("authorization: Bearer {token}"),
        ),
        r#"{"success":true,"data":{"id":123456}}"#,
    );
    wait(cx, h, |w| w.try_find("enroll-verified").is_some());
    assert!(!root.path().join("checkin-crypto").exists());
    cx.update_window(h, |_, w, cx| {
        let visible = labels(w);
        assert!(visible.contains("••56"));
        assert!(!visible.contains(&token));
        assert!(visible.contains("wallet:write"));
        w.click("checkin-save", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-detail").is_some());
    let account = || checkin_repo::get_all_accounts(&db).unwrap().pop().unwrap();
    let saved = account();
    assert!(ccr_checkin::access::uses_token(&saved));
    assert!(listener.accept().is_err());
    cx.update_window(h, |_, w, cx| {
        w.click("enroll-first-checkin", cx);
        w.render_frame(cx);
        w.click("checkin-entry-confirm", cx);
    })
    .unwrap();
    let header = format!("authorization: Bearer {token}");
    reply(
        request(&listener, "GET /api/user/self ", &header),
        r#"{"success":true,"data":{"id":123456}}"#,
    );
    let mut wallet = request(&listener, "GET /api/user/checkin ", &header);
    let body = r#"{"success":false,"code":"ACCESS_TOKEN_SCOPE_DENIED","message":"private-reply"}"#;
    write!(wallet,"HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body).unwrap();
    // 任务结果先于后台刷新返回，等待账户详情重新挂载后才能编辑。
    wait(cx, h, |w| {
        labels(w).contains("wallet:read") && w.try_find(("checkin-edit-account", 0usize)).is_some()
    });
    cx.update_window(h, |_, w, _| {
        let visible = labels(w);
        assert!(!visible.contains("Credentials expired"));
        for value in ["123456", "private-reply", token.as_str()] {
            assert!(!visible.contains(value));
        }
    })
    .unwrap();
    assert!(listener.accept().is_err());
    let records = checkin_repo::get_records_by_account(&db, &saved.id, 2).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].error_code.as_deref(), Some("wallet_read_denied"));
    cx.update_window(h, |_, w, cx| w.click(("checkin-edit-account", 0usize), cx))
        .unwrap();
    wait(cx, h, |w| {
        w.try_find("checkin-save").is_some() && w.try_find("checkin-credential-loading").is_none()
    });
    cx.update_window(h, |_, w, cx| {
        assert!(!labels(w).contains(&token));
        assert!(w.try_find("checkin-advanced-cookies").is_none());
        w.click("checkin-save", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-detail").is_some());
    assert_eq!(
        account().cookies_json_encrypted,
        saved.cookies_json_encrypted
    );
    let replacement = format!("nap_{}", "b".repeat(43));
    wait(cx, h, |w| {
        w.try_find(("checkin-edit-account", 0usize)).is_some()
    });
    cx.update_window(h, |_, w, cx| w.click(("checkin-edit-account", 0usize), cx))
        .unwrap();
    wait(cx, h, |w| {
        w.try_find("checkin-save").is_some() && w.try_find("checkin-credential-loading").is_none()
    });
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.press("tab", cx);
        w.input(&replacement, cx);
        w.click("checkin-save", cx);
    })
    .unwrap();
    let replace = || {
        request(
            &listener,
            "GET /api/user/self ",
            &format!("authorization: Bearer {replacement}"),
        )
    };
    reply(replace(), r#"{"success":true,"data":{"id":999}}"#);
    wait(cx, h, |w| labels(w).contains("nap_ personal token"));
    assert_eq!(
        account().cookies_json_encrypted,
        saved.cookies_json_encrypted
    );
    cx.update_window(h, |_, w, cx| w.click("checkin-save", cx))
        .unwrap();
    reply(replace(), r#"{"success":true,"data":{"id":123456}}"#);
    wait(cx, h, |w| {
        w.try_find("checkin-editor").is_none() && w.try_find("checkin-detail").is_some()
    });
    assert_ne!(
        account().cookies_json_encrypted,
        saved.cookies_json_encrypted
    );
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-forget-token", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-confirmation").is_some());
        w.click("checkin-entry-confirm", cx);
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("checkin-detail").is_some() && !account().enabled
    });
    assert_ne!(
        account().cookies_json_encrypted,
        saved.cookies_json_encrypted
    );
    assert!(listener.accept().is_err());
    owner.shutdown();
}

pub(super) fn reply(mut socket: TcpStream, body: &str) {
    write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
}

#[gpui_kit::test]
fn existing_accounts_can_start_and_cancel_enrollment_from_the_default_overview(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute(
        "UPDATE checkin_providers SET base_url='https://example.invalid'",
        [],
    )
    .unwrap();
    let h = open(cx, &owner, root.path());
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("overview-open-measured").is_some());
    enter_accounts(cx, h);
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-new-account", cx);
        w.render_frame(cx);
        w.click(("checkin-provider-choice", 0usize), cx);
        w.render_frame(cx);
        w.click("enroll-cookie", cx);
        w.render_frame(cx);
        assert!(
            w.find("checkin-enrollment-target")
                .label()
                .unwrap()
                .contains("https://example.invalid")
        );
        w.input("Another account", cx);
        w.press("tab", cx);
        w.input("fixture-session", cx);
        w.click("checkin-cancel-edit", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-new-account").is_some());
        assert!(w.try_find("checkin-editor").is_none());
        w.remove_window();
    })
    .unwrap();
    assert_eq!(checkin_repo::get_all_accounts(&db).unwrap().len(), 2);
    assert!(!root.path().join("checkin-crypto").exists());
    owner.shutdown();
}

#[gpui_kit::test]
fn first_checkin_requires_separate_confirmation_and_records_success(cx: &mut TestAppContext) {
    first_checkin(
        cx,
        FirstReply::Submitted(r#"{"success":true,"data":{"reward":"+3"}}"#),
        CheckinStatus::Success,
        "enroll-checked",
        "Account saved. First check-in succeeded.",
    );
}

#[gpui_kit::test]
fn failed_first_checkin_retains_one_saved_account(cx: &mut TestAppContext) {
    first_checkin(
        cx,
        FirstReply::Submitted(r#"{"success":false,"message":"Unauthorized"}"#),
        CheckinStatus::Failed,
        "enroll-checkin-failed",
        "Account saved. First check-in failed.",
    );
}

#[gpui_kit::test]
fn pending_first_checkin_verifies_with_get_and_never_posts_twice(cx: &mut TestAppContext) {
    first_checkin(
        cx,
        FirstReply::Pending,
        CheckinStatus::Failed,
        "enroll-checkin-pending",
        "Account saved. The first request could not confirm check-in.",
    );
}

#[gpui_kit::test]
fn pending_first_checkin_confirmed_by_get_clears_the_verification_prompt(cx: &mut TestAppContext) {
    first_checkin(
        cx,
        FirstReply::PendingThenConfirmed,
        CheckinStatus::Failed,
        "enroll-checkin-pending",
        "Account saved. The first request could not confirm check-in.",
    );
}

#[gpui_kit::test]
fn first_precheck_needs_no_post_and_keeps_the_result_historical(cx: &mut TestAppContext) {
    first_checkin(
        cx,
        FirstReply::AlreadyCheckedIn,
        CheckinStatus::AlreadyCheckedIn,
        "enroll-checked",
        "Account saved. Already checked in at the time of the first request.",
    );
}

fn save_unverified_account(
    cx: &mut TestAppContext,
    owner: &RuntimeOwner,
    root: &std::path::Path,
) -> (Services, rusqlite::Connection, gpui_kit::AnyWindowHandle) {
    cx.executor().allow_parking();
    let db = catalog_tests::configured(
        root,
        &CheckinProvider::new("Fixture".into(), "https://example.invalid".into()),
    );
    let services = services(owner, root);
    let h = open_services(cx, services.clone(), 1280., 800.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-new-account").is_some());
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-tab-providers", cx);
        w.render_frame(cx);
        w.click("checkin-provider-add-0", cx);
        w.render_frame(cx);
        w.click("enroll-cookie", cx);
        w.render_frame(cx);
        w.input("Local account", cx);
        w.press("tab", cx);
        w.input("fixture-session", cx);
        w.click("enroll-skip", cx);
        w.render_frame(cx);
        w.click("checkin-save", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("enroll-first-checkin").is_some());
    (services, db, h)
}

#[gpui_kit::test]
fn blocked_first_checkin_is_not_run_and_leaves_no_attempt(cx: &mut TestAppContext) {
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let (_services, db, h) = save_unverified_account(cx, &owner, root.path());
    cx.update_window(h, |_, w, cx| {
        w.click("enroll-first-checkin", cx);
        w.render_frame(cx);
        w.click("checkin-entry-confirm", cx);
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("enroll-checkin-failed").is_some()
            || w.try_find("enroll-checkin-not-run").is_some()
    });
    cx.update_window(h, |_, w, _| {
        assert!(w.try_find("enroll-checkin-failed").is_none());
        assert!(labels(w).contains("Account saved. First check-in did not run."));
        assert!(labels(w).contains("Not run · Local account"));
        w.remove_window();
    })
    .unwrap();
    let accounts = checkin_repo::get_all_accounts(&db).unwrap();
    assert_eq!(accounts.len(), 1);
    assert!(
        checkin_repo::get_records_by_account(&db, &accounts[0].id, 1)
            .unwrap()
            .is_empty()
    );
    owner.shutdown();
}

#[gpui_kit::test]
fn unknown_first_checkin_is_pending_and_does_not_offer_a_retry(cx: &mut TestAppContext) {
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let (services, db, h) = save_unverified_account(cx, &owner, root.path());
    let account = checkin_repo::get_all_accounts(&db).unwrap().remove(0);
    let pending = ccr_db::models::checkin::CheckinRecord::failed(
        account.id.clone(),
        "Unconfirmed".into(),
        Some("result_unknown".into()),
    );
    checkin_repo::insert_record(&db, &pending).unwrap();
    services.publish_pending_checkin_for_test(&account.id);
    wait(cx, h, |w| {
        w.try_find("enroll-checkin-failed").is_some()
            || w.try_find("enroll-checkin-pending").is_some()
    });
    cx.update_window(h, |_, w, _| {
        assert!(labels(w).contains("The first request could not confirm check-in."));
        assert_eq!(w.find("checkin-execute").label(), Some("Verify status"));
        assert!(!labels(w).contains("Failed · Local account"));
        assert!(w.try_find("enroll-checkin-failed").is_none());
        assert!(w.try_find("enroll-first-checkin").is_none());
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

enum FirstReply {
    Submitted(&'static str),
    Pending,
    PendingThenConfirmed,
    AlreadyCheckedIn,
}

fn first_checkin(
    cx: &mut TestAppContext,
    response: FirstReply,
    status: CheckinStatus,
    control: &'static str,
    message: &str,
) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let site = CheckinProvider::new(
        "Fixture".into(),
        format!("http://{}", listener.local_addr().unwrap()),
    );
    let db = catalog_tests::configured(root.path(), &site);
    let services = services(&owner, root.path()).with_checkin_loopback_fixture();
    // 让展开的任务回执把核实按钮推到首屏下方，覆盖滚动后再确认的路径。
    let h = open_services(cx, services.clone(), 1280., 960.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-new-account").is_some());
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-tab-providers", cx);
        w.render_frame(cx);
        w.click("checkin-provider-add-0", cx);
        w.render_frame(cx);
        w.click("enroll-cookie", cx);
        w.render_frame(cx);
        w.input("Local account", cx);
        w.press("tab", cx);
        w.input("fixture-session", cx);
        w.press("tab", cx);
        w.input("123456", cx);
        assert!(listener.accept().is_err());
        w.click("enroll-test", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-save").is_none());
    })
    .unwrap();
    reply(
        expect_request(&listener, "GET /api/user/self "),
        r#"{"success":true,"data":{"id":123456,"name":"private-reply"}}"#,
    );
    wait(cx, h, |w| w.try_find("enroll-verified").is_some());
    assert!(listener.accept().is_err());
    assert!(checkin_repo::get_all_accounts(&db).unwrap().is_empty());
    assert!(!root.path().join("checkin-crypto").exists());
    cx.update_window(h, |_, w, cx| {
        let visible = labels(w);
        assert!(visible.contains("••56"));
        for secret in ["fixture-session", "123456", "private-reply"] {
            assert!(!visible.contains(secret));
        }
        w.click("checkin-save", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-detail").is_some());
    assert_eq!(checkin_repo::get_all_accounts(&db).unwrap().len(), 1);
    assert!(listener.accept().is_err());
    cx.update_window(h, |_, w, cx| {
        assert!(labels(w).contains("Account saved. Identity verified."));
        assert!(w.try_find("checkin-execute").is_none());
        w.click("enroll-first-checkin", cx);
        w.render_frame(cx);
        assert!(listener.accept().is_err());
        assert!(
            w.find("checkin-confirmation")
                .label()
                .unwrap()
                .contains("Local account")
        );
        w.click("checkin-entry-confirm", cx);
    })
    .unwrap();
    let probe = expect_request(&listener, "GET /api/user/self ");
    const READY: &str = r#"{"success":true,"data":{"id":123456,"is_checked_in":false}}"#;
    const SIGNED: &str = r#"{"success":true,"data":{"id":123456,"is_checked_in":true}}"#;
    match response {
        FirstReply::AlreadyCheckedIn => reply(probe, SIGNED),
        FirstReply::Submitted(body) => {
            reply(probe, READY);
            reply(expect_request(&listener, "POST /api/user/checkin "), body);
        }
        FirstReply::Pending | FirstReply::PendingThenConfirmed => {
            reply(probe, READY);
            reply(
                expect_request(&listener, "POST /api/user/checkin "),
                r#"{"code":200,"status":"pending"}"#,
            );
            reply(expect_request(&listener, "GET /api/user/self "), READY);
        }
    }
    if matches!(
        status,
        CheckinStatus::Success | CheckinStatus::AlreadyCheckedIn
    ) {
        reply(
            expect_request(&listener, "GET /api/user/self "),
            r#"{"success":true,"data":{"id":123456,"balance":15}}"#,
        );
    }
    wait(cx, h, |w| w.try_find(control).is_some());
    let accounts = checkin_repo::get_all_accounts(&db).unwrap();
    assert_eq!(accounts.len(), 1);
    let records = checkin_repo::get_records_by_account(&db, &accounts[0].id, 2).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].status, status);
    let balance = checkin_repo::get_latest_balance(&db, &accounts[0].id).unwrap();
    if matches!(
        status,
        CheckinStatus::Success | CheckinStatus::AlreadyCheckedIn
    ) {
        assert_eq!(balance.unwrap().remaining_quota, 15.);
    } else {
        assert!(balance.is_none());
    }
    let confirmed = matches!(response, FirstReply::PendingThenConfirmed);
    if matches!(
        response,
        FirstReply::Pending | FirstReply::PendingThenConfirmed
    ) {
        assert_eq!(records[0].error_code.as_deref(), Some("result_unknown"));
        wait(cx, h, |w| {
            !services.checkin_operation_state().busy
                && w.try_find("checkin-execute").is_some_and(|button| {
                    button.disabled() != Some(true) && button.label() == Some("Verify status")
                })
        });
        cx.update_window(h, |_, w, _| {
            assert!(labels(w).contains(message));
            assert!(w.try_find("enroll-first-checkin").is_none());
            assert!(w.try_find("enroll-checkin-failed").is_none());
            assert!(labels(w).contains("Needs confirmation · Local account"));
        })
        .unwrap();
        history_tests::click_control(cx, h, "checkin-execute");
        wait(cx, h, |w| {
            w.try_find("checkin-confirmation").is_some()
                && w.try_find("checkin-entry-confirm")
                    .is_some_and(|button| button.visible() && button.disabled() != Some(true))
        });
        cx.update_window(h, |_, w, cx| {
            assert!(
                w.find("checkin-confirmation")
                    .label()
                    .unwrap()
                    .contains("Verify status")
            );
            assert!(listener.accept().is_err());
            w.click("checkin-entry-confirm", cx);
        })
        .unwrap();
        reply(
            expect_request(&listener, "GET /api/user/self "),
            if confirmed { SIGNED } else { READY },
        );
        wait(cx, h, |w| {
            assert!(
                listener.accept().is_err(),
                "Verification must not issue a second POST or a balance request"
            );
            !services.checkin_operation_state().busy
                && w.try_find("checkin-execute").is_some_and(|button| {
                    button.disabled() != Some(true)
                        && button.label()
                            == Some(if confirmed {
                                "Check in now"
                            } else {
                                "Verify status"
                            })
                })
        });
        let after = checkin_repo::get_records_by_account(&db, &accounts[0].id, 2).unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].id, records[0].id);
        assert_eq!(after[0].checked_in_at, records[0].checked_in_at);
        assert!(
            checkin_repo::get_latest_balance(&db, &accounts[0].id)
                .unwrap()
                .is_none()
        );
        if confirmed {
            assert_eq!(after[0].status, CheckinStatus::AlreadyCheckedIn);
            assert!(after[0].error_code.is_none());
        } else {
            assert_eq!(after[0].error_code.as_deref(), Some("result_unknown"));
        }
    }
    assert!(listener.accept().is_err());
    cx.update_window(h, |_, w, _| {
        if confirmed {
            assert!(w.try_find("enroll-checkin-pending").is_none());
            let visible = labels(w);
            assert_eq!(w.find("enroll-checkin-history").label(), Some(message));
            assert!(!visible.contains("Verify the result"));
            assert!(!visible.contains("Verification only reads"));
            assert!(!visible.contains("Verify status"));
            assert!(!visible.contains("Needs confirmation"));
            assert!(!visible.contains("result_unknown"));
        } else {
            assert!(labels(w).contains(message));
        }
        if confirmed || status == CheckinStatus::AlreadyCheckedIn {
            let item = w.find(format!("checkin-result-{}", accounts[0].id));
            let label = item.label().unwrap();
            assert!(label.contains("Already checked in"));
            assert!(
                !label.contains("today") && !label.contains("今日"),
                "{label}"
            );
        }
        assert!(w.try_find("enroll-first-checkin").is_none());
        assert!(w.try_find("checkin-save").is_none());
        assert!(!labels(w).contains("fixture-session"));
    })
    .unwrap();
    cx.update_window(h, |_, w, _| w.remove_window()).unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn enrollment_discards_late_results_and_invalidates_verified_identity_after_a_site_change(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let site = CheckinProvider::new(
        "Fixture".into(),
        format!("http://{}", listener.local_addr().unwrap()),
    );
    let db = catalog_tests::configured(root.path(), &site);
    let (h, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        crate::theme::init(cx);
        let options = gpui_kit::WindowOptions {
            window_bounds: Some(gpui_kit::WindowBounds::Windowed(
                gpui_kit::Bounds::centered(None, gpui_kit::size(px(1280.), px(800.)), cx),
            )),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| {
                CheckinView::new(
                    services(&owner, root.path()).with_checkin_loopback_fixture(),
                    window,
                    cx,
                )
            })
        })
        .unwrap()
    });
    cx.update(|cx| view.update(cx, |this, cx| this.refresh(cx)));
    wait(cx, h, |w| w.try_find("checkin-new-account").is_some());
    let begin = |cx: &mut TestAppContext| {
        cx.update_window(h, |_, w, cx| {
            w.click("checkin-new-account", cx);
            w.render_frame(cx);
            w.click(("checkin-provider-choice", 0usize), cx);
            w.render_frame(cx);
            w.click("enroll-cookie", cx);
            w.render_frame(cx);
            w.input("Draft", cx);
            w.press("tab", cx);
            w.input("fixture-session", cx);
            w.click("enroll-test", cx);
            w.render_frame(cx);
        })
        .unwrap()
    };
    begin(cx);
    let mut first = expect_request(&listener, "GET /api/user/self ");
    cx.update_window(h, |_, w, cx| {
        assert!(w.try_find("enroll-testing").is_some());
        w.click("checkin-cancel-edit", cx);
        w.render_frame(cx);
    })
    .unwrap();
    begin(cx);
    let second = expect_request(&listener, "GET /api/user/self ");
    let _ = first.write_all(
        b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{\"success\":true,\"data\":{\"id\":123456}}",
    );
    drop(first);
    reply(second, r#"{"success":true,"data":{"id":123499}}"#);
    wait(cx, h, |w| w.try_find("enroll-verified").is_some());
    cx.update_window(h, |_, w, cx| {
        assert!(labels(w).contains("••99"));
        assert!(!labels(w).contains("••56"));
        let dialog_bounds = w.find("checkin-modal-dialog").bounds();
        let bg_reload_bounds = w.find("checkin-read").bounds();
        assert!(
            !dialog_bounds.contains(&bg_reload_bounds.center()),
            "modal header must not contain global reload button"
        );
        db.execute("UPDATE checkin_providers SET user_info_path='/changed'", [])
            .unwrap();
        view.update(cx, |this, cx| this.refresh(cx));
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("checkin-status").is_none() && labels(w).contains("Review the targets again")
    });
    cx.update_window(h, |_, w, _| {
        assert!(w.try_find("enroll-verified").is_none());
        assert!(
            w.try_find("checkin-save")
                .is_none_or(|s| s.disabled() == Some(true))
        );
        w.remove_window();
    })
    .unwrap();
    assert!(listener.accept().is_err());
    assert!(checkin_repo::get_all_accounts(&db).unwrap().is_empty());
    assert!(!root.path().join("checkin-crypto").exists());
    owner.shutdown();
}

#[gpui_kit::test]
fn enrollment_auth_failure_timeout_correction_and_concurrent_deletion_keep_the_draft_private(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let site = CheckinProvider::new(
        "Fixture".into(),
        format!("http://{}", listener.local_addr().unwrap()),
    );
    let db = catalog_tests::configured(root.path(), &site);
    let h = open_services(
        cx,
        services(&owner, root.path()).with_checkin_loopback_fixture(),
        1280.,
        800.,
    );
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-new-account").is_some());
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-new-account", cx);
        w.render_frame(cx);
        w.click(("checkin-provider-choice", 0usize), cx);
        w.render_frame(cx);
        w.click("enroll-cookie", cx);
        w.render_frame(cx);
        w.input("Draft", cx);
        w.press("tab", cx);
        w.input("fixture-session", cx);
        w.click("enroll-test", cx);
    })
    .unwrap();
    reply(
        expect_request(&listener, "GET /api/user/self "),
        r#"{"success":true,"message":"Turnstile token is empty","data":{"id":123456}}"#,
    );
    wait(cx, h, |w| {
        w.try_find("enroll-failed").is_some() || w.try_find("enroll-verified").is_some()
    });
    cx.update_window(h, |_, w, cx| {
        assert!(w.try_find("human-enroll").is_some());
        assert!(w.try_find("checkin-save").is_none());
        w.click("enroll-test", cx);
        w.render_frame(cx);
    })
    .unwrap();
    for status in ["429 Too Many Requests", "503 Service Unavailable"] {
        let mut socket = expect_request(&listener, "GET /api/user/self ");
        write!(
            socket,
            "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        wait(cx, h, |w| w.try_find("enroll-failed").is_some());
        cx.update_window(h, |_, w, cx| {
            let message = w.find("enroll-failed");
            assert!(message.label().unwrap().contains("temporarily unavailable"));
            assert!(!labels(w).contains("Check the cookies"));
            assert!(w.try_find("checkin-save").is_none());
            w.click("enroll-test", cx);
            w.render_frame(cx);
        })
        .unwrap();
    }
    for body in [
        r#"{"success":true,"message":"Unauthorized","data":{"id":123456}}"#,
        r#"{"success":true,"data":{"id":123456,"msg":"Permission denied"}}"#,
    ] {
        reply(expect_request(&listener, "GET /api/user/self "), body);
        wait(cx, h, |w| {
            w.try_find("enroll-failed").is_some() || w.try_find("enroll-verified").is_some()
        });
        cx.update_window(h, |_, w, cx| {
            assert!(
                w.try_find("enroll-verified").is_none(),
                "Business denial verified"
            );
            assert!(w.try_find("checkin-save").is_none());
            assert!(checkin_repo::get_all_accounts(&db).unwrap().is_empty());
            assert!(!root.path().join("checkin-crypto").exists());
            w.click("enroll-test", cx);
            w.render_frame(cx);
        })
        .unwrap();
    }
    let mut denied = expect_request(&listener, "GET /api/user/self ");
    denied.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 15\r\nConnection: close\r\n\r\nfixture-session").unwrap();
    wait(cx, h, |w| labels(w).contains("Could not verify this user"));
    cx.update_window(h, |_, w, cx| {
        assert!(!labels(w).contains("fixture-session"));
        assert!(w.try_find("checkin-save").is_none());
        w.click("enroll-test", cx);
    })
    .unwrap();
    let held = expect_request(&listener, "GET /api/user/self ");
    wait(cx, h, |w| labels(w).contains("timed out"));
    drop(held);
    cx.update_window(h, |_, w, cx| {
        w.click("enroll-test", cx);
    })
    .unwrap();
    reply(
        expect_request(&listener, "GET /api/user/self "),
        r#"{"success":true,"data":{"id":123456}}"#,
    );
    wait(cx, h, |w| w.try_find("enroll-verified").is_some());
    cx.update_window(h, |_, w, cx| {
        w.click("enroll-back", cx);
        w.render_frame(cx);
        w.click("checkin-input-2", cx);
        w.input("999888", cx);
        assert!(w.try_find("enroll-verified").is_none());
        assert!(w.try_find("checkin-save").is_none());
        w.click("enroll-test", cx);
    })
    .unwrap();
    let delayed = expect_request(&listener, "GET /api/user/self ");
    checkin_repo::delete_provider(&db, &site.id).unwrap();
    reply(delayed, r#"{"success":true,"data":{"id":999888}}"#);
    wait(cx, h, |w| labels(w).contains("Review the targets again"));
    cx.update_window(h, |_, w, cx| {
        assert!(w.try_find("checkin-save").is_none());
        assert!(!labels(w).contains("999888"));
        assert!(!labels(w).contains("fixture-session"));
        w.click("checkin-cancel-edit", cx);
        w.render_frame(cx);
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert_eq!(w.find("checkin-new-account").focused(), Some(true));
        w.remove_window();
    })
    .unwrap();
    assert!(listener.accept().is_err());
    assert!(checkin_repo::get_all_accounts(&db).unwrap().is_empty());
    assert!(!root.path().join("checkin-crypto").exists());
    owner.shutdown();
}

#[gpui_kit::test]
fn auth_method_step_explains_options_and_guide_text_never_overlaps_the_button(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let site = CheckinProvider::new("Custom".into(), "https://example.invalid".into());
    let _db = catalog_tests::configured(root.path(), &site);
    for width in [760., 1280.] {
        let h = open_size(cx, &owner, root.path(), width, 800.);
        cx.update_window(h, |_, w, cx| {
            w.render_frame(cx);
            w.click("nav-checkin", cx);
        })
        .unwrap();
        wait(cx, h, |w| w.try_find("checkin-new-account").is_some());
        cx.update_window(h, |_, w, cx| {
            w.click("checkin-new-account", cx);
            w.render_frame(cx);
            w.click(("checkin-provider-choice", 0usize), cx);
            w.render_frame(cx);
            w.simulate_next_frame(cx);
            w.render_frame(cx);
            // 未选择前不提前给出令牌警告；两种方式都在正文里以带说明的选项呈现。
            assert!(w.try_find("enroll-no-token").is_none());
            assert!(w.try_find("enroll-token-info").is_none());
            assert!(w.find("enroll-token-option").visible());
            assert!(w.find("enroll-cookie-option").visible());
            assert_ne!(w.find("enroll-token").disabled(), Some(true));
            // 焦点落在首个选项上，而不是页脚的「上一步」。
            assert_eq!(w.find("enroll-token").focused(), Some(true));
            assert_ne!(w.find("enroll-back").focused(), Some(true));
            w.click("enroll-cookie", cx);
            w.render_frame(cx);
            let text = w.find("enroll-browser-guide-text").bounds();
            let button = w.find("enroll-open-site").bounds();
            assert!(
                !text.intersects(&button),
                "{width}: guide text {text:?} overlaps button {button:?}"
            );
            w.remove_window();
        })
        .unwrap();
    }
    owner.shutdown();
}

#[gpui_kit::test]
fn single_auth_option_skips_the_method_step_both_ways(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let site = ccr_checkin::builtin_providers::get_builtin_provider_by_id("builtin-codex-cab")
        .unwrap()
        .to_checkin_provider();
    let _db = catalog_tests::configured(root.path(), &site);
    let h = open(cx, &owner, root.path());
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-new-account").is_some());
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-new-account", cx);
        w.render_frame(cx);
        w.click(("checkin-provider-choice", 0usize), cx);
        w.render_frame(cx);
        // 只有 Cookie 可用：直接进入填写凭据，不再显示认证方式选项。
        assert!(w.try_find("enroll-cookie").is_none());
        assert!(w.try_find("enroll-token").is_none());
        assert!(w.find("enroll-browser-guide").visible());
        assert!(
            w.find("enroll-step-method")
                .label()
                .is_some_and(|label| label.contains("Auth (Cookie)"))
        );
        w.click("enroll-back", cx);
        w.render_frame(cx);
        assert!(w.try_find(("checkin-provider-choice", 0usize)).is_some());
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn pat_credentials_guide_does_not_overlap_and_refresh_cookie_hides_test(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let site = CheckinProvider::new("Custom".into(), "https://example.invalid".into());
    let _db = catalog_tests::configured(root.path(), &site);
    for width in [760., 1280.] {
        let h = open_size(cx, &owner, root.path(), width, 800.);
        cx.update_window(h, |_, w, cx| {
            w.render_frame(cx);
            w.click("nav-checkin", cx);
        })
        .unwrap();
        wait(cx, h, |w| w.try_find("checkin-new-account").is_some());
        cx.update_window(h, |_, w, cx| {
            w.click("checkin-new-account", cx);
            w.render_frame(cx);
            w.click(("checkin-provider-choice", 0usize), cx);
            w.render_frame(cx);
            w.click("enroll-token", cx);
            w.render_frame(cx);
            let guide = w.find("enroll-token-guide-text").bounds();
            let button = w.find("enroll-open-site").bounds();
            assert!(
                !guide.intersects(&button),
                "{width}: token guide text {guide:?} overlaps button {button:?}"
            );
            w.click("enroll-back", cx);
            w.render_frame(cx);
            w.click("enroll-cookie", cx);
            w.render_frame(cx);
            assert!(w.try_find("enroll-test").is_some());
            assert!(w.try_find("enroll-refresh-note").is_none());
            w.click("checkin-input-3", cx);
            w.input("new_api_refresh=fixture-refresh-val", cx);
            w.render_frame(cx);
            assert!(w.try_find("enroll-test").is_none());
            assert!(w.find("enroll-refresh-note").visible());
            w.remove_window();
        })
        .unwrap();
    }
    owner.shutdown();
}

#[gpui_kit::test]
fn renewed_refresh_session_shows_badge_in_account_detail(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let site = CheckinProvider::new("Custom".into(), "https://example.invalid".into());
    let db = catalog_tests::configured(root.path(), &site);
    let crypto_dir = root.path().join("checkin-crypto");
    let key =
        ccr_core::core::LockManager::with_scoped_directory(&root.path().join("locks"), || {
            Ok(ccr_checkin::CryptoManager::new(&crypto_dir).unwrap())
        })
        .unwrap();
    let encrypted = key.encrypt(r#"{"new_api_refresh":"initial"}"#).unwrap();
    let account = CheckinAccount::new(site.id.clone(), "Renewed".into(), encrypted, "7".into());
    checkin_repo::insert_account(&db, &account).unwrap();
    let token = ccr_core::core::guarded_write::content_version_token(account.id.as_bytes());
    let binding = ccr_core::core::guarded_write::content_version_token(
        format!(
            "refresh-v1:{}:{}",
            account.id, account.cookies_json_encrypted
        )
        .as_bytes(),
    );
    std::fs::write(
        crypto_dir.join(format!("refresh-{token}.json")),
        serde_json::json!({"binding": binding, "sealed": "sealed-fixture"}).to_string(),
    )
    .unwrap();
    let h = open(cx, &owner, root.path());
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, h);
    wait(cx, h, |w| w.try_find("checkin-account-0").is_some());
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-account-0", cx);
        w.render_frame(cx);
        assert!(
            w.find("checkin-detail")
                .label()
                .is_some_and(|label| label.contains("Session auto-renewed"))
        );
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn stepper_connects_steps_supports_safe_back_jumps_and_blocks_skipped_method(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let custom = CheckinProvider::new("Custom".into(), "https://example.invalid".into());
    let db = catalog_tests::configured(root.path(), &custom);
    let h = open_size(cx, &owner, root.path(), 960., 640.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        crate::shell::open_destination(w, "nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-new-account").is_some());
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-new-account", cx);
        w.render_frame(cx);
        assert!(w.find("enroll-stepper").visible());
        assert!(w.find("enroll-connector-0").visible());
        assert!(w.find("enroll-connector-1").visible());
        assert!(w.find("enroll-connector-2").visible());
        w.click(("checkin-provider-choice", 0usize), cx);
        w.render_frame(cx);
        assert!(w.try_find("enroll-cookie").is_some());
        w.click("enroll-cookie", cx);
        w.render_frame(cx);
        w.input("Stepper account", cx);
        w.press("tab", cx);
        w.input("fixture-session-stepper", cx);
        w.click("enroll-skip", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-save").is_some());
        // 安全回跳至已完成步骤：认证方式 → 填写凭据 → 选择站点。
        w.click("enroll-step-method", cx);
        w.render_frame(cx);
        assert!(w.try_find("enroll-cookie").is_some());
        w.click("enroll-cookie", cx);
        w.render_frame(cx);
        w.click("enroll-step-site", cx);
        w.render_frame(cx);
        assert!(w.try_find(("checkin-provider-choice", 0usize)).is_some());
        w.click("checkin-cancel-edit", cx);
        w.render_frame(cx);
        w.remove_window();
    })
    .unwrap();

    // 单一认证方式（Cookie）跳过认证步骤后，步骤 2 不可回跳，步骤 1 可回跳。
    checkin_repo::delete_provider(&db, &custom.id).unwrap();
    let cookie_only =
        ccr_checkin::builtin_providers::get_builtin_provider_by_id("builtin-codex-cab")
            .unwrap()
            .to_checkin_provider();
    checkin_repo::insert_provider(&db, &cookie_only).unwrap();
    let h = open_size(cx, &owner, root.path(), 960., 640.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        crate::shell::open_destination(w, "nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-new-account").is_some());
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-new-account", cx);
        w.render_frame(cx);
        w.click(("checkin-provider-choice", 0usize), cx);
        w.render_frame(cx);
        assert!(w.try_find("enroll-browser-guide").is_some());
        assert!(w.try_find("enroll-cookie").is_none());
        // 点击被跳过的步骤 2 不会进入 Method 页。
        w.click("enroll-step-method", cx);
        w.render_frame(cx);
        assert!(w.try_find("enroll-cookie").is_none());
        assert!(w.try_find("enroll-browser-guide").is_some());
        // 点击已完成步骤 1 可安全返回站点选择。
        w.click("enroll-step-site", cx);
        w.render_frame(cx);
        assert!(w.try_find(("checkin-provider-choice", 0usize)).is_some());
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn smart_paste_recognizes_all_formats_autofills_api_user_and_never_leaks_secrets(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let site = CheckinProvider::new("Custom".into(), "https://example.invalid".into());
    let _db = catalog_tests::configured(root.path(), &site);
    let (h, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        crate::theme::init(cx);
        let options = gpui_kit::WindowOptions {
            window_bounds: Some(gpui_kit::WindowBounds::Windowed(
                gpui_kit::Bounds::centered(None, gpui_kit::size(px(960.), px(640.)), cx),
            )),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| CheckinView::new(services(&owner, root.path()), window, cx))
        })
        .unwrap()
    });
    cx.update(|cx| view.update(cx, |this, cx| this.refresh(cx)));
    wait(cx, h, |w| w.try_find("checkin-new-account").is_some());

    cx.update_window(h, |_, w, cx| {
        w.click("checkin-new-account", cx);
        w.render_frame(cx);
        w.click(("checkin-provider-choice", 0usize), cx);
        w.render_frame(cx);
        w.click("enroll-cookie", cx);
        w.render_frame(cx);

        // 确认必填/选填标识存在且弹窗内不含误导性 checkin-read。
        assert!(w.find("checkin-required-0").visible());
        assert!(w.find("checkin-required-3").visible());
        assert!(w.find("checkin-required-2").visible());
        let dialog_bounds = w.find("checkin-modal-dialog").bounds();
        assert!(!dialog_bounds.contains(&w.find("checkin-read").bounds().center()));

        let samples = [
            (
                "session=ck-secret; cf_clearance=cf-secret; new_api_refresh=ref-secret",
                "Cookie",
                &["session", "cf_clearance", "new_api_refresh"][..],
                &["ck-secret", "cf-secret", "ref-secret"][..],
                None,
            ),
            (
                "Host: example.invalid\nNew-Api-User: 4242\nCookie: session=hd-secret; acw_tc=acw-secret",
                "Header",
                &["api_user", "session", "acw_tc"][..],
                &["hd-secret", "acw-secret", "4242"][..],
                Some("4242"),
            ),
            (
                r#"{"session":"js-secret","api_user":"7373","cf_clearance":"jsc-secret"}"#,
                "JSON",
                &["api_user", "session", "cf_clearance"][..],
                &["js-secret", "jsc-secret", "7373"][..],
                Some("7373"),
            ),
            (
                "curl 'https://example.invalid/api/user/self' \\\n  -H 'Cookie: session=cb-secret' \\\n  -H 'New-Api-User: 9191'",
                "cURL",
                &["api_user", "session"][..],
                &["cb-secret", "9191"][..],
                Some("9191"),
            ),
            (
                "curl.exe ^\"https://example.invalid/api/v1/auth/me^\" ^\r\n  -H ^\"Authorization: Bearer eyJ-cc-secret^\"",
                "cURL",
                &["authorization_bearer"][..],
                &["eyJ-cc-secret"][..],
                None,
            ),
            (
                "Authorization: Bearer eyJ-br-secret",
                "Bearer",
                &["authorization_bearer"][..],
                &["eyJ-br-secret"][..],
                None,
            ),
        ];

        for (raw, expected_format, expected_keys, secrets, expected_user) in samples {
            let input = view.read(cx).editor.as_ref().unwrap().fields[3].clone();
            input.update(cx, |state, cx| state.set_value(raw, w, cx));
            w.render_frame(cx);
            let raw_val = input.read(cx).value().to_string();
            let summary_node = w
                .try_find("checkin-smart-paste-summary")
                .unwrap_or_else(|| {
                    let err = w
                        .try_find("checkin-inline-error-3")
                        .and_then(|n| n.label().map(str::to_owned));
                    panic!("missing summary for {expected_format}; value={raw_val:?}; err={err:?}");
                });
            let summary = summary_node.label().unwrap();
            assert!(
                summary.contains(expected_format),
                "expected {expected_format} in {summary}"
            );
            for key in expected_keys {
                assert!(summary.contains(key), "expected key {key} in {summary}");
            }
            for secret in secrets {
                assert!(
                    !summary.contains(secret),
                    "secret {secret} leaked in summary: {summary}"
                );
            }
            let api_user = view.read(cx).editor.as_ref().unwrap().fields[2]
                .read(cx)
                .value()
                .to_string();
            assert_eq!(api_user, expected_user.unwrap_or(""));
            for node in gpui_kit::base::test_support::snapshots(w) {
                for visible in [node.label(), node.value()].into_iter().flatten() {
                    for secret in secrets {
                        assert!(
                            !visible.contains(secret),
                            "secret {secret} leaked in snapshot: {visible}"
                        );
                    }
                }
            }
        }

        // 手动修改 api_user 后再粘贴新结构化凭据，不得覆盖手动值。
        let api_field = view.read(cx).editor.as_ref().unwrap().fields[2].clone();
        let paste_field = view.read(cx).editor.as_ref().unwrap().fields[3].clone();
        api_field.update(cx, |state, cx| state.set_value("manual-77", w, cx));
        paste_field.update(cx, |state, cx| {
            state.set_value("Cookie: session=x\nNew-Api-User: 8888", w, cx)
        });
        w.render_frame(cx);
        assert_eq!(api_field.read(cx).value().as_str(), "manual-77");

        // 冲突键与个人令牌误粘入 Cookie 框时，提示清晰且不回显密文。
        paste_field.update(cx, |state, cx| {
            state.set_value("session=dup-secret-1; session=dup-secret-2", w, cx)
        });
        w.render_frame(cx);
        let err_node = w.find("checkin-inline-error-3");
        let err_label = err_node.label().unwrap();
        assert!(!err_label.contains("dup-secret-1"));
        assert!(!err_label.contains("dup-secret-2"));

        paste_field.update(cx, |state, cx| {
            state.set_value("nap_secret_pat_value", w, cx)
        });
        w.render_frame(cx);
        let pat_node = w.find("checkin-smart-paste-summary");
        let pat_label = pat_node.label().unwrap();
        assert!(pat_label.contains("Personal token"));
        assert!(!pat_label.contains("nap_secret_pat_value"));

        // 确认键盘 Tab 顺序保持 0 -> 3 -> 2 不被摘要打断。
        let name_field = view.read(cx).editor.as_ref().unwrap().fields[0].clone();
        name_field.update(cx, |state, cx| state.set_value("", w, cx));
        paste_field.update(cx, |state, cx| state.set_value("", w, cx));
        api_field.update(cx, |state, cx| state.set_value("", w, cx));
        w.click("checkin-input-0", cx);
        w.input("OrderName", cx);
        w.press("tab", cx);
        w.input("order-session", cx);
        w.press("tab", cx);
        w.input("555", cx);
        let editor = view.read(cx).editor.as_ref().unwrap();
        assert_eq!(editor.fields[0].read(cx).value().as_str(), "OrderName");
        assert_eq!(editor.fields[3].read(cx).value().as_str(), "order-session");
        assert_eq!(editor.fields[2].read(cx).value().as_str(), "555");

        w.press("escape", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-editor").is_none());
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn collapsible_sections_expose_expanded_semantics_and_round_trip_cookies_losslessly(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let site = CheckinProvider::new("Custom".into(), "https://example.invalid".into());
    let db = catalog_tests::configured(root.path(), &site);
    let crypto_dir = root.path().join("checkin-crypto");
    let key =
        ccr_core::core::LockManager::with_scoped_directory(&root.path().join("locks"), || {
            Ok(ccr_checkin::CryptoManager::new(&crypto_dir).unwrap())
        })
        .unwrap();
    let encrypted = key
        .encrypt(r#"{"session":"orig-secret","other":"keep-me"}"#)
        .unwrap();
    let account = CheckinAccount::new(site.id.clone(), "RoundTrip".into(), encrypted, "7".into());
    checkin_repo::insert_account(&db, &account).unwrap();

    let (h, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        crate::theme::init(cx);
        let options = gpui_kit::WindowOptions {
            window_bounds: Some(gpui_kit::WindowBounds::Windowed(
                gpui_kit::Bounds::centered(None, gpui_kit::size(px(960.), px(640.)), cx),
            )),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| CheckinView::new(services(&owner, root.path()), window, cx))
        })
        .unwrap()
    });
    cx.update(|cx| view.update(cx, |this, cx| this.refresh(cx)));
    cx.wait_for(h, Duration::from_secs(10), |_, cx| {
        !view.read(cx).rows().is_empty()
    })
    .await;
    cx.update_window(h, |_, w, cx| {
        view.update(cx, |this, cx| {
            this.open_account_credentials(&account.id, "edit-account", w, cx)
        });
    })
    .unwrap();
    cx.wait_for(h, Duration::from_secs(10), |_, cx| {
        !view.read(cx).editor.as_ref().unwrap().credentials.loading
    })
    .await;
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        // 备注/分组/标签可展开与收起，并暴露 expanded 语义。
        assert_eq!(w.find("checkin-edit-profile").expanded(), Some(false));
        w.click("checkin-edit-profile", cx);
        w.render_frame(cx);
        assert_eq!(w.find("checkin-edit-profile").expanded(), Some(true));
        assert!(w.try_find("checkin-input-4").is_some());
        w.click("checkin-edit-profile", cx);
        w.render_frame(cx);
        assert_eq!(w.find("checkin-edit-profile").expanded(), Some(false));

        // 高级 Cookie 区宽度 < 250px，可展开与收起，且折叠后保存不丢失非 session 字段改动。
        let adv = w.find("checkin-advanced-cookies");
        assert_eq!(adv.expanded(), Some(false));
        assert!(adv.bounds().size.width < px(250.));
        w.click("checkin-advanced-cookies", cx);
        w.render_frame(cx);
        assert_eq!(w.find("checkin-advanced-cookies").expanded(), Some(true));
        let json_field = view.read(cx).editor.as_ref().unwrap().fields[1].clone();
        json_field.update(cx, |state, cx| {
            state.set_value(
                r#"{"session":"orig-secret","other":"keep-me","extra":"added"}"#,
                w,
                cx,
            )
        });
        w.click("checkin-advanced-cookies", cx);
        w.render_frame(cx);
        assert_eq!(w.find("checkin-advanced-cookies").expanded(), Some(false));
        w.click("checkin-save", cx);
    })
    .unwrap();
    cx.wait_for(h, Duration::from_secs(10), |_, cx| {
        view.read(cx).editor.is_none()
    })
    .await;
    let saved = checkin_repo::get_all_accounts(&db).unwrap();
    let decoded: serde_json::Value = serde_json::from_str(
        key.decrypt(&saved[0].cookies_json_encrypted)
            .unwrap()
            .expose(),
    )
    .unwrap();
    assert_eq!(decoded["session"], "orig-secret");
    assert_eq!(decoded["other"], "keep-me");
    assert_eq!(decoded["extra"], "added");
    cx.update_window(h, |_, w, cx| {
        view.update(cx, |this, cx| this.suspend(cx));
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn modal_read_failure_offers_inline_retry_and_keeps_header_clean(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("checkin.db");
    let held = root.path().join("held.db");
    let site = CheckinProvider::new("Custom".into(), "https://anyrouter.top".into());
    drop(catalog_tests::configured(root.path(), &site));
    let (h, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        crate::theme::init(cx);
        let options = gpui_kit::WindowOptions {
            window_bounds: Some(gpui_kit::WindowBounds::Windowed(
                gpui_kit::Bounds::centered(None, gpui_kit::size(px(960.), px(640.)), cx),
            )),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| CheckinView::new(services(&owner, root.path()), window, cx))
        })
        .unwrap()
    });
    cx.update(|cx| view.update(cx, |this, cx| this.refresh(cx)));
    cx.wait_for(h, Duration::from_secs(10), |w, _| {
        w.try_find("checkin-new-account").is_some()
    })
    .await;
    cx.update_window(h, |_, w, cx| {
        w.click("checkin-new-account", cx);
        w.render_frame(cx);
        w.click(("checkin-provider-choice", 0usize), cx);
        w.render_frame(cx);
        w.input("Retry account", cx);
        w.press("tab", cx);
        w.input("retry-session", cx);
        w.click("enroll-skip", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-modal-retry").is_none());
        std::fs::rename(&path, &held).unwrap();
        std::fs::create_dir(&path).unwrap();
        view.update(cx, |this, cx| this.refresh(cx));
    })
    .unwrap();
    cx.wait_for(h, Duration::from_secs(10), |w, _| {
        w.try_find("checkin-modal-retry").is_some()
    })
    .await;
    std::fs::remove_dir(&path).unwrap();
    std::fs::rename(&held, &path).unwrap();
    cx.update_window(h, |_, w, cx| {
        assert_eq!(w.find("checkin-save").disabled(), Some(true));
        w.click("checkin-modal-retry", cx);
    })
    .unwrap();
    cx.wait_for(h, Duration::from_secs(10), |w, _| {
        w.try_find("checkin-status").is_none()
    })
    .await;
    cx.update_window(h, |_, w, cx| {
        assert_ne!(w.find("checkin-save").disabled(), Some(true));
        view.update(cx, |this, cx| this.suspend(cx));
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn dialect_guides_cover_all_dialects_oauth_waf_cf_and_viewport_matrix(cx: &mut TestAppContext) {
    use super::super::enrollment::{SiteGuideInfo, build_browser_guide_copy};
    use crate::theme::{self, Preference};
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let waf_names: &'static [String] =
        ccr_checkin::builtin_providers::get_catalog_entry_by_id("builtin-anyrouter")
            .and_then(|entry| entry.checkin.as_ref())
            .and_then(|checkin| checkin.waf_cookie_names.as_deref())
            .unwrap_or(&[]);

    let (h, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        theme::init(cx);
        let options = gpui_kit::WindowOptions {
            window_bounds: Some(gpui_kit::WindowBounds::Windowed(
                gpui_kit::Bounds::centered(None, gpui_kit::size(px(960.), px(640.)), cx),
            )),
            ..Default::default()
        };
        let site = ccr_checkin::builtin_providers::get_builtin_provider_by_id("builtin-anyrouter")
            .unwrap()
            .to_checkin_provider();
        drop(catalog_tests::configured(root.path(), &site));
        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| CheckinView::new(services(&owner, root.path()), window, cx))
        })
        .unwrap()
    });
    cx.update(|cx| view.update(cx, |this, cx| this.refresh(cx)));
    wait(cx, h, |w| w.try_find("checkin-new-account").is_some());

    cx.update_window(h, |_, w, cx| {
        // 核对全部 7 种方言文案及 OAuth/WAF/Cloudflare 叠加提示。
        for (dialect, expected_en, expected_zh) in [
            ("newapi_v1", "new_api_refresh", "new_api_refresh"),
            ("newapi_legacy", "New API Legacy", "New API 兼容版"),
            ("veloera", "Veloera", "Veloera"),
            ("wong", "Wong", "Wong"),
            ("sub2api", "Bearer", "Bearer"),
            ("self_auto", "/api/user/self", "/api/user/self"),
            ("cdk", "CDK", "CDK"),
        ] {
            let guide = SiteGuideInfo {
                dialect,
                has_github_oauth: dialect == "newapi_v1",
                has_linuxdo_oauth: false,
                requires_waf_bypass: dialect == "newapi_v1",
                requires_cf_clearance: dialect == "cdk",
                waf_cookie_names: if dialect == "newapi_v1" {
                    waf_names
                } else {
                    &[]
                },
                login_path: Some("/sign-in"),
                cdk_type: (dialect == "cdk").then_some("runawaytime"),
            };
            cx.set_global(crate::locales::Language::English);
            let en_copy = build_browser_guide_copy(guide, dialect == "sub2api", true, cx);
            assert!(en_copy.contains(expected_en), "{dialect} EN: {en_copy}");
            if dialect == "newapi_v1" {
                assert!(en_copy.contains("OAuth"));
                assert!(en_copy.contains("acw_tc"));
            }
            if dialect == "cdk" {
                assert!(en_copy.contains("cf_clearance"));
                assert!(en_copy.contains("runawaytime"));
            }
            if dialect == "sub2api" {
                assert!(!en_copy.contains("profile:read"));
                assert!(!en_copy.contains("new_api_refresh"));
            }
            cx.set_global(crate::locales::Language::Chinese);
            let zh_copy = build_browser_guide_copy(guide, dialect == "sub2api", true, cx);
            assert!(zh_copy.contains(expected_zh), "{dialect} ZH: {zh_copy}");
        }

        // 960×640 最小窗口 × Light/Dark/OLED × EN/ZH 渲染无裁切且不重叠。
        w.click("checkin-new-account", cx);
        w.render_frame(cx);
        w.click(("checkin-provider-choice", 0usize), cx);
        w.render_frame(cx);
        w.click("enroll-cookie", cx);
        w.render_frame(cx);
        for (lang_name, lang) in [
            ("EN", crate::locales::Language::English),
            ("ZH", crate::locales::Language::Chinese),
        ] {
            cx.set_global(lang);
            for pref in [Preference::Light, Preference::Dark, Preference::Black] {
                theme::apply(pref, w, cx);
                w.render_frame(cx);
                let dialog = w.find("checkin-modal-dialog").bounds();
                assert!(
                    dialog.size.width <= px(960.),
                    "{lang_name} {pref:?}: {dialog:?}"
                );
                assert!(
                    dialog.size.height <= px(640.),
                    "{lang_name} {pref:?}: {dialog:?}"
                );
                let guide_rect = w.find("enroll-browser-guide-text").bounds();
                let open_rect = w.find("enroll-open-site").bounds();
                assert!(
                    !guide_rect.intersects(&open_rect),
                    "{lang_name} {pref:?}: guide {guide_rect:?} overlaps open button {open_rect:?}"
                );
                let waf_bounds = w.find("enroll-waf-badge").bounds();
                let login_bounds = w.find("enroll-login-path").bounds();
                assert!(
                    waf_bounds.right() <= dialog.right(),
                    "{lang_name} {pref:?}: waf badge {waf_bounds:?} clips dialog {dialog:?}"
                );
                assert!(
                    login_bounds.right() <= dialog.right(),
                    "{lang_name} {pref:?}: login path {login_bounds:?} clips dialog {dialog:?}"
                );
                assert!(
                    guide_rect.right() <= dialog.right(),
                    "{lang_name} {pref:?}: guide text {guide_rect:?} clips dialog {dialog:?}"
                );
                assert!(!dialog.contains(&w.find("checkin-read").bounds().center()));
            }
        }
        w.press("escape", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-editor").is_none());
        view.update(cx, |this, cx| this.suspend(cx));
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}
