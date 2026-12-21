use super::*;

const PI: &str = ".pi/agent/sessions/p/events.jsonl";

#[test]
fn unchanged_sources_repair_stale_mixed_counts_activity_and_first_request_once() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let dir = tmp.path().join(".pi/agent/sessions/p");
    let question = "#399 为什么 </INSTRUCTIONS> 会先于 <INSTRUCTIONS>？";
    let first = json!({"role":"user","timestamp":10,"content":format!("# AGENTS.md instructions for /fixture\n{question}")});
    for id in ["repair", "current", "gone"] {
        write(
            &dir,
            &format!("{id}.jsonl"),
            &format!(
                "{}\n{}\n{}",
                first,
                r#"{"role":"user","timestamp":20,"content":"later"}"#,
                r#"{"type":"message","message":{"type":"assistant","timestamp":40,"content":["answer",{"type":"tool_result","output":"actual"}]}}"#,
            ),
        );
    }
    let scan = || {
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
    };
    let list = || list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(scan().upserted, 3);
    let id = list()
        .into_iter()
        .find(|row| row.session_id == "repair")
        .unwrap()
        .archive_id;
    // 保留原件与指纹，复现旧解析器错过末条混排、取到后续请求的摘要。
    pool.get().unwrap().execute_batch(
        "UPDATE usage_session_archive SET source_stat_hash=file_hash || ':activity-v2:tool-results-v1:transcript-v14:display-v1',
         message_count=2,assistant_message_count=0,tool_use_count=0,title='later',updated_at='1970-01-01T00:00:20Z' WHERE session_id!='current';
         UPDATE usage_session_archive SET source_state='missing',raw_deleted_at=NULL WHERE session_id='gone';"
    ).unwrap();
    fs::remove_file(dir.join("gone.jsonl")).unwrap();
    let refreshed = scan();
    let rows = list();
    let row = rows.iter().find(|r| r.archive_id == id).unwrap();
    assert_eq!(
        (row.indexed_counts(), row.updated_at.timestamp()),
        (Some((3, 1)), 40)
    );
    assert!(row.title.as_deref() == Some(question));
    assert_eq!((refreshed.upserted, refreshed.unchanged), (1, 1));
    assert!(
        rows.iter()
            .any(|r| r.session_id == "gone" && r.activity_known && r.updated_at.timestamp() == 20)
    );
    let warm = scan();
    assert_eq!((warm.parsed, warm.fingerprinted, warm.unchanged), (0, 0, 2));
}

#[test]
fn provider_dispatch_respects_the_selected_message_before_reading_clocks() {
    for (source, record, role, name, time) in [
        (
            ".kimi/sessions/p/wire.jsonl",
            r#"{"message":{"type":"ToolCall","message":{"function":{"name":"read"},"timestamp":10},"payload":{"function":{"name":"other"},"timestamp":900}}}"#,
            "tool",
            Some("read"),
            10,
        ),
        (
            ".codex/sessions/2025/01/01/rollout-a.jsonl",
            r#"{"type":"response_item","message":{"type":"message","role":"assistant","content":"answer","timestamp":20},"payload":{"type":"function_call_output","name":"other","timestamp":901,"output":"hidden"}}"#,
            "assistant",
            None,
            20,
        ),
    ] {
        let detail = result_selection::transcript(source, record);
        assert_eq!(detail.total_messages, Some(1));
        let message = &detail.page.messages[0];
        assert_eq!(message.role, role);
        assert_eq!(message.tool_name.as_deref(), name);
        assert_eq!(message.timestamp.unwrap().timestamp(), time);
        assert!(message.content == if name.is_some() { "" } else { "answer" });
    }
}

