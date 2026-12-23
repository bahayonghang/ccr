//! Reusable synthetic dense-overview fixture for unit/shell tests and native Windows benchmarks.
//!
//! 合成全量运行概览夹具：覆盖最近 7D / 30D / 90D 逐日 4 主平台 + 3 次平台多来源用量、
//! 满 53 周活动热力图（同时出现 0 与 1–4 全部四档非零色阶）、24 小时与 7 星期分布、
//! 10 个合成模型与 10 个合成项目排行、新鲜同步时间戳及会话归档读数。全部数据为纯合成
//! 内容，不含任何真实用户路径、正文或凭据。
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::runtime::insights::InsightsPaths;
use crate::runtime::{ConfigSource, Services};
use ccr_app::runtime::RuntimeOwner;
use ccr_db::database::{self, repositories::usage_repo};
use ccr_usage::fixtures::{
    SeedBucket, create_projection_db, seed_bucket, seed_run_log, seed_source_file,
};
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, TimeZone, Utc};
use rusqlite::{Connection, params};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration as StdDuration;

const PRIMARY_SOURCES: [(&str, &str); 4] = [
    ("claude", "anthropic"),
    ("codex", "openai"),
    ("antigravity", "google"),
    ("opencode", "opencode"),
];

const SECONDARY_SOURCES: [(&str, &str); 3] =
    [("grok", "xai"), ("kimi_code", "moonshot"), ("pi", "pi")];

const SYNTHETIC_MODELS: [&str; 10] = [
    "synth-claude-sonnet-4",
    "synth-gpt-5-codex",
    "synth-gemini-2.5-pro",
    "synth-claude-opus-4",
    "synth-opencode-coder",
    "synth-kimi-k2",
    "synth-grok-code",
    "synth-gemini-flash",
    "synth-pi-agent",
    "synth-fast-mini",
];

const SYNTHETIC_PROJECTS: [(&str, &str); 10] = [
    ("synth-hash-01", "/workspace/synth-alpha"),
    ("synth-hash-02", "/workspace/synth-beta"),
    ("synth-hash-03", "/workspace/synth-gamma"),
    ("synth-hash-04", "/workspace/synth-delta"),
    ("synth-hash-05", "/workspace/synth-epsilon"),
    ("synth-hash-06", "/workspace/synth-zeta"),
    ("synth-hash-07", "/workspace/synth-eta"),
    ("synth-hash-08", "/workspace/synth-theta"),
    ("synth-hash-09", "/workspace/synth-iota"),
    ("synth-hash-10", "/workspace/synth-kappa"),
];

/// Isolated native preferences written alongside the fixture when requested.
#[derive(Clone, Debug)]
pub(crate) struct NativePreferencesSpec {
    pub(crate) theme: String,
    pub(crate) language: String,
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) ui_size: u8,
    pub(crate) ui_font: Option<String>,
}

impl Default for NativePreferencesSpec {
    fn default() -> Self {
        Self {
            theme: "light".into(),
            language: "zh".into(),
            width: 1280.0,
            height: 800.0,
            ui_size: 14,
            ui_font: None,
        }
    }
}

/// Metadata and paths for a materialized dense-overview fixture directory.
#[derive(Clone, Debug)]
pub(crate) struct DenseOverviewFixtureInfo {
    pub(crate) profiles: PathBuf,
    pub(crate) registry: PathBuf,
    pub(crate) usage_root: PathBuf,
    pub(crate) archive_db: PathBuf,
    pub(crate) provider_home: PathBuf,
    pub(crate) fixture_json: PathBuf,
    pub(crate) as_of: NaiveDate,
    pub(crate) trend_start: NaiveDate,
    pub(crate) active_heat_days: usize,
    pub(crate) quiet_heat_days: usize,
    pub(crate) bucket_rows: usize,
    pub(crate) session_rows: usize,
}

