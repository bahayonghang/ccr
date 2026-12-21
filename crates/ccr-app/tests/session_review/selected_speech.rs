use super::{selected_visibility::archived, *};

const KIMI: &str = ".kimi/sessions/p/wire.jsonl";

#[test]
fn top_level_call_only_turn_cannot_supply_activity_or_directory() {
    let detail = archived(
        KIMI,
        r#"{"type":"TurnBegin","content":[{"type":"tool_call","name":"run"}],"timestamp":901,"cwd":"/excluded-call"}
{"type":"TurnBegin","message":{"role":"function_call","name":"read"},"timestamp":902,"cwd":"/excluded-nested"}
{"type":"TurnBegin","role":"tool_call","name":"read","content":"excluded","timestamp":903}
{"type":"TurnBegin","content":[{"role":"tool_call","name":"run"},"request"],"timestamp":10}
{"type":"TurnBegin","content":{"type":"tool_result","output":"ok"}}"#,
        "request",
        10,
    );
    assert_eq!(
        (detail.total_messages, detail.page_tool_messages),
        (Some(2), 2)
    );
    let messages = detail.page.messages;
    assert!(messages[0].role == "user" && messages[0].content == "request");
    assert_eq!(messages[0].tool_name.as_deref(), Some("run"));
    assert!(messages[1].role == "tool" && messages[1].content == "ok");
}

#[test]
fn attached_title_requires_user_speech_even_with_an_explicit_outer_user() {
    for (path, event) in [
        (KIMI, json!({"type":"turn.prompt"})),
        (KIMI, json!({"type":"turn.steer"})),
        (KIMI, json!({"type":"TurnBegin"})),
        (KIMI, json!({"message":{"type":"TurnBegin"}})),
        (
            ".pi/agent/sessions/p/events.jsonl",
            json!({"type":"message"}),
        ),
    ] {
        let record = |role, title, text| {
            let mut value = event.clone();
            value["role"] = json!("user");
            value["title"] = json!(title);
            value["timestamp"] = json!(10);
            let speech = json!({"role":role,"content":text});
            if value["message"].is_object() {
                value["message"]["payload"] = json!({"user_input":speech});
            } else if matches!(value["type"].as_str(), Some("turn.prompt" | "turn.steer")) {
                value["input"] = speech;
            } else {
                value["content"] = speech;
            }
            value
        };
        let answer = record("assistant", "excluded-title", "answer");
        let question = record("user", "confirmed", "request");
        let detail = archived(path, &format!("{answer}\n{question}"), "confirmed", 10);
        let messages = detail.page.messages;
        assert_eq!(messages.len(), 2);
        assert!(messages.iter().all(|m| m.role == "user"));
        assert!(messages[0].content == "answer" && messages[0].request_title.is_none());
        assert!(messages[1].content == "request");
    }
}

#[test]
fn speaker_and_first_request_are_independent_of_the_display_budget() {
    let full = "a".repeat(256 * 1024);
    let content = json!([
        {"type":"message","role":"assistant","text":full},
        {"type":"reasoning","role":"user","text":"excluded-private"},
        {"type":"tool_result","output":"excluded-output"},
        {"role":"user","text":"<INSTRUCTIONS>"},
        {"role":"assistant","text":"excluded-answer"},
        {"role":"user","text":"excluded-template\n</INSTRUCTIONS>\n首问"}
    ]);
    for (file, first) in [
        (
            ".pi/agent/sessions/p/events.jsonl",
            json!({"type":"user","content":content}),
        ),
        (
            ".codex/sessions/rollout.jsonl",
            json!({"type":"user","content":content}),
        ),
        (KIMI, json!({"type":"turn.prompt","input":content})),
    ] {
        let mut mixed = first;
        mixed["timestamp"] = json!(10);
        let later = json!({"role":"user","content":"later"});
        let detail = archived(file, &format!("{mixed}\n{later}"), "首问", 10);
        assert_eq!(
            (detail.total_messages, detail.page_tool_messages),
            (Some(2), 1)
        );
        let m = &detail.page.messages[0];
        assert!(m.clipped && m.content == full && m.role == "user");
        assert_eq!(m.request_title.as_deref(), Some("首问"));
        assert!(!serde_json::to_string(m).unwrap().contains("首问"));
    }
}

#[test]
fn only_real_speakers_beyond_the_cap_change_role_counts() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let record = |tail| {
        json!({"type":"user","content":[
            {"role":"assistant","text":"a".repeat(256 * 1024 - 1)},tail
        ]})
    };
    let lines = [
        record(json!({"role":"user","text":"首问"})),
        record(json!({"role":"user","text":"  "})),
        record(json!({"role":"user","type":"analysis","text":"excluded"})),
    ];
    write(
        tmp.path(),
        KIMI,
        &lines.map(|line| line.to_string()).join("\n"),
    );
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .upserted,
        1
    );
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    assert_eq!(
        (row.user_message_count, row.assistant_message_count),
        (1, 2)
    );
    assert_eq!(row.title.as_deref(), Some("首问"));
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert!(detail.page.messages.iter().map(|m| m.role.as_str()).eq([
        "user",
        "assistant",
        "assistant"
    ]));
}

#[test]
fn long_single_leaf_is_checked_for_startup_context_before_clipping() {
    let text = format!(
        "<INSTRUCTIONS>{}</INSTRUCTIONS>\n首问",
        "a".repeat(256 * 1024)
    );
    for (file, first) in [
        (
            KIMI,
            json!({"message":{"type":"ContentPart","payload":{"role":"user","type":"text","text":text}}}),
        ),
        (
            ".pi/agent/sessions/p/events.jsonl",
            json!({"type":"user","content":text}),
        ),
        (
            ".codex/sessions/rollout.jsonl",
            json!({"type":"event_msg","payload":{"type":"user_message","message":text}}),
        ),
    ] {
        let mut first = first;
        first["timestamp"] = json!(10);
        let detail = archived(file, &first.to_string(), "首问", 10);
        let m = &detail.page.messages[0];
        assert!(m.clipped && m.content == text[..256 * 1024] && m.role == "user");
        assert_eq!(m.request_title.as_deref(), Some("首问"));
        assert!(!serde_json::to_string(m).unwrap().contains("首问"));
    }
}

#[test]
fn top_level_turn_is_speech_not_a_rename() {
    let detail = archived(
        KIMI,
        r#"{"type":"session_info","name":"confirmed"}
{"type":"TurnBegin","content":"request","timestamp":10,"title":"excluded-title"}"#,
        "confirmed",
        10,
    );
    let m = &detail.page.messages[0];
    assert!(m.role == "user" && m.content == "request");
}
