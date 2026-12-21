use super::*;

pub(super) fn transcript(source: &str, records: &str) -> ccr_app::sessions::SessionDetail {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(tmp.path(), source, records);
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .upserted,
        1
    );
    let row = list_sessions(&pool, Default::default())
        .unwrap()
        .items
        .remove(0);
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert_eq!(
        row.indexed_counts(),
        Some((
            detail.total_messages.unwrap(),
            detail.page_tool_messages as u32
        ))
    );
    detail
}

const PI: &str = ".pi/agent/sessions/p/events.jsonl";
const KIMI: &str = ".kimi/sessions/p/wire.jsonl";

#[test]
fn function_names_are_read_only_from_visible_objects() {
    let detail = transcript(
        PI,
        r#"{"role":"assistant","content":["answer",{"type":"tool_call","function":{"role":"analysis","name":"ignored"}}]}
{"role":"tool","function":{"type":"credentials","name":"ignored"},"output":"actual"}
{"role":"assistant","content":[{"type":"tool_use","payload":{"function":{"type":"auth","name":"ignored"}}},{"type":"tool_call","function":{"name":"read"}}]}"#,
    );
    assert_eq!(
        detail
            .page
            .messages
            .iter()
            .map(|m| m.tool_name.as_deref())
            .collect::<Vec<_>>(),
        [None, None, Some("read")]
    );
    assert_eq!(detail.page_tool_messages, 2);
}

#[test]
fn standalone_result_envelope_keeps_its_own_error_but_not_a_mirror_flag() {
    let detail = transcript(
        PI,
        r#"{"type":"tool_result","name":"read","is_error":true,"payload":{"output":"actual","is_error":false}}
{"role":"tool","isError":true,"payload":{"output":null}}
{"type":"message","isError":true,"message":{"role":"tool","output":"actual"}}
{"type":"tool_result","is_error":true,"payload":{"role":"analysis","output":"hidden"}}"#,
    );
    assert_eq!(
        detail
            .page
            .messages
            .iter()
            .map(|m| (m.tool_error, m.tool_name.as_deref(), m.content.len()))
            .collect::<Vec<_>>(),
        [
            (Some(true), Some("read"), 6),
            (Some(true), None, 0),
            (None, None, 6)
        ]
    );
}

#[test]
fn clipped_results_still_participate_in_name_selection() {
    let full = "x".repeat(256 * 1024);
    let first = json!({"type":"tool_result","name":"read","output":full});
    let records = [
        json!({"role":"tool","name":"other","content":"extra"}),
        json!({"type":"tool","tool":"other","state":{"output":"extra"}}),
        json!({"role":"tool","name":"ignored","output":null}),
    ]
    .map(|part| json!({"role":"assistant","content":[first,part]}).to_string())
    .join("\n");
    let detail = transcript(PI, &records);
    assert!(detail.page.messages.iter().all(|m| m.content == full));
    assert!(detail.page.messages[..2].iter().all(|m| m.clipped));
    assert_eq!(
        detail
            .page
            .messages
            .iter()
            .map(|m| m.tool_name.as_deref())
            .collect::<Vec<_>>(),
        [None, None, Some("read")]
    );
}

#[test]
fn kimi_empty_inner_layer_does_not_name_outer_output() {
    let detail = transcript(
        KIMI,
        r#"{"message":{"type":"ToolResult","payload":{"return_value":{"role":"tool","name":"ignored","output":null},"name":"read","output":"actual"}}}
{"type":"context.append_loop_event","event":{"type":"tool.result","result":{"return_value":{"role":"tool","name":"ignored","text":""},"name":"read","output":"actual"}}}
{"message":{"type":"ToolResult","payload":{"return_value":{"output":"actual"},"name":"read"}}}"#,
    );
    assert!(detail.page.messages.iter().all(|m| m.content == "actual"));
    assert_eq!(
        detail
            .page
            .messages
            .iter()
            .map(|m| m.tool_name.as_deref())
            .collect::<Vec<_>>(),
        [Some("read"); 3]
    );
}

#[test]
fn selected_result_owns_the_name_before_fallback_errors_are_compared() {
    let detail = transcript(
        PI,
        r#"{"role":"tool","output":{"role":"tool","name":"ignored","text":""},"content":"actual"}
{"role":"tool","toolName":"read","output":"actual","content":{"type":"tool_result","name":"read","is_error":true}}
{"role":"tool","output":{"role":"tool","name":"ignored","text":""},"content":{"role":"tool","name":"read","text":"actual"}}
{"role":"tool","output":{"role":"tool","name":"other","is_error":true},"content":{"role":"tool","name":"read","text":"actual"}}"#,
    );
    assert!(detail.page.messages.iter().all(|m| m.content == "actual"));
    assert_eq!(
        detail
            .page
            .messages
            .iter()
            .map(|m| (m.tool_name.as_deref(), m.tool_error))
            .collect::<Vec<_>>(),
        [
            (None, None),
            (Some("read"), Some(true)),
            (Some("read"), None),
            (None, Some(true))
        ]
    );
}

#[test]
fn tool_state_needs_output_or_true_error_independently_of_call_identity() {
    let detail = transcript(
        PI,
        r#"{"role":"assistant","content":[{"type":"tool","state":{"output":null,"is_error":false}}],"timestamp":10}
{"role":"assistant","content":[{"type":"tool","state":{"output":[]}}],"timestamp":20}
{"role":"assistant","content":[{"type":"tool","tool":"read","state":{"output":null,"is_error":false}}],"timestamp":30}
{"role":"assistant","content":[{"type":"tool","state":{"output":null,"is_error":true}}],"timestamp":40}"#,
    );
    assert_eq!(
        detail
            .page
            .messages
            .iter()
            .map(|m| (
                m.timestamp.unwrap().timestamp(),
                m.role.as_str(),
                m.tool_name.as_deref(),
                m.tool_error
            ))
            .collect::<Vec<_>>(),
        [
            (20, "tool", None, None),
            (30, "assistant", Some("read"), None),
            (40, "tool", None, Some(true))
        ]
    );
}
