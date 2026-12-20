use super::*;
use std::io::Write;

fn codex_transcript(path: &Path, messages: &[(&str, serde_json::Value)]) {
    let mut file = fs::File::create_new(path).unwrap();
    let header = json!({
        "type": "session_meta", "timestamp": messages[0].0,
        "payload": {"id": path.file_stem().unwrap().to_str().unwrap(), "cwd": "/synthetic"}
    });
    writeln!(file, "{header}").unwrap();
    for (timestamp, payload) in messages {
        let event = json!({"type": "response_item", "timestamp": timestamp, "payload": payload});
        writeln!(file, "{event}").unwrap();
    }
}

pub(super) fn stage(home: &Path, archive: &DbPool, registry: &AgentSessionProviderRegistry) {
    let pi = home.join(".pi/agent/sessions/project");
    let codex = home.join(".codex/sessions/2026");
    fs::create_dir_all(&pi).unwrap();
    fs::create_dir_all(codex.join("11/05")).unwrap();
    let resumed = pi.join("resumed.jsonl");
    let mut transcript = fs::File::create_new(&resumed).unwrap();
    for batch in 1..=28 {
        for (role, text) in [("user", "核对报表"), ("assistant", "已核对")] {
            let event = json!({
                "type": "message", "timestamp": "2026-11-05T12:00:00Z",
                "message": {"role": role, "content": format!("{text}：第 {batch} 批")}
            });
            writeln!(transcript, "{event}").unwrap();
        }
    }
    drop(transcript);
    let prompt = |text: &str| {
        json!({
            "type": "message", "role": "user", "content": [{"type": "input_text", "text": text}]
        })
    };
    codex_transcript(
        &codex.join("11/05/rollout-control.jsonl"),
        &[("2026-11-05T10:00:00Z", prompt("检查月报格式"))],
    );
    let initial = refresh_archive_with_registry(archive, registry)
        .unwrap()
        .total;
    assert_eq!(
        (initial.discovered, initial.upserted, initial.errors),
        (2, 2, 0)
    );

    // 此后只写合成来源。保留旧库，等待验收时首次进入页面触发增量刷新。
    for index in 1..=99 {
        let event = json!({
            "type": "message", "timestamp": "2026-12-15T12:00:00Z",
            "message": {"role": "user", "content": format!("检查十二月报表 {index:02}")}
        });
        fs::write(pi.join(format!("dec-{index:02}.jsonl")), event.to_string()).unwrap();
    }
    fs::create_dir_all(codex.join("12/31")).unwrap();
    codex_transcript(
        &codex.join("12/31/rollout-new-year.jsonl"),
        &[
            (
                "2026-12-31T12:00:00Z",
                prompt("# AGENTS.md instructions\n<INSTRUCTIONS>fixture</INSTRUCTIONS>"),
            ),
            ("2027-01-01T12:00:00Z", prompt("核对跨年报表的 UTC 日期")),
            (
                "2027-01-02T11:00:00Z",
                json!({"type": "function_call_output", "output": "date_utc\n  2027-01-01"}),
            ),
            (
                "2027-01-02T12:00:00Z",
                json!({
                    "type": "message", "role": "assistant",
                    "content": [{"type": "output_text", "text": "报表日期为 2027 年 1 月 1 日。"}]
                }),
            ),
        ],
    );
    let mut transcript = fs::OpenOptions::new().append(true).open(resumed).unwrap();
    for (role, content) in [
        ("user", json!("补查新年第一批")),
        ("assistant", json!([{"type":"toolCall", "name":"read"}])),
        ("toolResult", json!("batch: 1")),
        ("assistant", json!("新年第一批已核对。")),
    ] {
        let event = json!({
            "type": "message", "timestamp": "2027-01-03T12:00:00Z",
            "message": {"role": role, "content": content}
        });
        writeln!(transcript, "{event}").unwrap();
    }
}

