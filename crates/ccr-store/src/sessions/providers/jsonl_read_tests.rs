#![allow(clippy::unwrap_used)]

use super::*;
use std::{cell::RefCell, io};

type ReadAction = Box<dyn FnMut() -> io::Result<()>>;
thread_local! {
    static ON_READ: RefCell<Option<ReadAction>> = const { RefCell::new(None) };
}

// 保留真实文件和缓冲边界，只在当前测试线程的下一次底层读取前注入动作。
pub(super) struct Input<R>(pub(super) R);

impl<R: Read> Read for Input<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        ON_READ.with_borrow_mut(|action| {
            if let Some(action) = action {
                action()?;
            }
            self.0.read(buf)
        })
    }
}

#[test]
fn codex_append_after_event_probe_never_counts_a_mirror_twice() {
    use std::io::Write;
    let tmp = tempfile::tempdir().unwrap();
    let registry =
        AgentSessionProviderRegistry::new(tmp.path().into()).without_environment_overrides();
    let dir = tmp.path().join(".codex/sessions");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("rollout.jsonl");
    fs::write(
        &path,
        r#"{"role":"system","content":"notice"}
{"type":"event_msg","payload":{"type":"user_message","message":"request"}}
{"type":"event_msg","payload":{"type":"agent_message","message":"answer"}}
{"type":"response_item","payload":{"type":"function_call_output","output":"result"}}
"#,
    )
    .unwrap();
    let source = registry
        .discover(AgentSessionAgentId::Codex)
        .unwrap()
        .remove(0);
    let mut writer = fs::OpenOptions::new().append(true).open(&path).unwrap();
    // 让第二次读仍然落在初始文件范围内。
    writer.write_all(&vec![b' '; 64 * 1024]).unwrap();
    writer.write_all(b"\n").unwrap();
    let mut calls = 0;
    // 第一缓冲区已投影完，旧实现的独立事件探测已读到 EOF，此时原句柄尚未再次读取。
    ON_READ.set(Some(Box::new(move || {
        calls += 1;
        if calls == 2 {
            writer.write_all(br#"{"type":"response_item","payload":{"type":"message","role":"user","content":"request"}}
{"type":"response_item","payload":{"type":"message","role":"assistant","content":"answer"}}
"#)?;
        }
        Ok(())
    })));
    let first = registry.read_message_page(&source, None, 10).unwrap();
    ON_READ.take();
    let current = registry.read_message_page(&source, None, 2).unwrap();
    assert_eq!(current.next_before, Some(2));
    let earlier = registry
        .read_message_page(&source, current.next_before, 2)
        .unwrap();
    fn projection(page: &AgentSessionMessagePage) -> Vec<(u32, &str)> {
        page.messages
            .iter()
            .map(|m| (m.ordinal, m.content.as_str()))
            .collect()
    }
    assert_eq!(projection(&earlier), [(0, "notice"), (1, "result")]);
    assert_eq!(projection(&current), [(2, "request"), (3, "answer")]);
    assert_eq!(first.fidelity, AgentSessionFidelity::Full);
    assert_eq!(
        projection(&first),
        [(0, "notice"), (1, "request"), (2, "answer"), (3, "result")]
    );

    let shrink = fs::OpenOptions::new().write(true).open(&path).unwrap();
    ON_READ.set(Some(Box::new(move || shrink.set_len(0))));
    let truncated = registry.read_message_page(&source, None, 1);
    ON_READ.take();
    assert!(
        matches!(truncated, Err(CcrError::IoError(e)) if e.kind() == io::ErrorKind::UnexpectedEof)
    );
}

#[test]
fn codex_earlier_page_needs_the_tail_only_while_events_can_change_it() {
    let tmp = tempfile::tempdir().unwrap();
    let registry =
        AgentSessionProviderRegistry::new(tmp.path().into()).without_environment_overrides();
    let dir = tmp.path().join(".codex/sessions");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("rollout.jsonl");
    let event = r#"{"type":"event_msg","payload":{"type":"user_message","message":"question"}}"#;
    let notice = r#"{"role":"system","content":"notice"}"#;
    let answer = r#"{"role":"assistant","content":"answer"}"#;
    // 让游标前的候选都留在首个缓冲区，后续读取遇到持续故障。
    let tail = " ".repeat(64 * 1024);
    for (prefix, decided) in [
        (format!("{event}\n{notice}"), false),
        (format!("{event}\n{notice}\n{answer}"), true),
        (notice.to_owned(), true),
    ] {
        fs::write(&path, format!("{prefix}\n{tail}")).unwrap();
        let source = registry
            .discover(AgentSessionAgentId::Codex)
            .unwrap()
            .remove(0);
        let mut calls = 0;
        ON_READ.set(Some(Box::new(move || {
            calls += 1;
            assert!(calls <= 2, "retried a failed read without progress");
            if calls == 1 {
                Ok(())
            } else {
                Err(io::ErrorKind::Other.into())
            }
        })));
        let result = registry.read_message_page(&source, Some(1), 1);
        ON_READ.take();
        if decided {
            let page = result.unwrap();
            assert_eq!(page.messages[0].content, "notice");
            assert_eq!(page.next_before, None);
        } else {
            assert!(matches!(result, Err(CcrError::IoError(_))));
        }
    }
}

#[test]
fn summary_fidelity_and_title_come_from_the_consumed_jsonl_stream() {
    let tmp = tempfile::tempdir().unwrap();
    let registry =
        AgentSessionProviderRegistry::new(tmp.path().into()).without_environment_overrides();
    for (agent, file) in [
        (
            AgentSessionAgentId::Grok,
            ".grok/sessions/demo/chat_history.jsonl",
        ),
        (AgentSessionAgentId::Pi, ".pi/agent/sessions/p/log.jsonl"),
        (AgentSessionAgentId::Kimi, ".kimi/sessions/p/wire.jsonl"),
    ] {
        let path = tmp.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        if agent == AgentSessionAgentId::Grok {
            fs::write(path.with_file_name("summary.json"), "{}").unwrap();
        }
        let line = br#"{"role":"user","content":"request","timestamp":10}
"#;
        fs::write(&path, line).unwrap();
        let source = registry.discover(agent).unwrap().remove(0);
        // 微型夹具两次读取就到 EOF，之后任何复读都遇到持续 I/O 故障。
        let mut calls = 0;
        ON_READ.set(Some(Box::new(move || {
            calls += 1;
            if calls > 2 {
                Err(io::ErrorKind::Other.into())
            } else {
                Ok(())
            }
        })));
        let summary = registry.parse_summary(&source);
        ON_READ.take();
        let summary = summary.unwrap();
        assert_eq!(summary.fidelity, AgentSessionFidelity::Full);
        assert!(summary.counts_verified && summary.message_count == 1);
        assert_eq!(summary.title.as_deref(), Some("request"));
        assert_eq!(summary.updated_at.timestamp(), 10);

        fs::write(&path, [line.as_slice(), b"\xff\n{\n"].concat()).unwrap();
        let partial = registry.parse_summary(&source).unwrap();
        assert_eq!(partial.fidelity, AgentSessionFidelity::Partial);
        assert!(!partial.counts_verified && partial.message_count == 1);
        for kind in [
            io::ErrorKind::InvalidData,
            io::ErrorKind::Interrupted,
            io::ErrorKind::Other,
        ] {
            let mut calls = 0;
            ON_READ.set(Some(Box::new(move || {
                calls += 1;
                assert!(calls <= 2);
                if calls == 1 { Ok(()) } else { Err(kind.into()) }
            })));
            let failed = registry.parse_summary(&source);
            ON_READ.take();
            assert!(matches!(failed, Err(CcrError::IoError(_))));
        }
    }
}

#[test]
fn persistent_jsonl_read_failure_is_not_eof_or_a_recoverable_line() {
    let tmp = tempfile::tempdir().unwrap();
    let registry =
        AgentSessionProviderRegistry::new(tmp.path().into()).without_environment_overrides();
    let dir = tmp.path().join(".codex/sessions");
    fs::create_dir_all(&dir).unwrap();
    let mut line = b"{\"conversationId\":\"a\",\"role\":\"user\",\"content\":\"ok\"}\n".to_vec();
    line.resize(64 * 1024, b' ');
    fs::write(dir.join("rollout.jsonl"), &line).unwrap();
    let home = tmp.path().join(".gemini/antigravity");
    fs::create_dir_all(home.join("conversations")).unwrap();
    fs::write(home.join("conversations/a.pb"), "fixture").unwrap();
    fs::write(home.join("history.jsonl"), line).unwrap();
    for agent in [AgentSessionAgentId::Codex, AgentSessionAgentId::Antigravity] {
        let source = registry.discover(agent).unwrap().remove(0);
        for kind in [
            io::ErrorKind::Other,
            io::ErrorKind::InvalidData,
            io::ErrorKind::Interrupted,
        ] {
            let mut calls = 0;
            ON_READ.set(Some(Box::new(move || {
                calls += 1;
                assert!(calls <= 2, "retried a failed read without progress");
                if calls == 1 { Ok(()) } else { Err(kind.into()) }
            })));
            let result = registry.read_message_page(&source, None, 1);
            ON_READ.take();
            assert!(matches!(result, Err(CcrError::IoError(_))));
        }
    }
}
