use super::*;

#[test]
fn antigravity_optional_type_filters_private_rows_without_hiding_legacy_roles() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let dir = tmp.path().join(".gemini/antigravity/conversations");
    fs::create_dir_all(&dir).unwrap();
    for typed in [false, true] {
        let path = if typed { "typed.db" } else { "legacy.db" };
        let db = rusqlite::Connection::open(dir.join(path)).unwrap();
        db.execute_batch(
            "CREATE TABLE steps(sender,text,output,toolName,isError,created_at);
             INSERT INTO steps VALUES
             ('turn_context','hidden',NULL,NULL,NULL,1735689610),
             ('user','task',NULL,NULL,NULL,1735689600),
             ('observer','note',NULL,NULL,NULL,1735689601),
             ('tool','', 'first','read',0,1735689602),
             ('tool_result',NULL,'',NULL,NULL,1735689603),
             ('toolResult',NULL,NULL,'run',1,1735689604);",
        )
        .unwrap();
        if typed {
            db.execute_batch(
                "ALTER TABLE steps ADD COLUMN Type;
                 UPDATE steps SET Type=' ' WHERE sender='user';
                 UPDATE steps SET Type=2 WHERE sender='observer';
                 UPDATE steps SET Type='tool_result' WHERE sender='toolResult';
                 INSERT INTO steps VALUES
                 ('tool',NULL,'hidden','read',1,1735689611,' Analysis '),
                 ('toolResult',NULL,NULL,'run',1,1735689612,'redacted_thinking'),
                 ('user','hidden',NULL,NULL,NULL,1735689613,'credentials'),
                 ('system','hidden',NULL,NULL,NULL,1735689614,CAST('session_meta' AS BLOB));
                 UPDATE steps SET rowid=0 WHERE Type='credentials';",
            )
            .unwrap();
        }
    }
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .upserted,
        2
    );
    let search = |text: &str| {
        list_sessions(
            &pool,
            SessionListRequest {
                query: Some(text.into()),
                ..Default::default()
            },
        )
        .unwrap()
        .items
    };
    let rows = search("task");
    assert_eq!((rows.len(), search("hidden").len()), (2, 0));
    for row in rows {
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert_eq!(row.indexed_counts(), Some((5, 3)));
        assert_eq!(row.updated_at.timestamp(), 1735689604);
        assert_eq!(
            (detail.total_messages, detail.page_tool_messages),
            (Some(5), 3)
        );
        let messages = detail.page.messages;
        assert!(
            messages
                .iter()
                .map(|m| (m.role.as_str(), m.content.as_str()))
                .eq([
                    ("user", "task"),
                    ("observer", "note"),
                    ("tool", "first"),
                    ("tool", ""),
                    ("tool", "")
                ])
        );
        assert_eq!(messages[2].tool_error, Some(false));
        assert_eq!(messages[4].tool_error, Some(true));
        assert_eq!(messages[4].timestamp, Some(row.updated_at));
    }
}
