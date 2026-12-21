use super::*;

#[test]
fn v9_live_summary_is_repaired_once_without_losing_historical_activity() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    for id in ["old", "sibling", "gone"] {
        write(
            tmp.path(),
            &format!(".codex/sessions/{id}.jsonl"),
            r#"{"type":"session_meta","payload":{"role":"analysis","cwd":"/blocked"}}
{"type":"response_item","payload":{"type":"message","role":"user","content":"task"},"timestamp":1735689600.1}
{"role":"tool","output":null,"timestamp":1735689601}"#,
        );
    }
    let scan = || {
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
    };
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
    assert_eq!(scan().upserted, 3);
    fs::remove_file(tmp.path().join(".codex/sessions/gone.jsonl")).unwrap();
    // 复原候选版的旧摘要，保留原件和容器指纹；未变化的同级会话仍应快跳。
    pool.get().unwrap().execute_batch(
        "UPDATE usage_session_archive SET source_stat_hash=file_hash || ':activity-v2:tool-results-v1:transcript-v9:display-v1'
         WHERE session_id IN ('old','gone');
         UPDATE usage_session_archive SET cwd='/blocked',message_count=2,tool_use_count=1,
         updated_at='2025-01-01T00:00:01Z' WHERE session_id='old';
         UPDATE usage_session_archive SET source_state='missing',raw_deleted_at=NULL WHERE session_id='gone';"
    ).unwrap();
    let old = search("blocked").remove(0);
    let repaired = scan();
    assert_eq!(
        (repaired.parsed, repaired.unchanged, search("blocked").len()),
        (1, 1, 0)
    );
    let rows = search("task");
    let row = rows
        .iter()
        .find(|row| row.archive_id == old.archive_id)
        .unwrap();
    assert_eq!(row.indexed_counts(), Some((1, 0)));
    assert_eq!(
        row.updated_at.timestamp_nanos_opt(),
        Some(1_735_689_600_100_000_000)
    );
    assert!(
        rows.iter()
            .any(|row| row.session_id == "gone" && row.activity_known)
    );
    let warm = scan();
    assert_eq!((warm.parsed, warm.fingerprinted, warm.unchanged), (0, 0, 2));
}
