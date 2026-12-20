use super::*;

#[cfg(any(unix, windows))]
#[test]
fn redirected_codex_root_cannot_exclude_or_impersonate_archived_sibling() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let home = tmp.path().join(".codex");
    write(
        &home,
        "archived_sessions/a.jsonl",
        r#"{"type":"session_meta","payload":{"id":"a"}}"#,
    );
    write(
        &home,
        "session_index.jsonl",
        r#"{"id":"a","thread_name":"named"}"#,
    );
    write(
        tmp.path(),
        "outside/b.jsonl",
        r#"{"role":"user","content":"foreign"}"#,
    );
    #[cfg(unix)]
    use std::os::unix::fs::symlink as link;
    #[cfg(windows)]
    use std::os::windows::fs::symlink_dir as link;
    link(tmp.path().join("outside"), home.join("sessions")).unwrap();
    let report = refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(
        (
            report.total.errors,
            report.total.upserted,
            report.total.discovered
        ),
        (1, 1, 1)
    );
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].title.as_deref(), Some("named"));
}

#[test]
fn empty_database_skips_locked_listing_until_members_change() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let db = opencode_db(tmp.path());
    db.execute_batch("PRAGMA journal_mode=DELETE; DELETE FROM session;")
        .unwrap();
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    for removed in [0, 1] {
        let empty = scan();
        assert_eq!((empty.total.errors, empty.missing), (0, removed));
        db.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let skipped = scan();
        assert_eq!((skipped.total.discovered, skipped.total.errors), (0, 0));
        db.execute_batch("ROLLBACK; INSERT INTO session VALUES('s','fixture','',1,2);")
            .unwrap();
        assert_eq!(scan().total.upserted, 1);
        assert_eq!(scan().total.unchanged, 1);
        db.execute_batch("DELETE FROM session;").unwrap();
    }
    db.execute_batch("DROP TABLE session;").unwrap();
    for _ in 0..2 {
        assert_eq!(scan().total.errors, 1);
    }
}
