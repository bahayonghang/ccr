use super::*;

const PI: &str = ".pi/agent/sessions/p/events.jsonl";

#[test]
fn null_payload_keeps_the_speakers_mixed_body_and_activity() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        PI,
        r#"{"type":"user","timestamp":10,"content":"request"}
{"type":"message","message":{"role":"system","content":["notice",{"type":"tool_result","text":"actual"}],"payload":null}}
{"type":"message","message":{"role":"assistant","timestamp":30,"content":["answer",{"type":"tool_result","text":"actual","is_error":true}],"payload":null}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert_eq!(
        (
            row.indexed_counts(),
            row.updated_at.timestamp(),
            detail.total_messages
        ),
        (Some((3, 2)), 30, Some(3))
    );
    let messages = &detail.page.messages;
    assert_eq!(messages[1].role, "system");
    assert!(messages[1].segments() == [("notice", false), ("actual", true)]);
    assert_eq!(messages[2].role, "assistant");
    assert!(messages[2].segments() == [("answer", false), ("actual", true)]);
    assert_eq!(messages[2].tool_error, Some(true));
}

#[test]
fn the_selected_messages_speaker_owns_its_prose_not_the_outer_sender() {
    let detail = result_selection::transcript(
        PI,
        r#"{"role":"user","message":{"type":"message","role":"assistant","content":["answer",{"type":"tool_result","text":"actual"}]}}
{"role":"assistant","payload":{"role":"user","content":"request"}}"#,
    );
    let messages = detail.page.messages;
    assert_eq!(
        messages.iter().map(|m| m.role.as_str()).collect::<Vec<_>>(),
        ["assistant", "user"]
    );
    assert!(messages[0].segments() == [("answer", false), ("actual", true)]);
    assert!(messages[1].content == "request");
}

#[test]
fn mixed_content_uses_only_the_users_own_prose_for_search() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        PI,
        r#"{"type":"user","content":[{"type":"message","role":"assistant","content":["答复",{"type":"tool_result","text":"actual","is_error":true}]}]}
{"type":"user","content":{"type":"message","role":"system","content":["notice",{"type":"tool_result","text":"actual"}]}}
{"role":"user","content":[{"type":"message","role":"observer","content":["note",{"type":"tool_result","text":"actual"}]},{"type":"text","text":"真实请求"}]}
{"role":"user","content":"later"}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let hits = |query: &str| {
        list_sessions(
            &pool,
            SessionListRequest {
                query: Some(query.into()),
                ..Default::default()
            },
        )
        .unwrap()
        .items
        .len()
    };
    assert_eq!(
        ["答复", "notice", "note", "actual", "真实请求", "later"].map(hits),
        [0, 0, 0, 0, 1, 0]
    );
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    assert!(row.title.as_deref() == Some("真实请求"));
    assert_eq!(row.indexed_counts(), Some((4, 3)));
    let messages = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None)
        .unwrap()
        .page
        .messages;
    assert_eq!(messages[0].role, "assistant");
    assert!(messages[0].segments() == [("答复", false), ("actual", true)]);
    assert_eq!(messages[0].tool_error, Some(true));
    assert_eq!(messages[1].role, "system");
    assert!(messages[1].segments() == [("notice", false), ("actual", true)]);
    assert_eq!(messages[2].role, "user");
    assert_eq!(messages[2].ordinal, 2);
    assert!(messages[2].segments() == [("note", false), ("actual", true), ("真实请求", false)]);
    assert!(messages[2].tool_name.is_none() && messages[2].tool_error.is_none());
    assert!(messages[2].content == "note\nactual\n真实请求");
    let wire = serde_json::to_value(&messages[2]).unwrap();
    assert!(wire["content"] == messages[2].content && wire.get("request_title").is_none());
}

#[test]
fn codex_calls_neither_hide_events_nor_publish_arguments_as_output() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".codex/sessions/rollout-nested.jsonl",
        r#"{"type":"event_msg","timestamp":10,"payload":{"type":"user_message","message":"request"}}
{"type":"response_item","timestamp":900,"payload":{"type":"message","role":"assistant","message":{"type":"function_call","name":"read"}}}
{"type":"response_item","timestamp":901,"message":{"type":"function_call_output","role":"tool_call","output":"arguments","is_error":true}}
{"type":"response_item","timestamp":902,"payload":{"type":"message","role":"assistant","content":[{"type":"custom_tool_call","name":"run","text":"arguments"}]}}
{"type":"response_item","timestamp":903,"payload":{"type":"message","role":"assistant","payload":{"role":"tool_use","name":"run","output":"arguments"}}}
{"type":"response_item","timestamp":904,"role":"tool_call","payload":{"type":"custom_tool_call_output","output":"arguments"}}
{"type":"event_msg","timestamp":905,"payload":{"type":"agent_message","role":"tool_call","message":"arguments"}}
{"type":"response_item","timestamp":20,"payload":{"type":"function_call_output","name":"read","output":"actual","is_error":false}}
{"type":"event_msg","timestamp":30,"payload":{"type":"agent_message","message":"answer"}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert_eq!(
        detail
            .page
            .messages
            .iter()
            .map(|m| (m.role.as_str(), m.content == "arguments", m.tool_error))
            .collect::<Vec<_>>(),
        [
            ("user", false, None),
            ("tool", false, Some(false)),
            ("assistant", false, None)
        ]
    );
    let page = |before| {
        get_detail_with_registry(&pool, &registry, &row.archive_id, before, Some(2))
            .unwrap()
            .page
    };
    let last = page(None);
    assert_eq!(
        (
            row.indexed_counts(),
            row.updated_at.timestamp(),
            last.next_before
        ),
        (Some((3, 1)), 30, Some(1))
    );
    assert!(row.title.as_deref() == Some("request"));
    let first = page(last.next_before);
    assert!(first.messages[0].role == "user" && first.messages[0].content == "request");
    let result = &last.messages[0];
    assert!(result.role == "tool" && result.content == "actual");
    assert_eq!(
        (result.tool_name.as_deref(), result.tool_error),
        (Some("read"), Some(false))
    );
    assert!(last.messages[1].role == "assistant" && last.messages[1].content == "answer");
}

