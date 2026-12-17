use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub(super) fn balance_fixture(
    root: &std::path::Path,
) -> (std::net::TcpListener, rusqlite::Connection) {
    seed(root);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let path = root.join("checkin.db");
    let db = rusqlite::Connection::open(&path).unwrap();
    let crypto =
        ccr_core::core::LockManager::with_scoped_directory(&root.join("checkin-locks"), || {
            Ok(ccr_checkin::CryptoManager::new(&root.join("checkin-crypto")).unwrap())
        })
        .unwrap();
    db.execute("DELETE FROM checkin_accounts WHERE id='unmeasured'", [])
        .unwrap();
    db.execute(
        "UPDATE checkin_providers SET base_url=?1",
        [format!("http://{}", listener.local_addr().unwrap())],
    )
    .unwrap();
    db.execute(
        "UPDATE checkin_accounts SET cookies_json_encrypted=?1,api_user='7'",
        [crypto.encrypt(r#"{"session":"fixture-session"}"#).unwrap()],
    )
    .unwrap();
    (listener, db)
}

fn due_balance_request(root: &std::path::Path, db: &rusqlite::Connection) -> RequestKey {
    let account = checkin_repo::get_account_by_id(db, "measured")
        .unwrap()
        .unwrap();
    let provider = checkin_repo::get_provider_by_id(db, &account.provider_id).unwrap();
    let identity =
        ccr_checkin::account_manager::AccountIdentity::capture(&account, provider.as_ref());
    let storage =
        database::DbAccess::Pool(database::create_pool(&root.join("checkin.db"), None).unwrap());
    ccr_checkin::balance_policy::Plan::default()
        .change(Some(6), vec![(account.id, identity)])
        .unwrap()
        .save(&storage, chrono::Utc::now() - chrono::Duration::hours(7))
        .unwrap();
    RequestKey {
        environment: EnvironmentId::Local("fixture".into()),
        platform: Platform::Claude,
        generation: 42,
        request_id: 42,
    }
}

#[gpui_kit::test]
fn balance_tick_while_away_keeps_both_reports_accessible(cx: &mut TestAppContext) {
    use enrollment_tests::{expect_request, reply};
    use history_tests::click_control;
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let services = services(&owner, root.path()).with_checkin_loopback_fixture();
    let (listener, db) = balance_fixture(root.path());
    let h = open_services(cx, services.clone(), 1280., 800.);
    let navigate = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(h, |_, w, cx| {
            w.render_frame(cx);
            w.click(id, cx);
            w.render_frame(cx);
        })
        .unwrap()
    };
    navigate(cx, "nav-checkin");
    wait(cx, h, |w| w.try_find("checkin-all").is_some());
    click_control(cx, h, "checkin-all");
    click_control(cx, h, "checkin-entry-confirm");
    navigate(cx, "nav-usage");
    for (method, body) in [
        ("GET ", r#"{"success":true,"data":{"id":7}}"#),
        ("POST ", r#"{"success":true,"data":{"reward":"1 USD"}}"#),
        ("GET ", r#"{"success":true,"data":{"id":7,"balance":3}}"#),
    ] {
        reply(expect_request(&listener, method), body);
    }
    let executor = tokio::runtime::Runtime::new().unwrap();
    executor.block_on(services.wait_checkin_idle()).unwrap();
    executor
        .block_on(services.balance_tick(due_balance_request(root.path(), &db)))
        .unwrap();
    navigate(cx, "nav-checkin");
    wait(cx, h, |w| w.try_find("checkin-result-measured").is_some());
    for (tab, expected) in [
        ("job-report-manual", "1 USD"),
        ("job-report-background", "refreshed within 30 seconds"),
        ("job-report-manual", "1 USD"),
    ] {
        click_control(cx, h, tab);
        cx.update_window(h, |_, w, _| {
            assert!(
                w.find("checkin-result-measured")
                    .label()
                    .unwrap()
                    .contains(expected)
            );
        })
        .unwrap();
    }
    assert!(matches!(listener.accept(),Err(e) if e.kind() == std::io::ErrorKind::WouldBlock));
    cx.update_window(h, |_, w, _| w.remove_window()).unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn interleaved_pause_and_empty_balance_cycle_refresh_the_saved_deadline(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let services = services(&owner, root.path()).with_checkin_loopback_fixture();
    let (listener, db) = balance_fixture(root.path());
    let h = open_services(cx, services.clone(), 1280., 800.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("balance-schedule")
            .is_some_and(|b| b.label().unwrap().contains("off"))
    });
    let key = due_balance_request(root.path(), &db);
    db.execute("UPDATE checkin_accounts SET enabled=0", [])
        .unwrap();
    // 暂停签到和无可采样账户的周期都没有任务明细，观察者一次只收到最新状态。
    services.pause_checkins(true);
    tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(services.balance_tick(key))
        .unwrap();
    assert!(services.checkin_operation_state().background_job.is_none());
    // 尚未消费后台完成事件时，切页和打开工具会先同步最新操作状态。
    cx.update_window(h, |_, w, cx| {
        for tab in [
            "checkin-tab-accounts",
            "checkin-tab-transfer",
            "checkin-tab-overview",
        ] {
            w.click(tab, cx);
            w.render_frame(cx);
        }
    })
    .unwrap();
    wait(cx, h, |w| {
        w.try_find("balance-schedule")
            .is_some_and(|b| b.label().unwrap().contains("Next"))
    });
    assert!(matches!(listener.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock));
    cx.update_window(h, |_, w, _| w.remove_window()).unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn interleaved_checkin_and_sampling_keep_manual_confirmation_and_all_reports(
    cx: &mut TestAppContext,
) {
    use crate::runtime::checkin::OperationError;
    use ccr_checkin::schedule::{Book, Edit, Schedule};
    use chrono::{Local, TimeZone};
    use enrollment_tests::{expect_request, reply};
    use history_tests::click_control;
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let services = services(&owner, root.path()).with_checkin_loopback_fixture();
    let (listener, db) = balance_fixture(root.path());
    services.set_checkin_at(
        Local
            .with_ymd_and_hms(2099, 1, 5, 12, 0, 0)
            .earliest()
            .unwrap(),
    );
    let h = open_services(cx, services.clone(), 1280., 1000.);
    let navigate = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(h, |_, w, cx| {
            w.render_frame(cx);
            w.click(id, cx);
            w.render_frame(cx);
        })
        .unwrap()
    };
    navigate(cx, "nav-checkin");
    wait(cx, h, |w| w.try_find("checkin-refresh-balances").is_some());
    click_control(cx, h, "checkin-refresh-balances");
    let confirm = "checkin-entry-confirm";
    wait(cx, h, |w| w.try_find(confirm).is_some());

    // 两个计划均在手动确认打开后到期。用回环站点锁住预检，让点击发生在忙碌状态渲染之前。
    let storage = database::DbAccess::Pool(
        database::create_pool(&root.path().join("checkin.db"), None).unwrap(),
    );
    Book::read(
        &db,
        &checkin_repo::get_all_accounts(&db).unwrap(),
        &checkin_repo::get_all_providers(&db).unwrap(),
    )
    .unwrap()
    .save(
        &storage,
        &Edit::Global(Schedule {
            enabled: true,
            ..Default::default()
        }),
    )
    .unwrap();
    let key = due_balance_request(root.path(), &db);
    let executor = tokio::runtime::Runtime::new().unwrap();
    let background = services.clone();
    let checkin_key = key.clone();
    let cycle = executor.spawn(async move { background.checkin_tick(checkin_key).await });
    let probe = expect_request(&listener, "GET ");
    assert_eq!(
        executor.block_on(services.balance_tick(key.clone())),
        Err(OperationError::Busy)
    );
    cx.update_window(h, |_, w, cx| {
        assert_ne!(w.find(confirm).disabled(), Some(true));
        w.click(confirm, cx);
        w.render_frame(cx);
        assert!(w.try_find(confirm).is_some());
        assert!(
            w.find("checkin-admission-error")
                .label()
                .unwrap()
                .contains("Try again")
        );
    })
    .unwrap();
    reply(probe, r#"{"success":true,"data":{"id":7}}"#);
    reply(
        expect_request(&listener, "POST "),
        r#"{"success":true,"data":{"reward":"9 USD"}}"#,
    );
    reply(
        expect_request(&listener, "GET "),
        r#"{"success":true,"data":{"id":7,"balance":3}}"#,
    );
    executor.block_on(cycle).unwrap().unwrap();
    executor.block_on(services.balance_tick(key)).unwrap();
    wait(cx, h, |w| {
        w.try_find(confirm)
            .is_some_and(|b| b.disabled() != Some(true))
    });
    click_control(cx, h, confirm);
    executor.block_on(services.wait_checkin_idle()).unwrap();
    navigate(cx, "checkin-tab-accounts");
    navigate(cx, "checkin-tab-overview");
    wait(cx, h, |w| {
        w.try_find("checkin-balance-summary")
            .is_some_and(|b| b.label().unwrap().contains("Today 1/1"))
            && w.try_find("balance-schedule")
                .is_some_and(|b| b.label().unwrap().contains("Next"))
    });
    navigate(cx, "nav-usage");
    navigate(cx, "nav-checkin");
    wait(cx, h, |w| w.try_find("job-report-manual").is_some());
    for (tab, expected) in [
        ("job-report-manual", "refreshed within 30 seconds"),
        ("job-report-checkin", "9 USD"),
        ("job-report-background", "refreshed within 30 seconds"),
        ("job-report-checkin", "9 USD"),
    ] {
        click_control(cx, h, tab);
        cx.update_window(h, |_, w, _| {
            assert!(
                w.find("checkin-result-measured")
                    .label()
                    .unwrap()
                    .contains(expected)
            );
        })
        .unwrap();
    }
    assert!(matches!(listener.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock));
    cx.update_window(h, |_, w, _| w.remove_window()).unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn balance_tick_keeps_manual_confirmation_until_admitted(cx: &mut TestAppContext) {
    balance_tick_during_confirmation(cx, Confirm::Job);
}

#[gpui_kit::test]
fn balance_tick_keeps_cdk_draft_on_cancel(cx: &mut TestAppContext) {
    balance_tick_during_confirmation(cx, Confirm::Cdk);
}

#[gpui_kit::test]
fn balance_tick_keeps_export_confirmation_until_admitted(cx: &mut TestAppContext) {
    balance_tick_during_confirmation(cx, Confirm::Export);
}

#[gpui_kit::test]
fn balance_tick_keeps_alert_amount_until_admitted(cx: &mut TestAppContext) {
    balance_tick_during_confirmation(cx, Confirm::Threshold);
}

#[gpui_kit::test]
fn balance_tick_keeps_enrollment_review_until_admitted(cx: &mut TestAppContext) {
    balance_tick_during_confirmation(cx, Confirm::Enrollment);
}

#[gpui_kit::test]
fn balance_tick_keeps_token_review_and_later_refresh_uses_its_own_quota(cx: &mut TestAppContext) {
    balance_tick_during_confirmation(cx, Confirm::Token);
}

#[gpui_kit::test]
fn balance_tick_keeps_schedule_preview_until_admitted(cx: &mut TestAppContext) {
    balance_tick_during_confirmation(cx, Confirm::Schedule);
}

#[gpui_kit::test]
fn balance_tick_requires_new_schedule_review_after_account_update(cx: &mut TestAppContext) {
    balance_tick_during_confirmation(cx, Confirm::UpdatedSchedule);
}

#[gpui_kit::test]
fn balance_tick_keeps_catalog_selection_until_admitted(cx: &mut TestAppContext) {
    balance_tick_during_confirmation(cx, Confirm::Catalog);
}

enum Confirm {
    Job,
    Cdk,
    Export,
    Threshold,
    Enrollment,
    Token,
    Schedule,
    Catalog,
    UpdatedSchedule,
}

impl Confirm {
    fn prepare(
        &self,
        cx: &mut TestAppContext,
        h: gpui_kit::AnyWindowHandle,
        exported: &std::path::Path,
        listener: &std::net::TcpListener,
    ) -> &'static str {
        use history_tests::click_control;
        wait(cx, h, |w| w.try_find("checkin-all").is_some());
        match self {
            Confirm::Catalog => {
                click_control(cx, h, "checkin-tab-providers");
                click_control(cx, h, "catalog-search");
                cx.update_window(h, |_, w, cx| {
                    w.input("anyrouter", cx);
                    w.render_frame(cx);
                })
                .unwrap();
                "catalog-action-builtin-anyrouter"
            }
            Confirm::Schedule | Confirm::UpdatedSchedule => {
                click_control(cx, h, "checkin-tab-schedule");
                wait(cx, h, |w| w.try_find("schedule-edit-global").is_some());
                for id in [
                    "schedule-edit-global",
                    "schedule-enabled",
                    "schedule-preview",
                ] {
                    click_control(cx, h, id);
                }
                wait(cx, h, |w| w.try_find("schedule-summary").is_some());
                "schedule-save"
            }
            Confirm::Enrollment => {
                click_control(cx, h, "checkin-tab-providers");
                click_control(cx, h, "checkin-provider-add-0");
                click_control(cx, h, "enroll-cookie");
                cx.update_window(h, |_, w, cx| {
                    w.input("New desk account", cx);
                    w.press("tab", cx);
                    w.input("fixture-session", cx);
                    w.render_frame(cx);
                })
                .unwrap();
                click_control(cx, h, "enroll-skip");
                "checkin-save"
            }
            Confirm::Token => {
                click_control(cx, h, "checkin-tab-providers");
                click_control(cx, h, "checkin-provider-add-0");
                click_control(cx, h, "enroll-token");
                let token = format!("nap_{}", "i".repeat(43));
                cx.update_window(h, |_, w, cx| {
                    w.input("New token account", cx);
                    w.press("tab", cx);
                    w.input(&token, cx);
                    w.press("tab", cx);
                    w.input("123456", cx);
                    w.render_frame(cx);
                })
                .unwrap();
                click_control(cx, h, "enroll-test");
                enrollment_tests::reply(
                    enrollment_tests::request(
                        listener,
                        "GET /api/user/self ",
                        &format!("authorization: Bearer {token}"),
                    ),
                    r#"{"success":true,"data":{"id":123456}}"#,
                );
                wait(cx, h, |w| w.try_find("enroll-verified").is_some());
                "checkin-save"
            }
            Confirm::Threshold => {
                enter_accounts(cx, h);
                click_control(cx, h, "checkin-account-0");
                click_control(cx, h, "balance-rule-add");
                click_control(cx, h, "balance-limit-input");
                cx.update_window(h, |_, w, cx| {
                    w.input("10.5", cx);
                    w.render_frame(cx);
                })
                .unwrap();
                "balance-limit-save"
            }
            Confirm::Export => {
                click_control(cx, h, "checkin-tab-transfer");
                click_control(cx, h, "checkin-choose-destination");
                cx.simulate_new_path_selection(|_| Some(exported.to_owned()));
                cx.run_until_parked();
                click_control(cx, h, "checkin-export");
                "checkin-tools-confirm"
            }
            Confirm::Cdk => {
                enter_accounts(cx, h);
                click_control(cx, h, "checkin-account-0");
                click_control(cx, h, "checkin-detail-cdk");
                click_control(cx, h, "checkin-cdk-credentials");
                cx.update_window(h, |_, w, cx| {
                    w.input(r#"{"x666_access_token":"fixture"}"#, cx)
                })
                .unwrap();
                click_control(cx, h, "checkin-cdk-save");
                "checkin-entry-confirm"
            }
            Confirm::Job => {
                click_control(cx, h, "checkin-all");
                "checkin-entry-confirm"
            }
        }
    }

    fn verify(
        &self,
        cx: &mut TestAppContext,
        h: gpui_kit::AnyWindowHandle,
        exported: &std::path::Path,
        listener: &std::net::TcpListener,
    ) {
        use enrollment_tests::{expect_request, reply};
        match self {
            Confirm::UpdatedSchedule => {
                wait(cx, h, |w| {
                    w.try_find("schedule-edit-global").is_some() && labels(w).contains("Global off")
                });
            }
            Confirm::Catalog => {
                wait(cx, h, |w| {
                    w.try_find("checkin-enrollment-target")
                        .is_some_and(|target| {
                            target
                                .label()
                                .is_some_and(|name| name.contains("anyrouter.top"))
                        })
                });
            }
            Confirm::Schedule => {
                wait(cx, h, |w| {
                    w.try_find("schedule-edit-global").is_some()
                        && labels(w).contains("1 participating")
                });
            }
            Confirm::Enrollment => {
                wait(cx, h, |w| w.try_find("enroll-first-checkin").is_some());
            }
            Confirm::Token => {
                use history_tests::click_control;
                let token = format!("nap_{}", "i".repeat(43));
                wait(cx, h, |w| w.try_find("enroll-first-checkin").is_some());
                click_control(cx, h, "checkin-balance");
                click_control(cx, h, "checkin-entry-confirm");
                reply(
                    enrollment_tests::request(
                        listener,
                        "GET /api/user/self ",
                        &format!("authorization: Bearer {token}"),
                    ),
                    r#"{"success":true,"data":{"id":123456,"quota":100,"used_quota":22}}"#,
                );
                let unit = format!("quota · http://{}", listener.local_addr().unwrap());
                wait(cx, h, |w| {
                    w.try_find("balance-rule-add")
                        .is_some_and(|b| b.disabled() != Some(true))
                        && labels(w).contains(&unit)
                });
                click_control(cx, h, "balance-rule-add");
                click_control(cx, h, "balance-limit-input");
                cx.update_window(h, |_, w, cx| {
                    w.input("100.001", cx);
                    w.render_frame(cx);
                })
                .unwrap();
                click_control(cx, h, "balance-limit-save");
                wait(cx, h, |w| {
                    w.try_find("balance-rule-site-quota").is_some_and(|b| {
                        b.label()
                            .is_some_and(|l| l.contains(&format!("100.001 {unit}")))
                    })
                });
                cx.update_window(h, |_, w, _| {
                    let visible = labels(w);
                    assert!(!visible.contains(&token) && !visible.contains("123456"));
                })
                .unwrap();
            }
            Confirm::Threshold => {
                wait(cx, h, |w| {
                    w.try_find("balance-rule-USD")
                        .is_some_and(|b| b.label().is_some_and(|l| l.contains("10.5 USD")))
                        && w.try_find("balance-limit-save").is_none()
                });
            }
            Confirm::Export => {
                wait(cx, h, |w| w.try_find("checkin-export-receipt").is_some());
                assert!(exported.is_file());
            }
            Confirm::Cdk => {
                wait(cx, h, |w| w.try_find("checkin-cdk-saved").is_some());
            }
            Confirm::Job => {
                reply(
                    expect_request(listener, "GET "),
                    r#"{"success":true,"data":{"id":7}}"#,
                );
                reply(
                    expect_request(listener, "POST "),
                    r#"{"success":true,"data":{"reward":"1 USD"}}"#,
                );
                wait(cx, h, |w| {
                    w.try_find("checkin-result-measured")
                        .is_some_and(|b| b.label().is_some_and(|l| l.contains("1 USD")))
                });
            }
        }
    }
}

fn balance_tick_during_confirmation(cx: &mut TestAppContext, case: Confirm) {
    use enrollment_tests::{expect_request, reply};
    use history_tests::click_control;
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let services = services(&owner, root.path()).with_checkin_loopback_fixture();
    let (listener, db) = balance_fixture(root.path());
    if matches!(case, Confirm::Schedule | Confirm::UpdatedSchedule) {
        // 核对保存前的采样竞态。固定在默认签到窗口之前，避免保存后已经到期的补签先发请求。
        use chrono::{Local, TimeZone};
        services.set_checkin_at(
            Local
                .with_ymd_and_hms(2099, 1, 5, 7, 0, 0)
                .earliest()
                .unwrap(),
        );
    }
    if matches!(case, Confirm::Cdk) {
        let mut provider = CheckinProvider::new("Rewards".into(), "https://x666.me".into());
        provider.builtin_id = Some("builtin-x666".into());
        checkin_repo::insert_provider(&db, &provider).unwrap();
        let mut account = checkin_repo::get_account_by_id(&db, "measured")
            .unwrap()
            .unwrap();
        account.id = "cdk".into();
        account.provider_id = provider.id;
        account.created_at = at("2024-02-02T00:00:00Z");
        account.extra_config = "{}".into();
        checkin_repo::insert_account(&db, &account).unwrap();
    }
    let h = open_services(cx, services.clone(), 1280., 1000.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    let exported = root.path().join("fixture-export.json");
    let confirm = case.prepare(cx, h, &exported, &listener);
    // 让采样先领取执行权，停在 HTTP 响应之前。当前帧尚未消费运行时状态。
    let executor = tokio::runtime::Runtime::new().unwrap();
    let key = due_balance_request(root.path(), &db);
    let background = services.clone();
    let cycle = executor.spawn(async move { background.balance_tick(key).await });
    let stream = expect_request(&listener, "GET ");
    assert!(services.checkin_operation_state().busy);
    cx.update_window(h, |_, w, cx| {
        assert_ne!(w.find(confirm).disabled(), Some(true));
        w.click(confirm, cx);
        w.render_frame(cx);
        assert!(w.try_find(confirm).is_some());
        if matches!(case, Confirm::Schedule | Confirm::UpdatedSchedule) {
            assert!(w.try_find("schedule-summary").is_some());
        }
        assert!(
            w.find("checkin-admission-error")
                .label()
                .unwrap()
                .contains("Try again")
        );
        if matches!(case, Confirm::Enrollment | Confirm::Token) {
            // 运行时忙碌尚未渲染，拒绝受理时不能切成保存中。
            assert_ne!(w.find(confirm).disabled(), Some(true));
        }
    })
    .unwrap();
    wait(cx, h, |w| w.find(confirm).disabled() == Some(true));
    let cancel = match case {
        Confirm::Threshold => Some("balance-limit-cancel"),
        Confirm::Enrollment | Confirm::Token => Some("checkin-cancel-edit"),
        Confirm::Schedule | Confirm::UpdatedSchedule => Some("schedule-cancel"),
        Confirm::Job | Confirm::Cdk => Some("checkin-cancel-delete"),
        Confirm::Export => Some("checkin-tools-cancel"),
        Confirm::Catalog => None,
    };
    if let Some(id) = cancel {
        cx.update_window(h, |_, w, _| assert_ne!(w.find(id).disabled(), Some(true)))
            .unwrap();
    }
    if matches!(case, Confirm::Cdk) {
        click_control(cx, h, "checkin-cancel-delete");
        cx.update_window(h, |_, w, _| {
            assert!(w.try_find("checkin-confirmation").is_none());
            assert!(w.try_find("checkin-cdk-save").is_some());
        })
        .unwrap();
    }
    // 策略预览绑定整行版本。让该例保留旧样本以验证原预览可重试，行变化仍须重新核对。
    let response = if matches!(case, Confirm::Schedule) {
        r#"{"success":false}"#
    } else {
        r#"{"success":true,"data":{"id":7,"balance":3}}"#
    };
    reply(stream, response);
    executor.block_on(cycle).unwrap().unwrap();
    if matches!(case, Confirm::Cdk) {
        wait(cx, h, |w| {
            w.try_find("checkin-cdk-save")
                .is_some_and(|b| b.disabled() != Some(true))
        });
        click_control(cx, h, "checkin-cdk-save");
    }
    if matches!(case, Confirm::UpdatedSchedule) {
        wait(cx, h, |w| {
            w.try_find("checkin-status").is_none() && w.try_find("schedule-changed").is_some()
        });
        cx.update_window(h, |_, w, _| {
            assert_eq!(w.find(confirm).disabled(), Some(true))
        })
        .unwrap();
        click_control(cx, h, "schedule-cancel");
    } else {
        wait(cx, h, |w| {
            w.try_find(confirm)
                .is_some_and(|b| b.disabled() != Some(true))
        });
        if matches!(case, Confirm::Enrollment) {
            click_control(cx, h, "enroll-back");
            click_control(cx, h, "enroll-skip");
        }
        assert!(!exported.exists());
        click_control(cx, h, confirm);
    }
    case.verify(cx, h, &exported, &listener);
    cx.update_window(h, |_, w, _| {
        assert!(w.try_find("checkin-admission-error").is_none());
    })
    .unwrap();
    assert!(matches!(listener.accept(),Err(e) if e.kind() == std::io::ErrorKind::WouldBlock));
    if matches!(case, Confirm::Schedule) {
        // 已确认开启后再推进到午间。当日补签只发一次预查，明确要求验证时不能提交。
        services.set_checkin_at(services.checkin_now() + chrono::Duration::hours(5));
        cx.executor().advance_clock(Duration::from_secs(61));
        wait(cx, h, |_| {
            let state = services.checkin_operation_state();
            state.busy
                && state
                    .background_job
                    .as_ref()
                    .is_some_and(|job| job.scheduled)
        });
        reply(
            expect_request(&listener, "GET /api/user/self "),
            r#"{"success":true,"message":"Turnstile token is empty","data":{"id":7}}"#,
        );
        executor.block_on(services.wait_checkin_idle()).unwrap();
        let state = services.checkin_operation_state();
        let report = state.background_job.as_ref().unwrap();
        assert!(report.scheduled);
        assert_eq!(report.items[0].error_code.as_deref(), Some("cf_blocked"));
        assert!(matches!(listener.accept(),Err(e) if e.kind() == std::io::ErrorKind::WouldBlock));
    }
    cx.update_window(h, |_, w, _| w.remove_window()).unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn filtered_header_selection_and_row_use_confirmed_ids_and_return_to_credential_result(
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
        "UPDATE checkin_accounts SET cookies_json_encrypted=?1",
        [encrypted],
    )
    .unwrap();
    let requests = Arc::new(AtomicUsize::new(0));
    let count = requests.clone();
    let (resume, returned) = tokio::sync::oneshot::channel();
    let server = http.spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buffer = [0; 4096];
        let n = stream.read(&mut buffer).await.unwrap();
        assert!(
            std::str::from_utf8(&buffer[..n])
                .unwrap()
                .starts_with("GET /api/user/self")
        );
        count.fetch_add(1, Ordering::SeqCst);
        // 切页期间必须保持任务进行中，否则再次进入时会按默认路径打开总览。
        returned.await.unwrap();
        stream
            .write_all(
                b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .await
            .unwrap();
    });
    let retained = services(&owner, root.path()).with_checkin_loopback_fixture();
    let handle = open_services(cx, retained.clone(), 1280., 800.);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(2), |w, _| {
        w.try_find("checkin-all").is_some()
    })
    .await;
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click("checkin-tab-accounts", cx);
        w.render_frame(cx);
        w.click("checkin-search", cx);
        w.input("Desk", cx);
        w.render_frame(cx);
        w.click("checkin-all", cx);
        w.render_frame(cx);
        let all = w.find("checkin-confirmation");
        let notice = all.label().unwrap();
        assert!(
            notice.contains("2 accounts")
                && notice.contains("Unmeasured account")
                && notice.contains("Desk account")
                && notice.contains("Fixture provider")
        );
        w.click("checkin-cancel-delete", cx);
        w.render_frame(cx);
        w.click("checkin-pick-measured", cx);
        w.render_frame(cx);
        w.click("checkin-selected-run", cx);
        w.render_frame(cx);
        let selected = w.find("checkin-confirmation");
        assert!(
            selected.label().unwrap().contains("Desk account")
                && !selected.label().unwrap().contains("Unmeasured")
        );
        w.click("checkin-cancel-delete", cx);
        w.render_frame(cx);
        assert_eq!(requests.load(Ordering::SeqCst), 0);
        w.click("checkin-refresh-measured", cx);
        w.render_frame(cx);
        assert!(
            w.find("checkin-confirmation")
                .label()
                .unwrap()
                .contains("(measured)")
        );
        w.click("checkin-entry-confirm", cx);
        w.render_frame(cx);
        w.click("checkin-all", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-confirmation").is_none());
        w.click("nav-usage", cx);
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    assert!(retained.checkin_operation_state().busy);
    resume.send(()).unwrap();
    cx.wait_for(handle, Duration::from_secs(2), |w, _| {
        let state = retained.checkin_operation_state();
        if !state.busy {
            assert!(
                state
                    .last_job
                    .as_ref()
                    .is_some_and(|r| r.items[0].error_code.as_deref() == Some("cookie_expired")),
                "terminal: {:?}, status {:?}, requests {}",
                state.result,
                state.last_job,
                requests.load(Ordering::SeqCst)
            );
        }
        w.try_find("result-edit-measured").is_some()
    })
    .await;
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert!(
            w.find("checkin-result-measured")
                .label()
                .unwrap()
                .contains("cookie_expired")
        );
        assert_eq!(
            w.find("checkin-result-measured").role(),
            Some(gpui_kit::Role::Group)
        );
        assert_eq!(
            w.find("result-edit-measured").label(),
            Some("Edit credentials · Desk account · Fixture provider")
        );
        w.click("result-edit-measured", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(2), |w, _| {
        w.try_find("checkin-save").is_some() && w.try_find("checkin-credential-loading").is_none()
    })
    .await;
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click("checkin-save", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(2), |w, _| {
        let state = retained.checkin_operation_state();
        assert!(
            !matches!(state.result, Some(Err(_))),
            "save error {:?}",
            state.result
        );
        w.try_find("result-edit-measured").is_some()
            && w.try_find("checkin-pick-measured").is_some()
    })
    .await;
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert_eq!(w.find("result-edit-measured").focused(), Some(true));
        assert!(!labels(w).contains("private-test-value"));
        conn.execute("UPDATE checkin_accounts SET cookies_json_encrypted='invalid-test-ciphertext' WHERE id='measured'", []).unwrap();
        w.click("checkin-read",cx);
    }).unwrap();
    wait(cx, handle, |w| {
        w.try_find("checkin-refresh-measured").is_some()
            && w.try_find("result-edit-measured").is_none()
    });
    cx.update_window(handle, |_, w, cx| {
        w.click("checkin-refresh-measured", cx);
        w.render_frame(cx);
        w.click("checkin-entry-confirm", cx);
    })
    .unwrap();
    wait(cx, handle, |w| {
        assert_eq!(w.find("checkin-tab-accounts").label(), Some("Accounts"));
        w.try_find("checkin-result-measured")
            .and_then(|n| n.label().map(|v| v.contains("crypto_error")))
            == Some(true)
            && w.try_find("result-edit-measured").is_some()
    });
    cx.update_window(handle, |_, w, cx| {
        assert!(
            w.find("checkin-result-measured")
                .label()
                .unwrap()
                .contains("Restore the original device key")
        );
        w.click("result-edit-measured", cx);
    })
    .unwrap();
    wait(cx, handle, |w| {
        w.try_find("checkin-credential-read-error").is_some()
    });
    cx.update_window(handle, |_, w, cx| {
        w.click("checkin-cancel-edit", cx);
        w.render_frame(cx);
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert_eq!(w.find("result-edit-measured").focused(), Some(true));
        conn.execute(
            "UPDATE checkin_accounts SET created_at='2026-01-02 00:00:00' WHERE id='measured'",
            [],
        )
        .unwrap();
        w.click("checkin-read", cx);
    })
    .unwrap();
    wait(cx, handle, |w| {
        w.try_find("checkin-refresh-measured").is_some()
    });
    cx.update_window(handle, |_, w, _| {
        assert!(w.try_find("result-edit-measured").is_none());
        w.remove_window();
    })
    .unwrap();
    http.block_on(async {
        tokio::time::timeout(Duration::from_secs(3), server)
            .await
            .unwrap()
            .unwrap()
    });
    assert_eq!(requests.load(Ordering::SeqCst), 1);
    owner.shutdown();
}

#[gpui_kit::test]
async fn selected_balance_action_explains_an_all_disabled_selection(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute(
        "UPDATE checkin_accounts SET enabled=0 WHERE id='measured'",
        [],
    )
    .unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let handle = open(cx, &owner, root.path());
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, handle);
    cx.update_window(handle, |_, w, cx| {
        w.click("checkin-read", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-status").is_some());
        assert_eq!(w.find("checkin-tab-accounts").label(), Some("Accounts"));
    })
    .unwrap();
    wait(cx, handle, |w| {
        w.try_find("checkin-pick-measured").is_some()
    });
    cx.update_window(handle, |_, w, cx| {
        w.click("checkin-pick-measured", cx);
        w.render_frame(cx);
        w.click("checkin-selected-balances", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-confirmation").is_none());
        assert!(
            w.find("checkin-selection-hint")
                .label()
                .unwrap()
                .contains("No enabled accounts selected")
        );
        w.click("checkin-pick-unmeasured", cx);
        w.render_frame(cx);
        w.click("checkin-selected-balances", cx);
        w.render_frame(cx);
        let notice = w.find("checkin-confirmation").label().unwrap().to_owned();
        assert!(notice.contains("Unmeasured account") && !notice.contains("Desk account"));
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}
