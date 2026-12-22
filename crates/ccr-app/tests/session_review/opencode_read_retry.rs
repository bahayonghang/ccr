use super::*;

const HEADER: &str = "message/s/m.json";
const PART: &str = "part/m/p.json";
const INVALID_PART: &str = "part/m/bad part.json";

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
    for (broken, role, body) in [
        (HEADER, "unknown", "first"),
        (PART, "user", "other"),
        (INVALID_PART, "user", "first"),
    ] {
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

#[test]
fn decoded_parts_require_valid_filename_ids_even_for_json_null() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let root = bundle(tmp.path());
    let scan = || {
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
    };
    assert_eq!(scan().upserted, 1);
    let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
    for payload in ["null", r#"{"type":"text","text":"unverified"}"#] {
        write(&root, INVALID_PART, payload);
        let c = scan();
        assert_eq!((c.errors, c.partial, c.upserted), (1, 0, 0));
        assert!(get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).is_err());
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

fn sqlite_opencode_fixture(home: &Path) -> (std::path::PathBuf, rusqlite::Connection) {
    let dir = home.join(".local/share/opencode");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("opencode.db");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        r#"PRAGMA page_size = 4096;
           PRAGMA journal_mode = DELETE;
           CREATE TABLE session(id TEXT PRIMARY KEY, title TEXT, directory TEXT, time_created INTEGER, time_updated INTEGER);
           CREATE TABLE message(id TEXT PRIMARY KEY, session_id TEXT, data TEXT, time_created INTEGER);
           CREATE TABLE part(id TEXT PRIMARY KEY, session_id TEXT, message_id TEXT, data TEXT, time_created INTEGER);
           INSERT INTO session VALUES('s', NULL, '', 1, 10);
           INSERT INTO message VALUES('m', 's', '{"id":"m","sessionID":"s","role":"user"}', 10);
           INSERT INTO part VALUES('p', 's', 'm', '{"id":"p","sessionID":"s","messageID":"m","type":"text","text":"first"}', 10);"#,
    )
    .unwrap();
    (path, db)
}

fn bump_mtime(path: &Path, secs: u64) {
    let target = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(target)
        .unwrap();
}

