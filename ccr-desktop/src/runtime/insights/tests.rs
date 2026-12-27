#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use crate::runtime::ConfigSource;
use ccr_app::{
    runtime::{Completion, Platform, RuntimeOwner, TaskEvent},
    usage::read::PreviousSummary,
};
use ccr_db::database::repositories::usage_repo;
use ccr_usage::{
    RecordedCost, UsagePeriodSummary,
    fixtures::{SeedBucket, SeedEvent, create_projection_db, seed_bucket, seed_event},
};
use std::time::Duration;

#[test]
fn scoped_local_detail_rejects_another_platform_before_restoring_missing_source() {
    let (_root, owner, services, path, archive_id) = session_operations::tests::fixture();
    std::fs::remove_file(path).unwrap();
    let read = |platform| {
        InsightsRequests::new(&services)
            .scoped(Some(platform))
            .read(InsightsQuery::Detail {
                archive_id: archive_id.clone(),
                before: None,
            })
    };
    assert!(matches!(
        read(Platform::Claude),
        Err(InsightsError::Unsupported)
    ));
    assert!(matches!(
        read(Platform::Codex),
        Err(InsightsError::Session(SessionError::SourceUnavailable))
    ));
    owner.shutdown();
}

fn key(environment: EnvironmentId) -> RequestKey {
    RequestKey {
        environment,
        platform: Platform::Claude,
        generation: 1,
        request_id: 1,
    }
}
/// Noon on the local report day, as UTC. `read_workbench` windows by local dates,
/// so a UTC calendar date can fall outside that window.
fn hour_on_local_report_day() -> String {
    noon_days_before_report_day(0)
}

fn noon_days_before_report_day(days_ago: i64) -> String {
    let noon = (chrono::Local::now().date_naive() - chrono::Duration::days(days_ago))
        .and_hms_opt(12, 0, 0)
        .expect("noon");
    noon.and_local_timezone(chrono::Local)
        .earliest()
        .expect("local noon")
        .with_timezone(&chrono::Utc)
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string()
}