/// Validates that `root` is a safe isolated destination before writing fixture files.
///
/// Rejects relative paths, directories inside the repository checkout, the user home
/// directory, and any existing non-empty directory.
pub(crate) fn validate_destination_root(root: &Path) -> Result<(), String> {
    if !root.is_absolute() {
        return Err("destination directory must be an absolute path".into());
    }
    if let Some(repo_root) = Path::new(env!("CARGO_MANIFEST_DIR")).parent() {
        let normalized_root = normalize_for_prefix(root);
        let normalized_repo = normalize_for_prefix(repo_root);
        if normalized_root.starts_with(&normalized_repo) {
            return Err("refusing to write fixture inside repository checkout".into());
        }
    }
    if let Some(home) = dirs::home_dir()
        && normalize_for_prefix(root) == normalize_for_prefix(&home)
    {
        return Err("refusing to write fixture directly into home directory".into());
    }
    if root.exists() {
        if !root.is_dir() {
            return Err("destination exists and is not a directory".into());
        }
        let mut entries = fs::read_dir(root)
            .map_err(|err| format!("failed to inspect destination directory: {err}"))?;
        if entries.next().is_some() {
            return Err("refusing to overwrite non-empty directory".into());
        }
    }
    Ok(())
}

fn normalize_for_prefix(path: &Path) -> PathBuf {
    let mut tail = Vec::new();
    let mut current = path;
    loop {
        if current.exists() {
            let mut base = fs::canonicalize(current).unwrap_or_else(|_| current.to_path_buf());
            for component in tail.into_iter().rev() {
                base.push(component);
            }
            return strip_verbatim_and_normalize_case(base);
        }
        if let Some(name) = current.file_name() {
            tail.push(name.to_os_string());
            if let Some(parent) = current.parent() {
                current = parent;
                continue;
            }
        }
        return strip_verbatim_and_normalize_case(path.to_path_buf());
    }
}

fn strip_verbatim_and_normalize_case(path: PathBuf) -> PathBuf {
    let raw = path.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    if cfg!(windows) {
        PathBuf::from(stripped.to_ascii_lowercase())
    } else {
        PathBuf::from(stripped)
    }
}

/// Builds a fresh synthetic dense-overview fixture inside a temporary directory
/// and returns ready-to-use desktop `Services` for unit or GPUI shell tests.
pub(crate) fn build_in_tempdir() -> (
    tempfile::TempDir,
    RuntimeOwner,
    Services,
    DenseOverviewFixtureInfo,
) {
    let root = tempfile::tempdir().expect("tempdir for dense overview fixture");
    let as_of = Local::now().date_naive();
    let info = materialize_at(root.path(), as_of, None);
    let owner = RuntimeOwner::new().expect("runtime owner");
    let services = Services::new(
        owner.handle(),
        ConfigSource::Fixture {
            profiles: info.profiles.clone(),
            registry: info.registry.clone(),
            delay: StdDuration::ZERO,
        },
    )
    .with_insights_paths(InsightsPaths {
        usage_root: info.usage_root.clone(),
        archive_db: info.archive_db.clone(),
        provider_home: info.provider_home.clone(),
    });
    (root, owner, services, info)
}

