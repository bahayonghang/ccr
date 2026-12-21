use super::*;

const PI: &str = ".pi/agent/sessions/p/events.jsonl";
const KIMI: &str = ".kimi/sessions/p/wire.jsonl";

pub(super) fn archived(
    file: &str,
    records: &str,
    title: &str,
    activity: i64,
) -> ccr_app::sessions::SessionDetail {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(tmp.path(), file, records);
    let report = refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!((report.total.errors, report.total.upserted), (0, 1));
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
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert_eq!(
        (
            search("excluded").len(),
            search(title).len(),
            row.title.as_deref() == Some(title)
        ),
        (0, 1, true)
    );
    assert_eq!(row.updated_at.timestamp(), activity);
    assert_eq!(
        row.indexed_counts(),
        Some((
            detail.total_messages.unwrap(),
            detail.page_tool_messages as u32
        ))
    );
    detail
}

#[test]
fn kimi_result_rejects_call_envelopes_without_losing_visible_siblings() {
    let detail = archived(
        KIMI,
        r#"{"type":"turn.prompt","timestamp":1,"input":"request"}
{"role":"tool_call","timestamp":900,"message":{"type":"ToolResult","name":"excluded","output":"excluded","is_error":true}}
{"type":"context.append_loop_event","role":"tool_use","event":{"type":"tool.result","timestamp":901,"output":"excluded"}}
{"message":{"type":"ToolResult","payload":{"type":"credentials","timestamp":902,"is_error":true},"result":{"output":"actual","timestamp":10}}}"#,
        "request",
        10,
    );
    assert_eq!(
        (detail.total_messages, detail.page_tool_messages),
        (Some(2), 1)
    );
    let m = &detail.page.messages[1];
    assert!(m.content == "actual" && m.tool_error.is_none() && m.tool_name.is_none());
}

#[test]
fn kimi_prompt_does_not_promote_call_input_to_a_speaker_or_tool_label() {
    let detail = archived(
        KIMI,
        r#"{"timestamp":900,"cwd":"/excluded-path","message":{"type":"TurnBegin","payload":{"user_input":{"type":"tool_call","name":"excluded"}}}}
{"timestamp":901,"message":{"type":"ContentPart","payload":{"type":"text","role":"tool","text":"excluded"}}}
{"timestamp":902,"message":{"type":"TurnBegin","payload":{"type":"tool","user_input":"excluded"}}}
{"type":"turn.prompt","input":"request","timestamp":10}"#,
        "request",
        10,
    );
    assert_eq!(
        (detail.total_messages, detail.page_tool_messages),
        (Some(1), 0)
    );
    assert!(detail.page.messages[0].content == "request");
}

#[test]
fn kimi_activity_uses_the_actual_part_not_the_discarded_payload() {
    let detail = archived(
        KIMI,
        r#"{"type":"turn.prompt","input":"request","timestamp":1}
{"type":"context.append_loop_event","event":{"type":"content.part","part":{"type":"text","text":"answer","timestamp":10},"payload":{"type":"tool_call","timestamp":900}}}
{"type":"context.append_loop_event","event":{"type":"content.part","part":{"type":"text","text":"more"},"payload":{"role":"assistant","timestamp":901}}}
{"type":"context.append_loop_event","event":{"type":"content.part","timestamp":5,"part":{"type":"text","text":"end","timestamp":902},"payload":{"type":"credentials"}}}"#,
        "request",
        10,
    );
    let messages = detail.page.messages;
    assert_eq!(
        messages
            .iter()
            .map(|m| m.timestamp.map(|t| t.timestamp()))
            .collect::<Vec<_>>(),
        [Some(1), Some(10), None, Some(5)]
    );
    assert!(
        messages
            .iter()
            .map(|m| m.content.as_str())
            .eq(["request", "answer", "more", "end"])
    );
    assert!(messages.iter().all(|m| m.tool_name.is_none()));
}

#[test]
fn kimi_calls_cannot_pose_as_prompts_or_content_parts() {
    let detail = archived(
        KIMI,
        r#"{"message":{"type":"TurnBegin","payload":{"type":"tool_call","name":"run","user_input":"excluded","timestamp":900}}}
{"message":{"type":"ContentPart","role":"tool_call","payload":{"type":"text","text":"excluded","timestamp":901}}}
{"type":"context.append_loop_event","event":{"type":"content.part","role":"function_call","timestamp":902,"part":{"type":"text","text":"excluded"}}}
{"type":"turn.prompt","role":"tool_use","timestamp":903,"input":"excluded"}
{"role":"tool_call","timestamp":904,"message":{"type":"TurnBegin","payload":{"user_input":"excluded"}}}
{"message":{"type":"TurnBegin","role":"tool_call","payload":{"user_input":"excluded","timestamp":905}}}
{"message":{"type":"TurnBegin","payload":{"user_input":"request","timestamp":10}}}
{"message":{"type":"ContentPart","payload":{"type":"text","text":"answer","timestamp":20}}}
{"message":{"type":"ToolCall","payload":{"function":{"name":"read"}}}}"#,
        "request",
        20,
    );
    let messages = detail.page.messages;
    assert_eq!(messages.len(), 3);
    assert!(messages[0].role == "user" && messages[0].content == "request");
    assert!(messages[1].role == "assistant" && messages[1].content == "answer");
    assert!(
        messages[2].role == "tool"
            && messages[2].content.is_empty()
            && messages[2].tool_name.as_deref() == Some("read")
    );
}

