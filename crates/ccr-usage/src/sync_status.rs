//! Read-only view of the last llmusage usage import.
//!
//! Upstream contract (bahayonghang/llmuasage, main@adf657d): `run_log` rows are
//! written by `src/store/run_log.rs`, `worker_lock` by `src/store/lock.rs`.
//! Check both again when the llmusage CLI is upgraded.

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension};

use crate::capabilities::column_exists;

/// 上游唯一的工作锁行（`WORKER_LOCK_NAME`）；手动命令和库调用共用它。
const WORKER_LOCK_NAME: &str = "sync-worker";
/// 用量导入命令族（上游 `USAGE_IMPORT_COMMANDS`）；`serve`、`export html` 等不算同步。
pub(crate) const USAGE_IMPORT_COMMANDS: [&str; 3] = ["sync", "sync --rebuild", "hook-run"];

/// How the latest usage import stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncRunState {
    Succeeded,
    /// Still marked running, and its worker lock is live.
    Running,
    /// Still marked running, but no live lock can be shown to belong to it.
    Interrupted,
    Failed,
    Aborted,
}

/// Import times and outcome recorded by llmusage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsageSyncStatus {
    /// Raw RFC3339 finish time of the last successful import.
    pub last_success_at: Option<String>,
    /// `None` when no import is recorded, or this database cannot tell.
    pub latest: Option<SyncRunState>,
}

pub(crate) fn read(conn: &Connection, now: DateTime<Utc>) -> rusqlite::Result<UsageSyncStatus> {
    // 旧库缺表缺字段与读取失败是两回事：前者按已有字段作答，后者作为错误返回。
    if !has_columns(conn, "run_log", &["command", "status", "finished_at"])? {
        return Ok(UsageSyncStatus {
            last_success_at: None,
            latest: None,
        });
    }
    let last_success_at = conn.query_row(
        "SELECT MAX(finished_at) FROM run_log
         WHERE status = 'success' AND command IN (?1, ?2, ?3)",
        USAGE_IMPORT_COMMANDS,
        |row| row.get(0),
    )?;
    Ok(UsageSyncStatus {
        last_success_at,
        latest: latest_run(conn, now)?,
    })
}

fn latest_run(conn: &Connection, now: DateTime<Utc>) -> rusqlite::Result<Option<SyncRunState>> {
    if !has_columns(conn, "run_log", &["id"])? {
        return Ok(None);
    }
    let latest = conn
        .query_row(
            "SELECT id, status FROM run_log
             WHERE command IN (?1, ?2, ?3) ORDER BY id DESC LIMIT 1",
            USAGE_IMPORT_COMMANDS,
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?;
    let Some((id, status)) = latest else {
        return Ok(None);
    };
    match status.as_str() {
        "success" => Ok(Some(SyncRunState::Succeeded)),
        "failed" => Ok(Some(SyncRunState::Failed)),
        "aborted" => Ok(Some(SyncRunState::Aborted)),
        "running" => running_state(conn, id, now),
        _ => Ok(None),
    }
}

/// 只有取锁不晚于记录开始、且租约未到期的锁才属于这次同步。
fn running_state(
    conn: &Connection,
    run: i64,
    now: DateTime<Utc>,
) -> rusqlite::Result<Option<SyncRunState>> {
    if !has_columns(conn, "run_log", &["started_at"])?
        || !has_columns(
            conn,
            "worker_lock",
            &["lock_name", "acquired_at", "lease_expires_at"],
        )?
    {
        return Ok(None);
    }
    let started_at: Option<String> = conn.query_row(
        "SELECT started_at FROM run_log WHERE id = ?1",
        [run],
        |row| row.get(0),
    )?;
    let lock = conn
        .query_row(
            "SELECT acquired_at, lease_expires_at FROM worker_lock WHERE lock_name = ?1",
            [WORKER_LOCK_NAME],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                ))
            },
        )
        .optional()?;
    // 没有锁、租约到期或到期时间读不出（上游同样按到期处理），都不能说明有进程在写这条记录。
    let live = lock.filter(|(_, lease)| {
        lease
            .as_deref()
            .and_then(instant)
            .is_some_and(|expires_at| expires_at > now)
    });
    let Some((acquired_at, _)) = live else {
        return Ok(Some(SyncRunState::Interrupted));
    };
    // 旧库缺少这些字段时上面已经返回；字段都在而值读不出，就证明不了锁属于这条记录。
    let (Some(acquired_at), Some(started_at)) = (
        acquired_at.as_deref().and_then(instant),
        started_at.as_deref().and_then(instant),
    ) else {
        return Ok(Some(SyncRunState::Interrupted));
    };
    // 上游记录只写到整秒、锁写到小数秒：先把取锁时间截到整秒，否则一秒内启动的
    // 同步会被判成“锁晚于记录”。
    Ok(Some(if acquired_at.timestamp() <= started_at.timestamp() {
        SyncRunState::Running
    } else {
        SyncRunState::Interrupted
    }))
}

