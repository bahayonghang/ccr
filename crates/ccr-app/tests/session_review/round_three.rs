use super::*;

#[test]
fn stale_v3_messages_are_reprojected_once_without_rewriting_current_siblings() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".pi/agent/sessions/project/one.jsonl",
        r#"{"role":"user","content":"task","name":"user"}"#,
    );
    write(
        tmp.path(),
        ".codex/sessions/one.jsonl",
        r#"{"role":"user","content":"other"}"#,
    );
    let _db = both_opencode(
        tmp.path(),
        "tool",
        r#"{"type":"tool_result","is_error":true}"#,
    );
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(scan().total.upserted, 4);
    pool.get().unwrap().execute_batch("UPDATE usage_session_archive SET source_stat_hash=file_hash || ':activity-v2:transcript-v3:tool-results-v1:display-v1',message_count=99 WHERE platform!='codex'").unwrap();
    let upgrade = scan();
    assert_eq!((upgrade.total.parsed, upgrade.total.unchanged), (3, 1));
    for row in list_sessions(&pool, Default::default()).unwrap().items {
        assert_eq!(row.message_count, 1);
    }
    assert_eq!(scan().total.fingerprinted, 0);
}

#[test]
fn mixed_claude_request_and_results_share_one_identity_and_title_only_from_prose() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".claude/projects/project/one.jsonl",
        r#"{"type":"user","message":{"role":"user","is_error":false,"content":[{"type":"tool_result","content":"  output","is_error":true},{"type":"thinking","text":"hidden"},{"type":"text","text":"actual task"},{"type":"tool_result","content":[{"type":"text","text":"next"},{"type":"tool_use","text":"hidden"}]}]}}
{"type":"user","message":{"role":"user","is_error":true,"content":[{"type":"tool_result","content":"done"}]}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    assert_eq!(row.title.as_deref(), Some("actual task"));
    assert_eq!(row.indexed_counts(), Some((2, 2)));
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert_eq!(detail.page.messages.len(), 2);
    let m = &detail.page.messages[0];
    assert_eq!(
        (m.role.as_str(), m.content.as_str(), m.tool_error),
        ("user", "  output\nactual task\nnext", Some(true))
    );
    assert_eq!(m.ordinal, 0);
    assert_eq!(detail.page.messages[1].ordinal, 1);
    assert_eq!(detail.page.messages[1].tool_error, None);
}

#[test]
fn kimi_wire_envelope_cannot_override_or_invent_result_error() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".kimi/sessions/p/wire.jsonl",
        r#"{"is_error":true,"message":{"type":"ToolResult","payload":{"result":{"is_error":false,"output":"done"}}}}
{"type":"context.append_loop_event","is_error":true,"event":{"type":"tool.result","result":{"output":"done"}}}
{"is_error":true,"message":{"type":"ToolResult","payload":{}}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert_eq!(
        detail
            .page
            .messages
            .iter()
            .map(|m| m.tool_error)
            .collect::<Vec<_>>(),
        [Some(false), None]
    );
}

#[test]
fn nested_private_events_and_speaker_names_are_not_messages_or_tools() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".pi/agent/sessions/project/one.jsonl",
        r#"{"type":"message","message":{"role":"observer","type":"reasoning","text":"hidden"}}
{"type":"message","message":{"role":"observer","type":"credentials","text":"hidden"}}
{"type":"message","payload":{"type":"metadata","role":"user","content":"hidden"}}
{"type":"message","message":{"role":"user","name":"speaker"}}
{"type":"message","message":{"role":"user","name":"speaker","content":"task"}}
{"type":"message","message":{"role":"assistant","name":"speaker","content":"answer"}}
{"type":"message","message":{"role":"tool","name":"read","content":"output"}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    assert_eq!(row.indexed_counts(), Some((3, 1)));
    assert_eq!(row.title.as_deref(), Some("task"));
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert_eq!(
        detail
            .page
            .messages
            .iter()
            .map(|m| (m.content.as_str(), m.tool_name.as_deref()))
            .collect::<Vec<_>>(),
        vec![("task", None), ("answer", None), ("output", Some("read"))]
    );
}

#[test]
fn broken_only_plaintext_history_does_not_erase_activity() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let home = tmp.path().join(".gemini/antigravity");
    write(&home, "conversations/one.pb", "fixture");
    let line = r#"{"conversationId":"one","role":"user","content":"first","timestamp":1735689600}"#;
    write(&home, "history.jsonl", line);
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(scan().total.upserted, 1);
    write(&home, "history.jsonl", "{\n{");
    for _ in 0..2 {
        let report = scan();
        assert_eq!((report.total.errors, report.total.upserted), (1, 0));
        let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
        assert_eq!(
            (row.message_count, row.updated_at.timestamp()),
            (1, 1735689600)
        );
    }
    write(&home, "history.jsonl", &format!("{{\n{line}\n{line}"));
    assert_eq!(scan().total.upserted, 1);
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    assert_eq!(
        (row.message_count, row.source_fidelity.as_str()),
        (2, "partial")
    );
}

