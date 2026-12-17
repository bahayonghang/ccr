use super::*;

#[gpui_kit::test]
fn checkin_notifications_channel_fallback_and_activation(cx: &mut TestAppContext) {
    use crate::shell::notifications::{Channel, Delivery, Open};
    use ccr_checkin::notifications::Settings;
    use chrono::{Local, TimeZone};
    use std::cell::RefCell;
    use std::rc::Rc;
    struct Fake {
        outcomes: std::collections::VecDeque<Delivery>,
        opened: Rc<RefCell<Option<Open>>>,
    }
    impl Channel for Fake {
        fn request(&mut self, title: &str, body: &str, open: Open) -> Delivery {
            assert_eq!(title, "CCR · Check-ins");
            assert_eq!(body, "Daily summary available. Open CCR for details.");
            let status = self.outcomes.pop_front().unwrap();
            if status == Delivery::Requested {
                self.opened.replace(Some(open));
            }
            status
        }
    }
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let owner = RuntimeOwner::new().unwrap();
    let service = services(&owner, root.path()).with_checkin_loopback_fixture();
    let db = database::create_pool(&root.path().join("checkin.db"), None).unwrap();
    let start = Local
        .with_ymd_and_hms(2099, 1, 5, 23, 59, 30)
        .earliest()
        .unwrap();
    service.set_checkin_at(start);
    for n in 0..6 {
        let mut row = ccr_checkin::CheckinRecord::success(
            "measured".into(),
            Some("Cookie: session=private".into()),
            Some("328.13 USD".into()),
        );
        row.checked_in_at = (start + chrono::Duration::days(n)).to_utc();
        checkin_repo::insert_record(&db.get().unwrap(), &row).unwrap();
    }
    Settings::default()
        .save(
            &database::DbAccess::Pool(db),
            Settings {
                system: true,
                daily: true,
                ..Default::default()
            },
        )
        .unwrap();
    let opened = Rc::new(RefCell::new(None));
    let (h, shell) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |w, cx| {
            cx.new(|cx| Shell::new_with_preferences(service.clone(), Ok(Default::default()), w, cx))
        })
        .unwrap()
    });
    cx.update_window(h, |_, w, cx| {
        shell.update(cx, |this, _| {
            this.set_notice_channel(Box::new(Fake {
                outcomes: [
                    Delivery::Denied,
                    Delivery::Unavailable,
                    Delivery::Failed,
                    Delivery::Requested,
                    Delivery::Requested,
                    Delivery::Requested,
                ]
                .into(),
                opened: opened.clone(),
            }))
        });
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-all").is_some());
    cx.update_window(h, |_, w, cx| w.click("checkin-tab-schedule", cx))
        .unwrap();
    wait(cx, h, |w| w.try_find("notice-daily").is_some());
    for (n, status) in [
        "Permission denied",
        "Unavailable",
        "Request failed",
        "Requested · delivery unverified",
        "Requested · delivery unverified",
        "Requested · delivery unverified",
    ]
    .iter()
    .enumerate()
    {
        service.set_checkin_at(start + chrono::Duration::days(n as i64 + 1));
        cx.executor().advance_clock(Duration::from_secs(61));
        let date = format!("2099-01-{:02}", 5 + n);
        wait(cx, h, |w| {
            labels(w).contains(status) && labels(w).contains(&date)
        });
        if n < 3 {
            continue;
        }
        cx.update_window(h, |_, w, cx| {
            w.click(
                if n == 3 {
                    "nav-settings"
                } else {
                    "checkin-tab-transfer"
                },
                cx,
            );
            w.render_frame(cx);
            if n == 5 {
                w.click("checkin-transfer-path", cx);
                w.input("x", cx);
            }
        })
        .unwrap();
        opened.borrow_mut().take().unwrap().activate();
        if n == 5 {
            wait(cx, h, |w| {
                w.try_find("checkin-transfer-path").is_some()
                    && labels(w).contains("Finish editing")
            });
            cx.update_window(h, |_, w, cx| {
                w.click("checkin-transfer-path", cx);
                w.press("ctrl-a", cx);
                w.press("backspace", cx);
            })
            .unwrap();
            wait(cx, h, |w| labels(w).contains("Open pending message"));
            cx.update_window(h, |_, w, cx| w.click("notice-pending", cx))
                .unwrap();
        }
        wait(cx, h, |w| {
            w.try_find("notice-result-0").is_some() && labels(w).contains(&date)
        });
        cx.update_window(h, |_, w, cx| w.click("notice-back", cx))
            .unwrap();
        wait(cx, h, |w| w.try_find("notice-daily").is_some());
    }
    cx.update_window(h, |_, w, _| w.remove_window()).unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn checkin_notifications_settings_daily_timer_and_stable_account_navigation(
    cx: &mut TestAppContext,
) {
    use ccr_checkin::{
        account_manager::AccountIdentity,
        notifications::{Event, Item, Kind, ResultKind, new_receipt},
    };
    use chrono::{Local, TimeZone};
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let owner = RuntimeOwner::new().unwrap();
    let service = services(&owner, root.path()).with_checkin_loopback_fixture();
    let before = Local
        .with_ymd_and_hms(2099, 1, 5, 23, 59, 30)
        .earliest()
        .unwrap();
    service.set_checkin_at(before);
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute("UPDATE checkin_accounts SET name='Duplicate'", [])
        .unwrap();
    let mut record =
        ccr_checkin::CheckinRecord::success("measured".into(), None, Some("4 USD".into()));
    record.checked_in_at = before.to_utc();
    checkin_repo::insert_record(&db, &record).unwrap();
    for (name, amount) in [("first", 3), ("second", 6)] {
        let origin = format!("https://{name}.invalid");
        let provider = CheckinProvider::new(name.into(), origin.clone());
        checkin_repo::insert_provider(&db, &provider).unwrap();
        let account = CheckinAccount::new(
            provider.id,
            name.into(),
            "!new-api-pat-v1:fixture".into(),
            String::new(),
        );
        checkin_repo::insert_account(&db, &account).unwrap();
        let mut earned = ccr_checkin::CheckinRecord::success(
            account.id,
            None,
            Some(format!("{amount} quota · {origin}")),
        );
        earned.checked_in_at = before.to_utc();
        checkin_repo::insert_record(&db, &earned).unwrap();
    }
    let measured = checkin_repo::get_account_by_id(&db, "measured")
        .unwrap()
        .unwrap();
    let site = checkin_repo::get_provider_by_id(&db, &measured.provider_id)
        .unwrap()
        .unwrap();
    let original = AccountIdentity::capture(&measured, Some(&site));
    let pool = database::create_pool(&root.path().join("checkin.db"), None).unwrap();
    Event {
        id: new_receipt(),
        at: before.to_utc(),
        kind: Kind::ManualCheckin,
        summary: None,
        items: vec![Item::new(&original, ResultKind::Completed, false)],
    }
    .record(&database::DbAccess::Pool(pool))
    .unwrap();
    db.execute(
        "INSERT INTO checkin_inbox(id,body) VALUES ('damaged','private-invalid-receipt')",
        [],
    )
    .unwrap();
    let h = open_services(cx, service.clone(), 1280., 1400.);
    let click = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(h, |_, w, cx| {
            w.render_frame(cx);
            w.click(id, cx);
        })
        .unwrap();
    };
    click(cx, "nav-checkin");
    wait(cx, h, |w| w.try_find("checkin-all").is_some());
    click(cx, "checkin-tab-schedule");
    wait(cx, h, |w| w.try_find("schedule-toggle").is_some());
    cx.update_window(h, |_, w, _| {
        assert!(w.try_find("notice-damaged").is_some());
        assert!(w.try_find("notice-read-0").is_some());
        assert!(!labels(w).contains("private-invalid-receipt"));
    })
    .unwrap();
    click(cx, "notice-daily");
    wait(cx, h, |w| labels(w).contains("Daily summary · On"));
    click(cx, "notice-system");
    wait(cx, h, |w| {
        labels(w).contains("System notifications · On") && labels(w).contains("Unavailable")
    });
    click(cx, "notice-failures");
    wait(cx, h, |w| labels(w).contains("Failures only · On"));
    click(cx, "notice-exceptions");
    wait(cx, h, |w| labels(w).contains("Exception alerts · On"));
    click(cx, "notice-system");
    wait(cx, h, |w| labels(w).contains("System notifications · Off"));
    assert!(
        !ccr_checkin::notifications::Settings::read(&db)
            .unwrap()
            .system
    );
    service.set_checkin_at(before + chrono::Duration::minutes(1));
    cx.executor().advance_clock(Duration::from_secs(61));
    wait(cx, h, |w| {
        labels(w).contains("2099-01-05") && labels(w).contains("4 USD")
    });
    let verify_rewards = |cx: &mut TestAppContext| {
        cx.update_window(h, |_, w, _| {
            let label = labels(w);
            assert!(label.contains("3 quota · https://first.invalid"));
            assert!(label.contains("6 quota · https://second.invalid"));
            assert!(label.contains("4 USD"));
            assert!(!label.contains("private-invalid-receipt"));
        })
        .unwrap();
    };
    verify_rewards(cx);
    click(cx, "notice-read-0");
    // 无凭据绑定的旧签到行只读，任务回执仍可按原身份定位同名账户。
    wait(cx, h, |w| {
        labels(w).contains("Account missing or changed") && w.try_find("notice-account-0").is_none()
    });
    verify_rewards(cx);
    click(cx, "notice-back");
    wait(cx, h, |w| w.try_find("notice-read-1").is_some());
    click(cx, "notice-read-1");
    wait(cx, h, |w| w.try_find("notice-account-0").is_some());
    click(cx, "notice-account-0");
    wait(cx, h, |w| {
        w.try_find("checkin-detail").is_some() && labels(w).contains("7.5 USD")
    });
    click(cx, "checkin-back");
    wait(cx, h, |w| w.try_find("notice-account-0").is_some());
    db.execute(
        "UPDATE checkin_accounts SET created_at='2099-01-06T00:00:00Z' WHERE id='measured'",
        [],
    )
    .unwrap();
    click(cx, "notice-account-0");
    wait(cx, h, |w| labels(w).contains("Account missing or changed"));
    cx.update_window(h, |_, w, _| w.remove_window()).unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn midnight_while_off_or_paused_only_updates_the_visible_preview(cx: &mut TestAppContext) {
    midnight_preview(cx, ScheduleMode::Off);
    midnight_preview(cx, ScheduleMode::Paused);
}

#[gpui_kit::test]
fn midnight_with_no_due_job_refreshes_the_visible_schedule(cx: &mut TestAppContext) {
    midnight_preview(cx, ScheduleMode::Enabled);
}

enum ScheduleMode {
    Off,
    Paused,
    Enabled,
}

fn midnight_preview(cx: &mut TestAppContext, mode: ScheduleMode) {
    use chrono::{Local, TimeZone};
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let owner = RuntimeOwner::new().unwrap();
    let service = services(&owner, root.path()).with_checkin_loopback_fixture();
    let last = Local
        .with_ymd_and_hms(2099, 1, 5, 23, 59, 0)
        .earliest()
        .unwrap();
    service.set_checkin_at(last);
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    for id in ["measured", "unmeasured"] {
        let mut record = ccr_checkin::CheckinRecord::success(id.into(), None, None);
        record.checked_in_at = last.to_utc();
        checkin_repo::insert_record(&db, &record).unwrap();
    }
    let h = open_services(cx, service.clone(), 1280., 1100.);
    let click = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(h, |_, w, cx| {
            w.render_frame(cx);
            w.click(id, cx);
        })
        .unwrap();
    };
    click(cx, "nav-checkin");
    wait(cx, h, |w| w.try_find("checkin-all").is_some());
    click(cx, "checkin-tab-schedule");
    wait(cx, h, |w| {
        w.try_find("schedule-toggle").is_some() && labels(w).contains("Excluded · Completed")
    });
    if !matches!(mode, ScheduleMode::Off) {
        click(cx, "schedule-toggle");
        wait(cx, h, |w| {
            w.try_find("schedule-pause").is_some() && labels(w).contains("0 participating")
        });
    }
    if matches!(mode, ScheduleMode::Paused) {
        click(cx, "schedule-pause");
        wait(cx, h, |w| labels(w).contains("Paused until"));
    }
    let version = || {
        db.query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    let before = version();
    service.set_checkin_at(last + chrono::Duration::minutes(1));
    cx.executor().advance_clock(Duration::from_secs(61));
    wait(cx, h, |w| labels(w).contains("As of 00:00"));
    let expected = match mode {
        ScheduleMode::Off => "Global off",
        ScheduleMode::Paused => "Paused until",
        ScheduleMode::Enabled => "2 participating",
    };
    cx.update_window(h, |_, w, _| {
        assert!(!labels(w).contains("Excluded · Completed"));
        assert!(labels(w).contains(expected));
    })
    .unwrap();
    if matches!(mode, ScheduleMode::Enabled) {
        click(cx, "schedule-run-now");
        wait(cx, h, |w| w.try_find("checkin-confirmation").is_some());
        cx.update_window(h, |_, w, _| {
            let confirmation = w.find("checkin-confirmation");
            let label = confirmation.label().unwrap();
            assert!(label.contains("Desk account") && label.contains("Unmeasured account"));
        })
        .unwrap();
    }
    cx.update_window(h, |_, w, _| w.remove_window()).unwrap();
    assert_eq!(before, version());
    assert!(service.checkin_operation_state().background_job.is_none());
    assert!(!root.path().join("checkin-crypto/crypto.key").exists());
    owner.shutdown();
}

#[gpui_kit::test]
fn scheduled_controls_enable_pause_run_now_and_catch_up_before_navigation(cx: &mut TestAppContext) {
    use chrono::{Local, TimeZone};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let owner = RuntimeOwner::new().unwrap();
    let http = tokio::runtime::Runtime::new().unwrap();
    let listener = http
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let conn = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    conn.execute(
        "UPDATE checkin_providers SET base_url=?1",
        [format!("http://{}", listener.local_addr().unwrap())],
    )
    .unwrap();
    let crypto = ccr_core::core::LockManager::with_scoped_directory(
        &root.path().join("checkin-locks"),
        || Ok(ccr_checkin::CryptoManager::new(&root.path().join("checkin-crypto")).unwrap()),
    )
    .unwrap();
    let secret = crypto
        .encrypt(r#"{"session":"private-test-sentinel"}"#)
        .unwrap();
    conn.execute("UPDATE checkin_accounts SET cookies_json_encrypted=?1,api_user='17',enabled=(id='measured')",[secret]).unwrap();
    conn.execute_batch("PRAGMA foreign_keys=OFF").unwrap();
    for index in 0..6 {
        let mut row = CheckinAccount::new(
            "missing-site".into(),
            format!("Unsupported {index}"),
            "sealed".into(),
            String::new(),
        );
        row.id = format!("fixture-{index}");
        checkin_repo::insert_account(&conn, &row).unwrap();
    }
    let server=http.spawn(async move{
        for _ in 0..2 {
            for (i,method) in ["GET ","POST ","GET "].into_iter().enumerate() {
                let (mut stream,_)=listener.accept().await.unwrap();
                let mut buf=[0;4096];
                let count=stream.read(&mut buf).await.unwrap();
                assert!(buf[..count].starts_with(method.as_bytes()));
                let body=if i==2 {r#"{"success":false,"message":"denied"}"#}
                    else{r#"{"success":true,"data":{"id":17}}"#};
                stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
            }
        }
    });
    let at = |date, hour| {
        let s = services(&owner, root.path()).with_checkin_loopback_fixture();
        s.set_checkin_at(
            Local
                .with_ymd_and_hms(2099, 1, date, hour, 0, 0)
                .earliest()
                .unwrap(),
        );
        s
    };
    let first = at(5, 7);
    let h = open_services(cx, first.clone(), 1280., 1100.);
    let click = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(h, |_, w, cx| {
            w.render_frame(cx);
            w.click(id, cx);
            w.render_frame(cx);
        })
        .unwrap();
    };
    click(cx, "nav-checkin");
    wait(cx, h, |w| {
        w.try_find("checkin-tab-schedule").is_some() && w.try_find("checkin-all").is_some()
    });
    click(cx, "checkin-all");
    click(cx, "checkin-job-last");
    click(cx, "checkin-cancel-delete");
    click(cx, "checkin-tab-schedule");
    wait(cx, h, |w| w.try_find("schedule-toggle").is_some());
    click(cx, "schedule-toggle");
    wait(cx, h, |w| w.try_find("schedule-pause").is_some());
    click(cx, "schedule-pause");
    wait(cx, h, |w| {
        labels(w).contains("Paused") && labels(w).contains("0 participating")
    });
    click(cx, "schedule-pause");
    wait(cx, h, |w| w.try_find("schedule-run-now").is_some());
    click(cx, "schedule-run-now");
    cx.update_window(h, |_, w, _| {
        assert!(
            w.find("checkin-confirmation")
                .label()
                .unwrap()
                .contains("Desk account")
        );
    })
    .unwrap();
    click(cx, "checkin-entry-confirm");
    wait(cx, h, |w| w.try_find("schedule-attempt-0").is_some());
    cx.update_window(h, |_, w, _| {
        assert!(!labels(w).contains("sentinel"));
        assert!(labels(w).contains("1/1"));
        assert!(
            w.find("schedule-attempt-0")
                .label()
                .unwrap()
                .contains("Balance refresh failed")
        );
        w.remove_window();
    })
    .unwrap();
    let next = at(6, 12);
    let h = open_services(cx, next.clone(), 1280., 1100.);
    wait(cx, h, |_| {
        next.checkin_operation_state()
            .background_job
            .as_ref()
            .is_some_and(|r| r.counts().success == 1)
    });
    http.block_on(async {
        tokio::time::timeout(Duration::from_secs(3), server)
            .await
            .unwrap()
            .unwrap()
    });
    cx.update_window(h, |_, w, _| w.remove_window()).unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn preview_and_cancel_do_not_write_create_a_key_or_start_any_jobs(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let version = || {
        db.query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    let before = version();
    let owner = RuntimeOwner::new().unwrap();
    let service = services(&owner, root.path());
    let h = open_services(cx, service.clone(), 1280., 1100.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-all").is_some());
    cx.update_window(h, |_, w, cx| {
        assert!(w.try_find("checkin-tab-schedule").is_some());
        w.click("checkin-tab-schedule", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("schedule-edit-global").is_some());
    cx.update_window(h, |_, w, cx| {
        assert!(labels(w).contains("Global off"));
        assert!(labels(w).contains("No automatic runs"));
        assert!(w.try_find("checkin-all").is_none());
        for id in [
            "schedule-edit-global",
            "schedule-enabled",
            "schedule-preview",
        ] {
            w.click(id, cx);
            w.render_frame(cx);
        }
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("schedule-summary").is_some());
    cx.update_window(h, |_, w, cx| {
        let label = labels(w);
        for expected in [
            "Preview only",
            "2 participating",
            "Next",
            "08:00",
            "10:00",
            "Desk account",
        ] {
            assert!(label.contains(expected), "{expected}: {label}");
        }
        assert!(!label.contains("sentinel"));
        w.click("schedule-cancel", cx);
        w.render_frame(cx);
        assert!(labels(w).contains("Global off"));
        w.remove_window();
    })
    .unwrap();
    assert_eq!(version(), before);
    assert!(!root.path().join("checkin-crypto").exists());
    assert!(service.checkin_operation_state().result.is_none());
    owner.shutdown();
}

#[test]
fn control_ids_hide_tokens_and_cannot_alias_an_existing_digest() {
    let mut keys = std::collections::HashSet::new();
    for id in legacy_secret_ids()
        .into_iter()
        .chain([format!("nap_sentinel-{}", "b".repeat(34))])
    {
        let key = account_control_id(&id);
        assert!(!key.contains("sentinel"));
        assert_ne!(key, account_control_id(&key));
        assert!(keys.insert(key.into_owned()));
    }
    assert_eq!(account_control_id("measured"), "measured");
}

#[gpui_kit::test]
fn legacy_account_secrets_are_absent_from_plan_table_and_batch_controls(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    for id in legacy_secret_ids() {
        check_legacy_account_controls(cx, &id);
    }
}

fn check_legacy_account_controls(cx: &mut TestAppContext, id: &str) {
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute(
        "UPDATE checkin_accounts SET id=?1 WHERE id='unmeasured'",
        [id],
    )
    .unwrap();
    let key = account_control_id(id);
    let owner = RuntimeOwner::new().unwrap();
    let h = open_size(cx, &owner, root.path(), 1280., 1200.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-all").is_some());
    let check = |w: &gpui_kit::Window| {
        for node in gpui_kit::base::test_support::snapshots(w) {
            for visible in [node.label(), node.value()].into_iter().flatten() {
                assert!(!visible.contains("sentinel"));
            }
        }
        for prefix in [
            "overview-account",
            "overview-open",
            "schedule-edit-account",
            "checkin-pick",
            "checkin-row",
            "checkin-more",
            "checkin-run",
            "checkin-refresh",
            "checkin-focus-row",
        ] {
            assert!(w.try_find(format!("{prefix}-{id}")).is_none(), "{prefix}");
        }
    };
    cx.update_window(h, |_, w, cx| {
        check(w);
        w.click("checkin-tab-accounts", cx);
        w.render_frame(cx);
        check(w);
        w.click(format!("checkin-run-{key}"), cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-confirmation").is_some());
        check(w);
        w.click("checkin-cancel-delete", cx);
        w.render_frame(cx);
        w.click(format!("checkin-pick-{key}"), cx);
        w.render_frame(cx);
        w.click("checkin-pick-measured", cx);
        w.render_frame(cx);
        w.click("schedule-batch", cx);
        w.render_frame(cx);
        check(w);
        assert!(
            w.find("schedule-targets")
                .label()
                .unwrap()
                .contains("Unmeasured account")
        );
        w.click("schedule-cancel", cx);
        w.render_frame(cx);
        w.click("checkin-tab-schedule", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("schedule-edit-global").is_some());
    cx.update_window(h, |_, w, cx| {
        check(w);
        w.click(format!("schedule-edit-account-{key}"), cx);
        w.render_frame(cx);
        check(w);
        assert!(
            w.find("schedule-targets")
                .label()
                .unwrap()
                .contains("Unmeasured account")
        );
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn preview_reloads_completion_and_rejects_a_replaced_target(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let h = open_size(cx, &owner, root.path(), 1280., 1100.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("checkin-all").is_some());
    cx.update_window(h, |_, w, cx| w.click("checkin-tab-schedule", cx))
        .unwrap();
    wait(cx, h, |w| w.try_find("schedule-edit-global").is_some());
    cx.update_window(h, |_, w, cx| {
        w.click("schedule-edit-global", cx);
        w.render_frame(cx);
        w.click("schedule-enabled", cx);
        w.render_frame(cx);
        let r = ccr_checkin::CheckinRecord::success(
            "measured".into(),
            Some("private-sentinel".into()),
            None,
        );
        checkin_repo::insert_record(&db, &r).unwrap();
        w.click("schedule-preview", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("schedule-summary").is_some());
    cx.update_window(h, |_, w, cx| {
        let all = labels(w);
        assert!(
            all.contains("1 participating") && all.contains("Excluded · Completed"),
            "{all}"
        );
        assert!(!all.contains("sentinel"));
        db.execute(
            "UPDATE checkin_accounts SET name='Replacement' WHERE id='measured'",
            [],
        )
        .unwrap();
        w.click("schedule-save", cx);
    })
    .unwrap();
    wait(cx, h, |w| w.try_find("schedule-changed").is_some());
    cx.update_window(h, |_, w, cx| {
        assert_eq!(w.find("schedule-save").disabled(), Some(true));
        w.click("schedule-cancel", cx);
        w.render_frame(cx);
        assert!(labels(w).contains("Global off"));
        w.remove_window();
    })
    .unwrap();
    assert!(checkin_repo::schedule::load(&db).unwrap().is_none());
    owner.shutdown();
}

#[gpui_kit::test]
fn save_correct_cancel_and_batch_overrides_use_the_reviewed_accounts(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let service = services(&owner, root.path());
    let h = open_services(cx, service.clone(), 1280., 1200.);
    let click = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(h, |_, w, cx| {
            w.render_frame(cx);
            assert!(w.try_find(id).is_some(), "Missing {id}: {}", labels(w));
            w.click(id, cx);
            w.render_frame(cx);
        })
        .unwrap();
    };
    click(cx, "nav-checkin");
    wait(cx, h, |w| w.try_find("checkin-all").is_some());
    click(cx, "checkin-tab-schedule");
    wait(cx, h, |w| w.try_find("schedule-edit-global").is_some());
    click(cx, "schedule-edit-global");
    click(cx, "schedule-enabled");
    let set_field = |cx: &mut TestAppContext, id: &'static str, value: &'static str| {
        cx.update_window(h, |_, w, cx| {
            w.click(id, cx);
            w.press("ctrl-a", cx);
            w.input(value, cx);
            w.render_frame(cx);
        })
        .unwrap();
    };
    set_field(cx, "schedule-start", "07:06");
    set_field(cx, "schedule-end", "12:15");
    set_field(cx, "schedule-retry", "4,12");
    set_field(cx, "schedule-parallel", "5");
    set_field(cx, "schedule-site", "6");
    click(cx, "schedule-save");
    assert!(
        cx.update_window(h, |_, w, _| labels(w).contains("per site"))
            .unwrap()
    );
    assert!(checkin_repo::schedule::load(&db).unwrap().is_none());
    set_field(cx, "schedule-site", "2");
    click(cx, "schedule-save");
    wait(cx, h, |w| {
        w.try_find("schedule-edit-global").is_some() && labels(w).contains("2 participating")
    });
    click(cx, "checkin-tab-accounts");
    click(cx, "checkin-pick-measured");
    click(cx, "checkin-pick-unmeasured");
    click(cx, "schedule-batch");
    click(cx, "schedule-off");
    click(cx, "schedule-save");
    wait(cx, h, |w| {
        w.try_find("checkin-account-1").is_some() && labels(w).matches("Account off").count() >= 2
    });
    click(cx, "checkin-account-1");
    wait(cx, h, |w| w.try_find("schedule-detail").is_some());
    click(cx, "schedule-detail");
    click(cx, "schedule-custom");
    cx.update_window(h, |_, w, _| {
        assert!(w.try_find("schedule-site").is_none());
        assert!(w.try_find("schedule-parallel").is_none());
    })
    .unwrap();
    click(cx, "schedule-catch");
    click(cx, "schedule-save");
    wait(cx, h, |w| {
        w.try_find("schedule-detail").is_some() && labels(w).contains("Override")
    });
    click(cx, "checkin-tab-schedule");
    wait(cx, h, |w| w.try_find("schedule-edit-global").is_some());
    cx.update_window(h, |_, w, cx| {
        let all = labels(w);
        for expected in [
            "1 participating",
            "07:06–12:15",
            "Temporary error retries 4, 12 min",
            "Total concurrency 5",
            "Per site 2",
            "Account off",
            "Override",
            "Catch up today Off",
        ] {
            assert!(all.contains(expected), "{expected}: {all}");
        }
        w.click("schedule-edit-global", cx);
        w.render_frame(cx);
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        w.press("escape", cx);
        w.render_frame(cx);
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert_eq!(w.find("schedule-edit-global").focused(), Some(true));
        for _ in 0..4 {
            w.press("tab", cx);
            w.render_frame(cx);
            if w.find("schedule-account-0").focused() == Some(true) {
                break;
            }
        }
        assert_eq!(w.find("schedule-account-0").focused(), Some(true));
        assert!(!all.contains("sentinel"));
        assert!(w.try_find("schedule-edit-account-unmeasured").is_some());
        w.click("schedule-edit-account-unmeasured", cx);
        w.render_frame(cx);
        let targets = w.find("schedule-targets");
        assert!(targets.label().unwrap().contains("Unmeasured account"));
        assert!(!targets.label().unwrap().contains("Desk account"));
        w.click("schedule-inherit", cx);
        w.render_frame(cx);
        w.click("schedule-cancel", cx);
        w.render_frame(cx);
        assert!(labels(w).contains("1 participating"));
        w.remove_window();
    })
    .unwrap();
    assert!(!root.path().join("checkin-crypto/crypto.key").exists());
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM checkin_records", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    owner.shutdown();
}
