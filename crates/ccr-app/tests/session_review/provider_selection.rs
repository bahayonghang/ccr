use super::{selected_visibility::archived, *};

const PI: &str = ".pi/agent/sessions/p/events.jsonl";
const KIMI: &str = ".kimi/sessions/p/wire.jsonl";

#[test]
fn kimi_call_only_input_is_not_a_turn_but_real_calls_and_mixed_speech_survive() {
    let detail = archived(
        KIMI,
        r#"{"type":"turn.prompt","timestamp":900,"cwd":"/excluded-path","input":[{"type":"tool_call","name":"run","text":"excluded"}]}
{"message":{"type":"TurnBegin","timestamp":901,"payload":{"user_input":[{"role":"tool_call","name":"run"}," "]}}}
{"type":"turn.steer","timestamp":10,"input":[{"type":"tool_call","name":"read"},"request"]}
{"message":{"type":"ToolCall","timestamp":20,"payload":{"function":{"name":"run"}}}}
{"type":"context.append_loop_event","event":{"type":"tool.call","timestamp":30,"name":"write"}}"#,
        "request",
        30,
    );
    assert_eq!(
        (detail.total_messages, detail.page_tool_messages),
        (Some(3), 3)
    );
    let messages = detail.page.messages;
    assert!(messages[0].role == "user" && messages[0].content == "request");
    assert!(
        messages[1..]
            .iter()
            .all(|m| m.role == "tool" && m.content.is_empty() && m.tool_error.is_none())
    );
    assert!(messages.iter().map(|m| m.tool_name.as_deref()).eq([
        Some("read"),
        Some("run"),
        Some("write")
    ]));
}

#[test]
fn kimi_tool_envelopes_cannot_introduce_speech() {
    let detail = archived(
        KIMI,
        r#"{"type":"tool","timestamp":900,"message":{"type":"TurnBegin","payload":{"user_input":"excluded"}}}
{"type":"tool","timestamp":901,"message":{"type":"ContentPart","payload":{"type":"text","text":"excluded"}}}
{"message":{"type":"TurnBegin","payload":{"timestamp":10,"user_input":"request"}}}"#,
        "request",
        10,
    );
    assert_eq!(detail.total_messages, Some(1));
    assert!(detail.page.messages[0].content == "request");
}

#[test]
fn inferred_speakers_cannot_rename_the_session() {
    for (prefix, title) in [
        ("", "request"),
        (
            "{\"type\":\"session_info\",\"name\":\"confirmed\"}\n",
            "confirmed",
        ),
    ] {
        let detail = archived(
            PI,
            &format!(
                r#"{prefix}{{"role":"user","content":"request"}}
{{"type":"system","title":"excluded-system","content":"notice"}}
{{"type":"agent_message","title":"excluded-answer","content":"reply","timestamp":10}}"#
            ),
            title,
            10,
        );
        assert!(detail.page.messages.iter().map(|m| m.role.as_str()).eq([
            "user",
            "system",
            "assistant"
        ]));
    }
}

#[test]
fn mixed_message_text_preserves_speaker_order_and_request() {
    let detail = archived(
        PI,
        r#"{"role":"assistant","timestamp":10,"content":[{"type":"message","role":"assistant","text":"reply"},{"type":"message","role":"analysis","text":"excluded"},{"type":"tool_result","output":"actual"},{"type":"message","role":"user","text":"首问"}]}
{"role":"user","content":"later"}"#,
        "首问",
        10,
    );
    assert_eq!(
        (detail.total_messages, detail.page_tool_messages),
        (Some(2), 1)
    );
    let m = &detail.page.messages[0];
    assert!(
        m.role == "assistant"
            && m.segments() == [("reply", false), ("actual", true), ("首问", false)]
    );
}

#[test]
fn provider_selects_the_same_branch_for_search_speech_and_activity() {
    for (file, selected, discarded) in [(PI, "message", "input"), (KIMI, "input", "message")] {
        let record = |title, cwd, time, role, other| {
            json!({"type":"turn.prompt", "role":"user", "title":title, "cwd":cwd,
                "timestamp":time, (selected):{"role":role,"content":"request"},
                (discarded):{"role":other,"content":"excluded"}})
        };
        let hidden = record(
            "excluded-title",
            "/excluded-path",
            900,
            "credentials",
            "user",
        );
        let visible = record("confirmed", "/visible-path", 10, "user", "analysis");
        let tmp = tempfile::tempdir().unwrap();
        let (pool, registry) = isolated(tmp.path());
        write(tmp.path(), file, &format!("{hidden}\n{visible}"));
        assert_eq!(
            refresh_archive_with_registry(&pool, &registry)
                .unwrap()
                .total
                .upserted,
            1
        );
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
        assert_eq!(
            [
                "excluded-title",
                "excluded-path",
                "confirmed",
                "visible-path"
            ]
            .map(|q| search(q).len()),
            [0, 0, 1, 1]
        );
        assert_eq!(
            (row.indexed_counts(), row.updated_at.timestamp()),
            (Some((1, 0)), 10)
        );
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert_eq!(detail.total_messages, Some(1));
        let m = &detail.page.messages[0];
        assert!(m.role == "user" && m.content == "request");
        assert_eq!(m.timestamp.unwrap().timestamp(), 10);
    }
}
