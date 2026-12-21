use super::{selected_visibility::archived, *};

const KIMI: &str = ".kimi/sessions/p/wire.jsonl";

#[test]
fn repeated_error_on_the_same_named_branch_is_not_a_second_owner() {
    let detail = archived(
        KIMI,
        r#"{"type":"turn.prompt","input":"request","timestamp":10}
{"message":{"type":"ToolResult","name":"read","output":"actual","result":{"role":"tool","name":"read","is_error":true,"content":{"type":"tool_result","is_error":true}}}}
{"message":{"type":"ToolResult","name":"read","output":"actual","content":{"role":"tool","name":"read","is_error":true,"content":{"type":"tool_result","is_error":true}}}}
{"message":{"type":"ToolResult","name":"read","output":"actual","result":{"role":"tool","name":"read","is_error":true,"content":{"type":"tool_result","name":"write","is_error":true}}}}"#,
        "request",
        10,
    );
    let results = &detail.page.messages[1..];
    assert!(
        results
            .iter()
            .all(|m| m.content == "actual" && m.tool_error == Some(true))
    );
    assert_eq!(
        results
            .iter()
            .map(|m| m.tool_name.as_deref())
            .collect::<Vec<_>>(),
        [Some("read"), Some("read"), None]
    );
}

#[test]
fn discarded_field_finishes_the_errors_own_wrapper_before_dropping_output() {
    let detail = archived(
        KIMI,
        r#"{"type":"turn.prompt","input":"request","timestamp":10}
{"message":{"type":"ToolResult","name":"read","output":"actual","content":{"role":"tool","name":"read","content":{"type":"tool_result","is_error":true}}}}
{"message":{"type":"ToolResult","name":"read","output":"actual","content":{"role":"tool","name":"write","content":{"type":"tool_result","is_error":true}}}}
{"message":{"type":"ToolResult","name":"read","output":"actual","content":{"role":"tool","name":"read","content":[{"type":"tool_result"},{"type":"tool_result","is_error":true}]}}}
{"message":{"type":"ToolResult","name":"read","output":"actual","content":[{"type":"tool_result","name":"other","is_error":false},{"role":"tool","name":"read","content":{"type":"tool_result","is_error":true}}]}}"#,
        "request",
        10,
    );
    let results = &detail.page.messages[1..];
    assert!(
        results
            .iter()
            .all(|m| m.content == "actual" && m.tool_error == Some(true))
    );
    assert_eq!(
        results
            .iter()
            .map(|m| m.tool_name.as_deref())
            .collect::<Vec<_>>(),
        [Some("read"), None, None, Some("read")]
    );
}

#[test]
fn discarded_kimi_error_inherits_its_own_single_result_name_before_comparison() {
    let detail = archived(
        KIMI,
        r#"{"type":"turn.prompt","input":"request","timestamp":10}
{"message":{"type":"ToolResult","name":"read","output":"actual","result":{"role":"tool","name":"read","timestamp":900,"content":{"type":"tool_result","is_error":true}}}}
{"type":"context.append_loop_event","event":{"type":"tool.result","name":"read","output":"actual","result":{"name":"read","return_value":{"role":"tool","content":{"type":"tool_result","is_error":true}}}}}
{"message":{"type":"ToolResult","name":"read","output":"actual","result":{"role":"tool","name":"write","content":{"type":"tool_result","is_error":true}}}}
{"message":{"type":"ToolResult","name":"read","output":"actual","result":{"role":"tool","name":"read","content":{"type":"tool_result","name":"write","is_error":true}}}}
{"message":{"type":"ToolResult","name":"read","output":"actual","result":{"role":"tool","name":"read","content":[{"type":"tool_result","text":""},{"type":"tool_result","is_error":true}]}}}
{"message":{"type":"ToolResult","name":"read","output":"actual","result":{"role":"tool","content":{"type":"tool_result","is_error":true}}}}"#,
        "request",
        10,
    );
    let results = &detail.page.messages[1..];
    assert!(results.iter().all(|m| m.role == "tool"
        && m.content == "actual"
        && m.timestamp.is_none()
        && m.tool_error == Some(true)));
    assert_eq!(
        results
            .iter()
            .map(|m| m.tool_name.as_deref())
            .collect::<Vec<_>>(),
        [Some("read"), Some("read"), None, None, None, None]
    );
}

#[test]
fn opencode_partial_repetition_of_the_tool_header_is_one_return_in_both_storages() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let plain = r#"{"type":"text","text":"fragment"}"#;
    let named = r#"{"type":"text","toolName":"read","text":"fragment"}"#;
    let other = r#"{"type":"text","toolName":"write","text":"fragment"}"#;
    let header = r#"{"role":"tool","toolName":"read","time":{"created":10}}"#;
    let db = round_three::both_opencode(tmp.path(), "tool", named);
    let storage = tmp.path().join(".local/share/opencode/storage");
    db.execute("UPDATE message SET data=?1, time_created=10", [header])
        .unwrap();
    write(&storage, "message/s/m.json", header);
    for id in ["n", "o"] {
        write(&storage, &format!("message/s/{id}.json"), header);
        db.execute("INSERT INTO message VALUES(?1,'s',?2,10)", [id, header])
            .unwrap();
    }
    for (message, id, part) in [
        ("m", "q", plain),
        ("n", "r", plain),
        ("n", "s", named),
        ("o", "t", named),
        ("o", "u", other),
    ] {
        write(&storage, &format!("part/{message}/{id}.json"), part);
        db.execute(
            "INSERT INTO part VALUES(?1,'s',?2,?3,2)",
            [id, message, part],
        )
        .unwrap();
    }
    let report = refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(report.total.upserted, 2);
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert_eq!(
            (row.indexed_counts(), row.updated_at.timestamp()),
            (Some((3, 3)), 10)
        );
        let messages = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None)
            .unwrap()
            .page
            .messages;
        assert!(
            messages
                .iter()
                .all(|m| m.role == "tool" && m.content == "fragment\nfragment")
        );
        assert_eq!(
            messages
                .iter()
                .map(|m| m.tool_name.as_deref())
                .collect::<Vec<_>>(),
            [Some("read"), Some("read"), None]
        );
    }
}

