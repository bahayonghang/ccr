use super::*;

#[test]
fn absence_without_any_resolvable_ancestor_cannot_reconcile_live_rows() {
    let archive = tempfile::tempdir().unwrap();
    let (pool, _) = isolated(archive.path());
    // 使用相对的临时根，令祖先链耗尽；不访问离线盘符、网络共享或真实主目录。
    let tmp = tempfile::tempdir_in(".").unwrap();
    let home = Path::new(tmp.path().file_name().unwrap());
    let registry = AgentSessionProviderRegistry::new(home.into()).without_environment_overrides();
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    write(
        home,
        ".pi/agent/sessions/p/events.jsonl",
        r#"{"role":"user","content":"task"}"#,
    );
    assert_eq!(scan().total.upserted, 1);
    let saved = tempfile::tempdir_in(".").unwrap();
    fs::rename(home, saved.path().join("original")).unwrap();
    let failed = scan();
    assert_eq!(failed.missing, 0);
    assert!(failed.total.errors > 0);
    assert!(registry.has_provider_root(AgentSessionAgentId::Pi).is_err());
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    assert_eq!(row.source_state.as_str(), "live");
    fs::create_dir(home).unwrap();
    assert!(!registry.has_provider_root(AgentSessionAgentId::Pi).unwrap());
    assert_eq!(scan().missing, 1);
}

#[test]
fn unchanged_v6_summaries_repair_titles_and_counts_once_without_replacing_siblings() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let data = r#"{"role":"user","content":[{"role":"reasoning","content":"hidden"},"task",{"type":"tool_result","text":"result"}]}"#;
    for home in [".pi", ".omp"] {
        write(
            tmp.path(),
            &format!("{home}/agent/sessions/p/events.jsonl"),
            data,
        );
    }
    let _db = round_three::both_opencode(
        tmp.path(),
        "user",
        &json!({"content":["task",{"type":"tool_result","text":"result"}]}).to_string(),
    );
    let scan = || {
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
    };
    let list = || list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(scan().upserted, 4);
    let ids = || {
        list()
            .into_iter()
            .map(|row| row.archive_id)
            .collect::<Vec<_>>()
    };
    let before = ids();
    // 模拟未发布候选的旧投影，原件、容器指纹和当前 OMP 摘要保持不变。
    let changed = pool.get().unwrap().execute(
        "UPDATE usage_session_archive SET source_stat_hash=file_hash || ':activity-v2:tool-results-v1:transcript-v4:transcript-v5:transcript-v6:display-v1', title='stale',tool_use_count=0 WHERE platform!='omp'",
        [],
    ).unwrap();
    assert_eq!(changed, 3);
    assert_eq!(
        list()
            .iter()
            .filter(|row| row.title.as_deref() == Some("stale"))
            .count(),
        3
    );
    let repaired = scan();
    assert_eq!(
        (repaired.parsed, repaired.upserted, repaired.unchanged),
        (3, 3, 1)
    );
    assert_eq!(ids(), before);
    for row in list() {
        assert!(row.title.as_deref() == Some("task"));
        assert_eq!(row.indexed_counts(), Some((1, 1)));
    }
    let warm = scan();
    assert_eq!((warm.fingerprinted, warm.parsed, warm.unchanged), (0, 0, 4));
}

#[test]
fn opencode_result_names_do_not_come_from_neighboring_calls() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let db = round_three::both_opencode(tmp.path(), "tool", r#"{"type":"tool","tool":"read"}"#);
    let storage = tmp.path().join(".local/share/opencode/storage");
    for (id, result) in [
        (
            "m",
            json!({"type":"tool_result","name":"write","text":"failed","is_error":true}),
        ),
        ("n", json!({"type":"text","text":"anonymous"})),
        (
            "o",
            json!({"type":"tool","tool":"save","state":{"output":"failed","isError":true}}),
        ),
        ("q", json!({"type":"tool_result","is_error":true})),
        ("r", json!({"text":"named", "tool":"inspect"})),
    ] {
        if id != "m" {
            let header = r#"{"role":"tool"}"#;
            write(&storage, &format!("message/s/{id}.json"), header);
            db.execute("INSERT INTO message VALUES(?1,'s',?2,2)", [id, header])
                .unwrap();
            let call = r#"{"type":"tool","tool":"read","state":{"status":"running"}}"#;
            write(&storage, &format!("part/{id}/a{id}.json"), call);
            db.execute(
                "INSERT INTO part VALUES(?1,'s',?2,?3,1)",
                [&format!("a{id}"), id, call],
            )
            .unwrap();
        }
        let part = result.to_string();
        write(&storage, &format!("part/{id}/z{id}.json"), &part);
        db.execute(
            "INSERT INTO part VALUES(?1,'s',?2,?3,2)",
            [&format!("z{id}"), id, &part],
        )
        .unwrap();
    }
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 2);
    for row in rows {
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert_eq!(row.indexed_counts(), Some((5, 5)));
        assert_eq!(
            detail
                .page
                .messages
                .iter()
                .map(|m| (m.tool_name.as_deref(), m.tool_error))
                .collect::<Vec<_>>(),
            [
                (Some("write"), Some(true)),
                (None, None),
                (Some("save"), Some(true)),
                (None, Some(true)),
                (Some("inspect"), None),
            ]
        );
        assert!(detail.page.messages[1].content == "anonymous");
    }
}

