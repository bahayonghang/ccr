#![allow(clippy::unwrap_used)]

use ccr_app::sessions::{
    SessionListRequest, get_detail_with_registry, list_sessions,
    refresh::refresh_archive_with_registry,
};
use ccr_db::database::{DbPool, create_pool, migrations::run_all_migrations};
use ccr_store::sessions::{AgentSessionAgentId, AgentSessionProviderRegistry};
use serde_json::json;
use std::{fs, path::Path};

#[path = "session_review/antigravity_evidence.rs"]
mod antigravity_evidence;
#[path = "session_review/antigravity_visibility.rs"]
mod antigravity_visibility;
#[path = "session_review/block_projection.rs"]
mod block_projection;
#[path = "session_review/branch_ownership.rs"]
mod branch_ownership;
#[path = "session_review/codex_prompt_title.rs"]
mod codex_prompt_title;
#[path = "session_review/cwd_visibility.rs"]
mod cwd_visibility;
#[path = "session_review/decimal_clocks.rs"]
mod decimal_clocks;
#[path = "session_review/display_consistency.rs"]
mod display_consistency;
#[path = "session_review/envelope_paths.rs"]
mod envelope_paths;
#[path = "session_review/error_ownership.rs"]
mod error_ownership;
#[path = "session_review/final_projection.rs"]
mod final_projection;
#[cfg(windows)]
#[path = "session_review/grok_read_retry.rs"]
mod grok_read_retry;
#[path = "session_review/kimi_empty_arrays.rs"]
mod kimi_empty_arrays;
#[path = "session_review/kimi_envelopes.rs"]
mod kimi_envelopes;
#[path = "session_review/kimi_field_owners.rs"]
mod kimi_field_owners;
#[path = "session_review/kimi_turn_chain.rs"]
mod kimi_turn_chain;
#[path = "session_review/local_metadata.rs"]
mod local_metadata;
#[path = "session_review/message_envelope.rs"]
mod message_envelope;
#[path = "session_review/opencode_blocks.rs"]
mod opencode_blocks;
#[path = "session_review/opencode_fidelity.rs"]
mod opencode_fidelity;
#[path = "session_review/opencode_fields.rs"]
mod opencode_fields;
#[path = "session_review/opencode_legacy.rs"]
mod opencode_legacy;
#[path = "session_review/opencode_membership.rs"]
mod opencode_membership;
#[cfg(windows)]
#[path = "session_review/opencode_prefix.rs"]
mod opencode_prefix;
#[path = "session_review/opencode_projection.rs"]
mod opencode_projection;
#[path = "session_review/opencode_read_retry.rs"]
mod opencode_read_retry;
#[path = "session_review/opencode_recovery.rs"]
mod opencode_recovery;
#[cfg(any(windows, unix))]
#[path = "session_review/path_identity.rs"]
mod path_identity;
#[path = "session_review/path_questions.rs"]
mod path_questions;
#[path = "session_review/pi_output_wrappers.rs"]
mod pi_output_wrappers;
#[path = "session_review/projection_backfill.rs"]
mod projection_backfill;
#[path = "session_review/projection_boundaries.rs"]
mod projection_boundaries;
#[path = "session_review/provider_clocks.rs"]
mod provider_clocks;
#[path = "session_review/provider_selection.rs"]
mod provider_selection;
#[path = "session_review/recheck.rs"]
mod recheck;
#[path = "session_review/recursive_speech.rs"]
mod recursive_speech;
#[path = "session_review/result_admission.rs"]
mod result_admission;
#[path = "session_review/result_evidence.rs"]
mod result_evidence;
#[path = "session_review/result_identity.rs"]
mod result_identity;
#[path = "session_review/result_provenance.rs"]
mod result_provenance;
#[path = "session_review/result_selection.rs"]
mod result_selection;
#[path = "session_review/rollout_titles.rs"]
mod rollout_titles;
#[path = "session_review/round_five.rs"]
mod round_five;
#[path = "session_review/round_four.rs"]
mod round_four;
#[path = "session_review/round_six.rs"]
mod round_six;
#[path = "session_review/round_six_followup.rs"]
mod round_six_followup;
#[path = "session_review/round_three.rs"]
mod round_three;
#[path = "session_review/selected_speech.rs"]
mod selected_speech;
#[path = "session_review/selected_visibility.rs"]
mod selected_visibility;
#[path = "session_review/speaker_boundaries.rs"]
mod speaker_boundaries;
#[path = "session_review/trajectory_semantics.rs"]
mod trajectory_semantics;
#[path = "session_review/transcript_upgrade.rs"]
mod transcript_upgrade;

