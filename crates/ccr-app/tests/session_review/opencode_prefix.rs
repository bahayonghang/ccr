use super::*;
use ccr_app::sessions::resolve_source_with_registry;
use ccr_store::sessions::providers::scan_covers_source;
use std::path::PathBuf;

fn homes(root: &Path) -> [PathBuf; 2] {
    let canonical = root.canonicalize().unwrap();
    let ordinary = PathBuf::from(canonical.to_str().unwrap().strip_prefix(r"\\?\").unwrap());
    assert!(ordinary.is_absolute() && ordinary != canonical);
    [ordinary, canonical]
}

#[test]
fn mixed_prefix_restore_rejects_unowned_bundle_paths_before_reading() {
    let tmp = tempfile::tempdir().unwrap();
    let [home, alternate] = homes(tmp.path());
    let (pool, registry) = isolated(&home);
    let reader = AgentSessionProviderRegistry::new(alternate).without_environment_overrides();
    let root = home.join(".local/share/opencode");
    let sessions = root.join("storage/session");
    write(&sessions, "p/s.json", r#"{"id":"s"}"#);
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .upserted,
        1
    );
    let id = list_sessions(&pool, Default::default())
        .unwrap()
        .items
        .remove(0)
        .archive_id;
    let restore = || resolve_source_with_registry(&pool, &reader, &id);
    assert!(restore().is_ok());
    let sibling = root
        .with_file_name("opencode-extra")
        .join("storage/session/p/s.json");
    let too_deep = sessions.join("a/b/c/d/e/s.json");
    let wrong = root.join("storage/session-extra/s.json");
    for path in [&sibling, &too_deep, &wrong] {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::copy(sessions.join("p/s.json"), path).unwrap();
    }
    std::os::windows::fs::symlink_dir(sessions.join("p"), sessions.join("link")).unwrap();
    let mut accepted = Vec::new();
    for (reason, path) in [
        ("sibling", sibling),
        ("directory", wrong),
        ("depth", too_deep),
        ("parent", sessions.join("p/../p/s.json")),
        ("link", sessions.join("link/s.json")),
    ] {
        assert!(path.is_file());
        pool.get()
            .unwrap()
            .execute(
                "UPDATE usage_session_archive SET file_path=?1",
                [path.to_str().unwrap()],
            )
            .unwrap();
        if restore().is_ok() {
            accepted.push(reason);
        }
        assert!(
            get_detail_with_registry(&pool, &reader, &id, None, None).is_err(),
            "{reason}"
        );
    }
    assert!(accepted.is_empty(), "{accepted:?}");
}

#[test]
fn bundle_detail_accepts_either_spelling_without_expanding_ownership() {
    for reverse in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let mut roots = homes(tmp.path());
        if reverse {
            roots.reverse();
        }
        let [home, alternate] = roots;
        let (pool, registry) = isolated(&home);
        let reader = AgentSessionProviderRegistry::new(alternate).without_environment_overrides();
        let root = home.join(".local/share/opencode");
        let file = "storage/session/a/b/c/d/s.json";
        write(&root, file, r#"{"id":"s"}"#);
        write(
            &root,
            "storage/message/s/m.json",
            r#"{"id":"m","role":"user","sessionID":"s"}"#,
        );
        let part = "storage/part/m/p.json";
        write(
            &root,
            part,
            r#"{"id":"p","messageID":"m","sessionID":"s","text":"bundle"}"#,
        );
        let scan = |registry| refresh_archive_with_registry(&pool, registry).unwrap();
        assert_eq!(scan(&registry).total.upserted, 1);
        let id = list_sessions(&pool, Default::default())
            .unwrap()
            .items
            .remove(0)
            .archive_id;
        let detail = |registry| get_detail_with_registry(&pool, registry, &id, None, None);
        let original = detail(&registry).unwrap();
        assert!(original.page.messages[0].content == "bundle");
        let (source, _) = resolve_source_with_registry(&pool, &reader, &id).unwrap();
        assert!(!scan_covers_source(&source));
        let restored = detail(&reader).unwrap();
        assert_eq!(restored.archive_id, id);
        assert_eq!(original.page.messages[0].key, restored.page.messages[0].key);
        assert!(restored.page.messages[0].content == "bundle");
        assert!(reader.quick_fingerprint(&source).is_ok());
        write(
            &root,
            part,
            r#"{"id":"p","sessionID":"other","text":"mismatch"}"#,
        );
        assert!(detail(&reader).is_err());
        fs::remove_file(root.join(file)).unwrap();
        assert_eq!(scan(&reader).missing, 0);
        assert_eq!(scan(&registry).missing, 1);
    }
}

#[test]
fn sqlite_detail_accepts_either_spelling_of_the_same_drive_root() {
    for reverse in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let mut roots = homes(tmp.path());
        if reverse {
            roots.reverse();
        }
        let [home, alternate] = roots;
        let (pool, registry) = isolated(&home);
        let reader = AgentSessionProviderRegistry::new(alternate).without_environment_overrides();
        let db = opencode_db(&home);
        db.execute_batch(
            r#"INSERT INTO message VALUES('m','s','{"role":"user"}',1000);
            INSERT INTO part VALUES('p','s','m','{"text":"sqlite"}',1);"#,
        )
        .unwrap();
        let scan = |registry| refresh_archive_with_registry(&pool, registry).unwrap();
        assert_eq!(scan(&registry).total.upserted, 1);
        let id = list_sessions(&pool, Default::default())
            .unwrap()
            .items
            .remove(0)
            .archive_id;
        let detail = |registry| get_detail_with_registry(&pool, registry, &id, None, None);
        let original = detail(&registry).unwrap();
        assert!(original.page.messages[0].content == "sqlite");
        let restored = detail(&reader).unwrap();
        assert_eq!(restored.archive_id, id);
        assert_eq!(original.page.messages[0].key, restored.page.messages[0].key);
        assert!(restored.page.messages[0].content == "sqlite");
        let (source, _) = resolve_source_with_registry(&pool, &reader, &id).unwrap();
        assert!(!scan_covers_source(&source));
        assert!(reader.quick_fingerprint(&source).is_ok());
        for member in ["other", "../s", ""] {
            pool.get()
                .unwrap()
                .execute(
                    "UPDATE usage_session_archive SET source_member_id=?1",
                    [member],
                )
                .unwrap();
            assert!(detail(&reader).is_err());
        }
        pool.get()
            .unwrap()
            .execute("UPDATE usage_session_archive SET source_member_id='s'", [])
            .unwrap();
        drop(db);
        assert!(detail(&reader).unwrap().page.messages[0].content == "sqlite");
        let db = home.join(".local/share/opencode/opencode.db");
        assert!(!db.with_extension("db-wal").exists() && !db.with_extension("db-shm").exists());
        fs::remove_file(db).unwrap();
        assert_eq!(scan(&reader).missing, 0);
        assert_eq!(scan(&registry).missing, 1);
    }
}
