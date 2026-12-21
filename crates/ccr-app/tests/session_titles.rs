#![allow(clippy::unwrap_used)]

use ccr_app::sessions::{
    SessionListRequest, get_detail_with_registry, list_sessions,
    refresh::refresh_archive_with_registry, resolve_source_with_registry,
};
use ccr_db::database::{
    DbPool, create_pool,
    migrations::run_all_migrations,
    repositories::usage_repo::{self, SessionSummaryVersion},
};
use ccr_store::sessions::AgentSessionProviderRegistry;
use serde_json::json;
use std::{fs, path::Path};

fn archive(home: &Path) -> (DbPool, AgentSessionProviderRegistry) {
    let pool = create_pool(&home.join("archive.db"), None).unwrap();
    run_all_migrations(&pool.get().unwrap(), home).unwrap();
    let registry =
        AgentSessionProviderRegistry::new(home.to_owned()).without_environment_overrides();
    (pool, registry)
}

fn codex(home: &Path, name: &str, prompts: &[&str]) {
    codex_with_header(home, name, "", prompts);
}

fn codex_with_header(home: &Path, name: &str, header: &str, prompts: &[&str]) {
    let root = home.join(".codex/sessions");
    fs::create_dir_all(&root).unwrap();
    let mut records = header.to_owned();
    for prompt in prompts {
        records.push_str(
            &json!({"type":"response_item", "payload":{
                "type":"message", "role":"user", "content":[{"type":"input_text", "text":prompt}]
            }})
            .to_string(),
        );
        records.push('\n');
    }
    fs::write(root.join(format!("{name}.jsonl")), records).unwrap();
}

#[test]
fn explicit_session_titles_beat_prompts_but_empty_or_injected_metadata_does_not() {
    let home = tempfile::tempdir().unwrap();
    let (pool, registry) = archive(home.path());
    for (name, header) in [
        (
            "named",
            json!({"type":"session_meta", "payload":{"title":"项目 AGENTS.md"}}),
        ),
        (
            "nested",
            json!({"title":"  ", "session":{"title":"手动命名"}}),
        ),
        (
            "injected",
            json!({"title":"# AGENTS.md instructions for /fixture"}),
        ),
    ] {
        codex_with_header(home.path(), name, &format!("{header}\n"), &["任务正文"]);
    }
    let claude = home.path().join(".claude/projects/example");
    fs::create_dir_all(&claude).unwrap();
    fs::write(
        claude.join("renamed.jsonl"),
        concat!(
            "{\"type\":\"user\",\"message\":{\"content\":\"任务正文\"}}\n",
            "{\"type\":\"custom-title\",\"customTitle\":\"旧名\"}\n",
            "{\"type\":\"custom-title\",\"customTitle\":\"新名\"}\n"
        ),
    )
    .unwrap();
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let rows = list_sessions(&pool, SessionListRequest::default())
        .unwrap()
        .items;
    for (id, title) in [
        ("named", "项目 AGENTS.md"),
        ("nested", "手动命名"),
        ("injected", "任务正文"),
        ("renamed", "新名"),
    ] {
        let row = rows.iter().find(|r| r.session_id == id).unwrap();
        assert_eq!(row.title.as_deref(), Some(title));
    }
}

