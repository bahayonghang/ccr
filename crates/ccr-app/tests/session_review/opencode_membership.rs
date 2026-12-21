use super::*;
use ccr_app::sessions::refresh::RefreshReport;
use ccr_db::database::repositories::usage_repo::AgentSessionArchiveRow;

fn member_b(pool: &DbPool) -> AgentSessionArchiveRow {
    let rows = list_sessions(pool, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 2);
    rows.into_iter().find(|row| row.session_id == "b").unwrap()
}

fn assert_one_cached(report: RefreshReport) {
    let c = report.total;
    assert_eq!((c.discovered, c.unchanged, c.errors), (1, 1, 0));
    assert_eq!((c.fingerprinted, c.parsed, c.upserted), (0, 0, 0));
    assert_eq!((report.titles_updated, report.missing), (0, 0));
}

#[test]
fn removed_member_stays_missing_without_reopening_until_original_database_returns() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let path = tmp.path().join(".local/share/opencode/opencode.db");
    let original = tmp.path().join("original.db");
    let db = opencode_db(tmp.path());
    db.execute_batch(
        r#"PRAGMA journal_mode=DELETE;
           INSERT INTO session VALUES('b','second','',1,2);
           INSERT INTO message VALUES('m','b','{"role":"user"}',1000);
           INSERT INTO part VALUES('p','b','m','{"text":"restored"}',1);"#,
    )
    .unwrap();
    drop(db);
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000))
        .unwrap();
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    let source = registry
        .discover(AgentSessionAgentId::OpenCode)
        .unwrap()
        .into_iter()
        .find(|source| source.member_id.as_deref() == Some("b"))
        .unwrap();
    let original_fingerprint = registry.quick_fingerprint(&source).unwrap();
    let member = || member_b(&pool);
    let observer = pool.get().unwrap();
    let version = || {
        observer
            .query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    assert_eq!(scan().total.upserted, 2);
    let id = member().archive_id;
    let initial = version();
    fs::rename(&path, &original).unwrap();
    fs::copy(&original, &path).unwrap();
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch("DELETE FROM session WHERE id='b'")
        .unwrap();
    drop(db);
    let removed = scan();
    assert_eq!(removed.missing, 1);
    assert_eq!((removed.total.discovered, removed.total.errors), (1, 0));
    assert_eq!(member().source_state.as_str(), "missing");
    let committed = version();
    assert_ne!(committed, initial);
    let steady = scan();
    // 回滚日志模式下独占锁会阻止成员列表查询，但不阻止文件属性检查。
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let locked = scan();
    db.execute_batch("ROLLBACK").unwrap();
    drop(db);
    assert_one_cached(steady);
    assert_one_cached(locked);
    assert_eq!(version(), committed);
    assert_eq!(member().source_state.as_str(), "missing");

    fs::remove_file(&path).unwrap();
    fs::rename(&original, &path).unwrap();
    assert_eq!(
        registry.quick_fingerprint(&source).unwrap(),
        original_fingerprint
    );
    let restored = scan().total;
    assert_eq!((restored.discovered, restored.errors), (2, 0));
    assert_eq!((restored.parsed, restored.upserted), (2, 2));
    assert_eq!(member().source_state.as_str(), "live");
    assert_eq!(member().archive_id, id);
    let detail = get_detail_with_registry(&pool, &registry, &id, None, None).unwrap();
    assert!(detail.page.messages[0].content == "restored");
    assert_eq!(scan().total.fingerprinted, 0);

    // 整库消失不是已枚举的空库，原样放回后两个成员都必须重新核实。
    fs::rename(&path, &original).unwrap();
    assert_eq!(scan().missing, 2);
    fs::rename(original, &path).unwrap();
    let returned = scan().total;
    assert_eq!(
        (returned.discovered, returned.parsed, returned.upserted),
        (2, 2, 2)
    );
    assert_eq!(member().archive_id, id);
}

