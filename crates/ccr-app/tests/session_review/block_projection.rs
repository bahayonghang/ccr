use super::*;

const PI: &str = ".pi/agent/sessions/p/events.jsonl";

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
