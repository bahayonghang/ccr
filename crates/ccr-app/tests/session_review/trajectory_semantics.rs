use super::*;

#[test]
fn trajectory_preserves_parent_order_metadata_boundaries_and_earlier_pages() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let dir = tmp.path().join(".gemini/antigravity/conversations");
    write(&dir, "a.pb", "fixture");
    write(
        &dir,
        "a.trajectory.json",
        r#"[
        {"events":[{"role":"tool","toolName":"read","isError":true,"output":"result","timestamp":60}],
         "trajectory":[{"steps":[[{"role":"assistant","content":"inner","timestamp":50}]],"role":"user","text":"later","timestamp":40}],
         "steps":[null,17,false,"ignored",{"type":"message","message":{"role":"assistant","content":"reply","timestamp":30}}],
         "messages":[{"role":"user","text":"discarded","timestamp":800}],
         "mess\u0061ges" : [{"type":"message","message":{"role":"user","content":"first","timestamp":20}}],
         "metadata":{"messages":[{"role":"user","text":"excluded","timestamp":900}]},
         "role":"system","content":"parent","timestamp":10},
        {"messages":[{"role":"user","text":"private","timestamp":901}],"type":"analysis"},
        {"steps":{"role":"assistant","content":"not an array"}},
        {"role":"user","message":{"role":"credentials","content":"secret","timestamp":902}},
        {"role":"observer","text":"end","timestamp":55}
    ]"#,
    );
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .partial,
        1
    );
    let row = list_sessions(&pool, Default::default())
        .unwrap()
        .items
        .remove(0);
    assert_eq!(row.title.as_deref(), Some("first"));
    assert_eq!(row.updated_at.timestamp(), 60);
    assert_eq!(
        (
            row.message_count,
            row.user_message_count,
            row.assistant_message_count,
            row.tool_use_count
        ),
        (7, 2, 2, 1)
    );
    assert!(row.indexed_counts().is_none());
    let read = |before, limit| {
        get_detail_with_registry(&pool, &registry, &row.archive_id, before, Some(limit)).unwrap()
    };
    let all = read(None, 10);
    assert_eq!(all.total_messages, None);
    assert_eq!(all.page_tool_messages, 1);
    let messages = all.page.messages;
    assert_eq!(
        messages
            .iter()
            .map(|m| (m.role.as_str(), m.content.as_str()))
            .collect::<Vec<_>>(),
        [
            ("system", "parent"),
            ("user", "first"),
            ("assistant", "reply"),
            ("user", "later"),
            ("assistant", "inner"),
            ("tool", "result"),
            ("observer", "end")
        ]
    );
    assert_eq!(messages[5].tool_name.as_deref(), Some("read"));
    assert_eq!(messages[5].tool_error, Some(true));
    let mut cursor = None;
    for expected in messages.rchunks(2) {
        let page = read(cursor, 2).page;
        assert_eq!(page.messages.len(), expected.len());
        for (actual, reference) in page.messages.iter().zip(expected) {
            assert_eq!(actual.key, reference.key);
            assert_eq!(actual.ordinal, reference.ordinal);
            assert_eq!(actual.content, reference.content);
        }
        cursor = page.next_before;
    }
    assert_eq!(cursor, None);
    assert!(read(Some(0), 1).page.messages.is_empty());
}

#[test]
fn nested_trajectory_restores_the_parent_reader_and_clips_one_long_message() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let dir = tmp.path().join(".gemini/antigravity/conversations");
    write(&dir, "a.pb", "fixture");
    // 接近 serde 默认深度上限；末尾兄弟仍在外层数组中。
    let deeply_nested = format!(
        "{}{}{}",
        r#"{"steps":["#.repeat(60),
        r#"{"role":"user","text":"nested"}"#,
        "]}".repeat(60)
    );
    let last = json!({"role":"assistant","content":"长".repeat(90000)});
    write(
        &dir,
        "a.trajectory.json",
        &format!("[{deeply_nested},{last}]"),
    );
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .upserted,
        1
    );
    let row = list_sessions(&pool, Default::default())
        .unwrap()
        .items
        .remove(0);
    let detail =
        get_detail_with_registry(&pool, &registry, &row.archive_id, None, Some(2)).unwrap();
    assert_eq!(detail.page.messages.len(), 2);
    assert_eq!(detail.page.messages[0].content, "nested");
    let last = &detail.page.messages[1];
    assert!(last.clipped && last.content.len() <= 256 * 1024 && last.content.ends_with('长'));
}

#[test]
fn trajectory_errors_after_cursor_do_not_fall_through_to_notes_or_replace_summary() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let home = tmp.path().join(".gemini/antigravity");
    write(&home, "conversations/a.pb", "fixture");
    write(&home, "brain/a/note.md", "fallback");
    let path = home.join("conversations/a.trajectory.json");
    let valid = br#"{"messages":[{"role":"user","content":"task","timestamp":10}]}"#;
    fs::write(&path, valid).unwrap();
    let scan = || {
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
    };
    let row = || {
        list_sessions(&pool, Default::default())
            .unwrap()
            .items
            .remove(0)
    };
    assert_eq!(scan().upserted, 1);
    let id = row().archive_id;
    for bytes in [
        [valid.as_slice(), b"{}"].concat(),
        [b"[".as_slice(), valid, b",{\"metadata\":\"\xff\"}]"].concat(),
        [
            b"[".as_slice(),
            valid,
            br#",{"events":[{"role":"assistant"}]"#,
        ]
        .concat(),
    ] {
        fs::write(&path, bytes).unwrap();
        let report = scan();
        assert_eq!((report.errors, report.upserted), (1, 0));
        assert_eq!(row().updated_at.timestamp(), 10);
        assert!(matches!(
            get_detail_with_registry(&pool, &registry, &id, Some(1), Some(1)),
            Err(ccr_app::sessions::SessionError::SourceUnavailable)
        ));
    }
}
