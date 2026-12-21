use super::result_selection::transcript;

const PI: &str = ".pi/agent/sessions/p/events.jsonl";

#[test]
fn null_type_is_untyped_in_mixed_and_standalone_results() {
    let detail = transcript(
        PI,
        r#"{"role":"assistant","content":["answer",{"role":"tool","type":null,"output":"actual","is_error":true}]}
{"role":"tool","type":null,"output":"actual","is_error":true}
{"type":"message","message":{"role":"tool","type":null,"output":"actual","is_error":true}}
{"role":"assistant","content":[{"role":"tool","type":null,"output":null,"is_error":false}]}
{"role":"assistant","content":[{"type":null,"role":"tool","name":"read","output":{"type":null,"text":"actual"}}]}"#,
    );
    assert_eq!(detail.page_tool_messages, 4);
    let messages = &detail.page.messages;
    assert_eq!(messages.len(), 4);
    assert!(messages[0].segments() == [("answer", false), ("actual", true)]);
    assert!(messages[..3].iter().all(|m| m.tool_error == Some(true)));
    assert!(
        messages[1..]
            .iter()
            .all(|m| m.role == "tool" && m.content == "actual")
    );
    assert_eq!(messages[3].tool_name.as_deref(), Some("read"));
}

#[test]
fn a_nested_tool_role_cannot_authorize_an_image_or_erase_an_independent_call() {
    let detail = transcript(
        PI,
        r#"{"type":"input_image","message":{"role":"tool","text":"hidden","is_error":true}}
{"type":"message","role":"tool","message":{"type":"tool_call","name":"read","output":"hidden","is_error":true}}
{"type":"message","message":{"role":"tool","name":"write","output":"actual"}}"#,
    );
    let messages = &detail.page.messages;
    assert_eq!(
        messages
            .iter()
            .map(|m| (m.tool_name.as_deref(), m.content.len(), m.tool_error))
            .collect::<Vec<_>>(),
        [(Some("read"), 0, None), (Some("write"), 6, None)]
    );
    assert!(messages[1].content == "actual");
}

#[test]
fn unsupported_payload_cannot_supply_a_result_or_override_its_envelope() {
    let messages = transcript(
        PI,
        r#"{"type":"tool_result","name":"read","payload":{"type":"input_image","role":"tool","name":"ignored","text":"hidden"}}
{"type":"tool_result","name":"read","payload":{"type":"input_image","name":"ignored","timestamp":900,"output":"hidden","is_error":true}}
{"type":"tool_result","name":"read","payload":{"type":"tool_call","name":"ignored","output":"hidden","is_error":true}}
{"type":"tool_result","name":"read","payload":{"role":"analysis","text":"hidden"}}
{"type":"input_image","role":"tool","name":"ignored","text":"hidden"}
{"role":"tool","payload":{"type":"input_image","role":"tool","name":"ignored","text":"hidden","is_error":true}}
{"type":"message","is_error":true,"message":{"role":"tool","type":"input_image","text":"hidden"}}
{"type":"tool_result","name":"read","payload":{"type":"input_image","role":"system","name":"ignored","text":"hidden"}}
{"role":"tool","payload":{"type":"message","name":"write","output":"actual","is_error":true}}"#,
    ).page.messages;
    assert_eq!(
        messages
            .iter()
            .map(|m| (
                m.tool_name.as_deref(),
                m.content.len(),
                m.tool_error,
                m.timestamp.is_some()
            ))
            .collect::<Vec<_>>(),
        [
            (Some("read"), 0, None, false),
            (Some("read"), 0, None, false),
            (Some("read"), 0, None, false),
            (Some("read"), 0, None, false),
            (Some("write"), 6, Some(true), false)
        ]
    );
    assert!(messages[4].content == "actual");
}
