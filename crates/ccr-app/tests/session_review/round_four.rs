use super::*;

#[cfg(any(unix, windows))]
#[test]
fn failed_project_is_protected_while_siblings_update_and_reconcile() {
    #[cfg(unix)]
    use std::os::unix::fs::symlink as link;
    #[cfg(windows)]
    use std::os::windows::fs::symlink_dir as link;
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let root = tmp.path().join(".codex/sessions");
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    for file in ["bad/old.jsonl", "good/peer.jsonl", "good/gone.jsonl"] {
        write(&root, file, r#"{"role":"user","content":"old"}"#);
    }
    assert_eq!(scan().total.upserted, 3);
    let saved = tmp.path().join("saved");
    fs::rename(root.join("bad"), &saved).unwrap();
    link(&saved, root.join("bad")).unwrap();
    fs::remove_file(root.join("good/gone.jsonl")).unwrap();
    write(
        &root,
        "good/peer.jsonl",
        r#"{"role":"user","content":"healthy"}"#,
    );
    let report = scan();
    assert_eq!(
        (
            report.total.errors,
            report.total.discovered,
            report.total.upserted,
            report.missing
        ),
        (1, 1, 1, 1)
    );
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    let old = rows.iter().find(|row| row.session_id == "old").unwrap();
    assert_eq!(old.source_state.as_str(), "live");
    assert!(!report.codex_verified(&old.archive_id));
    let peer = rows.iter().find(|row| row.session_id == "peer").unwrap();
    assert_eq!(peer.title.as_deref(), Some("healthy"));
    assert!(report.codex_verified(&peer.archive_id));
    #[cfg(unix)]
    fs::remove_file(root.join("bad")).unwrap();
    #[cfg(windows)]
    fs::remove_dir(root.join("bad")).unwrap();
    fs::rename(saved, root.join("bad")).unwrap();
    let retry = scan();
    assert_eq!((retry.total.errors, retry.total.unchanged), (0, 2));
}

#[test]
fn invalid_legacy_sqlite_members_are_not_discovered_or_reconciled() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let db = opencode_db(tmp.path());
    db.execute_batch("INSERT INTO session VALUES('t','second','',1,2),('real','real','',1,2)")
        .unwrap();
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(scan().total.upserted, 3);
    pool.get().unwrap().execute_batch("UPDATE usage_session_archive SET source_member_id=CASE source_member_id WHEN 's' THEN '' ELSE 'invalid/id' END WHERE source_member_id!='real'").unwrap();
    db.execute_batch("DELETE FROM session").unwrap();
    let removed = scan();
    assert_eq!(removed.missing, 1);
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(
        rows.iter()
            .filter(|row| row.source_state
                == ccr_db::database::repositories::usage_repo::UsageSourceState::Live)
            .count(),
        2
    );
    assert_eq!(scan().total.discovered, 0);
}

#[test]
fn only_legacy_v4_summaries_reparse_once_for_corrected_visibility() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    for id in ["a", "b"] {
        write(
            tmp.path(),
            &format!(".kimi/sessions/{id}/wire.jsonl"),
            r#"{"message":{"type":"ToolResult","payload":{"type":"credentials","content":"hidden"}}}
{"message":{"type":"ToolResult","payload":{"output":"visible"}}}"#,
        );
    }
    let scan = || {
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
    };
    assert_eq!(scan().upserted, 2);
    pool.get().unwrap().execute_batch("UPDATE usage_session_archive SET source_stat_hash=file_hash || ':activity-v2:transcript-v4:tool-results-v1:display-v1', message_count=2 WHERE archive_id=(SELECT MIN(archive_id) FROM usage_session_archive)").unwrap();
    let upgrade = scan();
    assert_eq!((upgrade.parsed, upgrade.unchanged), (1, 1));
    for row in list_sessions(&pool, Default::default()).unwrap().items {
        assert_eq!(row.indexed_counts(), Some((1, 1)));
    }
    assert_eq!(scan().fingerprinted, 0);
}

