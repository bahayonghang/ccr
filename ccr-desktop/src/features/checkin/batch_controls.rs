use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[gpui_kit::test]
fn checkin_batch_preview_and_receipts_hide_legacy_cookie_assignments(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    check_legacy_receipt(cx, "session=legacy-cookie-value");
    for id in legacy_secret_ids() {
        check_legacy_receipt(cx, &id);
    }
}

fn check_legacy_receipt(cx: &mut TestAppContext, id: &str) {
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let owner = RuntimeOwner::new().unwrap();
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute("PRAGMA foreign_keys = OFF", []).unwrap();
    db.execute("UPDATE checkin_accounts SET id=?1,provider_id='cf_clearance=legacy-site-value' WHERE id='unmeasured'", [id]).unwrap();
    let service = services(&owner, root.path());
    let handle = open_services(cx, service.clone(), 1280., 800.);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, handle);
    let safe = |label: &str| {
        assert!(label.contains("Unmeasured account"));
        assert!(!label.contains("legacy-cookie-value"));
        assert!(!label.contains("sentinel"));
        assert!(!label.contains("legacy-site-value"));
    };
    cx.update_window(handle, |_, w, cx| {
        w.click("checkin-all", cx);
        w.render_frame(cx);
        safe(w.find("checkin-confirmation").label().unwrap());
        w.click("checkin-entry-confirm", cx);
    })
    .unwrap();
    wait(cx, handle, |w| {
        !service.checkin_operation_state().busy && w.try_find("checkin-job-progress").is_some()
    });
    cx.update_window(handle, |_, w, _| {
        assert!(w.try_find(format!("checkin-result-{id}")).is_none());
        safe(w.find("masked-checkin-result-1").label().unwrap());
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn checkin_batch_limits_targets_and_pages_the_original_receipts(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let tx = db.unchecked_transaction().unwrap();
    for i in 0..999 {
        let mut row = CheckinAccount::new(
            "provider-1".into(),
            "Same".into(),
            "sealed".into(),
            String::new(),
        );
        row.id = format!("bulk-{i:04}");
        checkin_repo::insert_account(&tx, &row).unwrap();
    }
    tx.commit().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let retained = services(&owner, root.path());
    let handle = open_services(cx, retained.clone(), 1280., 800.);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, handle);
    cx.update_window(handle, |_, w, cx| {
        w.click("checkin-all", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-confirmation").is_none());
        assert!(
            w.find("checkin-job-limit")
                .label()
                .unwrap()
                .contains("1,000")
        );
        db.execute(
            "UPDATE checkin_accounts SET enabled=0 WHERE id='measured'",
            [],
        )
        .unwrap();
        w.click("checkin-read", cx);
    })
    .unwrap();
    wait(cx, handle, |w| {
        w.try_find("checkin-all").is_some() && w.try_find("checkin-job-limit").is_none()
    });
    cx.update_window(handle, |_, w, cx| {
        w.click("checkin-all", cx);
        w.render_frame(cx);
        let targets = w.find("checkin-confirmation").label().unwrap().to_owned();
        assert!(targets.contains("All enabled accounts") && targets.contains("1000 accounts"));
        assert!(targets.contains("bulk-0000") && !targets.contains("bulk-0998"));
        w.click("checkin-job-last", cx);
        w.render_frame(cx);
        let last = w.find("checkin-confirmation").label().unwrap().to_owned();
        assert!(last.contains("bulk-0998") && !last.contains("Desk account"));
        assert!(!retained.checkin_operation_state().busy);
        w.click("checkin-entry-confirm", cx);
    })
    .unwrap();
    wait(cx, handle, |w| {
        !retained.checkin_operation_state().busy && w.try_find("checkin-job-next").is_some()
    });
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert!(
            w.find("checkin-job-progress")
                .label()
                .unwrap()
                .contains("1000/1000")
        );
        assert!(w.try_find("checkin-result-bulk-0000").is_some());
        assert!(w.try_find("checkin-result-bulk-0012").is_none());
        w.click("checkin-job-next", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-result-bulk-0000").is_none());
        assert!(w.try_find("checkin-result-bulk-0012").is_some());
        w.remove_window();
    })
    .unwrap();
    assert!(!root.path().join("checkin-crypto/crypto.key").exists());
    owner.shutdown();
}

#[gpui_kit::test]
async fn checkin_batch_keyboard_controls_preserve_the_submitted_result_after_navigation(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let owner = RuntimeOwner::new().unwrap();
    let http = tokio::runtime::Runtime::new().unwrap();
    let listener = http
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let conn = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    conn.execute("UPDATE checkin_providers SET base_url=?1", [&url])
        .unwrap();
    let crypto = ccr_core::core::LockManager::with_scoped_directory(
        &root.path().join("checkin-locks"),
        || Ok(ccr_checkin::CryptoManager::new(&root.path().join("checkin-crypto")).unwrap()),
    )
    .unwrap();
    let encrypted = crypto
        .encrypt(r#"{"session":"private-test-value"}"#)
        .unwrap();
    conn.execute(
        "UPDATE checkin_accounts SET cookies_json_encrypted=?1,api_user='17'",
        [encrypted],
    )
    .unwrap();
    let (release, wait) = tokio::sync::oneshot::channel();
    let server = http.spawn(async move {
        let mut hold = Some(wait);
        for (method, body) in [
            ("GET ", r#"{"success":true}"#),
            ("POST ", r#"{"success":true,"message":"ok","data":{"reward":"1 USD"}}"#),
        ] {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buffer = [0; 4096];
            let n = stream.read(&mut buffer).await.unwrap();
            assert!(std::str::from_utf8(&buffer[..n]).unwrap().starts_with(method));
            if method == "POST " {
                hold.take().unwrap().await.unwrap();
            }
            let response = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len());
            stream.write_all(response.as_bytes()).await.unwrap();
        }
        listener
    });
    let retained = services(&owner, root.path()).with_checkin_loopback_fixture();
    let handle = open_services(cx, retained.clone(), 1280., 800.);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(5), |w, _| {
        w.try_find("checkin-all").is_some()
    })
    .await;
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click("checkin-tab-accounts", cx);
        w.render_frame(cx);
        w.click("checkin-all", cx);
        w.render_frame(cx);
        w.click("checkin-entry-confirm", cx);
        w.render_frame(cx);
        w.click("checkin-all", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-confirmation").is_none());
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(5), |w, _| {
        w.try_find("checkin-result-measured")
            .is_some_and(|row| row.label().unwrap().contains("Submitted"))
    })
    .await;
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert!(
            w.find("checkin-job-progress")
                .label()
                .unwrap()
                .contains("0/2")
        );
        assert!(
            w.find("checkin-result-unmeasured")
                .label()
                .unwrap()
                .contains("Queued")
        );
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert_eq!(w.find("checkin-job-toggle").focused(), Some(true));
        w.press("enter", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-result-measured").is_none());
        w.press("enter", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-result-measured").is_some());
        w.press("tab", cx);
        w.render_frame(cx);
        assert_eq!(w.find("checkin-job-stop").focused(), Some(true));
        w.press("enter", cx);
        w.render_frame(cx);
        assert!(
            w.find("checkin-job-progress")
                .label()
                .unwrap()
                .contains("Stopping")
        );
        w.click("nav-usage", cx);
        w.render_frame(cx);
    })
    .unwrap();
    release.send(()).unwrap();
    cx.wait_for(handle, Duration::from_secs(5), |_, _| {
        !retained.checkin_operation_state().busy
    })
    .await;
    cx.update_window(handle, |_, w, cx| {
        w.click("nav-checkin", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(5), |w, _| {
        w.try_find("checkin-all").is_some()
    })
    .await;
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        let label = w.find("checkin-job-progress").label().unwrap().to_owned();
        assert!(
            label.contains("2/2") && label.contains("1 success") && label.contains("1 not run"),
            "{label}"
        );
        let result = w
            .find("checkin-result-measured")
            .label()
            .unwrap()
            .to_owned();
        assert!(result.contains("1 USD") && result.contains("Balance not refreshed"));
        assert!(
            w.find("checkin-result-unmeasured")
                .label()
                .unwrap()
                .contains("Not run")
        );
        assert!(!labels(w).contains("private-test-value"));
        assert!(w.try_find("checkin-job-stop").is_none());
    })
    .unwrap();
    let listener = http.block_on(server).unwrap();
    assert!(http.block_on(async {
        tokio::time::timeout(Duration::from_millis(100), listener.accept())
            .await
            .is_err()
    }));
}
