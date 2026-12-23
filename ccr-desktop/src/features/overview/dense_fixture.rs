//! Reusable synthetic dense-overview fixture for unit/shell tests and native Windows benchmarks.
//!
//! 合成全量运行概览夹具：覆盖最近 7D / 30D / 90D 逐日 4 主平台 + 3 次平台多来源用量、
//! 满 53 周活动热力图（同时出现 0 与 1–4 全部四档非零色阶）、24 小时与 7 星期分布、
//! 10 个合成模型与 10 个合成项目排行、新鲜同步时间戳及会话归档读数。全部数据为纯合成
//! 内容，不含任何真实用户路径、正文或凭据。
//!
//! # 变体
//!
//! `CCR_DENSE_OVERVIEW_FIXTURE_VARIANT` 选择数据情况，不设置时为 `dense`，未知取值直接报错：
//!
//! | 取值 | 用量 | 用量数据状态 | 会话归档 |
//! | --- | --- | --- | --- |
//! | `dense` | 四个主要来源逐日有记录，另有 Grok、Kimi、Pi | 今天同步成功 | 今天完整索引 |
//! | `single-day` | 只有今天有记录（四个主要来源） | 今天同步成功 | 今天完整索引，会话也只在今天 |
//! | `many-sources` | 九个来源逐日有记录：六行加“其余 3 个来源” | 今天同步成功 | 今天完整索引 |
//! | `all-platforms` | 只有五个工作台平台，逐日都有记录 | 今天同步成功 | 今天完整索引 |
//! | `stale-archive` | 同 `dense` | 今天同步成功 | 45 天前完整索引：7D/30D 未更新，90D 只覆盖部分范围 |
//! | `interrupted-sync` | 同 `dense` | 昨天成功过，之后的一次未正常结束 | 今天完整索引 |
//!
//! 在 `ccr-desktop` 目录生成（目标目录须为仓库外的绝对路径，且为空或不存在）：
//!
//! ```powershell
//! $env:CCR_DENSE_OVERVIEW_FIXTURE_ROOT = "<隔离临时目录>"
//! $env:CCR_DENSE_OVERVIEW_FIXTURE_VARIANT = "stale-archive"
//! python scripts/desktop.py cargo test --locked --lib prepare_native_dense_overview_fixture -- --ignored --nocapture
//! ```
//!
//! 可选的 `CCR_DENSE_OVERVIEW_FIXTURE_{THEME,LANG,WIDTH,HEIGHT,UI_SIZE,UI_FONT}` 写入隔离偏好；
//! 命令最后打印 `launch_args`，即启动该目录所需的参数。日期以生成当天为准，隔天须重新生成。
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::runtime::insights::InsightsPaths;
use crate::runtime::{ConfigSource, Services};
use ccr_app::runtime::RuntimeOwner;
use ccr_db::database::{self, repositories::usage_repo};
use ccr_usage::fixtures::{
    SeedBucket, create_projection_db, seed_bucket, seed_run, seed_run_log, seed_source_file,
    seed_worker_lock,
};
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, TimeZone, Utc};
use rusqlite::{Connection, params};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration as StdDuration;

/// 最近 90 天逐日有记录的来源：id、提供方、占当日基准请求数的百分比。
type DailySource = (&'static str, &'static str, i64);

const PRIMARY_SOURCES: [DailySource; 4] = [
    ("claude", "anthropic", 42),
    ("codex", "openai", 28),
    ("antigravity", "google", 18),
    ("opencode", "opencode", 12),
];

const WORKBENCH_SOURCES: [DailySource; 5] = [
    ("claude", "anthropic", 34),
    ("codex", "openai", 24),
    ("grok", "xai", 18),
    ("antigravity", "google", 14),
    ("opencode", "opencode", 10),
];

