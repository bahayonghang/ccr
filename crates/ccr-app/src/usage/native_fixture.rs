//! Explicit, opt-in fixture preparation for real native acceptance.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::sessions::{
    SessionListRequest, get_detail_with_registry, list_sessions,
    refresh::refresh_archive_with_registry,
};
use ccr_db::database::{DbPool, create_pool, migrations::run_all_migrations};
use ccr_store::sessions::AgentSessionProviderRegistry;
use ccr_usage::fixtures::{
    SeedBucket, SeedEvent, create_projection_db, seed_bucket, seed_event, seed_run_log,
};
use chrono::{TimeZone, Utc};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
};

mod history;

fn assert_unchanged(archive: &DbPool, registry: &AgentSessionProviderRegistry, expected: u64) {
    let report = refresh_archive_with_registry(archive, registry).unwrap();
    let stats = report.total;
    assert_eq!(stats.discovered, expected);
    assert_eq!(stats.unchanged, expected);
    assert_eq!(
        (stats.fingerprinted, stats.parsed, stats.upserted),
        (0, 0, 0)
    );
    assert_eq!(
        (stats.errors, report.missing, report.titles_updated),
        (0, 0, 0)
    );
}

fn pagination_ids(archive: &DbPool) -> Vec<String> {
    let page = |cursor| {
        list_sessions(
            archive,
            SessionListRequest {
                limit: Some(200),
                cursor,
                ..Default::default()
            },
        )
        .unwrap()
    };
    let first = page(None);
    assert_eq!(first.items.len(), 200);
    assert_eq!(first.items[0].indexed_counts(), Some((250, 0)));
    let last = page(first.next_cursor);
    assert_eq!(last.items.len(), 5);
    assert!(last.next_cursor.is_none());
    first
        .items
        .into_iter()
        .chain(last.items)
        .enumerate()
        .map(|(index, row)| {
            assert_eq!(row.session_id, format!("native-session-{:03}", 204 - index));
            row.archive_id
        })
        .collect()
}

enum Scenario {
    Pagination,
    History,
}

#[test]
#[ignore = "requires CCR_GPUI_INSIGHTS_FIXTURE_ROOT under outputs/desktop/insights"]
fn prepare_native_insights_fixture() {
    materialize(&new_fixture_root(), Scenario::Pagination);
}

#[test]
#[ignore = "requires CCR_GPUI_INSIGHTS_FIXTURE_ROOT under outputs/desktop/insights"]
fn prepare_native_history_fixture() {
    materialize(&new_fixture_root(), Scenario::History);
}

fn insights_output_dir() -> PathBuf {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap();
    let output = workspace.join("outputs/desktop/insights");
    // 从根向下检查，再创建缺失的下一层；先规范化会掩盖联接点。
    for dir in output.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let metadata = match fs::symlink_metadata(dir) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir_all(dir).unwrap();
                fs::symlink_metadata(dir).unwrap()
            }
            Err(_) => panic!("fixture ancestor metadata is unavailable"),
        };
        assert!(
            metadata.is_dir() && !metadata.is_symlink(),
            "fixture path cannot follow links"
        );
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            assert_eq!(
                metadata.file_attributes() & 0x400,
                0,
                "fixture path cannot follow reparse points"
            );
        }
    }
    output
}

fn new_fixture_root() -> PathBuf {
    let requested = PathBuf::from(
        std::env::var_os("CCR_GPUI_INSIGHTS_FIXTURE_ROOT").expect("explicit fixture root required"),
    );
    create_fixture_root(&insights_output_dir(), &requested)
}

#[test]
#[should_panic(expected = "fixture must stay in insights outputs")]
fn refuse_traversal_even_when_it_resolves_back_to_the_output_directory() {
    let temp = tempfile::tempdir_in(insights_output_dir()).unwrap();
    fs::create_dir(temp.path().join("child")).unwrap();
    create_fixture_root(temp.path(), &temp.path().join("child/../fixture"));
}

fn create_fixture_root(allowed: &Path, requested: &Path) -> PathBuf {
    assert!(requested.is_absolute(), "fixture root must be absolute");
    assert!(
        requested.file_name().is_some()
            && (requested.parent() == Some(allowed)
                || requested.parent() == Some(allowed.canonicalize().unwrap().as_path())),
        "fixture must stay in insights outputs"
    );
    fs::create_dir(requested).expect("refuse to overwrite existing fixture");
    requested.canonicalize().unwrap()
}

