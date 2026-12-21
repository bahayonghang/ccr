use super::*;

fn hits(pool: &DbPool, query: &str) -> usize {
    list_sessions(
        pool,
        SessionListRequest {
            query: Some(query.into()),
            ..Default::default()
        },
    )
    .unwrap()
    .items
    .len()
}

fn user(text: &str) -> String {
    json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":text}]}}).to_string()
}

#[test]
fn large_rollout_header_uses_its_exact_visible_id_not_a_cutoff_prefix() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let padding = "x".repeat(1024 * 1024);
    let meta = json!({"type":"session_meta","payload":{"base_instructions":{"text":padding},"id":"thread"}});
    let mut hidden = meta.clone();
    hidden["role"] = json!("analysis");
    let fake = json!({"type":"session_meta","payload":{"id":"thread"}}).to_string();
    let cut = format!("{fake}{}invalid", " ".repeat(1024 * 1024 - fake.len()));
    for (id, header) in [
        ("large", meta.to_string()),
        ("private", hidden.to_string()),
        ("cut", cut),
    ] {
        write(
            tmp.path(),
            &format!(".codex/sessions/{id}.jsonl"),
            &format!("\n{header}\n{}", user("request")),
        );
    }
    write(
        tmp.path(),
        ".codex/session_index.jsonl",
        r#"{"id":"thread","thread_name":"confirmed"}"#,
    );
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .upserted,
        3
    );
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(
        ["large", "private", "cut"].map(|id| rows
            .iter()
            .find(|r| r.session_id == id)
            .unwrap()
            .title
            .as_deref()
            == Some("confirmed")),
        [true, false, false]
    );
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .fingerprinted,
        0
    );
}

#[test]
fn pending_name_index_cannot_freeze_an_archive_fallback_over_an_appended_request() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let file = ".codex/sessions/rollout.jsonl";
    let index = ".codex/session_index.jsonl";
    let original = format!(
        "{}\n{}",
        json!({"type":"session_meta","payload":{"id":"thread"}}),
        user("# AGENTS.md instructions")
    );
    write(tmp.path(), file, &original);
    let scan = || {
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
    };
    assert_eq!(scan().upserted, 1);
    let row = list_sessions(&pool, Default::default())
        .unwrap()
        .items
        .remove(0);
    let fallback = row.title.unwrap();
    assert!(fallback.starts_with('#') && fallback.len() == 11);
    write(tmp.path(), index, "{");
    write(
        tmp.path(),
        file,
        &format!("{original}\n{}", user("new request")),
    );
    let pending = scan();
    assert_eq!((pending.errors, pending.upserted), (1, 1));
    assert_eq!(
        ["new request", fallback.as_str()].map(|q| hits(&pool, q)),
        [1, 0]
    );
    assert_eq!(scan().parsed, 0);
    write(
        tmp.path(),
        index,
        r#"{"id":"thread","thread_name":"restored title"}"#,
    );
    assert_eq!(scan().errors, 0);
    let restored = list_sessions(&pool, Default::default())
        .unwrap()
        .items
        .remove(0);
    assert!(
        row.archive_id == restored.archive_id
            && restored.title.as_deref() == Some("restored title")
    );
    assert_eq!(scan().parsed, 0);
}

#[test]
fn question_after_a_standalone_path_header_does_not_expose_instructions() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let header = "# AGENTS.md instructions for /hidden-root";
    for (id, tail) in [
        ("ask", "下一行问题？"),
        ("setup", "<INSTRUCTIONS>隐藏问题？</INSTRUCTIONS>"),
        ("broken", "<INSTRUCTIONS>隐藏问题？"),
        ("ambiguous", "隐藏片段"),
    ] {
        write(
            tmp.path(),
            &format!(".codex/sessions/{id}.jsonl"),
            &user(&format!("{header}\n{tail}")),
        );
    }
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .upserted,
        4
    );
    assert_eq!(
        ["下一行问题", "hidden-root", "隐藏"].map(|q| hits(&pool, q)),
        [1, 0, 0]
    );
}

#[test]
fn long_path_question_survives_bounded_title_projection_and_repeated_search() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let prefix = "# AGENTS.md instructions for /repo 怎么确认";
    let question = format!("{prefix}{}？再说明", "范围".repeat(90));
    let setup = format!("{question}\n<INSTRUCTIONS>hidden?</INSTRUCTIONS>");
    write(
        tmp.path(),
        ".codex/sessions/long.jsonl",
        &format!("{}\n{}", user(&question), user("later")),
    );
    write(tmp.path(), ".codex/sessions/setup.jsonl", &user(&setup));
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .upserted,
        2
    );
    assert_eq!(hits(&pool, prefix), 1);
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    let row = rows.iter().find(|r| r.session_id == "long").unwrap();
    let title = row.title.as_deref().unwrap();
    assert!(title.starts_with(prefix) && title.chars().count() <= 120);
    assert_eq!(hits(&pool, title), 1);
    assert_eq!(hits(&pool, "hidden"), 0);
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .parsed,
        0
    );
    assert_eq!(hits(&pool, title), 1);
}
