use super::*;

type Message<'a> = (&'a str, &'a str, Option<&'a str>, Option<bool>);

#[track_caller]
fn check(header: &str, part: serde_json::Value, full: bool, expected: Option<Message<'_>>) {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let _db = round_three::both_opencode(tmp.path(), header, &part.to_string());
    let report = refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!((report.total.errors, report.total.upserted), (0, 2));
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 2);
    let count = u32::from(expected.is_some());
    let tools = u32::from(expected.is_some_and(|(role, ..)| role == "tool"));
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