fn services(owner: &RuntimeOwner, root: &std::path::Path) -> Services {
    Services::new(
        owner.handle(),
        ConfigSource::Fixture {
            profiles: root.join("profiles.toml"),
            registry: root.join("config.toml"),
            delay: Duration::ZERO,
        },
    )
    .with_insights_paths(InsightsPaths {
        usage_root: root.join("llmusage"),
        archive_db: root.join("archive.db"),
        provider_home: root.join("home"),
    })
}
#[gpui_kit::test]
async fn bounded_usage_consumer_preserves_values_and_paginates_without_raw_content(
    cx: &mut gpui_kit::TestAppContext,
) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let paths = create_projection_db(&root.path().join("llmusage"));
    let pool = database::create_pool(&paths.db_path, None).unwrap();
    let conn = pool.get().unwrap();
    seed_bucket(
        &conn,
        &SeedBucket {
            cost_with_cache_usd: 0.123456789,
            ..Default::default()
        },
    );
    for i in 0..101 {
        seed_event(
            &conn,
            &SeedEvent {
                event_key: format!("fixture-{i:03}"),
                ..Default::default()
            },
        );
    }
    drop(conn);
    drop(pool);
    let before = std::fs::read(&paths.db_path).unwrap();
    let requests = InsightsRequests::new(&services(&owner, root.path()));
    let mut read = requests
        .load(
            key(EnvironmentId::Local("fixture".into())),
            InsightsQuery::Usage(QueryFilter::default()),
        )
        .unwrap();
    let Some(TaskEvent::Terminal(result)) = read.next().await else {
        panic!("missing report terminal");
    };
    let Completion::Success(snapshot) = result.as_ref() else {
        panic!("report failed");
    };
    let InsightsSnapshot::Usage(report) = snapshot.as_ref() else {
        panic!("wrong report");
    };
    assert_eq!(report.overview.total.total_tokens, 100);
    assert_eq!(report.models[0].cost_with_cache_usd, 0.123456789);
    assert_eq!(report.providers[0].reasoning_output_tokens, 15);
    let mut first = requests
        .load(
            key(EnvironmentId::Local("fixture".into())),
            InsightsQuery::Logs {
                filter: QueryFilter::default(),
                cursor: None,
                usage_page: false,
            },
        )
        .unwrap();
    let Some(TaskEvent::Terminal(result)) = first.next().await else {
        panic!("missing page terminal");
    };
    let Completion::Success(snapshot) = result.as_ref() else {
        panic!("logs failed");
    };
    let InsightsSnapshot::Logs(page, None) = snapshot.as_ref() else {
        panic!("wrong logs");
    };
    assert_eq!(page.records.len(), 100);
    assert_eq!(page.total, Some(101));
    assert!(page.records.iter().all(|r| r.record_json.is_empty()));
    let first_ids = page
        .records
        .iter()
        .map(|r| r.id.clone())
        .collect::<Vec<_>>();
    let mut second = requests
        .load(
            key(EnvironmentId::Local("fixture".into())),
            InsightsQuery::Logs {
                filter: QueryFilter::default(),
                cursor: page.next_cursor.clone(),
                usage_page: false,
            },
        )
        .unwrap();
    let Some(TaskEvent::Terminal(result)) = second.next().await else {
        panic!("missing second terminal");
    };
    let Completion::Success(snapshot) = result.as_ref() else {
        panic!("second logs failed");
    };
    let InsightsSnapshot::Logs(page, None) = snapshot.as_ref() else {
        panic!("wrong second logs");
    };
    assert_eq!(page.records.len(), 1);
    assert!(!first_ids.contains(&page.records[0].id));
    assert!(page.next_cursor.is_none());
    assert!(!root.path().join("archive.db").exists());
    assert!(!root.path().join("home").exists());
    assert_eq!(before, std::fs::read(paths.db_path).unwrap());
    owner.shutdown();
}
#[gpui_kit::test]
async fn remote_and_unconfigured_reads_fail_closed_without_creating_paths(
    cx: &mut gpui_kit::TestAppContext,
) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let requests = InsightsRequests::new(&services(&owner, root.path()));
    let mut read = requests
        .load(
            key(EnvironmentId::Ssh("remote".into())),
            InsightsQuery::Sessions(SessionListRequest::default()),
        )
        .unwrap();
    assert!(
        matches!(read.next().await,Some(TaskEvent::Terminal(result)) if matches!(result.as_ref(),Completion::Failed(InsightsError::Remote)))
    );
    let mut read = requests
        .load(
            key(EnvironmentId::Local("fixture".into())),
            InsightsQuery::Usage(QueryFilter::default()),
        )
        .unwrap();
    assert!(
        matches!(read.next().await,Some(TaskEvent::Terminal(result)) if matches!(result.as_ref(),Completion::Failed(InsightsError::Missing)))
    );
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
    let services = Services::new(
        owner.handle(),
        ConfigSource::Fixture {
            profiles: root.path().join("p"),
            registry: root.path().join("r"),
            delay: Duration::ZERO,
        },
    );
    let requests = InsightsRequests::new(&services);
    assert!(!requests.configured());
    let mut read = requests
        .load(
            key(EnvironmentId::Local("fixture".into())),
            InsightsQuery::Usage(QueryFilter::default()),
        )
        .unwrap();
    assert!(
        matches!(read.next().await,Some(TaskEvent::Terminal(result)) if matches!(result.as_ref(),Completion::Failed(InsightsError::Unconfigured)))
    );
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
    owner.shutdown();
}
#[test]
fn error_messages_never_expose_storage_or_parser_payloads() {
    for error in [
        UsageError::DbUnreadable("sensitive-path-and-token".into()),
        UsageError::Query("sensitive-path-and-token".into()),
    ] {
        assert!(
            !InsightsError::from(error)
                .message()
                .contains("sensitive-path-and-token")
        );
    }
    for error in [
        SessionError::SourceValidation,
        SessionError::SourceUnavailable,
        SessionError::Database,
    ] {
        assert!(
            !InsightsError::Session(error)
                .message()
                .contains("agent_session_")
        );
    }
}

