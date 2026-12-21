use super::*;

#[test]
fn opencode_tool_state_owns_output_and_error_even_with_a_tool_role() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let part = r#"{"role":"tool","type":"tool","tool":"read","content":"arguments","text":"arguments","output":"arguments","is_error":false,"state":{"output":"actual","is_error":true}}"#;
    let _db = round_three::both_opencode(tmp.path(), "assistant", part);
    write(tmp.path(), ".pi/agent/sessions/p/events.jsonl", part);
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 3);
    for row in rows {
        assert_eq!(row.indexed_counts(), Some((1, 1)));
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        let m = &detail.page.messages[0];
        assert!(m.content == "actual");
        assert_eq!(
            (m.tool_name.as_deref(), m.tool_error),
            (Some("read"), Some(true))
        );
    }
}

#[test]
fn non_selected_branches_cannot_name_the_selected_output() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".pi/agent/sessions/p/events.jsonl",
        r#"{"role":"tool","output":"out","content":{"type":"tool_result","name":"other","is_error":true}}
{"role":"assistant","toolName":"call","message":{"type":"tool_result","text":"out"}}
{"role":"tool","type":"tool","tool":"write","content":"arguments","is_error":true,"state":{"output":"out","isError":false}}
{"role":"assistant","content":[{"type":"tool","tool":"read","state":{"output":{"role":"analysis","content":"hidden"}}},{"type":"tool","tool":"write","state":{"output":"out","isError":true}}]}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    let messages = &detail.page.messages;
    assert!(messages.iter().all(|m| m.content == "out"));
    assert_eq!(
        messages
            .iter()
            .map(|m| (m.tool_name.as_deref(), m.tool_error))
            .collect::<Vec<_>>(),
        [
            (None, Some(true)),
            (None, None),
            (Some("write"), Some(false)),
            (Some("write"), Some(true))
        ]
    );
}

#[test]
fn kimi_explicit_empty_results_have_identity_without_synthetic_output() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".kimi/sessions/p/wire.jsonl",
        r#"{"message":{"type":"ToolResult","payload":{"return_value":{"type":"tool_result"}}}}
{"type":"context.append_loop_event","event":{"type":"tool.result","result":{"return_value":[{"type":"tool_result","name":"read","is_error":false}]}}}
{"message":{"type":"ToolResult","payload":{"return_value":{"type":"tool_result","role":"reasoning"}}}}
{"message":{"type":"ToolResult","payload":{"return_value":{"type":"text","text":""}}}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert_eq!(row.indexed_counts(), Some((2, 2)));
    assert_eq!(detail.total_messages, Some(2));
    let messages = &detail.page.messages;
    assert!(
        messages
            .iter()
            .all(|m| m.role == "tool" && m.content.is_empty())
    );
    assert!(messages[0].tool_error.is_none() && messages[0].tool_name.is_none());
    assert_eq!(messages[1].tool_error, Some(false));
    assert_eq!(messages[1].tool_name.as_deref(), Some("read"));
}

#[test]
fn a_result_envelope_keeps_its_own_name_but_never_a_call_name() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".pi/agent/sessions/p/events.jsonl",
        r#"{"role":"tool","toolName":"read","payload":{"content":"out"}}
{"type":"message","toolName":"read","message":{"role":"toolResult","content":[]}}
{"role":"tool","toolName":"read","payload":{"role":"toolResult","name":"write","content":"out"}}
{"role":"assistant","toolName":"call","content":["answer",{"type":"tool_result","is_error":true}]}
{"role":"tool","content":[{"type":"tool_call","name":"call"},{"type":"tool_result","is_error":true}]}
{"type":"message","name":"speaker","message":{"role":"toolResult","content":[]}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert_eq!(row.indexed_counts(), Some((6, 6)));
    let messages = &detail.page.messages;
    assert!(messages[0].content == "out" && messages[1].content.is_empty());
    assert_eq!(
        messages
            .iter()
            .map(|m| m.tool_name.as_deref())
            .collect::<Vec<_>>(),
        [Some("read"), Some("read"), Some("write"), None, None, None]
    );
}

