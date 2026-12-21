use super::*;
use crate::locales::Language;
use ccr_app::sessions::{self, SessionListRequest};
use ccr_db::database::{DbPool, create_pool, migrations::run_all_migrations};
use ccr_store::sessions::AgentSessionProviderRegistry;
use std::path::Path;

#[path = "output_boundaries.rs"]
mod output_boundaries;

fn index(root: &Path) -> DbPool {
    let pool = create_pool(&root.join("archive.db"), None).unwrap();
    run_all_migrations(&pool.get().unwrap(), root).unwrap();
    let registry =
        AgentSessionProviderRegistry::new(root.join("home")).without_environment_overrides();
    sessions::refresh::refresh_archive_with_registry(&pool, &registry).unwrap();
    pool
}

async fn open_counts(
    cx: &mut TestAppContext,
    services: Services,
    row: AgentSessionArchiveRow,
) -> (AnyWindowHandle, Entity<InsightsView>) {
    let (handle, view) = open_view(cx, services, 1280., 800.);
    let id = SharedString::from(format!("insights-row:{}", row.archive_id));
    view.update(cx, |this, cx| {
        inject(this, vec![row], vec![], None);
        cx.notify();
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        view.read(cx).session_detail().is_some()
    })
    .await;
    (handle, view)
}