#[test]
fn archive_refresh_detaches_and_retains_actual_counters_without_touching_provider() {
    let root = tempfile::tempdir().unwrap();
    let pool = database::create_pool(&root.path().join("archive.db"), None).unwrap();
    database::migrations::run_all_migrations(&pool.get().unwrap(), root.path()).unwrap();
    drop(pool);
    let source = root.path().join("home/.pi/agent/sessions/project/s1.jsonl");
    std::fs::create_dir_all(source.parent().unwrap()).unwrap();
    let content = "{\"type\":\"message\",\"message\":{\"role\":\"user\",\"content\":\"synthetic refresh\"}}\n";
    std::fs::write(&source, content).unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let requests = InsightsRequests::new(&services(&owner, root.path()));
    let subscription = requests
        .refresh_archive(key(EnvironmentId::Local("fixture".into())))
        .unwrap()
        .unwrap();
    drop(subscription);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        match requests.refresh_status() {
            RefreshStatus::Finished(_, report) => {
                assert_eq!(report.total.discovered, 1);
                assert_eq!(report.total.parsed, 1);
                assert_eq!(report.total.upserted, 1);
                break;
            }
            RefreshStatus::Running(_) => {
                assert!(
                    std::time::Instant::now() < deadline,
                    "refresh did not finish"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            other => panic!("unexpected refresh status: {other:?}"),
        }
    }
    assert_eq!(std::fs::read_to_string(source).unwrap(), content);
    assert!(!root.path().join("llmusage").exists());
    owner.shutdown();
}

#[test]
fn insights_paths_accept_either_file_and_create_nothing() {
    let root = tempfile::tempdir().unwrap();
    let usage_root = root.path().join("llmusage");
    let usage_db = usage_root.join("llmusage.db");
    let archive = root.path().join("missing").join("usage.db");
    let home = root.path().join("home");
    assert!(
        insights_paths_if_present(usage_root.clone(), &usage_db, archive.clone(), home.clone())
            .is_none()
    );
    assert!(!root.path().join("missing").exists());
    std::fs::create_dir_all(&usage_root).unwrap();
    std::fs::write(&usage_db, b"db").unwrap();
    let usage_only =
        insights_paths_if_present(usage_root.clone(), &usage_db, archive.clone(), home.clone())
            .unwrap();
    assert_eq!(usage_only.usage_root, usage_root);
    assert!(!archive.parent().unwrap().exists());
    std::fs::create_dir_all(archive.parent().unwrap()).unwrap();
    std::fs::write(&archive, b"db").unwrap();
    let paths =
        insights_paths_if_present(usage_root.clone(), &usage_db, archive.clone(), home.clone())
            .unwrap();
    assert_eq!(paths.usage_root, usage_root);
    assert_eq!(paths.archive_db, archive);
    assert_eq!(paths.provider_home, home);
    assert!(!home.exists());
}

#[gpui_kit::test]
async fn workbench_reads_seeded_usage_and_does_not_invent_sessions(
    cx: &mut gpui_kit::TestAppContext,
) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let paths = create_projection_db(&root.path().join("llmusage"));
    let pool = database::create_pool(&paths.db_path, None).unwrap();
    let conn = pool.get().unwrap();
    seed_bucket(
        &conn,
        &SeedBucket {
            hour_start: hour_on_local_report_day(),
            cost_with_cache_usd: 0.123456789,
            ..Default::default()
        },
    );
    drop(conn);
    drop(pool);
    let requests = InsightsRequests::new(&services(&owner, root.path()));
    let archive = root.path().join("archive.db");
    assert!(!archive.exists());
    let mut read = requests
        .load_workbench(key(EnvironmentId::Local("fixture".into())), 7)
        .unwrap();
    let Some(TaskEvent::Terminal(result)) = read.next().await else {
        panic!("missing workbench terminal");
    };
    let Completion::Success(report) = result.as_ref() else {
        panic!("workbench failed");
    };
    assert_eq!(report.requests, 2);
    assert_eq!(report.tokens, 100);
    assert_eq!(report.recorded_cost, RecordedCost::Known(0.123456789));
    assert_eq!(report.session_count, None);
    assert_eq!(report.session_scope, SessionScope::Unindexed);
    // 没有归档时用量部分照常：活动快照仍在，只是会话未知。
    let activity = report.activity.as_ref().expect("usage-only activity");
    assert!(!activity.sessions_indexed);
    assert_eq!(activity.totals.requests, 2);
    assert_eq!(activity.daily.len(), 1);
    assert_eq!(activity.last_7_days.requests, 2);
    let codex = report
        .platforms
        .iter()
        .find(|platform| platform.id == "codex")
        .unwrap();
    assert_eq!(codex.requests, 2);
    // 没有记录的来源不进报告，由界面写成“没有记录”。
    assert_eq!(report.platforms.len(), 1);
    assert!(!archive.exists());
    let empty_archive = database::create_pool(&archive, None).unwrap();
    database::migrations::run_all_migrations(&empty_archive.get().unwrap(), root.path()).unwrap();
    let unindexed = requests.read_workbench(7).unwrap();
    assert_eq!(unindexed.session_scope, SessionScope::Unindexed);
    assert_eq!(unindexed.session_count, None);
    let activity = unindexed.activity.expect("unindexed activity");
    assert!(!activity.sessions_indexed);
    assert_eq!(activity.totals.requests, 2);
    owner.shutdown();
}

#[gpui_kit::test]
async fn unreadable_archive_keeps_activity_and_only_sessions_degrade(
    cx: &mut gpui_kit::TestAppContext,
) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let paths = create_projection_db(&root.path().join("llmusage"));
    let pool = database::create_pool(&paths.db_path, None).unwrap();
    let conn = pool.get().unwrap();
    seed_bucket(
        &conn,
        &SeedBucket {
            hour_start: hour_on_local_report_day(),
            ..Default::default()
        },
    );
    drop(conn);
    drop(pool);
    // 归档文件存在但不是数据库：无论连接池打不开还是查询失败，都要得到纯用量快照。
    std::fs::write(root.path().join("archive.db"), b"not a database").unwrap();
    let requests = InsightsRequests::new(&services(&owner, root.path()));
    let report = requests.read_workbench(7).unwrap();
    assert_eq!(report.session_scope, SessionScope::Unreadable);
    assert_eq!(report.session_count, None);
    let activity = report.activity.expect("activity survives the archive");
    assert!(!activity.sessions_indexed);
    assert_eq!(activity.totals.sessions, 0);
    assert_eq!(activity.totals.requests, 2);
    assert_eq!(activity.last_7_days.requests, 2);
    assert!(activity.agents.iter().any(|agent| agent.source == "codex"));
    owner.shutdown();
}

