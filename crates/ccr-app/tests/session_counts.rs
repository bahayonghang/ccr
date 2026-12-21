#![allow(clippy::unwrap_used)]

use ccr_app::sessions::{
    SessionListRequest, get_detail_with_registry, list_sessions,
    refresh::refresh_archive_with_registry,
};
use ccr_db::database::{
    DbPool, create_pool,
    migrations::run_all_migrations,
    repositories::usage_repo::{self, SessionSummaryVersion},
};
use ccr_store::sessions::{
    AgentSessionAgentId, AgentSessionProviderRegistry, AgentSessionSourceRef,
};
use rusqlite::{Connection, params};
use serde_json::json;
use std::path::Path;

fn isolated(root: &Path) -> (DbPool, AgentSessionProviderRegistry) {
    let pool = create_pool(&root.join("archive.db"), None).unwrap();
    run_all_migrations(&pool.get().unwrap(), root).unwrap();
    let registry =
        AgentSessionProviderRegistry::new(root.to_path_buf()).without_environment_overrides();
    (pool, registry)
}

#[test]
fn unreadable_opencode_parts_do_not_publish_zero_as_a_verified_total() {
    let temp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(temp.path());
    let root = temp.path().join(".local/share/opencode/storage");
    for (path, data) in [
        ("session/project/s1.json", r#"{"id":"s1"}"#),
        ("message/s1/m1.json", r#"{"id":"m1","role":"assistant"}"#),
        ("part/m1/p1.json", "{"),
    ] {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, data).unwrap();
    }
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let list = list_sessions(&pool, SessionListRequest::default()).unwrap();
    let row = &list.items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    assert_eq!(detail.page.fidelity.as_str(), "partial");
    assert_eq!(detail.total_messages, None);
    assert_eq!(row.indexed_counts(), None);
}

#[test]
fn sqlite_counts_continue_past_the_summary_body_limit() {
    let temp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(temp.path());
    let dir = temp.path().join(".gemini/antigravity/conversations");
    std::fs::create_dir_all(&dir).unwrap();
    let db = Connection::open(dir.join("s.db")).unwrap();
    db.execute_batch(
        "CREATE TABLE messages(role TEXT, content TEXT);
         WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i < 10000)
         INSERT INTO messages SELECT 'user','fixture' FROM seq;
         INSERT INTO messages VALUES('assistant','  '),('system','fixture'),('tool','fixture');",
    )
    .unwrap();
    drop(db);
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let list = list_sessions(&pool, SessionListRequest::default()).unwrap();
    let row = &list.items[0];
    let detail =
        get_detail_with_registry(&pool, &registry, &row.archive_id, None, Some(2)).unwrap();
    assert_eq!(detail.total_messages, Some(10002));
    assert_eq!(detail.page.messages.len(), 2);
    assert_eq!(detail.page_tool_messages, 1);
    assert_eq!(row.indexed_counts(), Some((10002, 1)));
}

fn indexed_pi(
    root: &Path,
    message: &str,
) -> (DbPool, AgentSessionProviderRegistry, AgentSessionSourceRef) {
    let (pool, registry) = isolated(root);
    let dir = root.join(".pi/agent/sessions/fixture");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("s.jsonl"), message).unwrap();
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let source = registry
        .discover(AgentSessionAgentId::Pi)
        .unwrap()
        .remove(0);
    (pool, registry, source)
}