#[test]
fn speaker_state_carries_independent_results_but_not_its_own_flags_or_speech() {
    let detail = archived(
        ".pi/agent/sessions/p/events.jsonl",
        r#"{"role":"user","content":"request","timestamp":1}
{"type":"tool","timestamp":10,"state":{"role":"assistant","output":{"type":"tool_result","text":"actual","is_error":true}}}
{"role":"assistant","timestamp":20,"content":["before",{"type":"tool","state":{"type":"message","role":"observer","name":"excluded","timestamp":910,"is_error":true,"output":["excluded",{"content":{"type":"tool_result","name":"read","text":"actual","is_error":false}}]}},"after"]}
{"type":"tool","state":{"role":"system","toolName":"excluded","is_error":false,"output":{"type":"tool_result","is_error":true}}}
{"type":"tool","timestamp":900,"state":{"role":"assistant","output":"excluded","is_error":true}}
{"type":"tool","timestamp":901,"state":{"role":"credentials","output":{"type":"tool_result","text":"excluded","is_error":true}}}
{"type":"tool","timestamp":902,"state":{"role":"tool_call","output":{"type":"tool_result","text":"excluded","is_error":true}}}"#,
        "request",
        20,
    );
    assert_eq!(
        (detail.total_messages, detail.page_tool_messages),
        (Some(4), 3)
    );
    let results = &detail.page.messages[1..];
    assert_eq!(
        results
            .iter()
            .map(|m| (m.role.as_str(), m.tool_name.as_deref(), m.tool_error))
            .collect::<Vec<_>>(),
        [
            ("tool", None, Some(true)),
            ("assistant", Some("read"), Some(false)),
            ("tool", None, Some(true))
        ]
    );
    assert!(results[0].content == "actual");
    assert!(results[1].segments() == [("before", false), ("actual", true), ("after", false)]);
    assert!(results[2].content.is_empty() && results[2].timestamp.is_none());
}

#[test]
fn codex_output_skips_speaker_prose_in_single_blocks_and_arrays() {
    let detail = archived(
        ".codex/sessions/rollout-output.jsonl",
        r#"{"type":"response_item","payload":{"type":"message","role":"user","content":"request","timestamp":1}}
{"type":"response_item","timestamp":900,"payload":{"type":"function_call_output","output":{"type":"text","role":"assistant","text":"excluded"}}}
{"type":"response_item","timestamp":901,"payload":{"type":"custom_tool_call_output","output":[{"type":"input_text","role":"user","text":"excluded"},{"role":"observer","type":"text","text":"excluded"}]}}
{"type":"response_item","timestamp":10,"payload":{"type":"function_call_output","name":"read","output":[{"type":"text","role":"assistant","text":"excluded"},{"type":"output_text","text":"actual"},{"type":"text","role":"system","text":"excluded"}]}}
{"type":"response_item","timestamp":20,"payload":{"type":"custom_tool_call_output","is_error":true,"output":{"type":"text","role":"user","text":"excluded"}}}"#,
        "request",
        20,
    );
    assert_eq!(
        (detail.total_messages, detail.page_tool_messages),
        (Some(3), 2)
    );
    let results = &detail.page.messages[1..];
    assert!(results[0].content == "actual" && results[0].tool_name.as_deref() == Some("read"));
    assert!(results[1].content.is_empty() && results[1].tool_error == Some(true));
}

#[test]
fn direct_empty_kimi_returns_count_just_like_explicit_empty_output() {
    let detail = archived(
        KIMI,
        r#"{"type":"turn.prompt","input":"request","timestamp":1}
{"message":{"type":"ToolResult","name":"read","timestamp":10,"return_value":""}}
{"type":"context.append_loop_event","event":{"type":"tool.result","name":"list","timestamp":20,"result":[]}}
{"message":{"type":"ToolResult","timestamp":30,"payload":{"return_value":{"output":""}}}}
{"message":{"type":"ToolResult","timestamp":40,"payload":{"result":""}}}
{"message":{"type":"ToolResult","timestamp":903,"payload":{"return_value":{"type":"text","text":""}}}}
{"message":{"type":"ToolResult","timestamp":900,"result":null}}
{"message":{"type":"ToolResult","timestamp":901,"return_value":[{"type":"tool_call","name":"excluded"},{"role":"analysis","text":"excluded"}]}}
{"message":{"type":"ToolResult","timestamp":902,"result":[null,{"type":"input_image","text":"excluded"}]}}"#,
        "request",
        40,
    );
    assert_eq!(
        (detail.total_messages, detail.page_tool_messages),
        (Some(5), 4)
    );
    let results = &detail.page.messages[1..];
    assert!(
        results
            .iter()
            .all(|m| m.role == "tool" && m.content.is_empty() && m.tool_error.is_none())
    );
    assert_eq!(
        results
            .iter()
            .map(|m| (m.tool_name.as_deref(), m.timestamp.unwrap().timestamp()))
            .collect::<Vec<_>>(),
        [
            (Some("read"), 10),
            (Some("list"), 20),
            (None, 30),
            (None, 40)
        ]
    );
}