/// Materializes an isolated synthetic dense-overview fixture anchored at `as_of`.
pub(crate) fn materialize_at(
    root: &Path,
    as_of: NaiveDate,
    preferences: Option<&NativePreferencesSpec>,
) -> DenseOverviewFixtureInfo {
    fs::create_dir_all(root).expect("create dense overview fixture root");
    let profiles = root.join("profiles.toml");
    let registry = root.join("config.toml");
    let usage_root = root.join("usage");
    let archive_db = root.join("archive.db");
    let provider_home = root.join("home");

    fs::write(&profiles, "").expect("write profiles.toml");
    fs::write(&registry, "").expect("write config.toml");
    fs::create_dir_all(&usage_root).expect("create usage root");
    fs::create_dir_all(&provider_home).expect("create provider home");

    let monday_offset = i64::from(as_of.weekday().num_days_from_monday());
    let this_monday = as_of - Duration::days(monday_offset);
    let trend_start = this_monday - Duration::weeks(52);

    let _app_paths = create_projection_db(&usage_root);
    let db_path = usage_root.join("llmusage.db");
    let mut conn = Connection::open(&db_path).expect("open dense fixture llmusage.db");

    let (active_heat_days, quiet_heat_days, bucket_rows) =
        seed_usage_buckets(&mut conn, trend_start, as_of);

    let sync_at = local_rfc3339_utc(as_of, 0, 5);
    for (src, _) in PRIMARY_SOURCES.iter().chain(SECONDARY_SOURCES.iter()) {
        seed_run_log(&conn, src, "recent", &sync_at);
        seed_run_log(&conn, src, "history", &sync_at);
        seed_source_file(&conn, src, "live");
    }
    drop(conn);

    let session_rows = seed_session_archive(&archive_db, root, as_of, &sync_at);

    if let Some(spec) = preferences {
        write_native_preferences(root, spec);
    }

    let launch_args = vec![
        "--fixture-profiles".to_string(),
        profiles.display().to_string(),
        "--fixture-registry".to_string(),
        registry.display().to_string(),
        "--insights-usage-root".to_string(),
        usage_root.display().to_string(),
        "--insights-archive-db".to_string(),
        archive_db.display().to_string(),
        "--insights-provider-home".to_string(),
        provider_home.display().to_string(),
    ];

    let fixture_json = root.join("fixture.json");
    let manifest = json!({
        "profiles": profiles,
        "registry": registry,
        "usage_root": usage_root,
        "archive_db": archive_db,
        "provider_home": provider_home,
        "launch_args": launch_args,
        "as_of": as_of.format("%Y-%m-%d").to_string(),
        "trend_start": trend_start.format("%Y-%m-%d").to_string(),
        "active_heat_days": active_heat_days,
        "quiet_heat_days": quiet_heat_days,
        "bucket_rows": bucket_rows,
        "session_rows": session_rows,
    });
    fs::write(
        &fixture_json,
        serde_json::to_string_pretty(&manifest).expect("serialize dense fixture manifest"),
    )
    .expect("write dense fixture.json");

    DenseOverviewFixtureInfo {
        profiles,
        registry,
        usage_root,
        archive_db,
        provider_home,
        fixture_json,
        as_of,
        trend_start,
        active_heat_days,
        quiet_heat_days,
        bucket_rows,
        session_rows,
    }
}