/// 报告时区中某天零点对应的 UTC 时刻；夏令时跳过零点时取当天第一个存在的时刻。
fn local_day_start(date: NaiveDate) -> DateTime<Utc> {
    (0..24)
        .filter_map(|hour| date.and_hms_opt(hour, 0, 0))
        .find_map(|naive| naive.and_local_timezone(chrono::Local).earliest())
        .expect("local day start")
        .with_timezone(&Utc)
}

/// 写入合成会话；`completed` 是这份归档已保存的上次完整索引时间。
fn seed_sessions(
    root: &std::path::Path,
    created: &[DateTime<Utc>],
    completed: Option<DateTime<Utc>>,
) {
    let pool = database::create_pool(&root.join("archive.db"), None).unwrap();
    let mut conn = pool.get().unwrap();
    database::migrations::run_all_migrations(&conn, root).unwrap();
    for (index, at) in created.iter().enumerate() {
        conn.execute(
            "INSERT INTO usage_session_archive (
                archive_id, session_id, platform, title, cwd, file_path,
                source_variant, source_kind, source_member_id,
                message_count, user_message_count, assistant_message_count, tool_use_count,
                source_fidelity, created_at, updated_at, source_state, archived_at
            ) VALUES (?1, ?1, 'codex', 'Synthetic', '/synthetic', ?1, 'synthetic', 'file', '',
                1, 1, 0, 0, 'full', ?2, ?2, 'live', ?2)",
            [format!("session-{index}"), at.to_rfc3339()],
        )
        .unwrap();
    }
    if let Some(completed) = completed {
        let tx = conn.transaction().unwrap();
        usage_repo::ensure_session_index_record(&tx).unwrap();
        usage_repo::save_session_index_completion(&tx, completed).unwrap();
        tx.commit().unwrap();
    }
}

#[test]
fn workbench_counts_only_sessions_inside_each_selected_range() {
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    create_projection_db(&root.path().join("llmusage"));
    let today = chrono::Local::now().date_naive();
    let day_start = |days_ago| local_day_start(today - chrono::Duration::days(days_ago));
    let second = chrono::Duration::seconds(1);
    // 每个范围各取“首日零点”和“首日零点前一秒”，另加截止日次日零点。
    seed_sessions(
        root.path(),
        &[
            day_start(0),
            day_start(6),
            day_start(6) - second,
            day_start(29),
            day_start(29) - second,
            day_start(89),
            day_start(89) - second,
            day_start(-1),
        ],
        Some(day_start(0)),
    );
    let requests = InsightsRequests::new(&services(&owner, root.path()));
    // 紧邻的等长上一周期：第 7–13 天、第 30–59 天、第 90–179 天。
    for (days, expected, previous) in [(7, 2, 1), (30, 4, 1), (90, 6, 1)] {
        let report = requests.read_workbench(days).unwrap();
        assert_eq!(report.session_scope, SessionScope::Window, "{days}D");
        assert_eq!(report.session_count, Some(expected), "{days}D");
        assert_eq!(report.previous_session_count, Some(previous), "{days}D");
    }
    owner.shutdown();
}

#[test]
fn workbench_never_reads_an_outdated_archive_as_zero_sessions() {
    let today = chrono::Local::now().date_naive();
    let date = |days_ago| today - chrono::Duration::days(days_ago);
    let noon = |days_ago| local_day_start(date(days_ago)) + chrono::Duration::hours(12);
    let read = |created: &[DateTime<Utc>], completed| {
        let root = tempfile::tempdir().unwrap();
        let owner = RuntimeOwner::new().unwrap();
        create_projection_db(&root.path().join("llmusage"));
        seed_sessions(root.path(), created, completed);
        let archive = root.path().join("archive.db");
        let before = std::fs::read(&archive).unwrap();
        let requests = InsightsRequests::new(&services(&owner, root.path()));
        // 打开概览、切换范围再切回来，都不改动归档。
        let readings = [7, 30, 90, 7].map(|days| {
            let report = requests.read_workbench(days).unwrap();
            (report.session_scope, report.session_count)
        });
        assert_eq!(readings[0], readings[3]);
        assert!(
            std::fs::read(&archive).unwrap() == before,
            "reading the overview wrote the archive"
        );
        assert!(matches!(requests.refresh_status(), RefreshStatus::Idle));
        owner.shutdown();
        [readings[0], readings[1], readings[2]]
    };
    let old = [noon(20), noon(60)];
    // 上次完整索引在 10 天前：7D 起始日之前，30D 与 90D 之内。
    assert_eq!(
        read(&old, Some(noon(10))),
        [
            (SessionScope::Stale(Some(date(10))), None),
            (SessionScope::Through(date(10)), Some(1)),
            (SessionScope::Through(date(10)), Some(2)),
        ]
    );
    // 起始日当天仍在范围内，前一天不在；之后由部分成功的索引写入的会话照常计入。
    assert_eq!(
        read(&[noon(3), noon(0)], Some(noon(6)))[0],
        (SessionScope::Through(date(6)), Some(2))
    );
    assert_eq!(
        read(&[noon(3), noon(0)], Some(noon(7)))[0],
        (SessionScope::Stale(Some(date(7))), None)
    );
    // 有会话但无法确认完整索引时间：不当作完整归档。
    assert_eq!(read(&old, None), [(SessionScope::Stale(None), None); 3]);
    // 完整索引成功但没有会话：0 是真实读数。
    assert_eq!(
        read(&[], Some(noon(0))),
        [(SessionScope::Window, Some(0)); 3]
    );
}

