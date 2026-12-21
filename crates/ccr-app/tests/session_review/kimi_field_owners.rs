use super::*;

#[test]
fn separate_anonymous_results_in_one_array_cannot_share_a_wrapper_name() {
    let detail = result_selection::transcript(
        ".kimi/sessions/p/wire.jsonl",
        r#"{"message":{"type":"ToolResult","name":"read","output":[{"type":"tool_result","text":"actual"},{"type":"tool_result","is_error":true}]}}
{"type":"context.append_loop_event","event":{"type":"tool.result","name":"read","return_value":[{"type":"tool_result","isError":true},{"type":"tool_result","text":"actual"}]}}
{"message":{"type":"ToolResult","name":"read","output":[{"type":"tool_result","text":"actual"},{"type":"tool_result","text":"next"}]}}
{"message":{"type":"ToolResult","name":"read","output":[{"type":"tool_result","text":"actual","is_error":true}]}}
{"message":{"type":"ToolResult","name":"read","output":[{"type":"tool_result","name":"run","text":"actual"},{"type":"tool_result","name":"run","is_error":true}]}}
{"message":{"type":"ToolResult","name":"read","output":[{"type":"text","text":"actual"},{"type":"text","text":"next"}]}}"#,
    );
    let messages = detail.page.messages;
    assert_eq!(
        messages
            .iter()
            .map(|m| (m.tool_name.as_deref(), m.tool_error))
            .collect::<Vec<_>>(),
        [
            (None, Some(true)),
            (None, Some(true)),
            (None, None),
            (Some("read"), Some(true)),
            (Some("run"), Some(true)),
            (Some("read"), None),
        ]
    );
    for (i, message) in messages.iter().enumerate() {
        let text = if matches!(i, 2 | 5) {
            "actual\nnext"
        } else {
            "actual"
        };
        assert!(message.role == "tool" && message.content == text);
    }
}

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
