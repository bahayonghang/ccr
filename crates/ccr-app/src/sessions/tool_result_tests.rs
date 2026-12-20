use super::*;
use std::fs;

#[test]
fn codex_response_outputs_reach_the_archive_and_detail_once_in_source_order() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let archive = pool(root);
    let registry = AgentSessionProviderRegistry::new(root.into()).without_environment_overrides();
    let path = root.join(".codex/sessions/2026/11/06/rollout-tools.jsonl");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let data = r#"{"timestamp":"2026-11-06T12:00:00Z","type":"session_meta","payload":{"id":"tools"}}
{"timestamp":"2026-11-06T12:00:01Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"task"}]}}
{"timestamp":"2026-11-06T12:00:02Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"checking"}]}}
{"timestamp":"2026-11-06T12:00:03Z","type":"response_item","payload":{"type":"function_call","name":"exec_command","arguments":"{\"cmd\":\"exit 1\"}","call_id":"a"}}
{"timestamp":"2026-11-06T12:00:04Z","type":"event_msg","payload":{"type":"exec_command_end","call_id":"a","exit_code":1,"aggregated_output":"mirror"}}
{"timestamp":"2026-11-06T12:00:05Z","type":"response_item","payload":{"type":"function_call_output","call_id":"a","output":"  Process exited with code 1\n\t行 🧪  \n"}}
{"timestamp":"2026-11-06T12:00:06Z","type":"response_item","payload":{"type":"custom_tool_call","name":"apply_patch","input":"input only","call_id":"b"}}
{"timestamp":"2026-11-06T12:00:07Z","type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"b","is_error":true,"output":[{"type":"input_text","text":"  one"},{"type":"input_image","text":"not output"},{"type":"text","text":""},{"type":"output_text","text":"\ttwo\n"}]}}
{"timestamp":"2026-11-06T12:00:08Z","type":"event_msg","payload":{"type":"agent_message","message":"checking"}}
{"timestamp":"2026-11-06T12:00:09Z","type":"response_item","payload":{"type":"function_call","role":"assistant","name":"read","arguments":"input only","call_id":"c"}}
{"timestamp":"2026-11-06T12:00:10Z","type":"response_item","payload":{"type":"custom_tool_call","role":"tool","name":"patch","input":"input only","call_id":"d"}}
{"timestamp":"2026-11-06T12:00:11Z","type":"event_msg","payload":{"type":"exec_command_end","role":"tool","call_id":"c","content":"mirror"}}"#;
    fs::write(&path, data).unwrap();
    refresh::refresh_archive_with_registry(&archive, &registry).unwrap();
    let list = list_sessions(&archive, Default::default()).unwrap();
    let row = &list.items[0];
    let detail =
        get_detail_with_registry(&archive, &registry, &row.archive_id, None, None).unwrap();
    let messages = &detail.page.messages;
    assert_eq!((row.tool_use_count, messages.len()), (2, 4));
    assert_eq!(row.message_count, 4);
    assert!(messages[0].role == "user" && messages[0].content == "task");
    assert!(messages[1].role == "assistant" && messages[1].content == "checking");
    assert!(
        messages[2..]
            .iter()
            .all(|m| m.role == "tool" && m.tool_name.is_none())
    );
    assert!(messages[2].content == "  Process exited with code 1\n\t行 🧪  \n");
    assert_eq!(messages[2].tool_error, None);
    assert!(messages[3].content == "  one\n\n\ttwo\n");
    assert_eq!(messages[3].tool_error, Some(true));
    assert_eq!(messages[3].timestamp, Some(row.updated_at));
    assert!(fs::read(path).unwrap() == data.as_bytes());
}

#[test]
fn explicit_tool_errors_survive_empty_outputs_without_synthetic_bodies() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let archive = pool(root);
    let registry = AgentSessionProviderRegistry::new(root.into()).without_environment_overrides();
    let path = root.join(".codex/sessions/2026/11/06/rollout-empty.jsonl");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let data = r#"{"type":"response_item","payload":{"type":"function_call_output","is_error":true,"output":""}}
{"type":"response_item","payload":{"type":"custom_tool_call_output","is_error":true,"output":[],"name":"patch"}}
{"type":"response_item","payload":{"type":"function_call_output","isError":true,"arguments":"input","text":"not output"}}
{"type":"response_item","payload":{"type":"custom_tool_call_output","output":[{"type":"input_image","text":"not output"}],"is_error":true}}
{"type":"response_item","payload":{"type":"function_call_output","output":{"text":"not a block"},"is_error":"true"}}
{"type":"tool_result","is_error":true,"content":""}
{"type":"tool_result","is_error":true,"tool_name":"build"}"#;
    fs::write(&path, data).unwrap();
    refresh::refresh_archive_with_registry(&archive, &registry).unwrap();
    let list = list_sessions(&archive, Default::default()).unwrap();
    let row = &list.items[0];
    let detail =
        get_detail_with_registry(&archive, &registry, &row.archive_id, None, None).unwrap();
    let messages = &detail.page.messages;
    assert_eq!((row.tool_use_count, messages.len()), (6, 6));
    for message in messages {
        assert_eq!(message.role, "tool");
        assert_eq!(message.tool_error, Some(true));
        assert!(message.content.is_empty() && !message.clipped);
        assert!(
            serde_json::to_value(message)
                .unwrap()
                .get("tool_error")
                .is_none()
        );
    }
    assert_eq!(messages[1].tool_name.as_deref(), Some("patch"));
    assert_eq!(messages[5].tool_name.as_deref(), Some("build"));
}

#[test]
fn pi_results_keep_only_their_own_name_and_explicit_error() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let archive = pool(root);
    let registry = AgentSessionProviderRegistry::new(root.into()).without_environment_overrides();
    let path = root.join(".pi/agent/sessions/project/tools.jsonl");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let data = r#"{"type":"message","message":{"role":"assistant","content":[{"type":"text","text":"  explanation"},{"type":"toolCall","name":"other"}]}}
{"type":"message","message":{"role":"toolResult","toolName":"read","isError":true,"content":[{"type":"text","text":"  ok\n"}]}}
{"type":"message","message":{"role":"toolResult","isError":false,"content":[{"type":"text","text":"error"}]}}
{"type":"message","message":{"role":"toolResult","isError":"true","content":[{"type":"text","text":"failed"}]}}"#;
    fs::write(&path, data).unwrap();
    refresh::refresh_archive_with_registry(&archive, &registry).unwrap();
    let list = list_sessions(&archive, Default::default()).unwrap();
    let id = &list.items[0].archive_id;
    let detail = get_detail_with_registry(&archive, &registry, id, None, None).unwrap();
    let messages = &detail.page.messages;
    assert_eq!(messages.len(), 4);
    assert!(messages[0].role == "assistant" && messages[0].content == "  explanation");
    assert!(messages[1].role == "tool" && messages[1].content == "  ok\n");
    assert!(messages[1].tool_name.as_deref() == Some("read"));
    assert!(messages[2..].iter().all(|m| m.tool_name.is_none()));
    assert_eq!(
        messages.iter().map(|m| m.tool_error).collect::<Vec<_>>(),
        [None, Some(true), Some(false), None]
    );
    let wire = serde_json::to_value(&messages[1]).unwrap();
    assert!(wire.get("tool_error").is_none());
    assert!(fs::read(path).unwrap() == data.as_bytes());
}

