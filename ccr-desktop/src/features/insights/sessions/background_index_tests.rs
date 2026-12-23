use super::*;
use crate::runtime::insights::{
    InsightsRequests, RefreshStatus, session_operations::tests::fixture,
};
use ccr_app::runtime::RequestKey;
use std::{fs, path::Path};

fn add_session(root: &Path, id: &str) {
    let dir = root.join("home/.codex/sessions/2027/01/05");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(format!("{id}.jsonl")), r#"{"type":"response_item","timestamp":"2027-01-05T00:00:00Z","payload":{"type":"message","role":"user","content":"fixture"}}"#).unwrap();
}

fn rows(view: &InsightsView) -> &[AgentSessionArchiveRow] {
    let Some(InsightsSnapshot::Sessions { page, .. }) = view.snapshot.as_deref() else {
        panic!("expected archive rows");
    };
    &page.items
}

fn hold_writer(root: &Path) -> rusqlite::Connection {
    let conn = rusqlite::Connection::open(root.join("archive.db")).unwrap();
    conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    conn
}

async fn cached(cx: &mut TestAppContext, handle: AnyWindowHandle, view: &Entity<InsightsView>) {
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let first = &rows(view.read(cx))[0];
        assert!(
            window
                .find(SharedString::from(format!(
                    "insights-row:{}",
                    first.archive_id
                )))
                .visible()
        );
    })
    .unwrap();
}

async fn wait_status(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<InsightsView>,
    label: &'static str,
) -> String {
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading
            && !matches!(
                view.read(cx).requests.refresh_status(),
                RefreshStatus::Running(_) | RefreshStatus::Idle
            )
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let tag = window.find("session-status");
        assert_eq!(tag.label(), Some(label));
        assert_eq!(tag.role(), Some(gpui_kit::Role::Status));
        let info = window.find("session-index-info");
        assert!(info.visible());
        info.label().unwrap().to_string()
    })
    .unwrap()
}

fn retry(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("insights-index-refresh", cx);
    })
    .unwrap();
}

