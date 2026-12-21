use super::{selected_visibility::archived, *};

const PI: &str = ".pi/agent/sessions/p/events.jsonl";

#[test]
fn kimi_prompt_and_parts_respect_the_visible_speaker_before_inferring_a_role() {
    let detail = archived(
        ".kimi/sessions/p/wire.jsonl",
        r#"{"type":"turn.prompt","input":{"content":[{"role":"assistant","text":"answer"}]}}
{"message":{"type":"TurnBegin","payload":{"user_input":{"content":{"role":"observer","text":"note"}}}}}
{"message":{"type":"ContentPart","payload":{"type":"text","role":"user","text":"first","timestamp":10}}}
{"type":"context.append_loop_event","event":{"type":"content.part","role":"system","part":{"type":"text","text":"notice"}}}
{"type":"turn.steer","input":[{"role":"assistant","text":"reply"},"later"]}"#,
        "first",
        10,
    );
    let messages = detail.page.messages;
    assert_eq!(
        messages.iter().map(|m| m.role.as_str()).collect::<Vec<_>>(),
        ["assistant", "observer", "user", "system", "user"]
    );
    assert!(messages.iter().map(|m| m.content.as_str()).eq([
        "answer",
        "note",
        "first",
        "notice",
        "reply\nlater"
    ]));
}

#[test]
fn transparent_content_uses_only_speakers_that_contribute_prose() {
    let detail = archived(
        PI,
        r#"{"type":"user","content":{"content":[{"type":"message","role":"assistant","content":"answer"},{"role":"user","text":"  "},{"role":"user","type":"analysis","text":"excluded"}]}}
{"type":"assistant","timestamp":10,"content":{"content":{"role":"user","text":"first"}}}
{"type":"assistant","content":{"content":[{"role":"user","text":"another"},{"content":[{"role":"system","text":"notice"}]}]}}
{"type":"user","content":"later"}"#,
        "first",
        10,
    );
    let messages = detail.page.messages;
    assert_eq!(
        messages.iter().map(|m| m.role.as_str()).collect::<Vec<_>>(),
        ["assistant", "user", "assistant", "user"]
    );
    assert!(messages.iter().map(|m| m.content.as_str()).eq([
        "answer\n  ",
        "first",
        "another\nnotice",
        "later"
    ]));
}

#[test]
fn mixed_assistant_keeps_one_ordinal_and_the_users_first_request() {
    for outer in [json!({"type":"assistant"}), json!({"role":"assistant"})] {
        let mut mixed = outer;
        mixed["timestamp"] = json!(10);
        mixed["content"] = json!(["excluded-note",
            {"type":"reasoning","role":"user","text":"excluded-private"},
            {"type":"tool_result","name":"read","text":"excluded-output"},
            {"role":"user","content":"first"}, {"role":"assistant","text":"reply"}]);
        let detail = archived(
            PI,
            &format!("{mixed}\n{}", r#"{"role":"user","content":"later"}"#),
            "first",
            10,
        );
        assert_eq!(
            (detail.total_messages, detail.page_tool_messages),
            (Some(2), 1)
        );
        let m = &detail.page.messages[0];
        assert_eq!(
            (m.ordinal, m.role.as_str(), m.tool_name.as_deref()),
            (0, "assistant", Some("read"))
        );
        assert!(
            m.segments()
                == [
                    ("excluded-note", false),
                    ("excluded-output", true),
                    ("first\nreply", false)
                ]
        );
        assert!(
            serde_json::to_value(m)
                .unwrap()
                .get("request_title")
                .is_none()
        );
    }
}