#[test]
fn result_blocks_keep_the_error_and_text_without_borrowing_the_call() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let archive = pool(root);
    let registry = AgentSessionProviderRegistry::new(root.into()).without_environment_overrides();
    let path = root.join(".claude/projects/demo/results.jsonl");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let data = r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"before"},{"type":"tool_use","name":"other","is_error":true},{"type":"text","text":"after"}]}}
{"type":"user","message":{"role":"user","content":[{"type":"tool_result","is_error":true,"content":[{"type":"text","text":"\tline\n\n  行"}]}]}}
{"type":"tool_result","tool_name":"build","is_error":true,"content":"ok"}"#;
    fs::write(path, data).unwrap();
    refresh::refresh_archive_with_registry(&archive, &registry).unwrap();
    let list = list_sessions(&archive, Default::default()).unwrap();
    let id = &list.items[0].archive_id;
    let detail = get_detail_with_registry(&archive, &registry, id, None, None).unwrap();
    let messages = &detail.page.messages;
    assert_eq!(messages.len(), 3);
    assert!(messages[0].role == "assistant" && messages[0].content == "before\nafter");
    assert_eq!(messages[0].tool_error, None);
    assert!(messages[1].role == "tool" && messages[1].content == "\tline\n\n  行");
    assert!(messages[1].tool_name.is_none());
    assert!(messages[1..].iter().all(|m| m.tool_error == Some(true)));
}
