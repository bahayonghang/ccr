use super::{selected_visibility::archived, *};

// 已选择具名输出；另一字段可补报错，但不能改变正文、活动或截断读数。
fn check_owners(cases: &[(serde_json::Value, bool)]) {
    for (file, first) in [
        (
            ".pi/agent/sessions/p/events.jsonl",
            json!({"role":"user","content":"request","timestamp":1}),
        ),
        (
            ".kimi/sessions/p/wire.jsonl",
            json!({"type":"turn.prompt","input":"request","timestamp":1}),
        ),
    ] {
        let mut records = vec![first.to_string()];
        for (branch, _) in cases {
            let mut result = json!({"name":"read","timestamp":10,"output":"kept","content":branch});
            if file.starts_with(".kimi/") {
                result["type"] = json!("ToolResult");
                result = json!({"message":result});
            } else {
                result["role"] = json!("tool");
            }
            records.push(result.to_string());
        }
        let detail = archived(file, &records.join("\n"), "request", 10);
        assert_eq!(detail.page_tool_messages, cases.len());
        let results = &detail.page.messages[1..];
        assert!(results.iter().all(|m| m.content == "kept"
            && !m.clipped
            && m.tool_error == Some(true)
            && m.timestamp.unwrap().timestamp() == 10));
        assert_eq!(
            results
                .iter()
                .map(|m| m.tool_name.as_deref() == Some("read"))
                .collect::<Vec<_>>(),
            cases.iter().map(|(_, named)| *named).collect::<Vec<_>>()
        );
        assert!(
            results
                .iter()
                .all(|m| m.tool_name.as_deref().is_none_or(|name| name == "read"))
        );
    }
}

#[test]
fn repeated_error_on_a_sole_anonymous_return_keeps_its_own_enclosing_name() {
    let error = json!({"type":"tool_result", "isError":true});
    let branch = |inner| json!({"role":"tool","name":"read","content":{"role":"tool","is_error":true,"content":inner}});
    check_owners(&[
        (branch(error.clone()), true),
        (
            branch(json!({"role":"tool","is_error":true,"content":[error]})),
            true,
        ),
        (
            branch(json!({"type":"tool_result","name":"read","isError":true})),
            true,
        ),
        (
            branch(json!({"type":"tool_result","name":"write","isError":true})),
            false,
        ),
        (branch(json!([error, error])), false),
    ]);
}

#[test]
fn discarded_success_still_blocks_a_sibling_error_from_inheriting_the_wrapper_name() {
    let error = json!({"type":"tool_result","is_error":true});
    let branch =
        |other| json!({"role":"tool","name":"read","timestamp":900,"content":[other,error]});
    check_owners(&[
        (branch(json!({"role":"tool","output":"ok"})), false),
        (
            branch(json!({"role":"tool","content":"x".repeat(300_000),"is_error":false})),
            false,
        ),
        (branch(json!({"role":"tool","output":[]})), false),
        (branch(json!({"role":"tool","content":""})), false),
        (branch(json!({"role":"tool","output":null})), true),
        (
            branch(json!({"role":"tool","output":[{"type":"reasoning","text":"excluded"}]})),
            true,
        ),
        (
            branch(json!({"role":"assistant","content":"excluded","is_error":true})),
            true,
        ),
    ]);
}
