use super::*;

const WIRE: &str = ".kimi/sessions/p/wire.jsonl";

#[test]
fn independent_anonymous_output_does_not_adopt_a_sibling_error_owner() {
    let messages = result_selection::transcript(
        WIRE,
        r#"{"message":{"type":"ToolResult","name":"read","result":{"type":"tool_result","name":"read","is_error":true,"timestamp":900},"return_value":{"type":"tool_result","text":"actual","timestamp":10}}}
{"type":"context.append_loop_event","event":{"type":"tool.result","name":"read","return_value":{"type":"tool_result","name":"read","is_error":true},"result":{"type":"tool_result","text":"actual"}}}
{"message":{"type":"ToolResult","name":"read","result":{"type":"tool_result","name":"read","is_error":true},"return_value":[{"type":"tool_result","text":"actual"}]}}
{"message":{"type":"ToolResult","name":"read","result":{"type":"tool_result","name":"read","is_error":true},"return_value":{"type":"tool_result","name":"read","text":"actual"}}}
{"message":{"type":"ToolResult","name":"read","result":{"type":"tool_result","text":"actual"}}}
{"message":{"type":"ToolResult","name":"read","result":{"is_error":true},"return_value":{"text":"actual"}}}"#,
    ).page.messages;
    assert!(
        messages
            .iter()
            .all(|m| m.role == "tool" && m.content == "actual")
    );
    assert_eq!(messages[0].timestamp.unwrap().timestamp(), 10);
    assert_eq!(
        messages
            .iter()
            .map(|m| (m.tool_name.as_deref(), m.tool_error))
            .collect::<Vec<_>>(),
        [
            (None, Some(true)),
            (None, Some(true)),
            (None, Some(true)),
            (Some("read"), Some(true)),
            (Some("read"), None),
            (Some("read"), Some(true))
        ]
    );
}

#[test]
fn a_transparent_payload_does_not_bind_an_independent_result_to_its_grandparent() {
    let messages = result_selection::transcript(
        WIRE,
        r#"{"message":{"type":"ToolResult","name":"read","result":{"type":"tool_result","name":"read","is_error":true},"payload":{"return_value":{"type":"tool_result","text":"actual"}}}}
{"message":{"type":"ToolResult","name":"read","result":{"type":"tool_result","name":"read","is_error":true},"payload":{"return_value":{"output":"actual"}}}}
{"message":{"type":"ToolResult","name":"read","payload":{"return_value":{"type":"tool_result","text":"actual"}}}}"#,
    ).page.messages;
    assert!(messages.iter().all(|m| m.content == "actual"));
    assert_eq!(
        messages
            .iter()
            .map(|m| (m.tool_name.as_deref(), m.tool_error))
            .collect::<Vec<_>>(),
        [
            (None, Some(true)),
            (Some("read"), Some(true)),
            (Some("read"), None)
        ]
    );
}

#[test]
fn discarded_wrapper_error_inherits_only_its_own_result_name() {
    let messages = result_selection::transcript(
        WIRE,
        r#"{"message":{"type":"ToolResult","name":"read","output":"actual","return_value":{"is_error":true}}}
{"message":{"type":"ToolResult","name":"read","output":"actual","payload":{"result":{"return_value":{"is_error":true}}}}}
{"message":{"type":"ToolResult","name":"read","output":"actual","result":{"name":"write","return_value":{"is_error":true}}}}
{"message":{"type":"ToolResult","name":"read","output":"actual","return_value":[{"type":"tool_result","is_error":true}]}}
{"message":{"type":"ToolResult","name":"read","output":"actual","result":{"type":"tool_result","is_error":true}}}
{"message":{"type":"ToolResult","output":{"type":"tool_result","name":"read","text":"actual"},"return_value":{"is_error":true}}}"#,
    ).page.messages;
    assert!(
        messages
            .iter()
            .all(|m| m.content == "actual" && m.tool_error == Some(true))
    );
    assert_eq!(
        messages
            .iter()
            .map(|m| m.tool_name.as_deref())
            .collect::<Vec<_>>(),
        [Some("read"), Some("read"), None, None, None, None]
    );
}

#[test]
fn explicit_empty_output_is_a_return_but_missing_or_rejected_output_is_not() {
    let detail = result_selection::transcript(
        WIRE,
        r#"{"message":{"type":"ToolResult","name":"read","payload":{"timestamp":10,"output":""}}}
{"message":{"type":"ToolResult","payload":{"timestamp":20,"output":[],"is_error":false}}}
{"type":"context.append_loop_event","event":{"type":"tool.result","result":{"timestamp":30,"output":[{"type":"text","text":""}]}}}
{"message":{"type":"ToolResult","payload":{"timestamp":40,"output":null}}}
{"message":{"type":"ToolResult","payload":{"timestamp":50,"name":"ignored","is_error":false}}}
{"message":{"type":"ToolResult","payload":{"timestamp":60,"output":[{"type":"input_image","text":"hidden"}]}}}
{"message":{"type":"ToolResult","payload":{"timestamp":70,"output":null,"is_error":true}}}"#,
    );
    assert!(
        detail
            .page
            .messages
            .iter()
            .all(|m| m.role == "tool" && m.content.is_empty())
    );
    assert_eq!(
        detail
            .page
            .messages
            .iter()
            .map(|m| (
                m.timestamp.unwrap().timestamp(),
                m.tool_name.as_deref(),
                m.tool_error
            ))
            .collect::<Vec<_>>(),
        [
            (10, Some("read"), None),
            (20, None, Some(false)),
            (30, None, None),
            (70, None, Some(true))
        ]
    );
}

#[test]
fn created_on_the_selected_path_precedes_either_child_clock() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        WIRE,
        r#"{"type":"context.append_loop_event","event":{"type":"tool.result","time":{"created":100},"result":{"timestamp":900,"output":"actual"}}}
{"type":"context.append_loop_event","event":{"type":"tool.result","time":{"created":200},"result":{"time":{"created":900},"output":"actual"}}}
{"message":{"type":"ToolResult","payload":{"time":{"created":150},"result":{"timestamp":900,"output":"actual"}}}}
{"time":{"created":800},"message":{"type":"ToolResult","timestamp":190,"payload":{"timestamp":900,"output":"actual"}}}"#,
    );
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .upserted,
        1
    );
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert_eq!(
        detail
            .page
            .messages
            .iter()
            .map(|m| m.timestamp.unwrap().timestamp())
            .collect::<Vec<_>>(),
        [100, 200, 150, 190]
    );
    assert_eq!(row.updated_at.timestamp(), 200);
}