#[test]
fn wal_restore_retries_invalid_ownership_and_reprojects_only_stale_live_summaries() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let db = opencode_db(tmp.path());
    let path = tmp.path().join(".local/share/opencode/opencode.db");
    db.execute_batch("INSERT INTO session VALUES('b','second','',1,2)")
        .unwrap();
    let main = fs::read(&path).unwrap();
    let member = || member_b(&pool);
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(scan().total.upserted, 2);
    let id = member().archive_id;
    db.execute_batch("DELETE FROM session WHERE id='b'")
        .unwrap();
    assert_eq!(scan().missing, 1);
    assert_one_cached(scan());

    let archive = pool.get().unwrap();
    for invalidation in [
        "UPDATE usage_session_source_state SET last_error_code='failed'",
        "UPDATE usage_session_source_state SET last_success_at=NULL",
    ] {
        archive.execute_batch(invalidation).unwrap();
        let retry = scan().total;
        assert_eq!((retry.fingerprinted, retry.parsed, retry.errors), (1, 0, 0));
        assert_one_cached(scan());
    }
    archive
        .execute_batch(
            "UPDATE usage_session_archive SET source_stat_hash=file_hash WHERE session_id='s'",
        )
        .unwrap();
    let upgrade = scan().total;
    assert_eq!(
        (upgrade.discovered, upgrade.parsed, upgrade.upserted),
        (1, 1, 1)
    );
    assert_one_cached(scan());
    db.execute_batch(
        r#"INSERT INTO session VALUES('b','second','',1,2);
           INSERT INTO message VALUES('m','b','{"role":"user"}',1000);
           INSERT INTO part VALUES('p','b','m','{"id":"other","text":"rejected"}',1);"#,
    )
    .unwrap();
    for _ in 0..2 {
        let failed = scan();
        assert_eq!(
            (failed.total.discovered, failed.total.errors, failed.missing),
            (2, 1, 0)
        );
        assert_eq!(member().source_state.as_str(), "missing");
    }
    db.execute_batch(r#"UPDATE part SET data='{"id":"p","text":"accepted"}'"#)
        .unwrap();
    let repaired = scan().total;
    assert_eq!((repaired.errors, repaired.upserted), (0, 2));
    assert_eq!(member().archive_id, id);
    let detail = get_detail_with_registry(&pool, &registry, &id, None, None).unwrap();
    assert!(detail.page.messages[0].content == "accepted");
    assert_eq!(scan().total.fingerprinted, 0);
    assert!(fs::read(path).unwrap() == main);
}

#[test]
fn a_matching_container_cannot_certify_an_unconfirmed_removal() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let db = opencode_db(tmp.path());
    db.execute_batch("INSERT INTO session VALUES('b','second','',1,2)")
        .unwrap();
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(scan().total.upserted, 2);
    let archive = pool.get().unwrap();
    // 旧版仅存主库和 WAL 的指纹。全员现存时仍应快跳。
    let container = registry
        .shared_sqlite_containers(AgentSessionAgentId::OpenCode)
        .remove(0);
    let raw = registry.container_fingerprint(&container).unwrap();
    archive
        .execute(
            "UPDATE usage_session_source_state SET source_stat_hash=?1",
            [raw],
        )
        .unwrap();
    assert_eq!(scan().total.fingerprinted, 0);
    // 第一次用旧指纹，第二次用上次成功枚举的双成员指纹。两者都不能证明 b 已经消失。
    for state in ["missing", "deleted_by_user"] {
        assert_eq!(
            archive
                .execute(
                    "UPDATE usage_session_archive SET source_state=?1 WHERE session_id='b'",
                    [state]
                )
                .unwrap(),
            1
        );
        let restored = scan().total;
        assert_eq!((restored.discovered, restored.unchanged), (2, 1));
        assert_eq!((restored.parsed, restored.upserted), (1, 1));
        assert!(
            list_sessions(&pool, Default::default())
                .unwrap()
                .items
                .iter()
                .all(|row| row.source_state.as_str() == "live")
        );
        assert_eq!(scan().total.fingerprinted, 0);
    }
}
