use super::*;

#[test]
fn stable_sqlite_fast_path_counts_only_valid_discovered_members() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let db = opencode_db(tmp.path());
    db.execute_batch("INSERT INTO session VALUES('t','second','',1,2),('real','real','',1,2)")
        .unwrap();
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(scan().total.upserted, 3);
    pool.get().unwrap().execute_batch("UPDATE usage_session_archive SET source_member_id=CASE source_member_id WHEN 's' THEN '' ELSE 'invalid/id' END WHERE source_member_id!='real'").unwrap();
    db.execute_batch("DELETE FROM session WHERE id!='real'")
        .unwrap();
    let changed = scan();
    assert_eq!((changed.total.discovered, changed.missing), (1, 0));
    let stable = scan();
    assert_eq!(
        (
            stable.total.discovered,
            stable.total.unchanged,
            stable.total.fingerprinted,
            stable.missing
        ),
        (1, 1, 0, 0)
    );
}

#[cfg(any(unix, windows))]
#[test]
fn dangling_provider_root_is_not_a_successful_empty_scan() {
    #[cfg(unix)]
    use std::os::unix::fs::symlink as link;
    #[cfg(windows)]
    use std::os::windows::fs::symlink_dir as link;
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let root = tmp.path().join(".pi/agent/sessions");
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    write(&root, "p/a.jsonl", r#"{"role":"user","content":"task"}"#);
    assert_eq!(scan().total.upserted, 1);
    fs::rename(&root, tmp.path().join("saved")).unwrap();
    link(tmp.path().join("absent"), &root).unwrap();
    let failed = scan();
    assert_eq!(
        (failed.total.errors, failed.total.discovered, failed.missing),
        (1, 0, 0)
    );
    assert_eq!(
        list_sessions(&pool, Default::default()).unwrap().items[0]
            .source_state
            .as_str(),
        "live"
    );
    #[cfg(unix)]
    fs::remove_file(&root).unwrap();
    #[cfg(windows)]
    fs::remove_dir(&root).unwrap();
    assert_eq!(scan().missing, 1);
}

#[test]
fn unchanged_v5_projection_repairs_only_stale_rows_once() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    for file in ["old", "current"] {
        write(
            tmp.path(),
            &format!(".pi/agent/sessions/p/{file}.jsonl"),
            r#"{"role":"user","content":[{"type":"tool_result"}]}"#,
        );
    }
    let scan = || {
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
    };
    assert_eq!(scan().upserted, 2);
    pool.get().unwrap().execute_batch("UPDATE usage_session_archive SET source_stat_hash=file_hash || ':activity-v2:tool-results-v1:transcript-v4:transcript-v5:display-v1',message_count=0,tool_use_count=0 WHERE archive_id=(SELECT MIN(archive_id) FROM usage_session_archive)").unwrap();
    let upgrade = scan();
    assert_eq!((upgrade.parsed, upgrade.unchanged), (1, 1));
    for row in list_sessions(&pool, Default::default()).unwrap().items {
        assert_eq!(row.indexed_counts(), Some((1, 1)));
    }
    assert_eq!(scan().fingerprinted, 0);
}

#[test]
fn notes_do_not_replace_activity_when_history_becomes_undecodable() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let root = tmp.path().join(".gemini/antigravity");
    write(&root, "conversations/a.pb", "fixture");
    write(&root, "brain/a/note.md", "note");
    let history = r#"{"conversationId":"a","role":"user","content":"task","timestamp":1735689600}"#;
    write(&root, "history.jsonl", history);
    let scan = || {
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
    };
    assert_eq!(scan().upserted, 1);
    write(&root, "history.jsonl", "{\n{");
    for _ in 0..2 {
        let report = scan();
        assert_eq!((report.errors, report.upserted), (1, 0));
        let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
        assert_eq!(
            (row.message_count, row.updated_at.timestamp()),
            (2, 1735689600)
        );
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert_eq!(detail.page.messages[0].content, "note");
        assert_eq!(detail.total_messages, None);
    }
    write(&root, "history.jsonl", &format!("{{\n{history}\n{history}"));
    assert_eq!(scan().upserted, 1);
    assert_eq!(
        list_sessions(&pool, Default::default()).unwrap().items[0].message_count,
        3
    );
}

#[test]
fn antigravity_counts_visible_roles_and_named_tools_after_body_budget() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let dir = tmp.path().join(".gemini/antigravity/conversations");
    fs::create_dir_all(&dir).unwrap();
    let db = rusqlite::Connection::open(dir.join("a.db")).unwrap();
    db.execute_batch("CREATE TABLE messages(role,content,tool_name);
        WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i < 10000)
        INSERT INTO messages SELECT 'reasoning','hidden',NULL FROM seq;
        INSERT INTO messages VALUES('user','ask',''),('assistant','reply','  '),('assistant','run','read');").unwrap();
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert_eq!(detail.total_messages, Some(3));
    assert_eq!(row.indexed_counts(), Some((3, 1)));
    assert_eq!(
        detail
            .page
            .messages
            .iter()
            .filter(|msg| msg.is_tool_related())
            .count(),
        1
    );
}

