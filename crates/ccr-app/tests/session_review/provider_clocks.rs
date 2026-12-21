use super::*;

#[test]
fn explicit_millisecond_columns_do_not_guess_units_near_epoch() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let dir = tmp.path().join(".gemini/antigravity/conversations");
    fs::create_dir_all(&dir).unwrap();
    for field in ["timestamp_ms", "created_at_ms"] {
        rusqlite::Connection::open(dir.join(format!("{field}.db"))).unwrap().execute_batch(&format!(
            "CREATE TABLE messages(role,content,{field});
             INSERT INTO messages VALUES ('user','task',1000),('assistant','note',-1234.5),('assistant','note','2000'),('assistant','note',2000.125);"
        )).unwrap();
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
        assert_eq!(
            detail
                .page
                .messages
                .iter()
                .map(|m| m.timestamp.unwrap().timestamp_micros())
                .collect::<Vec<_>>(),
            [1_000_000, -1_234_500, 2_000_000, 2_000_125]
        );
        assert_eq!(row.updated_at.timestamp_micros(), 2_000_125);
    }
}

#[test]
fn opencode_json_and_real_keep_messages_at_the_same_fractional_instant() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let db = round_three::both_opencode(tmp.path(), "user", r#"{"type":"text","text":"task"}"#);
    db.execute_batch("UPDATE message SET time_created=1735689600123.456")
        .unwrap();
    write(
        tmp.path(),
        ".local/share/opencode/storage/message/s/m.json",
        r#"{"id":"m","role":"user","time":{"created":1735689600.123456}}"#,
    );
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .upserted,
        2
    );
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(
        rows.iter()
            .map(|row| (
                row.message_count,
                row.updated_at.timestamp_subsec_nanos() == 123456000
            ))
            .collect::<Vec<_>>(),
        [(1, true); 2]
    );
    let instant = "2025-01-01T00:00:00.123456Z";
    let mut query = SessionListRequest {
        started_at: Some(instant.into()),
        ended_at: Some(instant.into()),
        limit: Some(1),
        ..Default::default()
    };
    for row in &rows {
        let page = list_sessions(&pool, query.clone()).unwrap();
        assert!(page.items.len() == 1 && page.items[0].archive_id == row.archive_id);
        query.cursor = page.next_cursor;
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert_eq!(detail.total_messages, Some(1));
        assert_eq!(detail.page.messages[0].timestamp, Some(row.updated_at));
    }
    assert!(query.cursor.is_none());
}
