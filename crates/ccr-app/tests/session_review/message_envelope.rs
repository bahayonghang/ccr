use super::*;

const PI: &str = ".pi/agent/sessions/p/events.jsonl";

#[test]
fn adding_an_inner_tool_role_does_not_attach_the_speakers_call() {
    let messages = result_selection::transcript(PI, r#"{"type":"assistant","toolName":"call","is_error":true,"message":{"type":"tool_result","output":"actual"}}
{"type":"assistant","toolName":"call","is_error":true,"message":{"type":"tool_result","role":"tool","output":"actual"}}
{"type":"message","toolName":"read","message":{"role":"tool","output":"actual"}}
{"type":"system","message":{"role":"tool","name":"write","output":"actual"}}"#).page.messages;
    assert!(
        messages
            .iter()
            .all(|m| m.role == "tool" && m.content == "actual" && m.tool_error.is_none())
    );
    assert_eq!(
        messages
            .iter()
            .map(|m| m.tool_name.as_deref())
            .collect::<Vec<_>>(),
        [None, None, Some("read"), Some("write")]
    );
}

#[test]
fn a_name_only_child_cannot_date_a_standalone_return() {
    let messages = result_selection::transcript(PI, r#"{"type":"tool_result","name":"read","is_error":true,"payload":{"name":"ignored","output":null,"timestamp":900}}
{"type":"tool_result","name":"read","is_error":true,"message":{"role":"tool","output":"actual","timestamp":10}}"#).page.messages;
    assert!(
        messages
            .iter()
            .all(|m| m.tool_name.as_deref() == Some("read") && m.tool_error == Some(true))
    );
    assert_eq!(
        messages
            .iter()
            .map(|m| m.timestamp.map(|t| t.timestamp()))
            .collect::<Vec<_>>(),
        [None, Some(10)]
    );
}

#[test]
fn empty_message_prose_cannot_be_filled_from_an_unselected_payload() {
    let messages = result_selection::transcript(PI, r#"{"message":{"role":"assistant","toolName":"read"},"payload":{"type":"input_image","text":"hidden"}}
{"message":{"role":"user"},"payload":{"type":"input_image","text":"hidden"}}
{"payload":{"role":"user","text":"request"}}
{"message":{"role":"assistant","text":"answer"},"payload":{"role":"tool","name":"ignored","is_error":true,"output":"other"}}"#).page.messages;
    assert_eq!(
        messages
            .iter()
            .map(|m| (
                m.role.as_str(),
                m.tool_name.as_deref(),
                m.content.len(),
                m.tool_error
            ))
            .collect::<Vec<_>>(),
        [
            ("assistant", Some("read"), 0, None),
            ("user", None, 7, None),
            ("assistant", None, 6, None)
        ]
    );
    assert!(messages[1].content == "request" && messages[2].content == "answer");
}

#[test]
fn a_sibling_call_cannot_replace_the_selected_result() {
    let messages = result_selection::transcript(PI, r#"{"message":{"role":"tool","output":"actual"},"payload":{"type":"tool_call","name":"other","timestamp":900}}
{"type":"assistant","message":{"type":"tool_result","name":"read","text":"actual","is_error":true},"payload":{"type":"tool_call","name":"other"}}
{"role":"tool","payload":{"type":"tool_call","name":"write","timestamp":10}}"#).page.messages;
    assert_eq!(
        messages
            .iter()
            .map(|m| (m.tool_name.as_deref(), m.tool_error, m.content.len()))
            .collect::<Vec<_>>(),
        [
            (None, None, 6),
            (Some("read"), Some(true), 6),
            (Some("write"), None, 0)
        ]
    );
    assert!(
        messages[..2]
            .iter()
            .all(|m| m.content == "actual" && m.role == "tool")
    );
    assert_eq!(messages[2].timestamp.unwrap().timestamp(), 10);
}

#[test]
fn activity_uses_only_the_event_and_the_selected_message_clock() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        PI,
        r#"{"message":{"role":"tool","output":"actual"},"payload":{"type":"input_image","timestamp":900}}
{"message":{"role":"tool","output":"actual"},"payload":{"role":"tool","output":"other","timestamp":901}}
{"message":{"role":"tool","output":"actual","timestamp":10}}
{"payload":{"role":"tool","output":"actual","timestamp":20}}
{"timestamp":30,"message":{"role":"tool","output":"actual","timestamp":902}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert!(detail.page.messages.iter().all(|m| m.content == "actual"));
    assert_eq!(
        detail
            .page
            .messages
            .iter()
            .map(|m| m.timestamp.map(|t| t.timestamp()))
            .collect::<Vec<_>>(),
        [None, None, Some(10), Some(20), Some(30)]
    );
    assert_eq!(row.updated_at.timestamp(), 30);
}

#[test]
fn neither_a_speaker_nor_a_result_authorizes_image_content() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let mut records = vec![json!({"role":"user","content":"request","timestamp":10}).to_string()];
    for role in ["system", "assistant", "user", "observer", "tool"] {
        for field in ["message", "payload"] {
            for mut result in [
                json!({"type":"tool_result","text":"hidden","timestamp":900}),
                json!({"type":"tool_result","role":"tool","text":"hidden","timestamp":900}),
            ] {
                let mut image = json!({"type":"input_image","role":role});
                image[field] = result.clone();
                records.push(image.to_string());
                result["type"] = json!("input_image");
                let mut event = json!({"type":"message","role":role});
                event[field] = result;
                records.push(event.to_string());
            }
        }
    }
    write(tmp.path(), PI, &records.join("\n"));
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert_eq!(
        (
            row.indexed_counts(),
            row.updated_at.timestamp(),
            detail.total_messages
        ),
        (Some((1, 0)), 10, Some(1))
    );
    assert!(detail.page.messages[0].content == "request");
}

#[test]
fn visible_message_envelopes_keep_explicit_results_with_or_without_a_tool_role() {
    let mut records = vec![];
    for envelope in [
        json!({"type":"system"}),
        json!({"type":"assistant"}),
        json!({"type":"user"}),
        json!({"type":"message","role":"observer"}),
    ] {
        for field in ["message", "payload"] {
            for role in [None, Some("tool")] {
                let mut event = envelope.clone();
                let mut result = json!({"type":"tool_result","output":"actual","is_error":true});
                if let Some(role) = role {
                    result["role"] = json!(role);
                }
                event[field] = result;
                records.push(event.to_string());
            }
        }
    }
    let detail = result_selection::transcript(PI, &records.join("\n"));
    assert_eq!(detail.page.messages.len(), records.len());
    assert!(
        detail
            .page
            .messages
            .iter()
            .all(|m| m.role == "tool" && m.content == "actual" && m.tool_error == Some(true))
    );
}
