use super::*;

#[cfg(any(unix, windows))]
#[test]
fn redirected_companions_are_never_read_or_certified_by_any_provider_path() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let home = tmp.path();
    write(home, ".grok/sessions/demo/summary.json", "{}");
    write(
        home,
        ".gemini/antigravity/conversations/note.pb",
        "encrypted",
    );
    write(
        home,
        ".gemini/antigravity-cli/conversations/one.db",
        "fixture",
    );
    write(home, "outside/note/body.md", "foreign");
    write(
        home,
        "outside/log",
        r#"{"role":"user","content":"foreign"}"#,
    );
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    let db = home.join(".gemini/antigravity-cli/conversations/one.db");
    fs::remove_file(&db).unwrap();
    rusqlite::Connection::open(db).unwrap().execute_batch("CREATE TABLE messages(role TEXT,content TEXT); INSERT INTO messages VALUES('user','owned');").unwrap();
    assert_eq!(scan().total.upserted, 3);
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    let sources = [AgentSessionAgentId::Grok, AgentSessionAgentId::Antigravity]
        .into_iter()
        .flat_map(|a| registry.discover(a).unwrap())
        .collect::<Vec<_>>();
    #[cfg(unix)]
    use std::os::unix::fs::symlink as link;
    #[cfg(windows)]
    use std::os::windows::fs::symlink_file as link;
    for name in [
        ".grok/sessions/demo/chat_history.jsonl",
        ".gemini/antigravity-cli/conversations/one.db-journal",
    ] {
        link(home.join("outside/log"), home.join(name)).unwrap();
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(home.join("outside"), home.join(".gemini/antigravity/brain"))
        .unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(home.join("outside"), home.join(".gemini/antigravity/brain"))
        .unwrap();
    write(home, ".grok/sessions/peer/summary.json", "{}");
    write(
        home,
        ".gemini/antigravity-cli/conversations/peer.pb",
        "locked",
    );
    let bad = scan();
    assert_eq!(
        (bad.total.errors, bad.total.upserted, bad.missing),
        (3, 2, 0)
    );
    for s in sources {
        assert!(registry.container_fingerprint(&s).is_err());
        assert!(registry.parse_summary(&s).is_err());
        assert!(registry.read_message_page(&s, None, 10).is_err());
    }
    for row in rows {
        assert!(get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).is_err());
    }
}

#[test]
fn unchanged_bundle_does_not_decode_bodies_and_changed_parts_require_both_owners() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let root = tmp.path().join(".local/share/opencode/storage");
    write(&root, "session/p/s.json", r#"{"id":"s"}"#);
    let msg = "message/s/m.json";
    let good = r#"{"id":"m","sessionID":"s","role":"user"}"#;
    write(&root, msg, good);
    let part = "part/m/p.json";
    write(
        &root,
        part,
        r#"{"messageID":"m","sessionID":"s","text":"owned"}"#,
    );
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(scan().total.upserted, 1);
    let row = || {
        list_sessions(&pool, Default::default())
            .unwrap()
            .items
            .remove(0)
    };
    assert_eq!(row().title.as_deref(), Some("owned"));
    // 保持快照属性不变，正文若被解析就会触发归属错误。
    let time = fs::metadata(root.join(msg)).unwrap().modified().unwrap();
    write(&root, msg, &good.replace("\"s\"", "\"x\""));
    fs::File::options()
        .write(true)
        .open(root.join(msg))
        .unwrap()
        .set_modified(time)
        .unwrap();
    let same = scan().total;
    assert_eq!((same.unchanged, same.errors, same.fingerprinted), (1, 0, 0));
    assert!(get_detail_with_registry(&pool, &registry, &row().archive_id, None, None).is_err());
    write(&root, msg, good);
    for key in ["sessionID", "messageID"] {
        write(
            &root,
            part,
            &json!({(key):"other", "text":"foreign"}).to_string(),
        );
        assert_eq!(scan().total.errors, 1);
        assert_eq!(row().title.as_deref(), Some("owned"));
        assert!(get_detail_with_registry(&pool, &registry, &row().archive_id, None, None).is_err());
    }
    write(&root, part, r#"{"text":"recovered"}"#);
    assert_eq!(scan().total.upserted, 1);
    assert_eq!(row().title.as_deref(), Some("recovered"));
    assert_eq!(scan().total.fingerprinted, 0);
}

#[test]
fn unavailable_codex_names_do_not_replace_a_known_title_with_a_prompt() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    write(
        tmp.path(),
        ".codex/sessions/a.jsonl",
        r#"{"type":"session_meta","payload":{"id":"a"}}
{"role":"user","content":"prompt"}"#,
    );
    let name = ".codex/session_index.jsonl";
    write(tmp.path(), name, r#"{"id":"a","thread_name":"named"}"#);
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    let title = || {
        list_sessions(&pool, Default::default())
            .unwrap()
            .items
            .remove(0)
            .title
            .unwrap()
    };
    scan();
    assert_eq!(title(), "named");
    fs::remove_file(tmp.path().join(name)).unwrap();
    fs::create_dir(tmp.path().join(name)).unwrap();
    assert_eq!(scan().total.errors, 1);
    assert_eq!(title(), "named");
    fs::remove_dir(tmp.path().join(name)).unwrap();
    write(tmp.path(), name, r#"{"id":"a","thread_name":"renamed"}"#);
    assert_eq!(scan().total.upserted, 1);
    assert_eq!(title(), "renamed");
    assert_eq!(scan().total.fingerprinted, 0);
}

#[test]
fn checkpointed_wal_database_is_read_without_creating_sidecars() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    drop(opencode_db(tmp.path()));
    let root = tmp.path().join(".local/share/opencode");
    let count = || fs::read_dir(&root).unwrap().count();
    assert_eq!(count(), 1);
    let result = refresh_archive_with_registry(&pool, &registry).unwrap();
    assert_eq!(count(), 1);
    assert_eq!((result.total.errors, result.total.upserted), (0, 1));
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .fingerprinted,
        0
    );
}

#[test]
fn nested_opencode_root_is_not_part_of_the_outer_database_or_storage() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, outer) = isolated(tmp.path());
    let nested = tmp.path().join(".local/share/opencode/other");
    let inner = AgentSessionProviderRegistry::new(nested.clone()).without_environment_overrides();
    let writer = opencode_db(&nested);
    write(
        &nested,
        ".local/share/opencode/storage/session/p/one.json",
        r#"{"id":"one"}"#,
    );
    let first = refresh_archive_with_registry(&pool, &inner).unwrap();
    assert_eq!(first.total.upserted, 2, "{:?}", first.total);
    assert_eq!(
        refresh_archive_with_registry(&pool, &outer)
            .unwrap()
            .missing,
        0
    );
    assert_eq!(
        refresh_archive_with_registry(&pool, &inner)
            .unwrap()
            .total
            .fingerprinted,
        0
    );
    drop(writer);
    fs::remove_file(nested.join(".local/share/opencode/opencode.db")).unwrap();
    assert_eq!(
        refresh_archive_with_registry(&pool, &inner)
            .unwrap()
            .missing,
        1
    );
}
