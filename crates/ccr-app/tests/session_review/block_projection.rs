use super::*;

const PI: &str = ".pi/agent/sessions/p/events.jsonl";
const KIMI: &str = ".kimi/sessions/p/wire.jsonl";
const CODEX: &str = ".codex/sessions/rollout-events.jsonl";

#[test]
fn codex_event_text_clock_and_request_follow_the_selected_explicit_speaker() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        CODEX,
        r#"{"type":"event_msg","payload":{"type":"user_message","role":"assistant","message":"answer","timestamp":10}}
{"type":"event_msg","role":"user","message":{"type":"user_message","role":"observer","message":"note","timestamp":20},"payload":{"type":"user_message","message":"ignored","timestamp":900}}
{"type":"event_msg","message":{"type":"agent_message","role":"user","message":"request","timestamp":30},"payload":{"type":"agent_message","role":"tool_call","message":"ignored","timestamp":901}}
{"type":"event_msg","message":{"type":"user_message","role":"tool_call","message":"arguments"},"payload":{"type":"user_message","message":"ignored","timestamp":902}}
{"type":"event_msg","message":{"type":"user_message","role":"analysis","message":"hidden"},"payload":{"type":"user_message","message":"ignored","timestamp":903}}
{"type":"event_msg","role":"system","payload":{"type":"user_message","message":"notice"}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    assert!(row.title.as_deref() == Some("request"));
    assert_eq!(
        (row.indexed_counts(), row.updated_at.timestamp()),
        (Some((4, 0)), 30)
    );
    let messages = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None)
        .unwrap()
        .page
        .messages;
    assert_eq!(
        messages
            .iter()
            .map(|m| (m.role.as_str(), m.timestamp.map(|t| t.timestamp())))
            .collect::<Vec<_>>(),
        [
            ("assistant", Some(10)),
            ("observer", Some(20)),
            ("user", Some(30)),
            ("system", None)
        ]
    );
    assert!(
        messages
            .iter()
            .map(|m| m.content.as_str())
            .eq(["answer", "note", "request", "notice"])
    );
}

#[test]
fn codex_call_only_envelopes_never_displace_events_or_results() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        CODEX,
        r#"{"type":"event_msg","timestamp":10,"payload":{"type":"user_message","message":"request"}}
{"type":"response_item","timestamp":900,"payload":{"type":"message","role":"assistant","toolName":"read","content":[{"type":"function_call","name":"read"}]}}
{"type":"response_item","timestamp":901,"payload":{"type":"message","role":"assistant","message":{"type":"tool","tool":"run","state":{"status":"running"}}}}
{"type":"response_item","timestamp":902,"tool_name":"read","payload":{"type":"message","role":"assistant","content":[{"type":"thinking","text":"hidden"}]}}
{"type":"response_item","timestamp":20,"payload":{"type":"message","role":"assistant","message":{"type":"tool","tool":"run","state":{"output":"actual"}}}}
{"type":"event_msg","timestamp":30,"payload":{"type":"agent_message","message":"answer"}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    assert_eq!(
        (row.indexed_counts(), row.updated_at.timestamp()),
        (Some((3, 1)), 30)
    );
    assert!(row.title.as_deref() == Some("request"));
    let page = |before| {
        get_detail_with_registry(&pool, &registry, &row.archive_id, before, Some(2))
            .unwrap()
            .page
    };
    let last = page(None);
    assert_eq!(last.next_before, Some(1));
    let first = page(last.next_before);
    let messages = first
        .messages
        .into_iter()
        .chain(last.messages)
        .collect::<Vec<_>>();
    assert_eq!(
        messages
            .iter()
            .map(|m| (m.ordinal, m.role.as_str(), m.tool_name.as_deref()))
            .collect::<Vec<_>>(),
        [
            (0, "user", None),
            (1, "tool", Some("run")),
            (2, "assistant", None)
        ]
    );
    assert!(
        messages[0].content == "request"
            && messages[1].content == "actual"
            && messages[2].content == "answer"
    );
}