#[test]
fn call_payload_names_never_label_a_result_or_contribute_output() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".pi/agent/sessions/p/events.jsonl",
        r#"{"type":"tool_call","payload":{"function":{"name":"read"},"output":"hidden","is_error":true}}
{"type":"message","role":"assistant","content":{"type":"tool_call","payload":{"function":{"name":"write"},"text":"hidden"}}}
{"role":"tool","content":[{"type":"tool_call","name":"other","is_error":true},{"type":"text","text":"anonymous"}]}
{"role":"assistant","toolName":"other","content":["answer",{"type":"tool_result","is_error":true}]}
{"type":"tool_call","payload":{"type":"tool_result","name":"unrelated","is_error":true,"output":"hidden"}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    let messages = &detail.page.messages;
    assert_eq!(row.indexed_counts(), Some((5, 5)));
    assert_eq!(
        messages
            .iter()
            .map(|m| (m.role.as_str(), m.tool_name.as_deref(), m.tool_error))
            .collect::<Vec<_>>(),
        [
            ("tool", Some("read"), None),
            ("assistant", Some("write"), None),
            ("tool", None, None),
            ("assistant", None, Some(true)),
            ("tool", None, None),
        ]
    );
    assert!(messages[0].content.is_empty() && messages[1].content.is_empty());
    assert!(messages[2].content == "anonymous" && messages[3].content == "answer");
    assert!(messages[4].content.is_empty());
}

#[test]
fn tool_output_objects_and_arrays_keep_only_their_own_result_facts() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".pi/agent/sessions/p/events.jsonl",
        r#"{"role":"tool","output":[{"type":"tool_result","is_error":true}]}
{"role":"tool","content":"","output":{"type":"text","text":"  ok\n","is_error":true}}
{"role":"toolResult","output":[{"type":"tool_call","name":"other","is_error":true,"output":"hidden"},{"type":"text","text":"ok"}]}
{"role":"user","content":{"type":"tool_result","output":{"content":[{"type":"tool_result","text":"failure","isError":true}]}}}
{"role":"assistant","content":["answer",{"type":"tool_result","content":{"content":{"type":"tool_result","is_error":true}}}]}
{"role":"tool","output":{"content":[{"role":"reasoning","content":{"type":"tool_result","is_error":true,"text":"hidden"}},"visible"]}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert_eq!(row.indexed_counts(), Some((6, 6)));
    assert_eq!(
        (detail.total_messages, detail.page_tool_messages),
        (Some(6), 6)
    );
    for (message, (role, output, error)) in detail.page.messages.iter().zip([
        ("tool", "", Some(true)),
        ("tool", "  ok\n", None),
        ("tool", "ok", None),
        ("tool", "failure", Some(true)),
        ("assistant", "answer", Some(true)),
        ("tool", "visible", None),
    ]) {
        assert_eq!(message.role, role);
        assert!(message.content == output);
        assert_eq!(message.tool_error, error);
        assert!(message.tool_name.is_none());
    }
    assert_eq!(detail.page.messages[4].output_ranges, Some(vec![]));
}

#[test]
fn output_precedence_does_not_suppress_explicit_errors_in_other_visible_fields() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".pi/agent/sessions/p/events.jsonl",
        r#"{"role":"tool","output":"selected","content":{"content":{"type":"tool_result","isError":true}}}
{"role":"assistant","content":["answer",{"type":"tool_result","content":{"output":[{"type":"tool_result","is_error":true,"text":"nested"}]}}]}
{"role":"tool","output":"selected","content":[{"type":"tool_call","is_error":true},{"role":"reasoning","content":{"type":"tool_result","is_error":true}}]}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    let messages = &detail.page.messages;
    assert_eq!(messages.len(), 3);
    assert!(messages[0].content == "selected" && messages[0].tool_error == Some(true));
    assert!(messages[1].content == "answer\nnested" && messages[1].tool_error == Some(true));
    assert!(messages[2].content == "selected" && messages[2].tool_error.is_none());
}

