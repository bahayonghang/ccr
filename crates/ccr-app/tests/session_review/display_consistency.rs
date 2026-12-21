use super::*;

#[test]
fn display_tag_cannot_certify_impossible_speaker_counts() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".pi/agent/sessions/p/sample.jsonl",
        r#"{"role":"assistant","content":"fixture","toolName":"read"}"#,
    );
    let scan = || {
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
    };
    assert_eq!(scan().upserted, 1);
    let observer = pool.get().unwrap();
    let version = || {
        observer
            .query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    for (total, users, assistants, tools, expected) in [
        (0, 0, 0, 0, Some((0, 0))),
        (2, 1, 1, 2, Some((2, 2))),
        (3, 0, 1, 1, Some((3, 1))),
        (0, 1, 0, 0, None),
        (0, 0, 1, 0, None),
        (1, 1, 1, 0, None),
        (1, -1, 1, 0, None),
        (1, 1, -1, 0, None),
        (1, i64::MAX, 1, 0, None),
        (i64::from(u32::MAX), i64::from(u32::MAX), 1, 0, None),
    ] {
        observer
            .execute(
                "UPDATE usage_session_archive SET message_count=?1, user_message_count=?2,
                 assistant_message_count=?3, tool_use_count=?4",
                [total, users, assistants, tools],
            )
            .unwrap();
        let before = version();
        let row = list_sessions(&pool, Default::default())
            .unwrap()
            .items
            .remove(0);
        assert!(row.has_display_counts);
        assert_eq!(
            (row.user_message_count, row.assistant_message_count),
            (users, assistants)
        );
        assert_eq!(
            row.indexed_counts(),
            expected,
            "{total}/{users}/{assistants}"
        );
        let cached = scan();
        assert_eq!(
            (cached.unchanged, cached.parsed, cached.upserted),
            (1, 0, 0)
        );
        assert_eq!(version(), before);
    }
}