fn isolated(root: &Path) -> (DbPool, AgentSessionProviderRegistry) {
    let pool = create_pool(&root.join("archive.db"), None).unwrap();
    run_all_migrations(&pool.get().unwrap(), root).unwrap();
    (
        pool,
        AgentSessionProviderRegistry::new(root.to_owned()).without_environment_overrides(),
    )
}

/// 记录此后对归档各表的每次写入，值没有变化的重写也算。
/// 只排除每次都会更新的完整索引时间，所以不能再用整个库的 data_version 判断。
fn log_archive_writes(conn: &rusqlite::Connection) {
    let tables: Vec<String> = conn
        .prepare(
            "SELECT name FROM sqlite_master
             WHERE type = 'table' AND name NOT LIKE 'sqlite_%'
               AND name != 'usage_session_index_state'",
        )
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    for table in ["usage_session_archive", "usage_session_source_state"] {
        assert!(tables.iter().any(|name| name == table), "{table}");
    }
    conn.execute_batch("CREATE TABLE archive_write_log(id INTEGER PRIMARY KEY)")
        .unwrap();
    for table in tables {
        for event in ["INSERT", "UPDATE", "DELETE"] {
            conn.execute_batch(&format!(
                "CREATE TRIGGER \"log_{table}_{event}\" AFTER {event} ON \"{table}\"
                 BEGIN INSERT INTO archive_write_log VALUES (NULL); END"
            ))
            .unwrap();
        }
    }
}

fn archive_writes(conn: &rusqlite::Connection) -> i64 {
    conn.query_row("SELECT count(*) FROM archive_write_log", [], |row| {
        row.get(0)
    })
    .unwrap()
}

fn write(root: &Path, relative: &str, data: &str) {
    let file = root.join(relative);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, data).unwrap();
}

#[test]
fn antigravity_decode_gaps_and_plaintext_fallback_never_certify_counts() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let home = tmp.path().join(".gemini/antigravity");
    write(&home, "conversations/a.db", "invalid");
    write(&home, "brain/a/note.md", "fixture");
    let db = rusqlite::Connection::open(home.join("conversations/b.db")).unwrap();
    db.execute_batch(
        "CREATE TABLE messages(role TEXT,content TEXT);
        INSERT INTO messages VALUES('assistant','fixture'),('tool',x'ff');",
    )
    .unwrap();
    drop(db);
    rusqlite::Connection::open(home.join("conversations/c.db"))
        .unwrap()
        .execute_batch("CREATE TABLE messages(role TEXT,content TEXT);")
        .unwrap();
    write(&home, "brain/c/note.md", "fixture");
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(scan().total.errors, 1);
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 3);
    for row in rows {
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert_eq!(row.indexed_counts(), None);
        assert_eq!(row.source_fidelity, "partial");
        assert_eq!(detail.total_messages, None);
        assert_eq!(detail.page.messages.len(), 1);
    }
    // 正常的部分记录仍快跳；只有主库损坏的 a.db 重试，不能把明文回退当成成功。
    let retry = scan().total;
    assert_eq!(
        (retry.unchanged, retry.parsed, retry.errors, retry.upserted),
        (2, 1, 1, 0)
    );
}

#[test]
fn antigravity_sqlite_uses_message_clocks_and_results_beyond_retention() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let dir = tmp.path().join(".gemini/antigravity/conversations");
    fs::create_dir_all(&dir).unwrap();
    let db = rusqlite::Connection::open(dir.join("history.db")).unwrap();
    db.execute_batch("CREATE TABLE messages(role TEXT,content TEXT,created_at,tool_name TEXT,is_error INTEGER);
        WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i < 10000)
        INSERT INTO messages SELECT 'user','fixture',1735689600,NULL,NULL FROM seq;
        INSERT INTO messages VALUES ('tool','  failed','2025-02-01T00:00:00Z','read',1),('tool',NULL,1735689601000,'run',1);").unwrap();
    drop(db);
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = list_sessions(&pool, Default::default())
        .unwrap()
        .items
        .remove(0);
    let detail =
        get_detail_with_registry(&pool, &registry, &row.archive_id, None, Some(2)).unwrap();
    assert_eq!(row.updated_at.timestamp(), 1738368000);
    assert_eq!(row.indexed_counts(), Some((10002, 2)));
    assert_eq!(detail.total_messages, Some(10002));
    let messages = &detail.page.messages;
    assert_eq!(messages[0].timestamp, Some(row.updated_at));
    assert_eq!(messages[1].timestamp.unwrap().timestamp(), 1735689601);
    assert_eq!(messages[0].content, "  failed");
    assert_eq!(messages[0].tool_name.as_deref(), Some("read"));
    assert!(messages[1].content.is_empty());
    assert!(messages.iter().all(|m| m.tool_error == Some(true)));
}

