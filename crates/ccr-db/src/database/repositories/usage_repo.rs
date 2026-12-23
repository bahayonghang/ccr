// Usage tracking repository
// Handles CRUD operations for usage sources and records

use ccr_types::ModelRateCatalog;
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

fn parse_datetime(value: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value)
        .map(|value| value.with_timezone(&Utc))
        .unwrap_or_else(|_| Utc::now())
}

/// Stable opaque identity for a provider-owned archived source.
///
/// The physical path stays private in SQLite and must never be embedded in the
/// renderer-visible archive id.
pub fn agent_session_archive_id(platform: &str, file_path: &str, member_id: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(platform.as_bytes());
    hasher.update([0]);
    hasher.update(file_path.as_bytes());
    hasher.update([0]);
    hasher.update(member_id.as_bytes());
    let digest = hasher.finalize();
    let suffix = digest[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!("as-{suffix}")
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum UsageSourceState {
    #[default]
    Live,
    Missing,
    DeletedByUser,
}

impl UsageSourceState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Missing => "missing",
            Self::DeletedByUser => "deleted_by_user",
        }
    }

    fn from_raw(value: &str) -> Self {
        match value {
            "missing" => Self::Missing,
            "deleted_by_user" => Self::DeletedByUser,
            _ => Self::Live,
        }
    }
}

/// Usage source - tracks imported files with offsets
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageSource {
    pub id: String,
    pub platform: String,
    pub file_path: String,
    pub file_hash: String,
    pub last_offset: i64,
    pub source_state: UsageSourceState,
    pub file_size: Option<i64>,
    pub modified_at: Option<DateTime<Utc>>,
    pub last_seen_at: Option<DateTime<Utc>>,
    pub raw_deleted_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
}

