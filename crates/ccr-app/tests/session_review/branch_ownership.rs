use super::*;

#[test]
fn supported_tool_message_wrappers_remain_visible_but_image_blocks_do_not() {
    let detail = result_selection::transcript(
        ".pi/agent/sessions/p/events.jsonl",
        r#"{"role":"assistant","content":[{"type":"message","role":"tool","name":"read","output":"actual"},{"type":"input_image","role":"tool","name":"ignored","output":"hidden"}]}"#,
    );
    let messages = detail.page.messages;
    assert_eq!(messages.len(), 1);
    assert!(messages[0].content == "actual" && messages[0].tool_name.as_deref() == Some("read"));
}

#[test]
fn kimi_fallback_errors_keep_their_own_envelopes_not_empty_descendants() {
    let detail = result_selection::transcript(
        ".kimi/sessions/p/wire.jsonl",
        r#"{"message":{"type":"ToolResult","name":"read","output":"actual","result":{"name":"read","is_error":true,"content":{"role":"tool","name":"ignored","text":""}}}}
{"message":{"type":"ToolResult","name":"read","output":"actual","result":{"name":"read","return_value":{"is_error":true}}}}
{"message":{"type":"ToolResult","name":"read","output":"actual","result":{"name":"other","return_value":{"is_error":true}}}}"#,
    );
    let messages = detail.page.messages;
    assert!(
        messages
            .iter()
            .all(|m| m.content == "actual" && m.tool_error == Some(true))
    );
    assert_eq!(
        messages
            .iter()
            .map(|m| m.tool_name.as_deref())
            .collect::<Vec<_>>(),
        [Some("read"), Some("read"), None]
    );
}

#[test]
fn kimi_rejected_layers_cannot_override_visible_errors() {
    let detail = result_selection::transcript(
        ".kimi/sessions/p/wire.jsonl",
        r#"{"message":{"type":"ToolResult","payload":{"name":"read","output":"actual","result":{"type":"input_image","role":"tool","name":"ignored","is_error":true,"timestamp":900,"text":"hidden"}}}}
{"message":{"type":"ToolResult","payload":{"name":"read","output":"actual","result":{"name":"read","is_error":true,"timestamp":901}}}}
{"type":"context.append_loop_event","event":{"type":"tool.result","name":"read","is_error":true,"result":{"role":"tool","name":"ignored","timestamp":902,"output":null}}}
{"message":{"type":"ToolResult","payload":{"name":"read","result":{"output":{"role":"tool","name":"ignored","text":""},"content":{"type":"tool_result","name":"read","is_error":true},"text":"actual"}}}}"#,
    );
    let messages = detail.page.messages;
    assert_eq!(
        messages
            .iter()
            .map(|m| (
                m.tool_name.as_deref(),
                m.tool_error,
                m.timestamp.map(|t| t.timestamp()),
                m.content.len()
            ))
            .collect::<Vec<_>>(),
        [
            (Some("read"), None, None, 6),
            (Some("read"), Some(true), None, 6),
            (Some("read"), Some(true), None, 0),
            (Some("read"), Some(true), None, 6),
        ]
    );
}

#[test]
fn kimi_result_created_clock_survives_without_a_timestamp() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".kimi-code/sessions/project/session/agents/main/wire.jsonl",
        r#"{"type":"turn.prompt","timestamp":100,"input":"task"}
{"type":"context.append_loop_event","time":{"created":200},"event":{"type":"tool.result","output":"actual"}}
{"message":{"type":"ToolResult","time":{"created":180},"payload":{"output":"actual"}}}
{"time":{"created":800},"message":{"type":"ToolResult","timestamp":190,"payload":{"output":"actual","timestamp":900}}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert_eq!(
        detail
            .page
            .messages
            .iter()
            .map(|m| m.timestamp.map(|t| t.timestamp()))
            .collect::<Vec<_>>(),
        [Some(100), Some(200), Some(180), Some(190)]
    );
    assert_eq!(row.updated_at.timestamp(), 200);
}