/// 报告时区中 `days_ago` 天前的中午，写成用量桶的起始时刻。
fn bucket_on(days_ago: i64) -> SeedBucket {
    let day = chrono::Local::now().date_naive() - chrono::Duration::days(days_ago);
    SeedBucket {
        hour_start: (local_day_start(day) + chrono::Duration::hours(12))
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string(),
        ..Default::default()
    }
}

fn seed_usage(root: &std::path::Path, buckets: &[SeedBucket]) {
    let paths = create_projection_db(&root.join("llmusage"));
    let pool = database::create_pool(&paths.db_path, None).unwrap();
    let conn = pool.get().unwrap();
    for bucket in buckets {
        seed_bucket(&conn, bucket);
    }
}

#[gpui_kit::test]
async fn window_read_respects_saved_environment_and_invalid_preferences(
    cx: &mut gpui_kit::TestAppContext,
) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let source = services(&owner, root.path());
    let path = root.path().join("desktop-gpui/preferences.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        br#"{"version":1,"environment":"ssh:fixture","language":"en","theme":"light","confirm_quit":true}"#,
    )
    .unwrap();
    let (saved, initial) = crate::PendingWindow::start(source.clone())
        .input()
        .await
        .unwrap();
    assert_eq!(saved.environment, EnvironmentId::Ssh("fixture".into()));
    assert!(initial.is_none());
    std::fs::write(&path, b"{broken").unwrap();
    assert!(matches!(
        crate::PendingWindow::start(source).input().await,
        Err(crate::runtime::preferences::PreferencesError::Invalid)
    ));
    assert_eq!(std::fs::read(path).unwrap(), b"{broken");
    assert!(!root.path().join("archive.db").exists());
    owner.shutdown();
}

#[gpui_kit::test]
async fn completed_opening_report_enables_reload_before_the_next_frame(
    cx: &mut gpui_kit::TestAppContext,
) {
    use crate::features::overview::OverviewView;
    use gpui_kit::AppContext;

    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    seed_usage(
        root.path(),
        &[SeedBucket {
            hour_start: hour_on_local_report_day(),
            ..Default::default()
        }],
    );
    let source = services(&owner, root.path());
    let (_, initial) = crate::PendingWindow::start(source).input().await.unwrap();
    let (requests, mut first) = initial.unwrap();
    // 等待真实终态，避免用固定睡眠猜测数据库何时读完。
    let Some(TaskEvent::Terminal(result)) = first.read.next().await else {
        panic!("missing opening report");
    };
    assert!(matches!(result.as_ref(), Completion::Success(_)));
    cx.update(|cx| {
        crate::init_ui(cx);
        let view = cx.new(|cx| OverviewView::with_requests(true, requests, Some(first), cx));
        view.update(cx, |view, cx| {
            view.refresh(cx);
            assert!(
                !view.is_loading(),
                "a completed read must not disable reload"
            );
            view.refresh(cx);
            assert!(view.is_loading(), "manual reload must issue a fresh read");
        });
    });
    owner.shutdown();
}

