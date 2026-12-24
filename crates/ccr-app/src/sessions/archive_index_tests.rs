//! 完整索引时间的读取、保存与旧归档回退。只用公共入口观察结果。
use super::*;
use crate::usage::report_clock::ReportClock;
use archive_index::{ArchiveCoverage, ArchiveIndex};
use chrono::NaiveDate;
use refresh::{RefreshReport, refresh_archive_with_registry};
use rusqlite::Connection;
use std::{fs, path::Path};

/// 保存完整索引时间之前的归档结构，由旧版本建库；没有迁移记录，也从未由 Tauri 打开。
/// 这是冻结的历史结构，不随当前 schema 更新。
const LEGACY_SCHEMA: &str = include_str!("fixtures/legacy_archive.sql");

struct Fixture {
    root: tempfile::TempDir,
    registry: AgentSessionProviderRegistry,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let registry =
            AgentSessionProviderRegistry::new(root.path().into()).without_environment_overrides();
        Self { root, registry }
    }

    /// 每次都重新打开，等同于重启应用后的第一次访问。
    fn open(&self) -> DbPool {
        ccr_core::core::sqlite::open_existing_sqlite_pool(&self.db()).unwrap()
    }

    fn db(&self) -> std::path::PathBuf {
        self.root.path().join("archive.db")
    }

    fn sql(&self, sql: &str) {
        Connection::open(self.db())
            .unwrap()
            .execute_batch(sql)
            .unwrap();
    }

    fn write(&self, name: &str, body: &str) -> std::path::PathBuf {
        let dir = self.root.path().join(".pi/agent/sessions/project");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        fs::write(&path, body).unwrap();
        path
    }

    fn session(&self, name: &str) {
        self.write(
            name,
            r#"{"type":"message","message":{"role":"user","content":"fixture"}}"#,
        );
    }

    fn scan(&self) -> RefreshReport {
        refresh_archive_with_registry(&self.open(), &self.registry).unwrap()
    }

    fn index(&self) -> ArchiveIndex {
        ArchiveIndex::read(&self.open().get().unwrap()).unwrap()
    }

    /// 旧版本完整索引过两个来源的归档：两个来源的成功时间不同。
    fn legacy(&self) {
        self.sql(LEGACY_SCHEMA);
        for name in ["a.jsonl", "b.jsonl"] {
            self.session(name);
        }
        assert_eq!(self.scan().total.errors, 0);
        // 去掉新版本写下的结构，还原旧版本留下的库。
        self.sql("DROP TABLE usage_session_index_state");
        for (name, at) in [
            ("a.jsonl", "2026-03-01T08:00:00+00:00"),
            ("b.jsonl", "2026-03-04T20:30:00+00:00"),
        ] {
            assert_eq!(
                Connection::open(self.db())
                    .unwrap()
                    .execute(
                        "UPDATE usage_session_source_state SET last_success_at = ?1
                         WHERE source_path LIKE '%' || ?2",
                        [at, name],
                    )
                    .unwrap(),
                1
            );
        }
        assert_eq!(schema(&self.db()).len(), 3);
    }
}

fn time(value: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value)
        .unwrap()
        .with_timezone(&Utc)
}

