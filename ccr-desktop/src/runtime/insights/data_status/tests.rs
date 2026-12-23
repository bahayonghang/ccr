#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use crate::runtime::{ConfigSource, Services, insights::InsightsPaths};
use ccr_app::runtime::{Completion, EnvironmentId, Platform, RuntimeOwner, TaskEvent};
use ccr_usage::fixtures::{corrupt_run_log, create_projection_db, seed_run, seed_worker_lock};
use chrono::{Duration, Utc};
use rusqlite::Connection;

fn clock(now: &str) -> ReportClock {
    ReportClock::fixed_utc(
        DateTime::parse_from_rfc3339(now)
            .unwrap()
            .with_timezone(&Utc),
    )
}

fn reading(last_success_at: Option<&str>, latest: Option<SyncRunState>) -> UsageSyncReading {
    UsageSyncReading::at(
        &UsageSyncStatus {
            last_success_at: last_success_at.map(Into::into),
            latest,
        },
        clock("2026-11-06T09:30:00Z"),
    )
}

#[test]
fn last_success_uses_the_report_timezone_and_marks_older_days_stale() {
    for (raw, expected, stale) in [
        (
            Some("2026-11-06T02:04:00Z"),
            LastSuccess::At("11-06 02:04".into()),
            false,
        ),
        (
            Some("2026-11-05T23:59:00Z"),
            LastSuccess::At("11-05 23:59".into()),
            true,
        ),
        // 带偏移的时间先换算到报告时区再比日期：+08:00 的 07:00 是 UTC 前一天 23:00。
        (
            Some("2026-11-06T07:00:00+08:00"),
            LastSuccess::At("11-05 23:00".into()),
            true,
        ),
        // 没有记录与读不出的时间都没有时刻可写，都算过期。
        (None, LastSuccess::NotRecorded, true),
        (Some("yesterday"), LastSuccess::UnknownTime, true),
    ] {
        let reading = reading(raw, Some(SyncRunState::Succeeded));
        assert_eq!(
            (reading.last_success, reading.stale),
            (expected, stale),
            "{raw:?}"
        );
    }
}

#[test]
fn a_new_import_is_offered_only_when_stale_or_abnormal() {
    let fresh = Some("2026-11-06T02:04:00Z");
    let old = Some("2026-11-05T02:04:00Z");
    for (last, latest, offered) in [
        (fresh, Some(SyncRunState::Succeeded), false),
        (fresh, None, false),
        (fresh, Some(SyncRunState::Failed), true),
        (fresh, Some(SyncRunState::Interrupted), true),
        (fresh, Some(SyncRunState::Aborted), true),
        (old, Some(SyncRunState::Succeeded), true),
        (None, None, true),
        // 正在同步优先于过期，首次同步还没有成功记录时也一样。
        (old, Some(SyncRunState::Running), false),
        (None, Some(SyncRunState::Running), false),
    ] {
        assert_eq!(
            reading(last, latest).needs_sync(),
            offered,
            "{last:?} {latest:?}"
        );
    }
}

fn requests(owner: &RuntimeOwner, root: &std::path::Path) -> InsightsRequests {
    InsightsRequests::new(
        &Services::new(
            owner.handle(),
            ConfigSource::Fixture {
                profiles: root.join("profiles.toml"),
                registry: root.join("config.toml"),
                delay: std::time::Duration::ZERO,
            },
        )
        .with_insights_paths(InsightsPaths {
            usage_root: root.join("llmusage"),
            archive_db: root.join("archive.db"),
            provider_home: root.join("home"),
        }),
    )
}

async fn load(
    requests: &InsightsRequests,
    environment: EnvironmentId,
) -> Result<UsageDataStatus, InsightsError> {
    let mut read = requests
        .load_usage_status(RequestKey {
            environment,
            platform: Platform::Claude,
            generation: 1,
            request_id: 1,
        })
        .unwrap();
    while let Some(event) = read.next().await {
        if let TaskEvent::Terminal(result) = event {
            return match result.as_ref() {
                Completion::Success(status) => Ok(status.clone()),
                Completion::Failed(error) => Err(*error),
                _ => panic!("status read ended without a result"),
            };
        }
    }
    panic!("status read closed early");
}

#[gpui_kit::test]
async fn status_is_read_on_its_own_without_writing_the_database(cx: &mut gpui_kit::TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let requests = requests(&owner, root.path());
    let local = EnvironmentId::Local("fixture".into());
    // 没有库：如实返回，不建目录也不建库。
    assert_eq!(
        load(&requests, local.clone()).await,
        Ok(UsageDataStatus::Missing)
    );
    assert!(!root.path().join("llmusage").exists());

    // 过期的锁和没有写完的记录原样保留：状态只读，不清锁、不改记录。
    let paths = create_projection_db(&root.path().join("llmusage"));
    let conn = Connection::open(&paths.db_path).unwrap();
    let now = Utc::now();
    let at = |minutes| (now - Duration::minutes(minutes)).to_rfc3339();
    seed_run(&conn, "sync", "success", &at(200), Some(&at(199)));
    seed_run(&conn, "sync", "running", &at(90), None);
    seed_worker_lock(&conn, &at(91), &at(61));
    let before = std::fs::read(&paths.db_path).unwrap();
    let Ok(UsageDataStatus::Known(reading)) = load(&requests, local.clone()).await else {
        panic!("known status");
    };
    assert_eq!(reading.latest, Some(SyncRunState::Interrupted));
    assert!(matches!(reading.last_success, LastSuccess::At(_)));
    assert_eq!(std::fs::read(&paths.db_path).unwrap(), before);

    drop(conn);
    corrupt_run_log(&paths);
    assert_eq!(
        load(&requests, local).await,
        Ok(UsageDataStatus::Unreadable)
    );
    // SSH 环境没有本机状态。
    assert_eq!(
        load(&requests, EnvironmentId::Ssh("remote".into())).await,
        Err(InsightsError::LocalOnly)
    );
    owner.shutdown();
}
