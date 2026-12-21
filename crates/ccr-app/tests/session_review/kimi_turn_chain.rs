use super::selected_visibility::archived;

#[test]
fn top_level_turn_owns_the_message_chain_before_wire_dispatch() {
    let detail = archived(
        ".kimi/sessions/p/wire.jsonl",
        r#"{"type":"TurnBegin","message":{"type":"ToolCall","name":"run"},"timestamp":900,"cwd":"/excluded-call","payload":{"content":"excluded"}}
{"type":"TurnBegin","message":{"type":"message","payload":{"type":"ToolCall","name":"run","timestamp":901}}}
{"type":"TurnBegin","message":{"role":"reasoning","text":"excluded"},"timestamp":902,"title":"excluded"}
{"message":{"type":"ToolCall","name":"run","timestamp":10}}
{"type":"TurnBegin","message":{"content":[{"type":"ToolCall","name":"read"},{"type":"text","text":"request"}],"timestamp":20},"payload":{"type":"credentials","timestamp":903}}
{"type":"TurnBegin","timestamp":30,"payload":{"timestamp":904,"content":{"type":"tool_result","output":"done"}}}"#,
        "request",
        30,
    );
    assert_eq!(
        (detail.total_messages, detail.page_tool_messages),
        (Some(3), 3)
    );
    let messages = detail.page.messages;
    assert_eq!(messages.len(), 3);
    for (m, (role, body, name, time)) in messages.iter().zip([
        ("tool", "", Some("run"), 10),
        ("user", "request", Some("read"), 20),
        ("tool", "done", None, 30),
    ]) {
        assert!(m.role == role && m.content == body);
        assert_eq!(m.tool_name.as_deref(), name);
        assert_eq!(m.timestamp.unwrap().timestamp(), time);
    }
}
