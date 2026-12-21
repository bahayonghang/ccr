use super::*;

#[test]
fn a_tool_name_identifies_only_a_proven_result_or_call() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let db = round_three::both_opencode(tmp.path(), "tool", r#"{"type":"thinking"}"#);
    let storage = tmp.path().join(".local/share/opencode/storage");
    let header = r#"{"role":"tool","toolName":"ignored"}"#;
    write(&storage, "message/s/m.json", header);
    db.execute("UPDATE message SET data=?1", [header]).unwrap();
    let result = r#"{"type":"tool_result","name":"read","output":"ok","content":{"type":"tool_result","name":"read","is_error":true}}"#;
    let header = r#"{"role":"tool"}"#;
    write(&storage, "message/s/n.json", header);
    write(&storage, "part/n/q.json", result);
    db.execute("INSERT INTO message VALUES('n','s',?1,2)", [header])
        .unwrap();
    db.execute("INSERT INTO part VALUES('q','s','n',?1,2)", [result])
        .unwrap();
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .upserted,
        2
    );
    for row in list_sessions(&pool, Default::default()).unwrap().items {
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        let message = detail.page.messages.last().unwrap();
        assert_eq!(
            (row.indexed_counts(), message.tool_name.as_deref()),
            (Some((1, 1)), Some("read"))
        );
        assert_eq!(message.tool_error, Some(true));
        assert!(message.content == "ok");
    }
}

#[test]
fn nested_role_only_blocks_do_not_create_or_name_results() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".pi/agent/sessions/demo/nested.jsonl",
        r#"{"role":"tool","output":[{"role":"tool","name":"ignored","output":null}]}
{"role":"user","content":["task",{"role":"tool_result","output":[{"type":"thinking","text":"hidden"}]}]}
{"role":"assistant","content":["answer",{"role":"toolResult","name":"ignored"},{"type":"tool_result","name":"read","text":"out"}]}
{"role":"tool","content":{"role":"tool","is_error":true}}
{"role":"tool","content":{"role":"tool","output":[]}}"#,
    );
    write(
        tmp.path(),
        ".kimi/sessions/p/wire.jsonl",
        r#"{"message":{"type":"ToolResult","payload":{"return_value":{"role":"tool","output":null}}}}
{"message":{"type":"ToolResult","payload":{"return_value":{"role":"tool","output":""}}}}"#,
    );
    let _db = round_three::both_opencode(
        tmp.path(),
        "toolResult",
        r#"{"type":"reasoning","text":"hidden"}"#,
    );
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .upserted,
        4
    );
    let mut rows = list_sessions(&pool, Default::default()).unwrap().items;
    rows.sort_by_key(|row| row.platform.clone());
    assert_eq!(
        rows.iter()
            .map(|row| row.indexed_counts())
            .collect::<Vec<_>>(),
        [Some((1, 1)), Some((0, 0)), Some((0, 0)), Some((4, 3))]
    );
    for row in rows {
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        let messages = detail.page.messages;
        assert_eq!(
            detail.total_messages,
            row.indexed_counts().map(|counts| counts.0)
        );
        if row.platform == "pi" {
            assert!(!messages[0].is_tool_related());
            assert_eq!(messages[1].tool_name.as_deref(), Some("read"));
            assert_eq!(messages[1].segments(), [("answer", false), ("out", true)]);
            assert_eq!(messages[2].tool_error, Some(true));
            assert!(messages[3].content.is_empty());
        }
    }
}

#[test]
fn tool_role_alone_neither_unlocks_history_nor_advances_activity() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let home = tmp.path().join(".gemini/antigravity");
    write(&home, "conversations/a.pb", "fixture");
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    scan();
    // 固定历史摘要，避免依赖当前进程的密钥可用性。
    pool.get().unwrap().execute("UPDATE usage_session_archive SET source_fidelity='locked' WHERE platform='antigravity'", []).unwrap();
    let list = || list_sessions(&pool, Default::default()).unwrap().items;
    let id = list().remove(0).archive_id;
    let open = || get_detail_with_registry(&pool, &registry, &id, None, None).unwrap();
    let rejected = r#"{"conversationId":"a","role":"tool","timestamp":1735689610}
{"conversationId":"a","role":"tool_result","name":"read","output":null,"is_error":false,"timestamp":1735689611}
{"conversationId":"a","role":"toolResult","toolName":"read","content":[{"type":"thinking","text":""}],"timestamp":1735689612}
{"conversationId":"a","type":"message","message":{"role":"tool","content":null,"output":[{"type":"tool_call","name":"call","is_error":true},{"role":"analysis","type":"tool_result","text":"hidden"}]},"timestamp":1735689613}"#;
    write(&home, "history.jsonl", rejected);
    let empty = open();
    assert_eq!(
        (empty.page.fidelity.as_str(), empty.page_tool_messages),
        ("locked", 0)
    );
    assert!(empty.page.messages.is_empty());

    let accepted = r#"{"conversationId":"a","role":"tool","content":"","toolName":"read"}
{"conversationId":"a","role":"tool_result","output":[]}
{"conversationId":"a","role":"toolResult","content":[{"type":"text","text":""}]}
{"conversationId":"a","role":"tool","output":null,"is_error":true}
{"conversationId":"a","type":"tool_call","name":"call","is_error":true}
{"conversationId":"a","role":"user","content":["task",{"type":"tool_result","text":"out"}]}
{"conversationId":"a","role":"tool","content":[{"type":"tool_result"}],"timestamp":1735689600}"#;
    let mixed = format!("{accepted}\n{rejected}");
    write(&home, "history.jsonl", &mixed);
    let partial = open();
    assert_eq!(partial.page.fidelity.as_str(), "partial");
    assert_eq!(partial.total_messages, None);
    assert_eq!(partial.page_tool_messages, 7);
    assert_eq!(list()[0].source_fidelity, "locked");

    write(tmp.path(), ".pi/agent/sessions/demo/a.jsonl", &mixed);
    assert_eq!(scan().total.upserted, 2);
    let rows = list();
    assert_eq!(rows.len(), 2);
    for row in rows {
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert_eq!(row.updated_at.timestamp(), 1735689600);
        if row.platform == "pi" {
            assert_eq!(row.indexed_counts(), Some((7, 7)));
            assert_eq!(detail.total_messages, Some(7));
        }
        let messages = detail.page.messages;
        assert_eq!(messages.len(), 7);
        assert_eq!(messages[0].tool_name.as_deref(), Some("read"));
        assert!(
            messages[..3]
                .iter()
                .all(|m| m.content.is_empty() && m.tool_error.is_none())
        );
        assert_eq!(messages[3].tool_error, Some(true));
        assert_eq!(messages[4].tool_name.as_deref(), Some("call"));
        assert_eq!(messages[4].tool_error, None);
        assert_eq!(messages[5].segments(), [("task", false), ("out", true)]);
        assert_eq!(messages[6].timestamp, Some(row.updated_at));
    }
    assert_eq!(scan().total.parsed, 0);
}
