use super::*;

#[cfg(any(unix, windows))]
#[test]
fn dangling_ancestor_protects_only_the_failed_provider_until_absence_is_proven() {
    #[cfg(unix)]
    use std::os::unix::fs::symlink as link;
    #[cfg(windows)]
    use std::os::windows::fs::symlink_dir as link;
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    let broken = tmp.path().join(".pi/agent");
    let healthy = tmp.path().join(".omp/agent/sessions/p");
    let data = r#"{"role":"user","content":"fixture"}"#;
    write(&broken, "sessions/p/a.jsonl", data);
    assert_eq!(scan().total.upserted, 1);
    let id = list_sessions(&pool, Default::default())
        .unwrap()
        .items
        .remove(0)
        .archive_id;
    fs::rename(&broken, tmp.path().join("saved")).unwrap();
    link(tmp.path().join("absent"), &broken).unwrap();
    write(&healthy, "b.jsonl", data);
    let partial = scan();
    assert_eq!(
        (
            partial.total.errors,
            partial.total.upserted,
            partial.missing
        ),
        (1, 1, 0)
    );
    assert!(registry.has_provider_root(AgentSessionAgentId::Pi).is_err());
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .any(|r| r.archive_id == id && r.source_state.as_str() == "live")
    );
    #[cfg(unix)]
    fs::remove_file(&broken).unwrap();
    #[cfg(windows)]
    fs::remove_dir(&broken).unwrap();
    assert!(!registry.has_provider_root(AgentSessionAgentId::Pi).unwrap());
    assert_eq!(scan().missing, 1);
    fs::rename(tmp.path().join("saved"), broken).unwrap();
    assert_eq!(scan().total.upserted, 1);
    assert_eq!(scan().total.fingerprinted, 0);
}

#[test]
fn json_results_keep_their_identity_across_roles_and_content_shapes() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let data = r#"{"role":"user","content":{"type":"tool_result","text":"out","is_error":true}}
{"role":"tool","content":[{"type":"tool_result"}]}
{"role":"toolResult","content":[{"type":"tool_result","output":"  kept\n","isError":false}]}
{"role":"toolResult","toolName":"read","content":[]}
{"role":"user","content":[{"type":"tool_use","name":"read","text":"hidden","is_error":true}]}
{"role":"assistant","content":[{"type":"tool_use","name":"  ","input":"hidden"},{"type":"text","text":"reply"}]}
{"role":"user","content":[{"type":"tool_result","text":"before"},"task",{"type":"reasoning","text":"hidden"},{"type":"tool_call","text":"hidden","is_error":true},{"type":"tool_result","content":"after"}]}
{"role":"assistant","content":{"type":"text","text":"answer"}}
{"role":"tool","content":{"type":"tool_result","name":"  ","is_error":true}}"#;
    for home in [".pi", ".omp"] {
        write(
            tmp.path(),
            &format!("{home}/agent/sessions/p/events.jsonl"),
            data,
        );
    }
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(scan().total.upserted, 2);
    for row in list_sessions(&pool, Default::default()).unwrap().items {
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        let messages = &detail.page.messages;
        assert_eq!(
            (
                row.title.as_deref() == Some("task"),
                row.indexed_counts(),
                detail.total_messages,
                detail.page_tool_messages
            ),
            (true, Some((9, 7)), Some(9), 7)
        );
        for (message, (role, name, text, error)) in messages.iter().zip([
            ("tool", None, "out", Some(true)),
            ("tool", None, "", None),
            ("tool", None, "  kept\n", Some(false)),
            ("tool", Some("read"), "", None),
            ("user", Some("read"), "", None),
            ("assistant", None, "reply", None),
            ("user", None, "before\ntask\nafter", None),
            ("assistant", None, "answer", None),
            ("tool", None, "", Some(true)),
        ]) {
            assert_eq!(message.role, role);
            assert_eq!(message.tool_name.as_deref(), name);
            assert!(message.content == text);
            assert_eq!(message.tool_error, error);
        }
        assert_eq!(
            messages[6].segments(),
            [("before", true), ("task", false), ("after", true)]
        );
    }
    assert_eq!(scan().total.fingerprinted, 0);
}

#[test]
fn result_wrappers_do_not_borrow_call_names_or_hide_nested_result_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".pi/agent/sessions/p/one.jsonl",
        r#"{"role":"toolResult","toolName":" ","content":[]}
{"role":"tool","content":[{"type":"tool_call","name":"other","output":"hidden","is_error":true},{"type":"tool_result","text":"ok"}]}
{"role":"user","content":{"type":"tool_result","content":{"type":"tool_result","output":"out","is_error":true}}}
{"role":"assistant","content":[{"type":"tool_use","name":" "},{"type":"tool_use","name":"read"},{"type":"text","text":"reply"}]}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert_eq!(row.indexed_counts(), Some((4, 4)));
    let messages = &detail.page.messages;
    assert!(
        messages[..3]
            .iter()
            .all(|m| m.role == "tool" && m.tool_name.is_none())
    );
    assert!(messages[0].content.is_empty());
    assert!(messages[1].content == "ok" && messages[1].tool_error.is_none());
    assert!(messages[2].content == "out" && messages[2].tool_error == Some(true));
    assert_eq!(messages[3].tool_name.as_deref(), Some("read"));
    assert_eq!(messages[3].role, "assistant");
}