#[test]
fn kimi_result_layers_project_single_blocks_and_arrays_without_wire_flags() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".kimi/sessions/p/wire.jsonl",
        r#"{"is_error":true,"message":{"type":"ToolResult","payload":{"return_value":{"type":"tool_result","text":"  first\n","name":"read"}}}}
{"type":"context.append_loop_event","event":{"type":"tool.result","result":{"return_value":[{"type":"text","text":"second"},{"content":{"type":"tool_result","is_error":true}}]}}}
{"message":{"type":"ToolResult","payload":{"return_value":{"content":{"type":"tool_result","isError":true}}}}}
{"message":{"type":"ToolResult","payload":{"return_value":{"role":"reasoning","output":"hidden","is_error":true}}}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    let messages = &detail.page.messages;
    assert_eq!(row.indexed_counts(), Some((3, 3)));
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[0].tool_name.as_deref(), Some("read"));
    assert!(messages[0].content == "  first\n" && messages[0].tool_error.is_none());
    assert!(messages[1].content == "second" && messages[1].tool_error == Some(true));
    assert!(messages[2].content.is_empty() && messages[2].tool_error == Some(true));
}

#[test]
fn typed_kimi_return_blocks_cannot_supply_result_metadata_as_singletons() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".kimi/sessions/p/wire.jsonl",
        r#"{"message":{"type":"ToolResult","payload":{"return_value":{"type":"text","text":"ok","name":"not-a-tool","is_error":true}}}}
{"message":{"type":"ToolResult","payload":{"return_value":[{"type":"text","text":"ok","name":"not-a-tool","is_error":true}]}}}
{"message":{"type":"ToolResult","payload":{"return_value":{"type":"input_image","text":"hidden","is_error":true}}}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert_eq!(row.indexed_counts(), Some((2, 2)));
    assert!(
        detail
            .page
            .messages
            .iter()
            .all(|message| message.content == "ok"
                && message.tool_name.is_none()
                && message.tool_error.is_none())
    );
}

#[test]
fn codex_output_accepts_only_visible_typed_text_blocks_and_payload_flags() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".codex/sessions/rollout-blocks.jsonl",
        r#"{"type":"response_item","payload":{"type":"function_call_output","output":{"type":"output_text","text":"one","is_error":true}}}
{"type":"response_item","payload":{"type":"custom_tool_call_output","output":[{"type":"text","text":""},{"type":"text","role":"reasoning","text":"hidden"},{"type":"input_text","text":"two"}]}}
{"type":"response_item","payload":{"type":"function_call_output","output":{"text":"hidden"},"is_error":true}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    let messages = &detail.page.messages;
    assert_eq!(row.indexed_counts(), Some((3, 3)));
    assert!(messages[0].content == "one" && messages[0].tool_error.is_none());
    assert!(messages[1].content == "\ntwo");
    assert!(messages[2].content.is_empty() && messages[2].tool_error == Some(true));
}

#[test]
fn leading_and_trailing_empty_blocks_keep_line_and_output_boundaries() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".pi/agent/sessions/p/events.jsonl",
        r#"{"role":"user","content":[{"type":"text","text":""},{"type":"text","text":"x"}]}
{"role":"tool","output":["",{"type":"output_text","text":"  字"},""]}
{"role":"user","content":["",{"type":"tool_result","content":["","y"]},"z","",{"type":"tool_result","text":"end"},""]}
{"role":"tool","output":"","content":"fallback"}
{"role":"assistant","content":["start",{"type":"tool_result","text":""},"end"]}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    let messages = &detail.page.messages;
    assert_eq!(messages.len(), 5);
    assert!(row.title.as_deref() == Some("x"));
    assert!(messages[0].content == "\nx");
    assert!(messages[1].content == "\n  字\n");
    assert!(messages[2].content == "\n\ny\nz\n\nend\n");
    assert_eq!(messages[2].output_ranges, Some(vec![1..3, 7..10]));
    assert!(messages[3].content == "fallback");
    assert!(messages[4].content == "start\nend");
    assert_eq!(messages[4].output_ranges, Some(vec![]));
}

#[test]
fn result_only_messages_keep_surrounding_blank_blocks_without_inventing_output() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".pi/agent/sessions/p/events.jsonl",
        r#"{"role":"user","content":[{"type":"tool_result","text":"x"},""]}
{"role":"assistant","content":["",{"type":"tool_call","name":"other","text":"hidden"},{"type":"tool_result","name":"read","text":"  "},{"type":"reasoning","text":"hidden"},{"text":"\t"},""]}
{"role":"user","content":[" ",{"type":"tool_result","is_error":true},""]}
{"role":"user","content":"task"}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert!(row.title.as_deref() == Some("task"));
    assert_eq!(row.indexed_counts(), Some((4, 3)));
    assert_eq!(detail.page_tool_messages, 3);
    let messages = &detail.page.messages;
    assert!(messages[..3].iter().all(|m| m.role == "tool"));
    assert!(messages[0].content == "x\n");
    assert!(messages[1].content == "\n  \n\t\n");
    assert_eq!(messages[1].tool_name.as_deref(), Some("read"));
    assert!(messages[2].content.is_empty() && messages[2].tool_error == Some(true));
}

