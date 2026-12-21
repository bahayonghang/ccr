use super::*;

#[test]
fn locked_antigravity_summary_allows_only_proven_partial_detail_before_refresh() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let root = tmp.path().join(".gemini/antigravity");
    write(&root, "conversations/a.pb", "fixture");
    refresh_archive_with_registry(&pool, &registry).unwrap();
    // 固定旧摘要，避免进程级密钥可用性影响合成场景。
    pool.get().unwrap().execute("UPDATE usage_session_archive SET source_fidelity='locked' WHERE platform='antigravity'", []).unwrap();
    let list = || {
        list_sessions(&pool, Default::default())
            .unwrap()
            .items
            .remove(0)
    };
    let id = list().archive_id;
    let open = || get_detail_with_registry(&pool, &registry, &id, None, None).unwrap();
    let before = open();
    assert_eq!(before.page.fidelity.as_str(), "locked");
    assert!(before.page.messages.is_empty());
    write(
        &root,
        "history.jsonl",
        r#"{"conversationId":"a","role":"tool","content":"part"}"#,
    );
    let detail = open();
    assert_eq!(detail.page.messages.len(), 1);
    assert_eq!(detail.page.fidelity.as_str(), "partial");
    assert_eq!(detail.page_tool_messages, 1);
    assert_eq!(detail.total_messages, None);
    assert_eq!(list().source_fidelity, "locked");
    fs::remove_file(root.join("history.jsonl")).unwrap();
    assert_eq!(open().page.fidelity.as_str(), "locked");
}

#[test]
fn oversized_codex_name_line_neither_hides_neighbors_nor_parses_its_tail() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    for id in ["before", "after", "pending"] {
        let meta = json!({"type":"session_meta","payload":{"id":id}});
        write(
            tmp.path(),
            &format!(".codex/sessions/{id}.jsonl"),
            &format!("{meta}\n{{\"role\":\"user\",\"content\":\"task\"}}"),
        );
    }
    let name = |id, title| json!({"id":id,"thread_name":title}).to_string();
    let scan = || {
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
    };
    let index = ".codex/session_index.jsonl";
    write(tmp.path(), index, &name("pending", "old"));
    assert_eq!(scan().upserted, 3);
    let oversized = "x".repeat(1024 * 1024);
    write(
        tmp.path(),
        index,
        &format!(
            "{}\n{oversized} {}\n{}\n{oversized}",
            name("before", "first"),
            name("pending", "forged"),
            name("after", "last")
        ),
    );
    // 缺少可信命名的成员仍报告一次待重试。
    assert_eq!(scan().errors, 1);
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    for (id, title) in [("before", "first"), ("after", "last"), ("pending", "old")] {
        let row = rows.iter().find(|row| row.session_id == id).unwrap();
        assert!(row.title.as_deref() == Some(title), "{id}");
    }
    assert_eq!(scan().parsed, 0);
    write(tmp.path(), index, &name("pending", "repaired"));
    assert_eq!(scan().errors, 0);
    assert!(
        list_sessions(&pool, Default::default())
            .unwrap()
            .items
            .iter()
            .any(|row| row.session_id == "pending" && row.title.as_deref() == Some("repaired"))
    );
}