#[test]
fn calls_take_names_and_clocks_only_from_the_selected_branch() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        PI,
        r#"{"type":"tool_call","message":{"type":"tool_call","name":"read"},"payload":{"type":"tool_call","name":"other"}}
{"type":"tool_call","message":{"type":"tool_call","timestamp":10},"payload":{"function":{"name":"other"},"timestamp":900}}
{"type":"tool_call","message":{"function":{"name":"read"}},"payload":{"timestamp":901}}
{"type":"tool_call","payload":{"function":{"name":"write"},"timestamp":20}}
{"type":"tool_call","message":{"type":"tool_use","payload":{"function":{"name":"run"},"timestamp":30}},"payload":{"type":"tool_call","name":"other","timestamp":902}}
{"type":"tool_call","message":{"type":"tool_call","function":{"type":"analysis","name":"hidden"}},"payload":{"name":"other","timestamp":903}}
{"type":"tool_call","function":{"name":"local"},"message":{"type":"tool_result","name":"ignored","timestamp":904,"output":"hidden"}}
{"role":"assistant","content":["answer",{"type":"tool_use","message":{"type":"tool_call","function":{"name":"read"}},"payload":{"name":"other"}}]}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    let messages = detail.page.messages;
    assert_eq!(
        messages
            .iter()
            .map(|m| (m.tool_name.as_deref(), m.timestamp.map(|t| t.timestamp())))
            .collect::<Vec<_>>(),
        [
            (Some("read"), None),
            (None, Some(10)),
            (Some("read"), None),
            (Some("write"), Some(20)),
            (Some("run"), Some(30)),
            (None, None),
            (Some("local"), None),
            (Some("read"), None),
        ]
    );
    assert!(
        messages[..7]
            .iter()
            .all(|m| m.role == "tool" && m.content.is_empty() && m.tool_error.is_none())
    );
    assert!(messages[7].role == "assistant" && messages[7].content == "answer");
    assert_eq!(row.updated_at.timestamp(), 30);
    assert_eq!(row.indexed_counts(), Some((8, 8)));
}

#[test]
fn only_neutral_envelopes_can_name_inner_returns() {
    let detail = result_selection::transcript(
        PI,
        r#"{"type":"message","message":{"type":"assistant","toolName":"call","payload":{"type":"tool_result","output":"actual"}}}
{"toolName":"call","payload":{"role":"observer","message":{"role":"tool","output":"actual"}}}
{"type":"message","message":{"type":"message","toolName":"read","payload":{"type":"tool_result","output":"actual"}}}
{"type":"message","message":{"type":"system","role":"analysis","payload":{"type":"tool_result","output":"hidden"}}}"#,
    );
    assert_eq!(
        detail
            .page
            .messages
            .iter()
            .map(|m| m.tool_name.as_deref())
            .collect::<Vec<_>>(),
        [None, None, Some("read")]
    );
    assert!(
        detail
            .page
            .messages
            .iter()
            .all(|m| m.role == "tool" && m.content == "actual")
    );
}

#[test]
fn ordinary_speakers_keep_mixed_messages_across_envelopes() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        PI,
        r#"{"type":"message","message":{"type":"system","role":"system","content":["notice",{"type":"tool_result","text":"actual"}]}}
{"type":"message","message":{"type":"assistant","role":"assistant","timestamp":40,"content":["答复",{"type":"tool_result","output":"actual","is_error":true}]}}
{"type":"message","payload":{"type":"user","content":["request",{"type":"tool_result","text":"actual"}]}}
{"role":"observer","message":{"type":"message","content":["note",{"type":"tool_result","text":"actual"}]}}
{"type":"assistant","payload":{"content":["answer",{"type":"tool_result","text":"actual"}]}}
{"type":"message","message":{"role":"observer","payload":{"type":"message","content":["nested",{"type":"tool_result","text":"actual"}]}}}
{"type":"message","payload":{"type":"system","message":{"content":["status",{"type":"tool_result","text":"actual"}]}}}
{"role":"user","payload":{"type":"input_image","message":{"type":"user","timestamp":900,"text":"hidden"}}}
{"type":"system","message":{"type":"message","payload":{"type":"reasoning","timestamp":901,"text":"hidden"}}}
{"type":"message","payload":{"role":"assistant","message":{"type":"input_image","role":"user","timestamp":902,"text":"hidden"}}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    let expected = [
        ("system", "notice", None),
        ("assistant", "答复", Some(true)),
        ("user", "request", None),
        ("observer", "note", None),
        ("assistant", "answer", None),
        ("observer", "nested", None),
        ("system", "status", None),
    ];
    assert_eq!(detail.page.messages.len(), expected.len());
    for (message, (role, prose, error)) in detail.page.messages.iter().zip(expected) {
        assert_eq!(message.role, role);
        assert!(message.segments() == [(prose, false), ("actual", true)]);
        assert_eq!(message.tool_error, error);
    }
    assert_eq!(row.indexed_counts(), Some((7, 7)));
    assert_eq!(row.updated_at.timestamp(), 40);
    assert!(row.title.as_deref() == Some("request"));
}
