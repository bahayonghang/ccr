use super::*;

#[test]
fn sqlite_errors_keep_the_operation_but_never_database_text() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let db = opencode_db(tmp.path());
    pool.get().unwrap().execute_batch("CREATE TRIGGER stop_archive BEFORE INSERT ON usage_session_archive BEGIN SELECT RAISE(ABORT,'private_fixture'); END;").unwrap();
    let error = refresh_archive_with_registry(&pool, &registry).unwrap_err();
    assert!(error == "agent_session_upsert_failed");
    assert!(
        list_sessions(&pool, Default::default())
            .unwrap()
            .items
            .is_empty()
    );
    db.execute_batch("DROP TABLE message; CREATE VIEW message AS SELECT * FROM private_fixture;")
        .unwrap();
    let source = registry
        .discover(AgentSessionAgentId::OpenCode)
        .unwrap()
        .remove(0);
    let reason = registry.parse_summary(&source).unwrap_err().to_string();
    assert!(
        reason.contains("opencode message query failed") && !reason.contains("private_fixture")
    );
}

#[test]
fn antigravity_notes_cannot_outdate_a_real_history_clock() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let root = tmp.path().join(".gemini/antigravity");
    write(&root, "conversations/a.pb", "encrypted");
    write(
        &root,
        "history.jsonl",
        r#"{"conversationId":"a","role":"user","content":"question","timestamp":1609459200}"#,
    );
    write(&root, "brain/a/note.md", "fallback");
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .errors,
        0
    );
    let row = list_sessions(&pool, Default::default())
        .unwrap()
        .items
        .remove(0);
    assert_eq!(row.updated_at.timestamp(), 1609459200);
    assert_eq!(row.indexed_counts(), None);
    let page = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None)
        .unwrap()
        .page;
    assert_eq!(page.messages.len(), 2);
    assert!(page.messages[1].timestamp.is_none());
}

#[test]
fn antigravity_wal_tool_reply_uses_nonempty_output_and_preserves_error() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let dir = tmp.path().join(".gemini/antigravity/conversations");
    fs::create_dir_all(&dir).unwrap();
    let db = rusqlite::Connection::open(dir.join("a.db")).unwrap();
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; CREATE TABLE messages(role,content,output,is_error,timestamp); INSERT INTO messages VALUES('user','question',NULL,NULL,1735689600);").unwrap();
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(scan().total.upserted, 1);
    assert_eq!(scan().total.fingerprinted, 0);
    db.execute_batch("INSERT INTO messages VALUES('tool','','  failed',1,1735689601),('tool','','  reply',0,1735689602);").unwrap();
    assert_eq!(scan().total.upserted, 1);
    let row = list_sessions(&pool, Default::default())
        .unwrap()
        .items
        .remove(0);
    assert_eq!(row.indexed_counts(), Some((3, 2)));
    assert_eq!(row.updated_at.timestamp(), 1735689602);
    let page = get_detail_with_registry(&pool, &registry, &row.archive_id, None, Some(2))
        .unwrap()
        .page;
    assert_eq!(page.messages[0].content, "  failed");
    assert_eq!(page.messages[0].tool_error, Some(true));
    assert_eq!(page.messages[1].content, "  reply");
    assert_eq!(scan().total.fingerprinted, 0);
}

