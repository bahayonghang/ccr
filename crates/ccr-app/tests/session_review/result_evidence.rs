use super::{result_selection::transcript, *};

const PI: &str = ".pi/agent/sessions/p/events.jsonl";
const KIMI: &str = ".kimi/sessions/p/wire.jsonl";

#[test]
fn empty_returns_do_not_spend_the_last_separator_but_array_lines_do() {
    const CAP: usize = 256 * 1024;
    let full = format!("{}字", "a".repeat(CAP - 3));
    let first = json!({"type":"tool_result","name":"read","output":full});
    let variants = [
        (
            json!([first,{"role":"tool","name":"read","output":""}]),
            false,
            Some("read"),
        ),
        (
            json!([first,{"type":"tool_result","name":"other","content":"","isError":true}]),
            false,
            None,
        ),
        (
            json!([first,{"type":"tool","tool":"read","state":{"output":[{"type":"text","text":""}]}}]),
            false,
            Some("read"),
        ),
        (
            json!([first,{"role":"tool","name":"other","output":[]}]),
            false,
            None,
        ),
        (
            json!([first,{"role":"tool","name":"read","output":" "}]),
            true,
            Some("read"),
        ),
        (
            json!([{"type":"tool_result","name":"read","output":[full,""]}]),
            true,
            Some("read"),
        ),
        (
            json!([{"type":"tool_result","name":"read","output":[full,{"content":""}]}]),
            true,
            Some("read"),
        ),
        (
            json!([first,{"role":"tool","name":"read","output":"","content":"字"}]),
            true,
            Some("read"),
        ),
        (
            json!([first,{"role":"tool","name":"read","output":"","content":[]}]),
            false,
            Some("read"),
        ),
    ];
    for path in [PI, KIMI] {
        let lines = variants.each_ref().map(|(blocks, _, _)| {
            if path == KIMI {
                json!({"type":"turn.prompt","input":blocks})
            } else {
                json!({"role":"assistant","content":blocks})
            }
            .to_string()
        });
        let detail = transcript(path, &lines.join("\n"));
        let messages = detail.page.messages;
        assert_eq!(detail.page_tool_messages, variants.len());
        assert!(
            messages
                .iter()
                .all(|m| m.role == "tool" && m.content == full)
        );
        assert_eq!(
            messages.iter().map(|m| m.clipped).collect::<Vec<_>>(),
            variants.each_ref().map(|v| v.1)
        );
        assert_eq!(
            messages
                .iter()
                .map(|m| m.tool_name.as_deref())
                .collect::<Vec<_>>(),
            variants.each_ref().map(|v| v.2)
        );
        assert_eq!(messages[1].tool_error, Some(true));
    }
}

#[test]
fn an_unselected_kimi_branch_cannot_borrow_the_common_ancestor_for_its_error() {
    let detail = transcript(
        KIMI,
        r#"{"message":{"type":"ToolResult","name":"read","return_value":{"output":"kept","timestamp":10},"result":{"is_error":true,"timestamp":900,"content":{"type":"tool_result","name":"write","text":"discarded"}}}}
{"type":"context.append_loop_event","event":{"type":"tool.result","name":"read","return_value":{"output":"kept","timestamp":10},"result":{"role":"tool","is_error":true,"timestamp":900,"content":{"type":"tool_result","name":"read","text":"discarded"}}}}
{"message":{"type":"ToolResult","name":"read","return_value":{"output":"kept","timestamp":10},"result":{"is_error":true,"timestamp":900,"content":[{"type":"tool_result","name":"read","text":"discarded"},{"role":"tool","output":[]}]}}}"#,
    );
    let messages = detail.page.messages;
    assert_eq!(messages.len(), 3);
    assert!(messages.iter().all(|m| m.content == "kept"
        && !m.clipped
        && m.tool_error == Some(true)
        && m.timestamp.unwrap().timestamp() == 10));
    assert_eq!(
        messages
            .iter()
            .map(|m| m.tool_name.as_deref())
            .collect::<Vec<_>>(),
        [None, Some("read"), None]
    );
}

#[test]
fn anonymous_wrapper_error_belongs_to_its_only_named_return() {
    let named = |name| json!({"type":"tool_result","name":name,"output":"discarded"});
    let cases = [
        (named("read"), true),
        (
            json!({"role":"tool","name":"read","output":[],"is_error":false}),
            true,
        ),
        (
            json!({"type":"tool_result","name":"read","isError":true}),
            true,
        ),
        (
            json!({"type":"tool_result","name":"read","text":"x".repeat(300_000)}),
            true,
        ),
        (named("write"), false),
        (json!([named("read"), named("write")]), false),
        (json!([named("read"),{"role":"tool","output":[]}]), false),
    ];
    for (path, mode) in [(PI, "pi"), (KIMI, "wire"), (KIMI, "loop")] {
        let mut records = Vec::new();
        for (inner, _) in &cases {
            let branch = json!({"role":"tool","name":"read","content":{
                "role":"tool","timestamp":900,"is_error":true,"content":inner
            }});
            let mut row = json!({"role":"tool","name":"read","output":"kept","timestamp":10,"content":branch});
            if mode == "wire" {
                row["type"] = json!("ToolResult");
                row = json!({"message":row});
            } else if mode == "loop" {
                row["type"] = json!("tool.result");
                row = json!({"type":"context.append_loop_event","event":row});
            }
            records.push(row.to_string());
        }
        let detail = transcript(path, &records.join("\n"));
        assert_eq!(detail.page_tool_messages, cases.len());
        let results = detail.page.messages;
        assert!(results.iter().all(|m| m.role == "tool"
            && m.content == "kept"
            && !m.clipped
            && m.tool_error == Some(true)
            && m.timestamp.unwrap().timestamp() == 10));
        assert_eq!(
            results
                .iter()
                .map(|m| m.tool_name.as_deref())
                .collect::<Vec<_>>(),
            cases.each_ref().map(|(_, known)| known.then_some("read")),
            "{mode}"
        );
    }
}