#[test]
fn display_counts_coexist_with_activity_version_on_unchanged_members() {
    let temp = tempfile::tempdir().unwrap();
    let (pool, registry, source) = indexed_pi(
        temp.path(),
        "{\"role\":\"toolResult\",\"content\":\"fixture\"}\n",
    );
    let raw = registry.quick_fingerprint(&source).unwrap();
    let mut both = raw.clone();
    SessionSummaryVersion::ACTIVITY_V2.append_to(&mut both);
    SessionSummaryVersion::DISPLAY_V1.append_to(&mut both);
    assert_eq!(both, format!("{raw}:activity-v2:display-v1"));
    assert!(SessionSummaryVersion::ACTIVITY_V2.is_present(&both));

    // 旧 file_hash 前缀、其他版本和相似标签均不能证明统计口径。
    for (stat, file, expected) in [
        (raw.clone(), format!("display-v1:{raw}"), None),
        (format!("{raw}:activity-v2"), raw.clone(), None),
        (format!("{raw}:display-v10"), raw.clone(), None),
        (
            format!("{raw}:display-v1:activity-v2"),
            raw.clone(),
            Some((1, 1)),
        ),
        (both, raw.clone(), Some((1, 1))),
        (
            format!("{raw}:display-v1:tool-results-v1:transcript-v3:activity-v2"),
            raw.clone(),
            Some((1, 1)),
        ),
        (
            format!("{raw}:display-v1:tool-results-v1:transcript-v4:activity-v2"),
            raw.clone(),
            Some((1, 1)),
        ),
        (
            format!(
                "{raw}:display-v1:transcript-v5:tool-results-v1:transcript-v7:transcript-v6:transcript-v4:activity-v2"
            ),
            raw,
            Some((1, 1)),
        ),
    ] {
        pool.get()
            .unwrap()
            .execute(
                "UPDATE usage_session_archive SET source_stat_hash = ?1, file_hash = ?2",
                params![stat, file],
            )
            .unwrap();
        let list = list_sessions(&pool, SessionListRequest::default()).unwrap();
        assert_eq!(list.items[0].indexed_counts(), expected);
    }
    // 容器重试迫使刷新实际比较带乱序统计、解析和活动标签的当前成员指纹。
    pool.get()
        .unwrap()
        .execute(
            "UPDATE usage_session_source_state SET last_error_code = 'fixture_retry'",
            [],
        )
        .unwrap();
    let report = refresh_archive_with_registry(&pool, &registry)
        .unwrap()
        .total;
    assert_eq!(report.fingerprinted, 1);
    assert_eq!(
        (report.unchanged, report.parsed, report.upserted),
        (1, 0, 0)
    );
}

#[test]
fn activity_only_summaries_recover_newly_readable_tool_results_once() {
    let temp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(temp.path());
    let prompt = r#"{"role":"user","timestamp":"2026-11-05T00:00:00Z","content":"fixture"}"#;
    let codex = r#"{"timestamp":"2027-01-03T00:00:00Z","type":"response_item","payload":{"type":"function_call_output","output":"fixture"}}"#;
    let claude = r#"{"timestamp":"2027-01-02T00:00:00Z","type":"user","message":{"role":"user","content":[{"type":"tool_result","content":"fixture"}]}}"#;
    for (path, text) in [
        (
            ".codex/sessions/rollout-old.jsonl",
            format!("{prompt}\n{codex}\n"),
        ),
        (
            ".claude/projects/demo/old.jsonl",
            format!("{prompt}\n{claude}\n{{\n"),
        ),
        (
            ".pi/agent/sessions/demo/current.jsonl",
            r#"{"role":"user","timestamp":"2026-12-31T00:00:00Z","content":"fixture"}"#.into(),
        ),
        (
            ".local/share/opencode/storage/session/demo/s.json",
            r#"{"id":"s"}"#.into(),
        ),
    ] {
        let path = temp.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    refresh_archive_with_registry(&pool, &registry).unwrap();
    // 保留容器和成员指纹。还原旧解析器漏掉返回的摘要，另保留两个统计不可证实的对照。
    pool.get().unwrap().execute_batch(
        "UPDATE usage_session_archive SET source_stat_hash = file_hash || ':activity-v2',
             updated_at = created_at, message_count = 1, tool_use_count = 0
         WHERE platform IN ('codex', 'claude');
         UPDATE usage_session_archive SET source_stat_hash = replace(source_stat_hash, ':display-v1', '')
         WHERE platform IN ('pi', 'opencode');",
    ).unwrap();
    let list = || list_sessions(&pool, Default::default()).unwrap().items;
    let before = list();
    assert_eq!(before.len(), 4);
    assert!(before.iter().all(|row| row.indexed_counts().is_none()));
    // OpenCode 空会话按文件时间回退，相对次序只比较有消息时间的三项。
    let dated = |row: &&usage_repo::AgentSessionArchiveRow| row.platform != "opencode";
    assert_eq!(before.iter().find(dated).unwrap().platform, "pi");
    let old = before.iter().find(|row| row.platform == "codex").unwrap();
    let detail = get_detail_with_registry(&pool, &registry, &old.archive_id, None, None).unwrap();
    assert_eq!(
        (detail.total_messages, detail.page_tool_messages),
        (Some(2), 1)
    );
    let latest = detail.page.messages[1].timestamp.unwrap();
    assert!(old.updated_at < latest);

    let refresh = || {
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
    };
    let stats = refresh();
    let after = list();
    assert_eq!(after.len(), 4);
    let mut ordered = after.iter().filter(dated);
    let repaired = ordered.next().unwrap();
    assert_eq!(repaired.archive_id, old.archive_id);
    assert_eq!(repaired.updated_at, latest);
    assert_eq!(repaired.indexed_counts(), Some((2, 1)));
    let partial = ordered.next().unwrap();
    assert_eq!(partial.platform, "claude");
    assert_eq!(partial.source_fidelity, "partial");
    assert_eq!(partial.updated_at.to_rfc3339(), "2027-01-02T00:00:00+00:00");
    assert_eq!(ordered.next().unwrap().platform, "pi");
    assert!(
        after
            .iter()
            .filter(|row| row.platform != "codex")
            .all(|row| row.indexed_counts().is_none())
    );
    assert_eq!((stats.fingerprinted, stats.unchanged), (2, 2));
    assert_eq!((stats.parsed, stats.upserted, stats.errors), (2, 2, 0));
    let again = refresh();
    assert_eq!((again.fingerprinted, again.unchanged), (0, 4));
    assert_eq!((again.parsed, again.upserted, again.errors), (0, 0, 0));
}

#[test]
fn legacy_counts_stay_unverified_until_normal_incremental_reparse() {
    let temp = tempfile::tempdir().unwrap();
    let message = "{\"role\":\"assistant\",\"tool_name\":\"read\",\"content\":\"fixture\"}\n";
    let (pool, registry, source) = indexed_pi(temp.path(), message);
    let raw = registry.quick_fingerprint(&source).unwrap();
    let container = registry.container_fingerprint(&source).unwrap();
    let list = || {
        list_sessions(&pool, SessionListRequest::default())
            .unwrap()
            .items
            .remove(0)
    };
    assert_eq!(list().indexed_counts(), Some((1, 1)));
    let conn = pool.get().unwrap();
    let states = usage_repo::get_agent_session_source_states(&conn).unwrap();
    assert_eq!(states[0].source_stat_hash, container);
    // 按原始 file_hash 查找并模拟旧统计，只移除统计标签，保留其他摘要版本。
    let matched = conn
        .execute(
            "UPDATE usage_session_archive
             SET source_stat_hash = replace(source_stat_hash, ':display-v1', ''), message_count = 2
             WHERE file_hash = ?1",
            [raw],
        )
        .unwrap();
    drop(conn);
    assert_eq!(matched, 1);
    let legacy = list();
    assert_eq!(legacy.message_count, 2);
    assert_eq!(legacy.indexed_counts(), None);
    let skipped = refresh_archive_with_registry(&pool, &registry)
        .unwrap()
        .total;
    assert_eq!(
        (skipped.unchanged, skipped.parsed, skipped.upserted),
        (1, 0, 0)
    );
    assert_eq!(list().indexed_counts(), None);
    let detail =
        get_detail_with_registry(&pool, &registry, &legacy.archive_id, None, None).unwrap();
    assert_eq!(detail.total_messages, Some(1));
    std::fs::write(&source.physical_path, message.repeat(2)).unwrap();
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .parsed,
        1
    );
    let updated = list();
    assert_eq!(updated.archive_id, legacy.archive_id);
    assert_eq!(updated.indexed_counts(), Some((2, 2)));
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .unchanged,
        1
    );
}

