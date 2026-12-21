use super::*;

fn matches(pool: &DbPool, query: &str) -> usize {
    list_sessions(
        pool,
        SessionListRequest {
            query: Some(query.into()),
            ..Default::default()
        },
    )
    .unwrap()
    .items
    .len()
}

#[test]
fn blank_directories_do_not_hide_the_next_visible_candidate() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".pi/agent/sessions/p/a.jsonl",
        r#"{"cwd":" ","session":{"cwd":"/visible/same"}}
{"role":"user","cwd":"/later","content":"task"}"#,
    );
    write(
        tmp.path(),
        ".codex/sessions/b.jsonl",
        r#"{"type":"session_meta","payload":{"cwd":" "},"cwd":" ","session":{"cwd":" "}}
{"role":"user","cwd":"/visible/next","content":"task"}"#,
    );
    write(
        tmp.path(),
        ".local/share/opencode/storage/session/p/c.json",
        r#"{"id":"c","cwd":"  ","directory":"/visible/bundle"}"#,
    );
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .upserted,
        3
    );
    assert_eq!(
        [
            "/visible/same",
            "/visible/next",
            "/visible/bundle",
            "/later"
        ]
        .map(|q| matches(&pool, q)),
        [1, 1, 1, 0]
    );
}

#[test]
fn kimi_activity_follows_only_visible_result_layers() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".kimi/sessions/project/wire.jsonl",
        r#"{"type":"context.append_loop_event","event":{"type":"tool.result","output":"actual","result":{"role":"analysis","timestamp":200}}}
{"message":{"type":"ToolResult","payload":{"return_value":{"output":"actual","timestamp":100}},"result":{"type":"tool_call","timestamp":300}}}
{"type":"context.append_loop_event","event":{"type":"tool.result","part":{"type":"reasoning","timestamp":400},"result":{"timestamp":125,"output":"actual"}}}
{"type":"context.append_loop_event","event":{"type":"tool.result","payload":{"type":"tool_call","timestamp":500},"result":{"timestamp":120,"output":"actual"}}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = list_sessions(&pool, Default::default())
        .unwrap()
        .items
        .remove(0);
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert!(detail.page.messages.iter().all(|m| m.content == "actual"));
    assert_eq!(
        detail
            .page
            .messages
            .iter()
            .map(|m| m.timestamp.map(|t| t.timestamp()))
            .collect::<Vec<_>>(),
        [None, Some(100), Some(125), Some(120)]
    );
    assert_eq!(row.updated_at.timestamp(), 125);
}

#[test]
fn kimi_private_envelopes_do_not_publish_search_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    for (id, private) in [
        (
            "wire",
            json!({"message":{"type":"TurnBegin","payload":{"type":"credentials","user_input":"hidden"}}}),
        ),
        (
            "loop",
            json!({"type":"context.append_loop_event","event":{"role":"analysis","type":"content.part"}}),
        ),
        (
            "nested",
            json!({"type":"context.append_loop_event","event":{"type":"tool.result","payload":{"type":"auth"}}}),
        ),
        (
            "part",
            json!({"type":"context.append_loop_event","event":{"type":"content.part","part":{"role":"reasoning","type":"text","text":"hidden"}}}),
        ),
    ] {
        let mut record = private;
        record["title"] = json!("excluded-title");
        record["cwd"] = json!("/excluded-path");
        let visible = json!({"type":"turn.prompt","input":"visible-task","cwd":"/visible-path"});
        write(
            tmp.path(),
            &format!(".kimi/sessions/{id}/wire.jsonl"),
            &format!("{record}\n{visible}"),
        );
    }
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .upserted,
        4
    );
    assert_eq!(
        [
            "excluded-title",
            "excluded-path",
            "visible-task",
            "visible-path"
        ]
        .map(|q| matches(&pool, q)),
        [0, 0, 4, 4]
    );
}
