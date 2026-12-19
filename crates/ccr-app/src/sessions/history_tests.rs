use super::*;
use refresh::refresh_archive_with_registry as refresh_index;
use std::fs;

fn write(root: &Path, relative: &str, data: &str) -> PathBuf {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, data).unwrap();
    path
}

fn utc(text: &str) -> DateTime<Utc> {
    text.parse().unwrap()
}

#[test]
fn wholly_malformed_transcript_cannot_replace_good_activity_or_block_a_partial_peer() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let archive = pool(root);
    let registry = AgentSessionProviderRegistry::new(root.into()).without_environment_overrides();
    let data = r#"{"type":"message","timestamp":"2026-11-05T00:00:00Z","message":{"role":"user","content":"fixture"}}"#;
    let source = write(root, ".pi/agent/sessions/project/old.jsonl", data);
    refresh_index(&archive, &registry).unwrap();
    fs::write(&source, "{broken").unwrap();
    write(
        root,
        ".pi/agent/sessions/project/partial.jsonl",
        &format!("{data}\n{{broken"),
    );
    let stats = refresh_index(&archive, &registry).unwrap().total;
    assert_eq!((stats.errors, stats.upserted, stats.partial), (1, 1, 1));
    let page = list_sessions(&archive, Default::default()).unwrap();
    assert_eq!(page.items.len(), 2);
    assert!(
        page.items
            .iter()
            .all(|row| row.source_state == UsageSourceState::Live
                && row.updated_at == utc("2026-11-05T00:00:00Z"))
    );
    fs::write(source, data).unwrap();
    assert_eq!(refresh_index(&archive, &registry).unwrap().total.errors, 0);
}

#[test]
fn unreadable_root_is_not_an_authoritative_empty_scan() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let archive = pool(root);
    let registry = AgentSessionProviderRegistry::new(root.into()).without_environment_overrides();
    let data = r#"{"type":"response_item","timestamp":"2026-11-05T00:00:00Z","payload":{"type":"message","role":"user","content":"fixture"}}"#;
    write(root, ".codex/sessions/rollout-live.jsonl", data);
    let gone = write(root, ".codex/archived_sessions/rollout-gone.jsonl", data);
    refresh_index(&archive, &registry).unwrap();
    let blocked = root.join(".codex/sessions");
    fs::rename(&blocked, root.join("held")).unwrap();
    fs::write(&blocked, "not a directory").unwrap();
    fs::remove_file(gone).unwrap();
    let stats = refresh_index(&archive, &registry).unwrap().total;
    let page = list_sessions(
        &archive,
        SessionListRequest {
            source_state: Some("live".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].session_id, "rollout-live");
    assert_eq!((stats.errors, stats.discovered), (1, 0));
}

