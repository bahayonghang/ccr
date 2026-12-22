use super::*;

type Message<'a> = (&'a str, &'a str, Option<&'a str>, Option<bool>);

#[track_caller]
pub(super) fn check(
    header: &str,
    part: serde_json::Value,
    full: bool,
    expected: Option<Message<'_>>,
) {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let _db = round_three::both_opencode(tmp.path(), header, &part.to_string());
    let report = refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!((report.total.errors, report.total.upserted), (0, 2));
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 2);
    let count = u32::from(expected.is_some());
    let tools =
        u32::from(expected.is_some_and(|(role, _, name, _)| role == "tool" || name.is_some()));
    let readings = rows
        .iter()
        .map(|row| {
            let detail =
                get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
            assert_eq!(detail.page.messages.len(), count as usize);
            assert_eq!(detail.page_tool_messages, tools as usize);
            if let Some((role, text, name, error)) = expected {
                let m = &detail.page.messages[0];
                assert!(m.role == role && m.content == text && m.tool_name.as_deref() == name);
                assert!(m.tool_error == error && m.output_ranges.is_none() && !m.clipped);
            }
            (
                row.source_fidelity.as_str(),
                detail.page.fidelity.as_str(),
                row.indexed_counts(),
                detail.total_messages,
            )
        })
        .collect::<Vec<_>>();
    let state = if full { "full" } else { "partial" };
    let reading = (
        state,
        state,
        full.then_some((count, tools)),
        full.then_some(count),
    );
    assert_eq!(readings, [reading; 2]);
}

#[test]
fn neutral_message_content_is_checked_in_every_context() {
    for content in [json!(123), json!([123]), json!({"type":"text","text":null})] {
        let wrapper = json!({"type":"message","content":content});
        for part in [
            json!({"content":wrapper}),
            json!({"role":"tool","output":wrapper}),
            json!({"role":"tool","output":[{"type":"assistant","content":wrapper}]}),
        ] {
            check("assistant", part, false, None);
        }
    }
    check(
        "assistant",
        json!({"type":"tool","state":{"output":[{"type":"message","content":[{}]}]}}),
        false,
        None,
    );
}

#[test]
fn neutral_wrappers_preserve_explicit_results_and_their_owners() {
    let result = json!({"type":"tool_result","name":"read","text":"kept","isError":false});
    let expected = Some(("tool", "kept", Some("read"), Some(false)));
    for (content, full) in [
        (result.clone(), true),
        (json!([{"type":"text","text":null}, result]), false),
    ] {
        let wrapper = json!({"type":"message","content":content,"isError":true,
            "output":[{"type":"tool_result","name":"other","text":"excluded"}]});
        for part in [
            json!({"role":"tool","output":wrapper}),
            json!({"type":"tool","state":{"output":[wrapper]}}),
            json!({"role":"tool","output":{"type":"assistant","name":"other",
                "isError":true,"content":["excluded",wrapper]}}),
        ] {
            check("assistant", part, full, expected);
        }
    }
}

#[test]
fn neutral_content_does_not_expand_the_enclosing_display_permissions() {
    let wrapper = json!({"type":"message","content":"kept","extra":{"text":"excluded"}});
    check(
        "assistant",
        wrapper.clone(),
        true,
        Some(("assistant", "kept", None, None)),
    );
    check(
        "assistant",
        json!({"role":"tool","output":wrapper}),
        true,
        Some(("tool", "kept", None, None)),
    );
    check(
        "assistant",
        json!({"role":"tool","output":{"type":"message","content":[
            {"role":"assistant","name":"other","content":wrapper,"isError":true},
            {"type":"reasoning","content":[{},wrapper]},
            {"type":"tool_call","name":"other","arguments":wrapper,"isError":true},
            {"type":"step-start","content":wrapper}
        ]}}),
        true,
        None,
    );
}

#[test]
fn call_headers_check_non_call_parts_without_borrowing_names_or_output() {
    let call = Some(("tool", "", None, None));
    for damaged in [json!({}), json!({"type":"text","text":null})] {
        check("assistant", damaged.clone(), false, None);
        check("tool_call", damaged, false, call);
    }
    check(
        "tool_call",
        json!({"type":"tool_result","name":"other","text":"excluded","isError":true}),
        true,
        call,
    );
    check(
        "tool_call",
        json!({"type":"reasoning","content":[{}]}),
        true,
        call,
    );
    check("analysis", json!({"type":"text","text":null}), true, None);
}

