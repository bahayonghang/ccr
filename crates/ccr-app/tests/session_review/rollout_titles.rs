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
fn ignored_header_strings_still_require_valid_utf8_before_name_lookup() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let codex = tmp.path().join(".codex");
    write(
        &codex,
        "session_index.jsonl",
        r#"{"id":"thread","thread_name":"confirmed"}"#,
    );
    fs::create_dir_all(codex.join("sessions")).unwrap();
    for (id, field, bytes) in [
        ("bad", "message", b"\xff".as_slice()),
        ("broken", "session", b"\xe4\xb8"),
        ("unrelated", "extra", b"\xc0\x80"),
        ("good", "message", "跨界".as_bytes()),
    ] {
        let mut header =
            format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"thread\"}},\"{field}\":\"")
                .into_bytes();
        header.resize(8191, b'x');
        header.extend_from_slice(bytes);
        header.extend_from_slice(b"\"}\n");
        header.extend_from_slice(user("request").as_bytes());
        fs::write(codex.join(format!("sessions/{id}.jsonl")), header).unwrap();
    }
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .upserted,
        4
    );
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    for row in rows {
        let valid = row.session_id == "good";
        assert_eq!(row.title.as_deref() == Some("confirmed"), valid);
        assert_eq!(row.source_fidelity == "full", valid);
        let detail =
            get_detail_with_registry(&pool, &registry, &row.archive_id, None, None).unwrap();
        assert!(detail.page.messages.len() == 1 && detail.page.messages[0].content == "request");
    }
    assert_eq!(hits(&pool, "request"), 3);
}

#[test]
fn rollout_ignores_unrelated_fields_but_checks_nested_private_markers() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    for (file, extras) in [
        ("string", json!({"message":"extra","session":"extra"})),
        (
            "fields",
            json!({"message":{"id":42,"payload":"extra"},"session":{"other":"x".repeat(1024*1024)}}),
        ),
        (
            "private",
            json!({"message":{"payload":{"role":"analysis"}},"session":"extra"}),
        ),
        (
            "hidden",
            json!({"message":"extra","session":{"type":"credentials"}}),
        ),
    ] {
        let mut header = extras;
        header["type"] = json!("session_meta");
        header["payload"] = json!({"id":"thread"});
        write(
            tmp.path(),
            &format!(".codex/sessions/{file}.jsonl"),
            &format!("{header}\n{}", user("request")),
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
        4
    );
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(
        ["string", "fields", "private", "hidden"].map(|id| rows
            .iter()
            .find(|row| row.session_id == id)
            .unwrap()
            .title
            .as_deref()
            == Some("confirmed")),
        [true, true, false, false]
    );
}

#[test]
fn rollout_identity_requires_objects_even_when_an_array_matches_field_order() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    for (file, header) in [
        (
            "root",
            json!(["session_meta", null, {"id":"thread"}, null, null]),
        ),
        (
            "payload",
            json!({"type":"session_meta","payload":[null,null,"thread",null]}),
        ),
        (
            "visible",
            json!({"type":"session_meta","payload":{"id":"thread"}}),
        ),
    ] {
        write(
            tmp.path(),
            &format!(".codex/sessions/{file}.jsonl"),
            &format!("\n  {header}\n{}", user("request")),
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
        ["root", "payload", "visible"].map(|id| rows
            .iter()
            .find(|row| row.session_id == id)
            .unwrap()
            .title
            .as_deref()
            == Some("confirmed")),
        [false, false, true]
    );
    assert_eq!(hits(&pool, "request"), 2);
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
fn inline_tag_in_follow_up_does_not_hide_a_path_question() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    for (id, tail) in [
        ("reference", "请解释 `<INSTRUCTIONS>` 的含义。"),
        ("literal", "怎么使用 <INSTRUCTIONS>？"),
        ("block", "  <INSTRUCTIONS>？\n正文\n</INSTRUCTIONS>"),
        ("unfinished", "  <INSTRUCTIONS>?"),
        (
            "closed",
            "怎么使用 <INSTRUCTIONS>？\nhidden\n</INSTRUCTIONS>",
        ),
        (
            "template",
            "请解释 `<INSTRUCTIONS>`\n<INSTRUCTIONS>hidden</INSTRUCTIONS>",
        ),
        ("partial", "请解释 `<INSTRUCTIONS>` 及 <INSTRUCTIONS>hidden"),
    ] {
        let text = format!("# AGENTS.md instructions for /repo\n#399 为什么失败？\n{tail}");
        write(
            tmp.path(),
            &format!(".codex/sessions/{id}.jsonl"),
            &format!("{}\n{}", user(&text), user("later")),
        );
    }
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .upserted,
        7
    );
    assert_eq!(
        ["#399 为什么失败？", "later", "hidden"].map(|q| hits(&pool, q)),
        [2, 5, 0]
    );
}

#[test]
fn question_after_a_standalone_path_header_does_not_expose_instructions() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let header = "# AGENTS.md instructions for /hidden-root";
    for (id, tail) in [
        ("ask", "下一行问题？"),
        ("issue", "\n#399 为什么失败？"),
        ("tag", "怎么使用 `<INSTRUCTIONS>`？"),
        ("literal", "怎么使用 <INSTRUCTIONS>？"),
        ("truncated", "隐藏问题？ <INSTRUCTIONS>隐藏片段"),
        ("heading", "## 隐藏标题？"),
        ("later", "隐藏问题？\n  <INSTRUCTIONS>隐藏片段"),
        ("inline", "隐藏问题？ <INSTRUCTIONS>隐藏片段</INSTRUCTIONS>"),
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
        11
    );
    assert_eq!(
        [
            "下一行问题",
            "#399 为什么失败？",
            "怎么使用 `<INSTRUCTIONS>`？",
            "怎么使用 <INSTRUCTIONS>？",
            "hidden-root",
            "隐藏"
        ]
        .map(|q| hits(&pool, q)),
        [1, 1, 1, 1, 0, 0]
    );
}

#[test]
fn clipped_question_at_a_word_boundary_stays_searchable() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let prefix = format!("# AGENTS.md instructions for {}", "r".repeat(90));
    write(
        tmp.path(),
        ".codex/sessions/boundary.jsonl",
        &user(&format!("{prefix} why?")),
    );
    write(tmp.path(), ".codex/sessions/template.jsonl", &user(&prefix));
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .upserted,
        2
    );
    let title = format!("# AGENTS.md instructions for {}…?", "r".repeat(89));
    assert_eq!(hits(&pool, &title), 1);
    assert_eq!(hits(&pool, "instructions for"), 1);
    assert_eq!(
        refresh_archive_with_registry(&pool, &registry)
            .unwrap()
            .total
            .parsed,
        0
    );
    assert_eq!(hits(&pool, &title), 1);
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
