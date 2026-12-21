use super::*;

fn user(text: &str) -> String {
    json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":text}]}}).to_string()
}

#[test]
fn a_quoted_end_cannot_expose_a_complete_or_unfinished_instruction_body() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    for (id, tail) in [
        (
            "complete",
            "`</INSTRUCTIONS>` 隐藏？\n</INSTRUCTIONS>\n真实请求？",
        ),
        ("broken", "`</INSTRUCTIONS>` 隐藏？"),
        (
            "nested",
            "<INSTRUCTIONS>说明</INSTRUCTIONS>隐藏？\n</INSTRUCTIONS>\n真实请求？",
        ),
    ] {
        let prompt = format!("# AGENTS.md instructions for /fixture\n<INSTRUCTIONS>\n{tail}");
        write(
            tmp.path(),
            &format!(".codex/sessions/{id}.jsonl"),
            &format!("{}\n{}", user(&prompt), user("later")),
        );
    }
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let rows = list_sessions(&pool, Default::default()).unwrap().items;
    assert_eq!(rows.len(), 3);
    for row in rows {
        let expected = if row.session_id == "broken" {
            "later"
        } else {
            "真实请求？"
        };
        assert!(row.title.as_deref() == Some(expected));
    }
}

#[test]
fn a_follow_up_after_a_reversed_tag_question_is_searchable_but_instructions_are_not() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let question = "#399 为什么 </INSTRUCTIONS> 会先于 <INSTRUCTIONS>？请举例。";
    for (id, body) in [
        ("ask", question),
        (
            "closed",
            "#399 为什么 </INSTRUCTIONS> 会先于 <INSTRUCTIONS>？隐藏正文。</INSTRUCTIONS>",
        ),
        (
            "unfinished",
            "#399 为什么 </INSTRUCTIONS> 会先于 <INSTRUCTIONS>隐藏正文？请举例。",
        ),
        (
            "template",
            "<INSTRUCTIONS>隐藏正文？请举例。</INSTRUCTIONS>",
        ),
        ("broken", "<INSTRUCTIONS>隐藏正文？请举例。"),
    ] {
        let prompt = format!("# AGENTS.md instructions for /fixture\n{body}");
        write(
            tmp.path(),
            &format!(".codex/sessions/{id}.jsonl"),
            &format!("{}\n{}", user(&prompt), user("later")),
        );
    }
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let search = |query: &str| {
        list_sessions(
            &pool,
            SessionListRequest {
                query: Some(query.into()),
                ..Default::default()
            },
        )
        .unwrap()
        .items
    };
    assert_eq!(
        [question, "later", "隐藏正文"].map(|q| search(q).len()),
        [1, 4, 0]
    );
    let row = &search("请举例")[0];
    assert!(row.session_id == "ask" && row.title.as_deref() == Some(question));
}

#[test]
fn path_questions_distinguish_tag_order_and_quoted_references() {
    let tmp = tempfile::tempdir().unwrap();
    let (pool, registry) = isolated(tmp.path());
    let questions = [
        "为什么先出现 `</INSTRUCTIONS>` 再出现 <INSTRUCTIONS>？",
        "#399 为什么 </INSTRUCTIONS> 会先于 <INSTRUCTIONS>？",
        "怎样使用 <INSTRUCTIONS>?\n请对照 `</INSTRUCTIONS>`。",
        "请解释 `<INSTRUCTIONS>` 和 `</INSTRUCTIONS>`？",
    ];
    let blocked = [
        "隐藏 </INSTRUCTIONS> 再 <INSTRUCTIONS>？\n正文\n</INSTRUCTIONS>",
        "隐藏 `</INSTRUCTIONS>` 再 <INSTRUCTIONS>正文？",
        "隐藏 </INSTRUCTIONS> 再 <INSTRUCTIONS>？\n  <INSTRUCTIONS>正文",
        "隐藏 `<INSTRUCTIONS>`？\n<INSTRUCTIONS>正文</INSTRUCTIONS>",
    ];
    for (i, text) in questions.into_iter().chain(blocked).enumerate() {
        let prompt = format!("# AGENTS.md instructions for /fixture\n{text}");
        write(
            tmp.path(),
            &format!(".codex/sessions/case-{i}.jsonl"),
            &format!("{}\n{}", user(&prompt), user("later")),
        );
    }
    refresh_archive_with_registry(&pool, &registry).unwrap();
    let hits = |query: &str| {
        list_sessions(
            &pool,
            SessionListRequest {
                query: Some(query.into()),
                ..Default::default()
            },
        )
        .unwrap()
        .items
        .len()
    };
    assert_eq!(questions.map(|q| hits(q.lines().next().unwrap())), [1; 4]);
    assert_eq!(["later", "隐藏", "正文"].map(hits), [4, 0, 0]);
}