#[test]
fn failed_discovery_preserves_its_rows_and_does_not_block_healthy_variants() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let archive = pool(root);
    let registry = AgentSessionProviderRegistry::new(root.into()).without_environment_overrides();
    let db = root.join(".local/share/opencode/opencode.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    rusqlite::Connection::open(&db).unwrap().execute_batch(
        "CREATE TABLE session(id TEXT PRIMARY KEY, title TEXT, directory TEXT, time_updated INTEGER);
         CREATE TABLE message(id TEXT, session_id TEXT, data TEXT, time_created INTEGER);
         CREATE TABLE part(id TEXT, session_id TEXT, message_id TEXT, data TEXT, time_created INTEGER);
         INSERT INTO session VALUES('cached','fixture','',1);"
    ).unwrap();
    assert_eq!(
        refresh_index(&archive, &registry).unwrap().total.upserted,
        1
    );
    fs::write(&db, b"invalid sqlite fixture").unwrap();
    write(
        root,
        ".local/share/opencode/storage/session/project/healthy.json",
        r#"{"id":"healthy","title":"fixture"}"#,
    );
    write(
        root,
        ".pi/agent/sessions/project/peer.jsonl",
        r#"{"type":"message","message":{"role":"user","content":"fixture"}}"#,
    );
    let stats = refresh_index(&archive, &registry).unwrap().total;
    assert_eq!(stats.errors, 1);
    let page = list_sessions(
        &archive,
        SessionListRequest {
            source_state: Some("live".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let mut ids = page
        .items
        .iter()
        .map(|r| r.session_id.as_str())
        .collect::<Vec<_>>();
    ids.sort_unstable();
    assert_eq!(ids, ["cached", "healthy", "peer"]);
    assert!(fs::read(db).unwrap() == b"invalid sqlite fixture");
}

#[test]
fn missing_deleted_and_restored_sources_keep_their_last_message_time() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let archive = pool(root);
    let registry = AgentSessionProviderRegistry::new(root.into()).without_environment_overrides();
    let data = r#"{"type":"message","timestamp":"2026-11-05T00:00:00Z","message":{"role":"user","content":"fixture"}}"#;
    let missing = write(root, ".pi/agent/sessions/a.jsonl", data);
    let deleted = write(root, ".pi/agent/sessions/b.jsonl", data);
    refresh_index(&archive, &registry).unwrap();
    let before = list_sessions(&archive, Default::default()).unwrap();
    let stored = registry.discover(AgentSessionAgentId::Pi).unwrap();
    let original = stored.iter().find(|s| s.physical_path == deleted).unwrap();
    fs::rename(&missing, root.join("held")).unwrap();
    fs::rename(&deleted, root.join("trash")).unwrap();
    assert_eq!(
        usage_repo::mark_session_archive_deleted_by_path(
            &archive.get().unwrap(),
            "pi",
            &original.physical_path.to_string_lossy(),
        )
        .unwrap(),
        1
    );
    refresh_index(&archive, &registry).unwrap();
    let page = list_sessions(&archive, Default::default()).unwrap();
    assert_eq!(page.items.len(), 2);
    for row in &page.items {
        let expected = if row.session_id == "a" {
            UsageSourceState::Missing
        } else {
            UsageSourceState::DeletedByUser
        };
        assert_eq!(row.source_state, expected);
        assert_eq!(row.updated_at, utc("2026-11-05T00:00:00Z"));
    }
    fs::rename(root.join("held"), missing).unwrap();
    assert_eq!(refresh_index(&archive, &registry).unwrap().total.parsed, 1);
    let restored = list_sessions(&archive, Default::default()).unwrap();
    for (old, new) in before.items.iter().zip(&restored.items) {
        assert_eq!(new.archive_id, old.archive_id);
        assert_eq!(new.updated_at, old.updated_at);
        assert_eq!(
            new.source_state == UsageSourceState::Live,
            new.session_id == "a"
        );
    }
}

#[test]
fn out_of_range_message_clock_cannot_poison_archive_paging() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let archive = pool(root);
    let registry = AgentSessionProviderRegistry::new(root.into()).without_environment_overrides();
    write(
        root,
        ".pi/agent/sessions/project/bad-clock.jsonl",
        concat!(
            r#"{"type":"message","timestamp":"2026-11-05T00:00:00Z","message":{"role":"user","content":"fixture"}}"#,
            "\n",
            r#"{"type":"message","message":{"role":"assistant","timestamp":1798934400000000,"content":"fixture"}}"#
        ),
    );
    write(
        root,
        ".omp/agent/sessions/project/healthy.jsonl",
        r#"{"type":"message","timestamp":1798934400,"message":{"role":"user","content":"fixture"}}"#,
    );
    refresh_index(&archive, &registry).unwrap();
    let page = list_sessions(&archive, Default::default()).unwrap();
    assert_eq!(page.items.len(), 2);
    assert_eq!(page.items[0].session_id, "healthy");
    assert_eq!(page.items[0].updated_at, utc("2027-01-03T00:00:00Z"));
    assert_eq!(page.items[1].updated_at, utc("2026-11-05T00:00:00Z"));
}

#[test]
fn invalid_message_clocks_fall_back_to_source_mtime_not_index_or_session_time() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let archive = pool(root);
    let registry = AgentSessionProviderRegistry::new(root.into()).without_environment_overrides();
    let source = write(
        root,
        ".codex/sessions/2026/11/05/rollout-fallback.jsonl",
        concat!(
            r#"{"type":"session_meta","timestamp":"2026-11-05T00:00:00Z","payload":{"id":"fallback"}}"#,
            "\n",
            r#"{"type":"response_item","timestamp":-9223372036854775808,"payload":{"type":"message","role":"user","content":"fixture"}}"#
        ),
    );
    let modified = utc("2026-12-05T00:00:00Z");
    fs::File::options()
        .write(true)
        .open(&source)
        .unwrap()
        .set_modified(modified.into())
        .unwrap();
    refresh_index(&archive, &registry).unwrap();
    let page = list_sessions(&archive, Default::default()).unwrap();
    assert_eq!(page.items[0].updated_at, modified);
}