#[test]
fn november_cache_refreshes_once_to_resumed_pi_and_new_year_codex() {
    let temp = tempfile::tempdir_in(insights_output_dir().canonicalize().unwrap()).unwrap();
    materialize(temp.path(), Scenario::History);
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(temp.path().join("fixture.json")).unwrap()).unwrap();
    let path = |key: &str| PathBuf::from(manifest[key].as_str().unwrap());
    for key in [
        "profiles",
        "registry",
        "usage_root",
        "archive_db",
        "provider_home",
    ] {
        assert!(path(key).starts_with(temp.path()) && path(key).exists());
    }
    let archive = create_pool(&path("archive_db"), None).unwrap();
    let registry =
        AgentSessionProviderRegistry::new(path("provider_home")).without_environment_overrides();
    let page = |cursor| {
        list_sessions(
            &archive,
            SessionListRequest {
                limit: Some(100),
                cursor,
                ..Default::default()
            },
        )
        .unwrap()
    };
    let cached = page(None);
    assert_eq!(cached.items.len(), 2);
    assert!(cached.next_cursor.is_none());
    assert_eq!(manifest["archive_sessions"], 2);
    assert_eq!(manifest["latest_session_messages"], 56);
    let pi = &cached.items[0];
    let control = &cached.items[1];
    assert_eq!(pi.platform, "pi");
    assert_eq!(control.platform, "codex");
    assert!(
        cached
            .items
            .iter()
            .all(|row| row.updated_at.date_naive().to_string() == "2026-11-05")
    );
    assert_eq!(pi.indexed_counts(), Some((56, 0)));
    assert_eq!(control.indexed_counts(), Some((1, 0)));
    let detail = |id| get_detail_with_registry(&archive, &registry, id, None, None).unwrap();
    let live = detail(&pi.archive_id);
    assert_eq!(
        (live.total_messages, live.page_tool_messages),
        (Some(60), 2)
    );
    assert_eq!(live.page.messages[59].role, "assistant");
    assert!(live.page.messages[59].content.contains("新年第一批"));

    let report = refresh_archive_with_registry(&archive, &registry).unwrap();
    let stats = report.total;
    assert_eq!(
        (stats.discovered, stats.unchanged, stats.errors),
        (102, 1, 0)
    );
    assert_eq!(
        (stats.parsed, stats.upserted, report.missing),
        (101, 101, 0)
    );
    for (agent, sources) in [("pi", 100), ("codex", 2)] {
        let provider = report
            .providers
            .iter()
            .find(|p| p.agent.as_str() == agent)
            .unwrap();
        assert_eq!(provider.counters.discovered, sources);
    }
    let first = page(None);
    assert_eq!(first.items.len(), 100);
    let resumed = &first.items[0];
    assert_eq!(resumed.archive_id, pi.archive_id);
    assert_eq!(resumed.updated_at.to_rfc3339(), "2027-01-03T12:00:00+00:00");
    assert_eq!(resumed.indexed_counts(), Some((60, 2)));
    let task = &first.items[1];
    assert_eq!(task.platform, "codex");
    assert_eq!(task.updated_at.to_rfc3339(), "2027-01-02T12:00:00+00:00");
    assert!(task.title.as_deref() == Some("核对跨年报表的 UTC 日期"));
    assert_eq!(task.indexed_counts(), Some((4, 1)));
    let answer = detail(&task.archive_id);
    assert_eq!(
        (answer.total_messages, answer.page_tool_messages),
        (Some(4), 1)
    );
    assert_eq!(answer.page.messages[2].role, "tool");
    assert_eq!(answer.page.messages[3].role, "assistant");
    assert!(
        answer.page.messages[3]
            .content
            .contains("2027 年 1 月 1 日")
    );
    let last = page(first.next_cursor);
    assert_eq!(last.items.len(), 2);
    assert!(last.next_cursor.is_none());
    assert_eq!(last.items[1].archive_id, control.archive_id);
    assert_eq!(last.items[1].updated_at, control.updated_at);
    assert!(first.items[99].archive_id > last.items[0].archive_id);
    assert_eq!(first.items[99].updated_at, last.items[0].updated_at);
    assert_eq!(
        last.items[0].updated_at.to_rfc3339(),
        "2026-12-15T12:00:00+00:00"
    );
    assert_unchanged(&archive, &registry, 102);
}