fn seed_usage_buckets(
    conn: &mut Connection,
    trend_start: NaiveDate,
    as_of: NaiveDate,
) -> (usize, usize, usize) {
    let tx = conn.transaction().expect("begin usage seed transaction");
    let total_days = (as_of - trend_start).num_days().max(0) as usize;
    let mut active_heat_days = 0usize;
    let mut quiet_heat_days = 0usize;
    let mut bucket_rows = 0usize;

    for day_idx in 0..=total_days {
        let date = trend_start + Duration::days(day_idx as i64);
        let days_ago = (as_of - date).num_days();

        // 最近 90 天保持 4 个主平台全部有记录，53 周早期保留约 1/13 的 L0 静默日以覆盖全部 5 档色阶。
        if days_ago >= 90 && day_idx % 13 == 6 {
            quiet_heat_days += 1;
            continue;
        }
        active_heat_days += 1;

        // 构造 4 档明显分离的非零日请求量级，确保四分位阈值 Q1 < Q2 < Q3 < max。
        let tier = (day_idx * 7 + (day_idx / 7) * 3) % 10;
        let base_events: i64 = match tier {
            0..=2 => 4 + (day_idx % 3) as i64,
            3..=5 => 16 + (day_idx % 7) as i64,
            6..=7 => 44 + (day_idx % 13) as i64,
            _ => 104 + (day_idx % 29) as i64,
        };

        if days_ago < 90 {
            let shares = [42_i64, 28, 18, 12];
            for (src_idx, (source, provider_label)) in PRIMARY_SOURCES.iter().enumerate() {
                let events = ((base_events * shares[src_idx]) / 100).max(1);
                let local_hour = if src_idx == 0 && day_idx % 2 == 0 {
                    14
                } else {
                    ((day_idx * 5 + src_idx * 7) % 24) as u32
                };
                let model = SYNTHETIC_MODELS[(day_idx + src_idx * 2) % SYNTHETIC_MODELS.len()];
                let (project_hash, project_label) =
                    SYNTHETIC_PROJECTS[(day_idx + src_idx) % SYNTHETIC_PROJECTS.len()];
                let bucket = build_bucket(
                    source,
                    provider_label,
                    model,
                    date,
                    local_hour,
                    project_hash,
                    project_label,
                    events,
                );
                seed_bucket(&tx, &bucket);
                bucket_rows += 1;
            }
            if day_idx % 2 == 0 {
                let (source, provider_label) =
                    SECONDARY_SOURCES[(day_idx / 2) % SECONDARY_SOURCES.len()];
                let local_hour = ((day_idx * 3 + 11) % 24) as u32;
                let model = SYNTHETIC_MODELS[(day_idx + 5) % SYNTHETIC_MODELS.len()];
                let (project_hash, project_label) =
                    SYNTHETIC_PROJECTS[(day_idx + 4) % SYNTHETIC_PROJECTS.len()];
                let bucket = build_bucket(
                    source,
                    provider_label,
                    model,
                    date,
                    local_hour,
                    project_hash,
                    project_label,
                    (base_events / 10).max(1),
                );
                seed_bucket(&tx, &bucket);
                bucket_rows += 1;
            }
        } else {
            let src_idx = day_idx % PRIMARY_SOURCES.len();
            let (source, provider_label) = PRIMARY_SOURCES[src_idx];
            let local_hour = ((day_idx * 5 + 3) % 24) as u32;
            let model = SYNTHETIC_MODELS[day_idx % SYNTHETIC_MODELS.len()];
            let (project_hash, project_label) =
                SYNTHETIC_PROJECTS[day_idx % SYNTHETIC_PROJECTS.len()];
            let bucket = build_bucket(
                source,
                provider_label,
                model,
                date,
                local_hour,
                project_hash,
                project_label,
                base_events,
            );
            seed_bucket(&tx, &bucket);
            bucket_rows += 1;
        }
    }

    tx.commit().expect("commit usage seed transaction");
    (active_heat_days, quiet_heat_days, bucket_rows)
}

#[allow(clippy::too_many_arguments)]
fn build_bucket(
    source: &str,
    provider_label: &str,
    model: &str,
    date: NaiveDate,
    local_hour: u32,
    project_hash: &str,
    project_label: &str,
    events: i64,
) -> SeedBucket {
    let input_tokens = events * 1_450;
    let cache_read_tokens = events * 3_200;
    let cache_creation_tokens = events * 320;
    let output_tokens = events * 520;
    let reasoning_output_tokens = events * 180;
    let total_tokens = input_tokens
        + cache_read_tokens
        + cache_creation_tokens
        + output_tokens
        + reasoning_output_tokens;
    let cost_with_cache_usd = events as f64 * 0.0185;
    let cost_without_cache_usd = events as f64 * 0.0290;
    SeedBucket {
        source: source.to_string(),
        provider_label: provider_label.to_string(),
        model: model.to_string(),
        hour_start: local_hour_start_utc(date, local_hour),
        project_hash: project_hash.to_string(),
        project_label: project_label.to_string(),
        project_ref: Some(project_label.to_string()),
        input_tokens,
        cache_read_tokens,
        cache_creation_tokens,
        output_tokens,
        reasoning_output_tokens,
        total_tokens,
        event_count: events,
        cost_with_cache_usd,
        cost_without_cache_usd,
        pricing_status: "priced".to_string(),
        pricing_source: Some("synthetic-catalog".to_string()),
        pricing_rate: Some("synthetic-v1".to_string()),
    }
}