#[test]
fn legacy_activity_is_repaired_once_without_invalidating_current_siblings() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let archive = pool(root);
    let registry = AgentSessionProviderRegistry::new(root.into()).without_environment_overrides();
    let data = concat!(
        r#"{"type":"message","timestamp":"2026-11-05T00:00:00Z","message":{"role":"user","content":"fixture"}}"#,
        "\n",
        r#"{"type":"message","timestamp":"invalid","message":{"role":"assistant","timestamp":1798934400000,"content":"fixture"}}"#
    );
    write(root, ".omp/agent/sessions/project/same.jsonl", data);
    write(root, ".pi/agent/sessions/project/same.jsonl", data);
    refresh_index(&archive, &registry).unwrap();
    let legacy = registry
        .discover(AgentSessionAgentId::Omp)
        .unwrap()
        .remove(0);
    // 还原旧版摘要与成员指纹，但保留有效的容器快照和原始文件。
    let raw = registry.quick_fingerprint(&legacy).unwrap();
    archive.get().unwrap().execute(
        "UPDATE usage_session_archive SET updated_at = created_at, source_stat_hash = ?1 WHERE platform = 'omp'",
        [raw],
    ).unwrap();
    let before = list_sessions(&archive, Default::default()).unwrap();
    let old_id = &before.items[1].archive_id;
    assert_eq!(before.items[1].platform, "omp");
    assert_eq!(before.items[1].updated_at, utc("2026-11-05T00:00:00Z"));
    let stats = refresh_index(&archive, &registry).unwrap().total;
    let page = list_sessions(&archive, Default::default()).unwrap();
    let repaired = page.items.iter().find(|r| &r.archive_id == old_id).unwrap();
    assert_eq!(repaired.updated_at, utc("2027-01-03T00:00:00Z"));
    assert_eq!((stats.unchanged, stats.parsed, stats.upserted), (1, 1, 1));
    let again = refresh_index(&archive, &registry).unwrap().total;
    assert_eq!(
        (again.unchanged, again.fingerprinted, again.parsed),
        (2, 0, 0)
    );
}

#[test]
fn november_archive_surfaces_a_resumed_pi_session_before_new_year_codex() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let archive = pool(root);
    let registry = AgentSessionProviderRegistry::new(root.into()).without_environment_overrides();
    let initial = concat!(
        r#"{"type":"session","version":3,"id":"old","timestamp":"2026-11-01T01:00:00Z"}"#,
        "\n",
        r#"{"type":"message","timestamp":"2026-11-05T08:00:00+08:00","message":{"role":"user","content":[{"type":"text","text":"fixture"}]}}"#,
        "\n"
    );
    let old = write(root, ".pi/agent/sessions/project/old.jsonl", initial);
    write(
        root,
        ".codex/sessions/2026/11/04/rollout-old.jsonl",
        r#"{"timestamp":"2026-11-04T10:00:00Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"fixture"}]}}"#,
    );
    assert_eq!(
        refresh_index(&archive, &registry).unwrap().total.upserted,
        2
    );
    let before = list_sessions(&archive, Default::default()).unwrap();
    assert_eq!(before.items[0].updated_at, utc("2026-11-05T00:00:00Z"));
    let resumed = &before.items[0].archive_id;

    write(
        root,
        ".pi/agent/sessions/project/december.jsonl",
        r#"{"type":"message","timestamp":"2026-12-15T01:00:00Z","message":{"role":"user","content":"fixture"}}"#,
    );
    write(
        root,
        ".codex/sessions/2026/12/31/rollout-new.jsonl",
        concat!(
            r#"{"type":"session_meta","timestamp":"2026-12-31T23:59:59Z","payload":{"id":"new"}}"#,
            "\n",
            r#"{"type":"response_item","timestamp":"2027-01-02T01:00:00+01:00","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"fixture"}]}}"#,
            "\n",
            r#"{"type":"event_msg","timestamp":"2027-01-06T00:00:00Z","payload":{"type":"token_count"}}"#
        ),
    );
    let continued = format!(
        "{initial}{}",
        concat!(
            r#"{"type":"message","message":{"role":"assistant","timestamp":1798934400000,"content":[{"type":"text","text":"continuation"}]}}"#,
            "\n",
            r#"{"type":"message","timestamp":"2026-12-30T00:00:00Z","message":{"role":"user","content":"out of order"}}"#
        )
    );
    fs::write(&old, &continued).unwrap();
    for agent in [AgentSessionAgentId::Pi, AgentSessionAgentId::Codex] {
        assert_eq!(registry.discover(agent).unwrap().len(), 2);
    }
    let stats = refresh_index(&archive, &registry).unwrap().total;
    assert_eq!((stats.discovered, stats.unchanged, stats.errors), (4, 1, 0));
    assert_eq!((stats.parsed, stats.upserted), (3, 3));
    let page = list_sessions(&archive, Default::default()).unwrap();
    assert_eq!(page.items.len(), 4);
    let codex = page
        .items
        .iter()
        .find(|r| r.session_id == "rollout-new")
        .unwrap();
    assert_eq!(codex.updated_at, utc("2027-01-02T00:00:00Z"));
    let detail = get_detail_with_registry(&archive, &registry, resumed, None, None).unwrap();
    assert!(detail.page.messages[1].content == "continuation");
    assert_eq!(
        detail.page.messages[1].timestamp,
        Some(utc("2027-01-03T00:00:00Z"))
    );
    assert_eq!(&page.items[0].archive_id, resumed);
    assert_eq!(page.items[0].updated_at, utc("2027-01-03T00:00:00Z"));
    assert_eq!(page.items[2].session_id, "december");
    assert_eq!(page.items[3].session_id, "rollout-old");
    assert!(fs::read(&old).unwrap() == continued.as_bytes());
}