#[test]
fn kimi_result_bodies_errors_and_nested_activity_survive_both_wire_formats() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".kimi-code/sessions/project/session/agents/main/wire.jsonl",
        r#"{"message":{"type":"TurnBegin","timestamp":1735689600.25,"payload":{"user_input":"question"}}}
{"message":{"type":"ToolResult","payload":{"timestamp":1735689601,"return_value":{"is_error":true,"output":[{"type":"text","text":"  failed\n"},{"type":"think","text":"hidden"}],"display":"hidden"}}}}
{"type":"context.append_loop_event","event":{"type":"tool.result","timestamp":"2025-01-01T00:00:02Z","result":{"output":"  output\n","is_error":false}}}
{"type":"context.append_loop_event","event":{"type":"tool.result","timestamp":1735689603000,"is_error":true}}
{"message":{"type":"ContentPart","payload":{"type":"think","think":"hidden"}}}"#,
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = list_sessions(&pool, Default::default())
        .unwrap()
        .items
        .remove(0);
    let page = get_detail_with_registry(&pool, &registry, &row.archive_id, None, None)
        .unwrap()
        .page;
    assert_eq!(row.updated_at.timestamp(), 1735689603);
    assert_eq!(row.indexed_counts(), Some((4, 3)));
    for (index, (text, error)) in [
        ("question", None),
        ("  failed\n", Some(true)),
        ("  output\n", Some(false)),
        ("", Some(true)),
    ]
    .into_iter()
    .enumerate()
    {
        let message = &page.messages[index];
        assert_eq!(message.content, text);
        assert_eq!(message.tool_error, error);
        assert_eq!(
            message.timestamp.unwrap().timestamp(),
            1735689600 + index as i64
        );
    }
}

#[test]
fn codex_matches_index_by_explicit_session_meta_and_refreshes_only_the_rename() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let data = r#"{"type":"session_meta","payload":{"id":"thread-a","cwd":"/fixture/work"}}
{"type":"response_item","payload":{"type":"message","role":"user","content":"question"}}"#;
    write(tmp.path(), ".codex/sessions/rollout-a.jsonl", data);
    write(
        tmp.path(),
        ".codex/archived_sessions/thread-a.jsonl",
        &data.replace("thread-a", "thread-b"),
    );
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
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
    let rename = |name: &str| {
        write(
            tmp.path(),
            ".codex/session_index.jsonl",
            &format!(
                "{}\n{}\n{}",
                json!({"id":"thread-a","thread_name":"old"}),
                json!({"id":"thread-a","thread_name":name}),
                json!({"id":"thread-b","name":"not a thread name"})
            ),
        )
    };
    rename("人工命名");
    scan();
    assert_eq!(find("人工命名").len(), 1);
    assert_eq!(find("/fixture/work").len(), 2);
    assert_eq!(find("question").len(), 1);
    assert_eq!(scan().total.fingerprinted, 0);
    rename("改名后");
    assert_eq!(scan().total.parsed, 1);
    assert_eq!(find("改名后").len(), 1);
    assert_eq!(scan().total.fingerprinted, 0);
    assert_eq!(
        fs::read_to_string(tmp.path().join(".codex/sessions/rollout-a.jsonl")).unwrap(),
        data
    );
}

#[test]
fn codex_event_only_transcript_pages_without_counting_mirrors() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let events = r#"{"type":"event_msg","timestamp":1735689600,"payload":{"type":"user_message","message":"question"}}
{"type":"event_msg","payload":{"type":"agent_message","timestamp":1735689601,"message":"answer"}}
{"type":"event_msg","timestamp":1735689602,"payload":{"type":"agent_reasoning","message":"hidden"}}"#;
    let path = ".codex/sessions/rollout-events.jsonl";
    write(tmp.path(), path, events);
    let scan = || {
        refresh_archive_with_registry(&pool, &registry).unwrap();
        list_sessions(&pool, Default::default())
            .unwrap()
            .items
            .remove(0)
    };
    let row = scan();
    assert_eq!(row.title.as_deref(), Some("question"));
    assert_eq!(row.indexed_counts(), Some((2, 0)));
    assert_eq!(row.updated_at.timestamp(), 1735689601);
    let page = |before| {
        get_detail_with_registry(&pool, &registry, &row.archive_id, before, Some(1))
            .unwrap()
            .page
    };
    let last = page(None);
    assert_eq!(last.messages[0].content, "answer");
    assert_eq!(page(last.next_before).messages[0].content, "question");
    write(
        tmp.path(),
        path,
        &format!(
            "{events}\n{}",
            r#"{"type":"response_item","payload":{"type":"message","role":"user","content":"question"}}
{"type":"response_item","payload":{"type":"message","role":"assistant","content":"answer"}}"#
        ),
    );
    assert_eq!(scan().indexed_counts(), Some((2, 0)));
    assert_eq!(page(None).messages[0].ordinal, 1);
}

