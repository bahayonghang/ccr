use super::*;

#[test]
fn independent_returns_keep_their_identity_across_kimi_output_fields() {
    let detail = result_selection::transcript(
        ".kimi/sessions/p/wire.jsonl",
        r#"{"message":{"type":"ToolResult","name":"read","output":{"type":"tool_result","text":"actual"},"content":{"type":"tool_result","name":"read","is_error":true}}}
{"type":"context.append_loop_event","event":{"type":"tool.result","name":"read","output":{"type":"tool_result","name":"read","is_error":true},"content":[{"type":"tool_result","text":"actual"}]}}
{"message":{"type":"ToolResult","name":"read","payload":{"return_value":{"output":{"content":{"role":"tool","text":"actual"}},"content":[{"type":"tool_result","name":"read","isError":true}]}}}}
{"message":{"type":"ToolResult","name":"read","output":{"type":"tool_result","text":"actual"},"content":{"type":"tool_result","name":"other","is_error":false}}}
{"message":{"type":"ToolResult","name":"read","output":"actual","content":{"type":"tool_result","name":"read","is_error":true}}}
{"message":{"type":"ToolResult","name":"read","output":{"type":"tool_result","name":"read","text":"actual"},"content":{"type":"tool_result","name":"read","is_error":true}}}
{"message":{"type":"ToolResult","name":"read","output":{"type":"tool_result","text":"actual","is_error":true}}}"#,
    );
    let messages = detail.page.messages;
    assert!(
        messages
            .iter()
            .all(|m| m.role == "tool" && m.content == "actual")
    );
    assert_eq!(
        messages
            .iter()
            .map(|m| (m.tool_name.as_deref(), m.tool_error))
            .collect::<Vec<_>>(),
        [
            (None, Some(true)),
            (None, Some(true)),
            (None, Some(true)),
            (Some("read"), None),
            (Some("read"), Some(true)),
            (Some("read"), Some(true)),
            (Some("read"), Some(true)),
        ]
    );
}
