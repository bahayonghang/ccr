use super::*;

#[gpui_kit::test]
fn detail_identity_change_discards_the_open_cdk_draft(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute("UPDATE checkin_providers SET builtin_id='builtin-x666', base_url='https://x666.me' WHERE id='provider-1'",[]).unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let h = open_size(cx, &owner, root.path(), 1280., 1000.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, h);
    click_control(cx, h, "checkin-account-1");
    click_control(cx, h, "checkin-detail-cdk");
    click_control(cx, h, "checkin-cdk-credentials");
    cx.update_window(h, |_, w, cx| {
        w.input("old-draft-sentinel", cx);
        w.render_frame(cx);
        assert!(w.try_find("checkin-cdk-save").is_some());
    })
    .unwrap();
    for user in ["other-user", "checkin-secret-sentinel"] {
        db.execute(
            "UPDATE checkin_accounts SET api_user=?1 WHERE id='measured'",
            [user],
        )
        .unwrap();
        click_control(cx, h, "checkin-read");
        wait_ui(cx, h, |w| w.try_find("checkin-calendar-summary").is_some());
        cx.update_window(h, |_, w, _| {
            assert!(w.try_find("checkin-detail-cdk").is_some());
            assert!(w.try_find("checkin-cdk-save").is_none());
            assert!(w.try_find("checkin-cdk-recharge").is_none());
        })
        .unwrap();
    }
    cx.update_window(h, |_, w, _| w.remove_window()).unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn detail_identity_change_discards_the_previous_action_error(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let h = open_size(cx, &owner, root.path(), 1280., 800.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, h);
    click_control(cx, h, "checkin-account-1");
    click_control(cx, h, "checkin-detail-connection");
    click_control(cx, h, "checkin-entry-confirm");
    wait_ui(cx, h, |w| {
        w.try_find("checkin-operation-status").is_some()
            && w.try_find("checkin-calendar-summary").is_some()
    });
    for cookies in ["other-cookies", "checkin-secret-sentinel"] {
        db.execute(
            "UPDATE checkin_accounts SET cookies_json_encrypted=?1 WHERE id='measured'",
            [cookies],
        )
        .unwrap();
        click_control(cx, h, "checkin-read");
        wait_ui(cx, h, |w| w.try_find("checkin-calendar-summary").is_some());
        cx.update_window(h, |_, w, _| {
            assert!(w.try_find("checkin-detail").is_some());
            assert!(w.try_find("checkin-operation-status").is_none());
        })
        .unwrap();
    }
    cx.update_window(h, |_, w, _| w.remove_window()).unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn detail_switch_clears_the_previous_accounts_action_error(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let owner = RuntimeOwner::new().unwrap();
    let h = open_size(cx, &owner, root.path(), 1280., 800.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, h);
    click_control(cx, h, "checkin-account-1");
    click_control(cx, h, "checkin-detail-connection");
    click_control(cx, h, "checkin-entry-confirm");
    wait_ui(cx, h, |w| {
        w.try_find("checkin-operation-status").is_some()
            && w.try_find("checkin-calendar-summary").is_some()
    });
    click_control(cx, h, "checkin-account-0");
    wait_ui(cx, h, |w| w.try_find("checkin-calendar-summary").is_some());
    cx.update_window(h, |_, w, _| {
        assert!(
            w.find("checkin-detail")
                .label()
                .unwrap()
                .contains("Unmeasured")
        );
        assert!(w.try_find("checkin-operation-status").is_none());
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn detail_keeps_the_full_name_and_deletes_only_the_current_account(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let name = "Account with a long readable name ".repeat(8) + "final word";
    db.execute(
        "UPDATE checkin_accounts SET name=?1 WHERE id='measured'",
        [&name],
    )
    .unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let h = open_size(cx, &owner, root.path(), 960., 640.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        crate::shell::open_destination(w, "nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, h);
    click_control(cx, h, "checkin-pick-unmeasured");
    click_control(cx, h, "checkin-account-1");
    wait_ui(cx, h, |w| w.try_find("checkin-calendar-summary").is_some());
    cx.update_window(h, |_, w, _| {
        let detail = w.find("checkin-detail");
        assert!(detail.label().unwrap().contains(&name));
        assert!(detail.label().unwrap().contains("Stale"));
        assert!(
            w.find("checkin-danger")
                .label()
                .unwrap()
                .contains("balance history")
        );
        assert!(!labels(w).contains("checkin-secret-sentinel"));
    })
    .unwrap();
    click_control(cx, h, "checkin-detail-delete");
    cx.update_window(h, |_, w, _| {
        let confirm = w.find("checkin-confirmation");
        assert!(confirm.label().unwrap().contains("final word"));
        assert!(!confirm.label().unwrap().contains("Unmeasured"));
    })
    .unwrap();
    click_control(cx, h, "checkin-cancel-delete");
    assert!(!root.path().join("checkin-crypto").exists());
    click_control(cx, h, "checkin-detail-delete");
    click_control(cx, h, "checkin-confirm-delete");
    wait_ui(cx, h, |w| {
        w.try_find("checkin-tools-result").is_some() && w.try_find("checkin-account-0").is_some()
    });
    cx.update_window(h, |_, w, _| {
        assert!(w.try_find("checkin-detail").is_none());
        assert!(w.try_find("checkin-calendar-summary").is_none());
        assert!(
            w.find("checkin-account-0")
                .label()
                .unwrap()
                .contains("Unmeasured")
        );
        w.remove_window();
    })
    .unwrap();
    let remaining = checkin_repo::get_all_accounts(&db).unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, "unmeasured");
    owner.shutdown();
}

#[gpui_kit::test]
fn historical_already_checked_reasons_use_the_attempt_day_without_rewriting_messages(
    cx: &mut TestAppContext,
) {
    use crate::{locales::Language, runtime::preferences::DesktopPreferences};
    use ccr_db::models::checkin::CheckinRecord;
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let cases = [
        ("local", "今日已签到", "当日已签"),
        ("probe", "今日已签到（远程预查）", "当日已签（远程预查）"),
        ("custom", "站点已确认记录", "站点已确认记录"),
    ];
    for (id, raw, _) in cases {
        let mut record = CheckinRecord::already_checked_in("measured".into(), Some(raw.into()));
        record.id = id.into();
        record.checked_in_at = at("2025-04-02T06:00:00Z");
        checkin_repo::insert_record(&db, &record).unwrap();
    }
    let owner = RuntimeOwner::new().unwrap();
    let h = open_preferences(
        cx,
        services(&owner, root.path()),
        1280.,
        800.,
        DesktopPreferences {
            language: Language::Chinese,
            ..Default::default()
        },
    );
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, h);
    click_control(cx, h, "checkin-tab-records");
    wait_ui(cx, h, |w| {
        w.try_find("checkin-record-fields-local").is_some()
    });
    cx.update_window(h, |_, w, _| {
        for (id, _, expected) in cases {
            let field = w.find(format!("checkin-record-fields-{id}"));
            assert_eq!(field.label().unwrap(), format!("原因 {expected}"));
        }
        w.remove_window();
    })
    .unwrap();
    let saved = checkin_repo::get_records_by_account(&db, "measured", 3).unwrap();
    for (id, raw, _) in cases {
        let record = saved.iter().find(|row| row.id == id).unwrap();
        assert_eq!(record.message.as_deref(), Some(raw));
    }
    owner.shutdown();
}

#[gpui_kit::test]
fn detail_uses_the_selected_day_when_the_last_checkin_time_is_absent(cx: &mut TestAppContext) {
    use crate::{locales::Language, runtime::preferences::DesktopPreferences};
    use ccr_db::models::checkin::CheckinRecord;
    use chrono::{Datelike, Local, Months, TimeZone};
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let date = Local::now()
        .date_naive()
        .with_day(1)
        .unwrap()
        .checked_sub_months(Months::new(1))
        .unwrap();
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let mut previous = CheckinRecord::already_checked_in("unmeasured".into(), None);
    previous.checked_in_at = Local
        .from_local_datetime(&date.and_hms_opt(12, 0, 0).unwrap())
        .single()
        .unwrap()
        .to_utc();
    checkin_repo::insert_record(&db, &previous).unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let h = open_preferences(
        cx,
        services(&owner, root.path()),
        1280.,
        800.,
        DesktopPreferences {
            language: Language::Chinese,
            ..Default::default()
        },
    );
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, h);
    click_control(cx, h, "checkin-account-0");
    click_control(cx, h, "checkin-month-prev");
    wait_ui(cx, h, |w| {
        w.try_find(format!("checkin-calendar-{date}")).is_some()
    });
    click_control(cx, h, &format!("checkin-calendar-{date}"));
    click_control(cx, h, "checkin-history-values");
    cx.update_window(h, |_, w, _| {
        for key in [
            "checkin-selected-day".to_owned(),
            format!("checkin-trend-day-{date}"),
        ] {
            let day = w.find(key);
            let status = day.label().unwrap();
            assert!(
                status.contains("当日已签") && !status.contains("今日已签"),
                "{status}"
            );
        }
        let detail = w.find("checkin-detail");
        let summary = detail.label().unwrap();
        assert!(
            summary.contains("未记录上次签到时间") && !summary.contains("没有签到记录"),
            "{summary}"
        );
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn detail_shows_daily_outcomes_verified_reward_points_and_keyboard_values(cx: &mut TestAppContext) {
    use chrono::{Datelike, Local, Months, TimeZone};
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let date = Local::now()
        .date_naive()
        .with_day(1)
        .unwrap()
        .checked_sub_months(Months::new(1))
        .unwrap();
    let noon = Local
        .from_local_datetime(&date.and_hms_opt(12, 0, 0).unwrap())
        .single()
        .unwrap();
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute(
        "INSERT INTO checkin_records(id,account_id,status,reward,checked_in_at) VALUES
          ('a','measured','failed',NULL,?1),
          ('b','measured','success','0 USD',?1),
          ('c','measured','already_checked_in','999 USD',?1),
          ('d','measured','success','2 EUR',?2)",
        (
            noon.to_rfc3339(),
            (noon + chrono::Duration::days(1)).to_rfc3339(),
        ),
    )
    .unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let h = open_size(cx, &owner, root.path(), 960., 640.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        crate::shell::open_destination(w, "nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, h);
    click_control(cx, h, "checkin-account-1");
    click_control(cx, h, "checkin-month-prev");
    wait_ui(cx, h, |w| {
        w.try_find(format!("checkin-calendar-{date}")).is_some()
    });
    click_control(cx, h, &format!("checkin-calendar-{date}"));
    cx.update_window(h, |_, w, _| {
        let day = w.find("checkin-selected-day");
        let value = day.label().unwrap();
        assert!(
            value.contains("Failed")
                && value.contains("Already checked in")
                && value.contains("Reward 0 USD"),
            "{value}"
        );
        assert!(value.contains("Stale") && !value.contains("999 USD"));
        assert_eq!(
            w.find(format!("checkin-reward-point-USD-{date}")).label(),
            Some(value)
        );
        let second = date.succ_opt().unwrap();
        assert!(
            w.try_find(format!("checkin-reward-point-EUR-{second}"))
                .is_some()
        );
        assert!(
            w.try_find(format!("checkin-reward-point-USD-{second}"))
                .is_none()
        );
        assert!(!labels(w).contains("checkin-secret-sentinel"));
    })
    .unwrap();
    click_control(cx, h, "checkin-history-values");
    cx.update_window(h, |_, w, cx| {
        assert_eq!(
            w.find(format!("checkin-trend-day-{date}")).focused(),
            Some(true)
        );
        w.press("tab", cx);
        w.render_frame(cx);
        assert_eq!(
            w.find(format!("checkin-trend-day-{}", date.succ_opt().unwrap()))
                .focused(),
            Some(true)
        );
        w.remove_window();
    })
    .unwrap();
    assert!(!root.path().join("checkin-crypto").exists());
    owner.shutdown();
}

#[gpui_kit::test]
fn unresolved_attempt_is_consistent_across_accounts_summary_and_records(cx: &mut TestAppContext) {
    use ccr_db::models::checkin::CheckinRecord;
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let mut attempt = CheckinRecord::failed(
        "measured".into(),
        "Check the site".into(),
        Some("result_unknown".into()),
    );
    attempt.id = "unresolved".into();
    checkin_repo::insert_record(&db, &attempt).unwrap();
    let mut skipped = CheckinRecord::skipped("measured".into(), None, "account_disabled".into());
    skipped.id = "zz-later-skip".into();
    checkin_repo::insert_record(&db, &skipped).unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let h = open(cx, &owner, root.path());
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait_ui(cx, h, |w| w.try_find("checkin-all").is_some());
    cx.update_window(h, |_, w, _| {
        let summary = w.find("checkin-balance-summary");
        let line = summary.label().unwrap();
        assert!(
            line.contains("1 to verify") && line.contains("0 skipped"),
            "{line}"
        );
        assert!(labels(w).contains("Verify before retrying"));
    })
    .unwrap();
    enter_accounts(cx, h);
    wait_ui(cx, h, |w| w.try_find("checkin-run-measured").is_some());
    cx.update_window(h, |_, w, cx| {
        assert!(labels(w).contains("Needs confirmation"));
        assert_eq!(
            w.find("checkin-run-measured").label(),
            Some("Verify status")
        );
        assert!(
            w.find("checkin-account-progress")
                .label()
                .unwrap()
                .contains("1 to verify")
        );
        w.click("checkin-run-measured", cx);
        w.render_frame(cx);
        assert!(
            w.find("checkin-confirmation")
                .label()
                .unwrap()
                .contains("Verify status")
        );
        w.click("checkin-cancel-delete", cx);
        w.render_frame(cx);
        w.click("checkin-tab-records", cx);
    })
    .unwrap();
    wait_ui(cx, h, |w| {
        w.try_find("checkin-record-row-unresolved").is_some()
    });
    click_control(cx, h, "checkin-filter-failed");
    wait_ui(cx, h, |w| w.try_find("checkin-record-no-match").is_some());
    click_control(cx, h, "checkin-filter-unknown");
    wait_ui(cx, h, |w| {
        w.try_find("checkin-record-row-unresolved").is_some()
    });
    cx.update_window(h, |_, w, _| {
        assert!(
            w.find("checkin-today-summary")
                .label()
                .unwrap()
                .contains("1 to verify")
        );
        assert!(
            w.find("checkin-record-row-unresolved")
                .label()
                .unwrap()
                .contains("Unconfirmed")
        );
        w.remove_window();
    })
    .unwrap();
    assert!(!root.path().join("checkin-crypto").exists());
    owner.shutdown();
}

#[gpui_kit::test]
fn record_filters_reject_reused_ids_when_paging_or_changing_dates(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    for (field, option) in [("account", 2), ("provider", 1)] {
        let root = tempfile::tempdir().unwrap();
        seed(root.path());
        let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
        for i in 0..21 {
            db.execute(
                "INSERT INTO checkin_records(id,account_id,status,checked_in_at)
                        VALUES(?1,'measured','success','2025-04-01T00:00:00Z')",
                [format!("old{i}")],
            )
            .unwrap();
        }
        let owner = RuntimeOwner::new().unwrap();
        let h = open(cx, &owner, root.path());
        cx.update_window(h, |_, w, cx| {
            w.render_frame(cx);
            w.click("nav-checkin", cx);
        })
        .unwrap();
        enter_accounts(cx, h);
        wait_ui(cx, h, |w| w.try_find("checkin-account-1").is_some());
        click_control(cx, h, "checkin-tab-records");
        click_control(cx, h, &format!("checkin-record-choose-{field}"));
        click_control(cx, h, &format!("checkin-record-option-{option}"));
        wait_ui(cx, h, |w| {
            labels(w).contains("Matching records: 21 · Page 1/2")
        });
        db.execute_batch(if field == "account" {
            "UPDATE checkin_accounts SET created_at='2025-05-01 00:00:00', name='New owner' WHERE id='measured'"
        } else {
            "UPDATE checkin_providers SET created_at='2025-05-01 00:00:00', name='New site'"
        }).unwrap();
        db.execute_batch(
            "INSERT INTO checkin_records(id,account_id,status,checked_in_at)
                          VALUES('replacement','measured','success','2025-06-01T00:00:00Z')",
        )
        .unwrap();
        if field == "account" {
            click_control(cx, h, "checkin-records-next");
        } else {
            click_control(cx, h, "checkin-record-from");
            cx.update_window(h, |_, w, cx| {
                w.input("2025-01-01", cx);
                w.render_frame(cx);
            })
            .unwrap();
        }
        wait_ui(cx, h, |w| {
            w.try_find("checkin-record-filter-changed").is_some()
                || w.try_find("checkin-record-row-replacement").is_some()
        });
        cx.update_window(h, |_, w, _| {
            assert!(
                w.try_find("checkin-record-row-replacement").is_none(),
                "{field}"
            );
            assert!(w.try_find("checkin-record-filter-changed").is_some());
        })
        .unwrap();
        click_control(cx, h, "checkin-record-clear");
        wait_ui(cx, h, |w| {
            w.try_find("checkin-record-row-replacement").is_some()
        });
        cx.update_window(h, |_, w, _| w.remove_window()).unwrap();
        owner.shutdown();
    }
}

#[gpui_kit::test]
fn broken_balance_time_does_not_hide_other_accounts_or_records(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute_batch(
        "UPDATE checkin_balances SET recorded_at='invalid';
        INSERT INTO checkin_records(id,account_id,status,checked_in_at)
        VALUES('ok','unmeasured','success','2025-04-03T00:00:00Z')",
    )
    .unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let h = open(cx, &owner, root.path());
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, h);
    wait_ui(cx, h, |w| w.try_find("checkin-account-1").is_some());
    click_control(cx, h, "checkin-tab-records");
    wait_ui(cx, h, |w| w.try_find("checkin-record-row-ok").is_some());
    cx.update_window(h, |_, w, _| w.remove_window()).unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn record_detail_masks_provider_and_account_names(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute_batch(
        "UPDATE checkin_accounts SET name='Account session=hidden-account' WHERE id='measured';
         UPDATE checkin_providers SET name='Provider session=hidden-provider';
         INSERT INTO checkin_records(id,account_id,status,checked_in_at)
           VALUES('name','measured','success','2025-04-03T06:00:00Z');",
    )
    .unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let h = open(cx, &owner, root.path());
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, h);
    wait_ui(cx, h, |w| w.try_find("checkin-account-1").is_some());
    click_control(cx, h, "checkin-tab-records");
    wait_ui(cx, h, |w| {
        w.try_find("checkin-record-detail-name").is_some()
    });
    click_control(cx, h, "checkin-record-detail-name");
    wait_ui(cx, h, |w| w.try_find("checkin-calendar-summary").is_some());
    cx.update_window(h, |_, w, _| {
        assert!(!labels(w).contains("hidden-"));
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn record_detail_does_not_cache_or_read_another_identity(cx: &mut TestAppContext) {
    use chrono::{Datelike, Local, TimeZone};
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let month = Local::now();
    db.execute_batch("UPDATE checkin_balances SET recorded_at='2024-04-04 00:00:00'")
        .unwrap();
    let stamp = |day| {
        Local
            .with_ymd_and_hms(month.year(), month.month(), day, 12, 0, 0)
            .single()
            .unwrap()
            .to_rfc3339()
    };
    db.execute(
        "INSERT INTO checkin_records(id,account_id,status,checked_in_at) VALUES
           ('first','measured','success',?1), ('later','measured','success',?2)",
        (stamp(1), stamp(3)),
    )
    .unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let h = open(cx, &owner, root.path());
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, h);
    wait_ui(cx, h, |w| w.try_find("checkin-account-1").is_some());
    click_control(cx, h, "checkin-tab-records");
    wait_ui(cx, h, |w| {
        w.try_find("checkin-record-detail-first").is_some()
    });
    click_control(cx, h, "checkin-record-detail-first");
    wait_ui(cx, h, |w| labels(w).contains("Checked days: 2"));
    click_control(cx, h, "checkin-back");
    db.execute("UPDATE checkin_providers SET created_at=?1", [stamp(2)])
        .unwrap();
    click_control(cx, h, "checkin-filter-success");
    wait_ui(cx, h, |w| {
        w.try_find("checkin-record-unavailable-first").is_some()
    });
    click_control(cx, h, "checkin-record-detail-later");
    wait_ui(cx, h, |w| w.try_find("checkin-calendar-summary").is_some());
    cx.update_window(h, |_, w, _| {
        assert!(labels(w).contains("Checked days: 1"));
        assert!(!labels(w).contains("7.5 USD"));
    })
    .unwrap();
    db.execute(
        "UPDATE checkin_accounts SET created_at=?1 WHERE id='measured'",
        [stamp(4)],
    )
    .unwrap();
    click_control(cx, h, "checkin-month-prev");
    wait_ui(cx, h, |w| {
        w.try_find("checkin-history-unavailable").is_some()
    });
    db.execute_batch(
        "UPDATE checkin_accounts SET created_at='2024-01-01T00:00:00Z' WHERE id='measured'",
    )
    .unwrap();
    db.execute("UPDATE checkin_providers SET created_at=?1", [stamp(4)])
        .unwrap();
    click_control(cx, h, "checkin-read");
    wait_ui(cx, h, |w| {
        w.try_find("checkin-record-unavailable-later").is_some()
    });
    cx.update_window(h, |_, w, _| {
        assert!(w.try_find("checkin-detail").is_none());
        assert!(w.try_find("checkin-calendar-summary").is_none());
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn records_can_page_and_filter_alongside_an_open_detail(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    use chrono::TimeZone;
    for i in 0..21 {
        db.execute(
            "INSERT INTO checkin_records(id,account_id,status,checked_in_at)
             VALUES(?1,'measured','success',?2)",
            (
                format!("r{i:02}"),
                chrono::Local
                    .with_ymd_and_hms(2025, 4, i + 1, 12, 0, 0)
                    .single()
                    .unwrap()
                    .to_rfc3339(),
            ),
        )
        .unwrap();
    }
    let owner = RuntimeOwner::new().unwrap();
    let h = open(cx, &owner, root.path());
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, h);
    wait_ui(cx, h, |w| w.try_find("checkin-account-1").is_some());
    click_control(cx, h, "checkin-tab-records");
    wait_ui(cx, h, |w| w.try_find("checkin-record-detail-r20").is_some());
    click_control(cx, h, "checkin-record-detail-r20");
    wait_ui(cx, h, |w| w.try_find("checkin-calendar-summary").is_some());
    click_control(cx, h, "checkin-records-next");
    wait_ui(cx, h, |w| w.try_find("checkin-record-row-r00").is_some());
    click_control(cx, h, "checkin-record-through");
    cx.update_window(h, |_, w, cx| {
        w.input("2025-04-05", cx);
        w.render_frame(cx);
    })
    .unwrap();
    wait_ui(cx, h, |w| {
        labels(w).contains("Matching records: 5 · Page 1/1")
    });
    cx.update_window(h, |_, w, _| {
        assert!(w.try_find("checkin-calendar-summary").is_some());
        assert!(w.try_find("checkin-record-row-r04").is_some());
    })
    .unwrap();
    click_control(cx, h, "checkin-back");
    wait_ui(cx, h, |w| {
        w.try_find("checkin-detail").is_none()
            && labels(w).contains("Matching records: 5 · Page 1/1")
    });
    cx.update_window(h, |_, w, _| w.remove_window()).unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn keyboard_reaches_full_safe_reason_and_distinguishes_namesakes(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let reason = format!(
        "{}session=hidden-message. Review the account.",
        "Try after verification. ".repeat(12)
    );
    db.execute("UPDATE checkin_accounts SET name='Twin'", [])
        .unwrap();
    for (id, account) in [("a", "measured"), ("b", "unmeasured")] {
        db.execute(
            "INSERT INTO checkin_records
            (id,account_id,status,message,error_code,checked_in_at)
            VALUES(?1,?2,'failed',?3,'cookie_expired','2025-05-04T06:00:00Z')",
            (id, account, &reason),
        )
        .unwrap();
    }
    let owner = RuntimeOwner::new().unwrap();
    let h = open(cx, &owner, root.path());
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, h);
    wait_ui(cx, h, |w| w.try_find("checkin-account-1").is_some());
    click_control(cx, h, "checkin-tab-records");
    wait_ui(cx, h, |w| w.try_find("checkin-record-row-b").is_some());
    cx.update_window(h, |_, w, cx| {
        let a = w.find("checkin-record-row-a").label().unwrap().to_owned();
        let b = w.find("checkin-record-row-b").label().unwrap().to_owned();
        assert_ne!(a, b);
        w.click("checkin-record-through", cx);
        for _ in 0..12 {
            w.press("tab", cx);
            w.render_frame(cx);
            if w.find("checkin-record-fields-b").focused() == Some(true) {
                break;
            }
        }
        let fields = w.find("checkin-record-fields-b");
        assert_eq!(fields.focused(), Some(true));
        let label = fields.label().unwrap();
        assert!(label.contains("Review the account.") && label.contains("cookie_expired"));
        assert!(!label.contains("hidden-message"));
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn records_follow_renames_but_reject_deleted_or_reused_accounts(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute_batch("UPDATE checkin_accounts SET name='Twin';
        INSERT INTO checkin_records(id,account_id,status,message,error_code,checked_in_at) VALUES
        ('source','measured','failed','Read the full reason session=hidden-message','cookie_expired','2025-05-04T06:00:00Z'),
        ('peer','unmeasured','skipped','Disabled','account_disabled','2025-05-01T06:00:00Z');"
    ).unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let h = open(cx, &owner, root.path());
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, h);
    wait_ui(cx, h, |w| w.try_find("checkin-account-1").is_some());
    click_control(cx, h, "checkin-tab-records");
    wait_ui(cx, h, |w| {
        w.try_find("checkin-record-detail-source").is_some()
    });
    db.execute(
        "UPDATE checkin_accounts SET name='Renamed' WHERE id='measured'",
        [],
    )
    .unwrap();
    click_control(cx, h, "checkin-record-detail-source");
    wait_ui(cx, h, |w| w.try_find("checkin-detail").is_some());
    cx.update_window(h, |_, w, _| {
        let detail = w.find("checkin-detail").label().unwrap().to_string();
        assert!(detail.contains("Renamed") && detail.contains("7.5 USD"));
    })
    .unwrap();
    click_control(cx, h, "checkin-back");
    db.execute_batch("DELETE FROM checkin_accounts WHERE id='unmeasured';
        UPDATE checkin_accounts SET created_at='2026-01-01T00:00:00Z', name='Replacement' WHERE id='measured';").unwrap();
    for (id, action) in [("peer", "detail"), ("source", "repair")] {
        click_control(cx, h, &format!("checkin-record-{action}-{id}"));
        wait_ui(cx, h, |w| {
            w.try_find(format!("checkin-record-unavailable-{id}"))
                .is_some()
        });
        cx.update_window(h, |_, w, _| {
            assert!(w.try_find("checkin-detail").is_none());
            assert!(w.try_find("checkin-editor").is_none());
        })
        .unwrap();
    }
    click_control(cx, h, "checkin-read");
    wait_ui(cx, h, |w| {
        w.try_find("checkin-record-unavailable-source").is_some()
            && w.try_find("checkin-record-unavailable-peer").is_some()
    });
    cx.update_window(h, |_, w, _| {
        assert!(w.try_find("checkin-record-repair-source").is_none());
        assert!(!labels(w).contains("Replacement"));
        w.remove_window();
    })
    .unwrap();
    assert!(!root.path().join("checkin-crypto").exists());
    owner.shutdown();
}

#[gpui_kit::test]
fn local_dates_include_both_end_dates_and_preserve_unknown_attempts(cx: &mut TestAppContext) {
    use chrono::{Local, TimeZone};
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let midnight = |day| {
        Local
            .with_ymd_and_hms(2025, 4, day, 0, 0, 0)
            .single()
            .unwrap()
    };
    for (id, time) in [
        ("early", midnight(3) - chrono::Duration::nanoseconds(1)),
        ("first", midnight(3)),
        ("last", midnight(5) - chrono::Duration::nanoseconds(1)),
        ("late", midnight(5)),
    ] {
        db.execute(
            "INSERT INTO checkin_records(id,account_id,status,message,error_code,checked_in_at)
             VALUES(?1,'measured','pending','Verify manually session=hidden-record','result_unknown',?2)",
            (id, time.with_timezone(&chrono::Utc).to_rfc3339()),
        ).unwrap();
    }
    let owner = RuntimeOwner::new().unwrap();
    let h = open(cx, &owner, root.path());
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, h);
    wait_ui(cx, h, |w| w.try_find("checkin-account-1").is_some());
    click_control(cx, h, "checkin-tab-records");
    click_control(cx, h, "checkin-filter-unknown");
    for (id, value) in [("from", "2025-04-03"), ("through", "2025-04-04")] {
        click_control(cx, h, &format!("checkin-record-{id}"));
        cx.update_window(h, |_, w, cx| {
            w.input(value, cx);
            w.render_frame(cx);
        })
        .unwrap();
    }
    wait_ui(cx, h, |w| {
        labels(w).contains("Matching records: 2 · Page 1/1")
    });
    cx.update_window(h, |_, w, _| {
        assert!(
            w.find("checkin-record-row-first")
                .label()
                .unwrap()
                .contains("2025-04-03 00:00:00")
        );
        assert!(
            w.find("checkin-record-row-last")
                .label()
                .unwrap()
                .contains("Unconfirmed")
        );
        assert!(labels(w).contains("Verify manually"));
        assert!(!labels(w).contains("hidden-record"));
    })
    .unwrap();
    click_control(cx, h, "checkin-record-from");
    cx.update_window(h, |_, w, cx| {
        w.input("9", cx);
        w.render_frame(cx);
    })
    .unwrap();
    wait_ui(cx, h, |w| w.try_find("checkin-record-date-error").is_some());
    cx.update_window(h, |_, w, _| {
        assert!(w.try_find("checkin-record-count").is_none());
    })
    .unwrap();
    click_control(cx, h, "checkin-record-clear");
    wait_ui(cx, h, |w| {
        labels(w).contains("Matching records: 4 · Page 1/1")
    });
    cx.update_window(h, |_, w, _| w.remove_window()).unwrap();
    assert!(!root.path().join("checkin-crypto").exists());
    owner.shutdown();
}

#[gpui_kit::test]
fn sidebar_records_filter_and_return_to_the_failed_account(cx: &mut TestAppContext) {
    use ccr_db::models::checkin::CheckinRecord;
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let conn = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let mut failed = CheckinRecord::failed(
        "measured".into(),
        "session refused".into(),
        Some("cookie_expired".into()),
    );
    failed.id = "repair".into();
    failed.checked_in_at = at("2024-04-04T12:00:00Z");
    checkin_repo::insert_record(&conn, &failed).unwrap();
    for n in 0..20 {
        let mut record = CheckinRecord::failed(
            "measured".into(),
            "cookie was marked expired in message only".into(),
            Some("network_error".into()),
        );
        record.checked_in_at = failed.checked_in_at + chrono::Duration::seconds(n + 1);
        checkin_repo::insert_record(&conn, &record).unwrap();
    }
    let owner = RuntimeOwner::new().unwrap();
    let handle = open_size(cx, &owner, root.path(), 960., 640.);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        crate::shell::open_destination(w, "nav-checkin", cx);
    })
    .unwrap();
    wait_ui(cx, handle, |w| w.try_find("checkin-all").is_some());
    cx.update_window(handle, |_, w, cx| {
        w.click("checkin-tab-records", cx);
        w.render_frame(cx);
        assert!(
            w.try_find("checkin-filter-failed").is_some(),
            "records tab exposes status filters"
        );
    })
    .unwrap();
    click_control(cx, handle, "checkin-filter-failed");
    wait_ui(cx, handle, |w| {
        labels(w).contains("Matching records: 21 · Page 1/2")
    });
    click_control(cx, handle, "checkin-records-next");
    wait_ui(cx, handle, |w| {
        w.try_find("checkin-record-repair-repair").is_some()
    });
    click_control(cx, handle, "checkin-record-repair-repair");
    wait_ui(cx, handle, |w| {
        w.try_find("checkin-credential-read-error").is_some()
    });
    click_control(cx, handle, "checkin-cancel-edit");
    cx.update_window(handle, |_, w, cx| {
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert!(labels(w).contains("Matching records: 21 · Page 2/2"));
        assert_eq!(w.find("checkin-record-repair-repair").focused(), Some(true));
    })
    .unwrap();
    click_control(cx, handle, "checkin-record-choose-provider");
    click_control(cx, handle, "checkin-record-option-1");
    wait_ui(cx, handle, |w| {
        labels(w).contains("Matching records: 21 · Page 1/2")
    });
    click_control(cx, handle, "checkin-record-choose-account");
    click_control(cx, handle, "checkin-record-option-2");
    click_control(cx, handle, "checkin-record-keyword");
    cx.update_window(handle, |_, w, cx| {
        w.input("session refused", cx);
        w.render_frame(cx);
    })
    .unwrap();
    wait_ui(cx, handle, |w| {
        labels(w).contains("Matching records: 1 · Page 1/1")
    });
    click_control(cx, handle, "checkin-record-detail-repair");
    wait_ui(cx, handle, |w| {
        w.try_find("checkin-calendar-summary").is_some()
    });
    cx.update_window(handle, |_, w, _| {
        assert!(w.try_find("checkin-record-count").is_none())
    })
    .unwrap();
    click_control(cx, handle, "checkin-back");
    cx.update_window(handle, |_, w, cx| {
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert_eq!(w.find("checkin-record-detail-repair").focused(), Some(true));
    })
    .unwrap();
    click_control(cx, handle, "checkin-record-clear");
    click_control(cx, handle, "checkin-record-keyword");
    cx.update_window(handle, |_, w, cx| {
        w.input("cookie_expired", cx);
        w.render_frame(cx);
    })
    .unwrap();
    wait_ui(cx, handle, |w| {
        w.try_find("checkin-record-no-match").is_some()
    });
    click_control(cx, handle, "checkin-record-clear");
    wait_ui(cx, handle, |w| {
        labels(w).contains("Matching records: 21 · Page 1/2")
    });
    cx.update_window(handle, |_, w, _| w.remove_window())
        .unwrap();
    owner.shutdown();
}

pub(in crate::features::checkin) fn click_control(
    cx: &mut TestAppContext,
    handle: gpui_kit::AnyWindowHandle,
    id: &str,
) {
    for _ in 0..80 {
        let clicked = cx
            .update_window(handle, |_, w, cx| {
                w.render_frame(cx);
                let target = w.find(id.to_owned()).bounds().center().y;
                let page = w.find("checkin-page").bounds();
                let center = page.origin.y + page.size.height * 0.5;
                if target > page.origin.y + px(10.)
                    && target < page.origin.y + page.size.height - px(10.)
                {
                    w.click(id.to_owned(), cx);
                    w.render_frame(cx);
                    true
                } else {
                    let delta = (center - target).clamp(px(-350.), px(350.));
                    w.scroll(
                        "checkin-page",
                        gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), delta)),
                        cx,
                    );
                    false
                }
            })
            .unwrap();
        if clicked {
            return;
        }
        cx.run_until_parked();
    }
    panic!("could not reveal {id}");
}

#[track_caller]
fn wait_ui(
    cx: &mut TestAppContext,
    handle: gpui_kit::AnyWindowHandle,
    mut ready: impl FnMut(&mut Window) -> bool,
) {
    let caller = std::panic::Location::caller();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        cx.run_until_parked();
        let done = cx
            .update_window(handle, |_, w, cx| {
                w.render_frame(cx);
                let done = ready(w);
                if !done && std::time::Instant::now() >= deadline {
                    panic!(
                        "unexpected page at {caller}: {:?}",
                        w.try_find("checkin-record-count")
                            .and_then(|n| n.label().map(str::to_owned))
                    );
                }
                done
            })
            .unwrap();
        if done {
            return;
        }
        cx.executor().advance_clock(Duration::from_millis(5));
        std::thread::yield_now();
    }
}

#[gpui_kit::test]
fn wide_detail_shares_calendar_observations_with_the_trend_and_rejects_replaced_windows(
    cx: &mut TestAppContext,
) {
    use chrono::{Datelike, Local, Months};
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let previous = Local::now()
        .date_naive()
        .with_day(1)
        .unwrap()
        .checked_sub_months(Months::new(1))
        .unwrap();
    let day2 = previous.with_day(2).unwrap();
    let day3 = previous.with_day(3).unwrap();
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    let mut zero = BalanceSnapshot::new("unmeasured".into(), 10., 10., 0., " USD ".into());
    zero.recorded_at = at(&format!("{day2}T12:00:00Z"));
    checkin_repo::insert_balance(&db, &zero).unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let h = open_size(cx, &owner, root.path(), 1280., 800.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, h);
    click_control(cx, h, "checkin-account-0");
    click_control(cx, h, "checkin-month-prev");
    wait_ui(cx, h, |w| {
        w.try_find(format!("checkin-calendar-{day2}")).is_some()
    });
    click_control(cx, h, &format!("checkin-calendar-{day3}"));
    click_control(cx, h, "checkin-history-values");
    cx.update_window(h, |_, w, _| {
        assert!(w.try_find("checkin-account-1").is_some());
        let exact = w.find("checkin-selected-day").label().unwrap().to_string();
        assert!(exact.contains(&format!(
            "Carried forward · 0 USD · Total 10 · Used 10 · Source {day2}"
        )));
        assert_eq!(
            w.find(format!("checkin-trend-day-{day3}")).label(),
            Some(exact.as_str())
        );
        assert_eq!(
            w.find(format!("checkin-trend-point-USD-{day3}")).label(),
            Some(exact.as_str())
        );
        assert!(
            w.find(format!("checkin-trend-day-{day2}"))
                .label()
                .unwrap()
                .contains("Measured · 0 USD")
        );
    })
    .unwrap();
    // Open a different account and month before waiting for either read.
    click_control(cx, h, "checkin-account-1");
    click_control(cx, h, "checkin-month-prev");
    let older = previous.checked_sub_months(Months::new(1)).unwrap();
    wait_ui(cx, h, |w| {
        w.try_find(format!("checkin-trend-day-{older}")).is_some()
    });
    cx.update_window(h, |_, w, _| {
        assert!(w.try_find(format!("checkin-trend-day-{day2}")).is_none());
        assert!(
            w.find(format!("checkin-trend-day-{older}"))
                .label()
                .unwrap()
                .contains("Carried forward · 7.5 USD")
        );
    })
    .unwrap();
    click_control(cx, h, "checkin-account-0");
    wait_ui(cx, h, |w| w.try_find("checkin-trend-empty").is_some());
    cx.update_window(h, |_, w, _| {
        assert!(
            w.find(format!("checkin-trend-day-{older}"))
                .label()
                .unwrap()
                .contains("No balance sample")
        );
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn records_read_error_retries_to_an_empty_database_without_initializing_it(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute_batch("ALTER TABLE checkin_records RENAME TO unavailable_records")
        .unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let h = open(cx, &owner, root.path());
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    wait_ui(cx, h, |w| w.try_find("overview-history-error").is_some());
    click_control(cx, h, "checkin-tab-records");
    wait_ui(cx, h, |w| w.try_find("checkin-history-error").is_some());
    db.execute_batch("ALTER TABLE unavailable_records RENAME TO checkin_records")
        .unwrap();
    click_control(cx, h, "checkin-history-retry");
    wait_ui(cx, h, |w| w.try_find("checkin-records-empty").is_some());
    assert!(!root.path().join("checkin-crypto").exists());
    cx.update_window(h, |_, w, _| w.remove_window()).unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn records_export_button_tracks_filtered_row_availability(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    seed(root.path());
    let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
    db.execute(
        "INSERT INTO checkin_records(id,account_id,status,checked_in_at)
         VALUES('exp-rec-1','measured','success',?1)",
        [chrono::Utc::now().to_rfc3339()],
    )
    .unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let h = open_size(cx, &owner, root.path(), 1280., 900.);
    cx.update_window(h, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-checkin", cx);
    })
    .unwrap();
    enter_accounts(cx, h);
    click_control(cx, h, "checkin-tab-records");
    wait_ui(cx, h, |w| w.try_find("checkin-record-count").is_some());
    cx.update_window(h, |_, w, _| {
        assert_ne!(w.find("checkin-records-export").disabled(), Some(true));
    })
    .unwrap();
    click_control(cx, h, "checkin-filter-failed");
    wait_ui(cx, h, |w| w.try_find("checkin-record-no-match").is_some());
    cx.update_window(h, |_, w, _| {
        assert_eq!(w.find("checkin-records-export").disabled(), Some(true));
        w.remove_window();
    })
    .unwrap();
    owner.shutdown();
}