#[test]
fn one_return_can_inherit_a_name_through_an_intermediate_tool_role() {
    let messages = result_selection::transcript(
        KIMI,
        r#"{"message":{"type":"ToolResult","name":"read","output":[{"role":"tool","content":{"type":"tool_result","text":"actual"}}]}}
{"message":{"type":"ToolResult","name":"read","output":[{"role":"tool","content":{"type":"tool_result","text":"actual","name":"run","is_error":true}}]}}
{"message":{"type":"ToolResult","name":"read","output":[{"role":"tool","content":[{"type":"tool_result","text":"actual"},{"type":"tool_result","is_error":true}]}]}}
{"message":{"type":"ToolResult","name":"read","output":[{"role":"tool","content":"actual"},{"role":"tool","is_error":true}]}}
{"message":{"type":"ToolResult","name":"read","output":[{"type":"tool","state":{"output":[{"type":"tool_result","text":"actual"}]}}]}}"#,
    ).page.messages;
    assert_eq!(
        messages
            .iter()
            .map(|m| (m.tool_name.as_deref(), m.tool_error))
            .collect::<Vec<_>>(),
        [
            (Some("read"), None),
            (Some("run"), Some(true)),
            (None, Some(true)),
            (None, Some(true)),
            (Some("read"), None)
        ]
    );
    assert!(
        messages
            .iter()
            .all(|m| m.role == "tool" && m.content == "actual")
    );
}

#[test]
fn speaker_flags_in_tool_state_cannot_establish_an_error() {
    let detail = result_selection::transcript(
        PI,
        r#"{"role":"assistant","content":["answer",{"type":"tool","state":{"type":"message","role":"assistant","is_error":true}}]}
{"type":"tool","state":{"role":"observer","isError":true}}
{"type":"tool","state":{"type":"message","is_error":true}}"#,
    );
    let messages = detail.page.messages;
    assert_eq!((messages.len(), detail.page_tool_messages), (2, 1));
    assert!(messages[0].role == "assistant" && messages[0].content == "answer");
    assert!(!messages[0].is_tool_related() && messages[0].tool_error.is_none());
    assert!(messages[1].role == "tool" && messages[1].content.is_empty());
    assert_eq!(messages[1].tool_error, Some(true));
}

#[test]
fn a_speaker_inside_a_result_can_carry_but_not_supply_a_return() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let speaker = json!({"role":"assistant","name":"Alice","timestamp":900,"is_error":true,
        "content":["answer", {"type":"tool_result","text":"actual"}]});
    let records = |kimi: bool| {
        let wrap = |child| {
            if kimi {
                json!({"message":{"type":"ToolResult","payload":child}})
            } else {
                json!({"role":"tool","message":child})
            }
        };
        [
            wrap(speaker.clone()),
            wrap(json!({"role":"assistant","is_error":true,"content":"answer"})),
            wrap(
                json!({"role":"observer","time":{"created":901},"name":"Bob","content":[
                    {"type":"thinking","text":"hidden"},
                    {"type":"tool_result","name":"read","is_error":true}
                ]}),
            ),
            wrap(json!({"output":[speaker]})),
            json!({"role":"user","timestamp":10,"content":"request"}),
        ]
        .map(|v| v.to_string())
        .join("\n")
    };
    write(tmp.path(), PI, &records(false));
    write(tmp.path(), KIMI, &records(true));
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert_eq!(
            (row.indexed_counts(), row.updated_at.timestamp()),
            (Some((4, 3)), 10)
        );
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        let messages = detail.page.messages;
        assert_eq!(messages.len(), 4);
        assert!(
            messages[..3]
                .iter()
                .all(|m| m.role == "tool" && m.timestamp.is_none())
        );
        assert!(
            messages[2].content == "actual"
                && messages[2].tool_name.is_none()
                && messages[2].tool_error.is_none()
        );
        assert!(messages[0].content == "actual" && messages[1].content.is_empty());
        assert_eq!(
            (messages[0].tool_name.as_deref(), messages[0].tool_error),
            (None, None)
        );
        assert_eq!(
            (messages[1].tool_name.as_deref(), messages[1].tool_error),
            (Some("read"), Some(true))
        );
    }
}