#[test]
fn standalone_calls_have_one_tool_identity_even_without_a_name() {
    let detail = result_selection::transcript(
        PI,
        r#"{"type":"tool_call","role":"toolResult","timestamp":10}
{"type":"tool_call","role":"tool_result","timestamp":20,"is_error":true}
{"role":"tool_call","timestamp":30,"text":"arguments"}
{"type":"message","role":"assistant","message":{"type":"tool_call","name":"run","timestamp":40,"output":"arguments"}}
{"role":"assistant","content":["answer",{"type":"tool_use","name":"run"}]}"#,
    );
    let messages = detail.page.messages;
    assert_eq!(
        messages
            .iter()
            .map(|m| (
                m.role.as_str(),
                m.tool_name.as_deref(),
                m.timestamp.map(|t| t.timestamp())
            ))
            .collect::<Vec<_>>(),
        [
            ("tool", None, Some(10)),
            ("tool", None, Some(20)),
            ("tool", None, Some(30)),
            ("tool", Some("run"), Some(40)),
            ("assistant", Some("run"), None),
        ]
    );
    assert_eq!(detail.page_tool_messages, 5);
    assert!(
        messages[..4]
            .iter()
            .all(|m| m.content.is_empty() && m.tool_error.is_none())
    );
    assert!(messages[4].content == "answer");
}

#[test]
fn kimi_result_wrappers_cannot_use_a_speakers_error_or_clock() {
    let messages = result_selection::transcript(
        ".kimi/sessions/p/wire.jsonl",
        r#"{"message":{"type":"ToolResult","payload":{"role":"assistant","name":"Alice","timestamp":900,"is_error":true}}}
{"type":"context.append_loop_event","event":{"type":"tool.result","result":{"role":"system","name":"Alice","timestamp":901,"is_error":true},"return_value":{"name":"read","timestamp":10,"output":"actual"}}}"#,
    ).page.messages;
    assert_eq!(messages.len(), 1);
    let result = &messages[0];
    assert_eq!(
        (result.tool_name.as_deref(), result.tool_error),
        (Some("read"), None)
    );
    assert!(result.content == "actual");
    assert_eq!(result.timestamp.unwrap().timestamp(), 10);
}

#[test]
fn typed_text_is_not_a_speaker_and_a_named_speaker_is_not_a_function() {
    let messages = result_selection::transcript(
        PI,
        r#"{"role":"tool","message":{"type":"text","text":"actual"}}
{"type":"tool_call","function":{"role":"assistant","name":"Alice"}}
{"type":"tool_call","function":{"type":"function","name":"run"}}
{"type":"text","text":"answer"}"#,
    )
    .page
    .messages;
    assert_eq!(
        messages
            .iter()
            .map(|m| (m.role.as_str(), m.tool_name.as_deref()))
            .collect::<Vec<_>>(),
        [
            ("tool", None),
            ("tool", None),
            ("tool", Some("run")),
            ("assistant", None)
        ]
    );
    assert!(messages[0].content == "actual" && messages[3].content == "answer");
}

#[test]
fn speakers_cannot_supply_a_return_or_name_and_date_a_call() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        PI,
        r#"{"role":"tool","message":{"type":"assistant","role":"assistant","name":"Alice","is_error":true,"timestamp":900}}
{"role":"tool","payload":{"type":"message","role":"observer","name":"Alice","is_error":true,"timestamp":901}}
{"type":"tool_result","name":"read","message":{"type":"assistant","name":"Alice","is_error":true,"timestamp":902}}
{"type":"tool_call","role":"tool","message":{"role":"assistant","name":"Alice"}}
{"type":"tool_call","payload":{"type":"message","role":"system","name":"Alice","timestamp":903}}
{"type":"tool_call","payload":{"type":"message","name":"run","timestamp":10}}
{"role":"tool","message":{"type":"message","name":"run","output":"actual","is_error":true,"timestamp":20}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    let messages = detail.page.messages;
    assert_eq!(
        messages
            .iter()
            .map(|m| (
                m.tool_name.as_deref(),
                m.tool_error,
                m.timestamp.map(|t| t.timestamp())
            ))
            .collect::<Vec<_>>(),
        [
            (Some("read"), None, None),
            (None, None, None),
            (None, None, None),
            (Some("run"), None, Some(10)),
            (Some("run"), Some(true), Some(20)),
        ]
    );
    assert!(messages.iter().all(|m| m.role == "tool"));
    assert!(messages[..4].iter().all(|m| m.content.is_empty()));
    assert!(messages[4].content == "actual");
    assert_eq!(
        (row.indexed_counts(), row.updated_at.timestamp()),
        (Some((5, 5)), 20)
    );
}
