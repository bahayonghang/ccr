use super::*;
use refresh::refresh_archive_with_registry as scan;
use std::{cell::RefCell, fs};

thread_local! {
    static PAUSE: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
}

pub(crate) fn before_commit() {
    if let Some(action) = PAUSE.take() {
        action();
    }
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