#[test]
fn first_genuine_request_after_antigravity_retention_is_searchable() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let dir = tmp.path().join(".gemini/antigravity/conversations");
    fs::create_dir_all(&dir).unwrap();
    rusqlite::Connection::open(dir.join("long.db"))
        .unwrap()
        .execute_batch(
            "CREATE TABLE messages(role TEXT, content TEXT);
        WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i<10001)
        INSERT INTO messages SELECT 'user','# AGENTS.md instructions' FROM seq;
        INSERT INTO messages VALUES ('user','late question'),('user','last');",
        )
        .unwrap();
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let rows = list_sessions(
        &pool,
        SessionListRequest {
            query: Some("late question".into()),
            ..Default::default()
        },
    )
    .unwrap()
    .items;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].title.as_deref(), Some("late question"));
    assert_eq!(rows[0].indexed_counts(), Some((10003, 0)));
}

#[test]
fn damaged_headers_retain_owned_opencode_parts_without_claiming_authorship() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let db = round_three::both_opencode(tmp.path(), "user", r#"{"text":"owned"}"#);
    let storage = tmp.path().join(".local/share/opencode/storage");
    db.execute_batch("UPDATE message SET data=NULL;").unwrap();
    write(&storage, "message/s/m.json", "{");
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(scan().total.upserted, 2);
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    for row in &rows {
        assert_eq!(row.source_fidelity, "partial");
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert_eq!(detail.page.messages.len(), 1);
        assert_eq!(detail.page.messages[0].content, "owned");
        assert_eq!(detail.page.messages[0].role, "unknown");
        assert_eq!(detail.total_messages, None);
    }
    let foreign = r#"{"messageID":"other","text":"unowned"}"#;
    db.execute("UPDATE part SET data=?1", [foreign]).unwrap();
    write(&storage, "part/m/p.json", foreign);
    assert_eq!(scan().total.errors, 2);
    for row in rows {
        assert!(get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).is_err());
    }
}

#[test]
fn mixed_results_count_once_even_without_a_name_or_output() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".claude/projects/p/events.jsonl",
        r#"{"type":"message","role":"observer","content":[{"type":"text","text":"note"},{"type":"tool_result","content":"result","is_error":true}]}
{"type":"system","content":[{"type":"text","text":"status"},{"type":"tool_result","content":"out"}]}
{"type":"user","content":[{"type":"text","text":"task"},{"type":"tool_result","content":""}]}
{"type":"context","role":"observer","content":[{"type":"tool_result","content":"hidden"}]}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    assert_eq!(row.indexed_counts(), Some((3, 3)));
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert_eq!(detail.page.messages.len(), 3);
    assert_eq!(detail.page.messages[0].role, "observer");
    assert_eq!(detail.page.messages[0].content, "note\nresult");
    assert_eq!(detail.page.messages[0].tool_error, Some(true));
    assert_eq!(detail.page.messages[1].role, "system");
    assert_eq!(detail.page.messages[1].content, "status\nout");
    assert_eq!(detail.page.messages[2].content, "task");
    assert!(detail.page.messages.iter().all(|m| m.is_tool_related()));
}

#[test]
fn only_results_can_report_tool_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".pi/agent/sessions/p/events.jsonl",
        r#"{"type":"tool_call","name":"read","is_error":true,"text":"hidden"}
{"type":"tool_use","name":"write","is_error":true,"content":"hidden"}
{"type":"message","message":{"type":"tool_call","role":"tool","name":"read","is_error":true}}
{"type":"tool_result","name":"read","is_error":true}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    let messages = &detail.page.messages;
    assert_eq!(messages.len(), 4);
    for call in &messages[..3] {
        assert_eq!(call.tool_error, None);
        assert!(call.tool_name.is_some());
        assert!(!call.content.contains("hidden"));
    }
    assert_eq!(messages[3].tool_error, Some(true));
}

#[test]
fn kimi_private_result_wrappers_never_supply_output_or_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".kimi/sessions/p/wire.jsonl",
        r#"{"message":{"type":"ToolResult","payload":{"type":"credentials","content":"hidden","is_error":true}}}
{"type":"context.append_loop_event","event":{"type":"tool.result","result":{"type":"reasoning","content":"hidden"}}}
{"message":{"type":"ToolResult","payload":{"output":"visible"}}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    assert_eq!(row.indexed_counts(), Some((1, 1)));
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert_eq!(detail.page.messages.len(), 1);
    assert_eq!(detail.page.messages[0].content, "visible");
}