impl UsageSource {
    fn from_row(row: &Row<'_>) -> Result<Self, rusqlite::Error> {
        let updated_at_str: String = row.get(10)?;
        let updated_at = DateTime::parse_from_rfc3339(&updated_at_str)
            .map(|dt| dt.with_timezone(&Utc))
            .unwrap_or_else(|_| Utc::now());
        let modified_at = row
            .get::<_, Option<String>>(7)?
            .and_then(|value| DateTime::parse_from_rfc3339(&value).ok())
            .map(|dt| dt.with_timezone(&Utc));
        let last_seen_at = row
            .get::<_, Option<String>>(8)?
            .and_then(|value| DateTime::parse_from_rfc3339(&value).ok())
            .map(|dt| dt.with_timezone(&Utc));
        let raw_deleted_at = row
            .get::<_, Option<String>>(9)?
            .and_then(|value| DateTime::parse_from_rfc3339(&value).ok())
            .map(|dt| dt.with_timezone(&Utc));

        Ok(Self {
            id: row.get(0)?,
            platform: row.get(1)?,
            file_path: row.get(2)?,
            file_hash: row.get(3)?,
            last_offset: row.get(4)?,
            source_state: UsageSourceState::from_raw(&row.get::<_, String>(5)?),
            file_size: row.get(6)?,
            modified_at,
            last_seen_at,
            raw_deleted_at,
            updated_at,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageSourceStateCounts {
    pub live: i64,
    pub missing: i64,
    pub deleted_by_user: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageHistoryCursor {
    pub platform: String,
    pub recent_window_days: i64,
    pub last_history_file_path: Option<String>,
    pub last_history_file_modified_at: Option<DateTime<Utc>>,
    pub last_history_offset: i64,
    pub recent_completed_at: Option<DateTime<Utc>>,
    pub history_completed_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageCodexCheckpoint {
    pub source_id: String,
    pub session_id: String,
    pub project_path: String,
    pub model: Option<String>,
    pub last_line_number: i64,
    pub input_tokens: i64,
    pub cached_input_tokens: i64,
    pub output_tokens: i64,
    pub prefers_turn_completed: bool,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageSessionArchiveEntry {
    pub archive_id: String,
    pub session_id: String,
    pub platform: String,
    pub title: Option<String>,
    pub cwd: String,
    pub file_path: String,
    pub file_hash: Option<String>,
    pub source_variant: String,
    pub source_kind: String,
    pub source_member_id: String,
    pub source_size: Option<i64>,
    pub source_mtime_ns: Option<i64>,
    pub source_stat_hash: Option<String>,
    pub message_count: i64,
    pub user_message_count: i64,
    pub assistant_message_count: i64,
    pub tool_use_count: i64,
    pub source_fidelity: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub source_state: UsageSourceState,
    pub last_seen_at: Option<DateTime<Utc>>,
    pub raw_deleted_at: Option<DateTime<Utc>>,
    pub archived_at: DateTime<Utc>,
}

/// Return the provider fingerprint before any archive member summary tags.
pub fn raw_session_fingerprint(stat_hash: &str) -> &str {
    stat_hash.split_once(':').map_or(stat_hash, |(raw, _)| raw)
}

/// An independent version tag in an archive member's `source_stat_hash`.
#[derive(Debug, Clone, Copy)]
pub struct SessionSummaryVersion(&'static str);

impl SessionSummaryVersion {
    /// The summary uses last-activity timestamps.
    pub const ACTIVITY_V2: Self = Self("activity-v2");
    /// The JSON reader recognizes tool results, including roleless Codex outputs.
    pub const TOOL_RESULTS_V1: Self = Self("tool-results-v1");
    // v4–v7 都带 v4，v8 起各自只带一个标记。旧标记仅用于识别保留了活动时间的历史行。
    const LEGACY_ACTIVITY_GLOB: &'static str = "*:transcript-v[489]:*";
    const LEGACY_ACTIVITY_TEENS_GLOB: &'static str = "*:transcript-v1[0-4]:*";
    /// Current projection of visible messages, tool ownership, clocks and searchable metadata.
    pub const TRANSCRIPT: Self = Self("transcript-v15");
    /// The summary counts distinct displayable messages.
    pub const DISPLAY_V1: Self = Self("display-v1");

    /// Match an exact tag after the raw fingerprint, regardless of tag order.
    pub fn is_present(self, stat_hash: &str) -> bool {
        stat_hash
            .split_once(':')
            .is_some_and(|(raw, tags)| !raw.is_empty() && tags.split(':').any(|tag| tag == self.0))
    }

    /// Append this tag once, leaving the raw fingerprint and other tags intact.
    pub fn append_to(self, stat_hash: &mut String) {
        if !self.is_present(stat_hash) {
            stat_hash.push(':');
            stat_hash.push_str(self.0);
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSessionArchiveRow {
    pub archive_id: String,
    pub session_id: String,
    pub platform: String,
    pub source_variant: String,
    pub title: Option<String>,
    pub cwd: String,
    pub message_count: i64,
    pub user_message_count: i64,
    pub assistant_message_count: i64,
    pub tool_use_count: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub source_state: UsageSourceState,
    pub source_fidelity: String,
    /// False when the stored update may be a legacy removal clock, not activity.
    #[serde(skip)]
    pub activity_known: bool,
    /// The archive used display identities rather than adding overlapping role counts.
    #[serde(skip)]
    pub has_display_counts: bool,
}

impl AgentSessionArchiveRow {
    /// Indexed messages and the tool-related subset for a verified full snapshot.
    pub fn indexed_counts(&self) -> Option<(u32, u32)> {
        if !self.has_display_counts || self.source_fidelity != "full" {
            return None;
        }
        let messages = u32::try_from(self.message_count).ok()?;
        let users = u32::try_from(self.user_message_count).ok()?;
        let assistants = u32::try_from(self.assistant_message_count).ok()?;
        let tools = u32::try_from(self.tool_use_count).ok()?;
        // 每条消息只有一个发言角色，但工具相关标记可以与角色重叠。
        (users.checked_add(assistants)? <= messages && tools <= messages)
            .then_some((messages, tools))
    }
}

/// Provider policy shared by literal title search and the returned page.
pub type SessionTitleProjection = fn(&str, Option<&str>) -> String;

#[derive(Debug, Clone, Default)]
pub struct AgentSessionArchiveQuery {
    pub platforms: Vec<String>,
    pub query: Option<String>,
    /// Leave unset to use the title stored in the archive.
    pub title_projection: Option<SessionTitleProjection>,
    pub cwd_prefix: Option<String>,
    pub started_at: Option<String>,
    pub ended_at: Option<String>,
    pub source_state: Option<String>,
    pub source_fidelity: Option<String>,
    pub cursor_updated_at: Option<String>,
    pub cursor_archive_id: Option<String>,
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentSessionArchiveSource {
    pub archive_id: String,
    pub platform: String,
    pub source_variant: String,
    pub source_kind: String,
    pub file_path: String,
    pub source_member_id: String,
    pub source_fidelity: String,
    pub source_stat_hash: Option<String>,
    pub source_state: UsageSourceState,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentSessionSourceState {
    pub platform: String,
    pub source_path: String,
    pub source_kind: String,
    pub source_size: Option<i64>,
    pub source_mtime_ns: Option<i64>,
    pub source_stat_hash: String,
    pub last_success_at: Option<DateTime<Utc>>,
    pub last_error_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionArchivePlatformSummary {
    pub platform: String,
    pub session_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionArchiveDailyTrend {
    pub date: String,
    pub platform: String,
    pub session_count: i64,
}

/// Usage record - individual usage entry from log files
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageRecord {
    pub id: String,
    pub platform: String,
    pub project_path: String,
    pub record_json: String,
    pub recorded_at: DateTime<Utc>,
    pub source_id: String,
    // v3 提取列
    pub model: Option<String>,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_creation_tokens: i64,
    pub cost_usd: f64,
    pub cost_with_cache_usd: f64,
    pub cost_without_cache_usd: f64,
    pub pricing_status: String,
    pub pricing_source: Option<String>,
}

impl UsageRecord {
    fn from_row(row: &Row<'_>) -> Result<Self, rusqlite::Error> {
        let recorded_at_str: String = row.get(4)?;
        let recorded_at = DateTime::parse_from_rfc3339(&recorded_at_str)
            .map(|dt| dt.with_timezone(&Utc))
            .unwrap_or_else(|_| Utc::now());

        Ok(Self {
            id: row.get(0)?,
            platform: row.get(1)?,
            project_path: row.get(2)?,
            record_json: row.get(3)?,
            recorded_at,
            source_id: row.get(5)?,
            model: row.get(6)?,
            input_tokens: row.get::<_, i64>(7).unwrap_or(0),
            output_tokens: row.get::<_, i64>(8).unwrap_or(0),
            cache_read_tokens: row.get::<_, i64>(9).unwrap_or(0),
            cache_creation_tokens: row.get::<_, i64>(10).unwrap_or(0),
            cost_usd: row.get::<_, f64>(11).unwrap_or(0.0),
            cost_with_cache_usd: row.get::<_, f64>(12).unwrap_or(0.0),
            cost_without_cache_usd: row.get::<_, f64>(13).unwrap_or(0.0),
            pricing_status: row
                .get::<_, Option<String>>(14)
                .unwrap_or(None)
                .unwrap_or_else(|| "unpriced".to_string()),
            pricing_source: row.get::<_, Option<String>>(15).unwrap_or(None),
        })
    }
}

// ═══════════════════════════════════════════════════════════
// Usage Sources CRUD
// ═══════════════════════════════════════════════════════════

/// Get source by file path
#[allow(dead_code)]
pub fn get_source_by_path(
    conn: &Connection,
    file_path: &str,
) -> Result<Option<UsageSource>, rusqlite::Error> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, platform, file_path, file_hash, last_offset, source_state,
                file_size, modified_at, last_seen_at, raw_deleted_at, updated_at
         FROM usage_sources WHERE file_path = ?1",
    )?;

    let result = stmt.query_row(params![file_path], UsageSource::from_row);

    match result {
        Ok(source) => Ok(Some(source)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Upsert source (insert or update)
#[allow(dead_code)]
pub fn upsert_source(conn: &Connection, source: &UsageSource) -> Result<(), rusqlite::Error> {
    conn.execute(
        "INSERT OR REPLACE INTO usage_sources
         (id, platform, file_path, file_hash, last_offset, source_state,
          file_size, modified_at, last_seen_at, raw_deleted_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            source.id,
            source.platform,
            source.file_path,
            source.file_hash,
            source.last_offset,
            source.source_state.as_str(),
            source.file_size,
            source.modified_at.map(|value| value.to_rfc3339()),
            source.last_seen_at.map(|value| value.to_rfc3339()),
            source.raw_deleted_at.map(|value| value.to_rfc3339()),
            source.updated_at.to_rfc3339(),
        ],
    )?;
    Ok(())
}

/// Get all sources for a platform
#[allow(dead_code)]
pub fn get_sources_by_platform(
    conn: &Connection,
    platform: &str,
) -> Result<Vec<UsageSource>, rusqlite::Error> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, platform, file_path, file_hash, last_offset, source_state,
                file_size, modified_at, last_seen_at, raw_deleted_at, updated_at
         FROM usage_sources WHERE platform = ?1
         ORDER BY file_path ASC",
    )?;

    let sources = stmt
        .query_map(params![platform], UsageSource::from_row)?
        .filter_map(|r| r.ok())
        .collect();

    Ok(sources)
}

/// Delete source by ID
#[allow(dead_code)]
pub fn delete_source(conn: &Connection, id: &str) -> Result<usize, rusqlite::Error> {
    conn.execute("DELETE FROM usage_sources WHERE id = ?1", params![id])
}

pub fn get_source_state_counts(
    conn: &Connection,
    platform: Option<&str>,
) -> Result<UsageSourceStateCounts, rusqlite::Error> {
    let mut counts = UsageSourceStateCounts {
        live: 0,
        missing: 0,
        deleted_by_user: 0,
    };

    if let Some(platform) = platform {
        let mut stmt = conn.prepare_cached(
            "SELECT source_state, COUNT(*) FROM usage_sources WHERE platform = ?1 GROUP BY source_state",
        )?;
        let rows = stmt.query_map(params![platform], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        for row in rows.flatten() {
            match UsageSourceState::from_raw(&row.0) {
                UsageSourceState::Live => counts.live = row.1,
                UsageSourceState::Missing => counts.missing = row.1,
                UsageSourceState::DeletedByUser => counts.deleted_by_user = row.1,
            }
        }
    } else {
        let mut stmt = conn.prepare_cached(
            "SELECT source_state, COUNT(*) FROM usage_sources GROUP BY source_state",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        for row in rows.flatten() {
            match UsageSourceState::from_raw(&row.0) {
                UsageSourceState::Live => counts.live = row.1,
                UsageSourceState::Missing => counts.missing = row.1,
                UsageSourceState::DeletedByUser => counts.deleted_by_user = row.1,
            }
        }
    }

    Ok(counts)
}

pub fn mark_sources_missing_by_platform(
    conn: &Connection,
    platform: &str,
    seen_paths: &[String],
) -> Result<usize, rusqlite::Error> {
    let tx = conn.unchecked_transaction()?;
    let now = Utc::now().to_rfc3339();

    let mut stmt = tx.prepare_cached(
        "SELECT file_path FROM usage_sources
         WHERE platform = ?1 AND source_state = 'live'",
    )?;
    let rows = stmt.query_map(params![platform], |row| row.get::<_, String>(0))?;
    let seen: HashSet<&str> = seen_paths.iter().map(String::as_str).collect();
    let mut changed = 0usize;

    for row in rows.flatten() {
        if seen.contains(row.as_str()) {
            continue;
        }
        changed += tx.execute(
            "UPDATE usage_sources
             SET source_state = 'missing', raw_deleted_at = COALESCE(raw_deleted_at, ?1), updated_at = ?1
             WHERE platform = ?2 AND file_path = ?3",
            params![now, platform, row],
        )?;
    }

    drop(stmt);
    tx.commit()?;
    Ok(changed)
}

pub fn mark_source_deleted_by_path(
    conn: &Connection,
    platform: &str,
    file_path: &str,
) -> Result<usize, rusqlite::Error> {
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "UPDATE usage_sources
         SET source_state = 'deleted_by_user', raw_deleted_at = COALESCE(raw_deleted_at, ?1), updated_at = ?1
         WHERE platform = ?2 AND file_path = ?3",
        params![now, platform, file_path],
    )
}

// ═══════════════════════════════════════════════════════════
// Usage Records CRUD
// ═══════════════════════════════════════════════════════════

/// Insert a usage record
#[allow(dead_code)]
pub fn insert_record(conn: &Connection, record: &UsageRecord) -> Result<(), rusqlite::Error> {
    conn.execute(
        "INSERT OR REPLACE INTO usage_records
         (id, platform, project_path, record_json, recorded_at, source_id,
          model, input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens,
          cost_usd, cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
        params![
            record.id,
            record.platform,
            record.project_path,
            record.record_json,
            record.recorded_at.to_rfc3339(),
            record.source_id,
            record.model,
            record.input_tokens,
            record.output_tokens,
            record.cache_read_tokens,
            record.cache_creation_tokens,
            record.cost_usd,
            record.cost_with_cache_usd,
            record.cost_without_cache_usd,
            record.pricing_status,
            record.pricing_source,
        ],
    )?;
    // Sync daily aggregation
    upsert_daily_agg_from_records(conn, std::slice::from_ref(record))?;
    Ok(())
}

/// Insert multiple records in a batch
#[allow(dead_code)]
pub fn insert_records_batch(
    conn: &Connection,
    records: &[UsageRecord],
) -> Result<usize, rusqlite::Error> {
    if records.is_empty() {
        return Ok(0);
    }

    let tx = conn.unchecked_transaction()?;
    let mut stmt = tx.prepare(
        "INSERT OR REPLACE INTO usage_records
         (id, platform, project_path, record_json, recorded_at, source_id,
          model, input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens,
          cost_usd, cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
    )?;

    let mut count = 0;
    for record in records {
        stmt.execute(params![
            record.id,
            record.platform,
            record.project_path,
            record.record_json,
            record.recorded_at.to_rfc3339(),
            record.source_id,
            record.model,
            record.input_tokens,
            record.output_tokens,
            record.cache_read_tokens,
            record.cache_creation_tokens,
            record.cost_usd,
            record.cost_with_cache_usd,
            record.cost_without_cache_usd,
            record.pricing_status,
            record.pricing_source,
        ])?;
        count += 1;
    }

    drop(stmt);

    // Sync daily aggregation table
    upsert_daily_agg_from_records(&tx, records)?;

    tx.commit()?;
    Ok(count)
}

/// Update usage_daily_agg from a batch of records (within an existing transaction)
fn upsert_daily_agg_from_records(
    conn: &Connection,
    records: &[UsageRecord],
) -> Result<(), rusqlite::Error> {
    if records.is_empty() {
        return Ok(());
    }

    // Group by (date, platform)
    #[allow(clippy::type_complexity)]
    let mut agg: HashMap<(String, String), (i64, i64, i64, i64, f64)> = HashMap::new();
    for r in records {
        let date = r.recorded_at.format("%Y-%m-%d").to_string();
        let entry = agg.entry((date, r.platform.clone())).or_default();
        entry.0 += 1;
        entry.1 += r.input_tokens;
        entry.2 += r.output_tokens;
        entry.3 += r.cache_read_tokens;
        entry.4 += r.cost_usd;
    }

    let mut stmt = conn.prepare(
        "INSERT INTO usage_daily_agg (date, platform, request_count, input_tokens, output_tokens, cache_read_tokens, cost_usd)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(date, platform) DO UPDATE SET
           request_count = request_count + excluded.request_count,
           input_tokens = input_tokens + excluded.input_tokens,
           output_tokens = output_tokens + excluded.output_tokens,
           cache_read_tokens = cache_read_tokens + excluded.cache_read_tokens,
           cost_usd = cost_usd + excluded.cost_usd",
    )?;

    for ((date, platform), (count, input, output, cache, cost)) in &agg {
        stmt.execute(params![date, platform, count, input, output, cache, cost])?;
    }

    Ok(())
}

fn refresh_daily_agg_entry(
    conn: &Connection,
    date: &str,
    platform: &str,
) -> Result<(), rusqlite::Error> {
    let (request_count, input_tokens, output_tokens, cache_read_tokens, cost_usd): (
        i64,
        i64,
        i64,
        i64,
        f64,
    ) = conn.query_row(
        "SELECT COUNT(*),
                COALESCE(SUM(input_tokens), 0),
                COALESCE(SUM(output_tokens), 0),
                COALESCE(SUM(cache_read_tokens), 0),
                COALESCE(SUM(cost_usd), 0)
         FROM usage_records
         WHERE substr(recorded_at, 1, 10) = ?1 AND platform = ?2",
        params![date, platform],
        |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        },
    )?;

    if request_count == 0 {
        conn.execute(
            "DELETE FROM usage_daily_agg WHERE date = ?1 AND platform = ?2",
            params![date, platform],
        )?;
        return Ok(());
    }

    conn.execute(
        "INSERT INTO usage_daily_agg (date, platform, request_count, input_tokens, output_tokens, cache_read_tokens, cost_usd)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(date, platform) DO UPDATE SET
           request_count = excluded.request_count,
           input_tokens = excluded.input_tokens,
           output_tokens = excluded.output_tokens,
           cache_read_tokens = excluded.cache_read_tokens,
           cost_usd = excluded.cost_usd",
        params![
            date,
            platform,
            request_count,
            input_tokens,
            output_tokens,
            cache_read_tokens,
            cost_usd,
        ],
    )?;

    Ok(())
}

const USAGE_RECORD_COLUMNS: &str = "id, platform, project_path, record_json, recorded_at, source_id, model, input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens, cost_usd, cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source";

/// Get recent records by platform
#[allow(dead_code)]
pub fn get_recent_records(
    conn: &Connection,
    platform: &str,
    limit: usize,
) -> Result<Vec<UsageRecord>, rusqlite::Error> {
    let sql = format!(
        "SELECT {} FROM usage_records WHERE platform = ?1 ORDER BY recorded_at DESC LIMIT ?2",
        USAGE_RECORD_COLUMNS
    );
    let mut stmt = conn.prepare(&sql)?;

    let records = stmt
        .query_map(params![platform, limit as i64], UsageRecord::from_row)?
        .filter_map(|r| r.ok())
        .collect();

    Ok(records)
}

/// Get records by source ID
#[allow(dead_code)]
pub fn get_records_by_source(
    conn: &Connection,
    source_id: &str,
) -> Result<Vec<UsageRecord>, rusqlite::Error> {
    let sql = format!(
        "SELECT {} FROM usage_records WHERE source_id = ?1 ORDER BY recorded_at DESC",
        USAGE_RECORD_COLUMNS
    );
    let mut stmt = conn.prepare(&sql)?;

    let records = stmt
        .query_map(params![source_id], UsageRecord::from_row)?
        .filter_map(|r| r.ok())
        .collect();

    Ok(records)
}

/// Count records by platform
#[allow(dead_code)]
pub fn count_records_by_platform(
    conn: &Connection,
    platform: &str,
) -> Result<i64, rusqlite::Error> {
    conn.query_row(
        "SELECT COUNT(*) FROM usage_records WHERE platform = ?1",
        params![platform],
        |row| row.get(0),
    )
}

/// Delete records by source ID
#[allow(dead_code)]
pub fn delete_records_by_source(
    conn: &Connection,
    source_id: &str,
) -> Result<usize, rusqlite::Error> {
    let mut affected_keys = HashSet::new();
    {
        let mut stmt = conn.prepare_cached(
            "SELECT DISTINCT substr(recorded_at, 1, 10), platform
             FROM usage_records
             WHERE source_id = ?1",
        )?;
        let rows = stmt.query_map(params![source_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows.flatten() {
            affected_keys.insert(row);
        }
    }

    let tx = conn.unchecked_transaction()?;
    let deleted = tx.execute(
        "DELETE FROM usage_records WHERE source_id = ?1",
        params![source_id],
    )?;

    for (date, platform) in affected_keys {
        refresh_daily_agg_entry(&tx, &date, &platform)?;
    }

    tx.commit()?;
    Ok(deleted)
}

pub fn get_history_cursor(
    conn: &Connection,
    platform: &str,
) -> Result<Option<UsageHistoryCursor>, rusqlite::Error> {
    let mut stmt = conn.prepare_cached(
        "SELECT platform, recent_window_days, last_history_file_path, last_history_file_modified_at,
                last_history_offset, recent_completed_at, history_completed_at, updated_at
         FROM usage_history_cursor
         WHERE platform = ?1",
    )?;

    let result = stmt.query_row(params![platform], |row| {
        Ok(UsageHistoryCursor {
            platform: row.get(0)?,
            recent_window_days: row.get(1)?,
            last_history_file_path: row.get(2)?,
            last_history_file_modified_at: row
                .get::<_, Option<String>>(3)?
                .and_then(|value| DateTime::parse_from_rfc3339(&value).ok())
                .map(|dt| dt.with_timezone(&Utc)),
            last_history_offset: row.get(4)?,
            recent_completed_at: row
                .get::<_, Option<String>>(5)?
                .and_then(|value| DateTime::parse_from_rfc3339(&value).ok())
                .map(|dt| dt.with_timezone(&Utc)),
            history_completed_at: row
                .get::<_, Option<String>>(6)?
                .and_then(|value| DateTime::parse_from_rfc3339(&value).ok())
                .map(|dt| dt.with_timezone(&Utc)),
            updated_at: row
                .get::<_, String>(7)
                .ok()
                .and_then(|value| DateTime::parse_from_rfc3339(&value).ok())
                .map(|dt| dt.with_timezone(&Utc))
                .unwrap_or_else(Utc::now),
        })
    });

    match result {
        Ok(cursor) => Ok(Some(cursor)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(error) => Err(error),
    }
}

pub fn upsert_history_cursor(
    conn: &Connection,
    cursor: &UsageHistoryCursor,
) -> Result<(), rusqlite::Error> {
    conn.execute(
        "INSERT INTO usage_history_cursor (
            platform, recent_window_days, last_history_file_path, last_history_file_modified_at,
            last_history_offset, recent_completed_at, history_completed_at, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(platform) DO UPDATE SET
            recent_window_days = excluded.recent_window_days,
            last_history_file_path = excluded.last_history_file_path,
            last_history_file_modified_at = excluded.last_history_file_modified_at,
            last_history_offset = excluded.last_history_offset,
            recent_completed_at = excluded.recent_completed_at,
            history_completed_at = excluded.history_completed_at,
            updated_at = excluded.updated_at",
        params![
            cursor.platform,
            cursor.recent_window_days,
            cursor.last_history_file_path,
            cursor
                .last_history_file_modified_at
                .map(|value| value.to_rfc3339()),
            cursor.last_history_offset,
            cursor.recent_completed_at.map(|value| value.to_rfc3339()),
            cursor.history_completed_at.map(|value| value.to_rfc3339()),
            cursor.updated_at.to_rfc3339(),
        ],
    )?;
    Ok(())
}

pub fn get_codex_checkpoint(
    conn: &Connection,
    source_id: &str,
) -> Result<Option<UsageCodexCheckpoint>, rusqlite::Error> {
    let mut stmt = conn.prepare_cached(
        "SELECT source_id, session_id, project_path, model, last_line_number,
                input_tokens, cached_input_tokens, output_tokens, prefers_turn_completed, updated_at
         FROM usage_codex_checkpoint
         WHERE source_id = ?1",
    )?;
    let result = stmt.query_row(params![source_id], |row| {
        Ok(UsageCodexCheckpoint {
            source_id: row.get(0)?,
            session_id: row.get(1)?,
            project_path: row.get(2)?,
            model: row.get(3)?,
            last_line_number: row.get(4)?,
            input_tokens: row.get(5)?,
            cached_input_tokens: row.get(6)?,
            output_tokens: row.get(7)?,
            prefers_turn_completed: row.get::<_, i64>(8).unwrap_or(0) > 0,
            updated_at: row
                .get::<_, String>(9)
                .ok()
                .and_then(|value| DateTime::parse_from_rfc3339(&value).ok())
                .map(|dt| dt.with_timezone(&Utc))
                .unwrap_or_else(Utc::now),
        })
    });

    match result {
        Ok(checkpoint) => Ok(Some(checkpoint)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(error) => Err(error),
    }
}

pub fn upsert_codex_checkpoint(
    conn: &Connection,
    checkpoint: &UsageCodexCheckpoint,
) -> Result<(), rusqlite::Error> {
    conn.execute(
        "INSERT INTO usage_codex_checkpoint (
            source_id, session_id, project_path, model, last_line_number,
            input_tokens, cached_input_tokens, output_tokens, prefers_turn_completed, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT(source_id) DO UPDATE SET
            session_id = excluded.session_id,
            project_path = excluded.project_path,
            model = excluded.model,
            last_line_number = excluded.last_line_number,
            input_tokens = excluded.input_tokens,
            cached_input_tokens = excluded.cached_input_tokens,
            output_tokens = excluded.output_tokens,
            prefers_turn_completed = excluded.prefers_turn_completed,
            updated_at = excluded.updated_at",
        params![
            checkpoint.source_id,
            checkpoint.session_id,
            checkpoint.project_path,
            checkpoint.model,
            checkpoint.last_line_number,
            checkpoint.input_tokens,
            checkpoint.cached_input_tokens,
            checkpoint.output_tokens,
            if checkpoint.prefers_turn_completed {
                1
            } else {
                0
            },
            checkpoint.updated_at.to_rfc3339(),
        ],
    )?;
    Ok(())
}

pub fn delete_codex_checkpoint(
    conn: &Connection,
    source_id: &str,
) -> Result<usize, rusqlite::Error> {
    conn.execute(
        "DELETE FROM usage_codex_checkpoint WHERE source_id = ?1",
        params![source_id],
    )
}

pub fn upsert_session_archive_entry(
    conn: &Connection,
    entry: &UsageSessionArchiveEntry,
) -> Result<(), rusqlite::Error> {
    conn.execute(
        "INSERT INTO usage_session_archive (
            archive_id, session_id, platform, title, cwd, file_path, file_hash,
            source_variant, source_kind, source_member_id, source_size, source_mtime_ns,
            source_stat_hash, message_count, user_message_count, assistant_message_count,
            tool_use_count, source_fidelity, created_at, updated_at, source_state,
            last_seen_at, raw_deleted_at, archived_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12,
                   ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24)
         ON CONFLICT(platform, file_path, source_member_id) DO UPDATE SET
            session_id = excluded.session_id,
            title = excluded.title,
            cwd = excluded.cwd,
            file_hash = excluded.file_hash,
            source_variant = excluded.source_variant,
            source_kind = excluded.source_kind,
            source_size = excluded.source_size,
            source_mtime_ns = excluded.source_mtime_ns,
            source_stat_hash = excluded.source_stat_hash,
            message_count = excluded.message_count,
            user_message_count = excluded.user_message_count,
            assistant_message_count = excluded.assistant_message_count,
            tool_use_count = excluded.tool_use_count,
            source_fidelity = excluded.source_fidelity,
            created_at = excluded.created_at,
            updated_at = excluded.updated_at,
            source_state = excluded.source_state,
            last_seen_at = excluded.last_seen_at,
            raw_deleted_at = excluded.raw_deleted_at,
            archived_at = excluded.archived_at",
        params![
            entry.archive_id,
            entry.session_id,
            entry.platform,
            entry.title,
            entry.cwd,
            entry.file_path,
            entry.file_hash,
            entry.source_variant,
            entry.source_kind,
            entry.source_member_id,
            entry.source_size,
            entry.source_mtime_ns,
            entry.source_stat_hash,
            entry.message_count,
            entry.user_message_count,
            entry.assistant_message_count,
            entry.tool_use_count,
            entry.source_fidelity,
            entry.created_at.to_rfc3339(),
            entry.updated_at.to_rfc3339(),
            entry.source_state.as_str(),
            entry.last_seen_at.map(|value| value.to_rfc3339()),
            entry.raw_deleted_at.map(|value| value.to_rfc3339()),
            entry.archived_at.to_rfc3339(),
        ],
    )?;
    Ok(())
}

fn register_session_title(
    conn: &Connection,
    projection: Option<SessionTitleProjection>,
) -> Result<(), rusqlite::Error> {
    use rusqlite::functions::FunctionFlags;
    let flags = FunctionFlags::SQLITE_UTF8
        | FunctionFlags::SQLITE_DIRECTONLY
        | FunctionFlags::SQLITE_DETERMINISTIC;
    conn.create_scalar_function("ccr_session_title", 2, flags, move |ctx| {
        let title = ctx.get_raw(1).as_str_or_null()?;
        Ok(match projection {
            Some(project) => Some(project(ctx.get_raw(0).as_str()?, title)),
            None => title.map(str::to_owned),
        })
    })
}

pub fn get_agent_session_archive_page(
    conn: &Connection,
    query: &AgentSessionArchiveQuery,
) -> Result<Vec<AgentSessionArchiveRow>, rusqlite::Error> {
    use rusqlite::functions::FunctionFlags;

    // 旧归档可混用 Z、偏移量和不同精度；SQLite 内建日期函数会丢失亚毫秒精度。
    let flags = FunctionFlags::SQLITE_UTF8
        | FunctionFlags::SQLITE_DIRECTONLY
        | FunctionFlags::SQLITE_DETERMINISTIC;
    conn.create_scalar_function("ccr_session_instant", 1, flags, |ctx| {
        use chrono::Datelike;
        Ok(ctx
            .get_raw(0)
            .as_str()
            .ok()
            .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
            .map(|time| time.with_timezone(&Utc))
            .filter(|time| (0..=9999).contains(&time.year()))
            .map(|time| time.to_rfc3339_opts(chrono::SecondsFormat::Nanos, true)))
    })?;
    // 无效的旧时间既不能污染整页，也不能用当前时刻冒充最新活动。
    let mut clauses = vec!["ccr_session_instant(updated_at) IS NOT NULL".to_owned()];
    let mut values = Vec::<Box<dyn rusqlite::types::ToSql>>::new();
    if !query.platforms.is_empty() {
        clauses.push(format!(
            "platform IN ({})",
            std::iter::repeat_n("?", query.platforms.len())
                .collect::<Vec<_>>()
                .join(",")
        ));
        for platform in &query.platforms {
            values.push(Box::new(platform.clone()));
        }
    }
    let escape_like = |text: &str| {
        text.replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    };
    if let Some(search) = query.query.as_deref() {
        register_session_title(conn, query.title_projection)?;
        clauses.push(
            "(session_id LIKE ? ESCAPE '\\' OR ccr_session_title(archive_id, title) LIKE ? ESCAPE '\\' OR cwd LIKE ? ESCAPE '\\')"
                .into(),
        );
        let pattern = format!("%{}%", escape_like(search));
        values.push(Box::new(pattern.clone()));
        values.push(Box::new(pattern.clone()));
        values.push(Box::new(pattern));
    }
    if let Some(prefix) = query.cwd_prefix.as_deref() {
        clauses.push("cwd LIKE ? ESCAPE '\\'".into());
        values.push(Box::new(format!("{}%", escape_like(prefix))));
    }
    if let Some(start) = query.started_at.as_deref() {
        clauses.push("activity >= ccr_session_instant(?)".into());
        values.push(Box::new(start.to_string()));
    }
    if let Some(end) = query.ended_at.as_deref() {
        clauses.push("activity <> '' AND activity <= ccr_session_instant(?)".into());
        values.push(Box::new(end.to_string()));
    }
    if let Some(state) = query.source_state.as_deref() {
        clauses.push("source_state = ?".into());
        values.push(Box::new(state.to_string()));
    }
    if let Some(fidelity) = query.source_fidelity.as_deref() {
        clauses.push("source_fidelity = ?".into());
        values.push(Box::new(fidelity.to_string()));
    }
    if let (Some(updated_at), Some(archive_id)) = (
        query.cursor_updated_at.as_deref(),
        query.cursor_archive_id.as_deref(),
    ) {
        clauses.push("(activity, archive_id) < (COALESCE(ccr_session_instant(?), ''), ?)".into());
        values.push(Box::new(updated_at.to_string()));
        values.push(Box::new(archive_id.to_string()));
    }
    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", clauses.join(" AND "))
    };
    // 列表最多返回 200 条，给共享服务留一条前瞻记录。
    values.push(Box::new(query.limit.clamp(1, 201) as i64));
    // 旧删除操作会覆盖更新时间；二次删除仍保留首次删除时刻。空排序键只用于未知组，
    // 不伪造日期、不写回原行。新版本的删除操作只写删除时刻，保留原有消息时钟。
    let sql = format!(
        "SELECT archive_id, session_id, platform, source_variant, title, cwd, source_stat_hash,
                message_count, user_message_count, assistant_message_count,
                tool_use_count, COALESCE(ccr_session_instant(created_at), ccr_session_instant(updated_at)),
                ccr_session_instant(updated_at), source_state, source_fidelity,
                CASE WHEN source_state IN ('missing','deleted_by_user')
                     AND (COALESCE(source_stat_hash, '') || ':') NOT GLOB '{legacy}'
                     AND (COALESCE(source_stat_hash, '') || ':') NOT GLOB '{legacy_teens}'
                     AND instr(COALESCE(source_stat_hash, '') || ':', ':{revision}:') = 0
                     AND (ccr_session_instant(raw_deleted_at) IS NULL
                          OR ccr_session_instant(updated_at) >= ccr_session_instant(raw_deleted_at))
                     THEN '' ELSE ccr_session_instant(updated_at) END AS activity
         FROM usage_session_archive{where_sql}
         ORDER BY activity DESC, archive_id DESC LIMIT ?",
        legacy = SessionSummaryVersion::LEGACY_ACTIVITY_GLOB,
        legacy_teens = SessionSummaryVersion::LEGACY_ACTIVITY_TEENS_GLOB,
        revision = SessionSummaryVersion::TRANSCRIPT.0
    );
    let parameters: Vec<&dyn rusqlite::types::ToSql> =
        values.iter().map(|value| value.as_ref()).collect();
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(parameters.as_slice(), |row| {
        let created_at: String = row.get(11)?;
        let updated_at: String = row.get(12)?;
        Ok(AgentSessionArchiveRow {
            archive_id: row.get(0)?,
            session_id: row.get(1)?,
            platform: row.get(2)?,
            source_variant: row.get(3)?,
            title: match query.title_projection {
                Some(project) => Some(project(
                    row.get_ref(0)?.as_str()?,
                    row.get_ref(4)?.as_str_or_null()?,
                )),
                None => row.get(4)?,
            },
            cwd: row.get(5)?,
            has_display_counts: row
                .get::<_, Option<String>>(6)?
                .is_some_and(|hash| SessionSummaryVersion::DISPLAY_V1.is_present(&hash)),
            message_count: row.get(7)?,
            user_message_count: row.get(8)?,
            assistant_message_count: row.get(9)?,
            tool_use_count: row.get(10)?,
            created_at: parse_datetime(&created_at),
            updated_at: parse_datetime(&updated_at),
            source_state: UsageSourceState::from_raw(&row.get::<_, String>(13)?),
            source_fidelity: row.get(14)?,
            activity_known: !row.get_ref(15)?.as_str()?.is_empty(),
        })
    })?;
    rows.collect()
}

/// Title-only projection for an open detail outside the current result page.
#[derive(Debug)]
pub struct OpenSessionTitle {
    pub archive_id: String,
    pub session_id: String,
    pub platform: String,
    pub source_variant: String,
    pub title: String,
}

/// Look up one scoped title, without reading source paths, activity or operation state.
pub fn open_session_title(
    conn: &Connection,
    archive_id: &str,
    platforms: &[String],
    project: SessionTitleProjection,
) -> rusqlite::Result<Option<OpenSessionTitle>> {
    conn.query_row(
        "SELECT session_id, platform, source_variant, title
         FROM usage_session_archive WHERE archive_id=?1",
        [archive_id],
        |row| {
            let platform: String = row.get(1)?;
            if !platforms.contains(&platform) {
                return Ok(None);
            }
            Ok(Some(OpenSessionTitle {
                archive_id: archive_id.into(),
                session_id: row.get(0)?,
                platform,
                source_variant: row.get(2)?,
                title: project(archive_id, row.get_ref(3)?.as_str_or_null()?),
            }))
        },
    )
    .optional()
    .map(Option::flatten)
}

/// Look up a live Codex file for operation admission, never defaulting unknown states to live.
pub fn live_codex_session_path(
    conn: &Connection,
    archive_id: &str,
) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT a.file_path FROM usage_session_archive AS a
         WHERE a.archive_id = ?1 AND a.platform='codex' AND a.source_variant='codex-live'
           AND a.source_kind='file' AND a.source_member_id='' AND a.source_state='live'
           AND a.source_fidelity='full' AND NOT EXISTS (
             SELECT 1 FROM usage_session_source_state s WHERE s.platform=a.platform
               AND s.source_path=a.file_path AND s.source_kind=a.source_kind
               AND s.last_error_code IS NOT NULL AND s.last_error_code <> 'codex_name_pending')",
        [archive_id],
        |row| row.get(0),
    )
    .optional()
}

pub fn get_agent_session_archive_source(
    conn: &Connection,
    archive_id: &str,
) -> Result<Option<AgentSessionArchiveSource>, rusqlite::Error> {
    conn.query_row(
        "SELECT archive_id, platform, source_variant, source_kind, file_path,
                source_member_id, source_fidelity, source_stat_hash, source_state
         FROM usage_session_archive WHERE archive_id = ?1",
        [archive_id],
        |row| {
            Ok(AgentSessionArchiveSource {
                archive_id: row.get(0)?,
                platform: row.get(1)?,
                source_variant: row.get(2)?,
                source_kind: row.get(3)?,
                file_path: row.get(4)?,
                source_member_id: row.get(5)?,
                source_fidelity: row.get(6)?,
                source_stat_hash: row.get(7)?,
                source_state: UsageSourceState::from_raw(&row.get::<_, String>(8)?),
            })
        },
    )
    .optional()
}

pub fn get_all_agent_session_archive_sources(
    conn: &Connection,
) -> Result<Vec<AgentSessionArchiveSource>, rusqlite::Error> {
    Ok(get_agent_session_refresh_rows(conn)?
        .into_iter()
        .map(|(source, _)| source)
        .collect())
}

/// Read source identities and cached titles together for incremental refresh.
pub fn get_agent_session_refresh_rows(
    conn: &Connection,
) -> Result<Vec<(AgentSessionArchiveSource, Option<String>)>, rusqlite::Error> {
    Ok(get_agent_session_refresh_snapshot(conn)?.rows)
}

/// Exact remaining SQLite values keyed by archive identity, without timestamp normalization.
#[derive(PartialEq)]
pub struct SessionSummaryBaseline(HashMap<String, Vec<rusqlite::types::Value>>);

/// Capture all fields that a refresh could replace in the same read as its source identities.
pub struct SessionRefreshSnapshot {
    pub rows: Vec<(AgentSessionArchiveSource, Option<String>)>,
    pub summaries: SessionSummaryBaseline,
}

/// Read source identities, cached titles and the optimistic concurrency baseline together.
pub fn get_agent_session_refresh_snapshot(
    conn: &Connection,
) -> Result<SessionRefreshSnapshot, rusqlite::Error> {
    let mut stmt = conn.prepare(
        "SELECT archive_id, platform, source_variant, source_kind, file_path,
                source_member_id, source_fidelity, source_stat_hash, source_state, title,
                session_id, cwd, file_hash, source_size, source_mtime_ns, message_count,
                user_message_count, assistant_message_count, tool_use_count, created_at,
                updated_at, last_seen_at, raw_deleted_at, archived_at
         FROM usage_session_archive",
    )?;
    let mut summaries = HashMap::new();
    let rows = stmt.query_map([], |row| {
        let source = AgentSessionArchiveSource {
            archive_id: row.get(0)?,
            platform: row.get(1)?,
            source_variant: row.get(2)?,
            source_kind: row.get(3)?,
            file_path: row.get(4)?,
            source_member_id: row.get(5)?,
            source_fidelity: row.get(6)?,
            source_stat_hash: row.get(7)?,
            source_state: UsageSourceState::from_raw(&row.get::<_, String>(8)?),
        };
        // 从原始状态列起保留原值，避免旧状态和时间在解码时归一成同一值。
        let fields = (8..row.as_ref().column_count())
            .filter(|index| *index != 9)
            .map(|index| row.get(index))
            .collect::<rusqlite::Result<Vec<_>>>()?;
        summaries.insert(source.archive_id.clone(), fields);
        Ok((source, row.get(9)?))
    })?;
    Ok(SessionRefreshSnapshot {
        rows: rows.collect::<rusqlite::Result<_>>()?,
        summaries: SessionSummaryBaseline(summaries),
    })
}

/// Compare the complete stored hash (including projection versions) and live title.
pub fn upgrade_agent_session_title(
    conn: &Connection,
    archive_id: &str,
    stored_hash: &str,
    previous: Option<&str>,
    title: &str,
) -> Result<usize, rusqlite::Error> {
    conn.execute(
        "UPDATE usage_session_archive SET title = ?1
         WHERE archive_id = ?2 AND source_stat_hash = ?3 AND title IS ?4 AND source_state = 'live'",
        params![title, archive_id, stored_hash, previous],
    )
}

pub fn get_agent_session_source_states(
    conn: &Connection,
) -> Result<Vec<AgentSessionSourceState>, rusqlite::Error> {
    let mut stmt = conn.prepare(
        "SELECT platform, source_path, source_kind, source_size, source_mtime_ns,
                source_stat_hash, last_success_at, last_error_code
         FROM usage_session_source_state",
    )?;
    let rows = stmt.query_map([], |row| {
        let last_success: Option<String> = row.get(6)?;
        Ok(AgentSessionSourceState {
            platform: row.get(0)?,
            source_path: row.get(1)?,
            source_kind: row.get(2)?,
            source_size: row.get(3)?,
            source_mtime_ns: row.get(4)?,
            source_stat_hash: row.get(5)?,
            last_success_at: last_success.as_deref().map(parse_datetime),
            last_error_code: row.get(7)?,
        })
    })?;
    rows.collect()
}

pub fn upsert_agent_session_source_state(
    conn: &Connection,
    state: &AgentSessionSourceState,
) -> Result<(), rusqlite::Error> {
    conn.execute(
        "INSERT INTO usage_session_source_state (
            platform, source_path, source_kind, source_size, source_mtime_ns,
            source_stat_hash, last_success_at, last_error_code
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(platform, source_path, source_kind) DO UPDATE SET
            source_size = excluded.source_size,
            source_mtime_ns = excluded.source_mtime_ns,
            source_stat_hash = excluded.source_stat_hash,
            last_success_at = excluded.last_success_at,
            last_error_code = excluded.last_error_code",
        params![
            state.platform,
            state.source_path,
            state.source_kind,
            state.source_size,
            state.source_mtime_ns,
            state.source_stat_hash,
            state.last_success_at.map(|value| value.to_rfc3339()),
            state.last_error_code,
        ],
    )?;
    Ok(())
}

fn has_table(conn: &Connection, name: &str) -> Result<bool, rusqlite::Error> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [name],
        |row| row.get(0),
    )
}

// 旧归档只有各来源自己的时间。任一来源失败、从未成功或时间读不出，都不能确认完整索引。
fn legacy_session_index_completed_at(
    conn: &Connection,
) -> Result<Option<DateTime<Utc>>, rusqlite::Error> {
    if !has_table(conn, "usage_session_source_state")? {
        return Ok(None);
    }
    let mut stmt =
        conn.prepare("SELECT last_success_at, last_error_code FROM usage_session_source_state")?;
    let mut rows = stmt.query([])?;
    let mut latest = None;
    while let Some(row) = rows.next()? {
        let success: Option<String> = row.get(0)?;
        let error: Option<String> = row.get(1)?;
        let instant = success
            .filter(|_| error.is_none())
            .and_then(|value| DateTime::parse_from_rfc3339(&value).ok());
        let Some(instant) = instant else {
            return Ok(None);
        };
        latest = latest.max(Some(instant.with_timezone(&Utc)));
    }
    Ok(latest)
}

/// Finish time of the last complete session index, or `None` when it cannot be confirmed.
///
/// Read-only. An archive without the saved record is a legacy archive: the latest source
/// success stands in only when no source recorded a failure.
pub fn session_index_completed_at(
    conn: &Connection,
) -> Result<Option<DateTime<Utc>>, rusqlite::Error> {
    if has_table(conn, "usage_session_index_state")?
        && let Some(saved) = conn
            .query_row(
                "SELECT last_complete_at FROM usage_session_index_state WHERE id = 1",
                [],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?
    {
        return Ok(saved
            .and_then(|value| DateTime::parse_from_rfc3339(&value).ok())
            .map(|value| value.with_timezone(&Utc)));
    }
    legacy_session_index_completed_at(conn)
}

/// Whether any session index ran on this archive: it left summaries, a per-source state
/// (including failed sources) or a completion record.
///
/// Read-only. Tables a legacy archive lacks count as empty.
pub fn has_session_index_record(conn: &Connection) -> Result<bool, rusqlite::Error> {
    if has_any_session_archive(conn)? {
        return Ok(true);
    }
    for table in ["usage_session_source_state", "usage_session_index_state"] {
        if has_table(conn, table)?
            && conn.query_row(
                &format!("SELECT EXISTS(SELECT 1 FROM {table})"),
                [],
                |row| row.get(0),
            )?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Add the completion record inside the index transaction, before any source state changes.
///
/// The first call fixes the time inferred for a legacy archive, or an empty value when it
/// cannot be confirmed; later calls keep the stored value.
pub fn ensure_session_index_record(tx: &rusqlite::Transaction<'_>) -> Result<(), rusqlite::Error> {
    // 桌面端不运行归档迁移，所以这张表只由索引任务补建，不进共用迁移。先固定推断值，之后部分
    // 失败的索引写入新的来源时间也不会推进它。
    let completed = session_index_completed_at(tx)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS usage_session_index_state (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            last_complete_at TEXT
        )",
    )?;
    tx.execute(
        "INSERT INTO usage_session_index_state (id, last_complete_at) VALUES (1, ?1)
         ON CONFLICT(id) DO NOTHING",
        [completed.map(|value| value.to_rfc3339())],
    )?;
    Ok(())
}

/// Save the finish time of a complete session index. Requires [`ensure_session_index_record`].
pub fn save_session_index_completion(
    tx: &rusqlite::Transaction<'_>,
    completed: DateTime<Utc>,
) -> Result<(), rusqlite::Error> {
    tx.execute(
        "UPDATE usage_session_index_state SET last_complete_at = ?1 WHERE id = 1",
        [completed.to_rfc3339()],
    )?;
    Ok(())
}

pub fn mark_session_archive_missing_by_platform(
    conn: &Connection,
    platform: &str,
    seen_paths: &[String],
) -> Result<usize, rusqlite::Error> {
    let tx = conn.unchecked_transaction()?;
    let now = Utc::now().to_rfc3339();
    let seen: HashSet<&str> = seen_paths.iter().map(String::as_str).collect();
    let mut stmt = tx.prepare_cached(
        "SELECT file_path FROM usage_session_archive
         WHERE platform = ?1 AND source_state = 'live'",
    )?;
    let rows = stmt.query_map(params![platform], |row| row.get::<_, String>(0))?;
    let mut changed = 0usize;

    for row in rows.flatten() {
        if seen.contains(row.as_str()) {
            continue;
        }
        changed += tx.execute(
            "UPDATE usage_session_archive
             SET source_state = 'missing', raw_deleted_at = COALESCE(raw_deleted_at, ?1)
             WHERE platform = ?2 AND file_path = ?3 AND source_state = 'live'",
            params![now, platform, row],
        )?;
    }

    drop(stmt);
    tx.commit()?;
    Ok(changed)
}

/// Mark only the live identity observed at the start of this scan.
pub fn mark_scanned_session_missing(
    conn: &Connection,
    row: &AgentSessionArchiveSource,
) -> Result<usize, rusqlite::Error> {
    conn.execute(
        "UPDATE usage_session_archive SET source_state = 'missing', raw_deleted_at = COALESCE(raw_deleted_at, ?1)
         WHERE archive_id = ?2 AND source_state = 'live' AND source_stat_hash IS ?3
         AND platform = ?4 AND file_path = ?5 AND source_member_id = ?6",
        params![Utc::now().to_rfc3339(), row.archive_id, row.source_stat_hash, row.platform, row.file_path, row.source_member_id],
    )
}

pub fn mark_agent_session_archive_missing_by_identity(
    conn: &Connection,
    platform: &str,
    seen: &[(String, String)],
) -> Result<usize, rusqlite::Error> {
    let seen: HashSet<(&str, &str)> = seen
        .iter()
        .map(|(path, member)| (path.as_str(), member.as_str()))
        .collect();
    let mut stmt = conn.prepare_cached(
        "SELECT file_path, source_member_id FROM usage_session_archive
         WHERE platform = ?1 AND source_state = 'live'",
    )?;
    let rows = stmt.query_map([platform], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let identities: Vec<(String, String)> = rows.collect::<Result<_, _>>()?;
    drop(stmt);
    let now = Utc::now().to_rfc3339();
    let mut changed = 0;
    for (path, member) in identities {
        if seen.contains(&(path.as_str(), member.as_str())) {
            continue;
        }
        changed += conn.execute(
            "UPDATE usage_session_archive
             SET source_state = 'missing', raw_deleted_at = COALESCE(raw_deleted_at, ?1)
             WHERE platform = ?2 AND file_path = ?3 AND source_member_id = ?4",
            params![now, platform, path, member],
        )?;
    }
    Ok(changed)
}

pub fn mark_session_archive_deleted_by_path(
    conn: &Connection,
    platform: &str,
    file_path: &str,
) -> Result<usize, rusqlite::Error> {
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "UPDATE usage_session_archive
         SET source_state = 'deleted_by_user', raw_deleted_at = COALESCE(raw_deleted_at, ?1)
         WHERE platform = ?2 AND file_path = ?3",
        params![now, platform, file_path],
    )
}

pub fn has_any_session_archive(conn: &Connection) -> Result<bool, rusqlite::Error> {
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM usage_session_archive", [], |row| {
        row.get(0)
    })?;
    Ok(count > 0)
}

fn utc_report_date_bounds(
    start: &Option<String>,
    end: &Option<String>,
) -> Result<(Option<String>, Option<String>), rusqlite::Error> {
    let parse = |value: &str| {
        chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d")
            .map_err(|_| rusqlite::Error::InvalidParameterName("invalid UTC report date".into()))
    };
    let start = start
        .as_deref()
        .map(|value| parse(value).map(|date| format!("{date}T00:00:00+00:00")))
        .transpose()?;
    let end = end
        .as_deref()
        .map(|value| {
            parse(value)
                .and_then(|date| {
                    date.succ_opt().ok_or_else(|| {
                        rusqlite::Error::InvalidParameterName("UTC report date overflow".into())
                    })
                })
                .map(|date| format!("{date}T00:00:00+00:00"))
        })
        .transpose()?;
    Ok((start, end))
}

pub fn get_session_archive_platform_summaries(
    conn: &Connection,
    start: &Option<String>,
    end: &Option<String>,
) -> Result<Vec<SessionArchivePlatformSummary>, rusqlite::Error> {
    get_session_archive_platform_summaries_with_window(conn, start, end, false)
}
/// Explicit UTC calendar window; the end date includes its entire day.
pub fn get_session_archive_platform_summaries_utc(
    conn: &Connection,
    start: &Option<String>,
    end: &Option<String>,
) -> Result<Vec<SessionArchivePlatformSummary>, rusqlite::Error> {
    let (start, end) = utc_report_date_bounds(start, end)?;
    get_session_archive_platform_summaries_with_window(conn, &start, &end, true)
}
fn get_session_archive_platform_summaries_with_window(
    conn: &Connection,
    start: &Option<String>,
    end: &Option<String>,
    exclusive_end: bool,
) -> Result<Vec<SessionArchivePlatformSummary>, rusqlite::Error> {
    let mut clauses = Vec::new();
    let mut bind_params: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();

    if let Some(start) = start {
        clauses.push(if exclusive_end {
            "julianday(created_at) >= julianday(?)"
        } else {
            "created_at >= ?"
        });
        bind_params.push(Box::new(start.clone()));
    }
    if let Some(end) = end {
        clauses.push(if exclusive_end {
            "julianday(created_at) < julianday(?)"
        } else {
            "created_at <= ?"
        });
        bind_params.push(Box::new(end.clone()));
    }

    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", clauses.join(" AND "))
    };
    let sql = format!(
        "SELECT platform, COUNT(*)
         FROM usage_session_archive{}
         GROUP BY platform
         ORDER BY platform ASC",
        where_sql
    );

    let params_ref: Vec<&dyn rusqlite::types::ToSql> =
        bind_params.iter().map(|param| param.as_ref()).collect();
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map(params_ref.as_slice(), |row| {
            Ok(SessionArchivePlatformSummary {
                platform: row.get(0)?,
                session_count: row.get(1)?,
            })
        })?
        .filter_map(|row| row.ok())
        .collect();
    Ok(rows)
}

pub fn get_session_archive_daily_trends(
    conn: &Connection,
    start: &Option<String>,
    end: &Option<String>,
) -> Result<Vec<SessionArchiveDailyTrend>, rusqlite::Error> {
    get_session_archive_daily_trends_with_window(conn, start, end, false)
}
/// Explicit UTC calendar window; the end date includes its entire day.
pub fn get_session_archive_daily_trends_utc(
    conn: &Connection,
    start: &Option<String>,
    end: &Option<String>,
) -> Result<Vec<SessionArchiveDailyTrend>, rusqlite::Error> {
    let (start, end) = utc_report_date_bounds(start, end)?;
    get_session_archive_daily_trends_with_window(conn, &start, &end, true)
}
fn get_session_archive_daily_trends_with_window(
    conn: &Connection,
    start: &Option<String>,
    end: &Option<String>,
    exclusive_end: bool,
) -> Result<Vec<SessionArchiveDailyTrend>, rusqlite::Error> {
    let mut clauses = Vec::new();
    let mut bind_params: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();

    if let Some(start) = start {
        clauses.push(if exclusive_end {
            "julianday(created_at) >= julianday(?)"
        } else {
            "created_at >= ?"
        });
        bind_params.push(Box::new(start.clone()));
    }
    if let Some(end) = end {
        clauses.push(if exclusive_end {
            "julianday(created_at) < julianday(?)"
        } else {
            "created_at <= ?"
        });
        bind_params.push(Box::new(end.clone()));
    }

    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", clauses.join(" AND "))
    };
    let date_expr = if exclusive_end {
        "date(created_at)"
    } else {
        "substr(created_at, 1, 10)"
    };
    let sql = format!(
        "SELECT {date_expr}, platform, COUNT(*)
         FROM usage_session_archive{}
         GROUP BY {date_expr}, platform
         ORDER BY {date_expr} ASC, platform ASC",
        where_sql
    );

    let params_ref: Vec<&dyn rusqlite::types::ToSql> =
        bind_params.iter().map(|param| param.as_ref()).collect();
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map(params_ref.as_slice(), |row| {
            Ok(SessionArchiveDailyTrend {
                date: row.get(0)?,
                platform: row.get(1)?,
                session_count: row.get(2)?,
            })
        })?
        .filter_map(|row| row.ok())
        .collect();
    Ok(rows)
}

const SESSION_ARCHIVE_PLATFORM_COUNT_SQL: &str = "SELECT platform, COUNT(*)
     FROM usage_session_archive
     GROUP BY platform
     ORDER BY platform ASC";

const SESSION_ARCHIVE_PLATFORM_RANGE_COUNT_SQL: &str = "SELECT platform, COUNT(*)
     FROM usage_session_archive
     WHERE created_at >= ?1 AND created_at < ?2
     GROUP BY platform
     ORDER BY platform ASC";

/// Counts archived sessions per platform across the full history.
pub fn count_session_archive_by_platform(
    conn: &Connection,
) -> Result<Vec<SessionArchivePlatformSummary>, rusqlite::Error> {
    let mut stmt = conn.prepare(SESSION_ARCHIVE_PLATFORM_COUNT_SQL)?;
    let rows = stmt.query_map([], |row| {
        Ok(SessionArchivePlatformSummary {
            platform: row.get(0)?,
            session_count: row.get(1)?,
        })
    })?;
    rows.collect()
}

/// Counts archived sessions per platform whose `created_at` falls in the
/// half-open UTC range `[start, end)`.
pub fn count_session_archive_by_platform_between(
    conn: &Connection,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
) -> Result<Vec<SessionArchivePlatformSummary>, rusqlite::Error> {
    // created_at 由 upsert_session_archive_entry 以 DateTime<Utc>::to_rfc3339() 写入
    // （`+00:00` 后缀），边界用同一格式，字符串比较与时间先后一致。
    let mut stmt = conn.prepare(SESSION_ARCHIVE_PLATFORM_RANGE_COUNT_SQL)?;
    let rows = stmt.query_map(params![start.to_rfc3339(), end.to_rfc3339()], |row| {
        Ok(SessionArchivePlatformSummary {
            platform: row.get(0)?,
            session_count: row.get(1)?,
        })
    })?;
    rows.collect()
}

// ═══════════════════════════════════════════════════════════
// V2 聚合查询
//
// Deprecated ccr-db dashboard surface: ccr-ui usage dashboard reads
// llmusage via `ccr-ui/src-tauri/src/llmusage_adapter` now. Keep these
// queries for legacy database compatibility and old tests only.
// ═══════════════════════════════════════════════════════════

/// 使用量汇总
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageSummary {
    pub total_requests: i64,
    pub total_input_tokens: i64,
    pub total_output_tokens: i64,
    pub total_cache_read_tokens: i64,
    pub total_cost_usd: f64,
    pub cache_efficiency: f64,
}

/// 每日趋势
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DailyTrend {
    pub date: String,
    pub request_count: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cost_usd: f64,
}

/// 模型统计
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelStat {
    pub model: String,
    pub request_count: i64,
    pub total_tokens: i64,
    pub total_cost: f64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_creation_tokens: i64,
    pub cost_with_cache: f64,
    pub cost_without_cache: f64,
    pub cache_savings: f64,
    pub pricing_status: String,
    pub pricing_source: Option<String>,
    pub pricing_rate: Option<String>,
}

/// 项目统计
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectStat {
    pub project_path: String,
    pub request_count: i64,
    pub total_tokens: i64,
    pub total_cost: f64,
}

/// 平台汇总
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlatformSummaryStat {
    pub platform: String,
    pub request_count: i64,
    pub total_tokens: i64,
    pub total_cost: f64,
}

/// 平台每日趋势
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlatformDailyTrend {
    pub date: String,
    pub platform: String,
    pub request_count: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cost_usd: f64,
}

/// 分页日志
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaginatedLogs {
    pub records: Vec<UsageRecord>,
    pub total: Option<i64>,
    pub page: i64,
    pub page_size: i64,
    pub next_cursor: Option<String>,
}

/// 构建平台+时间范围的 WHERE 子句和参数
fn build_where_clause(
    platform: &Option<String>,
    start: &Option<String>,
    end: &Option<String>,
) -> (String, Vec<Box<dyn rusqlite::types::ToSql>>) {
    let mut conditions: Vec<String> = Vec::new();
    let mut bind_params: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();

    if let Some(p) = platform {
        bind_params.push(Box::new(p.clone()));
        conditions.push(format!("platform = ?{}", bind_params.len()));
    }
    if let Some(s) = start {
        // 纯日期 "YYYY-MM-DD" 自然 <= 任何当天的 RFC3339 时间戳，无需补齐
        bind_params.push(Box::new(s.clone()));
        conditions.push(format!("recorded_at >= ?{}", bind_params.len()));
    }
    if let Some(e) = end {
        // 前端传纯日期 "YYYY-MM-DD"，但 recorded_at 是 RFC3339 格式
        // "2026-02-15" < "2026-02-15T00:00:00Z"，会排除当天记录
        // 追加 T23:59:59Z 确保包含当天所有记录
        let end_val = if e.len() == 10 && !e.contains('T') {
            format!("{}T23:59:59Z", e)
        } else {
            e.clone()
        };
        bind_params.push(Box::new(end_val));
        conditions.push(format!("recorded_at <= ?{}", bind_params.len()));
    }

    let where_sql = if conditions.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", conditions.join(" AND "))
    };

    (where_sql, bind_params)
}

fn build_daily_agg_where_clause(
    platform: &Option<String>,
    start: &Option<String>,
    end: &Option<String>,
) -> (String, Vec<Box<dyn rusqlite::types::ToSql>>) {
    let mut conditions: Vec<String> = Vec::new();
    let mut bind_params: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();

    if let Some(p) = platform {
        bind_params.push(Box::new(p.clone()));
        conditions.push(format!("platform = ?{}", bind_params.len()));
    }
    if let Some(s) = start {
        bind_params.push(Box::new(s.clone()));
        conditions.push(format!("date >= ?{}", bind_params.len()));
    }
    if let Some(e) = end {
        bind_params.push(Box::new(e.clone()));
        conditions.push(format!("date <= ?{}", bind_params.len()));
    }

    let where_sql = if conditions.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", conditions.join(" AND "))
    };

    (where_sql, bind_params)
}

/// 构建日志分页查询的 WHERE 子句和参数
fn build_logs_where_clause(
    platform: &Option<String>,
    model_filter: &Option<String>,
    start: &Option<String>,
    end: &Option<String>,
) -> (String, Vec<Box<dyn rusqlite::types::ToSql>>) {
    let mut conditions: Vec<String> = Vec::new();
    let mut bind_params: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();

    if let Some(p) = platform {
        bind_params.push(Box::new(p.clone()));
        conditions.push(format!("platform = ?{}", bind_params.len()));
    }
    if let Some(m) = model_filter {
        bind_params.push(Box::new(m.clone()));
        conditions.push(format!("model = ?{}", bind_params.len()));
    }
    if let Some(s) = start {
        bind_params.push(Box::new(s.clone()));
        conditions.push(format!("recorded_at >= ?{}", bind_params.len()));
    }
    if let Some(e) = end {
        let end_val = if e.len() == 10 && !e.contains('T') {
            format!("{}T23:59:59Z", e)
        } else {
            e.clone()
        };
        bind_params.push(Box::new(end_val));
        conditions.push(format!("recorded_at <= ?{}", bind_params.len()));
    }

    let where_sql = if conditions.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", conditions.join(" AND "))
    };
    (where_sql, bind_params)
}

/// 获取使用量汇总
#[deprecated(
    since = "0.7.0",
    note = "legacy ccr-db usage summary query; ccr-ui usage dashboard now reads llmusage Dashboard::overview."
)]
#[allow(dead_code)]
pub fn get_usage_summary(
    conn: &Connection,
    platform: &Option<String>,
    start: &Option<String>,
    end: &Option<String>,
) -> Result<UsageSummary, rusqlite::Error> {
    let (where_sql, bind_params) = build_where_clause(platform, start, end);
    let sql = format!(
        "SELECT COUNT(*), COALESCE(SUM(input_tokens),0), COALESCE(SUM(output_tokens),0),
                COALESCE(SUM(cache_read_tokens),0), COALESCE(SUM(cost_usd),0)
         FROM usage_records{}",
        where_sql
    );

    let params_ref: Vec<&dyn rusqlite::types::ToSql> =
        bind_params.iter().map(|p| p.as_ref()).collect();
    conn.query_row(&sql, params_ref.as_slice(), |row| {
        let total_requests: i64 = row.get(0)?;
        let total_input: i64 = row.get(1)?;
        let total_output: i64 = row.get(2)?;
        let total_cache: i64 = row.get(3)?;
        let total_cost: f64 = row.get(4)?;
        let all_input = total_input + total_cache;
        let cache_efficiency = if all_input > 0 {
            total_cache as f64 / all_input as f64
        } else {
            0.0
        };
        Ok(UsageSummary {
            total_requests,
            total_input_tokens: total_input,
            total_output_tokens: total_output,
            total_cache_read_tokens: total_cache,
            total_cost_usd: total_cost,
            cache_efficiency,
        })
    })
}

/// 获取每日趋势（从预聚合表查询）
#[deprecated(
    since = "0.7.0",
    note = "legacy ccr-db daily trend query; ccr-ui usage dashboard now reads llmusage Dashboard::trends_daily."
)]
#[allow(dead_code)]
pub fn get_daily_trends(
    conn: &Connection,
    platform: &Option<String>,
    start: &Option<String>,
    end: &Option<String>,
) -> Result<Vec<DailyTrend>, rusqlite::Error> {
    let (where_sql, bind_params) = build_daily_agg_where_clause(platform, start, end);

    let sql = format!(
        "SELECT date, SUM(request_count), SUM(input_tokens), SUM(output_tokens),
                SUM(cache_read_tokens), SUM(cost_usd)
         FROM usage_daily_agg{}
         GROUP BY date ORDER BY date ASC",
        where_sql
    );

    let params_ref: Vec<&dyn rusqlite::types::ToSql> =
        bind_params.iter().map(|p| p.as_ref()).collect();
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map(params_ref.as_slice(), |row| {
            Ok(DailyTrend {
                date: row.get(0)?,
                request_count: row.get(1)?,
                input_tokens: row.get::<_, i64>(2).unwrap_or(0),
                output_tokens: row.get::<_, i64>(3).unwrap_or(0),
                cache_read_tokens: row.get::<_, i64>(4).unwrap_or(0),
                cost_usd: row.get::<_, f64>(5).unwrap_or(0.0),
            })
        })?
        .filter_map(|r| r.ok())
        .collect();
    Ok(rows)
}

/// 获取按平台聚合的汇总（从预聚合表查询）
#[deprecated(
    since = "0.7.0",
    note = "legacy ccr-db platform summary query; ccr-ui usage dashboard now reads llmusage Dashboard payloads."
)]
#[allow(dead_code)]
pub fn get_platform_summaries(
    conn: &Connection,
    start: &Option<String>,
    end: &Option<String>,
) -> Result<Vec<PlatformSummaryStat>, rusqlite::Error> {
    let (where_sql, bind_params) = build_daily_agg_where_clause(&None, start, end);
    let sql = format!(
        "SELECT platform,
                SUM(request_count),
                SUM(input_tokens + output_tokens),
                SUM(cost_usd)
         FROM usage_daily_agg{}
         GROUP BY platform
         ORDER BY platform ASC",
        where_sql
    );

    let params_ref: Vec<&dyn rusqlite::types::ToSql> =
        bind_params.iter().map(|p| p.as_ref()).collect();
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map(params_ref.as_slice(), |row| {
            Ok(PlatformSummaryStat {
                platform: row.get(0)?,
                request_count: row.get(1)?,
                total_tokens: row.get::<_, i64>(2).unwrap_or(0),
                total_cost: row.get::<_, f64>(3).unwrap_or(0.0),
            })
        })?
        .filter_map(|r| r.ok())
        .collect();
    Ok(rows)
}

/// 获取按 (date, platform) 聚合的趋势（从预聚合表查询）
#[deprecated(
    since = "0.7.0",
    note = "legacy ccr-db platform trend query; ccr-ui usage dashboard now reads llmusage Dashboard payloads."
)]
#[allow(dead_code)]
pub fn get_daily_platform_trends(
    conn: &Connection,
    start: &Option<String>,
    end: &Option<String>,
) -> Result<Vec<PlatformDailyTrend>, rusqlite::Error> {
    let (where_sql, bind_params) = build_daily_agg_where_clause(&None, start, end);
    let sql = format!(
        "SELECT date, platform,
                SUM(request_count),
                SUM(input_tokens),
                SUM(output_tokens),
                SUM(cache_read_tokens),
                SUM(cost_usd)
         FROM usage_daily_agg{}
         GROUP BY date, platform
         ORDER BY date ASC, platform ASC",
        where_sql
    );

    let params_ref: Vec<&dyn rusqlite::types::ToSql> =
        bind_params.iter().map(|p| p.as_ref()).collect();
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map(params_ref.as_slice(), |row| {
            Ok(PlatformDailyTrend {
                date: row.get(0)?,
                platform: row.get(1)?,
                request_count: row.get(2)?,
                input_tokens: row.get::<_, i64>(3).unwrap_or(0),
                output_tokens: row.get::<_, i64>(4).unwrap_or(0),
                cache_read_tokens: row.get::<_, i64>(5).unwrap_or(0),
                cost_usd: row.get::<_, f64>(6).unwrap_or(0.0),
            })
        })?
        .filter_map(|r| r.ok())
        .collect();
    Ok(rows)
}

/// 获取模型统计
#[deprecated(
    since = "0.7.0",
    note = "legacy ccr-db model stats query; ccr-ui usage dashboard now reads llmusage Dashboard::model_breakdown."
)]
#[allow(dead_code)]
pub fn get_model_stats(
    conn: &Connection,
    platform: &Option<String>,
    start: &Option<String>,
    end: &Option<String>,
) -> Result<Vec<ModelStat>, rusqlite::Error> {
    let (where_sql, bind_params) = build_where_clause(platform, start, end);
    let sql = format!(
        "SELECT COALESCE(model,'unknown'), COUNT(*),
                COALESCE(SUM(input_tokens), 0),
                COALESCE(SUM(output_tokens), 0),
                COALESCE(SUM(cache_read_tokens), 0),
                COALESCE(SUM(cache_creation_tokens), 0),
                COALESCE(SUM(input_tokens + output_tokens + cache_read_tokens + cache_creation_tokens), 0),
                COALESCE(SUM(cost_usd), 0),
                COALESCE(SUM(cost_with_cache_usd), 0),
                COALESCE(SUM(cost_without_cache_usd), 0),
                CASE
                  WHEN SUM(CASE WHEN pricing_status = 'unpriced' THEN 1 ELSE 0 END) > 0 THEN 'unpriced'
                  WHEN SUM(CASE WHEN pricing_status = 'legacy_alias' THEN 1 ELSE 0 END) > 0 THEN 'legacy_alias'
                  ELSE 'priced'
                END,
                MAX(pricing_source)
         FROM usage_records{}
         GROUP BY COALESCE(model,'unknown') ORDER BY COUNT(*) DESC",
        where_sql
    );

    let params_ref: Vec<&dyn rusqlite::types::ToSql> =
        bind_params.iter().map(|p| p.as_ref()).collect();
    let catalog = ModelRateCatalog::official();
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map(params_ref.as_slice(), |row| {
            let model = row.get::<_, String>(0)?;
            let total_cost = row.get::<_, f64>(7).unwrap_or(0.0);
            let mut cost_with_cache = row.get::<_, f64>(8).unwrap_or(0.0);
            let cost_without_cache = row.get::<_, f64>(9).unwrap_or(0.0);
            if cost_with_cache == 0.0 && total_cost != 0.0 {
                cost_with_cache = total_cost;
            }
            Ok(ModelStat {
                pricing_rate: catalog.rate_summary(&model),
                model,
                request_count: row.get(1)?,
                input_tokens: row.get::<_, i64>(2).unwrap_or(0),
                output_tokens: row.get::<_, i64>(3).unwrap_or(0),
                cache_read_tokens: row.get::<_, i64>(4).unwrap_or(0),
                cache_creation_tokens: row.get::<_, i64>(5).unwrap_or(0),
                total_tokens: row.get::<_, i64>(6).unwrap_or(0),
                total_cost,
                cost_with_cache,
                cost_without_cache,
                cache_savings: (cost_without_cache - cost_with_cache).max(0.0),
                pricing_status: row
                    .get::<_, Option<String>>(10)
                    .unwrap_or(None)
                    .unwrap_or_else(|| "unpriced".to_string()),
                pricing_source: row.get::<_, Option<String>>(11).unwrap_or(None),
            })
        })?
        .filter_map(|r| r.ok())
        .collect();
    Ok(rows)
}

