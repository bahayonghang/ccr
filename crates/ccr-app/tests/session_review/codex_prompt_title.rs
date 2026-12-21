use super::{json, selected_visibility::archived};

const CODEX: &str = ".codex/sessions/rollout.jsonl";

#[test]
fn rejected_body_is_not_a_title_only_user_record() {
    for field in ["prompt", "content", "text"] {
        let mut record = json!({"role":"user","title":"excluded-call","timestamp":900});
        record[field] = json!([{"type":"function_call","name":"read"}]);
        let request = json!({"role":"user","content":"request","timestamp":10});
        let detail = archived(CODEX, &format!("{record}\n{request}"), "request", 10);
        assert_eq!(detail.total_messages, Some(1));
        assert_eq!(detail.page_tool_messages, 0);
        assert!(detail.page.messages[0].content == "request");
    }

    for (first, name) in [
        (json!({"role":"user","title":"named"}), "named"),
        (
            json!({"message":{"role":"user"},"title":"excluded-call","prompt":[{"type":"function_call","name":"read"}]}),
            "attached",
        ),
    ] {
        let request = json!({"role":"user","title":"attached","timestamp":10,"prompt":[
            {"type":"function_call","name":"read"}, {"type":"input_text","text":"request"}
        ]});
        let detail = archived(CODEX, &format!("{first}\n{request}"), name, 10);
        assert_eq!(detail.total_messages, Some(1));
        assert!(detail.page.messages[0].content == "request");
    }
}
