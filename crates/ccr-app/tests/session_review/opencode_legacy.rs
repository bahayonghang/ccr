use super::*;

#[test]
fn legacy_number_is_not_verified_content() {
    check_legacy_field(r#"{"content":123}"#, false);
}

#[test]
fn legacy_boolean_is_not_verified_content_or_output() {
    check_legacy_field(r#"{"content":false}"#, false);
    check_legacy_field(r#"{"output":false}"#, false);
}

#[test]
fn legacy_container_needs_more_than_an_id() {
    check_legacy_field(r#"{"content":{"id":"p"}}"#, false);
}

#[test]
fn legacy_readable_blocks_survive_an_unrecognized_sibling() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let _db = round_three::both_opencode(
        tmp.path(),
        "assistant",
        r#"{"content":[{"text":"verified"},{}]}"#,
    );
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
        assert_eq!(detail.page.messages.len(), 1);
        assert!(detail.page.messages[0].content == "verified");
        assert!(row.indexed_counts().is_none() && detail.total_messages.is_none());
    }
}

#[test]
fn legacy_empty_and_private_content_are_not_damage() {
    check_legacy_field(r#"{"content":[]}"#, true);
    check_legacy_field(r#"{"content":""}"#, true);
    check_legacy_field(
        r#"{"content":{"type":"reasoning","text":"excluded"}}"#,
        true,
    );
}

fn check_legacy_field(part: &str, complete: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let db = round_three::both_opencode(tmp.path(), "assistant", part);
    for count in [0, 1] {
        if count == 1 {
            let sibling = r#"{"content":[{"text":"verified"}]}"#;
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
        let fidelity = if complete { "full" } else { "partial" };
        assert_eq!(
            rows.iter()
                .map(|row| (row.source_fidelity.as_str(), row.indexed_counts()))
                .collect::<Vec<_>>(),
            [(fidelity, complete.then_some((count, 0))); 2]
        );
        for row in rows {
            let detail =
                get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
            assert_eq!(
                (detail.page.fidelity.as_str(), detail.total_messages),
                (fidelity, complete.then_some(count))
            );
            assert_eq!(detail.page.messages.len(), count as usize);
            if count == 1 {
                assert!(detail.page.messages[0].content.trim() == "verified");
            }
        }
    }
}

#[test]
fn both_stores_preserve_legacy_role_calls_without_exposing_arguments() {
    for part in [
        r#"{"role":"tool_call","name":"run"}"#,
        r#"{"role":"function_call","function":{"name":"run"},"arguments":"excluded","is_error":true}"#,
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let (pool, registry) = isolated(tmp.path());
        let _db = round_three::both_opencode(tmp.path(), "assistant", part);
        assert_eq!(
            refresh_archive_with_registry(&pool, &registry)
                .unwrap()
                .total
                .upserted,
            2
        );
        let rows = list_sessions(&pool, Default::default()).unwrap().items;
        assert_eq!(
            rows.iter().map(|r| r.indexed_counts()).collect::<Vec<_>>(),
            [Some((1, 1)); 2]
        );
        for row in rows {
            let detail =
                get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
            assert_eq!(
                (detail.total_messages, detail.page_tool_messages),
                (Some(1), 1)
            );
            let m = &detail.page.messages[0];
            assert!(m.role == "assistant" && m.tool_name.as_deref() == Some("run"));
            assert!(m.content.is_empty() && m.tool_error.is_none() && m.output_ranges.is_none());
        }
    }
}