#[test]
fn legacy_session_titles_on_message_records_survive_reindexing() {
    let home = tempfile::tempdir().unwrap();
    let (pool, registry) = archive(home.path());
    let records = [
        ("root", json!({"role":"user", "title":"旧版命名"})),
        (
            "nested",
            json!({"type":"response_item", "session":{"title":"会话命名"}}),
        ),
    ];
    for (name, header) in &records {
        codex_with_header(home.path(), name, &format!("{header}\n"), &["原请求"]);
    }
    refresh_archive_with_registry(&pool, &registry).unwrap();
    for (name, header) in records {
        codex_with_header(
            home.path(),
            name,
            &format!("{header}\n"),
            &["原请求", "新增回复"],
        );
    }
    let report = refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(report.total.upserted, 2);
    let page = list_sessions(
        &pool,
        SessionListRequest {
            query: Some("命名".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(page.items.len(), 2);
    for (id, title) in [("root", "旧版命名"), ("nested", "会话命名")] {
        let row = page.items.iter().find(|row| row.session_id == id).unwrap();
        assert_eq!(row.title.as_deref(), Some(title));
    }
}

#[test]
fn template_only_and_untitled_sessions_have_distinct_searchable_fallbacks() {
    let home = tempfile::tempdir().unwrap();
    let (pool, registry) = archive(home.path());
    codex(
        home.path(),
        "private-name",
        &[
            "# AGENTS.md instructions for /private-folder",
            "<environment_context>fixture</environment_context>",
        ],
    );
    codex(home.path(), "private-empty", &[]);
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let rows = list_sessions(&pool, SessionListRequest::default())
        .unwrap()
        .items;
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[0].title, rows[1].title);
    for row in rows {
        let title = row.title.unwrap();
        assert!(title.starts_with('#') && title.len() == 11);
        assert!(title[1..].bytes().all(|b| b.is_ascii_hexdigit()));
        let hits = list_sessions(
            &pool,
            SessionListRequest {
                query: Some(title),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(hits.items.len(), 1);
        assert_eq!(hits.items[0].archive_id, row.archive_id);
    }
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .unchanged,
        2
    );
}

#[test]
fn legacy_fallbacks_are_searchable_before_refresh_even_for_missing_sources() {
    let home = tempfile::tempdir().unwrap();
    let (pool, registry) = archive(home.path());
    codex(home.path(), "empty", &[]);
    codex(home.path(), "startup", &["# AGENTS.md instructions"]);
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let indexed = list_sessions(&pool, SessionListRequest::default()).unwrap();
    pool.get()
        .unwrap()
        .execute_batch(
            "UPDATE usage_session_archive SET title = NULL WHERE session_id = 'empty';
             UPDATE usage_session_archive SET title = '# AGENTS.md instructions for /setup-only',
             source_state = 'missing' WHERE session_id = 'startup';",
        )
        .unwrap();
    let search = |query| {
        list_sessions(
            &pool,
            SessionListRequest {
                query: Some(query),
                limit: Some(1),
                ..Default::default()
            },
        )
        .unwrap()
        .items
    };
    for row in indexed.items {
        let title = row.title.unwrap();
        let by_id = search(row.session_id);
        assert_eq!(by_id[0].title.as_ref(), Some(&title));
        assert_eq!(search(title)[0].archive_id, row.archive_id);
    }
    assert!(search("setup-only".into()).is_empty());
}

#[test]
fn a_shared_prefix_is_not_proof_of_injection_or_a_session_rename() {
    let home = tempfile::tempdir().unwrap();
    let (pool, registry) = archive(home.path());
    let question = "# AGENTS.md instructions for Windows 是否有效？";
    codex(home.path(), "question", &[question, "later"]);
    let meta = json!({"type":"session_meta", "payload":{"title":"保留标题"}});
    let tool = json!({"type":"tool_result", "title":"工具输出标题"});
    codex_with_header(
        home.path(),
        "named",
        &format!("{meta}\n{tool}\n"),
        &["request"],
    );
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let rows = list_sessions(&pool, SessionListRequest::default())
        .unwrap()
        .items;
    for (id, title) in [("question", question), ("named", "保留标题")] {
        let row = rows.iter().find(|r| r.session_id == id).unwrap();
        assert_eq!(row.title.as_deref(), Some(title));
    }
}

#[test]
fn mixed_startup_blocks_leave_the_actual_request_and_bound_unicode_titles() {
    let home = tempfile::tempdir().unwrap();
    let (pool, registry) = archive(home.path());
    let long = "测🙂".repeat(500);
    codex(
        home.path(),
        "mixed",
        &[
            "<user_instructions>setup</user_instructions>",
            "<turn_aborted>interrupted</turn_aborted>",
            &format!(
                "# AGENTS.md instructions for /fixture\n<INSTRUCTIONS>setup</INSTRUCTIONS>\n<environment_context>context</environment_context>\n# Context from my IDE setup:\n## Active file: /fixture\n## My request for Codex:\n\n{long}"
            ),
            "later",
        ],
    );
    codex(
        home.path(),
        "question",
        &["# AGENTS.md instructions 是做什么的？", "later"],
    );
    let event = json!({"type":"event_msg","payload":{"type":"user_message","message":"真实问题"}});
    codex_with_header(home.path(), "event", &format!("{event}\n"), &["later"]);
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let rows = list_sessions(&pool, SessionListRequest::default())
        .unwrap()
        .items;
    for (id, title) in [
        ("mixed", "测🙂".repeat(60)),
        ("question", "# AGENTS.md instructions 是做什么的？".into()),
        ("event", "真实问题".into()),
    ] {
        let row = rows.iter().find(|r| r.session_id == id).unwrap();
        assert_eq!(row.title.as_ref(), Some(&title));
    }
}

#[test]
fn legacy_title_cas_requires_the_full_summary_version_and_preserves_the_fingerprint() {
    let home = tempfile::tempdir().unwrap();
    let (pool, registry) = archive(home.path());
    codex(home.path(), "versioned", &["核对版本"]);
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let list = || {
        list_sessions(&pool, SessionListRequest::default())
            .unwrap()
            .items
            .remove(0)
    };
    let before = list();
    let id = &before.archive_id;
    let (source, _) = resolve_source_with_registry(&pool, &registry, id).unwrap();
    let raw = registry.quick_fingerprint(&source).unwrap();
    let mut parsed = raw.clone();
    SessionSummaryVersion::ACTIVITY_V2.append_to(&mut parsed);
    SessionSummaryVersion::TOOL_RESULTS_V1.append_to(&mut parsed);
    SessionSummaryVersion::TRANSCRIPT_V4.append_to(&mut parsed);
    SessionSummaryVersion::TRANSCRIPT_V5.append_to(&mut parsed);
    SessionSummaryVersion::TRANSCRIPT_V6.append_to(&mut parsed);
    SessionSummaryVersion::TRANSCRIPT_V7.append_to(&mut parsed);
    let mut stored = parsed.clone();
    SessionSummaryVersion::DISPLAY_V1.append_to(&mut stored);

    let legacy = "# AGENTS.md instructions";
    let conn = pool.get().unwrap();
    conn.execute(
        "UPDATE usage_session_archive SET title = ?1, source_stat_hash = ?2 WHERE archive_id = ?3",
        [legacy, &stored, id],
    )
    .unwrap();
    // 同源但摘要版本过期，或标签相同但原件已变，都不能覆盖标题。
    for stale in [&raw, &parsed, &format!("other{stored}")] {
        assert_eq!(
            usage_repo::upgrade_agent_session_title(&conn, id, stale, Some(legacy), "过期写入")
                .unwrap(),
            0
        );
    }
    // 模拟条件更新没有命中行。不能把待处理的标题数或解析次数当作写入数。
    conn.execute_batch(
        "CREATE TRIGGER skip_title BEFORE UPDATE OF title ON usage_session_archive
         BEGIN SELECT RAISE(IGNORE); END;",
    )
    .unwrap();
    let skipped = refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(skipped.total.parsed, 1);
    assert_eq!(skipped.titles_updated, 0);
    conn.execute_batch("DROP TRIGGER skip_title").unwrap();
    drop(conn);

    let report = refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(report.total.parsed, 1);
    assert_eq!(report.total.upserted, 0);
    assert_eq!(report.titles_updated, 1);
    let after = list();
    assert_eq!(after.archive_id, before.archive_id);
    assert_eq!(after.updated_at, before.updated_at);
    assert_eq!(after.title.as_deref(), Some("核对版本"));
    assert_eq!(after.indexed_counts(), Some((1, 0)));
    let conn = pool.get().unwrap();
    let row = usage_repo::get_agent_session_archive_source(&conn, id)
        .unwrap()
        .unwrap();
    let hash = row.source_stat_hash.unwrap();
    assert_eq!(hash, stored);
    assert_eq!(usage_repo::raw_session_fingerprint(&hash), raw);
    assert_eq!(
        usage_repo::upgrade_agent_session_title(&conn, id, &hash, Some(legacy), "迟到写入")
            .unwrap(),
        0
    );
}

#[test]
fn versioned_legacy_titles_upgrade_once_without_replacing_the_archive_row() {
    let home = tempfile::tempdir().unwrap();
    let (pool, registry) = archive(home.path());
    for name in ["activity", "display", "both"] {
        codex(home.path(), name, &["核对版本"]);
    }
    refresh_archive_with_registry(&pool, &registry).unwrap();
    // 在真实索引结果上追加不同版本组合，保留提供方已有的摘要版本。
    pool.get()
        .unwrap()
        .execute_batch(
            "UPDATE usage_session_archive SET title = '# AGENTS.md instructions',
             source_stat_hash = source_stat_hash || CASE session_id
             WHEN 'activity' THEN ':activity-v2'
             WHEN 'display' THEN ':display-v1'
             ELSE ':activity-v2:display-v1' END;",
        )
        .unwrap();
    let report = refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(report.total.parsed, 3);
    assert_eq!(report.total.upserted, 0);
    assert_eq!(report.titles_updated, 3);
    let hits = list_sessions(
        &pool,
        SessionListRequest {
            query: Some("核对版本".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(hits.items.len(), 3);
    let steady = refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(steady.total.parsed, 0);
    assert_eq!(steady.total.unchanged, 3);
    assert_eq!(steady.titles_updated, 0);
}

#[test]
fn shared_container_revisits_only_the_member_with_a_legacy_title() {
    let home = tempfile::tempdir().unwrap();
    let (pool, registry) = archive(home.path());
    let root = home.path().join(".local/share/opencode");
    fs::create_dir_all(&root).unwrap();
    let path = root.join("opencode.db");
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE session(id TEXT PRIMARY KEY, title TEXT, directory TEXT, time_created INTEGER, time_updated INTEGER);
             CREATE TABLE message(id TEXT PRIMARY KEY, session_id TEXT, data TEXT, time_created INTEGER);
             CREATE TABLE part(id TEXT PRIMARY KEY, session_id TEXT, message_id TEXT, data TEXT, time_created INTEGER);
             INSERT INTO session VALUES ('legacy','恢复标题','/fixture',1000,2000),
                                        ('neighbor','相邻成员','/fixture',1000,2000);",
        )
        .unwrap();
    let original = fs::read(&path).unwrap();
    let refresh = || {
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
    };
    assert_eq!(refresh().upserted, 2);
    let list = || {
        list_sessions(&pool, SessionListRequest::default())
            .unwrap()
            .items
    };
    let before = list();
    pool.get()
        .unwrap()
        .execute_batch(
            "UPDATE usage_session_archive SET source_stat_hash = source_stat_hash || ':other-v1:display-v1',
             title = CASE session_id WHEN 'legacy' THEN NULL ELSE '保留旧命名' END;",
        )
        .unwrap();
    let upgrade = refresh();
    assert_eq!(upgrade.parsed, 1);
    assert_eq!(upgrade.upserted, 0);
    assert_eq!(upgrade.unchanged, 1);
    let after = list();
    assert_eq!(after.len(), 2);
    for (id, expected) in [("legacy", "恢复标题"), ("neighbor", "保留旧命名")] {
        let previous = before.iter().find(|row| row.session_id == id).unwrap();
        let current = after.iter().find(|row| row.session_id == id).unwrap();
        assert_eq!(current.title.as_deref(), Some(expected));
        assert_eq!(current.archive_id, previous.archive_id);
        assert_eq!(current.updated_at, previous.updated_at);
    }
    let steady = refresh();
    assert_eq!(steady.unchanged, 2);
    assert_eq!(steady.fingerprinted, 0);
    assert_eq!(fs::read(path).unwrap(), original);
}

#[test]
fn unchanged_legacy_titles_upgrade_once_without_reindexing_valid_neighbors() {
    let home = tempfile::tempdir().unwrap();
    let (pool, registry) = archive(home.path());
    for name in ["legacy", "blank", "neighbor"] {
        codex_with_header(
            home.path(),
            name,
            "{\"cwd\":\"/test-area\"}\n",
            &["# AGENTS.md instructions", "核对筛选"],
        );
    }
    refresh_archive_with_registry(&pool, &registry).unwrap();
    // 仅构造旧版快照，保留提供方原件与两层指纹；所有断言走共享服务。
    pool.get()
        .unwrap()
        .execute_batch(
            "UPDATE usage_session_archive SET title = CASE session_id
        WHEN 'legacy' THEN '# AGENTS.md instructions for /fixture'
        WHEN 'blank' THEN NULL ELSE '早已命名' END;",
        )
        .unwrap();
    let query = |q: &str| {
        list_sessions(
            &pool,
            SessionListRequest {
                query: Some(q.into()),
                ..Default::default()
            },
        )
        .unwrap()
        .items
    };
    let before = query("legacy").remove(0);
    let report = refresh_archive_with_registry(&pool, &registry).unwrap();
    let upgraded = query("核对筛选");
    assert_eq!(upgraded.len(), 2);
    assert_eq!(report.total.parsed, 2);
    assert_eq!(report.total.unchanged, 1);
    let after = query("legacy").remove(0);
    assert_eq!(before.archive_id, after.archive_id);
    assert_eq!(before.updated_at, after.updated_at);
    assert_eq!(query("test-area").len(), 3);
    assert_eq!(query("早已命名")[0].session_id, "neighbor");
    assert!(query("instructions").is_empty());
    let steady = refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(steady.total.unchanged, 3);
    assert_eq!(steady.total.parsed, 0);
}

#[test]
fn literal_title_search_keeps_backslashes_wildcards_ids_and_paths_distinct() {
    let home = tempfile::tempdir().unwrap();
    let (pool, registry) = archive(home.path());
    let header = json!({"cwd": r"D:\test_area\demo"});
    codex_with_header(
        home.path(),
        "first_id",
        &format!("{header}\n"),
        &[r"检查 a\b_%"],
    );
    codex(home.path(), "firstXid", &["检查 abXX"]);
    refresh_archive_with_registry(&pool, &registry).unwrap();
    for query in [r"a\b_%", "first_id", r"test_area\demo"] {
        let rows = list_sessions(
            &pool,
            SessionListRequest {
                query: Some(query.into()),
                ..Default::default()
            },
        )
        .unwrap()
        .items;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].session_id, "first_id");
    }
}

#[test]
fn codex_task_is_searchable_without_rewriting_the_transcript() {
    let home = tempfile::tempdir().unwrap();
    let (pool, registry) = archive(home.path());
    let prompts = [
        "# AGENTS.md instructions for /fixture\n\n<INSTRUCTIONS>one</INSTRUCTIONS>",
        "# AGENTS.md instructions\n<INSTRUCTIONS>two</INSTRUCTIONS>",
        "<environment_context>\n  <cwd>/fixture</cwd>\n</environment_context>",
        "\n  如何验证 AGENTS.md 的作用域？\n细节留在正文",
        "下一个任务",
    ];
    codex(home.path(), "task", &prompts);
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let rows = list_sessions(&pool, SessionListRequest::default())
        .unwrap()
        .items;
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].title.as_deref(),
        Some("如何验证 AGENTS.md 的作用域？")
    );
    let matches = list_sessions(
        &pool,
        SessionListRequest {
            query: Some("作用域".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(matches.items[0].archive_id, rows[0].archive_id);
    let detail =
        get_detail_with_registry(&pool, &registry, &rows[0].archive_id, None, None).unwrap();
    assert!(
        detail
            .page
            .messages
            .iter()
            .any(|m| m.content.contains("<INSTRUCTIONS>one"))
    );
    assert!(
        detail
            .page
            .messages
            .iter()
            .any(|m| m.content.contains("细节留在正文"))
    );
}
