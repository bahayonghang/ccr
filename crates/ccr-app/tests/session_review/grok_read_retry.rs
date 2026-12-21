use super::*;
use ccr_app::sessions::refresh::RefreshIssue;

#[test]
fn grok_metadata_read_failure_is_not_absent_metadata() {
    check_retry("summary.json");
}

#[test]
fn grok_read_failure_preserves_summary_and_retries_unchanged_bytes() {
    check_retry("chat_history.jsonl");
}

fn check_retry(locked_file: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let dir = tmp.path().join(".grok/sessions/demo");
    write(&dir, "summary.json", "{}");
    let history = "chat_history.jsonl";
    write(
        &dir,
        history,
        r#"{"role":"user","content":"first","timestamp":10}"#,
    );
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = || {
        list_sessions(&pool, Default::default())
            .unwrap()
            .items
            .remove(0)
    };
    assert_eq!(scan().total.upserted, 1);
    let original = row();
    assert_eq!(original.indexed_counts(), Some((1, 0)));
    assert_eq!(original.title.as_deref(), Some("first"));
    write(
        &dir,
        history,
        r#"{"role":"user","content":"replacement","timestamp":20}
{"role":"assistant","content":"answer","timestamp":30}"#,
    );
    // Windows 文件锁允许检查文件属性和身份，但阻止另一句柄读取正文。
    let lock = fs::File::open(dir.join(locked_file)).unwrap();
    lock.try_lock().unwrap();
    let source = registry
        .discover(AgentSessionAgentId::Grok)
        .unwrap()
        .remove(0);
    assert!(registry.quick_fingerprint(&source).is_ok());
    assert!(registry.parse_summary(&source).is_err());
    for _ in 0..2 {
        let failed = scan();
        let provider = failed
            .providers
            .iter()
            .find(|p| p.agent == AgentSessionAgentId::Grok)
            .unwrap();
        assert_eq!(provider.issues, [RefreshIssue::Parse]);
        let c = failed.total;
        assert_eq!(
            (c.errors, c.parsed, c.partial, c.upserted, c.unchanged),
            (1, 1, 0, 0, 0)
        );
        let retained = row();
        assert_eq!(retained.archive_id, original.archive_id);
        assert_eq!(retained.title, original.title);
        assert_eq!(retained.indexed_counts(), original.indexed_counts());
        assert_eq!(retained.updated_at, original.updated_at);
    }
    drop(lock);
    let recovered = scan().total;
    assert_eq!(
        (recovered.errors, recovered.parsed, recovered.upserted),
        (0, 1, 1)
    );
    let current = row();
    assert_eq!(current.archive_id, original.archive_id);
    assert_eq!(current.title.as_deref(), Some("replacement"));
    assert_eq!(current.indexed_counts(), Some((2, 0)));
    assert_eq!(current.updated_at.timestamp(), 30);
    assert_eq!(scan().total.fingerprinted, 0);
}