#[test]
fn v8_reprojects_only_stale_live_members_once_and_keeps_known_removal_activity() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    for id in ["old", "current", "gone"] {
        write(
            tmp.path(),
            &format!(".codex/sessions/{id}.jsonl"),
            r#"{"type":"response_item","payload":{"type":"message","role":"user","content":"task"}}
{"type":"response_item","timestamp":1735689600.0078125,"payload":{"type":"function_call_output","output":""}}"#,
        );
    }
    let scan = || {
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
    };
    assert_eq!(scan().upserted, 3);
    let list = || list_sessions(&pool, Default::default()).unwrap().items;
    let old_id = list()
        .into_iter()
        .find(|r| r.session_id == "old")
        .unwrap()
        .archive_id;
    fs::remove_file(tmp.path().join(".codex/sessions/gone.jsonl")).unwrap();
    pool.get().unwrap().execute_batch(
        "UPDATE usage_session_archive SET source_stat_hash=file_hash || ':activity-v2:tool-results-v1:transcript-v8:display-v1',
         title='stale',message_count=1,tool_use_count=0 WHERE session_id != 'current';
         UPDATE usage_session_archive SET source_state='missing', raw_deleted_at=NULL WHERE session_id='gone';",
    ).unwrap();
    let upgraded = scan();
    assert_eq!((upgraded.parsed, upgraded.unchanged), (1, 1));
    let rows = list();
    assert!(
        rows.iter()
            .any(|row| row.session_id == "gone" && row.activity_known)
    );
    let row = rows.iter().find(|row| row.archive_id == old_id).unwrap();
    assert_eq!(row.indexed_counts(), Some((2, 1)));
    assert_eq!(row.title.as_deref(), Some("task"));
    assert_eq!(row.updated_at.timestamp_subsec_nanos(), 7_812_500);
    assert_eq!(scan().parsed, 0);
}

#[test]
fn private_bundle_metadata_cannot_supply_searchable_titles_or_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".grok/sessions/demo/summary.json",
        r#"{"type":"analysis","title":"hidden","cwd":"hidden"}"#,
    );
    write(
        tmp.path(),
        ".grok/sessions/demo/chat_history.jsonl",
        r#"{"role":"user","content":"task"}"#,
    );
    let storage = tmp.path().join(".local/share/opencode/storage");
    write(
        &storage,
        "session/project/s.json",
        r#"{"id":"s","session":{"role":"credentials","title":"hidden"},"directory":"hidden"}"#,
    );
    write(&storage, "message/s/m.json", r#"{"role":"user"}"#);
    write(
        &storage,
        "part/m/p.json",
        r#"{"type":"text","text":"task"}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let find = |query: &str| {
        list_sessions(
            &pool,
            SessionListRequest {
                query: Some(query.into()),
                ..Default::default()
            },
        )
        .unwrap()
        .items
    };
    assert_eq!(find("hidden").len(), 0);
    assert_eq!(find("task").len(), 2);
}

#[test]
fn agents_path_question_with_followup_stays_searchable_as_the_first_request() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    for (index, request) in [
        "# AGENTS.md instructions for /repo 为什么不生效？请给出示例。",
        r"# AGENTS.md instructions for C:\repo why? Give an example.",
    ]
    .iter()
    .enumerate()
    {
        let message = |text| json!({"type":"response_item","payload":{"type":"message","role":"user","content":text}});
        write(
            tmp.path(),
            &format!(".codex/sessions/rollout-{index}.jsonl"),
            &format!(
                "{}\n{}\n{}",
                message(
                    "# AGENTS.md instructions for /setup only\n<INSTRUCTIONS>setup</INSTRUCTIONS>"
                ),
                message(request),
                message("later")
            ),
        );
    }
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let rows = list_sessions(
        &pool,
        SessionListRequest {
            query: Some("instructions for".into()),
            ..Default::default()
        },
    )
    .unwrap()
    .items;
    assert_eq!(rows.len(), 2);
    for row in rows {
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert!(row.title.as_deref() == Some(detail.page.messages[1].content.as_str()));
    }
}