fn local_hour_start_utc(date: NaiveDate, local_hour: u32) -> String {
    let naive = date
        .and_hms_opt(local_hour.min(23), 0, 0)
        .expect("valid local hour");
    let utc = Local
        .from_local_datetime(&naive)
        .earliest()
        .or_else(|| Local.from_local_datetime(&naive).latest())
        .map(|dt| dt.with_timezone(&Utc))
        .unwrap_or_else(|| Utc.from_utc_datetime(&naive));
    utc.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

fn local_rfc3339_utc(date: NaiveDate, local_hour: u32, local_min: u32) -> String {
    let naive = date
        .and_hms_opt(local_hour.min(23), local_min.min(59), 0)
        .expect("valid local datetime");
    let utc = Local
        .from_local_datetime(&naive)
        .earliest()
        .or_else(|| Local.from_local_datetime(&naive).latest())
        .map(|dt| dt.with_timezone(&Utc))
        .unwrap_or_else(|| Utc.from_utc_datetime(&naive));
    utc.to_rfc3339()
}

fn seed_session_archive(
    archive_db: &Path,
    root: &Path,
    as_of: NaiveDate,
    completed_at: &str,
) -> usize {
    let pool = database::create_pool(archive_db, None).expect("create archive pool");
    let mut conn = pool.get().expect("archive db connection");
    database::migrations::run_all_migrations(&conn, root).expect("run archive migrations");

    let platforms = ["claude", "codex", "grok", "opencode"];
    let offsets_days: [i64; 36] = [
        0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, // 近 7 日 14 条会话
        7, 8, 9, 9, 10, 11, 11, 12, 13, 13, // 前 7 日 10 条会话
        15, 18, 22, 26, 31, 38, 45, 54, 63, 72, 81, 88, // 30D/90D 区间 12 条会话
    ];

    for (index, days_ago) in offsets_days.iter().copied().enumerate() {
        let date = as_of - Duration::days(days_ago);
        let platform = platforms[index % platforms.len()];
        let (_, cwd) = SYNTHETIC_PROJECTS[index % SYNTHETIC_PROJECTS.len()];
        let stamp = local_rfc3339_utc(date, ((index * 3 + 9) % 22) as u32, 15);
        let archive_id = format!("synth-archive-{index:03}");
        let session_id = format!("synth-session-{index:03}");
        let title = format!("Synthetic session #{index:03}");
        let file_path = format!("/synthetic/sessions/{platform}/session-{index:03}.jsonl");
        conn.execute(
            r#"
            INSERT INTO usage_session_archive (
                archive_id, session_id, platform, title, cwd, file_path,
                source_variant, source_kind, source_member_id,
                message_count, user_message_count, assistant_message_count, tool_use_count,
                source_fidelity, created_at, updated_at, source_state, archived_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'synthetic', 'file', '', 16, 8, 8, 4, 'full', ?7, ?7, 'live', ?7)
            "#,
            params![archive_id, session_id, platform, title, cwd, file_path, stamp],
        )
        .expect("insert synthetic session archive row");
    }

    // 归档在截止日完整索引过一次，会话读数与周期对比才可用。
    let completed = DateTime::parse_from_rfc3339(completed_at)
        .expect("archive completion time")
        .with_timezone(&Utc);
    let tx = conn.transaction().expect("archive completion transaction");
    usage_repo::ensure_session_index_record(&tx).expect("archive index record");
    usage_repo::save_session_index_completion(&tx, completed).expect("archive completion");
    tx.commit().expect("commit archive completion");

    offsets_days.len()
}

fn write_native_preferences(root: &Path, spec: &NativePreferencesSpec) {
    let dir = root.join("desktop-gpui");
    fs::create_dir_all(&dir).expect("create desktop-gpui preferences dir");
    let mut payload = json!({
        "version": 1,
        "environment": "local",
        "theme": spec.theme,
        "language": spec.language,
        "confirm_quit": false,
        "ui_font_size": spec.ui_size,
        "mono_font_size": 12,
        "window": {
            "x": 80.0,
            "y": 60.0,
            "width": spec.width,
            "height": spec.height,
            "maximized": false
        }
    });
    if let Some(font) = &spec.ui_font
        && let Some(obj) = payload.as_object_mut()
    {
        obj.insert("ui_font".into(), json!(font));
    }
    fs::write(
        dir.join("preferences.json"),
        serde_json::to_string_pretty(&payload).expect("serialize dense fixture preferences"),
    )
    .expect("write dense fixture preferences.json");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::overview::model::{heat_bucket, heat_thresholds};
    use crate::runtime::insights::{InsightsRequests, SessionScope, data_status::UsageDataStatus};
    use ccr_app::runtime::{Completion, Platform, RequestKey, TaskEvent};
    use std::collections::BTreeSet;

    #[test]
    fn validate_destination_root_rejects_relative_repo_home_and_non_empty_dirs() {
        assert!(validate_destination_root(Path::new("relative/dir")).is_err());

        let repo_inside = Path::new(env!("CARGO_MANIFEST_DIR")).join("tmp-fixture");
        assert!(validate_destination_root(&repo_inside).is_err());

        if let Some(home) = dirs::home_dir() {
            assert!(validate_destination_root(&home).is_err());
        }

        let dir = tempfile::tempdir().expect("tempdir");
        assert!(validate_destination_root(dir.path()).is_ok());

        fs::write(dir.path().join("existing.txt"), "keep").expect("write sentinel");
        assert!(validate_destination_root(dir.path()).is_err());
    }

    #[test]
    fn dense_fixture_populates_all_ranges_heat_levels_distributions_and_manifest() {
        let (_root, owner, services, info) = build_in_tempdir();
        let requests = InsightsRequests::new(&services);
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");

        for days in [7_u16, 30, 90] {
            let key = RequestKey {
                environment: requests.environment(),
                platform: Platform::Claude,
                generation: u64::from(days),
                request_id: u64::from(days),
            };
            let mut sub = requests
                .load_workbench(key, days)
                .expect("admit workbench load");
            let report = rt.block_on(async {
                while let Some(event) = sub.next().await {
                    if let TaskEvent::Terminal(result) = event
                        && let Completion::Success(report) = result.as_ref()
                    {
                        return report.clone();
                    }
                }
                panic!("workbench load did not finish successfully for {days}D");
            });

            assert_eq!(report.window_days, days);
            assert_eq!(report.days.len(), usize::from(days));
            // 四个主要来源每天都有记录，另有没有平台色的来源供图表合并。
            for id in ["claude", "codex", "antigravity", "opencode"] {
                let source = report
                    .platforms
                    .iter()
                    .find(|source| source.id == id)
                    .unwrap_or_else(|| panic!("{id} in {days}D"));
                assert!(
                    source.requests_by_day.iter().all(|requests| *requests > 0),
                    "every day in {days}D must have {id}"
                );
            }
            assert!(
                report.platforms.len() > 4,
                "{days}D must include secondary sources"
            );
            assert!(
                matches!(report.recorded_cost, ccr_usage::RecordedCost::Known(cost) if cost > 0.0)
            );
            assert!(report.sessions_indexed);
            assert!(report.session_count.is_some_and(|count| count > 0));
            assert_eq!(report.session_scope, SessionScope::Window);
            if days == 7 {
                // 近 7 日 14 条，前 7 日 10 条。
                assert_eq!(
                    (report.session_count, report.previous_session_count),
                    (Some(14), Some(10))
                );
            }
            if days == 90 {
                let activity = report.activity.as_ref().expect("activity snapshot");
                assert!(
                    activity.daily.len() >= 300,
                    "expected >= 300 active days across 53 weeks, got {}",
                    activity.daily.len()
                );
                let active_values: Vec<i64> = activity.daily.iter().map(|d| d.requests).collect();
                let thresholds = heat_thresholds(active_values.clone());
                let mut levels = BTreeSet::new();
                for &requests in &active_values {
                    levels.insert(heat_bucket(requests, thresholds));
                }
                assert_eq!(
                    levels,
                    BTreeSet::from([1_u8, 2, 3, 4]),
                    "all 4 active heat levels must appear"
                );
                assert!(
                    info.quiet_heat_days > 0,
                    "expected quiet L0 days in 53-week window"
                );
                assert!(
                    activity.hourly.iter().all(|&count| count > 0),
                    "all 24 hourly buckets should be populated"
                );
                assert!(
                    activity.weekday.iter().all(|&count| count > 0),
                    "all 7 weekday buckets should be populated"
                );
                assert!(activity.models.len() >= 8);
                assert!(activity.projects.len() >= 8);
                assert!(activity.agents.len() >= 5);
                assert!(activity.last_7_days.sessions > 0);
                assert!(activity.previous_7_days.sessions > 0);
            }
        }

        let status = requests.read_usage_status().expect("usage data status");
        assert!(
            matches!(&status, UsageDataStatus::Known(reading) if !reading.stale),
            "fixture sync should be fresh: {status:?}"
        );

        let manifest_text = fs::read_to_string(&info.fixture_json).expect("read fixture.json");
        let manifest: serde_json::Value =
            serde_json::from_str(&manifest_text).expect("parse fixture.json");
        for key in [
            "profiles",
            "registry",
            "usage_root",
            "archive_db",
            "provider_home",
            "launch_args",
        ] {
            assert!(
                manifest.get(key).is_some(),
                "fixture.json missing key {key}"
            );
        }
        owner.shutdown();
    }

    #[test]
    #[ignore = "creates an isolated synthetic dense-overview fixture directory for native Windows release runs"]
    fn prepare_native_dense_overview_fixture() {
        let root = PathBuf::from(
            std::env::var("CCR_DENSE_OVERVIEW_FIXTURE_ROOT")
                .expect("set CCR_DENSE_OVERVIEW_FIXTURE_ROOT to an absolute destination directory"),
        );
        validate_destination_root(&root).unwrap_or_else(|err| panic!("{err}"));

        let theme = std::env::var("CCR_DENSE_OVERVIEW_FIXTURE_THEME")
            .ok()
            .filter(|v| v == "light" || v == "dark")
            .unwrap_or_else(|| "light".into());
        let language = std::env::var("CCR_DENSE_OVERVIEW_FIXTURE_LANG")
            .ok()
            .filter(|v| v == "zh" || v == "en")
            .unwrap_or_else(|| "zh".into());
        let width = std::env::var("CCR_DENSE_OVERVIEW_FIXTURE_WIDTH")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(1280.0);
        let height = std::env::var("CCR_DENSE_OVERVIEW_FIXTURE_HEIGHT")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(800.0);
        let ui_size = std::env::var("CCR_DENSE_OVERVIEW_FIXTURE_UI_SIZE")
            .ok()
            .and_then(|v| v.parse::<u8>().ok())
            .filter(|&size| (12..=20).contains(&size))
            .unwrap_or(14);
        let ui_font = std::env::var("CCR_DENSE_OVERVIEW_FIXTURE_UI_FONT")
            .ok()
            .filter(|v| !v.trim().is_empty());

        let prefs = NativePreferencesSpec {
            theme,
            language,
            width,
            height,
            ui_size,
            ui_font,
        };
        let as_of = Local::now().date_naive();
        let info = materialize_at(&root, as_of, Some(&prefs));
        println!("fixture_json={}", info.fixture_json.display());
        println!(
            "summary: as_of={} trend_start={} active_heat_days={} quiet_heat_days={} bucket_rows={} session_rows={}",
            info.as_of,
            info.trend_start,
            info.active_heat_days,
            info.quiet_heat_days,
            info.bucket_rows,
            info.session_rows,
        );
        println!(
            "launch_args: --fixture-profiles \"{}\" --fixture-registry \"{}\" --insights-usage-root \"{}\" --insights-archive-db \"{}\" --insights-provider-home \"{}\"",
            info.profiles.display(),
            info.registry.display(),
            info.usage_root.display(),
            info.archive_db.display(),
            info.provider_home.display(),
        );
    }
}