#[gpui_kit::test]
async fn replacement_index_read_preserves_filter_and_newest_scroll_intent(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (root, owner, services, _, _) = fixture();
    for i in 0..199 {
        add_session(root.path(), &format!("peer-{i}"));
    }
    let (handle, view) = open_view(cx, services, 1280., 800.);
    view.update(cx, |this, cx| this.open_product(InsightsPage::Sessions, cx));
    cx.wait_for(handle, Duration::from_secs(20), |_, cx| {
        let this = view.read(cx);
        !this.loading && this.row_count() == 100
    })
    .await;
    for control in ["session-state-live", "session-first-page"] {
        if control == "session-first-page" {
            cx.update_window(handle, |_, window, cx| window.click("insights-next", cx))
                .unwrap();
            cached(cx, handle, &view).await;
        }
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let this = view.read(cx);
            let first = SharedString::from(format!("insights-row:{}", rows(this)[0].archive_id));
            this.scroll
                .scroll_to_item_strict(99, gpui_kit::ScrollStrategy::Bottom);
            window.render_frame(cx);
            assert!(window.try_find(first).is_none());
            window.click(control, cx);
            // 在当前事件循环内让索引提交补读替换尚未回调的导航请求。
            view.update(cx, |this, cx| {
                assert!(this.loading);
                this.submit_query(None, true, cx);
            });
        })
        .unwrap();
        cached(cx, handle, &view).await;
        view.read_with(cx, |this, _| {
            assert!(this.cursor.is_none());
            assert_eq!(this.source_state, Some("live"));
            assert_eq!(this.requests.index_snapshot().attempt, 1);
        });
    }
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn replaced_entry_read_does_not_lend_its_scan_to_a_filter(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (_root, owner, services, _, _) = fixture();
    let (handle, view) = open_view(cx, services, 1280., 800.);
    view.update(cx, |this, cx| {
        this.open_product(InsightsPage::Sessions, cx);
        this.submit(cx);
    });
    cached(cx, handle, &view).await;
    assert_eq!(
        view.read_with(cx, |this, _| this.requests.index_snapshot().attempt),
        0
    );
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn title_only_refresh_reports_an_update_once(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (root, owner, services, _, id) = fixture();
    let db = rusqlite::Connection::open(root.path().join("archive.db")).unwrap();
    db.execute(
        "UPDATE usage_session_archive SET title = NULL WHERE archive_id = ?1",
        [&id],
    )
    .unwrap();
    let lock = hold_writer(root.path());
    let (handle, view) = open_view(cx, services, 1280., 800.);
    view.update(cx, |this, cx| this.open_product(InsightsPage::Sessions, cx));
    cached(cx, handle, &view).await;
    cx.update_window(handle, |_, window, cx| {
        window.click(SharedString::from(format!("insights-row:{id}")), cx);
    })
    .unwrap();
    let generation = view.read_with(cx, |this, _| this.detail.generation);
    drop(lock);
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        let this = view.read(cx);
        !this.loading
            && this.row_count() == 1
            && rows(this)[0].title.as_deref() == Some("private synthetic transcript")
    })
    .await;
    wait_status(cx, handle, &view, "Index updated").await;
    view.read_with(cx, |this, _| {
        assert_eq!(this.detail.generation, generation);
        assert_eq!(this.detail.row.as_ref().unwrap().title, rows(this)[0].title);
    });
    retry(cx, handle);
    wait_status(cx, handle, &view, "No changes").await;
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn opening_cached_row_during_refresh_follows_its_off_page_title(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (root, owner, services, _, id) = fixture();
    let (handle, view) = open_view(cx, services, 1280., 800.);
    view.update(cx, |this, cx| this.open_product(InsightsPage::Sessions, cx));
    cached(cx, handle, &view).await;
    wait_status(cx, handle, &view, "No changes").await;
    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |this, cx| {
            this.fields[6].update(cx, |state, cx| {
                state.set_value("synthetic transcript", window, cx)
            });
            this.search_sessions_now(cx);
        });
    })
    .unwrap();
    cached(cx, handle, &view).await;
    fs::write(
        root.path().join("home/.codex/session_index.jsonl"),
        r#"{"id":"synthetic-session","thread_name":"new name"}"#,
    )
    .unwrap();
    // 暂停自动派发补读，以便在提交后、列表到达前精确插入打开操作。
    view.update(cx, |this, cx| {
        this.refresh_task = None;
        this.start_archive_refresh(cx);
    });
    wait_status(cx, handle, &view, "Index updated").await;
    let generation = cx
        .update_window(handle, |_, window, cx| {
            view.update(cx, |this, cx| this.submit_query(None, true, cx));
            window.click(SharedString::from(format!("insights-row:{id}")), cx);
            let this = view.read(cx);
            assert!(this.loading);
            assert_eq!(this.opened_session(), Some(id.as_str()));
            this.detail.generation
        })
        .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        let this = view.read(cx);
        !this.loading && this.row_count() == 0 && this.session_detail().is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let this = view.read(cx);
        assert_eq!(
            this.detail.row.as_ref().unwrap().title.as_deref(),
            Some("new name")
        );
        assert_eq!(this.detail.generation, generation);
        assert_eq!(this.session_detail().unwrap().archive_id, id);
        assert!(window.try_find("session-clone").is_none());
        assert_eq!(this.requests.index_snapshot().attempt, 2);
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn title_follows_open_identity_after_rename_leaves_search(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (root, owner, services, source, id) = fixture();
    add_session(root.path(), "peer");
    let (handle, view) = open_view(cx, services, 1280., 800.);
    view.update(cx, |this, cx| this.open_product(InsightsPage::Sessions, cx));
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading && view.read(cx).row_count() == 2
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |this, cx| {
            this.fields[6].update(cx, |state, cx| {
                state.set_value("synthetic transcript", window, cx)
            });
            this.search_sessions_now(cx);
        });
    })
    .unwrap();
    cached(cx, handle, &view).await;
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(rows(view.read(cx)).len(), 1);
        window.click(SharedString::from(format!("insights-row:{id}")), cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        view.read(cx).session_detail().is_some()
    })
    .await;
    let generation = view.read_with(cx, |this, _| this.detail.generation);
    let changed = fs::read_to_string(&source)
        .unwrap()
        .replace("private synthetic transcript", "renamed task");
    fs::write(source, changed).unwrap();
    retry(cx, handle);
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading && view.read(cx).row_count() == 0
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let this = view.read(cx);
        assert_eq!(this.detail.generation, generation);
        assert_eq!(this.session_detail().unwrap().archive_id, id);
        assert_eq!(
            this.detail.row.as_ref().unwrap().title.as_deref(),
            Some("renamed task")
        );
        assert!(window.try_find("session-clone").is_none());
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn partial_detail_supersedes_full_cached_buttons(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (_root, owner, services, path, id) = fixture();
    let (handle, view) = open_view(cx, services, 1280., 800.);
    view.update(cx, |this, cx| this.open_product(InsightsPage::Sessions, cx));
    cached(cx, handle, &view).await;
    wait_status(cx, handle, &view, "No changes").await;
    let original = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("{original}{{\n")).unwrap();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(SharedString::from(format!("insights-row:{id}")), cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        view.read(cx).session_detail().is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let this = view.read(cx);
        assert_eq!(rows(this)[0].source_fidelity, "full");
        assert_eq!(
            this.session_detail().unwrap().page.fidelity,
            ccr_store::sessions::AgentSessionFidelity::Partial
        );
        for action in ["session-export", "session-clone", "session-trash"] {
            assert!(window.try_find(action).is_none());
        }
        assert!(window.find("session-stale-source").visible());
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn partial_index_only_allows_actions_on_verified_live_siblings(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (root, owner, services, source, id) = fixture();
    let (handle, view) = open_view(cx, services, 1280., 800.);
    view.update(cx, |this, cx| this.open_product(InsightsPage::Sessions, cx));
    cached(cx, handle, &view).await;
    wait_status(cx, handle, &view, "No changes").await;
    let open = |cx: &mut TestAppContext, id: &str| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click(SharedString::from(format!("insights-row:{id}")), cx);
        })
        .unwrap();
    };
    open(cx, &id);
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        view.read(cx).session_detail().is_some()
    })
    .await;
    add_session(root.path(), "healthy");
    fs::write(&source, "{").unwrap();
    retry(cx, handle);
    wait_status(cx, handle, &view, "Partial failure").await;
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading && view.read(cx).row_count() == 2
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("session-stale-source").visible());
        assert!(window.try_find("session-clone").is_none());
    })
    .unwrap();
    let good = view.read_with(cx, |this, _| {
        rows(this)
            .iter()
            .find(|r| r.archive_id != id)
            .unwrap()
            .archive_id
            .clone()
    });
    for _ in 0..2 {
        open(cx, &good);
        cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
            view.read(cx)
                .session_detail()
                .is_some_and(|d| d.archive_id == good)
        })
        .await;
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("session-stale-source").is_none());
            for action in ["session-export", "session-clone", "session-trash"] {
                assert!(window.find(action).visible());
            }
            window.click("session-clone", cx);
        })
        .unwrap();
        cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
            view.read(cx).has_environment_draft(cx)
        })
        .await;
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("session-action-cancel", cx);
        })
        .unwrap();
    }
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn local_retry_after_index_failure_never_renews_an_old_preview(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (root, owner, services, _, id) = fixture();
    let (handle, view) = open_view(cx, services, 1280., 800.);
    view.update(cx, |this, cx| this.open_product(InsightsPage::Sessions, cx));
    cached(cx, handle, &view).await;
    wait_status(cx, handle, &view, "No changes").await;
    cx.update_window(handle, |_, window, cx| {
        window.click(SharedString::from(format!("insights-row:{id}")), cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("session-export").is_some()
    })
    .await;
    let fresh_preview = async |cx: &mut TestAppContext| {
        let markdown = InsightsView::export_for_copy(cx, handle, &view).await;
        assert!(markdown.contains("private synthetic transcript"));
        cx.update_window(handle, |_, window, cx| {
            window.click("session-copy-markdown", cx)
        })
        .unwrap();
        InsightsView::expect_session_clipboard(cx, handle, &view, &markdown).await;
        cx.update(|cx| {
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("sentinel".into()))
        });
    };
    fresh_preview(cx).await;
    let db = rusqlite::Connection::open(root.path().join("archive.db")).unwrap();
    db.execute_batch("CREATE TRIGGER fail_write BEFORE INSERT ON usage_session_archive BEGIN SELECT RAISE(ABORT, 'fixture'); END").unwrap();
    add_session(root.path(), "retry");
    retry(cx, handle);
    wait_status(cx, handle, &view, "Index failed").await;
    let read_only = async |cx: &mut TestAppContext, status: &str, recovered: bool| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("session-status").label(), Some(status));
            assert!(window.find("session-markdown-preview").visible());
            window.click("session-copy-markdown", cx);
            window.click("session-save-markdown", cx);
            assert_eq!(window.try_find("session-export").is_some(), recovered);
        })
        .unwrap();
        InsightsView::expect_session_clipboard(cx, handle, &view, "sentinel").await;
        assert!(!cx.did_prompt_for_new_path());
    };
    read_only(cx, "Index failed", false).await;
    db.execute_batch("DROP TRIGGER fail_write").unwrap();
    // 暂停在新事务提交前，检查重试准入本身不会恢复旧预览的复制或保存权限。
    let lock = hold_writer(root.path());
    retry(cx, handle);
    read_only(cx, "Indexing…", false).await;
    drop(lock);
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("session-export").is_some()
    })
    .await;
    read_only(cx, "Index updated", true).await;
    fresh_preview(cx).await;
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn last_complete_index_survives_partial_failure_and_retries(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (root, owner, services, source, cached_id) = fixture();
    let (handle, view) = open_view(cx, services, 1280., 800.);
    view.update(cx, |this, cx| this.open_product(InsightsPage::Sessions, cx));
    cached(cx, handle, &view).await;
    let success = wait_status(cx, handle, &view, "No changes").await;
    let completed = view.read_with(cx, |this, _| {
        this.requests.index_snapshot().last_success.unwrap()
    });
    // 与归档里保存的时间一致，按报告时区显示。
    let saved: String = rusqlite::Connection::open(root.path().join("archive.db"))
        .unwrap()
        .query_row(
            "SELECT last_complete_at FROM usage_session_index_state",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(saved, completed.to_rfc3339());
    assert_eq!(
        success,
        format!(
            "Last complete index: {}",
            completed
                .with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
        )
    );
    let bad = source.with_file_name("private-broken.jsonl");
    fs::write(&bad, "{sensitive-input").unwrap();
    add_session(root.path(), "rollout-good");
    retry(cx, handle);
    let partial = wait_status(cx, handle, &view, "Partial failure").await;
    assert!(partial.contains("Codex") && partial.contains("parse") && partial.contains(&success));
    assert!(
        !partial.contains("private")
            && !partial.contains("sensitive")
            && !partial.contains(".jsonl")
    );
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        view.read(cx).row_count() == 2
    })
    .await;
    fs::remove_file(bad).unwrap();
    let db = rusqlite::Connection::open(root.path().join("archive.db")).unwrap();
    db.execute_batch("CREATE TRIGGER fail_write BEFORE INSERT ON usage_session_archive BEGIN SELECT RAISE(ABORT, 'private-path'); END").unwrap();
    add_session(root.path(), "rollout-final");
    retry(cx, handle);
    let failure = wait_status(cx, handle, &view, "Index failed").await;
    assert!(failure.contains(&success) && !failure.contains("private"));
    view.read_with(cx, |this, _| {
        assert!(this.error.is_none());
        assert_eq!(this.requests.index_snapshot().last_success, Some(completed));
        assert!(rows(this).iter().any(|row| row.archive_id == cached_id));
    });
    db.execute_batch("DROP TRIGGER fail_write").unwrap();
    retry(cx, handle);
    wait_status(cx, handle, &view, "Index updated").await;
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        view.read(cx).row_count() == 3
    })
    .await;
    owner.shutdown();
    retry(cx, handle);
    wait_status(cx, handle, &view, "Index interrupted").await;
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
}