#[gpui_kit::test]
async fn mixed_fences_and_results_share_one_block_budget(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let dir = root.path().join("home/.claude/projects/demo");
    std::fs::create_dir_all(&dir).unwrap();
    let prose = "before\n```\ncode\n```\n".repeat(128);
    let message = serde_json::json!({"role":"assistant","content":[
        {"type":"text","text":prose},
        {"type":"tool_result","content":"  输出"},
        {"type":"text","text":"after"},
        {"type":"tool_result","content":"end"}
    ]});
    std::fs::write(dir.join("f.jsonl"), message.to_string()).unwrap();
    let pool = index(root.path());
    let row = sessions::list_sessions(&pool, Default::default())
        .unwrap()
        .items
        .remove(0);
    let (handle, view) = open_counts(cx, empty_services(&owner, root.path()), row).await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let m = &view.read(cx).detail.messages[0];
        assert_eq!(m.displayed_blocks(true).len(), 256);
        assert_eq!(m.line_count, 2);
        assert_eq!(m.size_label.as_ref(), "12 B");
        assert!(displayed_text(m, true) == format!("{prose}\n  输出\nafter\nend"));
        assert!(!m.displayed_blocks(true).last().unwrap().mono);
        assert!(!displayed_text(m, false).contains("输出"));
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn embedded_output_folds_without_hiding_request_or_error(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let dir = root.path().join("home/.claude/projects/demo");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("s.jsonl"), r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","content":"body-marker","is_error":true},{"type":"text","text":"request-marker"}]}}"#).unwrap();
    let pool = index(root.path());
    let row = sessions::list_sessions(&pool, Default::default())
        .unwrap()
        .items
        .remove(0);
    let (handle, view) = open_counts(cx, empty_services(&owner, root.path()), row).await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let m = &view.read(cx).detail.messages[0];
        assert!(displayed_text(m, false) == "request-marker");
        assert!(window.find(("session-message-error", 0_usize)).visible());
        assert_eq!(
            window.find("session-message-toggle:0").expanded(),
            Some(false)
        );
        window.click("session-message-toggle:0", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("session-message-toggle:0").expanded(),
            Some(true)
        );
        let m = &view.read(cx).detail.messages[0];
        assert!(displayed_text(m, true).contains("body-marker"));
        assert_eq!(displayed_text(m, true), "body-marker\nrequest-marker");
        assert_eq!(
            window.find("session-message-toggle:0").label(),
            Some("Collapse output, 1 line, 11 B")
        );
        assert_snapshots_exclude_body(
            window,
            &["body-marker", "request-marker"],
            "embedded result",
        );
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

fn assert_counts(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<InsightsView>,
    expected: [(&str, &str); 2],
) {
    for (language, (summary, detail)) in [Language::English, Language::Chinese]
        .into_iter()
        .zip(expected)
    {
        cx.update_window(handle, |_, window, cx| {
            cx.set_global(language);
            view.update(cx, |_, cx| cx.notify());
            window.render_frame(cx);
            let id = view.read(cx).opened_session().unwrap();
            let row = window.find(SharedString::from(format!("insights-row:{id}")));
            let meta = window.find(SharedString::from(format!("session-row-meta:{id}")));
            let counts = window.find("session-detail-counts");
            assert!(meta.visible() && counts.visible());
            assert_eq!(row.role(), Some(gpui_kit::Role::ListBoxOption));
            assert_eq!(counts.role(), Some(gpui_kit::Role::Status));
            assert_eq!(counts.label(), Some(detail));
            assert!(
                row.label()
                    .is_some_and(|label| label.contains(&format!(" · {summary} · ")))
            );
            assert_snapshots_exclude_body(window, &["body-marker"], "session counts");
        })
        .unwrap();
    }
}

#[gpui_kit::test]
async fn workbench_fallback_does_not_announce_unverified_zeros(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let dir = root.path().join("home/.pi/agent/sessions/fixture");
    std::fs::create_dir_all(&dir).unwrap();
    // 可恢复会话头，但没有可展示的消息；完全损坏的文件不会生成摘要。
    std::fs::write(
        dir.join("s.jsonl"),
        "{\"type\":\"session\",\"id\":\"s\",\"version\":3}\n{\n",
    )
    .unwrap();
    let pool = index(root.path());
    let row = sessions::list_sessions(&pool, SessionListRequest::default())
        .unwrap()
        .items
        .remove(0);
    assert_eq!(row.source_fidelity, "partial");
    assert_eq!(row.indexed_counts(), None);
    let id = SharedString::from(format!("insights-row:{}", row.archive_id));
    let (handle, view) = open_view(cx, empty_services(&owner, root.path()), 1280., 800.);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("insights-sessions", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .find(id.clone())
                .label()
                .is_some_and(|s| s.contains(" — live / partial"))
        );
        window.click(id, cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .find("insights-status")
                .label()
                .is_some_and(|s| s.ends_with("Message count unavailable"))
        );
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn legacy_partial_and_locked_counts_do_not_claim_false_totals(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let home = root.path().join("home");
    let pi = home.join(".pi/agent/sessions/fixture");
    let locked = home.join(".gemini/antigravity-cli/conversations");
    std::fs::create_dir_all(&pi).unwrap();
    std::fs::create_dir_all(&locked).unwrap();
    std::fs::write(locked.join("locked.pb"), b"fixture").unwrap();
    std::fs::write(
        pi.join("partial.jsonl"),
        "{\"role\":\"toolResult\",\"content\":\"body-marker\"}\n{\n",
    )
    .unwrap();
    std::fs::write(
        pi.join("legacy.jsonl"),
        "{\"role\":\"assistant\",\"tool_name\":\"read\",\"content\":\"body-marker\"}\n",
    )
    .unwrap();
    let pool = index(root.path());
    pool.get().unwrap().execute_batch(
        "UPDATE usage_session_archive SET source_fidelity='locked' WHERE platform='antigravity';
         UPDATE usage_session_archive
         SET source_stat_hash=replace(source_stat_hash, ':display-v1', ''), message_count=2
         WHERE source_fidelity='full';"
    ).unwrap();
    let rows = sessions::list_sessions(&pool, SessionListRequest::default())
        .unwrap()
        .items;
    assert_eq!(rows.len(), 3);
    for fidelity in ["full", "partial", "locked"] {
        let row = rows
            .iter()
            .find(|r| r.source_fidelity == fidelity)
            .unwrap()
            .clone();
        let (handle, view) = open_counts(cx, empty_services(&owner, root.path()), row).await;
        let (en, zh) = match fidelity {
            "full" => (
                "Page messages: 1 (1 tool-related) · Total: 1",
                "本页 1 条消息（工具相关 1 条）· 总计 1 条",
            ),
            "partial" => (
                "Page messages: 1 (1 tool-related) · Total: unknown",
                "本页 1 条消息（工具相关 1 条）· 总计未知",
            ),
            _ => ("Message count unavailable", "消息数不可用"),
        };
        assert_counts(
            cx,
            handle,
            &view,
            [("Message count unknown", en), ("消息数未知", zh)],
        );
        cx.update_window(handle, |_, window, _| window.remove_window())
            .unwrap();
    }
    owner.shutdown();
}

#[gpui_kit::test]
async fn stale_index_does_not_supply_page_counts_after_an_append(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let dir = root.path().join("home/.pi/agent/sessions/fixture");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("s.jsonl");
    let message = "{\"role\":\"user\",\"content\":\"fixture\"}\n";
    std::fs::write(&path, message.repeat(56)).unwrap();
    let pool = index(root.path());
    let row = sessions::list_sessions(&pool, SessionListRequest::default())
        .unwrap()
        .items
        .remove(0);
    let id = SharedString::from(format!("insights-row:{}", row.archive_id));
    let extra = "{\"role\":\"toolResult\",\"content\":\"body-marker\"}\n";
    std::fs::write(&path, message.repeat(56) + &extra.repeat(4)).unwrap();
    let (handle, view) = open_counts(cx, empty_services(&owner, root.path()), row).await;
    let en = "Indexed messages: 56";
    let zh = "已索引 56 条消息";
    assert_counts(
        cx,
        handle,
        &view,
        [
            (en, "Page messages: 60 (4 tool-related) · Total: 60"),
            (zh, "本页 60 条消息（工具相关 4 条）· 总计 60 条"),
        ],
    );
    std::fs::write(
        &path,
        message.repeat(56) + &extra.repeat(4) + &message.repeat(45),
    )
    .unwrap();
    cx.update_window(handle, |_, window, cx| window.click(id, cx))
        .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        view.read(cx).session_detail().is_some()
    })
    .await;
    assert_counts(
        cx,
        handle,
        &view,
        [
            (en, "Page messages: 100 (4 tool-related) · Total: 105"),
            (zh, "本页 100 条消息（工具相关 4 条）· 总计 105 条"),
        ],
    );
    cx.update_window(handle, |_, window, cx| {
        window.click("session-older-messages", cx)
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        view.read(cx).session_detail().is_some()
    })
    .await;
    assert_counts(
        cx,
        handle,
        &view,
        [
            (en, "Page messages: 5 (0 tool-related) · Total: unknown"),
            (zh, "本页 5 条消息（工具相关 0 条）· 总计未知"),
        ],
    );
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn mixed_counts_match_the_index_and_the_read_in_both_languages(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = tempfile::tempdir().unwrap();
    let owner = RuntimeOwner::new().unwrap();
    let dir = root.path().join("home/.local/share/opencode");
    std::fs::create_dir_all(&dir).unwrap();
    let db = rusqlite::Connection::open(dir.join("opencode.db")).unwrap();
    db.execute_batch(r#"
        CREATE TABLE session(id TEXT PRIMARY KEY, title TEXT, directory TEXT, time_created INTEGER, time_updated INTEGER);
        CREATE TABLE message(id TEXT PRIMARY KEY, session_id TEXT, data TEXT, time_created INTEGER);
        CREATE TABLE part(id TEXT PRIMARY KEY, session_id TEXT, message_id TEXT, data TEXT, time_created INTEGER);
        INSERT INTO session VALUES('s','fixture','/fixture',1000,2000);
        WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i < 60)
        INSERT INTO message SELECT i,'s',CASE
            WHEN i <= 53 THEN '{"role":"user"}' WHEN i = 54 THEN '{"role":"assistant"}'
            WHEN i = 55 THEN '{"role":"tool"}' WHEN i = 60 THEN '{"role":"custom"}'
            ELSE '{"role":"system"}' END, i + 1000 FROM seq;
        INSERT INTO part SELECT id,'s',id,CASE WHEN id='54' THEN '{"tool":"read"}'
            ELSE '{"text":"body-marker"}' END,time_created FROM message;
    "#).unwrap();
    drop(db);
    let pool = index(root.path());
    let row = sessions::list_sessions(&pool, SessionListRequest::default())
        .unwrap()
        .items
        .remove(0);
    let (handle, view) = open_counts(cx, empty_services(&owner, root.path()), row).await;
    assert_counts(
        cx,
        handle,
        &view,
        [
            (
                "Indexed messages: 60 (2 tool-related)",
                "Page messages: 60 (2 tool-related) · Total: 60",
            ),
            (
                "已索引 60 条消息（工具相关 2 条）",
                "本页 60 条消息（工具相关 2 条）· 总计 60 条",
            ),
        ],
    );
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}
