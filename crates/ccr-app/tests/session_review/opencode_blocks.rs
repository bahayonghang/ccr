use super::*;

#[track_caller]
fn verify(
    header: &str,
    part: serde_json::Value,
    full: bool,
    expected: Option<(&str, &str, Option<&str>)>,
) {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let _db = round_three::both_opencode(tmp.path(), header, &part.to_string());
    let report = refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!((report.total.errors, report.total.upserted), (0, 2));
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 2);
    let count = u32::from(expected.is_some());
    let tools = u32::from(expected.is_some_and(|(_, _, name)| name.is_some()));
    let fidelity = if full { "full" } else { "partial" };
    for row in rows {
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert_eq!(
            (row.source_fidelity.as_str(), detail.page.fidelity.as_str()),
            (fidelity, fidelity),
            "{}",
            row.source_variant
        );
        assert_eq!(row.indexed_counts(), full.then_some((count, tools)));
        assert_eq!(detail.total_messages, full.then_some(count));
        assert_eq!(detail.page.messages.len(), count as usize);
        assert_eq!(detail.page_tool_messages, tools as usize);
        if let Some((role, body, name)) = expected {
            let m = &detail.page.messages[0];
            assert!(m.role == role && m.content == body && m.tool_name.as_deref() == name);
            assert!(m.tool_error.is_none() && m.output_ranges.is_none() && !m.clipped);
        }
    }
}

#[test]
fn both_stores_check_supplied_blocks_even_when_only_the_call_name_survives() {
    let call = Some(("assistant", "", Some("run")));
    for output in [json!([{}]), json!([{"type":"text","text":null}])] {
        let part = json!({"role":"tool_call","name":"run","output":output});
        verify("assistant", part, false, call);
    }
    verify(
        "assistant",
        json!({"role":"function_call","name":"run","content":{"output":[{"type":"message","text":false}]}}),
        false,
        call,
    );
    verify(
        "assistant",
        json!({"role":"tool_call","name":"run","arguments":{"content":[{}]},"content":[],
            "output":[{"type":"text","text":"excluded"},{"type":"tool_result","isError":true}]}),
        true,
        call,
    );
}

#[test]
fn a_call_header_does_not_certify_a_legacy_call_part() {
    verify(
        "tool_call",
        json!({"role":"tool_call","name":"run","output":[{}],"arguments":{"text":null}}),
        false,
        Some(("tool", "", Some("run"))),
    );
}

#[test]
fn direct_and_array_blocks_share_the_same_rules_inside_named_wrappers() {
    for content in [json!(123), json!([123])] {
        verify(
            "assistant",
            json!({"content":{"type":"message","content":content}}),
            false,
            None,
        );
    }
    verify(
        "assistant",
        json!({"type":"user","content":false}),
        false,
        None,
    );
    let kept = Some(("assistant", "kept", None));
    verify(
        "assistant",
        json!({"content":[{"type":"message","content":null},{"text":"kept"}]}),
        false,
        kept,
    );
    verify(
        "assistant",
        json!({"text":"kept","content":{"type":"message","content":[{}]}}),
        false,
        kept,
    );
    verify(
        "assistant",
        json!({"type":"message","content":[
            {"role":"analysis","output":[{}]},
            {"type":"step-finish","content":false},
            {"type":"tool_call","name":"run","arguments":{"text":null},"output":[{}]},
            {"type":"assistant","content":"kept","output":[{}]}
        ]}),
        true,
        Some(("assistant", "kept", Some("run"))),
    );
}

#[test]
fn tool_output_checks_nested_results_under_legacy_and_named_speakers() {
    let broken =
        json!({"type":"text","text":null,"content":{"type":"tool_result","text":"excluded"}});
    for mut wrapper in [json!({"role":"assistant"}), json!({"type":"assistant"})] {
        wrapper["content"] = json!({"type":"message","content":[
            broken, {"type":"tool_result","name":"read","text":"kept"}
        ]});
        verify(
            "assistant",
            json!({"role":"tool","output":[wrapper]}),
            false,
            Some(("tool", "kept", Some("read"))),
        );
    }
}
