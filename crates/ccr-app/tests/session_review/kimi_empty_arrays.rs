use super::selected_visibility::archived;

const WIRE: &str = ".kimi-code/sessions/project/session/agents/main/wire.jsonl";

#[test]
fn an_empty_text_line_and_empty_array_evidence_can_coexist() {
    let detail = archived(
        WIRE,
        r#"{"type":"turn.prompt","input":"request","timestamp":1}
{"message":{"type":"ToolResult","name":"read","timestamp":10,"result":[{"type":"text","text":""},{"content":[]}]}}
{"type":"context.append_loop_event","event":{"type":"tool.result","name":"read","timestamp":20,"payload":[{"output":[]},{"content":""}]}}
{"message":{"type":"ToolResult","timestamp":30,"return_value":[{"output":"","content":[]}]}}
{"message":{"type":"ToolResult","timestamp":901,"return_value":[{"output":"","content":null}]}}
{"message":{"type":"ToolResult","timestamp":902,"result":[{"content":null},{"type":"text","text":""}]}}"#,
        "request",
        30,
    );
    assert_eq!(
        (detail.total_messages, detail.page_tool_messages),
        (Some(4), 3)
    );
    let messages = &detail.page.messages[1..];
    assert_eq!(messages.len(), 3);
    for (m, (clock, name)) in
        messages
            .iter()
            .zip([(10, Some("read")), (20, Some("read")), (30, None)])
    {
        assert!(m.role == "tool" && m.content.is_empty() && !m.clipped);
        assert_eq!(
            (
                m.timestamp.unwrap().timestamp(),
                m.tool_name.as_deref(),
                m.tool_error
            ),
            (clock, name, None)
        );
    }

    // 同一包装在输出序列中仍只贡献一个空文本行，不能让空数组覆盖这一行。
    for (path, lines) in [
        (
            WIRE,
            r#"{"type":"turn.prompt","input":"request","timestamp":1}
{"message":{"type":"ToolResult","timestamp":10,"return_value":["first",{"output":"","content":[]},"last"]}}"#,
        ),
        (
            ".pi/agent/sessions/p/events.jsonl",
            r#"{"role":"user","content":"request","timestamp":1}
{"role":"tool","timestamp":10,"output":["first",{"output":"","content":[]},"last"]}"#,
        ),
    ] {
        let detail = archived(path, lines, "request", 10);
        assert_eq!(
            (detail.total_messages, detail.page_tool_messages),
            (Some(2), 1)
        );
        let result = &detail.page.messages[1];
        assert!(result.content == "first\n\nlast" && !result.clipped);
    }
}

#[test]
fn transparent_empty_arrays_prove_wire_and_loop_returns_without_owning_them() {
    let detail = archived(
        WIRE,
        r#"{"type":"turn.prompt","input":"request","timestamp":1}
{"message":{"type":"ToolResult","timestamp":900,"return_value":[{"content":[]}]}}
{"type":"context.append_loop_event","event":{"type":"tool.result","name":"list","timestamp":20,"result":[{"output":{"content":[]},"name":"excluded","timestamp":999,"is_error":true}]}}
{"message":{"type":"ToolResult","name":"read","time":{"created":30},"payload":[{"output":[]}]}}
{"message":{"type":"ToolResult","payload":{"name":"run","timestamp":40,"result":{"return_value":[{"content":{"output":[]}}]}}}}
{"message":{"type":"ToolResult","timestamp":50,"name":"outer","return_value":[{"content":[]},{"type":"tool_result","name":"inner","isError":true}]}}
{"message":{"type":"ToolResult","result":{"name":"chosen","timestamp":60,"output":"kept"},"return_value":[{"content":[],"timestamp":990,"name":"excluded"}]}}
{"message":{"type":"ToolResult","timestamp":70,"output":[{"content":[]}]}}
{"message":{"type":"ToolResult","name":"read","payload":{"timestamp":80,"return_value":[{"content":[]},{"type":"tool_result","isError":true}]},"result":{"type":"tool_result","name":"read","isError":true,"timestamp":998}}}
{"message":{"type":"ToolResult","timestamp":901,"return_value":[{"type":"text","text":""}]}}
{"message":{"type":"ToolResult","timestamp":902,"payload":[{"content":null},{"output":false},{"type":"text","text":null},{}]}}
{"type":"context.append_loop_event","event":{"type":"tool.result","timestamp":903,"result":[{"role":"assistant","content":[]},{"type":"reasoning","output":[]},{"type":"tool_call","content":[]}]}}"#,
        "request",
        900,
    );
    assert_eq!(
        (detail.total_messages, detail.page_tool_messages),
        (Some(9), 8)
    );
    let messages = &detail.page.messages;
    assert_eq!(messages.len(), 9);
    for (i, (clock, name, error, body)) in [
        (900, None, None, ""),
        (20, Some("list"), None, ""),
        (30, Some("read"), None, ""),
        (40, Some("run"), None, ""),
        (50, Some("inner"), Some(true), ""),
        (60, Some("chosen"), None, "kept"),
        (70, None, None, ""),
        // 同名旁支的报错不能把独立匿名结果归给共用信封。
        (80, None, Some(true), ""),
    ]
    .into_iter()
    .enumerate()
    {
        let m = &messages[i + 1];
        assert_eq!(m.ordinal, (i + 1) as u32);
        assert_eq!(m.timestamp.unwrap().timestamp(), clock);
        assert_eq!((m.tool_name.as_deref(), m.tool_error), (name, error));
        assert!(m.role == "tool" && m.content == body && m.output_ranges.is_none() && !m.clipped);
    }
}