#[test]
fn jsonl_visible_roles_update_once_without_exposing_context_or_reasoning() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".pi/agent/sessions/project/roles.jsonl",
        r#"{"type":"message","message":{"role":"system","content":"notice"}}
{"type":"message","message":{"role":"observer","timestamp":1735689600,"content":[{"type":"text","text":"visible"},{"type":"thinking","text":"hidden"}]}}
{"type":"session_meta","payload":{"role":"custom","text":"metadata"}}
{"type":"message","message":{"role":"assistant","content":[{"type":"reasoning","text":"hidden"}]}}
{"type":"message","message":{"role":"context","content":"hidden"}}"#,
    );
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    scan();
    let row = || {
        list_sessions(&pool, Default::default())
            .unwrap()
            .items
            .remove(0)
    };
    let detail = get_detail_with_registry(&pool, &registry, &row().archive_id, None, None).unwrap();
    assert_eq!(
        detail
            .page
            .messages
            .iter()
            .map(|m| (m.role.as_str(), m.content.as_str()))
            .collect::<Vec<_>>(),
        [("system", "notice"), ("observer", "visible")]
    );
    assert_eq!(row().updated_at.timestamp(), 1735689600);
    pool.get().unwrap().execute("UPDATE usage_session_archive SET message_count=0,source_stat_hash=file_hash || ':activity-v2:tool-results-v1:display-v1'",[]).unwrap();
    assert_eq!(scan().total.parsed, 1);
    assert_eq!(row().indexed_counts(), Some((2, 0)));
    pool.get().unwrap().execute("UPDATE usage_session_archive SET source_stat_hash=replace(source_stat_hash,':display-v1','')",[]).unwrap();
    assert_eq!(scan().total.fingerprinted, 0);
}