#[test]
fn failed_antigravity_query_keeps_previous_record_and_retries_even_with_a_note() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let root = tmp.path().join(".gemini/antigravity");
    let dir = root.join("conversations");
    fs::create_dir_all(&dir).unwrap();
    let db = rusqlite::Connection::open(dir.join("a.db")).unwrap();
    db.execute_batch("CREATE TABLE messages(role TEXT,content TEXT,timestamp INTEGER); INSERT INTO messages VALUES('user','original',1735689600);").unwrap();
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(scan().total.upserted, 1);
    db.execute_batch("ALTER TABLE messages RENAME TO private_table;")
        .unwrap();
    let source = registry
        .discover(AgentSessionAgentId::Antigravity)
        .unwrap()
        .remove(0);
    let bad = scan();
    assert_eq!(
        (bad.total.errors, bad.total.upserted, bad.missing),
        (1, 0, 0)
    );
    let error = registry.parse_summary(&source).unwrap_err().to_string();
    assert!(
        error.contains("antigravity message table")
            && !error.contains("private_table")
            && !error.contains("a.db")
    );
    write(&root, "brain/a/note.md", "fallback");
    for _ in 0..2 {
        let bad = scan();
        assert_eq!(
            (bad.total.errors, bad.total.upserted, bad.missing),
            (1, 0, 0)
        );
        let row = list_sessions(&pool, Default::default())
            .unwrap()
            .items
            .remove(0);
        assert_eq!(row.title.as_deref(), Some("original"));
        assert_eq!(row.updated_at.timestamp(), 1735689600);
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert_eq!(detail.total_messages, None);
        assert_eq!(detail.page.messages[0].content, "fallback");
    }
    db.execute_batch("ALTER TABLE private_table RENAME TO messages; INSERT INTO messages VALUES('assistant','reply',1735689602);").unwrap();
    assert_eq!(scan().total.upserted, 1);
    assert_eq!(
        list_sessions(&pool, Default::default()).unwrap().items[0].indexed_counts(),
        Some((2, 0))
    );
    assert_eq!(scan().total.fingerprinted, 0);
}

#[test]
fn kimi_nested_result_keeps_explicit_error_clock_and_nonempty_output_only() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".kimi/sessions/p/wire.jsonl",
        r#"{"message":{"type":"ToolResult","is_error":true,"payload":{"result":null,"return_value":{"timestamp":1735689605,"output":"","content":"  failure\n","tool_name":"run","arguments":"private"}}}}
{"type":"context.append_loop_event","event":{"type":"tool.result","payload":{"result":{"return_value":{"timestamp":1735689606,"output":[{"type":"think","text":"private"},{"type":"tool_result","content":"visible","is_error":true}]}}}}}
{"message":{"type":"ToolResult","payload":{"output":"outer","result":{"return_value":null,"output":null,"isError":null,"is_error":true}}}}
{"message":{"type":"ToolResult","payload":{"result":{"output":[{"type":"reasoning","text":"private"}],"arguments":"private"}}}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = list_sessions(&pool, Default::default())
        .unwrap()
        .items
        .remove(0);
    assert_eq!(row.indexed_counts(), Some((3, 3)));
    assert_eq!(row.updated_at.timestamp(), 1735689606);
    let page = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None)
        .unwrap()
        .page;
    assert_eq!(page.messages[0].tool_name.as_deref(), Some("run"));
    assert_eq!(page.messages[0].timestamp.unwrap().timestamp(), 1735689605);
    for (msg, expected) in page
        .messages
        .iter()
        .zip(["  failure\n", "visible", "outer"])
    {
        assert_eq!(msg.content, expected);
        assert_eq!(msg.tool_error, Some(true));
    }
}

