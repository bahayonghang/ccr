use super::*;

#[test]
fn opencode_lost_parts_are_not_verified_zero_and_do_not_hide_healthy_siblings() {
    for (part, complete, expected) in [
        ("null", false, "visible"),
        ("false", false, "visible"),
        ("{}", false, "visible"),
        (r#"{"id":"p","type":"text","text":null}"#, false, "visible"),
        (r#"{"type":"text","text":""}"#, true, "\nvisible"),
        (r#"{"type":"reasoning","text":"private"}"#, true, "visible"),
        (r#"{"type":"step-start"}"#, true, "visible"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let (pool, registry) = isolated(tmp.path());
        let db = round_three::both_opencode(tmp.path(), "assistant", part);
        for count in [0, 1] {
            if count == 1 {
                let sibling = r#"{"id":"q","messageID":"m","type":"text","text":"visible"}"#;
                write(
                    tmp.path(),
                    ".local/share/opencode/storage/part/m/q.json",
                    sibling,
                );
                db.execute("INSERT INTO part VALUES('q','s','m',?1,2)", [sibling])
                    .unwrap();
            }
            assert_eq!(
                refresh_archive_with_registry(&pool, &registry)
                    .unwrap()
                    .total
                    .upserted,
                2
            );
            let rows = list_sessions(&pool, Default::default()).unwrap().items;
            assert_eq!(rows.len(), 2);
            for row in rows {
                let detail =
                    get_detail_with_registry(&pool, &registry, &row.archive_id, None, None)
                        .unwrap();
                assert_eq!(row.indexed_counts(), complete.then_some((count, 0)));
                assert_eq!(detail.total_messages, complete.then_some(count));
                let fidelity = if complete { "full" } else { "partial" };
                assert_eq!(row.source_fidelity, fidelity);
                assert_eq!(detail.page.fidelity.as_str(), fidelity);
                assert_eq!(detail.page.messages.len(), count as usize);
                if count == 1 {
                    assert_eq!(detail.page.messages[0].content, expected);
                }
            }
        }
    }
}

#[test]
fn opencode_blank_and_damaged_headers_never_delegate_authorship_to_parts() {
    for header in [r#"{"role":"  "}"#.as_bytes(), b"{", b"\xff"] {
        let tmp = tempfile::tempdir().unwrap();
        let (pool, registry) = isolated(tmp.path());
        let db = round_three::both_opencode(
            tmp.path(),
            "user",
            r#"{"messageID":"m","type":"text","role":"user","text":"verified"}"#,
        );
        fs::write(
            tmp.path()
                .join(".local/share/opencode/storage/message/s/m.json"),
            header,
        )
        .unwrap();
        db.execute("UPDATE message SET data=CAST(?1 AS TEXT)", [header])
            .unwrap();
        assert_eq!(
            refresh_archive_with_registry(&pool, &registry)
                .unwrap()
                .total
                .upserted,
            2
        );
        let rows = list_sessions(&pool, Default::default()).unwrap().items;
        assert_eq!(rows.len(), 2);
        for row in rows {
            let detail =
                get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
            assert_eq!(row.source_fidelity, "partial");
            assert_eq!(detail.page.fidelity.as_str(), "partial");
            assert_eq!((row.message_count, row.user_message_count), (1, 0));
            assert!(row.indexed_counts().is_none() && detail.total_messages.is_none());
            assert_ne!(row.title.as_deref(), Some("verified"));
            assert_eq!(detail.page.messages.len(), 1);
            let message = &detail.page.messages[0];
            assert_eq!(
                (message.role.as_str(), message.content.as_str()),
                ("unknown", "verified")
            );
        }
    }
}

#[test]
fn opencode_missing_clocks_do_not_discard_messages_or_date_them() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let db = opencode_db(tmp.path());
    db.execute_batch(
        r#"INSERT INTO message VALUES
            ('a','s','{"role":"user"}',NULL),
            ('b','s','{"role":"assistant"}',1735689600000),
            ('c','s','{"role":"assistant"}','invalid'),
            ('d','s','{"role":"assistant"}',x'ff');
        INSERT INTO part VALUES
            ('p','s','a','{"type":"text","text":"first"}',1),
            ('q','s','b','{"type":"text","text":"dated"}',2),
            ('r','s','c','{"type":"text","text":"third"}',3),
            ('t','s','d','{"type":"text","text":"last"}',4);"#,
    )
    .unwrap();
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
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert_eq!(
        detail
            .page
            .messages
            .iter()
            .map(|m| (m.content.as_str(), m.timestamp.map(|t| t.timestamp())))
            .collect::<Vec<_>>(),
        [
            ("first", None),
            ("dated", Some(1735689600)),
            ("third", None),
            ("last", None)
        ]
    );
    assert_eq!(row.updated_at.timestamp(), 1735689600);
    assert_eq!(row.source_fidelity, "full");
    assert_eq!(detail.page.fidelity.as_str(), "full");
    assert_eq!(row.indexed_counts(), Some((4, 0)));
    assert_eq!(detail.total_messages, Some(4));
}
