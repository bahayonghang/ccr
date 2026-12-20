use super::*;
use ccr_app::sessions::refresh::refresh_archive_with_registry;
use ccr_db::database::{create_pool, migrations::run_all_migrations};
use ccr_store::sessions::AgentSessionProviderRegistry;
use std::fs;
use std::path::Path;

fn write(home: &Path, relative: &str, data: &str) {
    let path = home.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}

fn open_indexed(
    cx: &mut TestAppContext,
    owner: &RuntimeOwner,
    root: &Path,
) -> (AnyWindowHandle, Entity<InsightsView>) {
    let pool = create_pool(&root.join("archive.db"), None).unwrap();
    run_all_migrations(&pool.get().unwrap(), root).unwrap();
    let registry =
        AgentSessionProviderRegistry::new(root.join("home")).without_environment_overrides();
    refresh_archive_with_registry(&pool, &registry).unwrap();
    drop(pool);
    open_view(cx, empty_services(owner, root), 1280., 800.)
}

fn items(view: &InsightsView) -> &[AgentSessionArchiveRow] {
    assert!(view.error.is_none());
    let Some(InsightsSnapshot::Sessions { page, .. }) = view.snapshot.as_deref() else {
        panic!("expected archive page");
    };
    &page.items
}

async fn wait_for_page(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<InsightsView>,
) {
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let first = &items(view.read(cx))[0];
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

#[gpui_kit::test]
async fn platform_tabs_and_global_chips_filter_the_actual_archive(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    for path in [
        ".pi/agent/sessions/project",
        ".omp/agent/sessions/project",
        ".claude/projects/project",
    ] {
        write(
            &home,
            &format!("{path}/same.jsonl"),
            r#"{"type":"message","timestamp":"2026-12-01T00:00:00Z","message":{"role":"user","content":"fixture"}}"#,
        );
    }
    write(
        &home,
        ".codex/sessions/same.jsonl",
        r#"{"type":"response_item","timestamp":"2026-11-05T00:00:00Z","payload":{"type":"message","role":"user","content":"fixture"}}"#,
    );
    let (handle, view) = open_indexed(cx, &owner, root.path());
    for (platform, agent) in [(Platform::Claude, "claude"), (Platform::Codex, "codex")] {
        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |this, cx| {
                this.open_platform(InsightsPage::Sessions, platform, window, cx)
            });
        })
        .unwrap();
        wait_for_page(cx, handle, &view).await;
        view.read_with(cx, |this, _| {
            assert_eq!(items(this).len(), 1);
            assert_eq!(items(this)[0].platform, agent);
        });
    }
    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |this, cx| {
            this.open_global(InsightsPage::Sessions, window, cx)
        });
    })
    .unwrap();
    wait_for_page(cx, handle, &view).await;
    let mut ids = Vec::new();
    for (chip, agent) in [
        ("session-provider-pi", "pi"),
        ("session-provider-omp", "omp"),
    ] {
        cx.update_window(handle, |_, window, cx| {
            assert_eq!(items(view.read(cx)).len(), 4);
            window.click(chip, cx);
        })
        .unwrap();
        wait_for_page(cx, handle, &view).await;
        cx.update_window(handle, |_, window, cx| {
            let rows = items(view.read(cx));
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].platform, agent);
            ids.push(rows[0].archive_id.clone());
            window.click(chip, cx);
        })
        .unwrap();
        wait_for_page(cx, handle, &view).await;
    }
    assert_ne!(ids[0], ids[1]);
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn pending_search_never_applies_an_older_cursor_to_the_new_filter(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    for i in 0..100 {
        write(
            &home,
            &format!(".pi/agent/sessions/project/old-{i}.jsonl"),
            r#"{"type":"message","timestamp":"2026-11-05T00:00:00Z","message":{"role":"user","content":"fixture"}}"#,
        );
    }
    write(
        &home,
        ".pi/agent/sessions/project/newest.jsonl",
        r#"{"type":"message","timestamp":"2027-01-03T00:00:00Z","message":{"role":"user","content":"fixture"}}"#,
    );
    let (handle, view) = open_indexed(cx, &owner, root.path());
    view.update(cx, |this, cx| this.open_product(InsightsPage::Sessions, cx));
    wait_for_page(cx, handle, &view).await;
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(items(view.read(cx))[0].session_id, "newest");
        window.click("insights-filter-6", cx);
        window.input("newest", cx);
        window.render_frame(cx);
        window.click("insights-next", cx);
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        !view.read(cx).loading
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        let rows = items(view.read(cx));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].session_id, "newest");
        window.render_frame(cx);
        assert!(window.try_find("session-paging").is_none());
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn explicit_refresh_shows_resumed_history_then_pages_and_restarts_filtered_lists(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let pi = ".pi/agent/sessions/project/resumed.jsonl";
    let initial = r#"{"type":"message","timestamp":"2026-11-05T00:00:00Z","message":{"role":"user","content":"fixture"}}"#;
    write(&home, pi, initial);
    write(
        &home,
        ".codex/sessions/2026/11/04/rollout-old.jsonl",
        r#"{"type":"response_item","timestamp":"2026-11-04T00:00:00Z","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"fixture"}]}}"#,
    );
    let (handle, view) = open_indexed(cx, &owner, root.path());
    view.update(cx, |this, cx| this.open_product(InsightsPage::Sessions, cx));
    wait_for_page(cx, handle, &view).await;
    let resumed = view.read_with(cx, |this, _| {
        let rows = items(this);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].updated_at.to_rfc3339(), "2026-11-05T00:00:00+00:00");
        rows[0].archive_id.clone()
    });

    let reply = r#"{"type":"message","message":{"role":"assistant","timestamp":1798934400000,"content":"fixture"}}"#;
    write(&home, pi, &format!("{initial}\n{reply}"));
    write(
        &home,
        ".codex/sessions/2026/12/31/rollout-new.jsonl",
        r#"{"type":"response_item","timestamp":"2027-01-02T04:00:00+04:00","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"fixture"}]}}"#,
    );
    let december = r#"{"type":"message","timestamp":"2026-12-15T00:00:00Z","message":{"role":"user","content":"fixture"}}"#;
    for i in 0..195 {
        write(
            &home,
            &format!(".pi/agent/sessions/project/dec-{i}.jsonl"),
            december,
        );
    }
    write(&home, ".omp/agent/sessions/project/resumed.jsonl", december);
    write(
        &home,
        ".claude/projects/project/claude.jsonl",
        r#"{"type":"user","timestamp":"2026-12-15T00:00:00Z","message":{"role":"user","content":"fixture"}}"#,
    );
    cx.update_window(handle, |_, window, cx| {
        window.click("insights-index-refresh", cx)
    })
    .unwrap();
    cx.wait_for(handle, Duration::from_secs(20), |_, cx| {
        let this = view.read(cx);
        !this.loading && this.row_count() == 100
    })
    .await;
    wait_for_page(cx, handle, &view).await;
    let first_page = cx
        .update_window(handle, |_, window, cx| {
            let rows = items(view.read(cx));
            assert_eq!(rows[0].archive_id, resumed);
            assert_eq!(rows[0].updated_at.to_rfc3339(), "2027-01-03T00:00:00+00:00");
            assert_eq!(rows[1].session_id, "rollout-new");
            assert!(window.try_find("session-first-page").is_none());
            let ids = rows
                .iter()
                .map(|r| r.archive_id.clone())
                .collect::<Vec<_>>();
            view.read(cx)
                .scroll
                .scroll_to_item_strict(99, gpui_kit::ScrollStrategy::Bottom);
            window.render_frame(cx);
            window.click("insights-next", cx);
            ids
        })
        .unwrap();
    wait_for_page(cx, handle, &view).await;
    cx.update_window(handle, |_, window, cx| {
        let rows = items(view.read(cx));
        assert_eq!(rows.len(), 100);
        assert!(rows.iter().all(|row| !first_page.contains(&row.archive_id)));
        assert!(first_page[99] > rows[0].archive_id);
        assert_eq!(rows[99].session_id, "rollout-old");
        assert!(window.try_find("insights-next").is_none());
        window.click("session-first-page", cx);
    })
    .unwrap();
    wait_for_page(cx, handle, &view).await;
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(items(view.read(cx))[0].archive_id, resumed);
        window.click("insights-next", cx);
    })
    .unwrap();
    wait_for_page(cx, handle, &view).await;
    cx.update_window(handle, |_, window, cx| {
        window.click("session-provider-codex", cx)
    })
    .unwrap();
    wait_for_page(cx, handle, &view).await;
    cx.update_window(handle, |_, window, cx| {
        let rows = items(view.read(cx));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].session_id, "rollout-new");
        assert!(window.try_find("session-paging").is_none());
        window.remove_window();
    })
    .unwrap();
    owner.shutdown();
}