const MANY_SOURCES: [DailySource; 9] = [
    ("claude", "anthropic", 60),
    ("codex", "openai", 48),
    ("antigravity", "google", 36),
    ("opencode", "opencode", 30),
    ("grok", "xai", 26),
    ("kimi_code", "moonshot", 22),
    ("pi", "pi", 16),
    ("zcode", "zhipu", 12),
    ("deepseek_harness", "deepseek", 8),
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

/// Which data situation the fixture reproduces; see the module documentation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Variant {
    Dense,
    SingleDay,
    ManySources,
    AllPlatforms,
    StaleArchive,
    InterruptedSync,
}

impl Variant {
    const ALL: [Self; 6] = [
        Self::Dense,
        Self::SingleDay,
        Self::ManySources,
        Self::AllPlatforms,
        Self::StaleArchive,
        Self::InterruptedSync,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Dense => "dense",
            Self::SingleDay => "single-day",
            Self::ManySources => "many-sources",
            Self::AllPlatforms => "all-platforms",
            Self::StaleArchive => "stale-archive",
            Self::InterruptedSync => "interrupted-sync",
        }
    }

    fn parse(raw: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|variant| variant.id() == raw)
            .ok_or_else(|| {
                let known = Self::ALL.map(Self::id).join(", ");
                format!("unknown fixture variant {raw:?}, expected one of: {known}")
            })
    }

    fn daily_sources(self) -> &'static [DailySource] {
        match self {
            Self::ManySources => &MANY_SOURCES,
            Self::AllPlatforms => &WORKBENCH_SOURCES,
            _ => &PRIMARY_SOURCES,
        }
    }

    /// 隔日出现的次要来源；它们只属于密集数据。
    fn has_occasional_sources(self) -> bool {
        matches!(
            self,
            Self::Dense | Self::StaleArchive | Self::InterruptedSync
        )
    }

    /// 最近一次完整索引距今天数；会话也整体前移同样天数，不出现索引之后的会话。
    fn archive_age_days(self) -> i64 {
        if self == Self::StaleArchive { 45 } else { 0 }
    }
}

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