#[test]
fn sqlite_without_trustworthy_roles_preserves_text_not_authorship() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let db = both_opencode(tmp.path(), "user", r#"{"text":"legacy"}"#);
    db.execute_batch("UPDATE message SET data='{';").unwrap();
    let dir = tmp.path().join(".gemini/antigravity/conversations");
    fs::create_dir_all(&dir).unwrap();
    rusqlite::Connection::open(dir.join("old.db"))
        .unwrap()
        .execute_batch("CREATE TABLE steps(text); INSERT INTO steps VALUES('legacy');")
        .unwrap();
    let report = refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(report.total.upserted, 3);
    let mut count = 0;
    for row in list_sessions(&pool, Default::default()).unwrap().items {
        if row.source_variant == "opencode-storage" {
            continue;
        }
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        let m = &detail.page.messages[0];
        assert_eq!((m.role.as_str(), m.content.as_str()), ("unknown", "legacy"));
        if row.platform == "opencode" {
            assert_eq!(row.indexed_counts(), None);
        }
        count += 1;
    }
    assert_eq!(count, 2);
}

#[test]
fn opencode_result_projection_matches_in_both_storages() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let db = both_opencode(
        tmp.path(),
        "tool",
        r#"{"type":"tool_result","is_error":true}"#,
    );
    let root = tmp.path().join(".local/share/opencode/storage");
    for (id, part) in [
        (
            "q",
            json!({"type":"tool_result","is_error":false,"text":"  reply"}),
        ),
        (
            "r",
            json!({"type":"tool","tool":"read","state":{"input":"hidden","output":"out","isError":true}}),
        ),
        (
            "s",
            json!({"type":"tool","tool":"read","state":{"status":"error","output":"status"}}),
        ),
        (
            "t",
            json!({"type":"tool","state":{"output":[{"type":"tool_result","is_error":true}]}}),
        ),
    ] {
        write(
            &root,
            &format!("message/s/{id}.json"),
            r#"{"role":"assistant"}"#,
        );
        write(&root, &format!("part/{id}/{id}.json"), &part.to_string());
        db.execute(
            r#"INSERT INTO message VALUES(?1,'s','{"role":"assistant"}',1)"#,
            [id],
        )
        .unwrap();
        db.execute(
            "INSERT INTO part VALUES(?1,'s',?1,?2,1)",
            [id, &part.to_string()],
        )
        .unwrap();
    }
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(scan().total.upserted, 2);
    for row in list_sessions(&pool, Default::default()).unwrap().items {
        assert_eq!(row.indexed_counts(), Some((5, 5)));
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert_eq!(
            detail
                .page
                .messages
                .iter()
                .map(|m| (m.role.as_str(), m.content.as_str(), m.tool_error))
                .collect::<Vec<_>>(),
            vec![
                ("tool", "", Some(true)),
                ("tool", "  reply", Some(false)),
                ("tool", "out", Some(true)),
                ("tool", "status", None),
                ("tool", "", Some(true))
            ]
        );
    }
}

pub(super) fn both_opencode(root: &Path, role: &str, part: &str) -> rusqlite::Connection {
    let db = opencode_db(root);
    db.execute_batch("UPDATE session SET title=NULL;").unwrap();
    let storage = root.join(".local/share/opencode/storage");
    let header = json!({"role":role}).to_string();
    write(&storage, "session/project/s.json", r#"{"id":"s"}"#);
    write(&storage, "message/s/m.json", &header);
    write(&storage, "part/m/p.json", part);
    db.execute("INSERT INTO message VALUES('m','s',?1,1)", [&header])
        .unwrap();
    db.execute("INSERT INTO part VALUES('p','s','m',?1,1)", [part])
        .unwrap();
    db
}

#[test]
fn conflicting_part_identity_is_not_accepted_by_either_reader() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let db = both_opencode(tmp.path(), "user", r#"{"id":"p","text":"owned"}"#);
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(scan().total.upserted, 2);
    let conflicting = r#"{"id":"other","text":"replaced"}"#;
    db.execute("UPDATE part SET data=?1", [conflicting])
        .unwrap();
    write(
        tmp.path(),
        ".local/share/opencode/storage/part/m/p.json",
        conflicting,
    );
    let report = scan();
    assert_eq!((report.total.errors, report.total.upserted), (2, 0));
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert_eq!(row.title.as_deref(), Some("owned"));
        assert!(get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).is_err());
    }
}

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
