use super::selected_visibility::archived;

#[test]
fn transparent_empty_arrays_prove_a_return_without_contributing_a_line_or_owner() {
    let detail = archived(
        ".pi/agent/sessions/p/events.jsonl",
        r#"{"role":"user","content":"request","timestamp":1}
{"role":"tool","timestamp":900,"output":{"content":null}}
{"role":"tool","timestamp":901,"output":{"content":[{"type":"reasoning","content":[]},{"type":"tool_call","output":[]},{"type":"text","text":null}]}}
{"role":"tool","timestamp":902,"output":{"content":[{"role":"assistant","content":[]}]}}
{"role":"tool","timestamp":10,"output":{"content":""}}
{"role":"tool","timestamp":20,"output":[{"content":[]},"first",{"output":""},"last",{"content":[]}]}
{"role":"tool","timestamp":30,"output":{"content":[],"name":"excluded","timestamp":903},"content":{"type":"tool_result","name":"read","text":"selected"}}
{"role":"tool","timestamp":40,"name":"run","output":{"content":{"output":[],"timestamp":904,"name":"excluded"}}}
{"role":"tool","timestamp":50,"output":{"content":[],"timestamp":905,"name":"excluded","isError":true}}"#,
        "request",
        50,
    );
    assert_eq!(
        (detail.total_messages, detail.page_tool_messages),
        (Some(6), 5)
    );
    let messages = &detail.page.messages;
    assert_eq!(messages.len(), 6);
    for (m, (body, name, time)) in messages[1..].iter().zip([
        ("", None, 10),
        ("first\n\nlast", None, 20),
        ("selected", Some("read"), 30),
        ("", Some("run"), 40),
        ("", None, 50),
    ]) {
        assert!(m.role == "tool" && m.content == body && !m.clipped);
        assert_eq!((m.tool_name.as_deref(), m.tool_error), (name, None));
        assert_eq!(m.timestamp.unwrap().timestamp(), time);
    }
}