#[test]
fn incomplete_reads_never_claim_a_total_even_on_the_latest_page() {
    let temp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(temp.path());
    let pi = temp.path().join(".pi/agent/sessions/fixture");
    let locked = temp.path().join(".gemini/antigravity-cli/conversations");
    std::fs::create_dir_all(&pi).unwrap();
    std::fs::create_dir_all(&locked).unwrap();
    std::fs::write(locked.join("a1.pb"), b"fixture").unwrap();
    std::fs::write(
        pi.join("s.jsonl"),
        "{\"role\":\"toolResult\",\"content\":\"fixture\"}\n{\n",
    )
    .unwrap();
    refresh_archive_with_registry(&pool, &registry).unwrap();
    // 归档锁定状态不应被进程级密钥可用性提升为部分可读。
    pool.get()
        .unwrap()
        .execute(
            "UPDATE usage_session_archive SET source_fidelity = 'locked' WHERE platform = 'antigravity'",
            [],
        )
        .unwrap();
    let list = list_sessions(&pool, SessionListRequest::default()).unwrap();
    assert_eq!(list.items.len(), 2);
    for row in list.items {
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        let (fidelity, readable) = if row.platform == "pi" {
            ("partial", 1)
        } else {
            ("locked", 0)
        };
        assert_eq!(row.source_fidelity, fidelity);
        assert_eq!(row.indexed_counts(), None);
        assert_eq!(detail.page.fidelity.as_str(), fidelity);
        assert_eq!(detail.page.messages.len(), readable);
        assert_eq!(detail.page_tool_messages, readable);
        assert_eq!(detail.total_messages, None);
    }
}

