use super::*;
use refresh::refresh_archive_with_registry as scan;
use std::{cell::RefCell, fs};

thread_local! {
    static PAUSE: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
    static AFTER_LIST: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
    static AFTER_MEMBER: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
}

pub(crate) fn before_commit() {
    if let Some(action) = PAUSE.take() {
        action();
    }
}

pub(crate) fn after_listing() {
    if let Some(action) = AFTER_LIST.take() {
        action();
    }
}

pub(crate) fn after_member() {
    if let Some(action) = AFTER_MEMBER.take() {
        action();
    }
}

#[test]
fn wal_commit_during_parse_counts_only_stable_sources() {
    wal_commit_drops_members(&AFTER_MEMBER);
}

#[test]
fn wal_commit_after_listing_never_certifies_obsolete_members() {
    wal_commit_drops_members(&AFTER_LIST);
}

type ScanHook = std::thread::LocalKey<RefCell<Option<Box<dyn FnOnce()>>>>;

#[test]
fn invalidated_only_listing_is_a_discovery_failure_not_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let archive = pool(tmp.path());
    let registry =
        AgentSessionProviderRegistry::new(tmp.path().into()).without_environment_overrides();
    let dir = tmp.path().join(".local/share/opencode");
    fs::create_dir_all(&dir).unwrap();
    let db = rusqlite::Connection::open(dir.join("opencode.db")).unwrap();
    db.execute_batch("CREATE TABLE session(id TEXT PRIMARY KEY);")
        .unwrap();
    AFTER_LIST.set(Some(Box::new(move || {
        db.execute_batch("INSERT INTO session VALUES('s')").unwrap()
    })));
    let report = scan(&archive, &registry).unwrap();
    let provider = report
        .providers
        .iter()
        .find(|p| p.agent == AgentSessionAgentId::OpenCode)
        .unwrap();
    assert_eq!(provider.counters.discovered, 0);
    assert!(provider.issues.contains(&refresh::RefreshIssue::Discovery));
    assert!(
        provider
            .issues
            .contains(&refresh::RefreshIssue::Fingerprint)
    );
}

fn wal_writer(dir: &Path) -> std::rc::Rc<rusqlite::Connection> {
    fs::create_dir_all(dir).unwrap();
    let writer = std::rc::Rc::new(rusqlite::Connection::open(dir.join("opencode.db")).unwrap());
    writer.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
        CREATE TABLE session(id TEXT PRIMARY KEY, title TEXT, directory TEXT, time_created INTEGER, time_updated INTEGER);
        CREATE TABLE message(id TEXT PRIMARY KEY, session_id TEXT, data TEXT, time_created INTEGER);
        CREATE TABLE part(id TEXT PRIMARY KEY, session_id TEXT, message_id TEXT, data TEXT, time_created INTEGER);
        INSERT INTO session VALUES('first','first','',1,2),('restored','restored','',1,2);").unwrap();
    writer
}