/// Builds a fresh synthetic overview fixture inside a temporary directory
/// and returns ready-to-use desktop `Services` for unit or GPUI shell tests.
pub(crate) fn build_in_tempdir(
    variant: Variant,
) -> (
    tempfile::TempDir,
    RuntimeOwner,
    Services,
    DenseOverviewFixtureInfo,
) {
    let root = tempfile::tempdir().expect("tempdir for dense overview fixture");
    let as_of = Local::now().date_naive();
    let info = materialize_at(root.path(), as_of, variant, None);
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
    variant: Variant,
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
        seed_usage_buckets(&mut conn, trend_start, as_of, variant);

    seed_sync_records(&conn, as_of, variant);
    drop(conn);

    let session_rows = seed_session_archive(&archive_db, root, as_of, variant);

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
        "variant": variant.id(),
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

fn seed_sync_records(conn: &Connection, as_of: NaiveDate, variant: Variant) {
    let yesterday = as_of - Duration::days(1);
    let interrupted = variant == Variant::InterruptedSync;
    let sync_at = if interrupted {
        local_rfc3339_utc(yesterday, 20, 5)
    } else {
        local_rfc3339_utc(as_of, 0, 5)
    };
    let occasional = SECONDARY_SOURCES
        .iter()
        .filter(|_| variant.has_occasional_sources())
        .map(|(source, _)| *source);
    for source in variant
        .daily_sources()
        .iter()
        .map(|(source, _, _)| *source)
        .chain(occasional)
    {
        seed_run_log(conn, source, "recent", &sync_at);
        seed_run_log(conn, source, "history", &sync_at);
        seed_source_file(conn, source, "live");
    }
    if interrupted {
        // 进程中途退出：记录仍是“运行中”，锁的租约昨天就已到期，与生成和打开的时刻无关。
        let started_at = local_rfc3339_utc(yesterday, 21, 0);
        seed_run(conn, "sync", "running", &started_at, None);
        seed_worker_lock(conn, &started_at, &local_rfc3339_utc(yesterday, 21, 5));
    }
}

fn seed_usage_buckets(
    conn: &mut Connection,
    trend_start: NaiveDate,
    as_of: NaiveDate,
    variant: Variant,
) -> (usize, usize, usize) {
    let tx = conn.transaction().expect("begin usage seed transaction");
    let total_days = (as_of - trend_start).num_days().max(0) as usize;
    let mut active_heat_days = 0usize;
    let mut quiet_heat_days = 0usize;
    let mut bucket_rows = 0usize;

    for day_idx in 0..=total_days {
        let date = trend_start + Duration::days(day_idx as i64);
        let days_ago = (as_of - date).num_days();

        // 最近 90 天主要来源逐日有记录，53 周早期保留约 1/13 的 L0 静默日以覆盖全部 5 档色阶。
        let quiet = if variant == Variant::SingleDay {
            days_ago > 0
        } else {
            days_ago >= 90 && day_idx % 13 == 6
        };
        if quiet {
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
            for (src_idx, (source, provider_label, share)) in
                variant.daily_sources().iter().enumerate()
            {
                let events = ((base_events * share) / 100).max(1);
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
            if variant.has_occasional_sources() && day_idx % 2 == 0 {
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
            let (source, provider_label, _) = PRIMARY_SOURCES[src_idx];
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
    variant: Variant,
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

    let indexed_on = as_of - Duration::days(variant.archive_age_days());
    let single_day = variant == Variant::SingleDay;
    let offsets: Vec<i64> = offsets_days
        .into_iter()
        .filter(|days_ago| !single_day || *days_ago == 0)
        .collect();
    for (index, days_ago) in offsets.iter().copied().enumerate() {
        let date = indexed_on - Duration::days(days_ago);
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

    // 完整索引的日期决定会话读数是数字、部分覆盖还是未更新。
    let completed = DateTime::parse_from_rfc3339(&local_rfc3339_utc(indexed_on, 0, 5))
        .expect("archive completion time")
        .with_timezone(&Utc);
    let tx = conn.transaction().expect("archive completion transaction");
    usage_repo::ensure_session_index_record(&tx).expect("archive index record");
    usage_repo::save_session_index_completion(&tx, completed).expect("archive completion");
    tx.commit().expect("commit archive completion");

    offsets.len()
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
    use crate::features::data_status::{SessionArchiveCopy, UsageStatusCopy};
    use crate::features::overview::model::{OverviewReadModel, heat_bucket, heat_thresholds};
    use crate::locales::Language;
    use crate::runtime::insights::{InsightsRequests, SessionScope, WorkbenchReport};
    use ccr_app::runtime::{Completion, Platform, RequestKey, TaskEvent, TaskSubscription};
    use std::collections::BTreeSet;
    use std::sync::Arc;

    /// 用真实 SQLite 读取一个变体，方式与概览相同。
    struct Loaded {
        _root: tempfile::TempDir,
        owner: Option<RuntimeOwner>,
        requests: InsightsRequests,
        info: DenseOverviewFixtureInfo,
    }

    impl Loaded {
        fn new(variant: Variant) -> Self {
            let (root, owner, services, info) = build_in_tempdir(variant);
            Self {
                _root: root,
                owner: Some(owner),
                requests: InsightsRequests::new(&services),
                info,
            }
        }

        fn key(&self, id: u16) -> RequestKey {
            RequestKey {
                environment: self.requests.environment(),
                platform: Platform::Claude,
                generation: u64::from(id),
                request_id: u64::from(id),
            }
        }

        fn report(&self, days: u16) -> Arc<WorkbenchReport> {
            let subscription = self.requests.load_workbench(self.key(days), days);
            settle(subscription.expect("admit workbench load"))
        }

        /// 页头两处数据状态的文字与是否带警示圆点：用量在前，会话归档在后。
        fn status_lines(&self, days: u16) -> [(String, bool); 2] {
            let usage = settle(
                self.requests
                    .load_usage_status(self.key(1))
                    .expect("admit usage status"),
            );
            let archive = settle(
                self.requests
                    .load_session_archive_status(self.key(2))
                    .expect("admit archive status"),
            );
            let usage = UsageStatusCopy::new(&usage, Language::Chinese, "");
            let clock = self.requests.report_clock();
            let archive = SessionArchiveCopy::new(archive, clock, days, Language::Chinese, "");
            [
                (
                    usage.line.expect("usage status line").to_string(),
                    usage.warning,
                ),
                (archive.line.to_string(), archive.warning),
            ]
        }

        fn day(&self, days_ago: i64) -> NaiveDate {
            self.info.as_of - Duration::days(days_ago)
        }

        /// 用量刚同步、归档刚索引：两处状态都不警示。
        fn assert_up_to_date(&self) {
            let today = self.day(0).format("%m-%d");
            for days in [7, 30, 90] {
                assert_eq!(
                    self.status_lines(days),
                    [
                        (format!("上次成功同步（任意来源）{today} 00:05"), false),
                        (format!("会话归档上次完整索引 {today} 00:05"), false),
                    ],
                    "{days}D"
                );
            }
        }
    }

    impl Drop for Loaded {
        fn drop(&mut self) {
            if let Some(owner) = self.owner.take() {
                owner.shutdown();
            }
        }
    }

    fn settle<T: Clone + Send + Sync + 'static, E: Send + Sync + 'static>(
        mut subscription: TaskSubscription<T, E>,
    ) -> T {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        rt.block_on(async {
            while let Some(event) = subscription.next().await {
                if let TaskEvent::Terminal(result) = event
                    && let Completion::Success(value) = result.as_ref()
                {
                    return value.clone();
                }
            }
            panic!("fixture read did not succeed");
        })
    }

    /// 平台对比的行、合计行与“没有记录”一行。
    fn platform_lines(report: &WorkbenchReport) -> (Vec<String>, Option<String>, Option<String>) {
        let list = OverviewReadModel::build(report, Language::Chinese, "").platforms;
        (
            list.rows.iter().map(|row| row.source.to_string()).collect(),
            list.rest.map(|rest| rest.title.to_string()),
            list.unrecorded.map(|line| line.to_string()),
        )
    }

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
        let loaded = Loaded::new(Variant::Dense);
        let info = &loaded.info;
        for days in [7_u16, 30, 90] {
            let report = loaded.report(days);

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

        loaded.assert_up_to_date();

        let manifest_text = fs::read_to_string(&info.fixture_json).expect("read fixture.json");
        let manifest: serde_json::Value =
            serde_json::from_str(&manifest_text).expect("parse fixture.json");
        assert_eq!(manifest["variant"], "dense");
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
    }

    #[test]
    fn variant_names_round_trip_and_unknown_names_are_rejected() {
        for variant in Variant::ALL {
            assert_eq!(Variant::parse(variant.id()), Ok(variant));
        }
        let error = Variant::parse("stale").expect_err("unknown variant");
        assert!(error.contains("stale-archive"), "{error}");
    }

    #[test]
    fn single_day_variant_records_only_the_report_date() {
        let loaded = Loaded::new(Variant::SingleDay);
        loaded.assert_up_to_date();
        for days in [7_u16, 30, 90] {
            let report = loaded.report(days);
            let mut daily = vec![0; usize::from(days)];
            for platform in &report.platforms {
                for (sum, requests) in daily.iter_mut().zip(&platform.requests_by_day) {
                    *sum += requests;
                }
            }
            let (today, earlier) = daily.split_last().expect("report days");
            assert_eq!(*today, report.requests, "{days}D");
            assert!(*today > 0 && earlier.iter().all(|requests| *requests == 0));
            let model = OverviewReadModel::build(&report, Language::Chinese, "");
            assert_eq!(
                model.chart.coverage.as_deref(),
                Some(format!("{days} 天中 1 天有记录").as_str())
            );
            assert_eq!(model.kpis.requests.note.text, "上一周期无记录");
            assert_eq!(report.session_count, Some(2), "{days}D");
            let activity = report.activity.as_ref().expect("activity snapshot");
            assert_eq!(activity.daily.len(), 1);
        }
    }

    #[test]
    fn many_sources_variant_fills_the_rows_and_the_totals_row() {
        let loaded = Loaded::new(Variant::ManySources);
        loaded.assert_up_to_date();
        for days in [7_u16, 30, 90] {
            let report = loaded.report(days);
            assert_eq!(report.platforms.len(), 9, "{days}D");
            let (rows, rest, unrecorded) = platform_lines(&report);
            assert_eq!(
                rows,
                [
                    "claude",
                    "codex",
                    "antigravity",
                    "opencode",
                    "grok",
                    "kimi_code"
                ],
                "{days}D"
            );
            assert_eq!(rest.as_deref(), Some("其余 3 个来源"));
            assert_eq!(unrecorded, None);
        }
    }

    #[test]
    fn all_platforms_variant_records_only_the_five_workbench_platforms() {
        let loaded = Loaded::new(Variant::AllPlatforms);
        loaded.assert_up_to_date();
        for days in [7_u16, 30, 90] {
            let report = loaded.report(days);
            assert!(
                report
                    .platforms
                    .iter()
                    .all(|platform| platform.requests_by_day.iter().all(|value| *value > 0)),
                "{days}D"
            );
            let (rows, rest, unrecorded) = platform_lines(&report);
            assert_eq!(
                rows,
                ["claude", "codex", "grok", "antigravity", "opencode"],
                "{days}D"
            );
            assert_eq!((rest, unrecorded), (None, None));
        }
    }

    #[test]
    fn stale_archive_variant_is_out_of_date_for_the_short_ranges_only() {
        let loaded = Loaded::new(Variant::StaleArchive);
        let indexed_on = loaded.day(45);
        for days in [7_u16, 30] {
            let report = loaded.report(days);
            assert_eq!(report.session_scope, SessionScope::Stale(Some(indexed_on)));
            let sessions = OverviewReadModel::build(&report, Language::Chinese, "")
                .kpis
                .sessions;
            assert_eq!(sessions.reading, "未更新");
            assert_eq!(sessions.note.text, format!("上次完整索引 {indexed_on}"));
            assert!(sessions.note.sessions_link.is_some());
            let [usage, archive] = loaded.status_lines(days);
            assert!(!usage.1, "{usage:?}");
            assert!(archive.0.starts_with("会话归档未更新"), "{archive:?}");
            assert!(archive.1);
        }
        let report = loaded.report(90);
        assert_eq!(report.session_scope, SessionScope::Through(indexed_on));
        // 45 天前起的 30 条落在 90 天内，其余 6 条更早。
        assert_eq!(report.session_count, Some(30));
        assert!(!loaded.status_lines(90)[1].1);
    }

    #[test]
    fn interrupted_sync_variant_reports_the_unfinished_run() {
        let loaded = Loaded::new(Variant::InterruptedSync);
        let yesterday = loaded.day(1).format("%m-%d");
        let [usage, archive] = loaded.status_lines(7);
        assert_eq!(
            usage,
            (
                format!(
                    "上次同步未正常结束 · 上次成功同步（任意来源）{yesterday} 20:05 · \
                     较新的用量可能不完整"
                ),
                true
            )
        );
        assert!(!archive.1, "{archive:?}");
        assert!(loaded.report(7).requests > 0);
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
        let variant = match std::env::var("CCR_DENSE_OVERVIEW_FIXTURE_VARIANT") {
            Ok(raw) => Variant::parse(&raw).unwrap_or_else(|err| panic!("{err}")),
            Err(_) => Variant::Dense,
        };
        let as_of = Local::now().date_naive();
        let info = materialize_at(&root, as_of, variant, Some(&prefs));
        println!("fixture_json={}", info.fixture_json.display());
        println!(
            "summary: variant={} as_of={} trend_start={} active_heat_days={} quiet_heat_days={} bucket_rows={} session_rows={}",
            variant.id(),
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
