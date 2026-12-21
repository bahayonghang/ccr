use super::*;

#[test]
fn sqlite_tool_calls_never_disclose_arguments_as_results() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let dir = tmp.path().join(".gemini/antigravity/conversations");
    fs::create_dir_all(&dir).unwrap();
    rusqlite::Connection::open(dir.join("typed.db"))
        .unwrap()
        .execute_batch(
            "CREATE TABLE steps(sender,text,output,toolName,isError,Type);
         INSERT INTO steps VALUES ('tool','arguments','ignored','read',1,'tool_call'),
         ('tool','fallback','actual','read',0,'tool_result'),
         ('tool','fallback','','read',1,NULL);",
        )
        .unwrap();
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = list_sessions(&pool, Default::default())
        .unwrap()
        .items
        .remove(0);
    assert_eq!(row.indexed_counts(), Some((3, 3)));
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    let messages = detail.page.messages;
    assert!(
        messages
            .iter()
            .all(|m| m.tool_name.as_deref() == Some("read"))
    );
    assert_eq!(
        messages
            .iter()
            .map(|m| (m.content.len(), m.tool_error))
            .collect::<Vec<_>>(),
        [(0, None), (6, Some(false)), (8, Some(true))]
    );
    assert!(messages[1].content == "actual" && messages[2].content == "fallback");
}

#[test]
fn encrypted_sources_need_a_readable_message_after_refresh() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let home = tmp.path().join(".gemini/antigravity");
    write(&home, "conversations/a.pb", "fixture");
    write(&home, "conversations/b.pb", "fixture");
    write(
        &home,
        "conversations/a.trajectory.json",
        r#"{"steps":[{"role":"analysis","content":"hidden"}]}"#,
    );
    write(&home, "brain/b/other.bin", "ignored");
    write(&home, "brain/b/note.md", "  ");
    let scan = || {
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
    };
    let check = |expected, count| {
        let rows = list_sessions(&pool, Default::default()).unwrap().items;
        assert_eq!(rows.len(), 2);
        for row in rows {
            let detail =
                get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
            assert_eq!(
                (
                    row.source_fidelity.as_str(),
                    detail.page.fidelity.as_str(),
                    detail.page.messages.len()
                ),
                (expected, expected, count)
            );
            assert_eq!(row.indexed_counts(), None);
            assert_eq!(detail.total_messages, None);
        }
    };
    assert_eq!(scan().locked, 2);
    check("locked", 0);
    assert_eq!(scan().parsed, 0);
    write(
        &home,
        "conversations/a.trajectory.json",
        r#"{"steps":[{"role":"user","content":"task"}]}"#,
    );
    write(&home, "brain/b/note.md", "visible");
    assert_eq!(scan().partial, 2);
    check("partial", 1);
    assert_eq!(scan().parsed, 0);
}