#[test]
fn kimi_results_use_only_the_selected_branch_and_its_ancestors() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".kimi/sessions/p/wire.jsonl",
        r#"{"type":"context.append_loop_event","event":{"type":"tool.result","output":"actual","result":{"type":"input_image","timestamp":900}}}
{"message":{"type":"ToolResult","payload":{"name":"read","result":{"role":"tool","name":"ignored","output":null,"timestamp":901},"return_value":{"output":"actual","timestamp":100}}}}
{"message":{"type":"ToolResult","payload":{"name":"read","return_value":{"output":"actual","timestamp":101}},"result":{"role":"tool","name":"ignored","output":null,"timestamp":902}}}
{"message":{"type":"ToolResult","payload":{"name":"read","timestamp":102,"result":{"return_value":{"output":"actual","timestamp":103}}}}}
{"message":{"type":"ToolResult","payload":{"name":"ignored","timestamp":903,"output":"alternative"},"result":{"return_value":{"output":"actual","timestamp":104}}}}
{"type":"context.append_loop_event","event":{"type":"tool.result","name":"read","result":{"name":"ignored","timestamp":904,"text":""},"output":"actual"}}
{"message":{"type":"ToolResult","payload":{"name":"read","return_value":{"output":"actual","timestamp":105}},"result":{"type":"tool_call","name":"ignored","timestamp":905,"is_error":true}}}
{"message":{"type":"ToolResult","payload":{"name":"read","return_value":{"output":"actual","timestamp":106}},"result":{"role":"analysis","name":"ignored","timestamp":906,"is_error":true}}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert_eq!(row.indexed_counts(), Some((8, 8)));
    assert!(
        detail
            .page
            .messages
            .iter()
            .all(|m| m.content == "actual" && m.tool_error.is_none())
    );
    assert_eq!(
        detail
            .page
            .messages
            .iter()
            .map(|m| (m.tool_name.as_deref(), m.timestamp.map(|t| t.timestamp())))
            .collect::<Vec<_>>(),
        [
            (None, None),
            (Some("read"), Some(100)),
            (Some("read"), Some(101)),
            (Some("read"), Some(102)),
            (None, Some(104)),
            (Some("read"), None),
            (Some("read"), Some(105)),
            (Some("read"), Some(106)),
        ]
    );
    assert_eq!(row.updated_at.timestamp(), 106);
}

#[test]
fn only_proven_inner_results_can_override_an_outer_error_owner() {
    let detail = result_selection::transcript(
        ".pi/agent/sessions/p/events.jsonl",
        r#"{"type":"tool_result","name":"read","is_error":true,"payload":{"name":"ignored","output":null}}
{"role":"tool","toolName":"read","isError":true,"message":{"role":"tool","name":"ignored"}}
{"type":"tool_result","is_error":true,"payload":{"name":"ignored"}}
{"type":"tool_result","role":"assistant","name":"read","is_error":true,"payload":{"name":"ignored"}}
{"type":"tool_result","name":"read","is_error":true,"payload":{"name":"write","output":"actual"}}"#,
    );
    let messages = detail.page.messages;
    assert!(messages.iter().all(|m| m.tool_error == Some(true)));
    assert_eq!(
        messages
            .iter()
            .map(|m| (m.tool_name.as_deref(), m.content.len()))
            .collect::<Vec<_>>(),
        [
            (Some("read"), 0),
            (Some("read"), 0),
            (None, 0),
            (Some("read"), 0),
            (Some("write"), 6)
        ]
    );
}

#[test]
fn discarded_empty_fields_do_not_own_a_later_error() {
    let detail = result_selection::transcript(
        ".pi/agent/sessions/p/events.jsonl",
        r#"{"role":"tool","toolName":"read","output":{"role":"tool","name":"ignored","text":""},"content":{"type":"tool_result","name":"read","is_error":true},"text":"actual"}
{"role":"tool","toolName":"read","output":{"type":"tool_result","name":"read","is_error":true},"content":{"role":"tool","name":"ignored","text":"","is_error":false},"text":"actual"}
{"role":"tool","toolName":"read","output":[{"type":"tool_result","name":"ignored"},{"type":"tool_result","name":"read","is_error":true}],"text":"actual"}
{"role":"tool","toolName":"read","output":{"role":"tool","name":"ignored","text":""},"content":{"type":"tool_result","name":"other","is_error":true},"text":"actual"}"#,
    );
    let messages = detail.page.messages;
    assert!(
        messages
            .iter()
            .all(|m| m.content == "actual" && m.tool_error == Some(true))
    );
    assert_eq!(
        messages
            .iter()
            .map(|m| m.tool_name.as_deref())
            .collect::<Vec<_>>(),
        [Some("read"), Some("read"), Some("read"), None]
    );
}
