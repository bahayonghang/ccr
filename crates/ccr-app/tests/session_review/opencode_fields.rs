use super::*;

fn check_fields(part: &str, full: bool, expected: Option<&str>) {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let _db = round_three::both_opencode(tmp.path(), "assistant", part);
    let report = refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!((report.total.errors, report.total.upserted), (0, 2));
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 2);
    for row in rows {
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        let fidelity = if full { "full" } else { "partial" };
        assert_eq!(
            (row.source_fidelity.as_str(), detail.page.fidelity.as_str()),
            (fidelity, fidelity)
        );
        let count = u32::from(expected.is_some());
        // 完整样本中只有工具返回产生可见消息（包括显式空返回）。
        assert_eq!(row.indexed_counts(), full.then_some((count, count)));
        if full {
            assert_eq!(detail.page_tool_messages, count as usize);
        }
        assert_eq!(detail.total_messages, full.then_some(count));
        assert_eq!(detail.page.messages.len(), count as usize);
        if let Some(text) = expected {
            assert!(detail.page.messages[0].content == text);
        }
    }
}

#[test]
fn damaged_legacy_fields_recover_only_verified_fragments() {
    check_fields(
        r#"{"role":"tool","output":[{"text":"first"},{"type":"text","text":null},{"text":"last"}]}"#,
        false,
        Some("first\nlast"),
    );
    check_fields(
        r#"{"role":"tool","text":"kept","content":123}"#,
        false,
        Some("kept"),
    );
    check_fields(r#"{"text":{"text":"excluded"}}"#, false, None);
    check_fields(
        r#"{"content":[{"type":"text","text":{},"content":"excluded"},{"text":"kept"}]}"#,
        false,
        Some("kept"),
    );
    check_fields(
        r#"{"role":"tool_call","name":"run","output":42,"arguments":"excluded"}"#,
        false,
        Some(""),
    );
}

#[test]
fn every_supplied_legacy_field_must_be_decodable() {
    check_fields(
        r#"{"content":[{"type":"text","text":null}],"output":[]}"#,
        false,
        None,
    );
    check_fields(r#"{"content":"kept","output":false}"#, false, Some("kept"));
    check_fields(r#"{"content":[],"text":42}"#, false, None);
    check_fields(
        r#"{"content":[{"role":"tool","output":[{}]},{"text":"kept"}]}"#,
        false,
        Some("kept"),
    );
    check_fields(
        r#"{"content":[{"type":"reasoning","text":"excluded"}],"output":[]}"#,
        true,
        None,
    );
}

#[test]
fn a_tool_role_does_not_certify_damaged_legacy_blocks() {
    check_fields(
        r#"{"role":"tool","content":[{"type":"text","text":123}]}"#,
        false,
        None,
    );
    check_fields(
        r#"{"role":"tool","output":[{"type":"text","text":"ok"}]}"#,
        true,
        Some("ok"),
    );
    check_fields(r#"{"role":"tool","output":[]}"#, true, Some(""));
}