#[test]
fn opencode_both_formats_hide_reasoning_and_require_matching_part_owners() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let db = opencode_db(tmp.path());
    let root = tmp.path().join(".local/share/opencode/storage");
    write(&root, "session/p/s.json", r#"{"id":"s"}"#);
    for (id, role) in [("a", "observer"), ("b", "reasoning")] {
        let message = json!({"role":role, "id":id, "sessionID":"s"}).to_string();
        write(&root, &format!("message/s/{id}.json"), &message);
        db.execute("INSERT INTO message VALUES(?1,'s',?2,1)", [id, &message])
            .unwrap();
        for (i, value) in [
            json!({"type":"text","text":"visible"}),
            json!({"type":"tool","tool":"run","text":"arguments"}),
            json!({"type":"reasoning","text":"private"}),
        ]
        .into_iter()
        .enumerate()
        {
            let key = format!("{id}{i}");
            write(&root, &format!("part/{id}/{key}.json"), &value.to_string());
            db.execute(
                "INSERT INTO part VALUES(?1,'s',?2,?3,1)",
                [&key, id, &value.to_string()],
            )
            .unwrap();
        }
    }
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(scan().total.upserted, 2);
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    for row in &rows {
        assert_eq!(row.indexed_counts(), Some((1, 1)));
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert_eq!(detail.total_messages, Some(1));
        let m = &detail.page.messages[0];
        assert_eq!(
            (m.role.as_str(), m.tool_name.as_deref(), m.content.as_str()),
            ("observer", Some("run"), "visible")
        );
    }
    pool.get().unwrap().execute_batch("UPDATE usage_session_archive SET source_stat_hash=file_hash || ':display-v1', message_count=2 WHERE platform='opencode';").unwrap();
    assert_eq!(scan().total.upserted, 2);
    assert_eq!(scan().total.fingerprinted, 0);
    let sql = rows
        .iter()
        .find(|row| row.source_variant == "opencode-sqlite")
        .unwrap();
    db.execute_batch(r#"UPDATE part SET data='{"messageID":"b","text":"foreign"}' WHERE id='a0'"#)
        .unwrap();
    assert_eq!(scan().total.errors, 1);
    assert!(get_detail_with_registry(&pool, &registry, &sql.archive_id, None, None).is_err());
}

#[test]
fn unknown_role_keeps_only_its_explicit_tool_and_upgrades_cached_counts_once() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".pi/agent/sessions/p/a.jsonl",
        r#"{"type":"message","message":{"role":"observer","toolName":"read","content":"visible","arguments":"private"}}
{"type":"message","message":{"role":"assistant","tool_name":"list","content":"answer"}}
{"type":"message","message":{"role":"observer","name":"not a tool","content":"note"}}"#,
    );
    let refresh = || refresh_archive_with_registry(&pool, &registry).unwrap();
    refresh();
    let row = || {
        list_sessions(&pool, Default::default())
            .unwrap()
            .items
            .remove(0)
    };
    let page = get_detail_with_registry(&pool, &registry, &row().archive_id, None, None).unwrap();
    let names = page
        .page
        .messages
        .iter()
        .map(|m| (m.role.as_str(), m.tool_name.as_deref(), m.content.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            ("observer", Some("read"), "visible"),
            ("assistant", Some("list"), "answer"),
            ("observer", None, "note")
        ]
    );
    assert_eq!(page.page_tool_messages, 2);
    pool.get().unwrap().execute_batch("UPDATE usage_session_archive SET source_stat_hash=file_hash || ':activity-v2:tool-results-v1:transcript-v2:display-v1', tool_use_count=0;").unwrap();
    assert_eq!(refresh().total.upserted, 1);
    assert_eq!(row().indexed_counts(), Some((3, 2)));
    assert_eq!(refresh().total.fingerprinted, 0);
}