#[test]
fn only_a_unique_result_owner_can_label_a_tool_error() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let first = r#"{"type":"tool","tool":"read","state":{"output":null}}"#;
    let db = round_three::both_opencode(tmp.path(), "assistant", first);
    let last = r#"{"type":"tool","role":"tool","tool":"write","is_error":false,"state":{"output":"failed","isError":true}}"#;
    write(
        tmp.path(),
        ".local/share/opencode/storage/part/m/q.json",
        last,
    );
    db.execute("INSERT INTO part VALUES('q','s','m',?1,2)", [last])
        .unwrap();
    write(
        tmp.path(),
        ".pi/agent/sessions/p/events.jsonl",
        r#"{"role":"assistant","content":[{"type":"tool_result","name":"read","text":"done"},{"type":"tool_result","name":"write","text":"failed","is_error":true}]}
{"role":"tool","content":[{"type":"tool_result","name":"read","text":"done"},{"type":"tool_result","name":"write","is_error":true}]}
{"role":"assistant","content":[{"type":"tool_result","name":"read","text":"done"},{"type":"tool_result","is_error":true}]}
{"role":"assistant","content":[{"type":"tool_result","name":"write","text":"first"},{"type":"tool_result","name":"write","is_error":true}]}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 3);
    for row in rows {
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        let messages = &detail.page.messages;
        assert!(messages.iter().all(|m| m.tool_error == Some(true)));
        if row.platform == "pi" {
            assert_eq!(row.indexed_counts(), Some((4, 4)));
            assert!(messages[0].content == "done\nfailed");
            assert!(messages[..3].iter().all(|m| m.tool_name.is_none()));
            assert_eq!(messages[3].tool_name.as_deref(), Some("write"));
        } else {
            assert_eq!(row.indexed_counts(), Some((1, 1)));
            assert!(messages[0].content == "failed");
            assert_eq!(messages[0].tool_name.as_deref(), Some("write"));
        }
    }
}

#[test]
fn cached_v7_private_title_is_replaced_once_even_with_a_pending_name_index() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".codex/sessions/rollout-v7.jsonl",
        r#"{"type":"session_meta","payload":{"id":"v7"}}
{"type":"event_msg","payload":{"type":"user_message","role":"reasoning","message":"hidden"}}
{"type":"event_msg","payload":{"type":"user_message","message":"task"}}"#,
    );
    write(tmp.path(), ".codex/session_index.jsonl", "{broken");
    let scan = || {
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
    };
    assert_eq!(scan().upserted, 1);
    let list = || {
        list_sessions(&pool, Default::default())
            .unwrap()
            .items
            .remove(0)
    };
    let id = list().archive_id;
    pool.get().unwrap().execute_batch(
        "UPDATE usage_session_archive SET title='hidden',message_count=2,
         source_stat_hash=file_hash || ':activity-v2:tool-results-v1:transcript-v4:transcript-v5:transcript-v6:transcript-v7:display-v1'",
    ).unwrap();
    assert_eq!(scan().upserted, 1);
    let current = list();
    assert_eq!(id, current.archive_id);
    assert!(current.title.as_deref() == Some("task"));
    assert_eq!(current.indexed_counts(), Some((1, 0)));
    assert_eq!(scan().parsed, 0);
}

#[test]
fn codex_private_markers_exclude_events_names_and_message_titles() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let visible = r#"{"type":"event_msg","payload":{"type":"user_message","message":"task"}}"#;
    for (index, private) in [
        r#"{"type":"event_msg","role":"reasoning","payload":{"type":"user_message","message":"hidden"}}"#,
        r#"{"type":"event_msg","payload":{"type":"agent_message","role":"analysis","message":"hidden"}}"#,
        r#"{"type":"event_msg","payload":{"type":"user_message","role":"credentials","message":"hidden"}}"#,
        r#"{"type":"session_meta","payload":{"role":"thinking","title":"hidden"}}"#,
        r#"{"type":"custom-title","role":"developer","customTitle":"hidden"}"#,
        r#"{"type":"reasoning","title":"hidden"}"#,
        r#"{"role":"user","title":"hidden","message":{"type":"redacted_thinking","content":"hidden"}}"#,
        r#"{"type":"response_item","session":{"role":"auth","title":"hidden"},"payload":{"type":"reasoning"}}"#,
        r#"{"session":{"type":"analysis","title":"hidden"}}"#,
        r#"{"type":"session_meta","payload":{"id":"idx"}}"#,
    ]
    .into_iter()
    .enumerate()
    {
        write(
            tmp.path(),
            &format!(".codex/sessions/rollout-{index}.jsonl"),
            &format!("{private}\n{visible}"),
        );
    }
    write(
        tmp.path(),
        ".codex/session_index.jsonl",
        r#"{"id":"idx","role":"analysis","thread_name":"hidden"}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let search = |query: &str| {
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
    let rows = search("task");
    assert_eq!(rows.len(), 10);
    assert!(search("hidden").is_empty());
    for row in rows {
        assert_eq!(row.indexed_counts(), Some((1, 0)));
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert_eq!(detail.total_messages, Some(1));
        assert!(detail.page.messages[0].content == "task");
    }
}
