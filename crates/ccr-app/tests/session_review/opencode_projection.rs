use super::*;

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