#[gpui_kit::test]
async fn window_handoff_disallows_stale_archive_or_changed_scope(
    cx: &mut gpui_kit::TestAppContext,
) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    seed_usage(
        root.path(),
        &[SeedBucket {
            hour_start: hour_on_local_report_day(),
            ..Default::default()
        }],
    );
    let source = services(&owner, root.path());
    let (saved, initial) = crate::PendingWindow::start(source.clone())
        .input()
        .await
        .unwrap();
    let (requests, first) = initial.unwrap();
    let local = key(saved.environment.clone());
    let date = requests.report_clock().date();
    let mut read = first.take_if_current(&local, 7, date).unwrap();
    let Some(TaskEvent::Terminal(result)) = read.next().await else {
        panic!("missing initial report");
    };
    let Completion::Success(report) = result.as_ref() else {
        panic!("initial report failed");
    };
    assert_eq!(
        (report.window_days, report.requests, report.tokens),
        (7, 2, 100)
    );
    let start = || InitialWorkbench::start(&requests, &saved.environment).unwrap();
    let stale = start();
    source.session_index.marker_committed();
    assert!(stale.take_if_current(&local, 7, date).is_none());
    assert!(start().take_if_current(&local, 30, date).is_none());
    assert!(
        start()
            .take_if_current(&local, 7, date.succ_opt().unwrap())
            .is_none()
    );
    let remote = EnvironmentId::Ssh("fixture".into());
    assert!(
        start()
            .take_if_current(&key(remote.clone()), 7, date)
            .is_none()
    );
    source.select_environment(remote);
    assert!(InitialWorkbench::start(&requests, &saved.environment).is_none());
    owner.shutdown();
}

#[test]
fn workbench_and_usage_page_compare_the_same_previous_period() {
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    seed_usage(
        root.path(),
        &[
            bucket_on(0),
            SeedBucket {
                event_count: 4,
                total_tokens: 200,
                cost_with_cache_usd: 0.2,
                ..bucket_on(7)
            },
            SeedBucket {
                event_count: 6,
                total_tokens: 300,
                cost_with_cache_usd: 0.4,
                ..bucket_on(40)
            },
        ],
    );
    let requests = InsightsRequests::new(&services(&owner, root.path()));
    let previous = |cost, tokens, requests| UsagePeriodSummary {
        recorded_cost: RecordedCost::Known(cost),
        tokens,
        requests,
        active_days: 1,
    };
    // 上一周期紧邻所选范围且等长：第 7 天属于 7D 的上期，第 40 天属于 30D 的上期。
    for (days, expected) in [
        (7, PreviousSummary::Recorded(previous(0.2, 200, 4))),
        (30, PreviousSummary::Recorded(previous(0.4, 300, 6))),
        (90, PreviousSummary::NoRecords),
    ] {
        let clock = requests.report_clock();
        let (since, until) = clock.window(i64::from(days));
        let report = requests.read_workbench(days).unwrap();
        let PreviousPeriod::Bounded { summary, .. } = &report.comparison.previous else {
            panic!("{days}D has explicit bounds");
        };
        assert_eq!(summary, &expected, "{days}D");
        let InsightsSnapshot::Usage(page) = requests
            .read(InsightsQuery::UsagePage {
                filter: QueryFilter {
                    since: Some(since),
                    until: Some(until),
                    timezone: clock.timezone,
                    ..Default::default()
                },
                as_of: clock.as_of,
            })
            .unwrap()
        else {
            panic!("usage page snapshot");
        };
        assert_eq!(Some(&report.comparison), page.comparison.as_ref());
        assert_eq!(Some(report.recorded_cost), page.recorded_cost);
        assert_eq!(report.requests, page.overview.total_events);
        assert_eq!(report.tokens, page.overview.total.total_tokens);
    }
    owner.shutdown();
}

#[test]
fn workbench_keeps_current_readings_when_the_previous_period_fails() {
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    // 上一周期的 Token 求和溢出，只有这一段读取失败。
    let overflowing = |project: &str, total_tokens| SeedBucket {
        project_hash: project.into(),
        total_tokens,
        ..bucket_on(7)
    };
    seed_usage(
        root.path(),
        &[
            SeedBucket {
                pricing_status: "unknown".into(),
                ..bucket_on(0)
            },
            overflowing("p1", i64::MAX),
            overflowing("p2", 1),
        ],
    );
    let requests = InsightsRequests::new(&services(&owner, root.path()));
    let report = requests.read_workbench(7).unwrap();
    assert_eq!((report.requests, report.tokens), (2, 100));
    assert_eq!(report.recorded_cost, RecordedCost::Unavailable);
    assert!(matches!(
        report.comparison.previous,
        PreviousPeriod::Bounded {
            summary: PreviousSummary::Unreadable,
            ..
        }
    ));
    owner.shutdown();
}

#[gpui_kit::test]
async fn failed_usage_projection_yields_no_activity(cx: &mut gpui_kit::TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let paths = create_projection_db(&root.path().join("llmusage"));
    let pool = database::create_pool(&paths.db_path, None).unwrap();
    let dashboard = ccr_usage::open_dashboard(paths).unwrap();
    // 打开后再删表：能力探测已通过，只有投影查询失败。
    pool.get()
        .unwrap()
        .execute_batch("DROP TABLE usage_bucket_30m")
        .unwrap();
    let requests = InsightsRequests::new(&services(&owner, root.path()));
    assert_eq!(
        requests.read_activity(&dashboard, requests.report_clock()),
        None
    );
    owner.shutdown();
}

