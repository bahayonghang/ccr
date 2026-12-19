use super::*;
use refresh::{RefreshIssue, refresh_archive_with_registry as scan};
use std::fs;

#[test]
fn removal_is_a_change_and_bad_sources_report_only_provider_and_stage() {
    let root = tempfile::tempdir().unwrap();
    let archive = pool(root.path());
    let registry =
        AgentSessionProviderRegistry::new(root.path().into()).without_environment_overrides();
    let dir = root.path().join(".pi/agent/sessions/project");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("private-name.jsonl");
    fs::write(
        &path,
        r#"{"type":"message","message":{"role":"user","content":"fixture"}}"#,
    )
    .unwrap();
    assert_eq!(scan(&archive, &registry).unwrap().total.upserted, 1);
    fs::remove_file(path).unwrap();
    let removed = scan(&archive, &registry).unwrap();
    assert_eq!((removed.total.upserted, removed.missing), (0, 1));
    assert_eq!(scan(&archive, &registry).unwrap().missing, 0);
    fs::write(dir.join("private-name.jsonl"), "{sensitive").unwrap();
    let report = scan(&archive, &registry).unwrap();
    let affected: Vec<_> = report
        .providers
        .iter()
        .filter(|p| p.counters.errors > 0)
        .collect();
    assert_eq!(affected.len(), 1);
    assert_eq!(affected[0].agent, AgentSessionAgentId::Pi);
    assert_eq!(affected[0].issues, [RefreshIssue::Parse]);
    let diagnostic = format!("{report:?}");
    assert!(!diagnostic.contains("private-name") && !diagnostic.contains("sensitive"));
}