#[test]
fn opencode_text_parts_share_one_named_return_but_independent_results_do_not() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let db = round_three::both_opencode(tmp.path(), "tool", r#"{"type":"text","text":"first"}"#);
    let storage = tmp.path().join(".local/share/opencode/storage");
    let header = r#"{"role":"tool","toolName":"read"}"#;
    write(&storage, "message/s/m.json", header);
    write(&storage, "message/s/n.json", header);
    db.execute("UPDATE message SET data=?1", [header]).unwrap();
    db.execute("INSERT INTO message VALUES('n','s',?1,2)", [header])
        .unwrap();
    for (message, id, part) in [
        ("m", "q", r#"{"type":"text","text":"second"}"#),
        (
            "m",
            "r",
            r#"{"type":"thinking","text":"hidden","is_error":true}"#,
        ),
        ("n", "s", r#"{"type":"tool_result","text":"first"}"#),
        (
            "n",
            "t",
            r#"{"type":"tool_result","text":"second","is_error":true}"#,
        ),
    ] {
        write(&storage, &format!("part/{message}/{id}.json"), part);
        db.execute(
            "INSERT INTO part VALUES(?1,'s',?2,?3,2)",
            [id, message, part],
        )
        .unwrap();
    }
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert_eq!(row.indexed_counts(), Some((2, 2)));
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        let messages = detail.page.messages;
        assert!(
            messages
                .iter()
                .all(|m| m.role == "tool" && m.content == "first\nsecond")
        );
        assert_eq!(
            messages
                .iter()
                .map(|m| (m.tool_name.as_deref(), m.tool_error))
                .collect::<Vec<_>>(),
            [(Some("read"), None), (None, Some(true))]
        );
    }
}

#[test]
fn unreadable_opencode_headers_preserve_verified_speech_without_authorship() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let db = round_three::both_opencode(
        tmp.path(),
        "  ",
        r#"{"type":"text","role":"assistant","text":"answer"}"#,
    );
    db.execute_batch("UPDATE message SET data=x'ff'").unwrap();
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .upserted,
        2
    );
    for row in list_sessions(&pool, Default::default()).unwrap().items {
        assert_eq!(row.source_fidelity, "partial");
        assert!(row.indexed_counts().is_none() && row.title.as_deref() != Some("answer"));
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert_eq!(
            (detail.total_messages, detail.page_tool_messages),
            (None, 0)
        );
        assert_eq!(detail.page.messages.len(), 1);
        let m = &detail.page.messages[0];
        assert!(m.role == "unknown" && m.content == "answer");
    }
}

#[test]
fn rejected_blocks_cannot_change_the_visible_speaker_or_result() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let answer = json!({"type":"message","role":"assistant","content":[
        "answer", {"type":"tool_result","name":"read","text":"actual","is_error":false}
    ]});
    let records = [
        json!([answer]),
        json!([answer, {"type":"thinking","tool":"ignored","is_error":true}]),
        json!([{"type":"input_image","role":"user","text":"hidden"}, answer]),
        json!([answer, {"role":"tool","name":"ignored","output":null}]),
        json!([{"role":"observer","content":[{"type":"reasoning","text":"hidden"}]}, answer]),
        json!(["request"]),
    ]
    .map(|content| json!({"type":"user","content":content}).to_string())
    .join("\n");
    write(tmp.path(), PI, &records);
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    assert_eq!(row.indexed_counts(), Some((6, 5)));
    assert!(row.title.as_deref() == Some("request"));
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert_eq!(detail.total_messages, Some(6));
    for (i, m) in detail.page.messages[..5].iter().enumerate() {
        assert_eq!((m.ordinal, m.role.as_str()), (i as u32, "assistant"));
        assert!(m.segments() == [("answer", false), ("actual", true)]);
        assert_eq!(
            (m.tool_name.as_deref(), m.tool_error),
            (Some("read"), Some(false))
        );
    }
    let request = &detail.page.messages[5];
    assert!(request.role == "user" && request.content == "request" && !request.is_tool_related());
}