#[test]
fn inferred_user_cannot_name_a_selected_answer_or_tool_result() {
    let detail = archived(
        PI,
        r#"{"type":"user","title":"excluded-title","message":{"type":"assistant","content":"answer"}}
{"type":"user","title":"excluded-title","message":{"type":"tool_result","output":"actual"}}
{"type":"user","message":{"role":"user","timestamp":10,"content":"request"},"title":"confirmed"}"#,
        "confirmed",
        10,
    );
    assert!(
        detail
            .page
            .messages
            .iter()
            .map(|m| m.role.as_str())
            .eq(["assistant", "tool", "user"])
    );
}

#[test]
fn legacy_titles_require_the_selected_user_not_a_sibling_or_outer_role() {
    let pi = archived(
        PI,
        r#"{"type":"message","title":"excluded-title","message":{"role":"assistant","content":"reply"},"payload":{"role":"user","content":"excluded"}}
{"role":"user","title":"excluded-title","message":{"role":"assistant","content":"answer"}}
{"title":"excluded-title","message":{"role":"assistant","content":"third"},"payload":{"role":"user"}}
{"type":"message","message":{"role":"user","content":"request","timestamp":10},"payload":{"role":"credentials","timestamp":900}}"#,
        "request",
        10,
    );
    assert!(
        pi.page
            .messages
            .iter()
            .map(|m| m.content.as_str())
            .eq(["reply", "answer", "third", "request"])
    );
    let codex = archived(
        ".codex/sessions/rollout-events.jsonl",
        r#"{"type":"event_msg","title":"excluded-title","message":{"type":"user_message","role":"assistant","message":"reply"},"payload":{"role":"user"}}
{"type":"event_msg","title":"excluded-title","message":{"type":"user_message","role":"tool_call","message":"excluded"},"payload":{"role":"user"}}
{"type":"event_msg","title":"confirmed","message":{"type":"agent_message","role":"user","message":"request","timestamp":20},"payload":{"role":"assistant"}}"#,
        "confirmed",
        20,
    );
    assert!(
        codex
            .page
            .messages
            .iter()
            .map(|m| m.role.as_str())
            .eq(["assistant", "user"])
    );
}

#[test]
fn call_titles_and_directories_never_replace_a_request_or_session_name() {
    let mut events = vec![json!({"role":"user","timestamp":10,"content":"request"}).to_string()];
    for kind in [
        "tool_call",
        "tool_use",
        "toolCall",
        "ToolCall",
        "tool.call",
        "function_call",
        "custom_tool_call",
        "tool",
    ] {
        events.push(
            json!({"type":kind,"name":"run","title":"excluded-title","cwd":"/excluded-path"})
                .to_string(),
        );
    }
    events.push(
        json!({"type":"message","role":"user","title":"excluded-title",
        "message":{"role":"tool_call","name":"run"}})
        .to_string(),
    );
    let records = events.join("\n");
    for (prefix, expected) in [
        ("", "request"),
        (
            "{\"type\":\"session_info\",\"name\":\"confirmed\"}\n",
            "confirmed",
        ),
    ] {
        let detail = archived(PI, &format!("{prefix}{records}"), expected, 10);
        assert_eq!(detail.page_tool_messages, 9);
        assert!(detail.page.messages[1..].iter().all(|m| m.role == "tool"
            && m.content.is_empty()
            && m.tool_name.as_deref() == Some("run")));
    }
}

#[test]
fn codex_header_and_index_check_the_same_nested_markers_before_naming() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let mut names = Vec::new();
    for (id, marker) in [("header", "credentials"), ("index", "user"), ("ok", "user")] {
        let header = json!({"type":"session_meta","payload":{"id":id},
            "message":{"message":{"payload":{"role":marker}}}});
        let name = if id == "ok" { "confirmed" } else { "excluded" };
        let kind = if id == "index" { "analysis" } else { "message" };
        names.push(
            json!({"id":id,"thread_name":name,"message":{"message":{"type":kind}}}).to_string(),
        );
        write(
            tmp.path(),
            &format!(".codex/sessions/{id}.jsonl"),
            &format!("{header}\n{}", r#"{"role":"user","content":"request"}"#),
        );
    }
    write(tmp.path(), ".codex/session_index.jsonl", &names.join("\n"));
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 3);
    for row in rows {
        let expected = if row.session_id == "ok" {
            "confirmed"
        } else {
            "request"
        };
        assert!(row.title.as_deref() == Some(expected));
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert!(detail.page.messages[0].content == "request");
    }
}

#[test]
fn nested_private_message_cannot_supply_search_metadata() {
    for marker in ["role", "type"] {
        let hidden = json!({"type":"message","role":"user","title":"excluded-title",
            "cwd":"/excluded-path","timestamp":900,"message":{"type":"message",
            "message":{(marker):"credentials","content":"excluded"}}});
        let detail = archived(
            PI,
            &format!(
                "{hidden}\n{}",
                r#"{"role":"user","content":"request","timestamp":10}"#
            ),
            "request",
            10,
        );
        assert_eq!(detail.total_messages, Some(1));
        assert!(detail.page.messages[0].content == "request");
    }
}