/// 获取项目统计
#[deprecated(
    since = "0.7.0",
    note = "legacy ccr-db project stats query; ccr-ui usage dashboard now reads llmusage Dashboard::project_breakdown."
)]
#[allow(dead_code)]
pub fn get_project_stats(
    conn: &Connection,
    platform: &Option<String>,
    start: &Option<String>,
    end: &Option<String>,
) -> Result<Vec<ProjectStat>, rusqlite::Error> {
    let (where_sql, bind_params) = build_where_clause(platform, start, end);
    let sql = format!(
        "SELECT project_path, COUNT(*),
                SUM(input_tokens + output_tokens + cache_read_tokens),
                SUM(cost_usd)
         FROM usage_records{}
         GROUP BY project_path ORDER BY COUNT(*) DESC",
        where_sql
    );

    let params_ref: Vec<&dyn rusqlite::types::ToSql> =
        bind_params.iter().map(|p| p.as_ref()).collect();
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map(params_ref.as_slice(), |row| {
            Ok(ProjectStat {
                project_path: row.get(0)?,
                request_count: row.get(1)?,
                total_tokens: row.get::<_, i64>(2).unwrap_or(0),
                total_cost: row.get::<_, f64>(3).unwrap_or(0.0),
            })
        })?
        .filter_map(|r| r.ok())
        .collect();
    Ok(rows)
}