#[gpui_kit::test]
async fn workbench_folds_stored_source_aliases_into_one_daily_series(
    cx: &mut gpui_kit::TestAppContext,
) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let paths = create_projection_db(&root.path().join("llmusage"));
    let pool = database::create_pool(&paths.db_path, None).unwrap();
    let conn = pool.get().unwrap();
    let hour = hour_on_local_report_day();
    for (source, event_count, cost_with_cache_usd) in [
        ("antigravity", 2, 0.125),
        ("antigravity_ide", 5, 0.5),
        ("antigravity_app", 3, 0.125),
    ] {
        seed_bucket(
            &conn,
            &SeedBucket {
                source: source.into(),
                hour_start: hour.clone(),
                event_count,
                total_tokens: event_count * 10,
                cost_with_cache_usd,
                ..Default::default()
            },
        );
    }
    seed_bucket(
        &conn,
        &SeedBucket {
            source: "omp".into(),
            hour_start: hour,
            event_count: 7,
            total_tokens: 70,
            cost_with_cache_usd: 0.25,
            ..Default::default()
        },
    );
    drop(conn);
    drop(pool);
    let requests = InsightsRequests::new(&services(&owner, root.path()));
    let mut read = requests
        .load_workbench(key(EnvironmentId::Local("fixture".into())), 7)
        .unwrap();
    let Some(TaskEvent::Terminal(result)) = read.next().await else {
        panic!("missing alias workbench terminal");
    };
    let Completion::Success(report) = result.as_ref() else {
        panic!("alias workbench failed");
    };
    assert_eq!(report.requests, 17);
    assert_eq!(report.tokens, 170);
    assert_eq!(report.recorded_cost, RecordedCost::Known(1.0));
    assert_eq!(report.session_scope, SessionScope::Unindexed);
    for raw in ["antigravity_ide", "antigravity_app", "omp"] {
        assert!(
            report.platforms.iter().all(|platform| platform.id != raw),
            "{raw}"
        );
    }
    let antigravity = report
        .platforms
        .iter()
        .find(|platform| platform.id == "antigravity")
        .unwrap();
    let pi = report
        .platforms
        .iter()
        .find(|platform| platform.id == "pi")
        .unwrap();
    assert_eq!(antigravity.requests, 10);
    assert_eq!(antigravity.tokens, 100);
    // 三种来源都进入逐日序列，合计等于总数。
    assert_eq!(antigravity.requests_by_day.iter().sum::<i64>(), 10);
    let agents = &report.activity.as_ref().unwrap().agents;
    assert_eq!(
        agents
            .iter()
            .map(|agent| (agent.source.as_str(), agent.requests))
            .collect::<Vec<_>>(),
        [("antigravity", 10), ("pi", 7)]
    );
    assert_eq!(pi.requests, 7);
    assert_eq!(pi.tokens, 70);
    assert_eq!(pi.requests_by_day, [0, 0, 0, 0, 0, 0, 7]);
    owner.shutdown();
}

#[test]
fn workbench_reports_a_dense_daily_series_for_every_recorded_source() {
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let paths = create_projection_db(&root.path().join("llmusage"));
    let requests = InsightsRequests::new(&services(&owner, root.path()));

    // 没有任何记录：没有来源，逐日读数仍覆盖整个范围。
    let empty = requests.read_workbench(7).unwrap();
    assert_eq!(empty.requests, 0);
    assert!(empty.platforms.is_empty());
    assert_eq!(empty.days.len(), 7);

    let pool = database::create_pool(&paths.db_path, None).unwrap();
    let conn = pool.get().unwrap();
    // 8 个来源；Codex 是 Claude 的 40 倍，Grok 最少，范围外的记录不计入。
    for (source, days_ago, requests) in [
        ("codex", 6, 100),
        ("codex", 0, 300),
        ("claude", 2, 4),
        ("claude", 1, 6),
        ("claude", 7, 900),
        ("antigravity_app", 5, 9),
        ("opencode", 4, 8),
        ("kimi_code", 3, 7),
        ("pi", 3, 6),
        ("zcode", 3, 5),
        ("grok", 1, 1),
    ] {
        seed_bucket(
            &conn,
            &SeedBucket {
                source: source.into(),
                hour_start: noon_days_before_report_day(days_ago),
                event_count: requests,
                total_tokens: requests * 10,
                ..Default::default()
            },
        );
    }
    drop(conn);
    drop(pool);
    let report = requests.read_workbench(7).unwrap();
    let series: Vec<(&str, i64, &[i64])> = report
        .platforms
        .iter()
        .map(|source| {
            (
                source.id.as_str(),
                source.requests,
                source.requests_by_day.as_slice(),
            )
        })
        .collect();
    assert_eq!(
        series,
        [
            ("codex", 400, &[100, 0, 0, 0, 0, 0, 300][..]),
            ("claude", 10, &[0, 0, 0, 0, 4, 6, 0]),
            ("antigravity", 9, &[0, 9, 0, 0, 0, 0, 0]),
            ("opencode", 8, &[0, 0, 8, 0, 0, 0, 0]),
            ("kimi_code", 7, &[0, 0, 0, 7, 0, 0, 0]),
            ("pi", 6, &[0, 0, 0, 6, 0, 0, 0]),
            ("zcode", 5, &[0, 0, 0, 5, 0, 0, 0]),
            ("grok", 1, &[0, 0, 0, 0, 0, 1, 0]),
        ]
    );
    assert_eq!((report.requests, report.tokens), (446, 4460));
    // 每日序列与日期一一对应，合计等于请求总数。
    assert!(
        report
            .platforms
            .iter()
            .all(|source| source.requests_by_day.len() == report.days.len())
    );
    let charted: i64 = series.iter().flat_map(|(.., days)| days.iter()).sum();
    assert_eq!(charted, report.requests);
    owner.shutdown();
}