#[test]
fn prompt_wrappers_use_only_prose_for_titles_and_preserve_blank_lines() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".kimi/sessions/p/wire.jsonl",
        r#"{"type":"turn.prompt","input":{"type":"tool_result","text":"out","is_error":true}}
{"message":{"type":"TurnBegin","payload":{"user_input":[{"type":"tool_result","text":"first"},"task","","more"]}}}"#,
    );
    write(
        tmp.path(),
        ".pi/agent/sessions/p/one.jsonl",
        r#"{"role":"user","content":{"type":"tool_result","text":"out","is_error":true}}
{"role":"user","content":[{"type":"tool_result","text":"first"},"task","","more"]}"#,
    );
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .upserted,
        2
    );
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert!(rows.iter().all(|row| row.title.as_deref() == Some("task")));
    for row in rows {
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert_eq!(row.indexed_counts(), Some((2, 2)));
        let messages = &detail.page.messages;
        assert_eq!(messages[0].role, "tool");
        assert_eq!(messages[0].tool_error, Some(true));
        assert_eq!(
            messages[1].segments(),
            [("first", true), ("task\n\nmore", false)]
        );
    }
}

#[test]
fn opencode_blank_type_and_role_keep_verified_text_as_unknown() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let db = round_three::both_opencode(tmp.path(), "  ", r#"{"type":"text","text":"owned"}"#);
    let header = r#"{"role":"  ","type":"  "}"#;
    write(
        tmp.path(),
        ".local/share/opencode/storage/message/s/m.json",
        header,
    );
    db.execute("UPDATE message SET data=?1", [header]).unwrap();
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .upserted,
        2
    );
    for row in list_sessions(&pool, Default::default()).unwrap().items {
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert_eq!(detail.page.messages.len(), 1);
        assert_eq!(detail.page.messages[0].role, "unknown");
        assert_eq!(detail.page.messages[0].content, "owned");
        assert_eq!(row.source_fidelity, "partial");
        assert_eq!(detail.total_messages, None);
    }
}

#[test]
fn opencode_untyped_tool_name_alone_preserves_the_assistant_identity() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let _db = round_three::both_opencode(tmp.path(), "assistant", r#"{"tool":"read"}"#);
    let scan = refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(scan.total.upserted, 2);
    for row in list_sessions(&pool, Default::default()).unwrap().items {
        assert_eq!(row.indexed_counts(), Some((1, 1)));
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        let message = &detail.page.messages[0];
        assert_eq!(message.role, "assistant");
        assert_eq!(message.tool_name.as_deref(), Some("read"));
        assert!(message.content.is_empty() && message.tool_error.is_none());
        assert!(message.output_ranges.is_none());
    }
}

#[test]
fn opencode_only_visible_results_supply_output_and_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let db = round_three::both_opencode(
        tmp.path(),
        "tool",
        r#"{"type":"tool","tool":"read","state":{"output":"  ok","is_error":false}}"#,
    );
    let storage = tmp.path().join(".local/share/opencode/storage");
    for (id, header, part) in [
        (
            "n",
            json!({"role":"tool"}),
            json!({"type":"tool","tool":"read","state":{"type":"reasoning","output":"hidden","is_error":true}}),
        ),
        (
            "o",
            json!({"role":"tool"}),
            json!({"type":"tool","tool":"read","state":{"type":"tool_call","output":"hidden","is_error":true}}),
        ),
        (
            "q",
            json!({"role":"tool","type":"tool_call","is_error":true}),
            json!({"type":"tool_call","tool":"read","text":"hidden"}),
        ),
    ] {
        let header = header.to_string();
        let part = part.to_string();
        write(&storage, &format!("message/s/{id}.json"), &header);
        write(&storage, &format!("part/{id}/{id}.json"), &part);
        db.execute("INSERT INTO message VALUES(?1,'s',?2,2)", [id, &header])
            .unwrap();
        db.execute("INSERT INTO part VALUES(?1,'s',?1,?2,2)", [id, &part])
            .unwrap();
    }
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .upserted,
        2
    );
    for row in list_sessions(&pool, Default::default()).unwrap().items {
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        let messages = &detail.page.messages;
        assert_eq!(row.indexed_counts(), Some((4, 4)));
        assert_eq!(messages.len(), 4);
        assert!(
            messages
                .iter()
                .all(|m| m.tool_name.as_deref() == Some("read"))
        );
        assert_eq!(messages[0].content, "  ok");
        assert_eq!(messages[0].tool_error, Some(false));
        assert_eq!(
            messages[1..]
                .iter()
                .map(|m| (m.content.len(), m.tool_error))
                .collect::<Vec<_>>(),
            [(0, None); 3]
        );
    }
}
