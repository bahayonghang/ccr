use super::*;

#[test]
fn private_metadata_never_supplies_a_searchable_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    for (file, hidden, visible) in [
        (
            ".codex/sessions/meta.jsonl",
            r#"{"type":"session_meta","role":"analysis","payload":{"id":"hidden","title":"blocked","cwd":"/blocked/meta"}}"#,
            r#"{"type":"session_meta","payload":{"cwd":"/visible/meta"}}"#,
        ),
        (
            ".codex/archived_sessions/payload.jsonl",
            r#"{"type":"session_meta","payload":{"type":"credentials","cwd":"/blocked/payload"}}"#,
            r#"{"cwd":"/visible/root"}"#,
        ),
        (
            ".codex/sessions/nested.jsonl",
            r#"{"type":"message","message":{"role":"thinking"},"cwd":"/blocked/nested"}"#,
            r#"{"session":{"cwd":"/visible/session"}}"#,
        ),
        (
            ".codex/sessions/none.jsonl",
            r#"{"session":{"type":"turn_context","cwd":"/blocked/session"}}"#,
            "",
        ),
        (
            ".pi/agent/sessions/demo/pi.jsonl",
            r#"{"type":"reasoning","cwd":"/blocked/pi"}"#,
            r#"{"type":"session","cwd":"/visible/pi"}"#,
        ),
    ] {
        write(
            tmp.path(),
            file,
            &format!(
                "{hidden}\n{visible}\n{}",
                r#"{"type":"message","message":{"role":"user","content":"task"}}"#
            ),
        );
    }
    write(
        tmp.path(),
        ".codex/session_index.jsonl",
        r#"{"id":"hidden","thread_name":"blocked"}"#,
    );
    let scan = || {
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
    };
    assert_eq!(scan().upserted, 5);
    let find = |query: &str| {
        list_sessions(
            &pool,
            SessionListRequest {
                query: Some(query.into()),
                ..Default::default()
            },
        )
        .unwrap()
        .items
    };
    let prefix = |cwd: &str| {
        list_sessions(
            &pool,
            SessionListRequest {
                cwd_prefix: Some(cwd.into()),
                ..Default::default()
            },
        )
        .unwrap()
        .items
        .len()
    };
    assert_eq!(
        (
            find("blocked").len(),
            prefix("/blocked"),
            find("/visible").len(),
            prefix("/visible")
        ),
        (0, 0, 4, 4)
    );
    let rows = find("task");
    assert_eq!(rows.len(), 5);
    for row in rows {
        let expected = match row.session_id.as_str() {
            "meta" => "/visible/meta",
            "payload" => "/visible/root",
            "nested" => "/visible/session",
            "none" => "",
            "pi" => "/visible/pi",
            _ => unreachable!(),
        };
        assert!(row.cwd == expected);
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert_eq!(detail.total_messages, Some(1));
        assert!(detail.page.messages[0].content == "task");
    }
    assert_eq!(scan().parsed, 0);
}