#[test]
fn fractional_provider_instants_tie_at_inclusive_nanosecond_boundaries() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let instant = "2025-01-01T00:00:00.007812500Z";
    for (name, time) in [
        ("seconds", "1735689600.0078125"),
        ("millis", "1735689600007.8125"),
        ("iso", "\"2025-01-01T00:00:00.007812500Z\""),
        ("later", "\"2025-01-01T00:00:00.007812501Z\""),
    ] {
        write(
            tmp.path(),
            &format!(".pi/agent/sessions/demo/{name}.jsonl"),
            &format!(
                r#"{{"type":"message","timestamp":{time},"message":{{"role":"user","content":"task"}}}}"#
            ),
        );
    }
    let dir = tmp.path().join(".gemini/antigravity/conversations");
    fs::create_dir_all(&dir).unwrap();
    rusqlite::Connection::open(dir.join("real.db"))
        .unwrap()
        .execute_batch(
            "CREATE TABLE messages(role,content,timestamp);
         INSERT INTO messages VALUES ('user','negative',-0.0078125), ('user','invalid',1e100),
         ('user','millis',1735689600007.8125), ('user','seconds',1735689600.0078125);",
        )
        .unwrap();
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let mut request = SessionListRequest {
        started_at: Some(instant.into()),
        ended_at: Some(instant.into()),
        limit: Some(2),
        ..Default::default()
    };
    let mut ids = Vec::new();
    for _ in 0..2 {
        let page = list_sessions(&pool, request.clone()).unwrap();
        assert_eq!(page.items.len(), 2);
        for row in page.items {
            let detail =
                get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
            let messages = detail.page.messages;
            if row.platform == "antigravity" {
                assert_eq!(
                    messages[0].timestamp.unwrap().timestamp_nanos_opt(),
                    Some(-7_812_500)
                );
                assert!(messages[1].timestamp.is_none());
                assert_eq!(messages[2].timestamp, Some(row.updated_at));
            }
            assert_eq!(messages.last().unwrap().timestamp, Some(row.updated_at));
            assert_eq!(row.updated_at.timestamp_subsec_nanos(), 7_812_500);
            ids.push(row.archive_id);
        }
        request.cursor = page.next_cursor;
    }
    assert!(request.cursor.is_none());
    assert!(ids.windows(2).all(|pair| pair[0] > pair[1]));
}

#[test]
fn explicit_empty_outputs_count_without_inventing_results_from_rejected_fields() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".codex/sessions/rollout-empty.jsonl",
        r#"{"type":"response_item","payload":{"type":"function_call_output","name":"read","output":""}}
{"type":"response_item","payload":{"type":"custom_tool_call_output","output":{"type":"output_text","text":""}}}
{"timestamp":1735689600,"type":"response_item","payload":{"type":"custom_tool_call_output","output":[]}}
{"timestamp":1735689601,"type":"response_item","payload":{"type":"function_call_output","name":"call","arguments":""}}
{"type":"response_item","payload":{"type":"function_call_output","output":null}}
{"type":"response_item","payload":{"type":"function_call_output","output":[{"type":"text","role":"analysis","text":""}]}}
{"type":"response_item","payload":{"type":"function_call_output","output":[{"type":"input_image","text":""}]}}
{"type":"response_item","payload":{"type":"function_call_output","output":{"text":""}}}"#,
    );
    let dir = tmp.path().join(".gemini/antigravity/conversations");
    fs::create_dir_all(&dir).unwrap();
    rusqlite::Connection::open(dir.join("empty.db"))
        .unwrap()
        .execute_batch(
            "CREATE TABLE messages(role,content,output,tool_name,timestamp);
             INSERT INTO messages VALUES ('tool',NULL,'','read',NULL),
             ('tool_result','',NULL,NULL,NULL), ('toolResult','','',NULL,1735689600),
             ('tool',NULL,NULL,'call',1735689601), ('analysis','','',NULL,1735689602);",
        )
        .unwrap();
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert_eq!(row.indexed_counts(), Some((3, 3)), "{}", row.platform);
        assert_eq!(row.updated_at.timestamp(), 1735689600);
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert_eq!(
            (detail.total_messages, detail.page_tool_messages),
            (Some(3), 3)
        );
        let messages = detail.page.messages;
        assert_eq!(messages[0].tool_name.as_deref(), Some("read"));
        assert_eq!(messages[2].timestamp, Some(row.updated_at));
        assert!(messages.iter().all(|m| m.role == "tool"
            && m.content.is_empty()
            && m.tool_error.is_none()
            && !m.clipped));
    }
}