#[gpui_kit::test]
async fn delayed_restore_keeps_the_newly_opened_reader_and_disclosure(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (root, owner, services, source, _) = fixture();
    let trash =
        ccr_codex::CodexSessionTrashService::with_codex_home(root.path().join("home/.codex"));
    ccr_core::core::LockManager::with_scoped_directory(&root.path().join("locks"), || {
        trash.trash_sessions(["synthetic-session"])
    })
    .unwrap();
    let dir = root.path().join("home/.kimi/sessions/p");
    fs::create_dir_all(&dir).unwrap();
    let output = "line\\n".repeat(100);
    fs::write(dir.join("wire.jsonl"), format!(r#"{{"type":"context.append_loop_event","event":{{"type":"tool.call","name":"read_file"}}}}
{{"type":"context.append_loop_event","event":{{"type":"tool.result","result":{{"output":"{output}"}}}}}}"#)).unwrap();
    let (handle, view) = open_view(cx, services, 1280., 800.);
    view.update(cx, |this, cx| this.open_product(InsightsPage::Sessions, cx));
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        let this = view.read(cx);
        !this.loading && this.row_count() == 2
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("session-open-trash", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        view.read(cx).session_trash_loaded()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("session-restore:0", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        view.read(cx).session_restore_pending()
    })
    .await;
    // 卡住归档提交，让用户在恢复终态到达前打开另一个提供方的真实转录。
    let lock = hold_writer(root.path());
    let id = cx
        .update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("session-restore-confirm", cx);
            let id = rows(view.read(cx))
                .iter()
                .find(|row| row.platform == "kimi")
                .unwrap()
                .archive_id
                .clone();
            window.click(SharedString::from(format!("insights-row:{id}")), cx);
            id
        })
        .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        view.read(cx).session_detail().is_some()
    })
    .await;
    let anchor = cx
        .update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(view.read(cx).session_ops_active());
            assert!(
                window
                    .find("session-message:0")
                    .label()
                    .unwrap()
                    .contains("read_file")
            );
            assert!(window.try_find("session-message-toggle:0").is_none());
            window.click("session-message-toggle:1", cx);
            window.render_frame(cx);
            window.click_at("session-transcript", gpui_kit::point(px(4.), px(4.)), cx);
            window.press("pagedown", cx);
            window.render_frame(cx);
            let anchor = view.read(cx).detail.transcript_scroll.logical_scroll_top();
            assert!(anchor.item_ix > 0 || anchor.offset_in_item > px(0.));
            anchor
        })
        .unwrap();
    drop(lock);
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        let this = view.read(cx);
        !this.session_ops_active()
            && !this.loading
            && source.exists()
            && rows(this)
                .iter()
                .all(|r| r.source_state == UsageSourceState::Live)
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let this = view.read(cx);
        assert!(window.find("session-feedback").visible());
        assert_eq!(this.opened_session(), Some(id.as_str()));
        assert!(this.detail.is_message_expanded(1));
        assert!(this.session_transcript_focus.is_focused(window));
        let after = this.detail.transcript_scroll.logical_scroll_top();
        assert_eq!(
            (after.item_ix, after.offset_in_item),
            (anchor.item_ix, anchor.offset_in_item)
        );
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn trash_feedback_never_replays_across_scope_or_environment(cx: &mut TestAppContext) {
    use ccr_app::runtime::EnvironmentId;
    cx.executor().allow_parking();
    let (_root, owner, services, source, id) = fixture();
    let (handle, view) = open_view(cx, services.clone(), 1280., 800.);
    view.update(cx, |this, cx| this.open_product(InsightsPage::Sessions, cx));
    cached(cx, handle, &view).await;
    wait_status(cx, handle, &view, "No changes").await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(SharedString::from(format!("insights-row:{id}")), cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        view.read(cx).session_detail().is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("session-trash", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        view.read(cx).has_environment_draft(cx)
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("session-action-confirm", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        let this = view.read(cx);
        !this.session_ops_active() && !this.loading && !source.exists()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("session-feedback").visible());
        let mut remote = view.read(cx).requests.clone();
        view.update(cx, |this, cx| {
            this.open_platform(InsightsPage::Sessions, Platform::Claude, window, cx)
        });
        window.render_frame(cx);
        assert!(window.try_find("session-feedback").is_none());
        view.update(cx, |this, cx| {
            this.clear_environment(window, cx);
            services.select_environment(EnvironmentId::Ssh("isolated".into()));
            this.open_global(InsightsPage::Sessions, window, cx);
            assert!(this.requests.session_operation_snapshot().result.is_none());
        });
        remote.clear_remote_index();
        assert!(remote.session_operation_snapshot().result.is_none());
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn environment_switch_ignores_late_commits_and_never_auto_reads_ssh(cx: &mut TestAppContext) {
    use ccr_app::runtime::EnvironmentId;
    cx.executor().allow_parking();
    let (root, owner, services, _, _) = fixture();
    let local = InsightsRequests::new(&services);
    add_session(root.path(), "rollout-private");
    let lock = hold_writer(root.path());
    let (handle, view) = open_view(cx, services.clone(), 1280., 800.);
    view.update(cx, |this, cx| this.open_product(InsightsPage::Sessions, cx));
    cached(cx, handle, &view).await;
    let mut updates = local.observe_index();
    assert!(matches!(
        updates.borrow_and_update().status,
        RefreshStatus::Running(_)
    ));
    for host in ["isolated-a", "isolated-b"] {
        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |this, cx| {
                this.clear_environment(window, cx);
                services.select_environment(EnvironmentId::Ssh(host.into()));
                this.open_global(InsightsPage::Sessions, window, cx);
                assert!(!this.loading, "SSH entry must not dispatch a snapshot read");
                assert!(this.snapshot.is_none());
                assert!(matches!(
                    this.requests.refresh_status(),
                    RefreshStatus::Idle
                ));
            });
        })
        .unwrap();
        if host == "isolated-a" {
            lock.execute_batch("ROLLBACK").unwrap();
            updates.changed().await.unwrap();
            assert!(matches!(
                updates.borrow().status,
                RefreshStatus::Finished(..)
            ));
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                assert!(view.read(cx).snapshot.is_none());
                assert!(view.read(cx).error.is_none());
                // 离线环境外壳隐藏入口；显式请求也必须被运行时拒绝。
                assert!(window.try_find("insights-index-refresh").is_none());
                let key = RequestKey {
                    environment: services.environment(),
                    platform: Platform::Codex,
                    generation: 9,
                    request_id: 9,
                };
                drop(
                    view.read(cx)
                        .requests
                        .refresh_archive(key)
                        .unwrap()
                        .unwrap(),
                );
            })
            .unwrap();
            cx.wait_for(handle, Duration::from_secs(5), |_, cx| {
                matches!(
                    view.read(cx).requests.refresh_status(),
                    RefreshStatus::Failed(..)
                )
            })
            .await;
        }
    }
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn global_and_platform_open_cache_before_one_incremental_scan(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (root, owner, services, source, cached_id) = fixture();
    let original = fs::read(&source).unwrap();
    let (handle, view) = open_view(cx, services, 1280., 800.);
    for (scope, id, count) in [
        (None, "rollout-new", 2),
        (Some(Platform::Codex), "rollout-newer", 3),
    ] {
        let lock = hold_writer(root.path());
        add_session(root.path(), id);
        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |this, cx| match scope {
                None => this.open_global(InsightsPage::Sessions, window, cx),
                Some(platform) => this.open_platform(InsightsPage::Sessions, platform, window, cx),
            });
        })
        .unwrap();
        cached(cx, handle, &view).await;
        let run = view.read_with(cx, |this, _| {
            assert_eq!(rows(this).len(), count - 1);
            assert!(rows(this).iter().any(|row| row.archive_id == cached_id));
            let RefreshStatus::Running(id) = this.requests.refresh_status() else {
                panic!("no entry scan")
            };
            id
        });
        drop(lock);
        cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
            let this = view.read(cx);
            !this.loading && this.row_count() == count
        })
        .await;
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let this = view.read(cx);
            assert!(rows(this).iter().any(|r| r.session_id == id));
            assert!(matches!(this.requests.refresh_status(), RefreshStatus::Finished(n, ref r) if n == run && r.total.upserted == 1 && r.total.unchanged == (count - 1) as u64));
        }).unwrap();
        assert!(fs::read(&source).unwrap() == original);
    }
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn cache_and_filter_reads_do_not_rediscover_provider_files(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (root, owner, services, _, _) = fixture();
    let lock = hold_writer(root.path());
    add_session(root.path(), "rollout-new");
    let (handle, view) = open_view(cx, services, 1280., 800.);
    view.update(cx, |this, cx| this.open_product(InsightsPage::Sessions, cx));
    cached(cx, handle, &view).await;
    let chip = "session-provider-codex";
    cx.update_window(handle, |_, window, _| {
        assert_eq!(window.find(chip).label(), Some("Codex · unknown"));
    })
    .unwrap();
    drop(lock);
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading && view.read(cx).row_count() == 2
    })
    .await;
    add_session(root.path(), "rollout-not-yet-indexed");
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find(chip).label(), Some("Codex · 2 sources"));
        window.click(chip, cx);
    })
    .unwrap();
    cached(cx, handle, &view).await;
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(window.find(chip).checked(), Some(true));
        assert_eq!(window.find(chip).label(), Some("Codex · 2 sources"));
        assert_eq!(view.read(cx).row_count(), 2);
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn index_finishing_before_cache_delivery_wins_without_a_second_scan(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (root, owner, services, _, _) = fixture();
    let requests = InsightsRequests::new(&services);
    add_session(root.path(), "rollout-new");
    let lock = hold_writer(root.path());
    let (handle, view) = open_view(cx, services.clone(), 1280., 800.);
    let key = RequestKey {
        environment: services.environment(),
        platform: Platform::Codex,
        generation: 1,
        request_id: 1,
    };
    let mut task = requests.refresh_archive(key).unwrap().unwrap();
    view.update(cx, |this, cx| this.open_product(InsightsPage::Sessions, cx));
    // 在让 GPUI 处理任何回调之前，等缓存查询离开执行器，再让写入提交。
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while services.executor.active_tasks() > 1 {
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    drop(lock);
    assert!(
        matches!(task.next().await, Some(ccr_app::runtime::TaskEvent::Terminal(result)) if matches!(result.as_ref(), ccr_app::runtime::Completion::Success(_)))
    );
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        let this = view.read(cx);
        !this.loading && this.row_count() == 2
    })
    .await;
    cached(cx, handle, &view).await;
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(rows(view.read(cx))[0].session_id, "rollout-new");
        assert!(matches!(
            requests.refresh_status(),
            RefreshStatus::Finished(1, _)
        ));
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn new_view_joins_inflight_refresh_and_reads_current_scope(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (root, owner, services, _, _) = fixture();
    add_session(root.path(), "rollout-new");
    fs::create_dir_all(root.path().join("home/.claude/projects/test")).unwrap();
    fs::write(
        root.path().join("home/.claude/projects/test/other.jsonl"),
        r#"{"type":"user","message":{"role":"user","content":"fixture"}}"#,
    )
    .unwrap();
    let lock = hold_writer(root.path());
    let detached = InsightsRequests::new(&services);
    let key = RequestKey {
        environment: services.environment(),
        platform: Platform::Codex,
        generation: 7,
        request_id: 7,
    };
    drop(detached.refresh_archive(key.clone()).unwrap().unwrap());
    let (handle, view) = open_view(cx, services, 1280., 800.);
    view.update(cx, |this, cx| this.open_product(InsightsPage::Sessions, cx));
    cached(cx, handle, &view).await;
    cx.update_window(handle, |_, window, cx| {
        assert!(window.find("session-status").visible());
        assert!(
            view.read(cx)
                .requests
                .refresh_archive(key)
                .unwrap()
                .is_none()
        );
        view.update(cx, |this, cx| {
            this.open_platform(InsightsPage::Sessions, Platform::Codex, window, cx)
        });
    })
    .unwrap();
    cached(cx, handle, &view).await;
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(rows(view.read(cx)).len(), 1);
        window.click("insights-filter-6", cx);
        window.input("rollout-new", cx);
        window.press("enter", cx);
    })
    .unwrap();
    drop(lock);
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        let this = view.read(cx);
        !this.loading && rows(this).len() == 1 && rows(this)[0].session_id == "rollout-new"
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(matches!(view.read(cx).requests.refresh_status(), RefreshStatus::Finished(_, ref r) if r.total.upserted == 2));
        assert_eq!(rows(view.read(cx))[0].platform, "codex");
        window.remove_window();
    }).unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn entry_does_not_initialize_or_upgrade_storage(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let db = root.path().join("archive.db");
    add_session(root.path(), "rollout-source");
    let (handle, view) = open_view(cx, empty_services(&owner, root.path()), 960., 640.);
    for existing in [false, true] {
        if existing {
            rusqlite::Connection::open(&db)
                .unwrap()
                .execute_batch("CREATE TABLE legacy(id TEXT)")
                .unwrap();
        }
        let before = fs::read(&db).ok();
        view.update(cx, |this, cx| this.open_product(InsightsPage::Sessions, cx));
        cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
            !view.read(cx).loading
        })
        .await;
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("session-list-empty").visible());
            assert_eq!(view.read(cx).error.is_some(), existing);
            if !existing {
                assert_eq!(window.find("session-status").label(), Some("Not indexed"));
                assert!(
                    window
                        .find("session-index-info")
                        .label()
                        .unwrap()
                        .contains("unknown")
                );
            }
            assert!(matches!(
                view.read(cx).requests.refresh_status(),
                RefreshStatus::Idle
            ));
        })
        .unwrap();
        assert!(
            before == fs::read(&db).ok(),
            "opening must not change legacy storage"
        );
    }
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn old_live_page_can_empty_without_losing_draft_or_enabling_stale_actions(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let (root, owner, services, source, id) = fixture();
    for n in 0..100 {
        add_session(root.path(), &format!("rollout-{n}"));
    }
    let (handle, view) = open_view(cx, services, 1440., 960.);
    view.update(cx, |this, cx| this.open_product(InsightsPage::Sessions, cx));
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        let this = view.read(cx);
        !this.loading && this.row_count() == 100
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("session-state-live", cx);
    })
    .unwrap();
    cached(cx, handle, &view).await;
    cx.update_window(handle, |_, window, cx| window.click("insights-next", cx))
        .unwrap();
    cached(cx, handle, &view).await;
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(rows(view.read(cx)).len(), 1);
        window.click(SharedString::from(format!("insights-row:{id}")), cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        view.read(cx).session_detail().is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("session-clone", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        view.read(cx).has_environment_draft(cx)
    })
    .await;
    fs::remove_file(source).unwrap();
    retry(cx, handle);
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        let this = view.read(cx);
        !this.loading && this.row_count() == 0
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(view.read(cx).session_detail().unwrap().archive_id, id);
        assert!(window.find("session-action-cancel").visible());
        assert!(window.try_find("session-clone").is_none());
        window.click("session-action-confirm", cx);
        assert!(view.read(cx).has_environment_draft(cx));
        window.click("session-action-cancel", cx);
        window.render_frame(cx);
        assert!(window.find("session-first-page").visible());
        window.click("session-first-page", cx);
    })
    .unwrap();
    cached(cx, handle, &view).await;
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(rows(view.read(cx)).len(), 100);
        assert_eq!(view.read(cx).session_detail().unwrap().archive_id, id);
        assert!(window.try_find("session-clone").is_none());
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn index_commit_before_next_frame_preserves_drill_in_focus(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (root, owner, services, _, id) = fixture();
    let lock = hold_writer(root.path());
    add_session(root.path(), "rollout-new");
    let (handle, view) = open_view(cx, services, 960., 640.);
    view.update(cx, |this, cx| this.open_product(InsightsPage::Sessions, cx));
    cached(cx, handle, &view).await;
    let mut updates = view.read_with(cx, |this, _| this.requests.observe_index());
    cx.update_window(handle, |_, window, cx| {
        window.click(SharedString::from(format!("insights-row:{id}")), cx);
        window.render_frame(cx);
        assert!(window.find("insights-back").visible());
    })
    .unwrap();
    // 让真实提交及其列表补读先到，最后才派发钻入焦点回调。
    drop(lock);
    updates.changed().await.unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        let this = view.read(cx);
        assert!(this.loading || this.row_count() == 2);
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        assert_eq!(window.find("insights-back").focused(), Some(true));
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn refresh_reorders_list_without_moving_the_open_reader(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (root, owner, services, info) = super::super::heavy_fixture::build_in_tempdir(2);
    let lock = hold_writer(root.path());
    add_session(root.path(), "rollout-new");
    let (handle, view) = open_shell_and_select_session(
        cx,
        services,
        Default::default(),
        1280.,
        800.,
        Some(&info.heavy_archive_id),
    )
    .await;
    let ordinal = info.long_message_ordinals[0];
    let msg = SharedString::from(format!("session-message:{ordinal}"));
    let toggle = SharedString::from(format!("session-message-toggle:{ordinal}"));
    let anchor = cx
        .update_window(handle, |_, window, cx| {
            scroll_item_toggle_into_view(window, &view, 3, &msg, &toggle, cx);
            window.click(toggle.clone(), cx);
            window.render_frame(cx);
            assert!(matches!(
                view.read(cx).requests.refresh_status(),
                RefreshStatus::Running(_)
            ));
            window.click_at("session-transcript", gpui_kit::point(px(4.), px(4.)), cx);
            window.render_frame(cx);
            view.read(cx).detail.transcript_scroll.logical_scroll_top()
        })
        .unwrap();
    drop(lock);
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        let this = view.read(cx);
        !this.loading && this.row_count() == 4 && matches!(this.requests.refresh_status(), RefreshStatus::Finished(_, ref report) if report.total.upserted == 1)
    }).await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let this = view.read(cx);
        assert_eq!(rows(this).len(), 4, "new activity missing with detail open");
        assert_eq!(rows(this)[0].session_id, "rollout-new");
        assert_eq!(this.selected.as_ref(), Some(&info.heavy_archive_id));
        assert_eq!(
            this.session_detail().unwrap().archive_id,
            info.heavy_archive_id
        );
        assert!(this.detail.is_message_expanded(ordinal));
        assert!(this.session_transcript_focus.is_focused(window));
        let after = this.detail.transcript_scroll.logical_scroll_top();
        assert_eq!(
            (after.item_ix, after.offset_in_item),
            (anchor.item_ix, anchor.offset_in_item)
        );
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}