/// 获取热力图数据（从预聚合表查询）
#[deprecated(
    since = "0.7.0",
    note = "legacy ccr-db heatmap query; ccr-ui usage dashboard now reads llmusage Dashboard::heatmap."
)]
#[allow(dead_code)]
pub fn get_heatmap_data(
    conn: &Connection,
    platform: &Option<String>,
    days: i64,
) -> Result<HashMap<String, i64>, rusqlite::Error> {
    let cutoff = Utc::now() - chrono::Duration::days(days);
    let cutoff_str = cutoff.format("%Y-%m-%d").to_string();

    let (where_sql, bind_params) = build_daily_agg_where_clause(platform, &Some(cutoff_str), &None);

    let sql = format!(
        "SELECT date, SUM(request_count) FROM usage_daily_agg{} GROUP BY date",
        where_sql
    );

    let params_ref: Vec<&dyn rusqlite::types::ToSql> =
        bind_params.iter().map(|p| p.as_ref()).collect();
    let mut stmt = conn.prepare(&sql)?;
    let mut map = HashMap::new();
    let rows = stmt.query_map(params_ref.as_slice(), |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    })?;
    for row in rows.flatten() {
        map.insert(row.0, row.1);
    }
    Ok(map)
}

/// 获取分页日志
#[deprecated(
    since = "0.7.0",
    note = "legacy ccr-db offset log query; ccr-ui usage dashboard now reads llmusage Dashboard::logs."
)]
#[allow(dead_code, clippy::too_many_arguments)]
pub fn get_paginated_logs(
    conn: &Connection,
    platform: &Option<String>,
    start: &Option<String>,
    end: &Option<String>,
    page: i64,
    page_size: i64,
    model_filter: &Option<String>,
    include_total: bool,
) -> Result<PaginatedLogs, rusqlite::Error> {
    let (where_sql, mut bind_params) = build_logs_where_clause(platform, model_filter, start, end);

    let total = if include_total {
        let count_sql = format!("SELECT COUNT(*) FROM usage_records{}", where_sql);
        let params_ref: Vec<&dyn rusqlite::types::ToSql> =
            bind_params.iter().map(|p| p.as_ref()).collect();
        Some(conn.query_row(&count_sql, params_ref.as_slice(), |row| row.get(0))?)
    } else {
        None
    };

    // Data
    let offset = (page - 1) * page_size;
    bind_params.push(Box::new(page_size));
    bind_params.push(Box::new(offset));
    let data_sql = format!(
        "SELECT {} FROM usage_records{} ORDER BY recorded_at DESC, id DESC LIMIT ?{} OFFSET ?{}",
        USAGE_RECORD_COLUMNS,
        where_sql,
        bind_params.len() - 1,
        bind_params.len()
    );

    let params_ref2: Vec<&dyn rusqlite::types::ToSql> =
        bind_params.iter().map(|p| p.as_ref()).collect();
    let mut stmt = conn.prepare(&data_sql)?;
    let records = stmt
        .query_map(params_ref2.as_slice(), UsageRecord::from_row)?
        .filter_map(|r| r.ok())
        .collect();

    Ok(PaginatedLogs {
        records,
        total,
        page,
        page_size,
        next_cursor: None,
    })
}