fn wal_commit_drops_members(hook: &'static ScanHook) {
    let tmp = tempfile::tempdir().unwrap();
    let archive = pool(tmp.path());
    let registry =
        AgentSessionProviderRegistry::new(tmp.path().into()).without_environment_overrides();
    let dir = tmp.path().join(".local/share/opencode");
    let writer = wal_writer(&dir);
    let refresh = || scan(&archive, &registry).unwrap();
    assert_eq!(refresh().total.upserted, 2);
    writer
        .execute_batch("DELETE FROM session WHERE id='restored';")
        .unwrap();
    let concurrent = writer.clone();
    hook.set(Some(Box::new(move || {
        concurrent
            .execute_batch(
                "INSERT INTO session VALUES('restored','restored','',1,3),('new','new','',1,3);",
            )
            .unwrap();
    })));
    let peer = dir.join("storage/session/p/peer.json");
    fs::create_dir_all(peer.parent().unwrap()).unwrap();
    fs::write(peer, r#"{"id":"peer"}"#).unwrap();
    let raced = refresh();
    assert_eq!(raced.total.discovered, 1);
    assert_eq!(
        (raced.total.errors, raced.missing, raced.total.upserted),
        (1, 0, 1)
    );
    assert_eq!(
        list_sessions(&archive, Default::default())
            .unwrap()
            .items
            .len(),
        3
    );
    assert_eq!(refresh().total.errors, 0);
    let rows = list_sessions(&archive, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 4);
    assert!(
        rows.iter()
            .all(|r| r.source_state == UsageSourceState::Live)
    );
    assert_eq!(refresh().total.fingerprinted, 0);
}

#[test]
fn late_sqlite_removal_cannot_replace_a_newer_listing() {
    let tmp = tempfile::tempdir().unwrap();
    let archive = pool(tmp.path());
    let registry =
        AgentSessionProviderRegistry::new(tmp.path().into()).without_environment_overrides();
    let writer = wal_writer(&tmp.path().join(".local/share/opencode"));
    assert_eq!(scan(&archive, &registry).unwrap().total.upserted, 2);
    writer
        .execute_batch("DELETE FROM session WHERE id='restored'")
        .unwrap();
    let db = writer.clone();
    let peer = archive.clone();
    let newer = registry.clone();
    PAUSE.set(Some(Box::new(move || {
        db.execute_batch("INSERT INTO session VALUES('restored','returned','',1,3)")
            .unwrap();
        assert_eq!(scan(&peer, &newer).unwrap().total.upserted, 2);
    })));
    assert_eq!(
        scan(&archive, &registry).unwrap_err(),
        "agent_session_stale_scan"
    );
    let rows = list_sessions(&archive, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .all(|row| row.source_state == UsageSourceState::Live)
    );
    assert!(
        rows.iter()
            .any(|row| row.title.as_deref() == Some("returned"))
    );
    let stable = scan(&archive, &registry).unwrap().total;
    assert_eq!((stable.unchanged, stable.fingerprinted), (2, 0));
}

#[test]
fn newer_summary_only_change_blocks_stale_scan() {
    let tmp = tempfile::tempdir().unwrap();
    let archive = pool(tmp.path());
    let registry =
        AgentSessionProviderRegistry::new(tmp.path().into()).without_environment_overrides();
    let file = tmp.path().join(".pi/agent/sessions/demo/one.jsonl");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let line = r#"{"role":"user","content":"task","timestamp":1735689600}"#;
    fs::write(&file, line).unwrap();
    scan(&archive, &registry).unwrap();
    fs::write(&file, format!("{line}\n{line}")).unwrap();
    for statement in [
        "UPDATE usage_session_archive SET message_count=7",
        "UPDATE usage_session_archive SET updated_at='2025-02-01T00:00:00Z'",
        "UPDATE usage_session_archive SET cwd='other'",
    ] {
        let db = archive.clone();
        PAUSE.set(Some(Box::new(move || {
            db.get().unwrap().execute_batch(statement).unwrap();
        })));
        assert_eq!(
            scan(&archive, &registry).unwrap_err(),
            "agent_session_stale_scan"
        );
    }
    let rows = list_sessions(&archive, Default::default()).unwrap().items;
    assert_eq!(rows[0].message_count, 7);
    assert_eq!(rows[0].updated_at.timestamp(), 1738368000);
    assert_eq!(scan(&archive, &registry).unwrap().total.upserted, 1);
}

#[test]
fn late_title_repair_cannot_erase_a_newer_failed_parse() {
    let tmp = tempfile::tempdir().unwrap();
    let archive = pool(tmp.path());
    let registry =
        AgentSessionProviderRegistry::new(tmp.path().into()).without_environment_overrides();
    let path = tmp.path().join(".pi/agent/sessions/demo/one.jsonl");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let good = r#"{"type":"message","message":{"role":"user","content":"repair"}}"#;
    fs::write(&path, good).unwrap();
    scan(&archive, &registry).unwrap();
    archive
        .get()
        .unwrap()
        .execute("UPDATE usage_session_archive SET title=NULL", [])
        .unwrap();
    let db = archive.clone();
    let file = path.clone();
    let newer = registry.clone();
    PAUSE.set(Some(Box::new(move || {
        fs::write(file, "{").unwrap();
        assert_eq!(scan(&db, &newer).unwrap().total.errors, 1);
    })));
    assert_eq!(
        scan(&archive, &registry).unwrap_err(),
        "agent_session_stale_scan"
    );
    fs::write(path, good).unwrap();
    assert_eq!(scan(&archive, &registry).unwrap().total.parsed, 1);
    assert_eq!(
        list_sessions(&archive, Default::default()).unwrap().items[0]
            .title
            .as_deref(),
        Some("repair")
    );
    assert_eq!(scan(&archive, &registry).unwrap().total.parsed, 0);
}

#[test]
fn late_scan_cannot_revive_a_trashed_source_or_overwrite_a_newer_scan() {
    let tmp = tempfile::tempdir().unwrap();
    let archive = pool(tmp.path());
    let registry =
        AgentSessionProviderRegistry::new(tmp.path().into()).without_environment_overrides();
    let path = tmp.path().join(".codex/sessions/rollout-fixture.jsonl");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let data = |day| {
        format!(
            r#"{{"type":"response_item","timestamp":"2026-01-0{day}T00:00:00Z","payload":{{"type":"message","role":"user","content":"fixture {day}"}}}}"#
        )
    };
    fs::write(&path, data(1)).unwrap();
    scan(&archive, &registry).unwrap();
    fs::write(&path, format!("{}\n{}", data(1), data(2))).unwrap();
    let db = archive.clone();
    let file = path.clone();
    let newer = registry.clone();
    PAUSE.set(Some(Box::new(move || {
        fs::write(&file, format!("{}\n{}\n{}", data(1), data(2), data(3))).unwrap();
        scan(&db, &newer).unwrap();
    })));
    let _ = scan(&archive, &registry);
    let row = || {
        list_sessions(&archive, Default::default())
            .unwrap()
            .items
            .remove(0)
    };
    assert_eq!(row().message_count, 3);
    fs::write(&path, data(1)).unwrap();
    let path = registry
        .discover(AgentSessionAgentId::Codex)
        .unwrap()
        .remove(0)
        .physical_path;
    let db = archive.clone();
    PAUSE.set(Some(Box::new(move || {
        fs::remove_file(&path).unwrap();
        assert_eq!(
            usage_repo::mark_session_archive_deleted_by_path(
                &db.get().unwrap(),
                "codex",
                &path.to_string_lossy()
            )
            .unwrap(),
            1
        );
    })));
    let _ = scan(&archive, &registry);
    assert_eq!(row().source_state, UsageSourceState::DeletedByUser);
}
