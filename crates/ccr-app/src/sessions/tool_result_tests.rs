use super::*;
use std::fs;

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