fn materialize(root: &Path, scenario: Scenario) {
    fs::write(
        root.join(".ccr-gpui-insights-fixture"),
        "synthetic fixture; no real credentials\n",
    )
    .unwrap();
    let paths = create_projection_db(&root.join("llmusage"));
    let usage_pool = create_pool(&paths.db_path, None).unwrap();
    let conn = usage_pool.get().unwrap();
    for (source, provider, model, project, cost) in [
        ("codex", "openai", "gpt-5", "p1", 0.123456789),
        ("claude", "anthropic", "claude-fixture", "p2", 0.234567891),
    ] {
        seed_bucket(
            &conn,
            &SeedBucket {
                source: source.into(),
                provider_label: provider.into(),
                model: model.into(),
                project_hash: project.into(),
                hour_start: "2026-10-28T12:00:00Z".into(),
                cost_with_cache_usd: cost,
                event_count: if source == "codex" { 101 } else { 1 },
                ..Default::default()
            },
        );
    }
    for i in 0..102 {
        seed_event(
            &conn,
            &SeedEvent {
                event_key: format!("native-event-{i:03}"),
                source: if i == 101 { "claude" } else { "codex" }.into(),
                provider_label: if i == 101 { "anthropic" } else { "openai" }.into(),
                model: if i == 101 { "claude-fixture" } else { "gpt-5" }.into(),
                event_at: "2026-10-28T12:00:00Z".into(),
                raw_json: "{\"kind\":\"synthetic-native-fixture\"}".into(),
                ..Default::default()
            },
        );
    }
    seed_run_log(&conn, "codex", "recent", "2026-10-28T12:01:00Z");
    drop(conn);
    drop(usage_pool);

    let profiles = root.join("profiles.toml");
    let registry = root.join("config.toml");
    fs::write(&profiles, "").unwrap();
    fs::write(&registry, "").unwrap();
    let home = root.join("home");
    let providers = AgentSessionProviderRegistry::new(home.clone()).without_environment_overrides();
    let archive_db = root.join("archive.db");
    let archive = create_pool(&archive_db, None).unwrap();
    run_all_migrations(&archive.get().unwrap(), root).unwrap();
    let (archive_sessions, latest_session_messages, scope) = match scenario {
        Scenario::Pagination => {
            seed_pagination(&home, &archive, &providers);
            (
                205,
                250,
                "native read/filter/pagination/detail; not S1/S2 performance",
            )
        }
        Scenario::History => {
            history::stage(&home, &archive, &providers);
            (
                2,
                56,
                "November cache; new sources and continuation pending refresh",
            )
        }
    };
    fs::write(
        root.join("fixture.json"),
        serde_json::to_vec_pretty(&json!({
            "synthetic": true, "usage_buckets": 2, "usage_events": 102,
            "archive_sessions": archive_sessions, "latest_session_messages": latest_session_messages,
            "profiles": profiles, "registry": registry, "usage_root": paths.root_dir,
            "archive_db": archive_db, "provider_home": home,
            "codex_cost_with_cache_usd": 0.123456789, "claude_cost_with_cache_usd": 0.234567891,
            "fixture_scope": scope
        }))
        .unwrap(),
    )
    .unwrap();
    println!("synthetic native insights fixture ready");
}

fn seed_pagination(home: &Path, archive: &DbPool, registry: &AgentSessionProviderRegistry) {
    let sessions = home.join(".codex/sessions/2026/10/28");
    fs::create_dir_all(&sessions).unwrap();
    let now = Utc.with_ymd_and_hms(2026, 10, 28, 12, 0, 0).unwrap();
    for i in 0..205 {
        let id = format!("native-session-{i:03}");
        let path = sessions.join(format!("{id}.jsonl"));
        let count = if i == 204 { 250 } else { 3 };
        let activity = now + chrono::Duration::seconds(i);
        let mut content = json!({
            "type": "session_meta", "timestamp": now,
            "payload": {"id": id, "cwd": "/synthetic", "title": format!("Native fixture {i:03}")}
        })
        .to_string();
        for ordinal in 0..count {
            let message = json!({
                "type": "response_item", "timestamp": activity,
                "payload": {"type": "message", "role": "user", "content": [{
                    "type": "input_text", "text": format!("Synthetic native message {ordinal:03}")
                }]}
            });
            content.push('\n');
            content.push_str(&message.to_string());
        }
        fs::write(path, content).unwrap();
    }
    let seeded = refresh_archive_with_registry(archive, registry)
        .unwrap()
        .total;
    assert_eq!(
        (seeded.discovered, seeded.upserted, seeded.errors),
        (205, 205, 0)
    );
    let before = pagination_ids(archive);
    assert_unchanged(archive, registry, 205);
    assert_eq!(pagination_ids(archive), before);
    let latest = get_detail_with_registry(archive, registry, &before[0], None, None).unwrap();
    assert_eq!(latest.total_messages, Some(250));
    assert_eq!(latest.page.next_before, Some(150));
}