#[cfg(any(unix, windows))]
#[test]
fn redirected_companions_are_never_read_or_certified_by_any_provider_path() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let home = tmp.path();
    write(home, ".grok/sessions/demo/summary.json", "{}");
    write(
        home,
        ".gemini/antigravity/conversations/note.pb",
        "encrypted",
    );
    write(
        home,
        ".gemini/antigravity-cli/conversations/one.db",
        "fixture",
    );
    write(home, "outside/note/body.md", "foreign");
    write(
        home,
        "outside/log",
        r#"{"role":"user","content":"foreign"}"#,
    );
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    let db = home.join(".gemini/antigravity-cli/conversations/one.db");
    fs::remove_file(&db).unwrap();
    rusqlite::Connection::open(db).unwrap().execute_batch("CREATE TABLE messages(role TEXT,content TEXT); INSERT INTO messages VALUES('user','owned');").unwrap();
    assert_eq!(scan().total.upserted, 3);
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    let sources = [AgentSessionAgentId::Grok, AgentSessionAgentId::Antigravity]
        .into_iter()
        .flat_map(|a| registry.discover(a).unwrap())
        .collect::<Vec<_>>();
    #[cfg(unix)]
    use std::os::unix::fs::symlink as link;
    #[cfg(windows)]
    use std::os::windows::fs::symlink_file as link;
    for name in [
        ".grok/sessions/demo/chat_history.jsonl",
        ".gemini/antigravity-cli/conversations/one.db-journal",
    ] {
        link(home.join("outside/log"), home.join(name)).unwrap();
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(home.join("outside"), home.join(".gemini/antigravity/brain"))
        .unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(home.join("outside"), home.join(".gemini/antigravity/brain"))
        .unwrap();
    write(home, ".grok/sessions/peer/summary.json", "{}");
    write(
        home,
        ".gemini/antigravity-cli/conversations/peer.pb",
        "locked",
    );
    let bad = scan();
    assert_eq!(
        (bad.total.errors, bad.total.upserted, bad.missing),
        (3, 2, 0)
    );
    for s in sources {
        assert!(registry.container_fingerprint(&s).is_err());
        assert!(registry.parse_summary(&s).is_err());
        assert!(registry.read_message_page(&s, None, 10).is_err());
    }
    for row in rows {
        assert!(get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).is_err());
    }
}

#[test]
fn unchanged_bundle_does_not_decode_bodies_and_changed_parts_require_both_owners() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let root = tmp.path().join(".local/share/opencode/storage");
    write(&root, "session/p/s.json", r#"{"id":"s"}"#);
    let msg = "message/s/m.json";
    let good = r#"{"id":"m","sessionID":"s","role":"user"}"#;
    write(&root, msg, good);
    let part = "part/m/p.json";
    write(
        &root,
        part,
        r#"{"messageID":"m","sessionID":"s","text":"owned"}"#,
    );
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(scan().total.upserted, 1);
    let row = || {
        list_sessions(&pool, Default::default())
            .unwrap()
            .items
            .remove(0)
    };
    assert_eq!(row().title.as_deref(), Some("owned"));
    // 保持快照属性不变，正文若被解析就会触发归属错误。
    let time = fs::metadata(root.join(msg)).unwrap().modified().unwrap();
    write(&root, msg, &good.replace("\"s\"", "\"x\""));
    fs::File::options()
        .write(true)
        .open(root.join(msg))
        .unwrap()
        .set_modified(time)
        .unwrap();
    let same = scan().total;
    assert_eq!((same.unchanged, same.errors, same.fingerprinted), (1, 0, 0));
    assert!(get_detail_with_registry(&pool, &registry, &row().archive_id, None, None).is_err());
    write(&root, msg, good);
    for key in ["sessionID", "messageID"] {
        write(
            &root,
            part,
            &json!({(key):"other", "text":"foreign"}).to_string(),
        );
        assert_eq!(scan().total.errors, 1);
        assert_eq!(row().title.as_deref(), Some("owned"));
        assert!(get_detail_with_registry(&pool, &registry, &row().archive_id, None, None).is_err());
    }
    write(&root, part, r#"{"text":"recovered"}"#);
    assert_eq!(scan().total.upserted, 1);
    assert_eq!(row().title.as_deref(), Some("recovered"));
    assert_eq!(scan().total.fingerprinted, 0);
}

#[test]
fn incomplete_codex_index_does_not_hide_a_valid_sibling_name() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    for id in ["a", "b"] {
        write(
            tmp.path(),
            &format!(".codex/sessions/{id}.jsonl"),
            &format!(
                "{}\n{}",
                json!({"type":"session_meta","payload":{"id":id}}),
                json!({"role":"user","content":"request"})
            ),
        );
    }
    write(
        tmp.path(),
        ".codex/session_index.jsonl",
        "{\n{\"id\":\"b\",\"thread_name\":\"available\"}\n",
    );
    let report = refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!((report.total.errors, report.total.upserted), (1, 2));
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 2);
    let title = |id: &str| {
        rows.iter()
            .find(|row| row.session_id == id)
            .unwrap()
            .title
            .as_deref()
    };
    assert_eq!(title("b"), Some("available"));
    assert_eq!(title("a"), Some("request"));
    let retry = refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!((retry.total.errors, retry.total.parsed), (1, 0));
}

