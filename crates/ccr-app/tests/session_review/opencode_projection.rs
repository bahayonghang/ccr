use super::*;

#[test]
fn messages_and_parts_follow_each_stores_order_not_insertion_order() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let storage = tmp.path().join(".local/share/opencode/storage");
    let db = round_three::both_opencode(tmp.path(), "user", r#"{"text":"p"}"#);
    // m 和 p 的创建时间均为 1；其余项按相反的 ID 顺序写入，时间相同且更早。
    for id in ["o", "n"] {
        let header = r#"{"role":"assistant","time":{"created":0}}"#;
        write(&storage, &format!("message/s/{id}.json"), header);
        db.execute("INSERT INTO message VALUES(?1,'s',?2,0)", [id, header])
            .unwrap();
    }
    for (message, id) in [("o", "t"), ("n", "s"), ("m", "r"), ("m", "q")] {
        let part = json!({"messageID":message,"text":id}).to_string();
        write(&storage, &format!("part/{message}/{id}.json"), &part);
        db.execute(
            "INSERT INTO part VALUES(?1,'s',?2,?3,0)",
            [id, message, &part],
        )
        .unwrap();
    }
    let report = refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!((report.total.errors, report.total.upserted), (0, 2));
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 2);
    for row in rows {
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        let expected = match row.source_variant.as_str() {
            "opencode-storage" => [("user", "p\nq\nr"), ("assistant", "s"), ("assistant", "t")],
            "opencode-sqlite" => [("assistant", "s"), ("assistant", "t"), ("user", "q\nr\np")],
            other => panic!("unexpected variant: {other}"),
        };
        assert_eq!(row.source_fidelity, "full");
        assert_eq!(row.indexed_counts(), Some((3, 0)));
        assert_eq!(
            (row.user_message_count, row.assistant_message_count),
            (1, 2)
        );
        assert_eq!(detail.page.fidelity.as_str(), "full");
        assert_eq!(detail.total_messages, Some(3));
        assert_eq!(
            detail
                .page
                .messages
                .iter()
                .map(|m| (m.role.as_str(), m.content.as_str()))
                .collect::<Vec<_>>(),
            expected
        );
    }
}

#[test]
fn both_stores_page_all_450_messages_without_shortening_the_indexed_total() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let storage = tmp.path().join(".local/share/opencode/storage");
    write(&storage, "session/project/s.json", r#"{"id":"s"}"#);
    let mut db = opencode_db(tmp.path());
    let tx = db.transaction().unwrap();
    for index in 0..450 {
        let id = format!("m-{index:04}");
        let header = json!({"role":"assistant","time":{"created":index}}).to_string();
        let part = json!({"text":format!("message {index}")}).to_string();
        write(&storage, &format!("message/s/{id}.json"), &header);
        write(&storage, &format!("part/{id}/p-{index:04}.json"), &part);
        tx.execute(
            "INSERT INTO message VALUES(?1,'s',?2,?3)",
            rusqlite::params![id, header, index],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO part VALUES(?1,'s',?2,?3,?4)",
            rusqlite::params![format!("p-{index:04}"), id, part, index],
        )
        .unwrap();
    }
    tx.commit().unwrap();
    let report = refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!((report.total.errors, report.total.upserted), (0, 2));
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert_eq!(row.indexed_counts(), Some((450, 0)));
        assert_eq!(row.assistant_message_count, 450);
        assert_eq!(row.updated_at.timestamp(), 449);
        let mut before = None;
        for (ordinals, next) in [(250..450, Some(250)), (50..250, Some(50)), (0..50, None)] {
            let detail =
                get_detail_with_registry(&pool, &registry, &row.archive_id, before, Some(200))
                    .unwrap();
            assert_eq!(detail.total_messages, before.is_none().then_some(450));
            let page = detail.page;
            assert_eq!(page.fidelity.as_str(), "full");
            assert_eq!(page.next_before, next);
            assert_eq!(page.messages.len(), ordinals.len());
            for (message, index) in page.messages.iter().zip(ordinals) {
                assert_eq!(message.ordinal, index);
                assert_eq!(message.role, "assistant");
                assert_eq!(message.content, format!("message {index}"));
            }
            before = page.next_before;
        }
    }
}

fn verify_user_part(part: serde_json::Value, full: bool, body: Option<&str>) {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let _db = round_three::both_opencode(tmp.path(), "user", &part.to_string());
    let report = refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!((report.total.errors, report.total.upserted), (0, 2));
    let search = |query: &str| {
        list_sessions(
            &pool,
            SessionListRequest {
                query: Some(query.into()),
                ..Default::default()
            },
        )
        .unwrap()
        .items
        .len()
    };
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 2);
    let count = u32::from(body.is_some());
    let readings = rows
        .iter()
        .map(|row| {
            let detail =
                get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
            let messages = &detail.page.messages;
            (
                row.source_fidelity.as_str(),
                detail.page.fidelity.as_str(),
                row.indexed_counts(),
                detail.total_messages,
                messages.len(),
                messages.first().map(|m| m.content.as_str()) == body,
            )
        })
        .collect::<Vec<_>>();
    let fidelity = if full { "full" } else { "partial" };
    let expected = (
        fidelity,
        fidelity,
        full.then_some((count, 0)),
        full.then_some(count),
        count as usize,
        true,
    );
    assert_eq!((search("excluded"), readings), (0, vec![expected; 2]));
    if let Some(text) = body {
        assert_eq!(search(text), 2);
        assert!(rows.iter().all(|row| row.title.as_deref() == Some(text)));
    }
}

#[test]
fn only_consumed_named_fields_and_all_legacy_fields_affect_fidelity() {
    let damaged = json!({"type":"text", "text":{"text":"excluded"}});
    verify_user_part(
        json!({"type":"message", "content":[
            {"type":"reasoning", "content":damaged},
            {"type":"function_call", "arguments":damaged, "content":damaged},
            {"type":"step-start", "content":damaged},
            {"type":"user", "text":"verified", "output":damaged}
        ]}),
        true,
        Some("verified"),
    );
    verify_user_part(
        json!({"type":"message", "content":{"text":"verified", "output":[damaged]}}),
        false,
        Some("verified"),
    );
    verify_user_part(
        json!({"content":[null, {"text":"verified"}]}),
        false,
        Some("verified"),
    );
}

#[test]
fn named_blocks_cannot_turn_damaged_text_into_a_request_or_certify_totals() {
    verify_user_part(
        json!({"content":{"type":"message","content":{"type":"text","text":{"text":"excluded"}}}}),
        false,
        None,
    );
    verify_user_part(
        json!({"content":[{"type":"message","content":[{"type":"text","text":null}]}]}),
        false,
        None,
    );
    verify_user_part(
        json!({"content":[{"type":"message","text":{"text":"excluded"}}, {"text":"verified"}]}),
        false,
        Some("verified"),
    );
}