#[gpui_kit::test]
async fn missing_archive_is_unindexed_and_creates_nothing(cx: &mut gpui_kit::TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let requests = InsightsRequests::new(&services(&owner, root.path()));
    let mut read = requests
        .load(
            key(EnvironmentId::Local("fixture".into())),
            InsightsQuery::Sessions(SessionListRequest::default()),
        )
        .unwrap();
    let Some(TaskEvent::Terminal(result)) = read.next().await else {
        panic!("missing session terminal");
    };
    let Completion::Success(snapshot) = result.as_ref() else {
        panic!("session read failed");
    };
    let InsightsSnapshot::Sessions {
        page,
        statuses,
        archive_present: false,
        index: Some(ArchiveIndex::Unindexed),
        indexed,
    } = snapshot.as_ref()
    else {
        panic!("wrong session snapshot");
    };
    assert!(!indexed);
    assert!(page.items.is_empty());
    assert_eq!(statuses.len(), 8);
    assert!(statuses.iter().all(|status| {
        status.availability == ccr_store::sessions::ProviderAvailability::NotInstalled
    }));
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
    owner.shutdown();
}

#[test]
fn usage_latency_samples_only_successful_opened_report_body_and_keeps_captured_owners_isolated() {
    let owner = RuntimeOwner::new().unwrap();
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    create_projection_db(&first.path().join("llmusage"));
    create_projection_db(&second.path().join("llmusage"));
    let selected = services(&owner, first.path());
    let other = services(&owner, second.path());
    let requests = InsightsRequests::new(&selected);
    let snapshot = |services: &Services| services.usage_report_latency.lock().unwrap().snapshot();
    assert_eq!(snapshot(&selected).p95_ms, None);
    assert_eq!(snapshot(&other).sample_count, 0);
    requests
        .read(InsightsQuery::Usage(QueryFilter::default()))
        .unwrap();
    assert_eq!(snapshot(&selected).sample_count, 1);
    assert!(snapshot(&selected).p95_ms.unwrap().is_finite());
    assert_eq!(snapshot(&other).sample_count, 0);
    // Queries other than the successful report body never enter this cohort.
    requests
        .read(InsightsQuery::Logs {
            filter: QueryFilter::default(),
            cursor: None,
            usage_page: false,
        })
        .unwrap();
    let invalid = QueryFilter {
        since: NaiveDate::from_ymd_opt(2000, 1, 2),
        until: NaiveDate::from_ymd_opt(2000, 1, 1),
        ..Default::default()
    };
    assert!(requests.read(InsightsQuery::Usage(invalid)).is_err());
    assert_eq!(snapshot(&selected).sample_count, 1);
    let unchanged = selected
        .clone()
        .with_insights_paths(selected.insights_paths().unwrap());
    assert!(Arc::ptr_eq(
        &selected.usage_report_latency,
        &unchanged.usage_report_latency
    ));
    let rebound = selected
        .clone()
        .with_insights_paths(other.insights_paths().unwrap());
    assert!(!Arc::ptr_eq(
        &selected.usage_report_latency,
        &rebound.usage_report_latency
    ));
    assert_eq!(snapshot(&rebound).sample_count, 0);
    let absent = tempfile::tempdir().unwrap();
    let missing = services(&owner, absent.path());
    assert!(
        InsightsRequests::new(&missing)
            .read(InsightsQuery::Usage(QueryFilter::default()))
            .is_err()
    );
    assert_eq!(snapshot(&missing).sample_count, 0);
    assert!(!absent.path().join("llmusage").exists());
    assert_eq!(snapshot(&selected.clone()).sample_count, 1);
    owner.shutdown();
}
