use super::*;
use std::ffi::OsString;

#[cfg(windows)]
fn unrepresentable() -> OsString {
    use std::os::windows::ffi::OsStringExt;
    OsString::from_wide(&[0xd800])
}

#[cfg(unix)]
fn unrepresentable() -> OsString {
    use std::os::unix::ffi::OsStringExt;
    OsString::from_vec(vec![0xff])
}

#[test]
fn detail_does_not_cross_roots_with_the_same_lossy_spelling() {
    let tmp = tempfile::tempdir().unwrap();
    let good = tmp.path().join("\u{fffd}");
    let bad = tmp.path().join(unrepresentable());
    let (pool, _) = isolated(tmp.path());
    let file = ".pi/agent/sessions/p/sample.jsonl";
    write(&good, file, r#"{"role":"user","content":"visible"}"#);
    write(&bad, file, r#"{"role":"user","content":"other"}"#);
    let registry = AgentSessionProviderRegistry::new(good).without_environment_overrides();
    let other = AgentSessionProviderRegistry::new(bad).without_environment_overrides();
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
    let detail = |registry| get_detail_with_registry(&pool, registry, &id, None, None);
    assert!(detail(&registry).unwrap().page.messages[0].content == "visible");
    assert!(detail(&other).is_err());
    let mut source = registry
        .discover(AgentSessionAgentId::Pi)
        .unwrap()
        .remove(0);
    source.physical_path = source.root.join(unrepresentable()).join("sample.jsonl");
    fs::create_dir_all(source.physical_path.parent().unwrap()).unwrap();
    fs::write(
        &source.physical_path,
        r#"{"role":"user","content":"other"}"#,
    )
    .unwrap();
    assert!(registry.read_message_page(&source, None, 10).is_err());
    assert!(registry.container_fingerprint(&source).is_err());
}

#[test]
fn unrepresentable_root_cannot_claim_a_cached_sqlite_listing() {
    let tmp = tempfile::tempdir().unwrap();
    let good = tmp.path().join("\u{fffd}");
    let bad = tmp.path().join(unrepresentable());
    let (pool, _) = isolated(tmp.path());
    let registry = AgentSessionProviderRegistry::new(good.clone()).without_environment_overrides();
    let other = AgentSessionProviderRegistry::new(bad.clone()).without_environment_overrides();
    drop(opencode_db(&good));
    let scan = |registry| refresh_archive_with_registry(&pool, registry).unwrap();
    assert_eq!(scan(&registry).total.upserted, 1);
    let id = list_sessions(&pool, Default::default())
        .unwrap()
        .items
        .remove(0)
        .archive_id;
    fs::rename(&good, &bad).unwrap();
    let failed = scan(&other);
    assert_eq!(
        (
            failed.total.discovered,
            failed.total.unchanged,
            failed.missing
        ),
        (0, 0, 0)
    );
    assert!(failed.total.errors > 0);
    assert!(get_detail_with_registry(&pool, &other, &id, None, None).is_err());
    fs::rename(bad, good).unwrap();
    assert_eq!(scan(&registry).total.unchanged, 1);
    assert!(get_detail_with_registry(&pool, &registry, &id, None, None).is_ok());
}

#[test]
fn lossy_path_cannot_replace_history_or_hide_a_readable_sibling() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let dir = tmp.path().join(".pi/agent/sessions/p");
    let good = dir.join("\u{fffd}.jsonl");
    let bad = dir.join(unrepresentable()).with_extension("jsonl");
    assert!(bad.to_str().is_none() && bad.to_string_lossy() == good.to_str().unwrap());
    let original = r#"{"role":"user","content":"original"}"#;
    write(&dir, "\u{fffd}.jsonl", original);
    let scan = || refresh_archive_with_registry(&pool, &registry).unwrap();
    let list = || list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(scan().total.upserted, 1);
    let id = list().remove(0).archive_id;
    let detail = || get_detail_with_registry(&pool, &registry, &id, None, None);
    assert!(detail().unwrap().page.messages[0].content == "original");

    write(&dir, "gone.jsonl", original);
    assert_eq!(scan().total.upserted, 1);
    fs::remove_file(dir.join("gone.jsonl")).unwrap();
    let backup = tmp.path().join("preserved");
    fs::rename(&good, &backup).unwrap();
    fs::write(&bad, r#"{"role":"user","content":"not the original"}"#).unwrap();
    write(
        &dir,
        "sibling.jsonl",
        r#"{"role":"user","content":"sibling"}"#,
    );
    let partial = scan();
    let rows = list();
    assert_eq!(rows.len(), 3);
    assert!(
        rows.iter()
            .any(|row| row.session_id == "gone" && row.source_state.as_str() == "missing")
    );
    let history = rows.iter().find(|row| row.archive_id == id).unwrap();
    assert!(history.title.as_deref() == Some("original"));
    assert_eq!(history.source_state.as_str(), "live");
    assert!(detail().is_err());
    let sibling = rows.iter().find(|row| row.session_id == "sibling").unwrap();
    assert!(
        get_detail_with_registry(&pool, &registry, &sibling.archive_id, None, None)
            .unwrap()
            .page
            .messages[0]
            .content
            == "sibling"
    );

    assert_eq!(
        (
            partial.total.errors,
            partial.total.discovered,
            partial.total.upserted,
            partial.missing
        ),
        (1, 1, 1, 1)
    );
    fs::rename(backup, &good).unwrap();
    let retry = scan().total;
    assert_eq!((retry.errors, retry.discovered, retry.unchanged), (1, 2, 2));
    assert!(detail().unwrap().page.messages[0].content == "original");
    fs::rename(bad, dir.join("distinct.jsonl")).unwrap();
    let recovered = scan().total;
    assert_eq!(
        (recovered.errors, recovered.upserted, recovered.unchanged),
        (0, 1, 2)
    );
    assert_eq!(list().len(), 4);
    assert_eq!(scan().total.unchanged, 3);
}
