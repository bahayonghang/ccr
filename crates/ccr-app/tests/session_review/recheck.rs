use super::*;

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