#[test]
fn invalid_legacy_activity_is_excluded_before_the_page_limit() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    for id in ["ok", "bad"] {
        write(
            tmp.path(),
            &format!(".pi/agent/sessions/project/{id}.jsonl"),
            r#"{"role":"user","content":"fixture"}"#,
        );
    }
    refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(
        pool.get()
            .unwrap()
            .execute(
                "UPDATE usage_session_archive SET updated_at='invalid' WHERE session_id='bad'",
                []
            )
            .unwrap(),
        1
    );
    let page = list_sessions(
        &pool,
        SessionListRequest {
            limit: Some(1),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(page.items[0].session_id, "ok");
    assert!(page.next_cursor.is_none());
}

#[test]
fn scan_reconciles_only_the_registered_roots() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, a) = isolated(tmp.path());
    let other = tmp.path().join("second");
    let b = AgentSessionProviderRegistry::new(other.clone()).without_environment_overrides();
    let path = ".pi/agent/sessions/project/s.jsonl";
    for root in [tmp.path(), &other] {
        write(root, path, r#"{"role":"user","content":"fixture"}"#);
    }
    refresh_archive_with_registry(&pool, &a).unwrap();
    assert_eq!(refresh_archive_with_registry(&pool, &b).unwrap().missing, 0);
    fs::remove_file(other.join(path)).unwrap();
    assert_eq!(refresh_archive_with_registry(&pool, &b).unwrap().missing, 1);
    let page = list_sessions(
        &pool,
        SessionListRequest {
            source_state: Some("live".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(
        refresh_archive_with_registry(&pool, &a)
            .unwrap()
            .total
            .parsed,
        0
    );
}

#[cfg(any(unix, windows))]
#[test]
fn opencode_rejects_redirected_companion_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let (_, registry) = isolated(tmp.path());
    let storage = tmp.path().join(".local/share/opencode/storage");
    write(&storage, "session/p/s.json", r#"{"id":"s"}"#);
    write(&storage, "message/s/m.json", r#"{"id":"m"}"#);
    let outside = tmp.path().join("outside");
    write(&outside, "m/p.json", r#"{"text":"outside"}"#);
    let link = storage.join("part");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let result = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", "$ErrorActionPreference = 'Stop'; New-Item -ItemType Junction -Path $env:CCR_FIXTURE_LINK -Value $env:CCR_FIXTURE_TARGET | Out-Null"])
            .env("CCR_FIXTURE_LINK", &link).env("CCR_FIXTURE_TARGET", &outside)
            .creation_flags(0x08000000).output().unwrap();
        assert!(result.status.success());
    }
    let source = registry
        .discover(AgentSessionAgentId::OpenCode)
        .unwrap()
        .remove(0);
    assert!(registry.container_fingerprint(&source).is_err());
    assert!(registry.parse_summary(&source).is_err());
    assert!(registry.read_message_page(&source, None, 10).is_err());
}

fn opencode_db(root: &Path) -> rusqlite::Connection {
    let dir = root.join(".local/share/opencode");
    fs::create_dir_all(&dir).unwrap();
    let db = rusqlite::Connection::open(dir.join("opencode.db")).unwrap();
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
        CREATE TABLE session(id TEXT PRIMARY KEY, title TEXT, directory TEXT, time_created INTEGER, time_updated INTEGER);
        CREATE TABLE message(id TEXT PRIMARY KEY, session_id TEXT, data TEXT, time_created INTEGER);
        CREATE TABLE part(id TEXT PRIMARY KEY, session_id TEXT, message_id TEXT, data TEXT, time_created INTEGER);
        INSERT INTO session VALUES('s','fixture','',1,2);").unwrap();
    db
}

#[test]
fn opencode_unreadable_member_does_not_reconcile_a_partial_listing() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let db = opencode_db(tmp.path());
    refresh_archive_with_registry(&pool, &registry).unwrap();
    db.execute_batch("UPDATE session SET id=x'ff';").unwrap();
    let report = refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(report.missing, 0);
    assert_eq!(report.total.errors, 1);
}

#[test]
fn opencode_wal_only_commit_updates_the_member_once() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let db = opencode_db(tmp.path());
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(scan().total.upserted, 1);
    assert_eq!(scan().total.fingerprinted, 0);
    db.execute_batch(
        r#"INSERT INTO message VALUES('m','s','{"role":"user"}',1735689600000);
        INSERT INTO part VALUES('p','s','m','{"text":"fixture"}',1);"#,
    )
    .unwrap();
    assert_eq!(scan().total.upserted, 1);
    let row = list_sessions(&pool, SessionListRequest::default())
        .unwrap()
        .items
        .remove(0);
    assert_eq!(row.updated_at.timestamp(), 1735689600);
    assert_eq!(row.indexed_counts(), Some((1, 0)));
    assert_eq!(scan().total.fingerprinted, 0);
}

#[test]
fn opencode_companion_ids_are_checked_before_every_read() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let storage = tmp.path().join(".local/share/opencode/storage");
    let session = "session/project/s.json";
    let message = "message/s/m.json";
    write(&storage, session, r#"{"id":"s"}"#);
    write(&storage, message, r#"{"id":"m","role":"user"}"#);
    write(&storage, "part/m/p.json", r#"{"text":"fixture"}"#);
    let source = registry
        .discover(AgentSessionAgentId::OpenCode)
        .unwrap()
        .remove(0);
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = list_sessions(&pool, SessionListRequest::default())
        .unwrap()
        .items
        .remove(0);
    assert_eq!(
        get_detail_with_registry(&pool, &registry, &row.archive_id, None, None)
            .unwrap()
            .page
            .messages
            .len(),
        1
    );
    for path in [message, session] {
        for id in [
            "..",
            ".",
            "../outside",
            "a/b",
            r"a\b",
            "C:local",
            "NUL",
            "",
            "m.",
            "other-member",
        ] {
            write(&storage, path, &json!({"id":id}).to_string());
            // 指纹只沿安全文件名读取属性；正文中的冲突标识在实际解码时拒绝。
            assert!(registry.container_fingerprint(&source).is_ok());
            assert!(registry.quick_fingerprint(&source).is_ok());
            assert_eq!(
                refresh_archive_with_registry(&pool, &registry)
                    .unwrap()
                    .total
                    .errors,
                1
            );
            assert!(registry.parse_summary(&source).is_err());
            assert!(registry.read_message_page(&source, None, 10).is_err());
        }
        write(
            &storage,
            path,
            if path == message {
                r#"{"id":"m"}"#
            } else {
                r#"{"id":"s"}"#
            },
        );
    }
    for owner in ["sessionID", "messageID"] {
        write(
            &storage,
            "part/m/p.json",
            &json!({(owner):"other-member","text":"foreign"}).to_string(),
        );
        assert!(registry.parse_summary(&source).is_err());
        assert!(registry.read_message_page(&source, None, 10).is_err());
    }
}
