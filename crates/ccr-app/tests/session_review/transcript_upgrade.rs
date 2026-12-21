use super::*;

#[test]
fn refresh_replaces_a_cached_discarded_clock_but_keeps_removed_activity() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let dir = tmp.path().join(".pi/agent/sessions/p");
    for id in ["repair", "gone", "current"] {
        write(
            &dir,
            &format!("{id}.jsonl"),
            &format!(
                "{}\n{}\n{}",
                json!({"role":"user","content":id,"timestamp":10}),
                r#"{"message":{"role":"tool","output":"actual"},"payload":{"type":"input_image","timestamp":900}}"#,
                r#"{"type":"system","message":{"role":"tool","type":"tool_result","output":"actual","timestamp":20}}"#,
            ),
        );
    }
    let scan = || {
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
    };
    let list = || list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(scan().upserted, 3);
    let before = list();
    let original = before
        .iter()
        .find(|r| r.title.as_deref() == Some("repair"))
        .unwrap();
    pool.get().unwrap().execute_batch(
        "UPDATE usage_session_archive SET source_stat_hash=file_hash || ':activity-v2:tool-results-v1:transcript-v13:display-v1',
         message_count=2,tool_use_count=1,updated_at='1970-01-01T00:15:00Z' WHERE title!='current';
         UPDATE usage_session_archive SET source_state='missing',raw_deleted_at=NULL WHERE title='gone';"
    ).unwrap();
    fs::remove_file(dir.join("gone.jsonl")).unwrap();
    let refresh = scan();
    let rows = list();
    let repaired = rows
        .iter()
        .find(|r| r.archive_id == original.archive_id)
        .unwrap();
    assert_eq!(
        (
            refresh.upserted,
            refresh.unchanged,
            repaired.indexed_counts(),
            repaired.updated_at.timestamp()
        ),
        (1, 1, Some((3, 2)), 20)
    );
    assert!(rows.iter().any(|r| r.title.as_deref() == Some("gone")
        && r.activity_known
        && r.updated_at.timestamp() == 900));
    let warm = scan();
    assert_eq!((warm.unchanged, warm.parsed, warm.fingerprinted), (2, 0, 0));
}

#[test]
fn matching_v12_fingerprint_cannot_freeze_child_clock_or_missing_empty_result() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    for id in ["live", "gone", "current"] {
        write(
            tmp.path(),
            &format!(".kimi/sessions/{id}/wire.jsonl"),
            &format!(
                "{}\n{}\n{}",
                json!({"type":"turn.prompt","timestamp":50,"input":id}),
                r#"{"type":"context.append_loop_event","event":{"type":"tool.result","time":{"created":100},"result":{"timestamp":900,"output":"actual"}}}"#,
                r#"{"message":{"type":"ToolResult","payload":{"timestamp":200,"output":[]}}}"#,
            ),
        );
    }
    let scan = || {
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
    };
    let list = || list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(scan().upserted, 3);
    let live = list()
        .into_iter()
        .find(|row| row.title.as_deref() == Some("live"))
        .unwrap();
    // 保持原件、容器及成员指纹不变，只还原旧读法实际产生的摘要。
    pool.get().unwrap().execute_batch(
        "UPDATE usage_session_archive SET source_stat_hash=file_hash || ':activity-v2:tool-results-v1:transcript-v12:display-v1',
          message_count=2,tool_use_count=1,updated_at='1970-01-01T00:15:00Z' WHERE title!='current';
         UPDATE usage_session_archive SET source_state='missing',raw_deleted_at=NULL WHERE title='gone';"
    ).unwrap();
    fs::remove_file(tmp.path().join(".kimi/sessions/gone/wire.jsonl")).unwrap();
    let refresh = scan();
    let rows = list();
    let repaired = rows
        .iter()
        .find(|row| row.archive_id == live.archive_id)
        .unwrap();
    let detail = get_detail_with_registry(&pool, &registry, &live.archive_id, None, None).unwrap();
    assert_eq!(detail.total_messages, Some(3));
    assert_eq!(
        (
            refresh.upserted,
            refresh.unchanged,
            repaired.updated_at.timestamp(),
            repaired.indexed_counts()
        ),
        (1, 1, 200, Some((3, 2)))
    );
    assert!(rows.iter().any(|row| row.title.as_deref() == Some("gone")
        && row.activity_known
        && row.updated_at.timestamp() == 900));
    let warm = scan();
    assert_eq!((warm.unchanged, warm.parsed, warm.fingerprinted), (2, 0, 0));
}

#[test]
fn v11_repairs_only_live_kimi_projections_and_preserves_failed_history() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let dir = tmp.path().join(".kimi/sessions");
    let data = r#"{"type":"turn.prompt","timestamp":100,"input":"task"}
{"type":"context.append_loop_event","time":{"created":200},"event":{"type":"tool.result","output":"actual","result":{"type":"input_image","timestamp":900}}}"#;
    for id in ["repair", "current", "failed", "gone"] {
        write(&dir, &format!("{id}/wire.jsonl"), &data.replace("task", id));
    }
    let scan = || {
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
    };
    let list = || list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(scan().upserted, 4);
    let rows = list();
    let id = |name: &str| {
        &rows
            .iter()
            .find(|r| r.title.as_deref() == Some(name))
            .unwrap()
            .archive_id
    };
    // 模拟已有指纹和旧投影。故障不能冲掉旧行，缺失记录的历史时间仍可读。
    let conn = pool.get().unwrap();
    conn.execute("UPDATE usage_session_archive SET source_stat_hash=file_hash || ':activity-v2:tool-results-v1:transcript-v11:display-v1',
        title='stale',updated_at='1970-01-01T00:15:00Z' WHERE archive_id!=?1", [id("current")]).unwrap();
    conn.execute("UPDATE usage_session_archive SET source_state='missing',raw_deleted_at=NULL WHERE archive_id=?1", [id("gone")]).unwrap();
    drop(conn);
    fs::remove_file(dir.join("gone/wire.jsonl")).unwrap();
    write(&dir, "failed/wire.jsonl", "{");
    let upgraded = scan();
    assert_eq!(
        (upgraded.upserted, upgraded.unchanged, upgraded.errors),
        (1, 1, 1)
    );
    let repaired = list();
    for name in ["repair", "current", "failed", "gone"] {
        let row = repaired.iter().find(|r| &r.archive_id == id(name)).unwrap();
        let stale = matches!(name, "gone" | "failed");
        assert!(row.activity_known);
        assert_eq!(row.updated_at.timestamp(), if stale { 900 } else { 200 });
        assert_eq!(
            row.title.as_deref(),
            Some(if stale { "stale" } else { name })
        );
    }
    let retry = scan();
    assert_eq!((retry.errors, retry.upserted, retry.unchanged), (1, 0, 2));
    write(&dir, "failed/wire.jsonl", &data.replace("task", "failed"));
    assert_eq!(scan().upserted, 1);
    let warm = scan();
    assert_eq!((warm.parsed, warm.fingerprinted, warm.unchanged), (0, 0, 3));
}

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
