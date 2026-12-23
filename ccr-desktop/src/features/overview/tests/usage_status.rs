//! 页头用量数据状态：文案、处理入口、重读时机与确认前不启动导入。
use super::*;
use ccr_app::usage::report_clock::ReportClock;
use ccr_usage::{
    SyncRunState,
    fixtures::{SeedBucket, create_projection_db, seed_bucket, seed_run},
};

fn known(last_success: LastSuccess, stale: bool, latest: Option<SyncRunState>) -> UsageDataStatus {
    UsageDataStatus::Known(UsageSyncReading {
        last_success,
        stale,
        latest,
    })
}

fn at(local: &str) -> LastSuccess {
    LastSuccess::At(local.into())
}

#[gpui_kit::test]
fn each_sync_state_names_itself_and_offers_only_a_useful_entry(cx: &mut TestAppContext) {
    use SyncRunState::{Aborted, Failed, Interrupted, Running, Succeeded};
    let stage = Stage::boot(cx);
    let services = stage.services();
    let (handle, view) = Stage::open_with(services.clone(), cx, 1280., 800.);
    let fresh = || at("11-06 02:04");
    let old = || at("11-05 14:34");
    // 状态、英文、中文、是否警示并提供同步入口。
    let cases = [
        (
            known(fresh(), false, Some(Succeeded)),
            "Last successful sync (any source) 11-06 02:04",
            "上次成功同步（任意来源）11-06 02:04",
            false,
        ),
        // 旧版 llmusage 没有运行记录：只写上次成功时间。
        (
            known(fresh(), false, None),
            "Last successful sync (any source) 11-06 02:04",
            "上次成功同步（任意来源）11-06 02:04",
            false,
        ),
        (
            known(old(), true, Some(Succeeded)),
            "Last successful sync (any source) 11-05 14:34 · Newer usage may be incomplete",
            "上次成功同步（任意来源）11-05 14:34 · 较新的用量可能不完整",
            true,
        ),
        (
            known(LastSuccess::NotRecorded, true, None),
            "No successful sync recorded (any source)",
            "未记录成功同步（任意来源）",
            true,
        ),
        (
            known(LastSuccess::UnknownTime, true, None),
            "Sync time unreadable (any source)",
            "同步时间不可读（任意来源）",
            true,
        ),
        // 正在同步优先于过期，首次同步还没有成功记录时也一样。
        (
            known(old(), true, Some(Running)),
            "Syncing usage · Last successful sync (any source) 11-05 14:34",
            "正在同步 · 上次成功同步（任意来源）11-05 14:34",
            false,
        ),
        (
            known(LastSuccess::NotRecorded, true, Some(Running)),
            "Syncing usage · No successful sync recorded (any source)",
            "正在同步 · 未记录成功同步（任意来源）",
            false,
        ),
        // 异常状态即使未过期也保留上次成功时间，并写明可能不完整。
        (
            known(fresh(), false, Some(Interrupted)),
            "Last sync did not finish normally · Last successful sync (any source) 11-06 02:04 · Newer usage may be incomplete",
            "上次同步未正常结束 · 上次成功同步（任意来源）11-06 02:04 · 较新的用量可能不完整",
            true,
        ),
        (
            known(fresh(), false, Some(Failed)),
            "Last sync failed · Last successful sync (any source) 11-06 02:04 · Newer usage may be incomplete",
            "上次同步失败 · 上次成功同步（任意来源）11-06 02:04 · 较新的用量可能不完整",
            true,
        ),
        (
            known(old(), true, Some(Aborted)),
            "Last sync was aborted · Last successful sync (any source) 11-05 14:34 · Newer usage may be incomplete",
            "上次同步已中止 · 上次成功同步（任意来源）11-05 14:34 · 较新的用量可能不完整",
            true,
        ),
        (
            UsageDataStatus::Unreadable,
            "Cannot read sync records",
            "无法读取同步记录",
            false,
        ),
    ];
    cx.update_window(handle, |_, window, cx| {
        show(&view, report_fixture(None), window, cx);
        for (status, english, chinese, needs_sync) in cases {
            show_status(&view, status.clone(), window, cx);
            for (language, line, button) in [
                (Language::English, english, "Sync usage"),
                (Language::Chinese, chinese, "同步用量"),
            ] {
                cx.set_global(language);
                view.update(cx, |_, cx| cx.notify());
                window.render_frame(cx);
                assert_eq!(window.find("overview-last-sync").label(), Some(line));
                assert_eq!(
                    window.try_find("overview-last-sync-stale").is_some(),
                    needs_sync,
                    "{status:?}"
                );
                assert_eq!(
                    window
                        .try_find("overview-sync-usage")
                        .and_then(|node| node.label().map(str::to_string)),
                    needs_sync.then(|| button.to_string()),
                    "{status:?}"
                );
                assert!(
                    window.try_find("overview-open-install").is_none(),
                    "{status:?}"
                );
                assert_eq!(
                    window.find("overview-refresh").label(),
                    Some(match language {
                        Language::English => "Reload",
                        Language::Chinese => "重新读取",
                    })
                );
            }
        }
        // 切到 SSH：本机状态和入口都不留下。
        cx.set_global(Language::English);
        show_status(&view, stale_status(), window, cx);
        assert!(window.try_find("overview-sync-usage").is_some());
        services.select_environment(EnvironmentId::Ssh("fixture".into()));
        view.update(cx, |this, cx| this.open_remote(None, cx));
        window.render_frame(cx);
        for id in [
            "overview-last-sync",
            "overview-sync-usage",
            "overview-open-install",
        ] {
            assert!(window.try_find(id).is_none(), "SSH shows {id}");
        }
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("usage status copy: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn long_status_wraps_inside_the_narrowest_window(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open_framed(cx, theme::MIN_WIDTH, theme::MIN_HEIGHT);
    cx.update_window(handle, |_, window, cx| {
        show(&view, report_fixture(None), window, cx);
        show_status(
            &view,
            known(at("11-05 14:34"), true, Some(SyncRunState::Interrupted)),
            window,
            cx,
        );
        let page = window.find("overview-root").bounds();
        for id in ["overview-last-sync", "overview-sync-usage"] {
            let bounds = window.find(id).bounds();
            assert!(bounds.left() >= page.left() + px(16.), "{id} {bounds:?}");
            assert!(bounds.right() <= page.right() - px(16.), "{id} {bounds:?}");
        }
        assert!(
            window.find("overview-kpis").bounds().top()
                >= window.find("overview-sync-usage").bounds().bottom()
        );
        assert_eq!(view.read(cx).scroll.max_offset().x, px(0.));
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("narrow status: {e}"));
    stage.owner.shutdown();
}

fn label(window: &Window, id: &'static str) -> Option<String> {
    window
        .try_find(id)
        .and_then(|node| node.label().map(str::to_string))
}

/// 合成用量库：上次成功在一天前，读数一定过期。
fn stale_database(root: &std::path::Path) -> rusqlite::Connection {
    let paths = create_projection_db(root);
    let conn =
        rusqlite::Connection::open(&paths.db_path).unwrap_or_else(|e| panic!("fixture db: {e}"));
    let yesterday = (chrono::Utc::now() - chrono::Duration::days(1)).to_rfc3339();
    seed_run(&conn, "sync", "success", &yesterday, Some(&yesterday));
    conn
}

/// 一次新的成功导入：多一条今天的用量和一条成功记录。
fn import_now(conn: &rusqlite::Connection) {
    let now = chrono::Utc::now();
    seed_bucket(
        conn,
        &SeedBucket {
            hour_start: now.format("%Y-%m-%dT%H:00:00Z").to_string(),
            ..Default::default()
        },
    );
    let now = now.to_rfc3339();
    seed_run(conn, "sync", "success", &now, Some(&now));
}

#[gpui_kit::test]
async fn a_missing_database_states_the_reason_and_links_to_install(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 800.);
    view.update(cx, |this, cx| this.refresh(cx));
    cx.wait_for(handle, Duration::from_secs(10), |window, cx| {
        !view.read(cx).loading && window.try_find("overview-open-install").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        let reason = label(window, "overview-status").unwrap_or_default();
        assert!(reason.contains("No llmusage database"), "{reason}");
        assert_eq!(
            label(window, "overview-open-install").as_deref(),
            Some("Install or update llmusage")
        );
        for id in [
            "overview-last-sync",
            "overview-last-sync-stale",
            "overview-sync-usage",
        ] {
            assert!(window.try_find(id).is_none(), "missing database shows {id}");
        }
        window.click("overview-open-install", cx);
        assert!(view.update(cx, |v, _| v.take_pending()) == Some(OverviewLink::Install));
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("missing database: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
async fn a_first_import_shows_as_syncing_from_start_to_finish(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let root = stage.root.path();
    for dir in ["home", "missing-usage"] {
        std::fs::create_dir_all(root.join(dir)).unwrap_or_else(|e| panic!("{dir}: {e}"));
    }
    let (handle, view) = stage.open(cx, 1280., 800.);
    let requests = cx.update(|cx| view.read(cx).requests.clone());
    view.update(cx, |this, cx| this.refresh(cx));
    cx.wait_for(handle, Duration::from_secs(10), |window, cx| {
        !view.read(cx).loading && window.try_find("overview-open-install").is_some()
    })
    .await;
    let reports = view.read_with(cx, |this, _| this.generation);

    // 停留在概览：导入一开始页头就更新，用量库还不存在时也不再给安装入口。
    requests.fixture_import(true);
    requests
        .start_import(RequestKey {
            environment: requests.environment(),
            platform: Platform::Claude,
            generation: 1,
            request_id: 1,
        })
        .unwrap_or_else(|e| panic!("import: {e:?}"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        label(window, "overview-last-sync").as_deref()
            == Some("Syncing usage · No successful sync recorded (any source)")
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        for id in ["overview-open-install", "overview-sync-usage"] {
            assert!(window.try_find(id).is_none(), "syncing shows {id}");
        }
        // 开始时只重读状态，读数要等导入结束才会变化。
        assert_eq!(view.read(cx).generation, reports);
    })
    .unwrap_or_else(|e| panic!("syncing: {e}"));

    // 没有建出用量库就结束：回到真实状态。
    requests.cancel_import();
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("overview-open-install").is_some()
            && window.try_find("overview-last-sync").is_none()
    })
    .await;
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap_or_else(|e| panic!("ended: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
async fn a_finished_import_updates_the_status_and_readings_in_place(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let root = stage.root.path();
    std::fs::create_dir_all(root.join("home")).unwrap_or_else(|e| panic!("home: {e}"));
    let conn = stale_database(&root.join("missing-usage"));
    let (handle, view) = stage.open(cx, 1280., 800.);
    let requests = cx.update(|cx| view.read(cx).requests.clone());
    let key = |request_id| RequestKey {
        environment: requests.environment(),
        platform: Platform::Claude,
        generation: request_id,
        request_id,
    };
    let requests_total = |window: &Window| {
        window
            .try_find("overview-total-requests")
            .and_then(|node| node.value().map(str::to_string))
    };
    view.update(cx, |this, cx| this.refresh(cx));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("overview-sync-usage").is_some() && requests_total(window).is_some()
    })
    .await;
    let before = cx
        .update_window(handle, |_, window, _| requests_total(window))
        .unwrap_or_else(|e| panic!("before: {e}"));

    // 本应用的导入在 llmusage 写下记录之前也算正在同步：不再提供第二个入口。
    requests.fixture_import(true);
    requests
        .start_import(key(1))
        .unwrap_or_else(|e| panic!("import: {e:?}"));
    view.update(cx, |this, cx| this.refresh(cx));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        label(window, "overview-last-sync").is_some_and(|line| line.starts_with("Syncing usage"))
    })
    .await;
    cx.update_window(handle, |_, window, _| {
        assert!(window.try_find("overview-sync-usage").is_none());
    })
    .unwrap_or_else(|e| panic!("syncing: {e}"));

    // 导入结束后不用再点任何按钮，状态和读数一起更新；重读期间不清空页面，也不滚动。
    let offset = cx
        .update_window(handle, |_, window, cx| {
            view.update(cx, |this, cx| {
                this.scroll.set_offset(point(px(0.), px(-24.)));
                cx.notify();
            });
            window.render_frame(cx);
            view.read(cx).scroll.offset()
        })
        .unwrap_or_else(|e| panic!("scroll: {e}"));
    assert_eq!(offset, point(px(0.), px(-24.)));
    import_now(&conn);
    requests.cancel_import();
    cx.wait_for(handle, Duration::from_secs(10), |window, cx| {
        assert!(
            requests_total(window).is_some(),
            "background read cleared the page"
        );
        assert_eq!(view.read(cx).scroll.offset(), offset);
        requests_total(window).is_some_and(|total| Some(total) != before)
            && label(window, "overview-last-sync")
                .is_some_and(|line| line.starts_with("Last successful sync"))
    })
    .await;
    cx.update_window(handle, |_, window, _| {
        assert!(window.try_find("overview-last-sync-stale").is_none());
        assert!(window.try_find("overview-sync-usage").is_none());
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("imported: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
async fn sync_entry_opens_the_confirmation_and_returning_reads_again(cx: &mut TestAppContext) {
    use crate::runtime::insights::import::Status;
    let stage = Stage::boot(cx);
    let root = stage.root.path();
    let conn = stale_database(&root.join("llmusage"));
    let services = Services::new(
        stage.owner.handle(),
        ConfigSource::Fixture {
            profiles: root.join("profiles.toml"),
            registry: root.join("config.toml"),
            delay: Duration::ZERO,
        },
    )
    .with_insights_paths(InsightsPaths {
        usage_root: root.join("llmusage"),
        archive_db: root.join("missing-archive"),
        provider_home: root.join("home"),
    });
    let requests = InsightsRequests::new(&services);
    let (handle, _) = cx.update(|cx| {
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| {
                crate::shell::Shell::new_with_preferences(
                    services,
                    Ok(Default::default()),
                    window,
                    cx,
                )
            })
        })
        .unwrap_or_else(|e| panic!("shell: {e}"))
    });
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("overview-sync-usage").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.click("overview-sync-usage", cx);
        // 第一帧切到用量页并打开面板，第二帧把焦点交给面板。
        for _ in 0..2 {
            window.simulate_next_frame(cx);
            window.render_frame(cx);
        }
        assert!(window.try_find("overview-root").is_none());
        assert!(window.find("insights-import-confirmation").visible());
        assert_eq!(window.find("insights-import-dismiss").focused(), Some(true));
        assert_eq!(requests.import_snapshot().status, Status::Idle);
        window.press("enter", cx);
        assert!(window.try_find("insights-import-confirmation").is_none());
        assert_eq!(window.find("usage-sync-menu").focused(), Some(true));
        assert_eq!(requests.import_snapshot().status, Status::Idle);
        // 离开期间有别的进程同步成功：返回概览时重新读取。
        import_now(&conn);
        window.click("nav-dashboard", cx);
    })
    .unwrap_or_else(|e| panic!("sync entry: {e}"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("overview-sync-usage").is_none()
            && window.try_find("overview-last-sync").is_some()
    })
    .await;
    let today = ReportClock::live().date();
    cx.update_window(handle, |_, window, _| {
        let line = label(window, "overview-last-sync").unwrap_or_default();
        assert!(line.contains(&today.format("%m-%d").to_string()), "{line}");
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("returned: {e}"));
    stage.owner.shutdown();
}