#[test]
fn sqlite_message_and_part_execution_errors_preserve_the_old_summary_for_retry() {
    use ccr_app::sessions::{SessionError, refresh::RefreshIssue};
    use ccr_core::CcrError;

    #[derive(Clone, Copy, Debug)]
    enum Fault {
        CorruptMessageRoot,
        CorruptPartRoot,
        CorruptSecondPartLeaf,
        TruncateSecondPartLeaf,
        CorruptPartOverflowWithIndex,
    }

    for (fault, expected_category) in [
        (Fault::CorruptMessageRoot, "opencode message query failed"),
        (Fault::CorruptPartRoot, "opencode part query failed"),
        (Fault::CorruptSecondPartLeaf, "opencode part query failed"),
        (Fault::TruncateSecondPartLeaf, "opencode part query failed"),
        (
            Fault::CorruptPartOverflowWithIndex,
            "opencode part query failed",
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let (pool, registry) = isolated(tmp.path());
        let (db_path, db) = sqlite_opencode_fixture(tmp.path());
        drop(db);
        bump_mtime(&db_path, 1_700_000_010);

        let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
        let row = || {
            let mut rows = list_sessions(&pool, Default::default()).unwrap().items;
            assert_eq!(rows.len(), 1);
            rows.remove(0)
        };
        assert_eq!(scan().total.upserted, 1);
        let old = row();
        assert_eq!(old.title.as_deref(), Some("first"));
        assert_eq!(old.indexed_counts(), Some((1, 0)));
        assert_eq!(old.updated_at.timestamp(), 10);

        // 先构造含新消息的健康更新版本并留存字节快照，用于随后破坏页与恢复验收。
        let db = rusqlite::Connection::open(&db_path).unwrap();
        if matches!(fault, Fault::CorruptPartOverflowWithIndex) {
            db.execute(
                "CREATE INDEX idx_part_order ON part(session_id, message_id, time_created, id)",
                [],
            )
            .unwrap();
        }
        let pad_a = "a".repeat(3200);
        let pad_b = "b".repeat(if matches!(fault, Fault::CorruptPartOverflowWithIndex) {
            10_000
        } else {
            3200
        });
        let part_p = json!({
            "id": "p",
            "sessionID": "s",
            "messageID": "m",
            "type": "text",
            "text": "replacement",
            "pad": pad_a,
        })
        .to_string();
        let part_q = json!({
            "id": "q",
            "sessionID": "s",
            "messageID": "n",
            "type": "text",
            "text": "answer",
            "sentinel": "second-part-leaf-marker",
            "pad": pad_b,
            "tail_marker": "overflow-tail-marker",
        })
        .to_string();
        db.execute("UPDATE session SET time_updated = 30 WHERE id = 's'", [])
            .unwrap();
        db.execute("UPDATE part SET data = ?1 WHERE id = 'p'", [&part_p])
            .unwrap();
        db.execute(
            r#"INSERT INTO message VALUES('n', 's', '{"id":"n","sessionID":"s","role":"assistant"}', 30)"#,
            [],
        )
        .unwrap();
        db.execute("INSERT INTO part VALUES('q', 's', 'n', ?1, 30)", [&part_q])
            .unwrap();
        let page_size: usize = db
            .query_row("PRAGMA page_size", [], |r| r.get::<_, i64>(0))
            .unwrap() as usize;
        let rootpage = |table: &str| {
            db.query_row(
                "SELECT rootpage FROM sqlite_master WHERE type='table' AND name=?1",
                [table],
                |r| r.get::<_, i64>(0),
            )
            .unwrap() as usize
        };
        let message_root = rootpage("message");
        let part_root = rootpage("part");
        let max_rootpage: usize = db
            .query_row("SELECT MAX(rootpage) FROM sqlite_master", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap() as usize;
        drop(db);
        let healthy_updated = fs::read(&db_path).unwrap();

        let second_part_page = || {
            let needle = b"second-part-leaf-marker";
            let page_index = healthy_updated
                .chunks_exact(page_size)
                .position(|page| page.windows(needle.len()).any(|w| w == needle))
                .unwrap();
            assert!(page_index + 1 > max_rootpage);
            page_index
        };

        let mut damaged = healthy_updated.clone();
        match fault {
            Fault::CorruptMessageRoot => {
                let offset = (message_root - 1) * page_size;
                damaged[offset..offset + page_size].fill(0xFF);
            }
            Fault::CorruptPartRoot => {
                let offset = (part_root - 1) * page_size;
                damaged[offset..offset + page_size].fill(0xFF);
            }
            Fault::CorruptSecondPartLeaf => {
                // 仅破坏承载第二条消息 part 'q' 的叶子页，保留首条消息 'm'/'p' 仍可读。
                let offset = second_part_page() * page_size;
                damaged[offset..offset + page_size].fill(0xFF);
            }
            Fault::TruncateSecondPartLeaf => {
                // 清零头部页数并整页截断位于所有 rootpage 之后的第二条 part 叶子页，
                // 保留 session/message/首条 part 完整，在迭代第二条 part 时触发 SQLite 执行错误。
                let offset = second_part_page() * page_size;
                damaged[28..32].fill(0);
                damaged.truncate(offset);
            }
            Fault::CorruptPartOverflowWithIndex => {
                // 索引流式读取下找到指向尾溢出页的上一溢出页并篡改其下一页指针为越界页号，
                // 验证读取大列溢出链时的 SQLite 故障不会被静默降级。
                let needle = b"overflow-tail-marker";
                let tail_page = healthy_updated
                    .chunks_exact(page_size)
                    .position(|page| page.windows(needle.len()).any(|w| w == needle))
                    .unwrap();
                let tail_page_no = u32::try_from(tail_page + 1).unwrap().to_be_bytes();
                let prev_overflow = healthy_updated
                    .chunks_exact(page_size)
                    .enumerate()
                    .position(|(idx, page)| idx + 1 > max_rootpage && page[..4] == tail_page_no)
                    .unwrap();
                let offset = prev_overflow * page_size;
                damaged[offset..offset + 4].copy_from_slice(&u32::MAX.to_be_bytes());
            }
        }
        fs::write(&db_path, &damaged).unwrap();
        bump_mtime(&db_path, 1_700_000_020);

        if matches!(fault, Fault::TruncateSecondPartLeaf) {
            let probe = rusqlite::Connection::open_with_flags(
                &db_path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .unwrap();
            let mut stmt = probe
                .prepare("SELECT id, data FROM part WHERE session_id = 's' AND message_id = 'n'")
                .unwrap();
            let mut rows = stmt.query([]).unwrap();
            let next = rows.next().map(|row| row.is_some());
            assert!(
                matches!(next, Err(rusqlite::Error::SqliteFailure(..))),
                "unexpected next={next:?}"
            );
        }

        // 确认枚举和元数据仍可成功，而解析摘要直接返回带安全操作类别的 DatabaseError。
        let sources = registry.discover(AgentSessionAgentId::OpenCode).unwrap();
        assert_eq!(sources.len(), 1);
        let err = registry.parse_summary(&sources[0]).unwrap_err();
        assert!(
            matches!(&err, CcrError::DatabaseError(msg) if msg == expected_category),
            "fault={fault:?} err={err:?}"
        );

        let attempts = [scan(), scan()];
        assert_eq!(
            attempts.each_ref().map(|report| {
                let c = &report.total;
                (c.errors, c.parsed, c.partial, c.upserted, c.unchanged)
            }),
            [(1, 1, 0, 0, 0); 2],
            "fault={fault:?}"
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
        assert_eq!(retained.title, old.title);
        assert_eq!(retained.source_fidelity, "full");
        assert_eq!(retained.indexed_counts(), old.indexed_counts());
        assert_eq!(retained.updated_at, old.updated_at);
        let detail = || get_detail_with_registry(&pool, &registry, &old.archive_id, None, None);
        assert!(matches!(detail(), Err(SessionError::SourceUnavailable)));

        // 恢复健康数据库后可正常重试更新，并重新进入未变化快跳。
        fs::write(&db_path, &healthy_updated).unwrap();
        bump_mtime(&db_path, 1_700_000_030);
        let recovered = scan().total;
        assert_eq!(
            (recovered.errors, recovered.parsed, recovered.upserted),
            (0, 1, 1)
        );
        let current = row();
        assert_eq!(current.archive_id, old.archive_id);
        assert_eq!(current.title.as_deref(), Some("replacement"));
        assert_eq!(current.source_fidelity, "full");
        assert_eq!(current.updated_at.timestamp(), 30);
        assert_eq!(current.indexed_counts(), Some((2, 0)));
        assert_eq!(detail().unwrap().total_messages, Some(2));
        let warm = scan().total;
        assert_eq!((warm.fingerprinted, warm.parsed, warm.unchanged), (0, 0, 1));
    }
}

#[test]
fn sqlite_bad_row_values_still_degrade_to_partial_and_take_the_fast_path() {
    let cases = [
        // 坏 message.id（BLOB）与坏 UTF-8 message.id 跳过坏行但保留健康兄弟消息。
        (
            r#"INSERT INTO message VALUES(x'ff', 's', '{"role":"assistant"}', 20);
               INSERT INTO message VALUES(CAST(x'ff' AS TEXT), 's', '{"role":"assistant"}', 25);"#,
            "user",
            "first",
        ),
        // 坏 part.id（BLOB）、坏 part.data（BLOB / 坏 UTF-8 / 坏 JSON）跳过坏片段但保留同消息健康片段。
        (
            r#"INSERT INTO part VALUES(x'ff', 's', 'm', '{"type":"text","text":"dropped"}', 11);
               INSERT INTO part VALUES('p_blob', 's', 'm', x'ff', 12);
               INSERT INTO part VALUES('p_utf8', 's', 'm', CAST(x'ff' AS TEXT), 13);
               INSERT INTO part VALUES('p_json', 's', 'm', '{', 14);"#,
            "user",
            "first",
        ),
        // 坏 message.data（BLOB / 坏 UTF-8）仍保留该消息已验证的独立 part，角色降为 unknown。
        (
            r#"UPDATE message SET data = x'ff' WHERE id = 'm';"#,
            "unknown",
            "first",
        ),
        (
            r#"UPDATE message SET data = CAST(x'ff' AS TEXT) WHERE id = 'm';"#,
            "unknown",
            "first",
        ),
    ];

    for (mutation, expected_role, expected_body) in cases {
        let tmp = tempfile::tempdir().unwrap();
        let (pool, registry) = isolated(tmp.path());
        let (_path, db) = sqlite_opencode_fixture(tmp.path());
        db.execute_batch(mutation).unwrap();
        drop(db);

        let scan = || {
            refresh_archive_with_registry(&pool, &registry)
                .unwrap()
                .total
        };
        let first = scan();
        assert_eq!((first.errors, first.partial, first.upserted), (0, 1, 1));
        let row = &list_sessions(&pool, Default::default()).unwrap().items[0];
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert_eq!(row.source_fidelity, "partial");
        assert_eq!(detail.page.fidelity.as_str(), "partial");
        assert!(row.indexed_counts().is_none() && detail.total_messages.is_none());
        assert_eq!(detail.page.messages.len(), 1);
        let msg = &detail.page.messages[0];
        assert_eq!(
            (msg.role.as_str(), msg.content.as_str()),
            (expected_role, expected_body)
        );
        // 合法取行后的值解码降级走正常快跳，不触发无限重试。
        let warm = scan();
        assert_eq!((warm.fingerprinted, warm.parsed, warm.unchanged), (0, 0, 1));
    }
}