#[test]
fn detail_counts_come_from_the_read_not_a_stale_summary_or_page_size() {
    let temp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(temp.path());
    let dir = temp.path().join(".pi/agent/sessions/fixture");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("s.jsonl");
    let prompt = "{\"role\":\"user\",\"content\":\"fixture\"}\n";
    std::fs::write(&path, prompt.repeat(56)).unwrap();
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let list = list_sessions(&pool, SessionListRequest::default()).unwrap();
    let row = &list.items[0];
    assert_eq!(row.message_count, 56);
    let id = &row.archive_id;
    let extra = concat!(
        "{\"role\":\"assistant\",\"content\":[{\"type\":\"toolCall\",\"name\":\"read\"}]}\n",
        "{\"role\":\"toolResult\",\"content\":\"fixture\"}\n",
        "{\"role\":\"user\",\"content\":\"fixture\"}\n",
        "{\"role\":\"assistant\",\"content\":\"fixture\"}\n",
    );
    std::fs::write(&path, prompt.repeat(56) + extra).unwrap();
    let latest = get_detail_with_registry(&pool, &registry, id, None, Some(3)).unwrap();
    assert_eq!(latest.page.messages.len(), 3);
    assert_eq!(latest.total_messages, Some(60));
    assert_eq!(latest.page_tool_messages, 1);
    let earlier =
        get_detail_with_registry(&pool, &registry, id, latest.page.next_before, Some(57)).unwrap();
    assert_eq!(earlier.page.messages.len(), 57);
    assert_eq!(earlier.total_messages, None);
    assert_eq!(earlier.page_tool_messages, 1);
    let all = get_detail_with_registry(&pool, &registry, id, None, None).unwrap();
    assert_eq!(all.page.messages.len(), 60);
    assert_eq!(all.total_messages, Some(60));
    assert_eq!(all.page_tool_messages, 2);
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let fresh = list_sessions(&pool, SessionListRequest::default()).unwrap();
    assert_eq!(fresh.items[0].message_count, 60);
    assert_eq!(fresh.items[0].tool_use_count, 2);
}

#[test]
fn mixed_session_counts_each_displayed_identity_once() {
    let temp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(temp.path());
    let dir = temp.path().join(".local/share/opencode");
    std::fs::create_dir_all(&dir).unwrap();
    let db = Connection::open(dir.join("opencode.db")).unwrap();
    db.execute_batch(
        "CREATE TABLE session(id TEXT PRIMARY KEY, title TEXT, directory TEXT, time_created INTEGER, time_updated INTEGER);
         CREATE TABLE message(id TEXT PRIMARY KEY, session_id TEXT, data TEXT, time_created INTEGER);
         CREATE TABLE part(id TEXT PRIMARY KEY, session_id TEXT, message_id TEXT, data TEXT, time_created INTEGER);
         INSERT INTO session VALUES('s','fixture','/fixture',1000,2000);",
    )
    .unwrap();
    for i in 0..60 {
        let role = match i {
            0..=52 => "user",
            53 => "assistant",
            54 => "tool",
            55..=58 => "system",
            _ => "custom",
        };
        let part = if i == 53 {
            json!({"tool":"read", "text":"fixture"})
        } else {
            json!({"text":"fixture"})
        };
        db.execute(
            "INSERT INTO message VALUES(?1,'s',?2,?3)",
            params![i.to_string(), json!({"role":role}).to_string(), i + 1000],
        )
        .unwrap();
        db.execute(
            "INSERT INTO part VALUES(?1,'s',?1,?2,?3)",
            params![i.to_string(), part.to_string(), i + 1000],
        )
        .unwrap();
    }
    drop(db);
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let list = list_sessions(&pool, SessionListRequest::default()).unwrap();
    assert_eq!(list.items.len(), 1);
    let row = &list.items[0];
    let detail = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
    let messages = &detail.page.messages;
    assert_eq!(messages.len(), 60);
    assert!(messages.iter().map(|m| m.ordinal).eq(0..60));
    assert_eq!(messages[53].tool_name.as_deref(), Some("read"));
    assert_eq!(messages[54].role, "tool");
    assert_eq!(messages[55].role, "system");
    assert_eq!(messages[59].role, "custom");
    // 旧算法把助手计了两次，又漏掉五条系统及自定义角色消息。
    assert_eq!(
        (
            row.user_message_count,
            row.assistant_message_count,
            row.tool_use_count
        ),
        (53, 1, 2)
    );
    assert_eq!(row.message_count, 60);
    assert_eq!(row.indexed_counts(), Some((60, 2)));
    assert_eq!(detail.total_messages, Some(60));
    assert_eq!(detail.page_tool_messages, 2);
}