#[test]
fn neutral_message_empty_arrays_prove_opencode_returns_and_activity() {
    let empty_return = Some(("tool", "", None, None));
    for part in [
        json!({"type":"tool","state":{"output":[]}}),
        json!({"type":"tool","state":{"output":{"type":"message","content":[]}}}),
        json!({"type":"tool","state":{"output":[{"type":"message","content":[]}]}}),
        json!({"role":"tool","output":{"type":"message","content":[]}}),
        json!({"role":"tool","output":{"type":"message","content":{"type":"message","content":[]}}}),
        json!({"role":"tool","output":{"type":"message","content":[],"name":"excluded","isError":true}}),
    ] {
        check("assistant", part, true, empty_return);
    }
    check(
        "assistant",
        json!({"type":"tool","tool":"read","state":{"output":{"type":"message","content":[]}}}),
        true,
        Some(("tool", "", Some("read"), None)),
    );
    check(
        "assistant",
        json!({"type":"tool","state":{"output":["first",{"type":"message","content":[]},"last"]}}),
        true,
        Some(("tool", "first\nlast", None, None)),
    );
    check(
        "assistant",
        json!({"role":"tool","name":"outer","output":[{"type":"message","content":[]},{"type":"tool_result","name":"inner","isError":true}]}),
        true,
        Some(("tool", "", Some("inner"), Some(true))),
    );
    // 非空数组只含私密块、调用或发言人时，以及普通发言中的空数组，都不能证明返回。
    for part in [
        json!({"role":"tool","output":{"type":"message","content":[{"role":"assistant","content":[]}]}}),
        json!({"type":"tool","state":{"output":{"type":"message","content":[{"type":"reasoning","content":[]},{"type":"tool_call","content":[]}]}}}),
        json!({"type":"message","content":[]}),
    ] {
        check("assistant", part, true, None);
    }

    // 同时核实两存储中包装空数组返回可推进最新活动时间，不丢失消息与工具计数。
    for part in [
        json!({"type":"tool","state":{"output":{"type":"message","content":[]}}}),
        json!({"role":"tool","output":{"type":"message","content":[]}}),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let (pool, registry) = isolated(tmp.path());
        let db =
            round_three::both_opencode(tmp.path(), "user", r#"{"type":"text","text":"earlier"}"#);
        let storage = tmp.path().join(".local/share/opencode/storage");
        write(
            &storage,
            "message/s/m.json",
            r#"{"id":"m","role":"user","time":{"created":10}}"#,
        );
        db.execute("UPDATE message SET time_created=10 WHERE id='m'", [])
            .unwrap();
        let next_header = r#"{"id":"n","role":"assistant","time":{"created":20}}"#;
        let next_part = part.to_string();
        write(&storage, "message/s/n.json", next_header);
        write(&storage, "part/n/q.json", &next_part);
        db.execute("INSERT INTO message VALUES('n','s',?1,20)", [next_header])
            .unwrap();
        db.execute("INSERT INTO part VALUES('q','s','n',?1,20)", [&next_part])
            .unwrap();

        let report = refresh_archive_with_registry(&pool, &registry).unwrap();
        assert_eq!((report.total.errors, report.total.upserted), (0, 2));
        let rows = list_sessions(&pool, Default::default()).unwrap().items;
        assert_eq!(rows.len(), 2);
        for row in rows {
            assert_eq!(row.source_fidelity, "full", "{}", row.source_variant);
            assert_eq!(row.indexed_counts(), Some((2, 1)), "{}", row.source_variant);
            assert_eq!(row.updated_at.timestamp(), 20, "{}", row.source_variant);
            let detail =
                get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
            assert_eq!(detail.total_messages, Some(2));
            assert_eq!(detail.page_tool_messages, 1);
            let last = &detail.page.messages[1];
            assert_eq!(last.role, "tool");
            assert!(
                last.content.is_empty() && last.tool_name.is_none() && last.tool_error.is_none()
            );
            assert_eq!(last.timestamp.unwrap().timestamp(), 20);
        }
    }
}

#[test]
fn damaged_text_in_call_and_named_result_blocks_degrades_fidelity() {
    // 2A: 带调用角色的文本块缺字符串 text 必须降级并跳过，不能因 !is_call 免检。
    for part in [
        json!({"type":"text","role":"tool_call","text":null}),
        json!({"type":"text","role":"tool_call","name":"run","text":null}),
        json!({"type":"input_text","role":"function_call","text":123}),
        json!({"type":"output_text","role":"tool_use","text":false}),
        json!({"type":"text","role":"tool_call","text":null,"content":{"type":"tool_result","text":"excluded"}}),
    ] {
        check("assistant", part, false, None);
    }
    check(
        "tool_call",
        json!({"type":"text","role":"tool_call","name":"run","text":null}),
        false,
        Some(("tool", "", None, None)),
    );
    // 正向与隔离对照：有效字符串 text 的调用块不暴露正文，具名调用与私密块不受影响。
    check(
        "assistant",
        json!({"type":"text","role":"tool_call","name":"run","text":"arguments","arguments":{"text":null}}),
        true,
        Some(("assistant", "", Some("run"), None)),
    );
    check(
        "assistant",
        json!({"type":"text","role":"tool_call","text":"arguments"}),
        true,
        None,
    );
    check(
        "assistant",
        json!({"type":"tool_call","name":"run","arguments":{"text":null},"text":null}),
        true,
        Some(("assistant", "", Some("run"), None)),
    );
    check(
        "assistant",
        json!({"type":"text","role":"reasoning","text":null}),
        true,
        None,
    );

    // 2B: 具名结果块（如 {type:'message',role:'tool'} / {type:'tool_result'}）同样消费 text，坏 text 必须降级。
    for part in [
        json!({"type":"message","role":"tool","text":123}),
        json!({"type":"message","role":"tool","text":null}),
        json!({"type":"message","role":"tool","text":{"text":"excluded"}}),
    ] {
        check("assistant", part, false, None);
    }
    check(
        "assistant",
        json!({"type":"message","role":"tool","output":"kept","text":123}),
        false,
        Some(("tool", "kept", None, None)),
    );
    check(
        "assistant",
        json!({"type":"message","role":"tool","content":[],"text":123}),
        false,
        Some(("tool", "", None, None)),
    );
    check(
        "assistant",
        json!({"type":"tool_result","text":123}),
        false,
        Some(("tool", "", None, None)),
    );
    check(
        "assistant",
        json!({"type":"tool_result","content":"kept","text":123}),
        false,
        Some(("tool", "kept", None, None)),
    );
    // 正向对照：合法字符串 text、省略 text 及 type:tool（仅消费 state.output）保持完整。
    check(
        "assistant",
        json!({"type":"message","role":"tool","text":"kept"}),
        true,
        Some(("tool", "kept", None, None)),
    );
    check(
        "assistant",
        json!({"type":"tool_result","text":"kept"}),
        true,
        Some(("tool", "kept", None, None)),
    );
    check(
        "assistant",
        json!({"type":"tool_result","is_error":true}),
        true,
        Some(("tool", "", None, Some(true))),
    );
    check(
        "assistant",
        json!({"type":"tool","role":"tool","text":123,"state":{"output":"kept"}}),
        true,
        Some(("tool", "kept", None, None)),
    );
}

#[test]
fn tool_message_headers_project_empty_arrays_and_legacy_output_without_leaking_wrappers() {
    // 1. role:tool 消息头下，中性包装空数组、无类型空数组及旧 output 均产生可见工具返回并按头归属。
    for (part, expected_body) in [
        (json!({"type":"message","content":[]}), ""),
        (json!({"content":[]}), ""),
        (
            json!({"type":"message","content":{"type":"message","content":[]}}),
            "",
        ),
        (
            json!({"type":"message","content":[],"name":"excluded","toolName":"excluded","isError":true}),
            "",
        ),
        (json!({"output":[]}), ""),
        (json!({"output":{"type":"message","content":[]}}), ""),
        (json!({"output":"ok"}), "ok"),
        (
            json!({"output":"ok","name":"excluded","toolName":"excluded","isError":true}),
            "ok",
        ),
        (
            json!({"output":"","name":"excluded","toolName":"excluded","isError":true}),
            "",
        ),
    ] {
        check(
            "tool",
            part.clone(),
            true,
            Some(("tool", expected_body, None, None)),
        );

        // 同时核实带工具名与无工具名两种头，以及两存储下摘要计数、活动时间与详情一致。
        for (header, expected_name) in [
            (r#"{"id":"n","role":"tool","time":{"created":20}}"#, None),
            (
                r#"{"id":"n","role":"tool","toolName":"read","time":{"created":20}}"#,
                Some("read"),
            ),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let (pool, registry) = isolated(tmp.path());
            let db = round_three::both_opencode(
                tmp.path(),
                "user",
                r#"{"type":"text","text":"earlier"}"#,
            );
            let storage = tmp.path().join(".local/share/opencode/storage");
            write(
                &storage,
                "message/s/m.json",
                r#"{"id":"m","role":"user","time":{"created":10}}"#,
            );
            db.execute("UPDATE message SET time_created=10 WHERE id='m'", [])
                .unwrap();
            let next_part = part.to_string();
            write(&storage, "message/s/n.json", header);
            write(&storage, "part/n/q.json", &next_part);
            db.execute("INSERT INTO message VALUES('n','s',?1,20)", [header])
                .unwrap();
            db.execute("INSERT INTO part VALUES('q','s','n',?1,20)", [&next_part])
                .unwrap();

            let report = refresh_archive_with_registry(&pool, &registry).unwrap();
            assert_eq!((report.total.errors, report.total.upserted), (0, 2));
            let rows = list_sessions(&pool, Default::default()).unwrap().items;
            assert_eq!(rows.len(), 2);
            for row in rows {
                assert_eq!(row.source_fidelity, "full", "{}", row.source_variant);
                assert_eq!(row.indexed_counts(), Some((2, 1)), "{}", row.source_variant);
                assert_eq!(row.updated_at.timestamp(), 20, "{}", row.source_variant);
                let detail =
                    get_detail_with_registry(&pool, &registry, &row.archive_id, None, None)
                        .unwrap();
                assert_eq!(detail.total_messages, Some(2));
                assert_eq!(detail.page_tool_messages, 1);
                let last = &detail.page.messages[1];
                assert_eq!(last.role, "tool");
                assert_eq!(last.content, expected_body);
                assert_eq!(last.tool_name.as_deref(), expected_name);
                assert!(last.tool_error.is_none() && last.output_ranges.is_none() && !last.clipped);
                assert_eq!(last.timestamp.unwrap().timestamp(), 20);
            }
        }
    }

    // 2. 同消息多片段：空数组不添行也不抢占归属；不同独立结果冲突时退回通用角色。
    for (parts, expected_body, expected_name, expected_error) in [
        (
            vec![
                json!({"type":"message","content":[]}),
                json!({"type":"text","text":"hello"}),
            ],
            "hello",
            Some("read"),
            None,
        ),
        (
            vec![
                json!({"type":"message","content":[]}),
                json!({"type":"tool_result","name":"inner","isError":true}),
            ],
            "",
            Some("inner"),
            Some(true),
        ),
        (
            vec![
                json!({"output":"first"}),
                json!({"type":"tool_result","name":"inner","text":"second","isError":true}),
            ],
            "first\nsecond",
            None,
            Some(true),
        ),
        (
            vec![
                json!({"type":"tool","tool":"neighbor"}),
                json!({"type":"message","content":[]}),
            ],
            "",
            Some("read"),
            None,
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let (pool, registry) = isolated(tmp.path());
        let first = parts[0].to_string();
        let db = round_three::both_opencode(tmp.path(), "tool", &first);
        let storage = tmp.path().join(".local/share/opencode/storage");
        let header = r#"{"id":"m","role":"tool","toolName":"read","time":{"created":20}}"#;
        write(&storage, "message/s/m.json", header);
        db.execute(
            "UPDATE message SET data=?1, time_created=20 WHERE id='m'",
            [header],
        )
        .unwrap();
        for (idx, part) in parts.iter().enumerate().skip(1) {
            let pid = format!("q{idx}");
            let raw = part.to_string();
            write(&storage, &format!("part/m/{pid}.json"), &raw);
            db.execute(
                "INSERT INTO part VALUES(?1,'s','m',?2,20)",
                [pid.as_str(), raw.as_str()],
            )
            .unwrap();
        }
        let report = refresh_archive_with_registry(&pool, &registry).unwrap();
        assert_eq!((report.total.errors, report.total.upserted), (0, 2));
        let rows = list_sessions(&pool, Default::default()).unwrap().items;
        assert_eq!(rows.len(), 2);
        for row in rows {
            assert_eq!(row.source_fidelity, "full");
            assert_eq!(row.indexed_counts(), Some((1, 1)));
            let detail =
                get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
            assert_eq!(detail.total_messages, Some(1));
            assert_eq!(detail.page_tool_messages, 1);
            let msg = &detail.page.messages[0];
            assert_eq!(msg.role, "tool");
            assert_eq!(msg.content, expected_body);
            assert_eq!(msg.tool_name.as_deref(), expected_name);
            assert_eq!(msg.tool_error, expected_error);
        }
    }

    // 3. 负对照：普通发言人头（user/assistant/unknown）空数组不生成消息；工具头纯私密/调用数组不作为返回。
    for role in ["user", "assistant", "unknown"] {
        for part in [
            json!({"type":"message","content":[]}),
            json!({"content":[]}),
        ] {
            check(role, part, true, None);
        }
    }
    for part in [
        json!({"type":"message","content":[{"type":"reasoning"}]}),
        json!({"output":[{"type":"reasoning"}]}),
        json!({"output":[{"type":"tool_call","name":"run","content":[]}]}),
    ] {
        check("tool", part.clone(), true, None);
        let tmp = tempfile::tempdir().unwrap();
        let (pool, registry) = isolated(tmp.path());
        let raw = part.to_string();
        let db = round_three::both_opencode(tmp.path(), "tool", &raw);
        let header = r#"{"id":"m","role":"tool","toolName":"read","time":{"created":20}}"#;
        write(
            tmp.path(),
            ".local/share/opencode/storage/message/s/m.json",
            header,
        );
        db.execute("UPDATE message SET data=?1 WHERE id='m'", [header])
            .unwrap();
        let report = refresh_archive_with_registry(&pool, &registry).unwrap();
        assert_eq!((report.total.errors, report.total.upserted), (0, 2));
        let rows = list_sessions(&pool, Default::default()).unwrap().items;
        assert_eq!(rows.len(), 2);
        for row in rows {
            assert_eq!(row.source_fidelity, "full");
            assert_eq!(row.indexed_counts(), Some((0, 0)));
            let detail =
                get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
            assert!(detail.page.messages.is_empty());
        }
    }
}

fn assert_invalid_part_type_matrix(bad_types: &[serde_json::Value]) {
    for bad_type in bad_types {
        for header in ["assistant", "user", "tool"] {
            check(
                header,
                json!({"type": bad_type, "text": "hello"}),
                false,
                None,
            );
        }
        for header in ["assistant", "tool"] {
            for part in [
                json!({"type": bad_type}),
                json!({"type": bad_type, "content": "hello"}),
                json!({"type": bad_type, "output": "hello"}),
            ] {
                check(header, part, false, None);
            }
        }
        for part in [
            json!({"type": bad_type, "role": "tool", "output": "hello"}),
            json!({"role": "tool", "output": {"type": bad_type, "output": "hello"}}),
            json!({"role": "tool", "output": {"type": bad_type, "output": []}}),
            json!({"type": "tool", "state": {"type": bad_type, "output": "hello"}}),
            json!({"type": "tool", "state": {"type": bad_type, "output": "hello", "isError": true}}),
            json!({"type": "tool", "state": {"type": bad_type, "isError": true}}),
            json!({"type": bad_type, "role": "tool_call", "name": "run"}),
        ] {
            check("assistant", part, false, None);
        }
        // type:tool 外层合法时，损坏的 state 仅降级并屏蔽输出与错误标志，同时保留外层调用名。
        for header in ["assistant", "tool"] {
            for part in [
                json!({"type": "tool", "tool": "run", "state": {"type": bad_type, "output": "hello", "isError": true}}),
                json!({"type": "tool", "tool": "run", "state": {"type": bad_type, "isError": true}}),
            ] {
                check(header, part, false, Some((header, "", Some("run"), None)));
            }
        }
        check(
            "tool_call",
            json!({"type": bad_type, "role": "tool_call", "name": "run"}),
            false,
            Some(("tool", "", None, None)),
        );
    }
}

#[test]
fn non_string_part_types_degrade_instead_of_certifying_full_zero() {
    assert_invalid_part_type_matrix(&[json!(123), json!(true)]);
    for bad_type in [json!(false), json!([]), json!({})] {
        check(
            "assistant",
            json!({"type": bad_type, "text": "hello"}),
            false,
            None,
        );
        check(
            "assistant",
            json!({"role": "tool", "output": {"type": bad_type, "output": "hello"}}),
            false,
            None,
        );
        check(
            "tool",
            json!({"type": bad_type, "content": "hello"}),
            false,
            None,
        );
    }
}

#[test]
fn blank_part_types_degrade_instead_of_certifying_full_zero() {
    assert_invalid_part_type_matrix(&[json!(""), json!("   ")]);
}

#[test]
fn null_type_legacy_and_partial_recovery_preserve_fidelity() {
    // 正向对照：缺失或 null 的 type 仍按无类型 legacy 统一校验与投影。
    check(
        "assistant",
        json!({"type": null, "text": "hello"}),
        true,
        Some(("assistant", "hello", None, None)),
    );
    check(
        "user",
        json!({"type": null, "text": "hello"}),
        true,
        Some(("user", "hello", None, None)),
    );
    check(
        "tool",
        json!({"type": null, "text": "hello"}),
        true,
        Some(("tool", "hello", None, None)),
    );
    check(
        "assistant",
        json!({"type": null, "content": "hello"}),
        true,
        Some(("assistant", "hello", None, None)),
    );
    check(
        "tool",
        json!({"type": null, "output": "hello"}),
        true,
        Some(("tool", "hello", None, None)),
    );
    check(
        "tool",
        json!({"type": null, "output": []}),
        true,
        Some(("tool", "", None, None)),
    );
    check(
        "assistant",
        json!({"role": "tool", "output": {"type": null, "output": "hello"}}),
        true,
        Some(("tool", "hello", None, None)),
    );
    check(
        "assistant",
        json!({"role": "tool", "output": {"type": null, "output": []}}),
        true,
        Some(("tool", "", None, None)),
    );
    check(
        "assistant",
        json!({"type": null, "role": "tool_call", "name": "run"}),
        true,
        Some(("assistant", "", Some("run"), None)),
    );
    check("assistant", json!({"type": null}), false, None);

    // 局部恢复与私密/非展示步对照：坏 type 不阻断健康兄弟块，私密角色与具名非展示步仍为完整空。
    check(
        "assistant",
        json!({"content": [
            {"type": 123, "text": "dropped"},
            {"type": "", "text": "dropped"},
            {"type": "   ", "text": "dropped"},
            {"type": null, "text": "kept"}
        ]}),
        false,
        Some(("assistant", "kept", None, None)),
    );
    check(
        "tool",
        json!({"output": [
            {"type": "", "output": "dropped"},
            {"type": 123, "text": "dropped"},
            {"type": null, "output": "kept"}
        ]}),
        false,
        Some(("tool", "kept", None, None)),
    );
    check(
        "assistant",
        json!({"type": 123, "role": "reasoning", "text": "hidden"}),
        true,
        None,
    );
    check(
        "assistant",
        json!({"type": "", "role": "analysis", "content": "hidden"}),
        true,
        None,
    );
    check("assistant", json!({"type": "step-start"}), true, None);
}

#[test]
fn tool_message_output_fields_preserve_plain_text_ownership_in_both_stores() {
    let named_header = r#"{"id":"m","role":"tool","toolName":"read","time":{"created":20}}"#;
    let anon_header = r#"{"id":"m","role":"tool","time":{"created":20}}"#;

    let run_case = |header: &str,
                    part: serde_json::Value,
                    expected_body: &str,
                    expected_name: Option<&str>,
                    expected_error: Option<bool>| {
        let tmp = tempfile::tempdir().unwrap();
        let (pool, registry) = isolated(tmp.path());
        let raw = part.to_string();
        let db = round_three::both_opencode(tmp.path(), "tool", &raw);
        let storage = tmp.path().join(".local/share/opencode/storage");
        write(&storage, "message/s/m.json", header);
        db.execute(
            "UPDATE message SET data=?1, time_created=20 WHERE id='m'",
            [header],
        )
        .unwrap();

        let report = refresh_archive_with_registry(&pool, &registry).unwrap();
        assert_eq!((report.total.errors, report.total.upserted), (0, 2));
        let rows = list_sessions(&pool, Default::default()).unwrap().items;
        assert_eq!(rows.len(), 2);
        for row in rows {
            assert_eq!(row.source_fidelity, "full", "{}", row.source_variant);
            assert_eq!(row.indexed_counts(), Some((1, 1)), "{}", row.source_variant);
            assert_eq!(row.updated_at.timestamp(), 20, "{}", row.source_variant);
            let detail =
                get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
            assert_eq!(detail.total_messages, Some(1));
            assert_eq!(detail.page_tool_messages, 1);
            let msg = &detail.page.messages[0];
            assert_eq!(msg.role, "tool");
            assert_eq!(msg.content, expected_body);
            assert_eq!(
                msg.tool_name.as_deref(),
                expected_name,
                "header={header} part={part} variant={}",
                row.source_variant
            );
            assert_eq!(msg.tool_error, expected_error);
            assert_eq!(msg.timestamp.unwrap().timestamp(), 20);
        }
    };

    // 1. 同数组混合普通文本与独立 tool_result（content 与 output 两条字段路径，具名与匿名头）。
    let mixed =
        json!(["first", {"type":"tool_result","name":"inner","text":"second","isError":true}]);
    for header in [named_header, anon_header] {
        for part in [json!({"content": mixed}), json!({"output": mixed})] {
            run_case(header, part, "first\nsecond", None, Some(true));
        }
    }

    // 2. 普通文本块自带显式 toolName/tool：与具名头冲突时退回 None，匿名头下保留自身名称。
    for part in [
        json!({"content":[{"type":"text","toolName":"write","text":"fragment"}]}),
        json!({"output":[{"type":"text","toolName":"write","text":"fragment"}]}),
        json!({"content":{"type":"text","toolName":"write","text":"fragment"}}),
        json!({"output":{"type":"text","tool":"write","text":"fragment"}}),
    ] {
        run_case(named_header, part, "fragment", None, None);
    }
    for part in [
        json!({"content":[{"type":"text","toolName":"inspect","text":"named"}]}),
        json!({"output":[{"type":"text","toolName":"inspect","text":"named"}]}),
        json!({"content":{"type":"text","tool":"inspect","text":"named"}}),
        json!({"output":{"type":"text","toolName":"inspect","text":"named"}}),
    ] {
        run_case(anon_header, part, "named", Some("inspect"), None);
    }

    // 3. 弃选字段与被正文胜出的空字段不污染已选正文的普通文本归属。
    for part in [
        json!({"output":"kept","content":{"type":"text","toolName":"write","text":"discarded"}}),
        json!({"output":{"type":"text","toolName":"write","text":""},"content":"kept"}),
    ] {
        run_case(named_header, part, "kept", Some("read"), None);
    }
}

#[test]
fn tool_typed_headers_preserve_empty_array_results_and_header_ownership_in_both_stores() {
    let headers = [
        (
            r#"{"id":"n","role":"tool","type":"tool","time":{"created":20}}"#,
            None,
        ),
        (
            r#"{"id":"n","role":"tool","type":"tool","toolName":"read","time":{"created":20}}"#,
            Some("read"),
        ),
        (
            r#"{"id":"n","role":"tool","type":"tool","toolName":"read","isError":true,"time":{"created":20}}"#,
            Some("read"),
        ),
    ];
    let parts = [
        (json!({"type":"message","content":[]}), ""),
        (json!({"content":[]}), ""),
        (json!({"output":[]}), ""),
        (json!({"output":{"type":"message","content":[]}}), ""),
        (json!({"output":""}), ""),
        (json!({"output":"ok"}), "ok"),
        (json!({"type":"text","text":"ok"}), "ok"),
    ];

    for (header, expected_name) in headers {
        for (part, expected_body) in &parts {
            let tmp = tempfile::tempdir().unwrap();
            let (pool, registry) = isolated(tmp.path());
            let db = round_three::both_opencode(
                tmp.path(),
                "user",
                r#"{"type":"text","text":"earlier"}"#,
            );
            let storage = tmp.path().join(".local/share/opencode/storage");
            write(
                &storage,
                "message/s/m.json",
                r#"{"id":"m","role":"user","time":{"created":10}}"#,
            );
            db.execute("UPDATE message SET time_created=10 WHERE id='m'", [])
                .unwrap();
            let next_part = part.to_string();
            write(&storage, "message/s/n.json", header);
            write(&storage, "part/n/q.json", &next_part);
            db.execute("INSERT INTO message VALUES('n','s',?1,20)", [header])
                .unwrap();
            db.execute("INSERT INTO part VALUES('q','s','n',?1,20)", [&next_part])
                .unwrap();

            let report = refresh_archive_with_registry(&pool, &registry).unwrap();
            assert_eq!((report.total.errors, report.total.upserted), (0, 2));
            let rows = list_sessions(&pool, Default::default()).unwrap().items;
            assert_eq!(rows.len(), 2);
            for row in rows {
                assert_eq!(row.source_fidelity, "full", "{}", row.source_variant);
                assert_eq!(
                    row.indexed_counts(),
                    Some((2, 1)),
                    "header={header} part={part} variant={}",
                    row.source_variant
                );
                assert_eq!(row.updated_at.timestamp(), 20, "{}", row.source_variant);
                let detail =
                    get_detail_with_registry(&pool, &registry, &row.archive_id, None, None)
                        .unwrap();
                assert_eq!(detail.total_messages, Some(2));
                assert_eq!(detail.page_tool_messages, 1);
                let last = &detail.page.messages[1];
                assert_eq!(last.role, "tool");
                assert_eq!(last.content, *expected_body);
                assert_eq!(
                    last.tool_name.as_deref(),
                    expected_name,
                    "header={header} part={part} variant={}",
                    row.source_variant
                );
                assert!(last.tool_error.is_none() && last.output_ranges.is_none() && !last.clipped);
                assert_eq!(last.timestamp.unwrap().timestamp(), 20);
            }
        }
    }

    // 独立单消息核对：不得静默丢弃并认证 Full / 0。
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let part = r#"{"type":"message","content":[]}"#;
    let db = round_three::both_opencode(tmp.path(), "tool", part);
    let storage = tmp.path().join(".local/share/opencode/storage");
    let header = r#"{"id":"m","role":"tool","type":"tool","time":{"created":20}}"#;
    write(&storage, "message/s/m.json", header);
    db.execute(
        "UPDATE message SET data=?1, time_created=20 WHERE id='m'",
        [header],
    )
    .unwrap();
    let report = refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!((report.total.errors, report.total.upserted), (0, 2));
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert_eq!(row.source_fidelity, "full");
        assert_eq!(row.indexed_counts(), Some((1, 1)));
        assert_eq!(row.updated_at.timestamp(), 20);
    }
}

#[test]
fn neutral_message_wrappers_never_leak_tool_name_or_advance_activity_in_both_stores() {
    let assert_suppressed = |header_m: &str, header_n: &str, part: &serde_json::Value| {
        let raw = part.to_string();

        // 1. 独立消息：必须为 Full / (0, 0)，不发射消息、不泄露 excluded。
        let tmp = tempfile::tempdir().unwrap();
        let (pool, registry) = isolated(tmp.path());
        let db = round_three::both_opencode(tmp.path(), "tool", &raw);
        let storage = tmp.path().join(".local/share/opencode/storage");
        write(&storage, "message/s/m.json", header_m);
        db.execute(
            "UPDATE message SET data=?1, time_created=20 WHERE id='m'",
            [header_m],
        )
        .unwrap();
        let report = refresh_archive_with_registry(&pool, &registry).unwrap();
        assert_eq!((report.total.errors, report.total.upserted), (0, 2));
        let rows = list_sessions(&pool, Default::default()).unwrap().items;
        assert_eq!(rows.len(), 2);
        for row in rows {
            assert_eq!(row.source_fidelity, "full", "{}", row.source_variant);
            assert_eq!(
                row.indexed_counts(),
                Some((0, 0)),
                "header={header_m} part={part} variant={}",
                row.source_variant
            );
            let detail =
                get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
            assert_eq!(detail.total_messages, Some(0));
            assert_eq!(detail.page_tool_messages, 0);
            assert!(detail.page.messages.is_empty());
        }

        // 2. 紧跟较早用户消息后：不得推进活动时间（保持 10 而非 20）或增加消息数。
        let tmp = tempfile::tempdir().unwrap();
        let (pool, registry) = isolated(tmp.path());
        let db =
            round_three::both_opencode(tmp.path(), "user", r#"{"type":"text","text":"earlier"}"#);
        let storage = tmp.path().join(".local/share/opencode/storage");
        write(
            &storage,
            "message/s/m.json",
            r#"{"id":"m","role":"user","time":{"created":10}}"#,
        );
        db.execute("UPDATE message SET time_created=10 WHERE id='m'", [])
            .unwrap();
        write(&storage, "message/s/n.json", header_n);
        write(&storage, "part/n/q.json", &raw);
        db.execute("INSERT INTO message VALUES('n','s',?1,20)", [header_n])
            .unwrap();
        db.execute("INSERT INTO part VALUES('q','s','n',?1,20)", [&raw])
            .unwrap();
        let report = refresh_archive_with_registry(&pool, &registry).unwrap();
        assert_eq!((report.total.errors, report.total.upserted), (0, 2));
        let rows = list_sessions(&pool, Default::default()).unwrap().items;
        assert_eq!(rows.len(), 2);
        for row in rows {
            assert_eq!(row.source_fidelity, "full", "{}", row.source_variant);
            assert_eq!(row.indexed_counts(), Some((1, 0)), "{}", row.source_variant);
            assert_eq!(
                row.updated_at.timestamp(),
                10,
                "header={header_n} part={part} variant={}",
                row.source_variant
            );
            let detail =
                get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
            assert_eq!(detail.total_messages, Some(1));
            assert_eq!(detail.page_tool_messages, 0);
            assert_eq!(detail.page.messages.len(), 1);
            assert_eq!(detail.page.messages[0].role, "user");
            assert!(detail.page.messages[0].tool_name.is_none());
        }
    };

    for (header_m, header_n) in [
        (
            r#"{"id":"m","role":"tool","time":{"created":20}}"#,
            r#"{"id":"n","role":"tool","time":{"created":20}}"#,
        ),
        (
            r#"{"id":"m","role":"tool","toolName":"read","time":{"created":20}}"#,
            r#"{"id":"n","role":"tool","toolName":"read","time":{"created":20}}"#,
        ),
        (
            r#"{"id":"m","role":"tool","type":"tool","time":{"created":20}}"#,
            r#"{"id":"n","role":"tool","type":"tool","time":{"created":20}}"#,
        ),
        (
            r#"{"id":"m","role":"tool","type":"tool","toolName":"read","time":{"created":20}}"#,
            r#"{"id":"n","role":"tool","type":"tool","toolName":"read","time":{"created":20}}"#,
        ),
    ] {
        for part in [
            json!({"type":"message","content":[{"type":"reasoning"}],"toolName":"excluded"}),
            json!({"type":"message","content":[{"type":"step-start"}],"toolName":"excluded"}),
            json!({"type":"message","toolName":"excluded"}),
        ] {
            assert_suppressed(header_m, header_n, &part);
        }
    }

    for part in [
        json!({"type":"message","content":[],"toolName":"excluded"}),
        json!({"type":"message","content":[{"type":"reasoning"}],"toolName":"excluded"}),
        json!({"type":"message","toolName":"excluded"}),
    ] {
        assert_suppressed(
            r#"{"id":"m","role":"assistant","time":{"created":20}}"#,
            r#"{"id":"n","role":"assistant","time":{"created":20}}"#,
            &part,
        );
    }

    // role:tool 头（含 type:tool）+ 中性包装空数组带未授权 toolName：保留空结果身份但绝不泄露 excluded。
    let empty_part = json!({"type":"message","content":[],"toolName":"excluded"}).to_string();
    for (header, expected_name) in [
        (r#"{"id":"m","role":"tool","time":{"created":20}}"#, None),
        (
            r#"{"id":"m","role":"tool","toolName":"read","time":{"created":20}}"#,
            Some("read"),
        ),
        (
            r#"{"id":"m","role":"tool","type":"tool","time":{"created":20}}"#,
            None,
        ),
        (
            r#"{"id":"m","role":"tool","type":"tool","toolName":"read","time":{"created":20}}"#,
            Some("read"),
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let (pool, registry) = isolated(tmp.path());
        let db = round_three::both_opencode(tmp.path(), "tool", &empty_part);
        let storage = tmp.path().join(".local/share/opencode/storage");
        write(&storage, "message/s/m.json", header);
        db.execute(
            "UPDATE message SET data=?1, time_created=20 WHERE id='m'",
            [header],
        )
        .unwrap();
        let report = refresh_archive_with_registry(&pool, &registry).unwrap();
        assert_eq!((report.total.errors, report.total.upserted), (0, 2));
        let rows = list_sessions(&pool, Default::default()).unwrap().items;
        assert_eq!(rows.len(), 2);
        for row in rows {
            assert_eq!(row.source_fidelity, "full", "{}", row.source_variant);
            assert_eq!(row.indexed_counts(), Some((1, 1)), "{}", row.source_variant);
            assert_eq!(row.updated_at.timestamp(), 20, "{}", row.source_variant);
            let detail =
                get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
            assert_eq!(detail.total_messages, Some(1));
            assert_eq!(detail.page_tool_messages, 1);
            let msg = &detail.page.messages[0];
            assert_eq!(msg.role, "tool");
            assert!(msg.content.is_empty());
            assert_eq!(msg.tool_name.as_deref(), expected_name);
            assert!(msg.tool_error.is_none());
        }
    }
}