#[test]
fn result_bytes_take_priority_over_blank_prose_at_the_archive_limit() {
    const LIMIT: usize = 256 * 1024;
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let result = |text: &str| json!({"type":"tool_result","text":text});
    let events = [
        json!([result("x"), " ".repeat(LIMIT)]),
        json!(["\u{3000}".repeat(LIMIT / 3), result("字x")]),
        json!(["\t", result("a"), " ".repeat(LIMIT), result("字"), ""]),
        json!([result(&"x".repeat(LIMIT - 2)), ""]),
        json!([result(&"x".repeat(LIMIT - 1)), ""]),
        json!([result(&"x".repeat(LIMIT)), ""]),
        json!([result(&"x".repeat(LIMIT)), "task"]),
    ]
    .map(|content| json!({"role":"user","content":content}).to_string());
    write(
        tmp.path(),
        ".pi/agent/sessions/p/events.jsonl",
        &events.join("\n"),
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    let messages = &detail.page.messages;
    assert_eq!(messages.len(), 7);
    assert!(
        messages[..6]
            .iter()
            .all(|m| m.role == "tool" && m.output_ranges.is_none())
    );
    assert!(messages[0].content.starts_with("x\n"));
    assert!(messages[0].content == format!("x\n{}", " ".repeat(LIMIT - 2)));
    assert!(messages[1].content == format!("{}\n字x", "\u{3000}".repeat((LIMIT - 5) / 3)));
    assert!(messages[2].content == format!("\t\na\n{}\n字", " ".repeat(LIMIT - 8)));
    assert!(messages[3].content == format!("{}\n", "x".repeat(LIMIT - 2)));
    assert!(messages[4].content == format!("{}\n", "x".repeat(LIMIT - 1)));
    assert!(messages[5].content == "x".repeat(LIMIT));
    assert!(messages[6].role == "user" && messages[6].content.ends_with("\ntask"));
    assert!(matches!(
        messages[6].output_ranges.as_deref(),
        Some([range]) if *range == (0..LIMIT - 5)
    ));
    assert!(row.title.as_deref() == Some("task"));
    for (message, clipped) in messages
        .iter()
        .zip([true, true, true, false, false, true, true])
    {
        assert_eq!(message.clipped, clipped, "ordinal {}", message.ordinal);
        assert!(message.content.len() <= LIMIT);
    }
}

#[test]
fn nested_text_blocks_keep_blank_lines_and_stop_at_private_or_call_roles() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".pi/agent/sessions/p/events.jsonl",
        r#"{"role":"tool","output":[{"text":""},{"text":"ok"},{"role":"tool_call","content":{"type":"tool_result","is_error":true,"text":"hidden"}}]}"#,
    );
    write(
        tmp.path(),
        ".kimi/sessions/p/wire.jsonl",
        r#"{"type":"context.append_loop_event","event":{"type":"content.part","part":{"role":"reasoning","type":"text","text":"hidden"}}}
{"message":{"type":"ToolResult","payload":{"return_value":["","ok"]}}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 2);
    for row in rows {
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert_eq!(row.indexed_counts(), Some((1, 1)));
        let message = &detail.page.messages[0];
        assert!(message.content == "\nok" && message.tool_error.is_none());
    }
}

#[test]
fn private_roles_stop_prose_output_names_and_errors_before_descent() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".pi/agent/sessions/p/events.jsonl",
        r#"{"role":"user","content":[{"role":"reasoning","content":["hidden",{"type":"tool_result","name":"private","is_error":true}]},{"type":"text","role":"credentials","text":"hidden"},"task"]}
{"role":"assistant","content":[{"type":"tool_result","role":"analysis","is_error":true,"name":"private"},{"type":"tool_result","output":[{"role":"metadata","content":"hidden"},{"type":"text","text":"visible"}]}]}
{"role":"user","message":{"role":"thinking","content":"hidden"}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert!(row.title.as_deref() == Some("task"));
    assert_eq!(row.indexed_counts(), Some((2, 1)));
    let messages = &detail.page.messages;
    assert_eq!(messages.len(), 2);
    assert!(messages[0].content == "task" && messages[1].content == "visible");
    assert!(
        messages
            .iter()
            .all(|m| m.tool_name.is_none() && m.tool_error.is_none())
    );
}
