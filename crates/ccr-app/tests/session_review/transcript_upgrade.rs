use super::*;

#[test]
fn v10_reprojects_only_readable_live_members_and_retries_failed_history() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let dir = tmp.path().join(".pi/agent/sessions/project");
    let data = r#"{"role":"user","content":"task","timestamp":1735689600}
{"role":"assistant","content":[{"type":"tool","state":{"output":null,"is_error":false}}],"timestamp":1735689601}"#;
    for file in [
        "repair.jsonl",
        "failed.jsonl",
        "gone.jsonl",
        "current.jsonl",
    ] {
        write(&dir, file, data);
    }
    let scan = || {
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
    };
    let search = |term: &str| {
        list_sessions(
            &pool,
            SessionListRequest {
                query: Some(term.into()),
                ..Default::default()
            },
        )
        .unwrap()
        .items
    };
    assert_eq!(scan().upserted, 4);
    let original = search("repair").remove(0);
    // 旧候选保留真实容器指纹；模拟一个不可解码的原件和一条已经缺失的历史。
    pool.get().unwrap().execute_batch(
        "UPDATE usage_session_archive SET source_stat_hash=file_hash || ':activity-v2:tool-results-v1:transcript-v10:display-v1',
         message_count=2,tool_use_count=1,cwd='/old-path',updated_at='2025-01-01T00:00:01Z' WHERE session_id!='current';
         UPDATE usage_session_archive SET source_state='missing',raw_deleted_at=NULL WHERE session_id='gone';"
    ).unwrap();
    fs::remove_file(dir.join("gone.jsonl")).unwrap();
    write(&dir, "failed.jsonl", "{");
    let upgrade = scan();
    assert_eq!(
        (upgrade.upserted, upgrade.unchanged, upgrade.errors),
        (1, 1, 1)
    );
    let row = search("repair").remove(0);
    assert!(row.archive_id == original.archive_id);
    assert_eq!(row.indexed_counts(), Some((1, 0)));
    assert_eq!(row.updated_at.timestamp(), 1735689600);
    let historical = search("old-path");
    assert_eq!(historical.len(), 2);
    assert!(
        historical
            .iter()
            .all(|r| r.activity_known && r.updated_at.timestamp() == 1735689601)
    );
    let retry = scan();
    assert_eq!((retry.errors, retry.upserted, retry.unchanged), (1, 0, 2));
    write(&dir, "failed.jsonl", data);
    assert_eq!(scan().upserted, 1);
    let retained = search("old-path");
    assert_eq!(retained.len(), 1);
    assert!(retained[0].session_id == "gone" && retained[0].activity_known);
    let warm = scan();
    assert_eq!((warm.parsed, warm.fingerprinted, warm.unchanged), (0, 0, 3));
}