fn parse_cursor(cursor: &str) -> Option<(String, String)> {
    let mut parts = cursor.splitn(2, '|');
    let recorded_at = parts.next()?.trim().to_string();
    let id = parts.next()?.trim().to_string();
    if recorded_at.is_empty() || id.is_empty() {
        return None;
    }
    Some((recorded_at, id))
}

fn format_cursor(record: &UsageRecord) -> String {
    format!("{}|{}", record.recorded_at.to_rfc3339(), record.id)
}

/// 基于游标分页日志（Keyset Pagination）
#[deprecated(
    since = "0.7.0",
    note = "legacy ccr-db cursor log query; ccr-ui usage dashboard now reads llmusage Dashboard::logs."
)]
#[allow(dead_code, clippy::too_many_arguments)]
pub fn get_logs_by_cursor(
    conn: &Connection,
    platform: &Option<String>,
    start: &Option<String>,
    end: &Option<String>,
    page_size: i64,
    model_filter: &Option<String>,
    cursor: &Option<String>,
    include_total: bool,
) -> Result<PaginatedLogs, rusqlite::Error> {
    let (base_where, mut bind_params) = build_logs_where_clause(platform, model_filter, start, end);
    let mut conditions = if base_where.is_empty() {
        Vec::new()
    } else {
        vec![base_where.trim_start_matches(" WHERE ").to_string()]
    };

    if let Some(raw_cursor) = cursor
        && let Some((recorded_at, id)) = parse_cursor(raw_cursor)
    {
        bind_params.push(Box::new(recorded_at.clone()));
        let recorded_idx = bind_params.len();
        bind_params.push(Box::new(recorded_at));
        let recorded_eq_idx = bind_params.len();
        bind_params.push(Box::new(id));
        let id_idx = bind_params.len();
        conditions.push(format!(
            "(recorded_at < ?{} OR (recorded_at = ?{} AND id < ?{}))",
            recorded_idx, recorded_eq_idx, id_idx
        ));
    }

    let where_sql = if conditions.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", conditions.join(" AND "))
    };

    let total = if include_total {
        let (count_where, count_params) =
            build_logs_where_clause(platform, model_filter, start, end);
        let count_sql = format!("SELECT COUNT(*) FROM usage_records{}", count_where);
        let count_params_ref: Vec<&dyn rusqlite::types::ToSql> =
            count_params.iter().map(|p| p.as_ref()).collect();
        Some(conn.query_row(&count_sql, count_params_ref.as_slice(), |row| row.get(0))?)
    } else {
        None
    };

    bind_params.push(Box::new(page_size + 1));
    let limit_idx = bind_params.len();
    let sql = format!(
        "SELECT {} FROM usage_records{} ORDER BY recorded_at DESC, id DESC LIMIT ?{}",
        USAGE_RECORD_COLUMNS, where_sql, limit_idx
    );

    let params_ref: Vec<&dyn rusqlite::types::ToSql> =
        bind_params.iter().map(|p| p.as_ref()).collect();
    let mut stmt = conn.prepare(&sql)?;
    let mut records: Vec<UsageRecord> = stmt
        .query_map(params_ref.as_slice(), UsageRecord::from_row)?
        .filter_map(|r| r.ok())
        .collect();

    let next_cursor = if records.len() as i64 > page_size {
        records.pop();
        records.last().map(format_cursor)
    } else {
        None
    };

    Ok(PaginatedLogs {
        records,
        total,
        page: 1,
        page_size,
        next_cursor,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, deprecated)]