#[test]
fn standalone_embedded_result_has_one_identity_without_invented_text() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let _db = round_three::both_opencode(tmp.path(), "assistant", r#"{"type":"tool_result"}"#);
    write(
        tmp.path(),
        ".claude/projects/p/events.jsonl",
        r#"{"role":"user","content":[{"type":"tool_result","content":""}]}"#,
    );
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .upserted,
        3
    );
    for row in list_sessions(&pool, Default::default()).unwrap().items {
        assert_eq!(row.indexed_counts(), Some((1, 1)));
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert_eq!(detail.total_messages, Some(1));
        let result = &detail.page.messages[0];
        assert_eq!(result.role, "tool");
        assert!(
            result.content.is_empty() && result.tool_name.is_none() && result.tool_error.is_none()
        );
    }
}

#[test]
fn kimi_calls_never_supply_output_size_or_result_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".kimi/sessions/p/wire.jsonl",
        r#"{"message":{"type":"ToolCall","payload":{"function":{"name":"run"}}}}
{"type":"context.append_loop_event","event":{"type":"tool.call","name":"read_file"}}
{"message":{"type":"ToolResult","payload":{"type":"tool_call","output":"hidden","is_error":true}}}
{"type":"context.append_loop_event","event":{"type":"tool.result","result":{"return_value":{"type":"tool.call","output":"hidden","is_error":true}}}}
{"message":{"type":"ToolResult","payload":{"result":{"type":"ToolCall","output":"hidden","is_error":true},"output":"shown"}}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    let messages = &detail.page.messages;
    assert_eq!(messages[0].tool_name.as_deref(), Some("run"));
    assert_eq!(messages[1].tool_name.as_deref(), Some("read_file"));
    assert!(
        messages[..2]
            .iter()
            .all(|m| m.role == "tool" && m.content.is_empty())
    );
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[2].content, "shown");
    assert!(messages.iter().all(|m| m.tool_error.is_none()));
    assert_eq!(row.indexed_counts(), Some((3, 3)));
}

#[test]
fn opencode_damaged_authorship_keeps_only_owned_parts_as_unknown() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let db = round_three::both_opencode(tmp.path(), "  ", r#"{"text":"owned"}"#);
    db.execute_batch(
        "UPDATE message SET data=x'ff';
        INSERT INTO message VALUES('n','s',CAST(x'ff' AS TEXT),2);
        INSERT INTO part VALUES('q','s','n','{\"text\":\"owned\"}',2);
        INSERT INTO message VALUES('h','s',CAST('{\"type\":\"reasoning\"}' AS BLOB),3);
        INSERT INTO part VALUES('r','s','h','{\"text\":\"hidden\"}',3);",
    )
    .unwrap();
    let report = refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(report.total.upserted, 2);
    for row in list_sessions(&pool, Default::default()).unwrap().items {
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        let expected = if row.source_variant == "opencode-sqlite" {
            2
        } else {
            1
        };
        assert_eq!(detail.page.messages.len(), expected);
        assert_eq!(row.source_fidelity, "partial");
        assert_eq!(detail.total_messages, None);
        assert!(
            detail
                .page
                .messages
                .iter()
                .all(|m| m.role == "unknown" && m.content == "owned")
        );
    }
}

#[test]
fn opencode_private_headers_exclude_otherwise_visible_parts() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let db = round_three::both_opencode(tmp.path(), "assistant", r#"{"text":"shown"}"#);
    let storage = tmp.path().join(".local/share/opencode/storage");
    let header = r#"{"type":"reasoning","role":"assistant"}"#;
    let part = r#"{"type":"text","text":"hidden"}"#;
    write(&storage, "message/s/n.json", header);
    write(&storage, "part/n/q.json", part);
    db.execute("INSERT INTO message VALUES('n','s',?1,2)", [header])
        .unwrap();
    db.execute("INSERT INTO part VALUES('q','s','n',?1,2)", [part])
        .unwrap();
    let report = refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(report.total.upserted, 2);
    for row in list_sessions(&pool, Default::default()).unwrap().items {
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert_eq!(detail.page.messages.len(), 1);
        assert_eq!(detail.page.messages[0].content, "shown");
        assert_eq!(row.indexed_counts(), Some((1, 0)));
    }
}