fn schema(db: &Path) -> Vec<String> {
    let conn = Connection::open(db).unwrap();
    let mut stmt = conn
        .prepare("SELECT name || ' ' || sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY name")
        .unwrap();
    stmt.query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

/// 两张旧表的全部原值。
fn rows(db: &Path) -> Vec<Vec<rusqlite::types::Value>> {
    let conn = Connection::open(db).unwrap();
    let mut all = Vec::new();
    for table in ["usage_session_archive", "usage_session_source_state"] {
        let mut stmt = conn
            .prepare(&format!("SELECT * FROM {table} ORDER BY 1, 2"))
            .unwrap();
        let columns = stmt.column_count();
        all.extend(
            stmt.query_map([], |row| (0..columns).map(|i| row.get(i)).collect())
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap(),
        );
    }
    all
}

#[test]
fn a_complete_index_is_kept_across_reopening_and_advances_without_changes() {
    let fixture = Fixture::new();
    drop(pool(fixture.root.path()));
    assert_eq!(fixture.index(), ArchiveIndex::Unindexed);

    // 完整索引成功但没有会话：时间已知，不再是未索引。
    let empty = fixture.scan().completed_at.unwrap();
    assert_eq!(fixture.index(), ArchiveIndex::CompletedAt(empty));

    fixture.session("one.jsonl");
    let first = fixture.scan().completed_at.unwrap();
    assert!(first > empty);
    let unchanged = fixture.scan();
    assert_eq!(
        (unchanged.total.upserted, unchanged.total.unchanged),
        (0, 1)
    );
    let second = unchanged.completed_at.unwrap();
    assert!(second > first);
    assert_eq!(fixture.index(), ArchiveIndex::CompletedAt(second));
}

#[test]
fn partial_failed_and_rolled_back_indexes_keep_the_last_complete_time() {
    let fixture = Fixture::new();
    drop(pool(fixture.root.path()));
    fixture.session("one.jsonl");
    let complete = fixture.scan().completed_at.unwrap();

    let bad = fixture.write("bad.jsonl", "{broken");
    fixture.session("two.jsonl");
    let partial = fixture.scan();
    assert_eq!((partial.total.errors, partial.total.upserted), (1, 1));
    assert_eq!(partial.completed_at, None);
    assert_eq!(fixture.index(), ArchiveIndex::CompletedAt(complete));

    // 提交前失败：整个事务回滚，时间与其他内容都不变。
    fs::remove_file(bad).unwrap();
    fixture.session("three.jsonl");
    fixture.sql(
        "CREATE TRIGGER fail_write BEFORE INSERT ON usage_session_archive
         BEGIN SELECT RAISE(ABORT, 'fixture'); END",
    );
    assert!(refresh_archive_with_registry(&fixture.open(), &fixture.registry).is_err());
    assert_eq!(fixture.index(), ArchiveIndex::CompletedAt(complete));

    fixture.sql("DROP TRIGGER fail_write");
    let recovered = fixture.scan().completed_at.unwrap();
    assert_eq!(fixture.index(), ArchiveIndex::CompletedAt(recovered));
}

#[test]
fn a_first_index_that_only_partly_succeeds_is_not_a_complete_archive() {
    let fixture = Fixture::new();
    drop(pool(fixture.root.path()));
    fixture.write("bad.jsonl", "{broken");
    assert_eq!(fixture.scan().total.errors, 1);
    // 没有写入任何会话，但已留下索引记录：时间未知，不是未索引。
    assert_eq!(fixture.index(), ArchiveIndex::TimeUnknown);
    // 来源状态和完成记录各自都足以说明索引运行过。
    fixture.sql("DELETE FROM usage_session_source_state");
    assert_eq!(fixture.index(), ArchiveIndex::TimeUnknown);
    fixture.session("good.jsonl");
    assert_eq!(fixture.scan().total.upserted, 1);
    assert_eq!(fixture.index(), ArchiveIndex::TimeUnknown);
}

#[test]
fn a_legacy_archive_whose_sources_all_failed_was_still_indexed() {
    let fixture = Fixture::new();
    fixture.legacy();
    fixture.sql(
        "DELETE FROM usage_session_archive;
         UPDATE usage_session_source_state
         SET last_success_at = NULL, last_error_code = 'provider_parse_failed'",
    );
    let (bytes, tables) = (fs::read(fixture.db()).unwrap(), schema(&fixture.db()));
    assert_eq!(fixture.index(), ArchiveIndex::TimeUnknown);
    assert!(
        fs::read(fixture.db()).unwrap() == bytes,
        "reading wrote the archive"
    );
    assert_eq!(schema(&fixture.db()), tables);
}

#[test]
fn a_legacy_archive_is_dated_only_without_failed_sources_and_never_written_by_reads() {
    let fixture = Fixture::new();
    fixture.legacy();
    let (bytes, tables) = (fs::read(fixture.db()).unwrap(), schema(&fixture.db()));
    // 各来源成功时间的最大值。
    assert_eq!(
        fixture.index(),
        ArchiveIndex::CompletedAt(time("2026-03-04T20:30:00Z"))
    );
    assert!(
        fs::read(fixture.db()).unwrap() == bytes,
        "reading wrote the archive"
    );
    assert_eq!(schema(&fixture.db()), tables);

    // 有一个来源失败、从未成功或时间读不出，都不能确认完整索引。
    for broken in [
        "last_error_code = 'provider_parse_failed'",
        "last_success_at = NULL",
        "last_success_at = 'yesterday'",
    ] {
        let fixture = Fixture::new();
        fixture.legacy();
        fixture.sql(&format!(
            "UPDATE usage_session_source_state SET {broken} WHERE source_path LIKE '%a.jsonl'"
        ));
        assert_eq!(fixture.index(), ArchiveIndex::TimeUnknown, "{broken}");
    }
    // 只有会话、没有来源记录；更早的归档连来源表都没有。
    for sql in [
        "DELETE FROM usage_session_source_state",
        "DROP TABLE usage_session_source_state",
    ] {
        fixture.sql(sql);
        assert_eq!(fixture.index(), ArchiveIndex::TimeUnknown, "{sql}");
    }
    fixture.sql("DELETE FROM usage_session_archive");
    assert_eq!(fixture.index(), ArchiveIndex::Unindexed);
}

#[test]
fn indexing_a_legacy_archive_only_adds_the_missing_structure() {
    let fixture = Fixture::new();
    fixture.legacy();
    let (tables, before) = (schema(&fixture.db()), rows(&fixture.db()));
    for _ in 0..2 {
        let report = fixture.scan();
        assert_eq!((report.total.upserted, report.total.unchanged), (0, 2));
        assert_eq!(
            fixture.index(),
            ArchiveIndex::CompletedAt(report.completed_at.unwrap())
        );
        // 旧行、旧表和旧索引原样保留；只多出一张表，重复执行也不再增加。
        assert_eq!(rows(&fixture.db()), before);
        let (added, kept): (Vec<_>, Vec<_>) = schema(&fixture.db())
            .into_iter()
            .partition(|table| !tables.contains(table));
        assert_eq!(kept, tables);
        assert_eq!(added.len(), 1, "{added:?}");
    }
}

#[test]
fn the_first_index_fixes_the_legacy_time_before_later_partial_failures() {
    let fixture = Fixture::new();
    fixture.legacy();
    let bad = fixture.write("bad.jsonl", "{broken");
    for name in ["c.jsonl", "d.jsonl"] {
        // 新来源这次成功了，但索引不完整：各来源时间的最大值不能再推进结论。
        fixture.session(name);
        let report = fixture.scan();
        assert_eq!((report.total.errors, report.total.upserted), (1, 1));
        assert_eq!(
            fixture.index(),
            ArchiveIndex::CompletedAt(time("2026-03-04T20:30:00Z")),
            "{name}"
        );
    }
    fs::remove_file(bad).unwrap();
    let complete = fixture.scan().completed_at.unwrap();
    assert_eq!(fixture.index(), ArchiveIndex::CompletedAt(complete));

    // 首次索引前无法确认，同样固定为未知；之后失败记录消失也不会变成完整归档。
    let fixture = Fixture::new();
    fixture.legacy();
    fixture.sql("UPDATE usage_session_source_state SET last_error_code = 'provider_parse_failed'");
    fixture.write("bad.jsonl", "{broken");
    assert!(fixture.scan().total.errors > 0);
    fixture.sql(
        "UPDATE usage_session_source_state
         SET last_error_code = NULL, last_success_at = '2026-05-01T00:00:00+00:00'",
    );
    assert_eq!(fixture.index(), ArchiveIndex::TimeUnknown);
}

#[test]
fn a_private_snapshot_scan_never_records_a_local_completion_time() {
    let fixture = Fixture::new();
    drop(pool(fixture.root.path()));
    fixture.session("one.jsonl");
    let report = refresh::refresh_in_scope(
        &fixture.open(),
        &fixture.registry,
        Some(refresh::SnapshotScope {
            root: fixture.root.path(),
            namespace: "synthetic".into(),
        }),
    )
    .unwrap();
    assert_eq!((report.total.errors, report.completed_at), (0, None));
    assert!(
        schema(&fixture.db())
            .iter()
            .all(|table| !table.starts_with("usage_session_index_state"))
    );
}

#[test]
fn coverage_compares_report_dates_with_both_ends_of_the_range() {
    let date = |day| NaiveDate::from_ymd_opt(2026, 11, day).unwrap();
    let clock = ReportClock::fixed_utc(time("2026-11-06T09:30:00Z"));
    let coverage = |index: ArchiveIndex| index.coverage(clock, date(3), date(6));
    assert_eq!(
        coverage(ArchiveIndex::Unindexed),
        ArchiveCoverage::Unindexed
    );
    assert_eq!(
        coverage(ArchiveIndex::TimeUnknown),
        ArchiveCoverage::Stale(None)
    );
    for (at, expected) in [
        (
            "2026-11-02T23:59:59Z",
            ArchiveCoverage::Stale(Some(date(2))),
        ),
        ("2026-11-03T00:00:00Z", ArchiveCoverage::Through(date(3))),
        ("2026-11-05T23:59:59Z", ArchiveCoverage::Through(date(5))),
        // 带偏移的时间先换算到报告时区：+08:00 的 11-06 07:00 仍是 11-05。
        (
            "2026-11-06T07:00:00+08:00",
            ArchiveCoverage::Through(date(5)),
        ),
        ("2026-11-06T00:00:00Z", ArchiveCoverage::Full),
        ("2026-11-07T00:00:00Z", ArchiveCoverage::Full),
    ] {
        assert_eq!(
            coverage(ArchiveIndex::CompletedAt(time(at))),
            expected,
            "{at}"
        );
    }
}