mod tests {
    use super::*;
    use crate::database::schema::CREATE_TABLES_SQL;
    use uuid::Uuid;

    fn setup_test_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(CREATE_TABLES_SQL).unwrap();
        // 添加 v3/v11 列（CREATE_TABLES_SQL 是早期 schema，不含后续扩展）
        for stmt in &[
            "ALTER TABLE usage_records ADD COLUMN model TEXT",
            "ALTER TABLE usage_records ADD COLUMN input_tokens INTEGER DEFAULT 0",
            "ALTER TABLE usage_records ADD COLUMN output_tokens INTEGER DEFAULT 0",
            "ALTER TABLE usage_records ADD COLUMN cache_read_tokens INTEGER DEFAULT 0",
            "ALTER TABLE usage_records ADD COLUMN cost_usd REAL DEFAULT 0",
            "ALTER TABLE usage_sources ADD COLUMN source_state TEXT NOT NULL DEFAULT 'live'",
            "ALTER TABLE usage_sources ADD COLUMN file_size INTEGER",
            "ALTER TABLE usage_sources ADD COLUMN modified_at TEXT",
            "ALTER TABLE usage_sources ADD COLUMN last_seen_at TEXT",
            "ALTER TABLE usage_sources ADD COLUMN raw_deleted_at TEXT",
            "CREATE TABLE IF NOT EXISTS usage_history_cursor (
                platform TEXT PRIMARY KEY,
                recent_window_days INTEGER NOT NULL DEFAULT 30,
                last_history_file_path TEXT,
                last_history_file_modified_at TEXT,
                last_history_offset INTEGER NOT NULL DEFAULT 0,
                recent_completed_at TEXT,
                history_completed_at TEXT,
                updated_at TEXT NOT NULL
            )",
            "CREATE TABLE IF NOT EXISTS usage_codex_checkpoint (
                source_id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL,
                project_path TEXT NOT NULL,
                model TEXT,
                last_line_number INTEGER NOT NULL DEFAULT 0,
                input_tokens INTEGER NOT NULL DEFAULT 0,
                cached_input_tokens INTEGER NOT NULL DEFAULT 0,
                output_tokens INTEGER NOT NULL DEFAULT 0,
                prefers_turn_completed INTEGER NOT NULL DEFAULT 0,
                updated_at TEXT NOT NULL
            )",
            "CREATE TABLE IF NOT EXISTS usage_session_archive (
                archive_id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL,
                platform TEXT NOT NULL,
                title TEXT,
                cwd TEXT NOT NULL,
                file_path TEXT NOT NULL,
                file_hash TEXT,
                message_count INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                source_state TEXT NOT NULL DEFAULT 'live',
                last_seen_at TEXT,
                raw_deleted_at TEXT,
                archived_at TEXT NOT NULL
            )",
        ] {
            let _ = conn.execute_batch(stmt);
        }
        conn
    }

    #[test]
    fn test_source_crud() {
        let conn = setup_test_db();

        let source = UsageSource {
            id: Uuid::new_v4().to_string(),
            platform: "claude".to_string(),
            file_path: "/home/user/.claude/projects/test/usage.jsonl".to_string(),
            file_hash: "abc123".to_string(),
            last_offset: 1024,
            source_state: UsageSourceState::Live,
            file_size: Some(1024),
            modified_at: Some(Utc::now()),
            last_seen_at: Some(Utc::now()),
            raw_deleted_at: None,
            updated_at: Utc::now(),
        };

        // Insert
        upsert_source(&conn, &source).unwrap();

        // Get by path
        let found = get_source_by_path(&conn, &source.file_path).unwrap();
        assert!(found.is_some());
        let found = found.unwrap();
        assert_eq!(found.platform, "claude");
        assert_eq!(found.last_offset, 1024);

        // Update offset
        let mut updated = source.clone();
        updated.last_offset = 2048;
        upsert_source(&conn, &updated).unwrap();

        let found = get_source_by_path(&conn, &source.file_path)
            .unwrap()
            .unwrap();
        assert_eq!(found.last_offset, 2048);
    }

    #[test]
    fn test_record_crud() {
        let conn = setup_test_db();

        let source_id = Uuid::new_v4().to_string();
        let record = UsageRecord {
            id: Uuid::new_v4().to_string(),
            platform: "claude".to_string(),
            project_path: "/home/user/projects/test".to_string(),
            record_json: r#"{"input_tokens": 100, "output_tokens": 50}"#.to_string(),
            recorded_at: Utc::now(),
            source_id: source_id.clone(),
            model: None,
            input_tokens: 0,
            output_tokens: 0,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            cost_usd: 0.0,
            cost_with_cache_usd: 0.0,
            cost_without_cache_usd: 0.0,
            pricing_status: "unpriced".to_string(),
            pricing_source: Some("unpriced".to_string()),
        };

        // Insert
        insert_record(&conn, &record).unwrap();

        // Get by platform
        let records = get_recent_records(&conn, "claude", 10).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].platform, "claude");

        // Count
        let count = count_records_by_platform(&conn, "claude").unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn test_batch_insert() {
        let conn = setup_test_db();

        let source_id = Uuid::new_v4().to_string();
        let records: Vec<UsageRecord> = (0..5)
            .map(|i| UsageRecord {
                id: Uuid::new_v4().to_string(),
                platform: "codex".to_string(),
                project_path: format!("/project/{}", i),
                record_json: format!(r#"{{"tokens": {}}}"#, i * 100),
                recorded_at: Utc::now(),
                source_id: source_id.clone(),
                model: None,
                input_tokens: 0,
                output_tokens: 0,
                cache_read_tokens: 0,
                cache_creation_tokens: 0,
                cost_usd: 0.0,
                cost_with_cache_usd: 0.0,
                cost_without_cache_usd: 0.0,
                pricing_status: "unpriced".to_string(),
                pricing_source: Some("unpriced".to_string()),
            })
            .collect();

        let inserted = insert_records_batch(&conn, &records).unwrap();
        assert_eq!(inserted, 5);

        let count = count_records_by_platform(&conn, "codex").unwrap();
        assert_eq!(count, 5);
    }

    #[test]
    fn test_delete_records_by_source_keeps_daily_agg_in_sync() {
        let conn = setup_test_db();
        let recorded_at = DateTime::parse_from_rfc3339("2026-03-20T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc);

        let source_a = "source-a".to_string();
        let source_b = "source-b".to_string();
        let records = vec![
            UsageRecord {
                id: "r-a".to_string(),
                platform: "codex".to_string(),
                project_path: "/project/a".to_string(),
                record_json: "{}".to_string(),
                recorded_at,
                source_id: source_a.clone(),
                model: Some("gpt-5".to_string()),
                input_tokens: 100,
                output_tokens: 20,
                cache_read_tokens: 10,
                cache_creation_tokens: 0,
                cost_usd: 1.0,
                cost_with_cache_usd: 1.0,
                cost_without_cache_usd: 1.0,
                pricing_status: "priced".to_string(),
                pricing_source: Some("test".to_string()),
            },
            UsageRecord {
                id: "r-b".to_string(),
                platform: "codex".to_string(),
                project_path: "/project/b".to_string(),
                record_json: "{}".to_string(),
                recorded_at,
                source_id: source_b.clone(),
                model: Some("gpt-5".to_string()),
                input_tokens: 200,
                output_tokens: 40,
                cache_read_tokens: 20,
                cache_creation_tokens: 0,
                cost_usd: 2.0,
                cost_with_cache_usd: 2.0,
                cost_without_cache_usd: 2.0,
                pricing_status: "priced".to_string(),
                pricing_source: Some("test".to_string()),
            },
        ];

        insert_records_batch(&conn, &records).unwrap();

        let before = get_daily_trends(&conn, &Some("codex".to_string()), &None, &None).unwrap();
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].request_count, 2);
        assert_eq!(before[0].input_tokens, 300);
        assert_eq!(before[0].output_tokens, 60);
        assert_eq!(before[0].cache_read_tokens, 30);

        delete_records_by_source(&conn, &source_a).unwrap();

        let after = get_daily_trends(&conn, &Some("codex".to_string()), &None, &None).unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].request_count, 1);
        assert_eq!(after[0].input_tokens, 200);
        assert_eq!(after[0].output_tokens, 40);
        assert_eq!(after[0].cache_read_tokens, 20);
        assert!((after[0].cost_usd - 2.0).abs() < 0.0001);
    }

    #[test]
    fn test_usage_stats() {
        let conn = setup_test_db();

        // Add some sources and records
        let source = UsageSource {
            id: Uuid::new_v4().to_string(),
            platform: "gemini".to_string(),
            file_path: "/test.jsonl".to_string(),
            file_hash: "hash123".to_string(),
            last_offset: 0,
            source_state: UsageSourceState::Live,
            file_size: Some(512),
            modified_at: Some(Utc::now()),
            last_seen_at: Some(Utc::now()),
            raw_deleted_at: None,
            updated_at: Utc::now(),
        };
        upsert_source(&conn, &source).unwrap();

        let record = UsageRecord {
            id: Uuid::new_v4().to_string(),
            platform: "gemini".to_string(),
            project_path: "/project".to_string(),
            record_json: "{}".to_string(),
            recorded_at: Utc::now(),
            source_id: source.id.clone(),
            model: None,
            input_tokens: 0,
            output_tokens: 0,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            cost_usd: 0.0,
            cost_with_cache_usd: 0.0,
            cost_without_cache_usd: 0.0,
            pricing_status: "unpriced".to_string(),
            pricing_source: Some("unpriced".to_string()),
        };
        insert_record(&conn, &record).unwrap();
    }

    #[test]
    fn test_platform_rollups_use_daily_agg() {
        let conn = setup_test_db();
        let source_id = Uuid::new_v4().to_string();
        let records = vec![
            UsageRecord {
                id: "claude-day1".to_string(),
                platform: "claude".to_string(),
                project_path: "/project/claude".to_string(),
                record_json: "{}".to_string(),
                recorded_at: DateTime::parse_from_rfc3339("2026-03-01T10:00:00Z")
                    .unwrap()
                    .with_timezone(&Utc),
                source_id: source_id.clone(),
                model: Some("claude-sonnet-4-6".to_string()),
                input_tokens: 100,
                output_tokens: 50,
                cache_read_tokens: 10,
                cache_creation_tokens: 0,
                cost_usd: 1.0,
                cost_with_cache_usd: 1.0,
                cost_without_cache_usd: 1.0,
                pricing_status: "priced".to_string(),
                pricing_source: Some("test".to_string()),
            },
            UsageRecord {
                id: "codex-day1".to_string(),
                platform: "codex".to_string(),
                project_path: "/project/codex".to_string(),
                record_json: "{}".to_string(),
                recorded_at: DateTime::parse_from_rfc3339("2026-03-01T12:00:00Z")
                    .unwrap()
                    .with_timezone(&Utc),
                source_id: source_id.clone(),
                model: Some("gpt-5".to_string()),
                input_tokens: 40,
                output_tokens: 20,
                cache_read_tokens: 0,
                cache_creation_tokens: 0,
                cost_usd: 0.4,
                cost_with_cache_usd: 0.4,
                cost_without_cache_usd: 0.4,
                pricing_status: "priced".to_string(),
                pricing_source: Some("test".to_string()),
            },
            UsageRecord {
                id: "claude-day2".to_string(),
                platform: "claude".to_string(),
                project_path: "/project/claude".to_string(),
                record_json: "{}".to_string(),
                recorded_at: DateTime::parse_from_rfc3339("2026-03-02T09:00:00Z")
                    .unwrap()
                    .with_timezone(&Utc),
                source_id,
                model: Some("claude-sonnet-4-6".to_string()),
                input_tokens: 80,
                output_tokens: 20,
                cache_read_tokens: 5,
                cache_creation_tokens: 0,
                cost_usd: 0.8,
                cost_with_cache_usd: 0.8,
                cost_without_cache_usd: 0.8,
                pricing_status: "priced".to_string(),
                pricing_source: Some("test".to_string()),
            },
        ];
        insert_records_batch(&conn, &records).unwrap();

        let summaries = get_platform_summaries(
            &conn,
            &Some("2026-03-01".to_string()),
            &Some("2026-03-02".to_string()),
        )
        .unwrap();
        assert_eq!(summaries.len(), 2);
        assert_eq!(summaries[0].platform, "claude");
        assert_eq!(summaries[0].request_count, 2);
        assert_eq!(summaries[0].total_tokens, 250);
        assert!((summaries[0].total_cost - 1.8).abs() < 0.0001);
        assert_eq!(summaries[1].platform, "codex");
        assert_eq!(summaries[1].request_count, 1);
        assert_eq!(summaries[1].total_tokens, 60);

        let daily = get_daily_platform_trends(
            &conn,
            &Some("2026-03-01".to_string()),
            &Some("2026-03-02".to_string()),
        )
        .unwrap();
        assert_eq!(daily.len(), 3);
        assert_eq!(daily[0].date, "2026-03-01");
        assert_eq!(daily[0].platform, "claude");
        assert_eq!(daily[0].request_count, 1);
        assert_eq!(daily[1].platform, "codex");
        assert_eq!(daily[2].date, "2026-03-02");
        assert_eq!(daily[2].platform, "claude");
        assert_eq!(daily[2].input_tokens, 80);
        assert_eq!(daily[2].output_tokens, 20);
    }

    #[test]
    #[allow(deprecated)]
    fn test_model_stats_include_fable_static_rate_summary() {
        let conn = setup_test_db();
        let source_id = Uuid::new_v4().to_string();
        let record = UsageRecord {
            id: "fable-model-stat".to_string(),
            platform: "claude".to_string(),
            project_path: "/project/claude".to_string(),
            record_json: "{}".to_string(),
            recorded_at: DateTime::parse_from_rfc3339("2026-07-03T02:00:00Z")
                .unwrap()
                .with_timezone(&Utc),
            source_id,
            model: Some("claude-fable-5".to_string()),
            input_tokens: 1_000_000,
            output_tokens: 400_000,
            cache_read_tokens: 200_000,
            cache_creation_tokens: 300_000,
            cost_usd: 33.95,
            cost_with_cache_usd: 33.95,
            cost_without_cache_usd: 35.0,
            pricing_status: "priced".to_string(),
            pricing_source: Some("official:anthropic".to_string()),
        };
        insert_record(&conn, &record).unwrap();

        let stats = get_model_stats(&conn, &Some("claude".to_string()), &None, &None).unwrap();
        let fable = stats
            .iter()
            .find(|row| row.model == "claude-fable-5")
            .expect("Fable model stat should be present");

        assert_eq!(fable.request_count, 1);
        assert_eq!(fable.total_tokens, 1_900_000);
        assert_eq!(fable.cache_creation_tokens, 300_000);
        assert!((fable.cost_with_cache - 33.95).abs() < 0.000_001);
        assert!((fable.cost_without_cache - 35.0).abs() < 0.000_001);
        assert!((fable.cache_savings - 1.05).abs() < 0.000_001);
        assert_eq!(fable.pricing_status, "priced");
        assert_eq!(fable.pricing_source.as_deref(), Some("official:anthropic"));
        assert_eq!(fable.pricing_rate.as_deref(), Some("10/1/50"));
    }

    #[test]
    fn test_paginated_logs_respects_date_and_model_filters() {
        let conn = setup_test_db();
        let source_id = Uuid::new_v4().to_string();

        let records = vec![
            UsageRecord {
                id: "r1".to_string(),
                platform: "codex".to_string(),
                project_path: "/p1".to_string(),
                record_json: "{}".to_string(),
                recorded_at: DateTime::parse_from_rfc3339("2026-01-01T10:00:00Z")
                    .unwrap()
                    .with_timezone(&Utc),
                source_id: source_id.clone(),
                model: Some("gpt-3.5".to_string()),
                input_tokens: 10,
                output_tokens: 10,
                cache_read_tokens: 0,
                cache_creation_tokens: 0,
                cost_usd: 0.1,
                cost_with_cache_usd: 0.1,
                cost_without_cache_usd: 0.1,
                pricing_status: "priced".to_string(),
                pricing_source: Some("test".to_string()),
            },
            UsageRecord {
                id: "r2".to_string(),
                platform: "codex".to_string(),
                project_path: "/p2".to_string(),
                record_json: "{}".to_string(),
                recorded_at: DateTime::parse_from_rfc3339("2026-01-02T12:00:00Z")
                    .unwrap()
                    .with_timezone(&Utc),
                source_id: source_id.clone(),
                model: Some("gpt-4o".to_string()),
                input_tokens: 20,
                output_tokens: 20,
                cache_read_tokens: 0,
                cache_creation_tokens: 0,
                cost_usd: 0.2,
                cost_with_cache_usd: 0.2,
                cost_without_cache_usd: 0.2,
                pricing_status: "priced".to_string(),
                pricing_source: Some("test".to_string()),
            },
            UsageRecord {
                id: "r3".to_string(),
                platform: "claude".to_string(),
                project_path: "/p3".to_string(),
                record_json: "{}".to_string(),
                recorded_at: DateTime::parse_from_rfc3339("2026-01-02T15:00:00Z")
                    .unwrap()
                    .with_timezone(&Utc),
                source_id,
                model: Some("claude-3.7-sonnet".to_string()),
                input_tokens: 30,
                output_tokens: 30,
                cache_read_tokens: 0,
                cache_creation_tokens: 0,
                cost_usd: 0.3,
                cost_with_cache_usd: 0.3,
                cost_without_cache_usd: 0.3,
                pricing_status: "priced".to_string(),
                pricing_source: Some("test".to_string()),
            },
        ];

        insert_records_batch(&conn, &records).unwrap();

        let page = get_paginated_logs(
            &conn,
            &Some("codex".to_string()),
            &Some("2026-01-02".to_string()),
            &Some("2026-01-02".to_string()),
            1,
            20,
            &Some("gpt-4o".to_string()),
            true,
        )
        .unwrap();

        assert_eq!(page.records.len(), 1);
        assert_eq!(page.records[0].id, "r2");
        assert_eq!(page.total, Some(1));
    }

    #[test]
    fn test_cursor_and_offset_first_page_consistency() {
        let conn = setup_test_db();
        let source_id = Uuid::new_v4().to_string();

        let mut records = Vec::new();
        for i in 0..30 {
            records.push(UsageRecord {
                id: format!("rid-{i:02}"),
                platform: "codex".to_string(),
                project_path: "/bulk".to_string(),
                record_json: "{}".to_string(),
                recorded_at: Utc::now() + chrono::Duration::seconds(i),
                source_id: source_id.clone(),
                model: Some("gpt-4o".to_string()),
                input_tokens: i,
                output_tokens: i,
                cache_read_tokens: 0,
                cache_creation_tokens: 0,
                cost_usd: i as f64 / 100.0,
                cost_with_cache_usd: i as f64 / 100.0,
                cost_without_cache_usd: i as f64 / 100.0,
                pricing_status: "priced".to_string(),
                pricing_source: Some("test".to_string()),
            });
        }
        insert_records_batch(&conn, &records).unwrap();

        let offset_page = get_paginated_logs(
            &conn,
            &Some("codex".to_string()),
            &None,
            &None,
            1,
            10,
            &Some("gpt-4o".to_string()),
            true,
        )
        .unwrap();
        let cursor_page = get_logs_by_cursor(
            &conn,
            &Some("codex".to_string()),
            &None,
            &None,
            10,
            &Some("gpt-4o".to_string()),
            &None,
            true,
        )
        .unwrap();

        assert_eq!(offset_page.records.len(), cursor_page.records.len());
        let offset_ids: Vec<&str> = offset_page.records.iter().map(|r| r.id.as_str()).collect();
        let cursor_ids: Vec<&str> = cursor_page.records.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(offset_ids, cursor_ids);
    }

    fn agent_archive_entry(archive_id: &str, member_id: &str) -> UsageSessionArchiveEntry {
        let now = DateTime::parse_from_rfc3339("2026-08-29T08:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        UsageSessionArchiveEntry {
            archive_id: archive_id.to_string(),
            session_id: member_id.to_string(),
            platform: "opencode".to_string(),
            title: Some(format!("Session {member_id}")),
            cwd: "/workspace".to_string(),
            file_path: "/data/opencode.db".to_string(),
            file_hash: Some(format!("hash-{member_id}")),
            source_variant: "opencode-sqlite".to_string(),
            source_kind: "sqlite_member".to_string(),
            source_member_id: member_id.to_string(),
            source_size: Some(1024),
            source_mtime_ns: Some(42),
            source_stat_hash: Some(format!("stat-{member_id}")),
            message_count: 2,
            user_message_count: 1,
            assistant_message_count: 1,
            tool_use_count: 0,
            source_fidelity: "full".to_string(),
            created_at: now,
            updated_at: now,
            source_state: UsageSourceState::Live,
            last_seen_at: Some(now),
            raw_deleted_at: None,
            archived_at: now,
        }
    }

    fn archive_entry_created_at(
        archive_id: &str,
        platform: &str,
        created_at: &str,
    ) -> UsageSessionArchiveEntry {
        let mut entry = agent_archive_entry(archive_id, archive_id);
        entry.platform = platform.to_string();
        entry.file_path = format!("/data/{archive_id}.jsonl");
        entry.created_at = DateTime::parse_from_rfc3339(created_at)
            .unwrap()
            .with_timezone(&Utc);
        entry
    }

    #[test]
    fn session_archive_counts_group_full_history_by_platform() {
        let conn = setup_test_db();
        for (id, platform, created_at) in [
            ("a", "claude", "2026-09-01T10:00:00Z"),
            ("b", "claude", "2026-09-20T10:00:00Z"),
            ("c", "omp", "2025-01-01T10:00:00Z"),
        ] {
            upsert_session_archive_entry(
                &conn,
                &archive_entry_created_at(id, platform, created_at),
            )
            .unwrap();
        }

        let counts = count_session_archive_by_platform(&conn).unwrap();

        assert_eq!(counts.len(), 2);
        assert_eq!(counts[0].platform, "claude");
        assert_eq!(counts[0].session_count, 2);
        assert_eq!(counts[1].platform, "omp");
        assert_eq!(counts[1].session_count, 1);
    }

    #[test]
    fn session_archive_range_counts_use_half_open_utc_bounds() {
        let conn = setup_test_db();
        for (id, created_at) in [
            ("before", "2026-09-17T23:59:59Z"),
            ("start", "2026-09-18T00:00:00Z"),
            ("end-day-morning", "2026-09-24T00:30:00Z"),
            ("end-day-night", "2026-09-24T23:59:59.500Z"),
            ("end", "2026-09-25T00:00:00Z"),
        ] {
            upsert_session_archive_entry(&conn, &archive_entry_created_at(id, "codex", created_at))
                .unwrap();
        }
        let start = DateTime::parse_from_rfc3339("2026-09-18T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let end = DateTime::parse_from_rfc3339("2026-09-25T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);

        let counts = count_session_archive_by_platform_between(&conn, start, end).unwrap();

        // 结束日当天的全部会话都计入；区间终点与起点前的会话不计入。
        assert_eq!(counts.len(), 1);
        assert_eq!(counts[0].platform, "codex");
        assert_eq!(counts[0].session_count, 3);
    }

    #[test]
    fn session_archive_platform_counts_use_covering_platform_indexes() {
        let conn = setup_test_db();
        let start = "2026-09-18T00:00:00+00:00";
        let end = "2026-09-25T00:00:00+00:00";
        // 全历史计数只读 platform，规划器选更窄的 (platform, source_state) 覆盖索引；
        // 范围计数没有 platform 等值条件，(platform, created_at) 索引只能做覆盖扫描，不能做范围定位。
        for (sql, bounds, expected_index) in [
            (
                SESSION_ARCHIVE_PLATFORM_COUNT_SQL,
                Vec::new(),
                "idx_usage_session_archive_platform_state",
            ),
            (
                SESSION_ARCHIVE_PLATFORM_RANGE_COUNT_SQL,
                vec![start, end],
                "idx_usage_session_archive_platform_created_at",
            ),
        ] {
            let mut stmt = conn
                .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                .expect("query plan should prepare");
            let details = stmt
                .query_map(rusqlite::params_from_iter(bounds), |row| {
                    row.get::<_, String>(3)
                })
                .expect("query plan rows should execute")
                .collect::<rusqlite::Result<Vec<_>>>()
                .expect("query plan rows should decode")
                .join("\n");
            assert!(
                details.contains(&format!("USING COVERING INDEX {expected_index}")),
                "unexpected plan: {details}"
            );
            // 覆盖索引按 platform 有序，GROUP BY / ORDER BY 不需要临时 B 树。
            assert!(
                !details.contains("TEMP B-TREE"),
                "unexpected plan: {details}"
            );
        }
    }

    #[test]
    fn agent_session_archive_ids_are_stable_opaque_and_member_scoped() {
        let first = agent_session_archive_id("opencode", "C:/Users/demo/opencode.db", "s1");
        let repeated = agent_session_archive_id("opencode", "C:/Users/demo/opencode.db", "s1");
        let second = agent_session_archive_id("opencode", "C:/Users/demo/opencode.db", "s2");
        assert_eq!(first, repeated);
        assert_ne!(first, second);
        assert!(first.starts_with("as-"));
        assert!(!first.contains("Users"));
        assert!(!first.contains("opencode.db"));
    }

    #[test]
    fn agent_session_archive_supports_shared_container_and_stable_keyset() {
        let conn = setup_test_db();
        let first = agent_archive_entry("archive-a", "session-a");
        let second = agent_archive_entry("archive-b", "session-b");
        upsert_session_archive_entry(&conn, &first).unwrap();
        upsert_session_archive_entry(&conn, &second).unwrap();

        let first_page = get_agent_session_archive_page(
            &conn,
            &AgentSessionArchiveQuery {
                platforms: vec!["opencode".to_string()],
                query: None,
                title_projection: None,
                cwd_prefix: None,
                started_at: None,
                ended_at: None,
                source_state: Some("live".to_string()),
                source_fidelity: None,
                cursor_updated_at: None,
                cursor_archive_id: None,
                limit: 1,
            },
        )
        .unwrap();
        assert_eq!(first_page.len(), 1);
        assert_eq!(first_page[0].archive_id, "archive-b");

        let second_page = get_agent_session_archive_page(
            &conn,
            &AgentSessionArchiveQuery {
                platforms: vec!["opencode".to_string()],
                query: None,
                title_projection: None,
                cwd_prefix: None,
                started_at: None,
                ended_at: None,
                source_state: Some("live".to_string()),
                source_fidelity: None,
                cursor_updated_at: Some(first_page[0].updated_at.to_rfc3339()),
                cursor_archive_id: Some(first_page[0].archive_id.clone()),
                limit: 1,
            },
        )
        .unwrap();
        assert_eq!(second_page.len(), 1);
        assert_eq!(second_page[0].archive_id, "archive-a");

        let mut updated = first;
        updated.archive_id = "replacement-id-must-not-win".to_string();
        updated.message_count = 3;
        upsert_session_archive_entry(&conn, &updated).unwrap();
        let stored = get_agent_session_archive_source(&conn, "archive-a")
            .unwrap()
            .unwrap();
        assert_eq!(stored.source_member_id, "session-a");
        assert!(
            get_agent_session_archive_source(&conn, "replacement-id-must-not-win")
                .unwrap()
                .is_none()
        );
    }
    #[test]
    fn utc_report_summary_and_trends_include_end_day_and_exclude_next_day() {
        let conn = setup_test_db();
        for (index, at) in [
            "1999-12-31T23:59:59Z",
            "2000-01-01T00:00:00Z",
            "2000-01-01T23:59:59.999Z",
            "2000-01-02T00:00:00Z",
            "2000-01-02T01:00:00+02:00",
            "1999-12-31T20:00:00-04:00",
        ]
        .into_iter()
        .enumerate()
        {
            conn.execute("INSERT INTO usage_session_archive(archive_id,session_id,platform,cwd,file_path,created_at,updated_at,archived_at) VALUES(?1,?1,'codex','/synthetic',?1,?2,?2,?2)",rusqlite::params![format!("s{index}"),at]).unwrap();
        }
        let start = Some("2000-01-01".into());
        let end = Some("2000-01-01".into());
        assert_eq!(
            get_session_archive_platform_summaries_utc(&conn, &start, &end).unwrap()[0]
                .session_count,
            4
        );
        let rows = get_session_archive_daily_trends_utc(&conn, &start, &end).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].date, "2000-01-01");
        assert_eq!(rows[0].session_count, 4);
        assert!(
            get_session_archive_platform_summaries_utc(&conn, &Some("invalid".into()), &end)
                .is_err()
        );
        // Existing callers retain their literal date-string contract.
        assert!(
            get_session_archive_platform_summaries(&conn, &start, &end)
                .unwrap()
                .is_empty()
        );
    }
}
