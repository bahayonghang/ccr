use super::{
    get_detail_with_registry, isolated, json, list_sessions, refresh_archive_with_registry,
    selected_visibility::archived, write,
};

const CODEX: &str = ".codex/sessions/rollout.jsonl";

const LATE_SPEECH: &str = r#"{"role":"system","content":"系统通知","timestamp":10}
{"type":"event_msg","timestamp":900,"payload":{"type":"user_message","message":"早期问题"}}
{"type":"response_item","timestamp":20,"payload":{"type":"function_call_output","output":"工具返回"}}
{"type":"response_item","timestamp":30,"payload":{"type":"message","role":"user","content":"正式问题"}}
{"type":"response_item","timestamp":40,"payload":{"type":"message","role":"assistant","content":"正式回答"}}"#;

fn messages(detail: &ccr_app::sessions::SessionDetail) -> Vec<(u32, &str, &str, i64)> {
    detail
        .page
        .messages
        .iter()
        .map(|m| {
            (
                m.ordinal,
                m.role.as_str(),
                m.content.as_str(),
                m.timestamp.unwrap().timestamp(),
            )
        })
        .collect()
}

#[test]
fn early_event_names_the_rollout_without_counting_or_dating_its_transcript() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(tmp.path(), CODEX, LATE_SPEECH);
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    assert_eq!(row.title.as_deref(), Some("早期问题"));
    assert_eq!(row.indexed_counts(), Some((4, 1)));
    assert_eq!(
        (row.user_message_count, row.assistant_message_count),
        (1, 1)
    );
    assert_eq!(
        (row.created_at.timestamp(), row.updated_at.timestamp()),
        (10, 40)
    );

    let page = |before| {
        get_detail_with_registry(&pool, &registry, &row.archive_id, before, Some(2)).unwrap()
    };
    let latest = page(None);
    assert_eq!(latest.total_messages, Some(4));
    assert_eq!(latest.page_tool_messages, 0);
    assert_eq!(latest.page.next_before, Some(2));
    assert!(latest.page.has_older);
    assert_eq!(
        messages(&latest),
        [
            (2, "user", "正式问题", 30),
            (3, "assistant", "正式回答", 40)
        ]
    );

    // 两个候选都已读到游标 2，之后的正式发言仍须排除“早期问题”。
    let earlier = page(latest.page.next_before);
    assert_eq!(earlier.total_messages, None);
    assert_eq!(earlier.page_tool_messages, 1);
    assert_eq!(earlier.page.next_before, None);
    assert!(!earlier.page.has_older);
    assert_eq!(
        messages(&earlier),
        [(0, "system", "系统通知", 10), (1, "tool", "工具返回", 20)]
    );
}

#[test]
fn events_remain_readable_alongside_non_speakers_and_independent_returns() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        CODEX,
        r#"{"type":"response_item","timestamp":901,"payload":{"type":"message","role":"user","content":[]}}
{"type":"response_item","timestamp":902,"cwd":"/hidden","message":{"type":"message","role":"analysis","content":"hidden"},"payload":{"type":"message","role":"user","content":"discarded"}}
{"type":"response_item","timestamp":903,"cwd":"/call","payload":{"type":"function_call","role":"assistant","name":"run","arguments":"private"}}
{"type":"event_msg","cwd":"/work","message":{"type":"agent_message","role":"user","message":"真实问题","timestamp":10},"payload":{"type":"agent_message","message":"discarded","timestamp":904}}
{"role":"system","content":"notice","timestamp":20}
{"role":"observer","content":"note","timestamp":30}
{"type":"response_item","timestamp":40,"payload":{"type":"custom_tool_call_output","output":"result"}}
{"type":"event_msg","payload":{"type":"agent_message","message":"回答","timestamp":50}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    assert_eq!(row.title.as_deref(), Some("真实问题"));
    assert_eq!(row.cwd, "/work");
    assert_eq!(row.indexed_counts(), Some((5, 1)));
    assert_eq!(
        (row.user_message_count, row.assistant_message_count),
        (1, 1)
    );
    assert_eq!(
        (row.created_at.timestamp(), row.updated_at.timestamp()),
        (10, 50)
    );

    let page = |before| {
        get_detail_with_registry(&pool, &registry, &row.archive_id, before, Some(3)).unwrap()
    };
    let latest = page(None);
    assert_eq!(latest.total_messages, Some(5));
    assert_eq!(latest.page_tool_messages, 1);
    assert_eq!(latest.page.next_before, Some(2));
    assert_eq!(
        messages(&latest),
        [
            (2, "observer", "note", 30),
            (3, "tool", "result", 40),
            (4, "assistant", "回答", 50),
        ]
    );
    let earlier = page(latest.page.next_before);
    assert_eq!(earlier.total_messages, None);
    assert_eq!(earlier.page_tool_messages, 0);
    assert_eq!(earlier.page.next_before, None);
    assert_eq!(
        messages(&earlier),
        [(0, "user", "真实问题", 10), (1, "system", "notice", 20)]
    );
}

#[test]
fn assistant_speech_suppresses_later_events_but_not_the_first_request_title() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        CODEX,
        r#"{"type":"response_item","timestamp":10,"payload":{"type":"message","role":"assistant","content":"answer"}}
{"type":"event_msg","timestamp":900,"payload":{"type":"user_message","message":"问题"}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    assert_eq!(row.title.as_deref(), Some("问题"));
    assert_eq!(row.indexed_counts(), Some((1, 0)));
    assert_eq!(
        (row.user_message_count, row.assistant_message_count),
        (0, 1)
    );
    assert_eq!(row.updated_at.timestamp(), 10);
}

#[test]
fn a_suppressed_event_can_still_carry_a_verified_user_title_and_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        CODEX,
        r#"{"type":"response_item","timestamp":10,"payload":{"type":"message","role":"user","content":"问题"}}
{"type":"event_msg","timestamp":900,"title":"命名","cwd":"/work","payload":{"type":"agent_message","role":"user","message":"重复问题"}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    assert_eq!(row.title.as_deref(), Some("命名"));
    assert_eq!(row.cwd, "/work");
    assert_eq!(row.indexed_counts(), Some((1, 0)));
    assert_eq!(
        (row.user_message_count, row.assistant_message_count),
        (1, 0)
    );
    assert_eq!(row.updated_at.timestamp(), 10);
}

#[test]
fn system_and_tool_records_keep_the_session_name_and_their_own_clocks() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        CODEX,
        r#"{"type":"session_meta","timestamp":900,"payload":{"title":"工具记录","cwd":"/demo"}}
{"role":"system","content":"notice","timestamp":10}
{"type":"response_item","timestamp":20,"payload":{"type":"function_call_output","output":"result"}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    assert_eq!(row.title.as_deref(), Some("工具记录"));
    assert_eq!(row.cwd, "/demo");
    assert_eq!(row.indexed_counts(), Some((2, 1)));
    assert_eq!(
        (row.user_message_count, row.assistant_message_count),
        (0, 0)
    );
    assert_eq!(row.updated_at.timestamp(), 20);
}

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