#[test]
fn unavailable_codex_names_do_not_replace_a_known_title_with_a_prompt() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".codex/sessions/a.jsonl",
        r#"{"type":"session_meta","payload":{"id":"a"}}
{"role":"user","content":"prompt"}"#,
    );
    let name = ".codex/session_index.jsonl";
    write(tmp.path(), name, r#"{"id":"a","thread_name":"named"}"#);
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    let title = || {
        list_sessions(&pool, Default::default())
            .unwrap()
            .items
            .remove(0)
            .title
            .unwrap()
    };
    scan();
    assert_eq!(title(), "named");
    fs::remove_file(tmp.path().join(name)).unwrap();
    fs::create_dir(tmp.path().join(name)).unwrap();
    write(
        tmp.path(),
        ".codex/sessions/a.jsonl",
        r#"{"type":"session_meta","payload":{"id":"a"}}
{"role":"user","content":"prompt"}
{"role":"assistant","content":"reply","timestamp":1735689600}"#,
    );
    let report = scan();
    assert_eq!((report.total.errors, report.total.upserted), (1, 1));
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    assert_eq!(row.updated_at.timestamp(), 1735689600);
    assert_eq!(row.indexed_counts(), Some((2, 0)));
    assert_eq!(title(), "named");
    fs::remove_dir(tmp.path().join(name)).unwrap();
    // 正在写入但未完成的行不是撤销命名。旧记录和已生效的名称都应保留。
    write(tmp.path(), name, r#"{"id":"a","thread_name":"unfinished"#);
    assert_eq!(scan().total.errors, 1);
    assert_eq!(title(), "named");
    write(tmp.path(), name, r#"{"id":"a","thread_name":"renamed"}"#);
    assert_eq!(scan().total.upserted, 1);
    assert_eq!(title(), "renamed");
    assert_eq!(scan().total.fingerprinted, 0);
}

#[test]
fn checkpointed_wal_database_is_read_without_creating_sidecars() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    drop(opencode_db(tmp.path()));
    let root = tmp.path().join(".local/share/opencode");
    let count = || fs::read_dir(&root).unwrap().count();
    assert_eq!(count(), 1);
    let result = refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(count(), 1);
    assert_eq!((result.total.errors, result.total.upserted), (0, 1));
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .fingerprinted,
        0
    );
}

#[test]
fn nested_opencode_root_is_not_part_of_the_outer_database_or_storage() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, outer) = isolated(tmp.path());
    let nested = tmp.path().join(".local/share/opencode/other");
    let inner = AgentSessionProviderRegistry::new(nested.clone()).without_environment_overrides();
    let writer = opencode_db(&nested);
    write(
        &nested,
        ".local/share/opencode/storage/session/p/one.json",
        r#"{"id":"one"}"#,
    );
    let first = refresh_archive_with_registry(&pool, &inner).unwrap();
    assert_eq!(first.total.upserted, 2, "{:?}", first.total);
    assert_eq!(
        refresh_archive_with_registry(&pool, &outer)
            .unwrap()
            .missing,
        0
    );
    assert_eq!(
        refresh_archive_with_registry(&pool, &inner)
            .unwrap()
            .total
            .fingerprinted,
        0
    );
    drop(writer);
    fs::remove_file(nested.join(".local/share/opencode/opencode.db")).unwrap();
    assert_eq!(
        refresh_archive_with_registry(&pool, &inner)
            .unwrap()
            .missing,
        1
    );
}