fn instant(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|value| value.with_timezone(&Utc))
}

fn has_columns(conn: &Connection, table: &str, columns: &[&str]) -> rusqlite::Result<bool> {
    for column in columns {
        if !column_exists(conn, table, column)? {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        AppPaths, Dashboard, UsageError,
        fixtures::{corrupt_run_log, create_projection_db, seed_run, seed_worker_lock},
    };

    const NOW: &str = "2026-11-06T09:30:00Z";
    const EARLIER_SUCCESS: &str = "2026-11-05T14:34:00Z";

    struct Fixture {
        _root: tempfile::TempDir,
        paths: AppPaths,
        conn: Connection,
    }

    impl Fixture {
        fn new() -> Self {
            let root = tempfile::TempDir::new().expect("fixture root");
            let paths = create_projection_db(root.path());
            let conn = Connection::open(&paths.db_path).expect("fixture db");
            Self {
                _root: root,
                paths,
                conn,
            }
        }

        /// 先有一次成功同步，再追加被测记录。
        fn after_success(command: &str, status: &str, started_at: &str) -> Self {
            let fixture = Self::new();
            seed_run(
                &fixture.conn,
                "sync",
                "success",
                "2026-11-05T14:33:00Z",
                Some(EARLIER_SUCCESS),
            );
            let finished = (status != "running").then_some("2026-11-06T09:20:00Z");
            seed_run(&fixture.conn, command, status, started_at, finished);
            fixture
        }

        fn read(&self) -> Result<UsageSyncStatus, UsageError> {
            let now = DateTime::parse_from_rfc3339(NOW)
                .expect("fixture clock")
                .with_timezone(&Utc);
            Dashboard::open(self.paths.clone())
                .expect("dashboard")
                .usage_sync_status(now)
        }

        fn latest(&self) -> Option<SyncRunState> {
            let status = self.read().expect("sync status");
            assert_eq!(status.last_success_at.as_deref(), Some(EARLIER_SUCCESS));
            status.latest
        }
    }

    #[test]
    fn finished_imports_report_their_outcome_and_keep_the_last_success() {
        for (status, expected) in [
            ("failed", SyncRunState::Failed),
            ("aborted", SyncRunState::Aborted),
        ] {
            for command in ["sync", "sync --rebuild", "hook-run"] {
                let fixture = Fixture::after_success(command, status, "2026-11-06T09:10:00Z");
                assert_eq!(fixture.latest(), Some(expected), "{command} {status}");
            }
        }
        let fixture = Fixture::after_success("sync", "failed", "2026-11-06T09:00:00Z");
        seed_run(
            &fixture.conn,
            "sync --rebuild",
            "success",
            "2026-11-06T09:21:00Z",
            Some("2026-11-06T09:22:00Z"),
        );
        assert_eq!(
            fixture.read().expect("sync status"),
            UsageSyncStatus {
                last_success_at: Some("2026-11-06T09:22:00Z".into()),
                latest: Some(SyncRunState::Succeeded),
            }
        );
        assert_eq!(
            Fixture::new().read().expect("no import"),
            UsageSyncStatus {
                last_success_at: None,
                latest: None,
            }
        );
    }

    #[test]
    fn running_needs_a_live_lock_taken_before_the_record() {
        let started = "2026-11-06T09:10:05Z";
        let cases = [
            // 上游先取锁再写记录；锁时间有小数秒，记录只到整秒，所以同一秒内算不晚于。
            ("2026-11-06T09:10:01.250Z", "2026-11-06T09:40:00Z", true),
            ("2026-11-06T09:10:05.900Z", "2026-11-06T09:40:00Z", true),
            // 其他进程后来取得的锁。
            ("2026-11-06T09:10:06Z", "2026-11-06T09:40:06Z", false),
            // 锁已过期；恰好到期也算过期（上游 `lease_expired`）。
            ("2026-11-06T09:10:01Z", "2026-11-06T09:29:59Z", false),
            ("2026-11-06T09:10:01Z", NOW, false),
            // 上游把读不出的到期时间视为已过期。
            ("2026-11-06T09:10:01Z", "later", false),
            // 读不出取锁时间就不能确认锁属于这条记录。
            ("earlier", "2026-11-06T09:40:00Z", false),
        ];
        for (acquired_at, lease, live) in cases {
            let fixture = Fixture::after_success("sync", "running", started);
            seed_worker_lock(&fixture.conn, acquired_at, lease);
            let expected = if live {
                SyncRunState::Running
            } else {
                SyncRunState::Interrupted
            };
            assert_eq!(fixture.latest(), Some(expected), "{acquired_at} {lease}");
        }
        let without_lock = Fixture::after_success("sync", "running", started);
        assert_eq!(without_lock.latest(), Some(SyncRunState::Interrupted));
        // 字段都在，只是值为空或读不出：仍不满足“正在同步”的条件。
        for change in [
            "UPDATE worker_lock SET acquired_at = NULL",
            "UPDATE worker_lock SET lease_expires_at = ''",
            "UPDATE run_log SET started_at = '' WHERE status = 'running'",
            "UPDATE run_log SET started_at = 'earlier' WHERE status = 'running'",
        ] {
            let fixture = Fixture::after_success("sync", "running", started);
            seed_worker_lock(
                &fixture.conn,
                "2026-11-06T09:10:01Z",
                "2026-11-06T09:40:00Z",
            );
            fixture.conn.execute_batch(change).expect("unreadable time");
            assert_eq!(
                fixture.latest(),
                Some(SyncRunState::Interrupted),
                "{change}"
            );
        }
    }

    #[test]
    fn a_first_import_can_run_before_any_success() {
        let fixture = Fixture::new();
        seed_run(
            &fixture.conn,
            "sync",
            "running",
            "2026-11-06T09:10:00Z",
            None,
        );
        seed_worker_lock(
            &fixture.conn,
            "2026-11-06T09:09:58.1Z",
            "2026-11-06T09:39:58.1Z",
        );
        assert_eq!(
            fixture.read().expect("sync status"),
            UsageSyncStatus {
                last_success_at: None,
                latest: Some(SyncRunState::Running),
            }
        );
    }

    #[test]
    fn only_import_commands_count_in_record_order() {
        // 其他命令更晚的记录和它取得的锁都不影响同步状态。
        let fixture = Fixture::after_success("sync", "failed", "2026-11-06T09:10:00Z");
        seed_run(
            &fixture.conn,
            "export html",
            "success",
            "2026-11-06T09:25:00Z",
            Some("2026-11-06T09:26:00Z"),
        );
        seed_run(
            &fixture.conn,
            "serve",
            "running",
            "2026-11-06T09:27:00Z",
            None,
        );
        seed_worker_lock(
            &fixture.conn,
            "2026-11-06T09:27:00Z",
            "2026-11-06T09:57:00Z",
        );
        assert_eq!(fixture.latest(), Some(SyncRunState::Failed));

        // 记录顺序优先于开始时间：系统时钟回拨后写入的记录仍是最新一条。
        let rewound = Fixture::after_success("sync", "failed", "2026-11-06T09:10:00Z");
        seed_run(
            &rewound.conn,
            "sync",
            "aborted",
            "2026-11-06T08:00:00Z",
            Some("2026-11-06T08:01:00Z"),
        );
        assert_eq!(rewound.latest(), Some(SyncRunState::Aborted));
    }

    #[test]
    fn older_databases_report_only_the_last_success() {
        let running = |change: &str| {
            let fixture = Fixture::after_success("sync", "running", "2026-11-06T09:10:00Z");
            seed_worker_lock(
                &fixture.conn,
                "2026-11-06T09:09:58Z",
                "2026-11-06T09:39:58Z",
            );
            fixture.conn.execute_batch(change).expect("older schema");
            fixture
        };
        for change in [
            "DROP TABLE worker_lock",
            "ALTER TABLE worker_lock DROP COLUMN acquired_at",
            "ALTER TABLE worker_lock DROP COLUMN lease_expires_at",
            "ALTER TABLE run_log DROP COLUMN started_at",
            "CREATE TABLE old(command TEXT, status TEXT, finished_at TEXT);
             INSERT INTO old SELECT command, status, finished_at FROM run_log;
             DROP TABLE run_log;
             ALTER TABLE old RENAME TO run_log",
            // 未来版本的新状态同样不猜。
            "UPDATE run_log SET status = 'paused' WHERE status = 'running'",
        ] {
            assert_eq!(running(change).latest(), None, "{change}");
        }
        // 已结束的结果不依赖锁表。
        let failed = Fixture::after_success("sync", "failed", "2026-11-06T09:10:00Z");
        failed
            .conn
            .execute_batch("DROP TABLE worker_lock")
            .expect("older schema");
        assert_eq!(failed.latest(), Some(SyncRunState::Failed));
        // 连运行记录表都没有时没有成功记录可读，也不是错误。
        let bare = Fixture::new();
        bare.conn
            .execute_batch("DROP TABLE run_log")
            .expect("older schema");
        assert_eq!(
            bare.read().expect("no run log"),
            UsageSyncStatus {
                last_success_at: None,
                latest: None,
            }
        );
    }

    #[test]
    fn unreadable_records_are_an_error_and_not_a_missing_success() {
        let Fixture { _root, paths, conn } =
            Fixture::after_success("sync", "failed", "2026-11-06T09:10:00Z");
        drop(conn);
        corrupt_run_log(&paths);
        let dashboard = Dashboard::open(paths).expect("dashboard still opens");
        assert!(matches!(
            dashboard.usage_sync_status(Utc::now()),
            Err(UsageError::Query(_))
        ));
        assert!(dashboard.overview(&crate::QueryFilter::default()).is_ok());
    }
}
