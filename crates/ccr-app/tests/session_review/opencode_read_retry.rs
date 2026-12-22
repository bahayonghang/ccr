use super::*;

const HEADER: &str = "message/s/m.json";
const PART: &str = "part/m/p.json";

fn bundle(home: &Path) -> std::path::PathBuf {
    let root = home.join(".local/share/opencode/storage");
    write(&root, "session/project/s.json", r#"{"id":"s"}"#);
    write(
        &root,
        HEADER,
        r#"{"id":"m","sessionID":"s","role":"user","time":{"created":10}}"#,
    );
    write(
        &root,
        PART,
        r#"{"id":"p","messageID":"m","type":"text","text":"first"}"#,
    );
    root
}

#[test]
fn malformed_json_still_allows_partial_readings_and_the_fast_path() {
    for (broken, role, body) in [(HEADER, "unknown", "first"), (PART, "user", "other")] {
        let tmp = tempfile::tempdir().unwrap();
        let (pool, registry) = isolated(tmp.path());
        let root = bundle(tmp.path());
        write(&root, broken, "{");
        if broken == PART {
            write(&root, "part/m/q.json", r#"{"type":"text","text":"other"}"#);
        }
        let scan = || {
            refresh_archive_with_registry(&pool, &registry)
                .unwrap()
                .total
        };
        let c = scan();
        assert_eq!((c.errors, c.partial, c.upserted), (0, 1, 1));
        let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert!(row.indexed_counts().is_none() && detail.total_messages.is_none());
        assert_eq!(detail.page.messages.len(), 1);
        let m = &detail.page.messages[0];
        assert!(m.role == role && m.content == body);
        let next = scan();
        assert_eq!((next.parsed, next.unchanged), (0, 1));
    }
}

#[cfg(windows)]
#[test]
fn message_read_failure_does_not_replace_the_summary() {
    check_retry(HEADER);
}

#[cfg(windows)]
#[test]
fn part_read_failure_does_not_replace_the_summary() {
    check_retry(PART);
}

#[cfg(windows)]
fn check_retry(locked_file: &str) {
    use ccr_app::sessions::{SessionError, refresh::RefreshIssue};

    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let root = bundle(tmp.path());
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    let row = || {
        let mut rows = list_sessions(&pool, Default::default()).unwrap().items;
        assert_eq!(rows.len(), 1);
        rows.remove(0)
    };
    assert_eq!(scan().total.upserted, 1);
    let old = row();
    assert!(old.title.as_deref() == Some("first"));
    assert_eq!(old.indexed_counts(), Some((1, 0)));
    assert_eq!(old.updated_at.timestamp(), 10);
    write(&root, PART, r#"{"type":"text","text":"replacement"}"#);
    write(
        &root,
        "message/s/n.json",
        r#"{"role":"assistant","time":{"created":30}}"#,
    );
    write(&root, "part/n/q.json", r#"{"type":"text","text":"answer"}"#);

    // 允许打开和核验属性，确认故障发生在 serde 读文件时，而非打开时。
    let path = root.join(locked_file);
    let lock = fs::File::open(&path).unwrap();
    lock.try_lock().unwrap();
    let reader = fs::File::open(&path).unwrap();
    assert!(serde_json::from_reader::<_, serde_json::Value>(reader).is_err_and(|e| e.is_io()));
    let attempts = [scan(), scan()];
    assert_eq!(
        attempts.each_ref().map(|report| {
            let c = &report.total;
            (c.errors, c.parsed, c.partial, c.upserted, c.unchanged)
        }),
        [(1, 1, 0, 0, 0); 2]
    );
    for report in attempts {
        let provider = report
            .providers
            .iter()
            .find(|p| p.agent == AgentSessionAgentId::OpenCode)
            .unwrap();
        assert_eq!(provider.issues, [RefreshIssue::Parse]);
    }
    let retained = row();
    assert_eq!(retained.archive_id, old.archive_id);
    assert!(retained.title == old.title);
    assert_eq!(retained.indexed_counts(), old.indexed_counts());
    assert_eq!(retained.updated_at, old.updated_at);
    let detail = || get_detail_with_registry(&pool, &registry, &old.archive_id, None, None);
    assert!(matches!(detail(), Err(SessionError::SourceUnavailable)));

    drop(lock);
    let c = scan().total;
    assert_eq!((c.errors, c.parsed, c.upserted), (0, 1, 1));
    let current = row();
    assert_eq!(current.archive_id, old.archive_id);
    assert!(current.title.as_deref() == Some("replacement"));
    assert_eq!(current.updated_at.timestamp(), 30);
    assert_eq!(current.indexed_counts(), Some((2, 0)));
    assert_eq!(detail().unwrap().total_messages, Some(2));
    assert_eq!(scan().total.parsed, 0);
}
