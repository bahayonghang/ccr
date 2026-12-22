use super::*;

#[test]
fn both_stores_validate_late_blocks_after_clipping_and_finding_a_call_name() {
    let prefix = "x".repeat(256 * 1024);
    let first =
        json!({"type":"text","text":format!("{prefix}overflow"),"tool":"first"}).to_string();
    for (block, full) in [
        (json!({"type":"reasoning","content":[{}]}), true),
        (
            json!({"type":"text","text":null,"content":"excluded"}),
            false,
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let (pool, registry) = isolated(tmp.path());
        let db = round_three::both_opencode(tmp.path(), "assistant", &first);
        let late = json!({
            "role":"tool_call","name":"second","arguments":{"content":[{}]},
            "output":[block]
        })
        .to_string();
        write(
            tmp.path(),
            ".local/share/opencode/storage/part/m/q.json",
            &late,
        );
        db.execute("INSERT INTO part VALUES('q','s','m',?1,2)", [&late])
            .unwrap();

        let report = refresh_archive_with_registry(&pool, &registry).unwrap();
        assert_eq!((report.total.errors, report.total.upserted), (0, 2));
        let rows = list_sessions(&pool, Default::default()).unwrap().items;
        assert_eq!(rows.len(), 2);
        for row in rows {
            let detail =
                get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
            let fidelity = if full { "full" } else { "partial" };
            assert_eq!(row.source_fidelity, fidelity);
            assert_eq!(detail.page.fidelity.as_str(), fidelity);
            assert_eq!(row.indexed_counts(), full.then_some((1, 1)));
            assert_eq!(detail.total_messages, full.then_some(1));
            assert_eq!(detail.page.messages.len(), 1);
            let msg = &detail.page.messages[0];
            assert!(msg.clipped && msg.content == prefix);
            assert_eq!(msg.tool_name.as_deref(), Some("first"));
            assert_eq!(msg.tool_error, None);
        }
    }
}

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
fn both_stores_check_private_header_ownership_even_for_sqlite_blobs() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let db = round_three::both_opencode(tmp.path(), "user", r#"{"text":"hidden"}"#);
    let set_header = |header: &str| {
        write(
            tmp.path(),
            ".local/share/opencode/storage/message/s/m.json",
            header,
        );
        db.execute("UPDATE message SET data=CAST(?1 AS BLOB)", [header])
            .unwrap();
    };
    set_header(r#"{"id":"m","sessionID":"s","role":"user","type":"reasoning"}"#);
    let scan = || {
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
    };
    let first = scan();
    assert_eq!((first.errors, first.partial, first.upserted), (0, 0, 2));
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 2);
    for row in &rows {
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert_eq!(row.indexed_counts(), Some((0, 0)));
        assert_eq!(detail.total_messages, Some(0));
        assert!(detail.page.messages.is_empty());
    }

    set_header(r#"{"id":"m","sessionID":"other","type":"reasoning"}"#);
    let failed = scan();
    assert_eq!((failed.errors, failed.partial, failed.upserted), (2, 0, 0));
    for row in rows {
        assert!(get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).is_err());
    }
}

#[test]
fn sqlite_undecodable_keys_cannot_certify_zero_or_recover_from_payload_ids() {
    for mutation in [
        "UPDATE message SET id=x'ff'",
        "UPDATE part SET id=CAST(x'ff' AS TEXT)",
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let (pool, registry) = isolated(tmp.path());
        let db = opencode_db(tmp.path());
        db.execute_batch(
            r#"INSERT INTO message VALUES('m','s','{"id":"m","role":"user"}',1);
               INSERT INTO part VALUES('p','s','m','{"id":"p","text":"unverified"}',1);"#,
        )
        .unwrap();
        db.execute_batch(mutation).unwrap();
        let scan = || {
            refresh_archive_with_registry(&pool, &registry)
                .unwrap()
                .total
        };
        let first = scan();
        assert_eq!((first.errors, first.partial, first.upserted), (0, 1, 1));
        let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert!(detail.page.messages.is_empty());
        assert_eq!(detail.page.fidelity.as_str(), "partial");
        assert_eq!(row.source_fidelity, "partial");
        assert_eq!(row.indexed_counts(), None);
        assert_eq!(detail.total_messages, None);
        let next = scan();
        assert_eq!((next.parsed, next.unchanged), (0, 1));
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
