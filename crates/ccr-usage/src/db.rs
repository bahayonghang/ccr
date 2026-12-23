use chrono::{NaiveDate, SecondsFormat};
use rusqlite::{Connection, OpenFlags, ToSql, params_from_iter, types::Value};

use crate::{
    AppPaths, FeatureKey, UsageError,
    capabilities::{
        DbCapabilitySnapshot, MIN_SUPPORTED_SCHEMA_VERSION, read_schema_version, table_exists,
    },
    insights::{
        InsightsPayload, InsightsTally, TimeRow, aggregate_time_rows, build_payload,
        canonical_source_key,
    },
    queries::{
        DailyTrendDto, HeatmapPoint, HomeOverviewPayload, HomeOverviewPlatformStats,
        HomeOverviewSeriesItem, HomeOverviewSummary, ModelBreakdown, OverviewPayload,
        ProjectBreakdown, ProviderBreakdownDto, RecordedCost, SourceBreakdownDto,
        SourceDailySeries, SourceDay, TaggedProviderBreakdown, TokenSummary, UsagePeriodSummary,
        UsageRecordDto,
    },
    source::{SourceKind, merged_antigravity_sql, parse_source_filter},
    sync_status::{USAGE_IMPORT_COMMANDS, UsageSyncStatus},
    timezone::{ResolvedZone, parse_stored_timestamp, register_functions},
};

fn recorded_cost_columns() -> String {
    const PRICED: &str =
        "pricing_status IN ('static', 'snapshot', 'source_reported', 'priced', 'legacy_alias')";
    const MIXED: &str = "pricing_status = 'mixed'";
    format!(
        "COUNT(*), COUNT(CASE WHEN {PRICED} THEN 1 END),
         COUNT(CASE WHEN {MIXED} THEN 1 END),
         COALESCE(SUM(CASE WHEN {PRICED} OR {MIXED} THEN cost_with_cache_usd ELSE 0 END), 0.0)"
    )
}

fn read_recorded_cost(row: &rusqlite::Row<'_>, offset: usize) -> rusqlite::Result<RecordedCost> {
    let total: i64 = row.get(offset)?;
    let priced: i64 = row.get(offset + 1)?;
    let mixed: i64 = row.get(offset + 2)?;
    let amount = row.get(offset + 3)?;
    Ok(if mixed > 0 {
        RecordedCost::Mixed(amount)
    } else if priced == 0 {
        RecordedCost::Unavailable
    } else if priced == total {
        RecordedCost::Known(amount)
    } else {
        RecordedCost::Partial(amount)
    })
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ReportTimezone {
    #[default]
    Local,
    Utc,
}

/// Controls how typed source filters and returned source identities treat stored aliases.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum SourceProjection {
    #[default]
    Stored,
    UsagePage,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QueryFilter {
    pub source: Option<SourceKind>,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub since: Option<NaiveDate>,
    pub until: Option<NaiveDate>,
    pub project_hash: Option<String>,
    pub timezone: ReportTimezone,
    pub source_projection: SourceProjection,
}

#[derive(Debug, Clone)]
struct SqlFilter {
    clauses: Vec<String>,
    params: Vec<Value>,
}

impl SqlFilter {
    fn new() -> Self {
        Self {
            clauses: Vec::new(),
            params: Vec::new(),
        }
    }

    fn push(&mut self, clause: impl Into<String>, value: impl Into<Value>) {
        self.clauses.push(clause.into());
        self.params.push(value.into());
    }

    fn push_any(&mut self, column: &str, values: Vec<&str>) {
        if let [value] = values[..] {
            self.push(format!("{column} = ?"), value.to_string());
            return;
        }
        let placeholders = vec!["?"; values.len()].join(", ");
        self.push_raw(format!("{column} IN ({placeholders})"));
        self.params
            .extend(values.into_iter().map(|value| value.to_string().into()));
    }

    fn push_raw(&mut self, clause: impl Into<String>) {
        self.clauses.push(clause.into());
    }

    fn where_sql(&self) -> String {
        if self.clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", self.clauses.join(" AND "))
        }
    }

    fn param_refs(&self) -> Vec<&dyn ToSql> {
        self.params
            .iter()
            .map(|value| value as &dyn ToSql)
            .collect()
    }
}

impl QueryFilter {
    fn bucket_filter(
        &self,
        alias: Option<&str>,
        zone: &ResolvedZone,
        schema_version: i64,
    ) -> Result<SqlFilter, UsageError> {
        self.sql_filter(alias, "hour_start", zone, schema_version)
    }

    fn event_filter(
        &self,
        alias: Option<&str>,
        zone: &ResolvedZone,
        schema_version: i64,
    ) -> Result<SqlFilter, UsageError> {
        self.sql_filter(alias, "event_at", zone, schema_version)
    }

    fn sql_filter(
        &self,
        alias: Option<&str>,
        time_column: &str,
        zone: &ResolvedZone,
        schema_version: i64,
    ) -> Result<SqlFilter, UsageError> {
        let prefix = alias.map(|value| format!("{value}.")).unwrap_or_default();
        let mut filter = SqlFilter::new();
        if let Some(source) = self.source {
            let column = format!("{prefix}source");
            match self.source_projection {
                // 直接比较存储值，来源索引仍可用。
                SourceProjection::Stored => {
                    filter.push_any(&column, source.storage_keys(schema_version));
                }
                SourceProjection::UsagePage => filter.push(
                    format!("{} = ?", self.projected_source(&column)),
                    source.as_str().to_string(),
                ),
            }
        }
        if let Some(model) = self.model.as_ref() {
            filter.push(format!("{prefix}model = ?"), model.clone());
        }
        if let Some(provider) = self.provider.as_ref() {
            filter.push(format!("{prefix}provider_label = ?"), provider.clone());
        }
        if let Some(since) = self.since {
            filter.push(
                format!("{prefix}{time_column} >= ?"),
                zone.local_date_start_utc(since)?
                    .to_rfc3339_opts(SecondsFormat::Secs, true),
            );
        }
        if let Some(until) = self.until.and_then(|date| date.succ_opt()) {
            filter.push(
                format!("{prefix}{time_column} < ?"),
                zone.local_date_start_utc(until)?
                    .to_rfc3339_opts(SecondsFormat::Secs, true),
            );
        }
        if let Some(project_hash) = self.project_hash.as_ref() {
            filter.push(format!("{prefix}project_hash = ?"), project_hash.clone());
        }
        Ok(filter)
    }

    fn projected_source(&self, column: &str) -> String {
        match self.source_projection {
            SourceProjection::Stored => merged_antigravity_sql(column),
            SourceProjection::UsagePage => format!("ccr_usage_source_key({column})"),
        }
    }

    pub fn for_usage_page(mut self) -> Self {
        self.source_projection = SourceProjection::UsagePage;
        self
    }

    pub fn with_provider(mut self, provider: Option<String>) -> Self {
        self.provider = provider.map(|value| value.trim().to_string());
        self
    }
}

pub fn build_filter(
    platform: Option<String>,
    model: Option<String>,
    start_date: Option<String>,
    end_date: Option<String>,
) -> Result<QueryFilter, String> {
    Ok(QueryFilter {
        source: platform.as_deref().and_then(parse_source_filter),
        model: model.and_then(non_empty_string),
        provider: None,
        since: parse_optional_date(start_date.as_deref(), "start_date")?,
        until: parse_optional_date(end_date.as_deref(), "end_date")?,
        project_hash: None,
        ..Default::default()
    })
}

fn parse_optional_date(value: Option<&str>, label: &str) -> Result<Option<NaiveDate>, String> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .map(Some)
        .map_err(|error| format!("Invalid {label} '{value}': {error}"))
}

fn non_empty_string(value: String) -> Option<String> {
    let value = value.trim().to_string();
    (!value.is_empty()).then_some(value)
}

#[derive(Debug)]
pub struct Dashboard {
    paths: AppPaths,
    conn: Connection,
    capabilities: DbCapabilitySnapshot,
    local_zone: ResolvedZone,
}

pub fn open_dashboard(paths: AppPaths) -> Result<Dashboard, UsageError> {
    Dashboard::open(paths)
}

impl Dashboard {
    pub fn open(paths: AppPaths) -> Result<Self, UsageError> {
        if !paths.db_path.is_file() {
            return Err(UsageError::DbMissing(paths.db_path.clone()));
        }
        let conn = Connection::open_with_flags(
            &paths.db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
        )
        .map_err(|error| UsageError::DbUnreadable(error.to_string()))?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        register_functions(&conn)?;
        conn.create_scalar_function(
            "ccr_usage_source_key",
            1,
            rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC
                | rusqlite::functions::FunctionFlags::SQLITE_UTF8,
            |ctx| Ok(canonical_source_key(ctx.get_raw(0).as_str()?)),
        )?;
        let schema_version = read_schema_version(&conn)?;
        if schema_version.unwrap_or_default() < MIN_SUPPORTED_SCHEMA_VERSION {
            return Err(UsageError::SchemaUnsupported {
                expected: MIN_SUPPORTED_SCHEMA_VERSION,
                actual: schema_version,
            });
        }
        let capabilities = DbCapabilitySnapshot::from_connection(&conn)?;
        Ok(Self {
            paths,
            conn,
            capabilities,
            local_zone: ResolvedZone::local()?,
        })
    }

    // provider filter 附着在任意查询上时都要求 ProviderBreakdown 能力，
    // 否则旧 schema 会静默返回未过滤数据（契约禁止）。
    fn ensure_feature_for_filter(
        &self,
        feature: FeatureKey,
        filter: &QueryFilter,
    ) -> Result<(), UsageError> {
        self.capabilities.ensure(feature)?;
        if filter.provider.is_some() && feature != FeatureKey::ProviderBreakdown {
            self.capabilities.ensure(FeatureKey::ProviderBreakdown)?;
        }
        Ok(())
    }

    fn schema_version(&self) -> i64 {
        self.capabilities.schema_version.unwrap_or_default()
    }

    fn zone(&self, timezone: ReportTimezone) -> ResolvedZone {
        match timezone {
            ReportTimezone::Local => self.local_zone.clone(),
            ReportTimezone::Utc => ResolvedZone::utc(),
        }
    }

    /// Hold one SQLite read revision across a compound projection.
    pub fn with_read_snapshot<T>(
        &self,
        read: impl FnOnce(&Self) -> Result<T, UsageError>,
    ) -> Result<T, UsageError> {
        // Dropping the read transaction releases its revision, even when SQLite
        // already ended it because one section failed.
        let _snapshot = self.conn.unchecked_transaction()?;
        read(self)
    }

    /// Use the same zone that converts report filters to UTC bounds.
    pub fn report_date(
        &self,
        timezone: ReportTimezone,
        instant: chrono::DateTime<chrono::Utc>,
    ) -> NaiveDate {
        self.zone(timezone).date_at(instant)
    }

    /// Half-open UTC bounds `[start, end)` of the closed report-date range
    /// `[since, until]`, so callers can count other records over the same days.
    pub fn report_range_utc(
        &self,
        timezone: ReportTimezone,
        since: NaiveDate,
        until: NaiveDate,
    ) -> Result<(chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>), UsageError> {
        let zone = self.zone(timezone);
        let end = until
            .succ_opt()
            .ok_or_else(|| UsageError::Query(format!("invalid local date boundary: {until}")))?;
        Ok((
            zone.local_date_start_utc(since)?,
            zone.local_date_start_utc(end)?,
        ))
    }

    pub fn overview(&self, filter: &QueryFilter) -> Result<OverviewPayload, UsageError> {
        self.overview_with_clock(filter, None)
    }
    pub fn overview_at(
        &self,
        filter: &QueryFilter,
        as_of: chrono::DateTime<chrono::Utc>,
    ) -> Result<OverviewPayload, UsageError> {
        self.overview_with_clock(filter, Some(as_of))
    }
    fn overview_with_clock(
        &self,
        filter: &QueryFilter,
        as_of: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<OverviewPayload, UsageError> {
        let fixed = as_of.is_some();
        let as_of = as_of.unwrap_or_else(chrono::Utc::now);
        let recent = if fixed {
            "julianday(hour_start) BETWEEN julianday(cutoff.value) AND julianday(cutoff.upper)"
        } else {
            "hour_start >= cutoff.value"
        };
        self.ensure_feature_for_filter(FeatureKey::Overview, filter)?;
        let zone = self.zone(filter.timezone);
        let bucket_filter = filter.bucket_filter(None, &zone, self.schema_version())?;
        let source = filter.projected_source("source");
        let cutoff =
            (as_of - chrono::Duration::hours(24)).to_rfc3339_opts(SecondsFormat::Secs, true);
        let sql = format!(
            r#"
            WITH filtered AS (
                SELECT * FROM usage_bucket_30m{}
            )
            SELECT
                COALESCE(SUM(input_tokens), 0),
                COALESCE(SUM(cache_read_tokens), 0),
                COALESCE(SUM(output_tokens), 0),
                COALESCE(SUM(reasoning_output_tokens), 0),
                COALESCE(SUM(total_tokens), 0),
                COALESCE(SUM(CASE WHEN {recent} THEN input_tokens ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN {recent} THEN cache_read_tokens ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN {recent} THEN output_tokens ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN {recent} THEN reasoning_output_tokens ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN {recent} THEN total_tokens ELSE 0 END), 0),
                COALESCE(SUM(event_count), 0),
                COALESCE(SUM(CASE WHEN {recent} THEN event_count ELSE 0 END), 0),
                COALESCE(SUM(cost_with_cache_usd), 0.0),
                COUNT(DISTINCT {source}),
                COUNT(*)
            FROM filtered
            CROSS JOIN (SELECT ? AS value, ? AS upper) AS cutoff
            "#,
            bucket_filter.where_sql()
        );
        let mut params = bucket_filter.params.clone();
        params.push(Value::Text(cutoff));
        params.push(if fixed {
            Value::Text(as_of.to_rfc3339())
        } else {
            Value::Null
        });
        let values = self
            .conn
            .query_row(&sql, params_from_iter(params.iter()), |row| {
                Ok((
                    TokenSummary {
                        input_tokens: row.get(0)?,
                        cache_read_tokens: row.get(1)?,
                        output_tokens: row.get(2)?,
                        reasoning_output_tokens: row.get(3)?,
                        total_tokens: row.get(4)?,
                    },
                    TokenSummary {
                        input_tokens: row.get(5)?,
                        cache_read_tokens: row.get(6)?,
                        output_tokens: row.get(7)?,
                        reasoning_output_tokens: row.get(8)?,
                        total_tokens: row.get(9)?,
                    },
                    row.get(10)?,
                    row.get(11)?,
                    row.get(12)?,
                    row.get(13)?,
                    row.get(14)?,
                ))
            })?;
        let (
            total,
            last_24h,
            total_events,
            last_24h_events,
            total_cost_usd,
            source_count,
            bucket_count,
        ) = values;

        let (last_sync_at, last_export_at) = self.freshness();
        Ok(OverviewPayload {
            generated_at: if fixed {
                as_of.to_rfc3339()
            } else {
                crate::queries::generated_at()
            },
            cache_efficiency: total.cache_efficiency(),
            total,
            last_24h,
            source_count,
            bucket_count,
            total_events,
            last_24h_events,
            total_cost_usd,
            last_sync_at,
            last_export_at,
        })
    }

    fn freshness(&self) -> (Option<String>, Option<String>) {
        let freshness = self.conn.query_row(
            r#"
            SELECT
                MAX(CASE WHEN command IN (?1, ?2, ?3) THEN finished_at END),
                MAX(CASE WHEN command = 'export html' THEN finished_at END)
            FROM run_log
            WHERE status = 'success'
            "#,
            USAGE_IMPORT_COMMANDS,
            |row| Ok((row.get(0)?, row.get(1)?)),
        );
        freshness.unwrap_or_else(|error| {
            tracing::warn!(?error, "llmusage report: freshness query failed");
            (None, None)
        })
    }

    /// Read when usage was last imported and how the latest import ended.
    ///
    /// Unlike the freshness fields of [`OverviewPayload`], a failed read is an
    /// error here, so it cannot be mistaken for "no import recorded". `now`
    /// decides whether the worker lock has expired. Opens its own read
    /// snapshot; do not call it inside [`Self::with_read_snapshot`].
    pub fn usage_sync_status(
        &self,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Result<UsageSyncStatus, UsageError> {
        // 记录与锁必须取自同一版本：同步恰好在两次读取之间结束时，不能误报未正常结束。
        self.with_read_snapshot(|dashboard| Ok(crate::sync_status::read(&dashboard.conn, now)?))
    }

    /// Report heading metadata for a cursor page, without recalculating charts or totals.
    pub fn usage_record_context(&self, filter: &QueryFilter) -> UsageRecordContext {
        let actual_range = if filter.since.is_none() && filter.until.is_none() {
            self.usage_bucket_date_range(filter)
                .unwrap_or_else(|error| {
                    tracing::debug!(?error, "llmusage records: report date range unavailable");
                    None
                })
        } else {
            None
        };
        UsageRecordContext {
            actual_range,
            last_sync_at: self.freshness().0,
        }
    }

    fn usage_bucket_date_range(
        &self,
        filter: &QueryFilter,
    ) -> Result<Option<(String, String)>, UsageError> {
        self.ensure_feature_for_filter(FeatureKey::DailyTrends, filter)?;
        let zone = self.zone(filter.timezone);
        let bounds = filter.bucket_filter(None, &zone, self.schema_version())?;
        let date = zone.local_date_expr("hour_start");
        let sql = format!(
            "SELECT MIN({date}), MAX({date}) FROM usage_bucket_30m {}",
            bounds.where_sql()
        );
        Ok(self
            .conn
            .query_row(&sql, params_from_iter(bounds.param_refs()), |row| {
                let first: Option<String> = row.get(0)?;
                let last: Option<String> = row.get(1)?;
                Ok(first.zip(last))
            })?)
    }

    /// The use of 'mixed' in llmusage means contributing events disagree on
    /// pricing status. Its amount can contribute, and its coverage is uncertain.
    /// The known states include the historical priced and legacy-alias values.
    pub fn recorded_cost(&self, filter: &QueryFilter) -> Result<RecordedCost, UsageError> {
        self.ensure_feature_for_filter(FeatureKey::ModelBreakdown, filter)?;
        let zone = self.zone(filter.timezone);
        let filter = filter.bucket_filter(None, &zone, self.schema_version())?;
        let columns = recorded_cost_columns();
        let sql = format!(
            "SELECT {columns} FROM usage_bucket_30m{}",
            filter.where_sql()
        );
        Ok(self
            .conn
            .query_row(&sql, params_from_iter(filter.param_refs()), |row| {
                read_recorded_cost(row, 0)
            })?)
    }

    /// Only the four period comparison readings. An empty range has no baseline.
    pub fn usage_period_summary(
        &self,
        filter: &QueryFilter,
    ) -> Result<Option<UsagePeriodSummary>, UsageError> {
        self.ensure_feature_for_filter(FeatureKey::ModelBreakdown, filter)?;
        self.ensure_feature_for_filter(FeatureKey::Overview, filter)?;
        let zone = self.zone(filter.timezone);
        let filter = filter.bucket_filter(None, &zone, self.schema_version())?;
        let local_date = zone.local_date_expr("hour_start");
        let cost_columns = recorded_cost_columns();
        let sql = format!(
            r#"
            SELECT {cost_columns}, COALESCE(SUM(total_tokens), 0),
                   COALESCE(SUM(event_count), 0),
                   COUNT(DISTINCT CASE WHEN event_count > 0 THEN {local_date} END)
            FROM usage_bucket_30m{}
            "#,
            filter.where_sql()
        );
        let summary = self
            .conn
            .query_row(&sql, params_from_iter(filter.param_refs()), |row| {
                if row.get::<_, i64>(0)? == 0 {
                    return Ok(None);
                }
                Ok(Some(UsagePeriodSummary {
                    recorded_cost: read_recorded_cost(row, 0)?,
                    tokens: row.get(4)?,
                    requests: row.get(5)?,
                    active_days: row.get(6)?,
                }))
            })?;
        Ok(summary)
    }

    pub fn trends_daily(&self, filter: &QueryFilter) -> Result<Vec<DailyTrendDto>, UsageError> {
        self.read_daily_trends(filter, "", |_, trend| Ok(trend))
    }

    /// The Usage page reads the recorded estimates alongside each daily
    /// bucket. The public trend DTO retains its legacy sum for other clients.
    pub fn usage_daily_trends(
        &self,
        filter: &QueryFilter,
    ) -> Result<Vec<(DailyTrendDto, RecordedCost)>, UsageError> {
        self.ensure_feature_for_filter(FeatureKey::ModelBreakdown, filter)?;
        let columns = format!(", {}", recorded_cost_columns());
        self.read_daily_trends(filter, &columns, |row, trend| {
            Ok((trend, read_recorded_cost(row, 9)?))
        })
    }

    fn read_daily_trends<T>(
        &self,
        filter: &QueryFilter,
        extra_columns: &str,
        mut project: impl FnMut(&rusqlite::Row<'_>, DailyTrendDto) -> rusqlite::Result<T>,
    ) -> Result<Vec<T>, UsageError> {
        self.ensure_feature_for_filter(FeatureKey::DailyTrends, filter)?;
        let zone = self.zone(filter.timezone);
        let sql_filter = filter.bucket_filter(None, &zone, self.schema_version())?;
        let local_date = zone.local_date_expr("hour_start");
        let sql = format!(
            r#"
            SELECT
                {local_date} AS local_date,
                COALESCE(SUM(input_tokens), 0),
                COALESCE(SUM(cache_read_tokens), 0),
                COALESCE(SUM(cache_creation_tokens), 0),
                COALESCE(SUM(output_tokens), 0) + COALESCE(SUM(reasoning_output_tokens), 0),
                COALESCE(SUM(reasoning_output_tokens), 0),
                COALESCE(SUM(total_tokens), 0),
                COALESCE(SUM(event_count), 0),
                COALESCE(SUM(cost_with_cache_usd), 0.0){extra_columns}
            FROM usage_bucket_30m
            {}
            GROUP BY local_date
            ORDER BY local_date ASC
        "#,
            sql_filter.where_sql()
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(sql_filter.param_refs()), |row| {
            let trend = DailyTrendDto {
                date: row.get(0)?,
                input_tokens: row.get(1)?,
                cache_read_tokens: row.get(2)?,
                cache_creation_tokens: row.get(3)?,
                output_tokens: row.get(4)?,
                reasoning_output_tokens: row.get(5)?,
                total_tokens: row.get(6)?,
                request_count: row.get(7)?,
                cost_usd: row.get(8)?,
            };
            project(row, trend)
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn model_breakdown(&self, filter: &QueryFilter) -> Result<Vec<ModelBreakdown>, UsageError> {
        self.ensure_feature_for_filter(FeatureKey::ModelBreakdown, filter)?;
        let zone = self.zone(filter.timezone);
        let sql_filter = filter.bucket_filter(None, &zone, self.schema_version())?;
        let sql = format!(
            r#"
            SELECT
                model,
                COALESCE(SUM(input_tokens), 0),
                COALESCE(SUM(cache_read_tokens), 0),
                COALESCE(SUM(cache_creation_tokens), 0),
                COALESCE(SUM(output_tokens), 0),
                COALESCE(SUM(reasoning_output_tokens), 0),
                COALESCE(SUM(total_tokens), 0),
                COALESCE(SUM(event_count), 0),
                COALESCE(SUM(cost_with_cache_usd), 0.0),
                COALESCE(SUM(cost_without_cache_usd), 0.0),
                CASE WHEN COUNT(DISTINCT pricing_status) = 1 THEN MAX(pricing_status) ELSE 'mixed' END,
                CASE WHEN COUNT(DISTINCT COALESCE(pricing_source, '__llmusage_null__')) = 1 THEN MAX(pricing_source) ELSE 'mixed' END,
                CASE WHEN COUNT(DISTINCT COALESCE(pricing_rate, '__llmusage_null__')) = 1 THEN MAX(pricing_rate) ELSE 'mixed' END
            FROM usage_bucket_30m
            {}
            GROUP BY model
            ORDER BY SUM(total_tokens) DESC, model ASC
        "#,
            sql_filter.where_sql()
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(sql_filter.param_refs()), |row| {
            let cost_with_cache_usd: f64 = row.get(8)?;
            let cost_without_cache_usd: f64 = row.get(9)?;
            Ok(ModelBreakdown {
                model: row.get(0)?,
                input_tokens: row.get(1)?,
                cache_read_tokens: row.get(2)?,
                cache_creation_tokens: row.get(3)?,
                output_tokens: row.get(4)?,
                reasoning_output_tokens: row.get(5)?,
                total_tokens: row.get(6)?,
                event_count: row.get(7)?,
                cost_with_cache_usd,
                cost_without_cache_usd,
                cache_savings_usd: (cost_without_cache_usd - cost_with_cache_usd).max(0.0),
                pricing_status: row
                    .get::<_, Option<String>>(10)?
                    .unwrap_or_else(|| "unpriced".to_string()),
                pricing_source: row.get(11)?,
                pricing_rate: row.get(12)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn provider_breakdown(
        &self,
        filter: &QueryFilter,
    ) -> Result<Vec<ProviderBreakdownDto>, UsageError> {
        self.ensure_feature_for_filter(FeatureKey::ProviderBreakdown, filter)?;
        let zone = self.zone(filter.timezone);
        let sql_filter = filter.bucket_filter(None, &zone, self.schema_version())?;
        let sql = format!(
            r#"
            SELECT
                provider_label,
                COALESCE(SUM(event_count), 0),
                COALESCE(SUM(input_tokens), 0),
                COALESCE(SUM(cache_read_tokens), 0),
                COALESCE(SUM(cache_creation_tokens), 0),
                COALESCE(SUM(output_tokens), 0),
                COALESCE(SUM(reasoning_output_tokens), 0),
                COALESCE(SUM(total_tokens), 0),
                COALESCE(SUM(cost_with_cache_usd), 0.0),
                COALESCE(SUM(cost_without_cache_usd), 0.0)
            FROM usage_bucket_30m
            {}
            GROUP BY provider_label
            ORDER BY SUM(total_tokens) DESC, provider_label ASC
        "#,
            sql_filter.where_sql()
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(sql_filter.param_refs()), |row| {
            Ok(ProviderBreakdownDto {
                provider: non_empty(row.get(0)?),
                request_count: row.get(1)?,
                input_tokens: row.get(2)?,
                cache_read_tokens: row.get(3)?,
                cache_creation_tokens: row.get(4)?,
                output_tokens: row.get(5)?,
                reasoning_output_tokens: row.get(6)?,
                total_tokens: row.get(7)?,
                cost_with_cache_usd: row.get(8)?,
                cost_without_cache_usd: row.get(9)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Queries each source separately (contract: per-source sections must not
    /// blend rows) and tags every row with the source it belongs to.
    pub fn provider_breakdown_by_source(
        &self,
        sources: &[SourceKind],
        filter: &QueryFilter,
    ) -> Result<Vec<TaggedProviderBreakdown>, UsageError> {
        let mut rows = Vec::new();
        for source in sources {
            let scoped = QueryFilter {
                source: Some(*source),
                ..filter.clone()
            };
            rows.extend(
                self.provider_breakdown(&scoped)?
                    .into_iter()
                    .map(|breakdown| TaggedProviderBreakdown {
                        source: *source,
                        breakdown,
                    }),
            );
        }
        Ok(rows)
    }

    /// Whether every matching usage bucket has a project identity. Empty input is complete.
    pub fn project_attribution_complete(&self, filter: &QueryFilter) -> Result<bool, UsageError> {
        self.ensure_feature_for_filter(FeatureKey::ProjectBreakdown, filter)?;
        let zone = self.zone(filter.timezone);
        let mut missing = filter.bucket_filter(None, &zone, self.schema_version())?;
        missing.push_raw("COALESCE(project_hash, '') = ''");
        let sql = format!(
            "SELECT NOT EXISTS(SELECT 1 FROM usage_bucket_30m {})",
            missing.where_sql()
        );
        Ok(self
            .conn
            .query_row(&sql, params_from_iter(missing.param_refs()), |row| {
                row.get(0)
            })?)
    }

    pub fn project_breakdown(
        &self,
        filter: &QueryFilter,
    ) -> Result<Vec<ProjectBreakdown>, UsageError> {
        self.ensure_feature_for_filter(FeatureKey::ProjectBreakdown, filter)?;
        let zone = self.zone(filter.timezone);
        let mut sql_filter = filter.bucket_filter(None, &zone, self.schema_version())?;
        sql_filter.push_raw("project_hash <> ''");
        let sql = format!(
            r#"
            SELECT
                project_hash,
                MAX(project_label),
                MAX(project_ref),
                SUM(total_tokens),
                SUM(event_count),
                SUM(cost_with_cache_usd)
            FROM usage_bucket_30m
            {where_clause}
            GROUP BY project_hash
            ORDER BY SUM(total_tokens) DESC, MAX(project_label) ASC
        "#,
            where_clause = sql_filter.where_sql()
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(sql_filter.param_refs()), |row| {
            let project_label = row
                .get::<_, Option<String>>(1)?
                .unwrap_or_else(|| "unknown-project".to_string());
            let project_ref: Option<String> = row.get(2)?;
            Ok(ProjectBreakdown {
                project_hash: row.get(0)?,
                project_label: project_label.clone(),
                project_ref: project_ref.clone(),
                total_tokens: row.get::<_, Option<i64>>(3)?.unwrap_or_default(),
                event_count: row.get::<_, Option<i64>>(4)?.unwrap_or_default(),
                total_cost_usd: row.get::<_, Option<f64>>(5)?.unwrap_or_default(),
                project_path: project_ref.or(Some(project_label)),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn source_breakdown(
        &self,
        filter: &QueryFilter,
    ) -> Result<Vec<SourceBreakdownDto>, UsageError> {
        self.scoped_source_breakdown(&QueryFilter {
            source: None,
            source_projection: SourceProjection::Stored,
            ..filter.clone()
        })
    }

    /// Source comparison inside the selected report scope, including its denominator.
    pub fn scoped_source_breakdown(
        &self,
        filter: &QueryFilter,
    ) -> Result<Vec<SourceBreakdownDto>, UsageError> {
        self.ensure_feature_for_filter(FeatureKey::HomeOverview, filter)?;
        let zone = self.zone(filter.timezone);
        let sql_filter = filter.bucket_filter(None, &zone, self.schema_version())?;
        let local_date = zone.local_date_expr("hour_start");
        let source = filter.projected_source("source");
        let sql = format!(
            r#"
            SELECT
                {source} AS canonical_source,
                COALESCE(SUM(event_count), 0),
                COALESCE(SUM(total_tokens), 0),
                COALESCE(SUM(cost_with_cache_usd), 0.0),
                COUNT(DISTINCT {local_date})
            FROM usage_bucket_30m
            {}
            GROUP BY canonical_source
            ORDER BY SUM(total_tokens) DESC, canonical_source ASC
        "#,
            sql_filter.where_sql()
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let raw_rows = stmt
            .query_map(params_from_iter(sql_filter.param_refs()), |row| {
                Ok(SourceBreakdownDto {
                    source: row.get(0)?,
                    event_count: row.get(1)?,
                    total_tokens: row.get(2)?,
                    total_cost: row.get(3)?,
                    active_days: row.get(4)?,
                    share_tokens: 0.0,
                    share_cost: 0.0,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let total_tokens: i64 = raw_rows.iter().map(|row| row.total_tokens).sum();
        let total_cost: f64 = raw_rows.iter().map(|row| row.total_cost).sum();

        Ok(raw_rows
            .into_iter()
            .map(|mut row| {
                row.share_tokens = if total_tokens > 0 {
                    row.total_tokens as f64 / total_tokens as f64
                } else {
                    0.0
                };
                row.share_cost = if total_cost > 0.0 {
                    row.total_cost / total_cost
                } else {
                    0.0
                };
                row
            })
            .collect())
    }

    pub fn heatmap(
        &self,
        filter: &QueryFilter,
        days: u32,
    ) -> Result<Vec<HeatmapPoint>, UsageError> {
        self.heatmap_at(filter, days, chrono::Utc::now())
    }
    pub fn heatmap_at(
        &self,
        filter: &QueryFilter,
        days: u32,
        as_of: chrono::DateTime<chrono::Utc>,
    ) -> Result<Vec<HeatmapPoint>, UsageError> {
        self.ensure_feature_for_filter(FeatureKey::Heatmap, filter)?;
        let days = days.clamp(1, 366);
        let zone = self.zone(filter.timezone);
        let end = zone.date_at(as_of);
        let start = end - chrono::Duration::days((days - 1) as i64);
        // 用 heatmap 自身的滚动窗口覆盖 caller 透传的 since/until，
        // 避免 bucket_filter() 在 WHERE 里推出两份 date(...) 约束。
        // source/model/project_hash/timezone 仍来自 caller。
        let scoped_filter = QueryFilter {
            since: Some(start),
            until: Some(end),
            ..filter.clone()
        };
        let sql_filter = scoped_filter.bucket_filter(None, &zone, self.schema_version())?;
        let local_date = zone.local_date_expr("hour_start");
        let sql = format!(
            r#"
            SELECT {local_date} AS date, COALESCE(SUM(event_count), 0)
            FROM usage_bucket_30m
            {}
            GROUP BY date
            ORDER BY date ASC
        "#,
            sql_filter.where_sql()
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(sql_filter.param_refs()), |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        let mut map = std::collections::HashMap::new();
        for row in rows {
            let (date, value) = row?;
            map.insert(date, value);
        }
        let mut points = Vec::new();
        for offset in 0..days {
            let date = start + chrono::Duration::days(offset as i64);
            let key = date.format("%Y-%m-%d").to_string();
            points.push(HeatmapPoint {
                date: key.clone(),
                event_count: *map.get(&key).unwrap_or(&0),
            });
        }
        Ok(points)
    }

    pub fn logs(&self, query: &LogsQuery) -> Result<LogsPage, UsageError> {
        self.ensure_feature_for_filter(FeatureKey::Logs, &query.filter)?;
        let zone = self.zone(query.filter.timezone);
        let mut sql_filter = query
            .filter
            .event_filter(Some("e"), &zone, self.schema_version())?;
        if let Some(cursor) = query.cursor.as_ref().and_then(|value| decode_cursor(value)) {
            sql_filter.push_raw("(e.event_at < ? OR (e.event_at = ? AND e.event_key < ?))");
            sql_filter.params.push(Value::Text(cursor.0.clone()));
            sql_filter.params.push(Value::Text(cursor.0));
            sql_filter.params.push(Value::Text(cursor.1));
        }
        let raw_join = if table_exists(&self.conn, "usage_event_raw").unwrap_or(false) {
            "LEFT JOIN usage_event_raw raw ON raw.event_key = e.event_key"
        } else {
            ""
        };
        let raw_expr = if query.include_raw_json && !raw_join.is_empty() {
            "raw.raw_json"
        } else {
            "NULL"
        };
        let source = query.filter.projected_source("e.source");
        let sql = format!(
            r#"
            SELECT
                e.event_key,
                {source},
                COALESCE(e.project_path, e.project_ref, e.project_label, e.project_hash, ''),
                COALESCE({raw_expr}, ''),
                e.event_at,
                {source},
                e.model,
                e.input_tokens,
                e.output_tokens + e.reasoning_output_tokens,
                e.cache_read_tokens,
                e.cache_creation_tokens,
                e.cost_with_cache_usd,
                e.cost_without_cache_usd,
                e.pricing_status,
                e.pricing_source,
                e.event_at,
                e.event_key
            FROM usage_event e
            {raw_join}
            {}
            ORDER BY e.event_at DESC, e.event_key DESC
            LIMIT ?
        "#,
            sql_filter.where_sql()
        );
        let mut params = sql_filter.params.clone();
        params.push(Value::Integer(i64::from(query.page_size) + 1));
        let param_refs: Vec<&dyn ToSql> = params.iter().map(|value| value as &dyn ToSql).collect();
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt
            .query_map(params_from_iter(param_refs), map_usage_record)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let has_next = rows.len() > query.page_size as usize;
        if has_next {
            rows.truncate(query.page_size as usize);
        }
        let next_cursor = if has_next {
            rows.last()
                .map(|row| encode_cursor(&row.recorded_at, &row.id))
        } else {
            None
        };
        let total = if query.include_total {
            let count_filter =
                query
                    .filter
                    .event_filter(Some("e"), &zone, self.schema_version())?;
            Some(scalar_i64(
                &self.conn,
                &format!(
                    "SELECT COUNT(*) FROM usage_event e{}",
                    count_filter.where_sql()
                ),
                &count_filter.param_refs(),
            )?)
        } else {
            None
        };
        Ok(LogsPage {
            records: rows,
            total,
            next_cursor,
        })
    }

    pub fn diagnostics(&self) -> Result<DiagnosticsPayload, UsageError> {
        self.capabilities.ensure(FeatureKey::Diagnostics)?;
        let source = merged_antigravity_sql("f.source");
        let sql = format!(
            r#"
            SELECT
                {source} AS canonical_source,
                SUM(CASE WHEN f.state = 'live' THEN 1 ELSE 0 END),
                SUM(CASE WHEN f.state = 'missing' THEN 1 ELSE 0 END),
                SUM(CASE WHEN f.state = 'deleted_by_user' THEN 1 ELSE 0 END),
                MAX(s.recent_completed_at),
                MAX(s.history_completed_at)
            FROM source_file f
            LEFT JOIN source_sync_status s ON s.source = f.source
            GROUP BY canonical_source
            ORDER BY canonical_source ASC
        "#
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], |row| {
            Ok(SourceDiagnostics {
                source: row.get(0)?,
                live_files: row.get::<_, Option<i64>>(1)?.unwrap_or_default().max(0) as u64,
                missing_files: row.get::<_, Option<i64>>(2)?.unwrap_or_default().max(0) as u64,
                deleted_files: row.get::<_, Option<i64>>(3)?.unwrap_or_default().max(0) as u64,
                recent_completed_at: row.get(4)?,
                history_completed_at: row.get(5)?,
            })
        })?;
        Ok(DiagnosticsPayload {
            archive_root: self.paths.root_dir.display().to_string(),
            by_source: rows.collect::<rusqlite::Result<Vec<_>>>()?,
        })
    }

    pub fn home_overview(&self, filter: &QueryFilter) -> Result<HomeOverviewPayload, UsageError> {
        self.ensure_feature_for_filter(FeatureKey::HomeOverview, filter)?;
        let mut by_platform = std::collections::BTreeMap::new();
        for source in SourceKind::ALL {
            by_platform.insert(
                source.as_str().to_string(),
                HomeOverviewPlatformStats::default(),
            );
        }
        let mut by_day = std::collections::BTreeMap::<
            String,
            std::collections::BTreeMap<String, HomeOverviewPlatformStats>,
        >::new();
        for (source, day) in self.source_days(filter)? {
            let total = by_platform.entry(source.clone()).or_default();
            total.requests += day.requests;
            total.tokens += day.tokens;
            by_day.entry(day.date).or_default().insert(
                source,
                HomeOverviewPlatformStats {
                    sessions: 0,
                    requests: day.requests,
                    tokens: day.tokens,
                },
            );
        }
        let series = by_day
            .into_iter()
            .map(|(date, mut day)| HomeOverviewSeriesItem {
                date,
                claude: day.remove("claude").unwrap_or_default(),
                codex: day.remove("codex").unwrap_or_default(),
                antigravity: day.remove("antigravity").unwrap_or_default(),
                opencode: day.remove("opencode").unwrap_or_default(),
            })
            .collect::<Vec<_>>();
        let total_requests = by_platform.values().map(|stats| stats.requests).sum();
        let total_tokens = by_platform.values().map(|stats| stats.tokens).sum();
        let platforms = by_platform
            .values()
            .filter(|stats| stats.requests > 0 || stats.tokens > 0)
            .count() as i64;
        Ok(HomeOverviewPayload {
            summary: HomeOverviewSummary {
                total_sessions: 0,
                total_requests,
                total_tokens,
                active_days: series.len() as i64,
                platforms,
            },
            by_platform,
            series,
        })
    }

    /// Daily series of every source with records, most requests first (ties by id).
    ///
    /// Stored aliases are folded into their canonical source, so a source appears
    /// once and its days add up to its total.
    pub fn source_daily_series(
        &self,
        filter: &QueryFilter,
    ) -> Result<Vec<SourceDailySeries>, UsageError> {
        self.ensure_feature_for_filter(FeatureKey::HomeOverview, filter)?;
        let mut by_source = std::collections::BTreeMap::<
            String,
            std::collections::BTreeMap<String, SourceDay>,
        >::new();
        for (source, day) in self.source_days(filter)? {
            let entry = by_source
                .entry(canonical_source_key(&source))
                .or_default()
                .entry(day.date.clone())
                .or_insert_with(|| SourceDay {
                    date: day.date.clone(),
                    ..SourceDay::default()
                });
            entry.requests += day.requests;
            entry.tokens += day.tokens;
        }
        let mut series = by_source
            .into_iter()
            .map(|(source, days)| SourceDailySeries {
                source,
                requests: days.values().map(|day| day.requests).sum(),
                tokens: days.values().map(|day| day.tokens).sum(),
                days: days.into_values().collect(),
            })
            .filter(|source| source.requests > 0 || source.tokens > 0)
            .collect::<Vec<_>>();
        // 稳定排序：请求数相同时保留 id 顺序。
        series.sort_by_key(|source| std::cmp::Reverse(source.requests));
        Ok(series)
    }

    /// 按 (本地日, 归并后的来源) 分组的读数，日期升序；首页投影与来源序列共用。
    fn source_days(&self, filter: &QueryFilter) -> Result<Vec<(String, SourceDay)>, UsageError> {
        let zone = self.zone(filter.timezone);
        let sql_filter = filter.bucket_filter(None, &zone, self.schema_version())?;
        let local_date = zone.local_date_expr("hour_start");
        let source = merged_antigravity_sql("source");
        let sql = format!(
            r#"
            SELECT
                {local_date},
                {source} AS canonical_source,
                COALESCE(SUM(event_count), 0),
                COALESCE(SUM(total_tokens), 0)
            FROM usage_bucket_30m
            {}
            GROUP BY 1, canonical_source
            ORDER BY 1 ASC, 2 ASC
        "#,
            sql_filter.where_sql()
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(sql_filter.param_refs()), |row| {
            Ok((
                row.get(1)?,
                SourceDay {
                    date: row.get(0)?,
                    requests: row.get(2)?,
                    tokens: row.get(3)?,
                },
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Home Insights snapshot as of the local date `as_of`.
    ///
    /// Runs one coarse time query plus the model and project rankings over
    /// `usage_bucket_30m`; every time dimension is derived in Rust in the
    /// report zone of `filter.timezone`.
    pub fn insights(
        &self,
        filter: &QueryFilter,
        as_of: NaiveDate,
    ) -> Result<InsightsPayload, UsageError> {
        self.ensure_feature_for_filter(FeatureKey::Insights, filter)?;
        let zone = self.zone(filter.timezone);
        let schema_version = self.schema_version();

        // Q1：按 (桶, 存储来源) 粗分组，本地日/小时/周在 Rust 侧换算；
        // 来源键在 Rust 侧归一（antigravity_app→antigravity、omp→pi，未知来源保留原值）。
        let time_filter = filter.bucket_filter(None, &zone, schema_version)?;
        let time_sql = format!(
            r#"
            SELECT
                hour_start,
                source,
                COALESCE(SUM(event_count), 0),
                COALESCE(SUM(total_tokens), 0)
            FROM usage_bucket_30m
            {}
            GROUP BY hour_start, source
        "#,
            time_filter.where_sql()
        );
        let mut stmt = self.conn.prepare(&time_sql)?;
        let rows = stmt
            .query_map(params_from_iter(time_filter.param_refs()), |row| {
                let hour_start: String = row.get(0)?;
                let source: String = row.get(1)?;
                Ok(TimeRow {
                    instant: parse_stored_timestamp(&hour_start),
                    source: canonical_source_key(&source),
                    requests: row.get(2)?,
                    tokens: row.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let aggregate = aggregate_time_rows(rows, &zone, as_of);

        // Q2：模型榜，排除空模型名。
        let mut model_filter = filter.bucket_filter(None, &zone, schema_version)?;
        model_filter.push_raw("model <> ''");
        let model_sql = format!(
            r#"
            SELECT model, COALESCE(SUM(event_count), 0), COALESCE(SUM(total_tokens), 0)
            FROM usage_bucket_30m
            {}
            GROUP BY model
            ORDER BY SUM(event_count) DESC, model ASC
        "#,
            model_filter.where_sql()
        );
        let mut stmt = self.conn.prepare(&model_sql)?;
        let models = stmt
            .query_map(params_from_iter(model_filter.param_refs()), |row| {
                let model: String = row.get(0)?;
                Ok(InsightsTally {
                    label: model.clone(),
                    key: model,
                    requests: row.get(1)?,
                    tokens: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        // Q3：保留未归属分组以判断覆盖率，返回项目榜前移除该组。
        let project_filter = filter.bucket_filter(None, &zone, schema_version)?;
        let project_sql = format!(
            r#"
            SELECT
                project_hash,
                MAX(project_label),
                COALESCE(SUM(event_count), 0),
                COALESCE(SUM(total_tokens), 0)
            FROM usage_bucket_30m
            {}
            GROUP BY project_hash
            ORDER BY SUM(event_count) DESC, project_hash ASC
        "#,
            project_filter.where_sql()
        );
        let mut stmt = self.conn.prepare(&project_sql)?;
        let mut projects = stmt
            .query_map(params_from_iter(project_filter.param_refs()), |row| {
                let key = row.get::<_, Option<String>>(0)?.unwrap_or_default();
                let label = row
                    .get::<_, Option<String>>(1)?
                    .and_then(non_empty)
                    .unwrap_or_else(|| key.clone());
                Ok(InsightsTally {
                    key,
                    label,
                    requests: row.get(2)?,
                    tokens: row.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let project_attribution_complete = projects.iter().all(|project| !project.key.is_empty());
        projects.retain(|project| !project.key.is_empty());
        build_payload(
            aggregate,
            &zone,
            as_of,
            projects,
            models,
            project_attribution_complete,
        )
    }
}

#[derive(Debug, Clone)]
pub struct LogsQuery {
    pub filter: QueryFilter,
    pub page_size: u32,
    pub cursor: Option<String>,
    pub include_total: bool,
    pub include_raw_json: bool,
}

#[derive(Debug, Clone)]
pub struct UsageRecordContext {
    pub actual_range: Option<(String, String)>,
    pub last_sync_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct LogsPage {
    pub records: Vec<UsageRecordDto>,
    pub total: Option<i64>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SourceDiagnostics {
    pub source: String,
    pub live_files: u64,
    pub missing_files: u64,
    pub deleted_files: u64,
    pub recent_completed_at: Option<String>,
    pub history_completed_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DiagnosticsPayload {
    pub archive_root: String,
    pub by_source: Vec<SourceDiagnostics>,
}

fn scalar_i64(conn: &Connection, sql: &str, params: &[&dyn ToSql]) -> rusqlite::Result<i64> {
    conn.query_row(sql, params_from_iter(params.iter().copied()), |row| {
        row.get::<_, Option<i64>>(0)
    })
    .map(|value| value.unwrap_or_default())
}

fn map_usage_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<UsageRecordDto> {
    Ok(UsageRecordDto {
        id: row.get(0)?,
        platform: row.get(1)?,
        project_path: row.get(2)?,
        record_json: row.get(3)?,
        recorded_at: row.get(4)?,
        source_id: row.get(5)?,
        model: non_empty(row.get(6)?),
        input_tokens: row.get(7)?,
        output_tokens: row.get(8)?,
        cache_read_tokens: row.get(9)?,
        cache_creation_tokens: row.get(10)?,
        cost_with_cache_usd: row.get(11)?,
        cost_without_cache_usd: row.get(12)?,
        pricing_status: row.get(13)?,
        pricing_source: row.get(14)?,
    })
}

fn non_empty(value: String) -> Option<String> {
    let value = value.trim().to_string();
    (!value.is_empty()).then_some(value)
}

fn encode_cursor(event_at: &str, event_key: &str) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(format!("{event_at}\n{event_key}"))
}

fn decode_cursor(cursor: &str) -> Option<(String, String)> {
    use base64::Engine;
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(cursor)
        .ok()?;
    let value = String::from_utf8(decoded).ok()?;
    let (event_at, event_key) = value.split_once('\n')?;
    Some((event_at.to_string(), event_key.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capabilities::{
        capability_connection_open_count, reset_capability_connection_open_count,
    };
    use rusqlite::Connection;

    #[test]
    fn build_filter_rejects_invalid_dates() {
        let error = build_filter(None, None, Some("2026/05/09".to_string()), None)
            .expect_err("invalid date should be rejected");
        assert!(error.contains("start_date"));
    }

    #[test]
    fn cursor_round_trip_preserves_order_keys() {
        let cursor = encode_cursor("2026-05-12T00:00:00Z", "abc");
        assert_eq!(
            decode_cursor(&cursor),
            Some(("2026-05-12T00:00:00Z".to_string(), "abc".to_string()))
        );
    }

    #[test]
    fn empty_filter_emits_no_where_clause() {
        let filter = QueryFilter::default();
        let zone = ResolvedZone::utc();
        let bucket = filter
            .bucket_filter(None, &zone, 19)
            .expect("empty bucket filter should build");
        assert_eq!(bucket.where_sql(), "");
        assert!(bucket.params.is_empty());
        let event = filter
            .event_filter(None, &zone, 19)
            .expect("empty event filter should build");
        assert_eq!(event.where_sql(), "");
        assert!(event.params.is_empty());
    }

    #[test]
    fn source_only_filter_uses_single_clause_with_canonical_value() {
        let filter = QueryFilter {
            source: Some(SourceKind::Claude),
            ..QueryFilter::default()
        };
        let bucket = filter
            .bucket_filter(None, &ResolvedZone::utc(), 19)
            .expect("source bucket filter should build");
        assert_eq!(bucket.where_sql(), " WHERE source = ?");
        assert_eq!(bucket.params, vec![Value::Text("claude".to_string())]);
    }

    #[test]
    fn since_until_use_dst_aware_utc_half_open_bounds() {
        let filter = QueryFilter {
            since: NaiveDate::from_ymd_opt(2026, 5, 1),
            until: NaiveDate::from_ymd_opt(2026, 5, 9),
            ..QueryFilter::default()
        };
        let zone = ResolvedZone::Iana(chrono_tz::America::New_York);
        let bucket = filter
            .bucket_filter(None, &zone, 19)
            .expect("DST-aware bucket filter should build");
        let sql = bucket.where_sql();
        assert_eq!(sql, " WHERE hour_start >= ? AND hour_start < ?");
        assert_eq!(
            bucket.params,
            vec![
                Value::Text("2026-05-01T04:00:00Z".to_string()),
                Value::Text("2026-05-10T04:00:00Z".to_string()),
            ]
        );
    }

    #[test]
    fn dst_transition_days_emit_23_and_25_hour_half_open_bounds() {
        let zone = ResolvedZone::Iana(chrono_tz::America::New_York);
        for (date, expected_start, expected_end) in [
            (
                NaiveDate::from_ymd_opt(2026, 3, 8).expect("spring-forward date should be valid"),
                "2026-03-08T05:00:00Z",
                "2026-03-09T04:00:00Z",
            ),
            (
                NaiveDate::from_ymd_opt(2026, 11, 1).expect("fall-back date should be valid"),
                "2026-11-01T04:00:00Z",
                "2026-11-02T05:00:00Z",
            ),
        ] {
            let filter = QueryFilter {
                since: Some(date),
                until: Some(date),
                ..QueryFilter::default()
            };
            let bucket = filter
                .bucket_filter(None, &zone, 19)
                .expect("DST transition filter should build");

            assert_eq!(
                bucket.params,
                vec![
                    Value::Text(expected_start.to_string()),
                    Value::Text(expected_end.to_string()),
                ]
            );
        }
    }

    #[test]
    fn utc_dates_emit_midnight_z_bounds() {
        let filter = QueryFilter {
            since: NaiveDate::from_ymd_opt(2026, 5, 1),
            until: NaiveDate::from_ymd_opt(2026, 5, 1),
            timezone: ReportTimezone::Utc,
            ..QueryFilter::default()
        };
        let bucket = filter
            .bucket_filter(None, &ResolvedZone::utc(), 19)
            .expect("UTC bucket filter should build");
        assert_eq!(
            bucket.where_sql(),
            " WHERE hour_start >= ? AND hour_start < ?"
        );
        assert_eq!(
            bucket.params,
            vec![
                Value::Text("2026-05-01T00:00:00Z".to_string()),
                Value::Text("2026-05-02T00:00:00Z".to_string()),
            ]
        );
    }

    #[test]
    fn alias_prefix_propagates_to_every_column_reference() {
        let filter = QueryFilter {
            source: Some(SourceKind::Codex),
            model: Some("gpt-5".to_string()),
            since: NaiveDate::from_ymd_opt(2026, 5, 1),
            project_hash: Some("hash-abc".to_string()),
            ..QueryFilter::default()
        };
        let event = filter
            .event_filter(Some("e"), &ResolvedZone::utc(), 19)
            .expect("aliased event filter should build");
        let sql = event.where_sql();
        assert!(sql.contains("e.source = ?"));
        assert!(sql.contains("e.model = ?"));
        assert!(sql.contains("e.event_at >= ?"));
        assert!(sql.contains("e.project_hash = ?"));
        assert!(
            !sql.contains(" source = ?") || sql.contains("e.source = ?"),
            "no unprefixed column reference should leak: {sql}"
        );
    }

    #[test]
    fn project_hash_propagates_to_both_bucket_and_event_filters() {
        let filter = QueryFilter {
            project_hash: Some("hash-xyz".to_string()),
            ..QueryFilter::default()
        };
        let zone = ResolvedZone::utc();
        let bucket = filter
            .bucket_filter(None, &zone, 19)
            .expect("project bucket filter should build");
        let event = filter
            .event_filter(None, &zone, 19)
            .expect("project event filter should build");
        assert!(bucket.where_sql().contains("project_hash = ?"));
        assert!(event.where_sql().contains("project_hash = ?"));
        assert_eq!(bucket.params, vec![Value::Text("hash-xyz".to_string())]);
        assert_eq!(event.params, vec![Value::Text("hash-xyz".to_string())]);
    }

    #[test]
    fn antigravity_filter_uses_legacy_storage_key_before_schema_13() {
        let filter = QueryFilter {
            source: Some(SourceKind::Antigravity),
            ..QueryFilter::default()
        };
        let zone = ResolvedZone::utc();
        let gemini = Value::Text("gemini".to_string());
        for (schema_version, reads_gemini) in [(10, true), (13, false)] {
            let built = filter
                .bucket_filter(None, &zone, schema_version)
                .expect("Antigravity filter should build");
            assert_eq!(
                built.params.contains(&gemini),
                reads_gemini,
                "schema {schema_version}"
            );
            assert!(
                built
                    .params
                    .contains(&Value::Text("antigravity".to_string())),
                "schema {schema_version}"
            );
        }
    }

    #[test]
    fn half_open_ranges_use_upstream_time_indexes() {
        let conn = Connection::open_in_memory().expect("in-memory DB should open");
        conn.execute_batch(
            r#"
            CREATE TABLE usage_bucket_30m(hour_start TEXT NOT NULL);
            CREATE INDEX idx_usage_bucket_30m_hour_start ON usage_bucket_30m(hour_start);
            CREATE TABLE usage_event(event_at TEXT NOT NULL);
            CREATE INDEX idx_usage_event_event_at ON usage_event(event_at);
            "#,
        )
        .expect("range index fixture should be created");
        let filter = QueryFilter {
            since: NaiveDate::from_ymd_opt(2026, 5, 1),
            until: NaiveDate::from_ymd_opt(2026, 5, 9),
            timezone: ReportTimezone::Utc,
            ..QueryFilter::default()
        };
        let zone = ResolvedZone::utc();
        for (table, sql_filter, expected_index) in [
            (
                "usage_bucket_30m",
                filter
                    .bucket_filter(None, &zone, 19)
                    .expect("indexed bucket filter should build"),
                "idx_usage_bucket_30m_hour_start",
            ),
            (
                "usage_event",
                filter
                    .event_filter(None, &zone, 19)
                    .expect("indexed event filter should build"),
                "idx_usage_event_event_at",
            ),
        ] {
            let sql = format!(
                "EXPLAIN QUERY PLAN SELECT * FROM {table}{}",
                sql_filter.where_sql()
            );
            let mut stmt = conn.prepare(&sql).expect("query plan should prepare");
            let details = stmt
                .query_map(params_from_iter(sql_filter.param_refs()), |row| {
                    row.get::<_, String>(3)
                })
                .expect("query plan rows should execute")
                .collect::<rusqlite::Result<Vec<_>>>()
                .expect("query plan rows should decode")
                .join("\n");
            assert!(
                details.contains(expected_index),
                "unexpected plan: {details}"
            );
        }
    }

    fn create_provider_fixture(root: &std::path::Path) -> Dashboard {
        let db_path = root.join("llmusage.db");
        let conn = Connection::open(&db_path).expect("test db should open");
        conn.execute_batch(
            r#"
            CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
            INSERT INTO meta(key, value) VALUES ('schema_version', '14');
            CREATE TABLE usage_event(provider_label TEXT NOT NULL DEFAULT '');
            CREATE TABLE usage_bucket_30m(
                source TEXT NOT NULL,
                provider_label TEXT NOT NULL DEFAULT '',
                model TEXT NOT NULL,
                hour_start TEXT NOT NULL,
                project_hash TEXT NOT NULL DEFAULT '',
                project_label TEXT NOT NULL DEFAULT '',
                project_ref TEXT,
                input_tokens INTEGER NOT NULL,
                cache_read_tokens INTEGER NOT NULL,
                cache_creation_tokens INTEGER NOT NULL,
                output_tokens INTEGER NOT NULL,
                reasoning_output_tokens INTEGER NOT NULL,
                total_tokens INTEGER NOT NULL,
                event_count INTEGER NOT NULL,
                cost_with_cache_usd REAL NOT NULL,
                cost_without_cache_usd REAL NOT NULL,
                pricing_status TEXT NOT NULL,
                pricing_source TEXT,
                pricing_rate TEXT
            );
            INSERT INTO usage_bucket_30m VALUES
              ('codex', 'openai', 'gpt-5', '2026-07-01T00:00:00Z', 'p1', 'Project 1', NULL, 40, 10, 5, 30, 15, 100, 2, 0.10, 0.15, 'priced', 'catalog', 'rate-a'),
              ('codex', 'openai', 'gpt-4', '2026-07-01T00:30:00Z', 'p1', 'Project 1', NULL, 10, 0, 0, 5, 5, 20, 1, 0.02, 0.03, 'priced', 'catalog', 'rate-b'),
              ('claude', 'anthropic', 'claude-sonnet', '2026-07-01T01:00:00Z', 'p2', 'Project 2', NULL, 20, 0, 0, 25, 5, 50, 1, 0.20, 0.25, 'priced', 'catalog', 'rate-c'),
              ('codex', '', 'gpt-5', '2026-07-01T01:30:00Z', 'p3', 'Project 3', NULL, 10, 0, 0, 10, 10, 30, 1, 0.03, 0.04, 'priced', 'catalog', 'rate-a');
            "#,
        )
        .expect("provider fixture should be created");
        drop(conn);

        Dashboard::open(AppPaths::from_root(root)).expect("dashboard should open test db")
    }

    #[test]
    fn report_range_bounds_follow_the_zone_across_a_clock_change() {
        let temp = tempfile::tempdir().expect("fixture directory");
        let mut dashboard = create_provider_fixture(temp.path());
        dashboard.local_zone = ResolvedZone::Iana(chrono_tz::America::New_York);
        // 2026-03-08 纽约进入夏令时：起点按 -05:00，终点按 -04:00。
        let since = NaiveDate::from_ymd_opt(2026, 3, 7).expect("fixture date");
        let until = NaiveDate::from_ymd_opt(2026, 3, 8).expect("fixture date");
        let bounds = |timezone| {
            dashboard
                .report_range_utc(timezone, since, until)
                .expect("report range")
        };
        let at = |value: &str| value.parse().expect("fixture instant");
        assert_eq!(
            bounds(ReportTimezone::Local),
            (at("2026-03-07T05:00:00Z"), at("2026-03-09T04:00:00Z"))
        );
        assert_eq!(
            bounds(ReportTimezone::Utc),
            (at("2026-03-07T00:00:00Z"), at("2026-03-09T00:00:00Z"))
        );
    }

    #[test]
    fn period_summary_counts_request_days_in_the_selected_report_zone() {
        let temp = tempfile::tempdir().expect("fixture directory");
        let mut dashboard = create_provider_fixture(temp.path());
        dashboard.local_zone = ResolvedZone::Iana(chrono_tz::America::New_York);
        let at = "2026-07-01T00:30:00Z".parse().expect("fixture instant");
        let june_30 = NaiveDate::from_ymd_opt(2026, 6, 30).expect("fixture date");
        let july_1 = NaiveDate::from_ymd_opt(2026, 7, 1).expect("fixture date");
        assert_eq!(dashboard.report_date(ReportTimezone::Local, at), june_30);
        assert_eq!(dashboard.report_date(ReportTimezone::Utc, at), july_1);

        let mut filter = QueryFilter {
            source: Some(SourceKind::Codex),
            model: Some("gpt-5".into()),
            provider: Some("openai".into()),
            project_hash: Some("p1".into()),
            since: Some(june_30),
            until: Some(june_30),
            timezone: ReportTimezone::Local,
            ..Default::default()
        };
        assert_eq!(
            dashboard
                .usage_period_summary(&filter)
                .expect("local range"),
            Some(UsagePeriodSummary {
                recorded_cost: RecordedCost::Known(0.10),
                tokens: 100,
                requests: 2,
                active_days: 1,
            })
        );
        filter.timezone = ReportTimezone::Utc;
        assert_eq!(
            dashboard.usage_period_summary(&filter).expect("UTC range"),
            None
        );
    }

    #[test]
    fn compound_read_keeps_one_revision_during_a_wal_commit() {
        let temp = tempfile::tempdir().expect("fixture directory");
        let dashboard = create_provider_fixture(temp.path());
        let writer = Connection::open(temp.path().join("llmusage.db")).expect("fixture writer");
        writer
            .execute_batch("PRAGMA journal_mode=WAL")
            .expect("WAL mode");
        let filter = QueryFilter {
            timezone: ReportTimezone::Utc,
            ..Default::default()
        };
        let tokens = |dashboard: &Dashboard| {
            dashboard
                .usage_period_summary(&filter)
                .map(|summary| summary.map(|period| period.tokens))
        };
        dashboard
            .with_read_snapshot(|dashboard| {
                assert_eq!(tokens(dashboard)?, Some(200));
                writer.execute(
                    "UPDATE usage_bucket_30m SET total_tokens = total_tokens + 1",
                    [],
                )?;
                assert_eq!(tokens(dashboard)?, Some(200));
                Ok(())
            })
            .expect("consistent reader");
        assert_eq!(tokens(&dashboard).expect("fresh reader"), Some(204));
    }

    #[test]
    fn provider_breakdown_sums_to_source_totals_and_marks_unattributed() {
        let temp = tempfile::TempDir::new().expect("temp dir should be created");
        let dashboard = create_provider_fixture(temp.path());

        let provider_stats = dashboard
            .provider_breakdown(&QueryFilter::default())
            .expect("provider breakdown should query");
        let source_total = dashboard
            .source_breakdown(&QueryFilter::default())
            .expect("source breakdown should query")
            .iter()
            .map(|row| row.total_tokens)
            .sum::<i64>();

        assert_eq!(
            provider_stats
                .iter()
                .map(|row| row.total_tokens)
                .sum::<i64>(),
            source_total
        );
        assert_eq!(source_total, 200);
        let openai = provider_stats
            .iter()
            .find(|row| row.provider.as_deref() == Some("openai"))
            .expect("openai row should exist");
        assert_eq!(openai.total_tokens, 120);
        assert_eq!(openai.request_count, 3);
        let unattributed = provider_stats
            .iter()
            .find(|row| row.provider.is_none())
            .expect("empty provider label should map to unattributed");
        assert_eq!(unattributed.total_tokens, 30);
    }

    #[test]
    fn dashboard_sections_reuse_the_open_connection_capability_snapshot() {
        let temp = tempfile::TempDir::new().expect("temp dir should be created");
        reset_capability_connection_open_count();
        let dashboard = create_provider_fixture(temp.path());

        dashboard
            .overview(&QueryFilter::default())
            .expect("overview should query");
        dashboard
            .model_breakdown(&QueryFilter::default())
            .expect("model breakdown should query");
        dashboard
            .provider_breakdown(&QueryFilter::default())
            .expect("provider breakdown should query");

        assert_eq!(capability_connection_open_count(), 0);
    }

    #[test]
    fn provider_breakdown_respects_source_filter() {
        let temp = tempfile::TempDir::new().expect("temp dir should be created");
        let dashboard = create_provider_fixture(temp.path());

        let stats = dashboard
            .provider_breakdown(&QueryFilter {
                source: Some(SourceKind::Claude),
                ..QueryFilter::default()
            })
            .expect("provider breakdown should query");

        assert_eq!(stats.len(), 1);
        assert_eq!(stats[0].provider.as_deref(), Some("anthropic"));
        assert_eq!(stats[0].total_tokens, 50);
    }

    #[test]
    fn provider_breakdown_by_source_tags_rows_per_platform() {
        let temp = tempfile::TempDir::new().expect("temp dir should be created");
        let dashboard = create_provider_fixture(temp.path());

        let rows = dashboard
            .provider_breakdown_by_source(
                &[SourceKind::Claude, SourceKind::Codex],
                &QueryFilter::default(),
            )
            .expect("tagged provider breakdown should query");

        let claude_rows: Vec<_> = rows
            .iter()
            .filter(|row| row.source == SourceKind::Claude)
            .collect();
        let codex_rows: Vec<_> = rows
            .iter()
            .filter(|row| row.source == SourceKind::Codex)
            .collect();
        assert_eq!(claude_rows.len(), 1);
        assert_eq!(
            claude_rows[0].breakdown.provider.as_deref(),
            Some("anthropic")
        );
        assert_eq!(codex_rows.len(), 2);
        assert_eq!(
            codex_rows
                .iter()
                .map(|row| row.breakdown.total_tokens)
                .sum::<i64>(),
            150
        );
        assert!(
            codex_rows
                .iter()
                .any(|row| row.breakdown.provider.is_none()),
            "codex unattributed row must keep its tag"
        );
    }

    #[test]
    fn provider_filter_narrows_overview_model_and_source_totals() {
        let temp = tempfile::TempDir::new().expect("temp dir should be created");
        let dashboard = create_provider_fixture(temp.path());
        let filter = QueryFilter {
            provider: Some("openai".to_string()),
            ..QueryFilter::default()
        };

        let overview = dashboard
            .overview(&filter)
            .expect("overview should accept provider filter");
        assert_eq!(overview.total.total_tokens, 120);
        assert_eq!(overview.total_events, 3);

        let model_total = dashboard
            .model_breakdown(&filter)
            .expect("model breakdown should accept provider filter")
            .iter()
            .map(|row| row.total_tokens)
            .sum::<i64>();
        assert_eq!(model_total, 120);

        let source_total = dashboard
            .source_breakdown(&filter)
            .expect("source breakdown should accept provider filter")
            .iter()
            .map(|row| row.total_tokens)
            .sum::<i64>();
        assert_eq!(source_total, 120);
    }

    #[test]
    fn provider_filter_can_match_unattributed_rows() {
        let temp = tempfile::TempDir::new().expect("temp dir should be created");
        let dashboard = create_provider_fixture(temp.path());
        let filter = QueryFilter {
            provider: Some(String::new()),
            ..QueryFilter::default()
        };

        let stats = dashboard
            .provider_breakdown(&filter)
            .expect("empty provider filter should query unattributed rows");
        assert_eq!(stats.len(), 1);
        assert_eq!(stats[0].provider, None);
        assert_eq!(stats[0].total_tokens, 30);

        let overview = dashboard
            .overview(&filter)
            .expect("empty provider filter should narrow overview too");
        assert_eq!(overview.total.total_tokens, 30);
        assert_eq!(overview.total_events, 1);
    }

    #[test]
    fn provider_breakdown_rejects_schema_below_14() {
        let temp = tempfile::TempDir::new().expect("temp dir should be created");
        let db_path = temp.path().join("llmusage.db");
        let conn = Connection::open(&db_path).expect("test db should open");
        conn.execute_batch(
            r#"
            CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
            INSERT INTO meta(key, value) VALUES ('schema_version', '13');
            "#,
        )
        .expect("old schema should be created");
        drop(conn);

        let dashboard = Dashboard::open(AppPaths::from_root(temp.path()))
            .expect("dashboard should open schema 13 DB");
        let error = dashboard
            .provider_breakdown(&QueryFilter::default())
            .expect_err("provider breakdown should reject old schema");

        assert!(matches!(
            error,
            UsageError::SchemaUnsupported {
                expected: 14,
                actual: Some(13)
            }
        ));
    }

    #[test]
    fn provider_breakdown_rejects_missing_provider_label_column() {
        let temp = tempfile::TempDir::new().expect("temp dir should be created");
        let db_path = temp.path().join("llmusage.db");
        let conn = Connection::open(&db_path).expect("test db should open");
        conn.execute_batch(
            r#"
            CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
            INSERT INTO meta(key, value) VALUES ('schema_version', '14');
            CREATE TABLE usage_bucket_30m(total_tokens INTEGER NOT NULL);
            CREATE TABLE usage_event(event_key TEXT NOT NULL);
            "#,
        )
        .expect("schema 14 missing provider columns should be created");
        drop(conn);

        let dashboard = Dashboard::open(AppPaths::from_root(temp.path()))
            .expect("dashboard should open schema 14 DB");
        let error = dashboard
            .provider_breakdown(&QueryFilter::default())
            .expect_err("provider breakdown should require provider_label");

        assert!(matches!(
            error,
            UsageError::FeatureUnavailable {
                feature: "provider_breakdown",
                ..
            }
        ));
    }

    #[test]
    fn records_remain_readable_without_the_daily_bucket_projection()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let paths = crate::fixtures::create_projection_db(root.path());
        let conn = Connection::open(&paths.db_path)?;
        crate::fixtures::seed_event(
            &conn,
            &crate::fixtures::SeedEvent {
                event_key: "record-without-bucket".into(),
                ..Default::default()
            },
        );
        crate::fixtures::seed_run_log(&conn, "codex", "recent", "2026-11-01T20:00:00Z");
        conn.execute("DROP TABLE usage_bucket_30m", [])?;
        drop(conn);

        let dashboard = crate::open_dashboard(paths)?;
        dashboard.with_read_snapshot(|dashboard| {
            let filter = QueryFilter::default().for_usage_page();
            let context = dashboard.usage_record_context(&filter);
            assert_eq!(context.actual_range, None);
            assert_eq!(
                context.last_sync_at.as_deref(),
                Some("2026-11-01T20:00:00Z")
            );
            let page = dashboard.logs(&LogsQuery {
                filter,
                page_size: 100,
                cursor: None,
                include_total: true,
                include_raw_json: false,
            })?;
            assert_eq!(page.total, Some(1));
            Ok(())
        })?;
        Ok(())
    }

    #[test]
    fn usage_daily_estimates_exclude_unpriced_amounts_without_changing_legacy_trends()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let paths = crate::fixtures::create_projection_db(root.path());
        let conn = Connection::open(&paths.db_path)?;
        for (hour, pricing_status, cost_with_cache_usd) in [
            ("2026-05-21T10:00:00Z", "static", 0.125),
            ("2026-05-21T11:00:00Z", "missing", 8.),
            ("2026-05-22T10:00:00Z", "mixed", 0.25),
            ("2026-05-22T11:00:00Z", "source_reported", 0.125),
        ] {
            crate::fixtures::seed_bucket(
                &conn,
                &crate::fixtures::SeedBucket {
                    hour_start: hour.into(),
                    pricing_status: pricing_status.into(),
                    cost_with_cache_usd,
                    ..Default::default()
                },
            );
        }
        drop(conn);
        let dashboard = crate::open_dashboard(paths)?;
        let filter = QueryFilter {
            timezone: ReportTimezone::Utc,
            ..Default::default()
        };
        let legacy = dashboard.trends_daily(&filter)?;
        let daily = dashboard.usage_daily_trends(&filter)?;
        assert_eq!(legacy[0].cost_usd, 8.125);
        assert_eq!(
            daily,
            [
                (legacy[0].clone(), RecordedCost::Partial(0.125)),
                (legacy[1].clone(), RecordedCost::Mixed(0.375)),
            ]
        );
        assert_eq!(dashboard.recorded_cost(&filter)?, RecordedCost::Mixed(0.5));
        Ok(())
    }

    #[test]
    fn trends_daily_keeps_output_compatible_and_exposes_reasoning() {
        let temp = tempfile::TempDir::new().expect("temp dir should be created");
        let db_path = temp.path().join("llmusage.db");
        let conn = Connection::open(&db_path).expect("test db should open");
        conn.execute_batch(
            r#"
            CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
            INSERT INTO meta(key, value) VALUES ('schema_version', '10');
            CREATE TABLE usage_bucket_30m(
                source TEXT NOT NULL,
                hour_start TEXT NOT NULL,
                input_tokens INTEGER NOT NULL,
                cache_read_tokens INTEGER NOT NULL,
                cache_creation_tokens INTEGER NOT NULL,
                output_tokens INTEGER NOT NULL,
                reasoning_output_tokens INTEGER NOT NULL,
                total_tokens INTEGER NOT NULL,
                event_count INTEGER NOT NULL,
                cost_with_cache_usd REAL NOT NULL
            );
            INSERT INTO usage_bucket_30m VALUES
              ('codex', '2026-05-21T00:00:00Z', 40, 10, 5, 20, 7, 82, 2, 0.12),
              ('codex', '2026-05-21T12:00:00Z', 30, 8, 3, 10, 4, 55, 1, 0.08),
              ('codex', '2026-05-22T00:00:00Z', 5, 1, 0, 2, 1, 9, 1, 0.01);
            "#,
        )
        .expect("test schema should be created");
        drop(conn);

        let dashboard = Dashboard::open(AppPaths::from_root(temp.path()))
            .expect("dashboard should open test db");
        let trends = dashboard
            .trends_daily(&QueryFilter {
                timezone: ReportTimezone::Utc,
                ..QueryFilter::default()
            })
            .expect("daily trends should query");

        assert_eq!(trends.len(), 2);
        assert_eq!(trends[0].date, "2026-05-21");
        assert_eq!(trends[0].output_tokens, 41);
        assert_eq!(trends[0].reasoning_output_tokens, 11);
        assert_eq!(trends[0].total_tokens, 137);
    }

    #[test]
    fn antigravity_filter_reads_both_sides_of_schema_13_cutover() {
        for (schema_version, stored_source) in [(10, "gemini"), (13, "antigravity")] {
            let temp = tempfile::TempDir::new().expect("temp dir should be created");
            let db_path = temp.path().join("llmusage.db");
            let conn = Connection::open(&db_path).expect("test db should open");
            conn.execute_batch(&format!(
                r#"
                CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
                INSERT INTO meta(key, value) VALUES ('schema_version', '{schema_version}');
                CREATE TABLE usage_bucket_30m(
                    source TEXT NOT NULL,
                    hour_start TEXT NOT NULL,
                    input_tokens INTEGER NOT NULL,
                    cache_read_tokens INTEGER NOT NULL,
                    cache_creation_tokens INTEGER NOT NULL,
                    output_tokens INTEGER NOT NULL,
                    reasoning_output_tokens INTEGER NOT NULL,
                    total_tokens INTEGER NOT NULL,
                    event_count INTEGER NOT NULL,
                    cost_with_cache_usd REAL NOT NULL
                );
                INSERT INTO usage_bucket_30m VALUES
                  ('{stored_source}', '2026-05-21T00:00:00Z', 10, 0, 0, 5, 0, 15, 1, 0.30);
                "#
            ))
            .expect("cutover fixture should be created");
            drop(conn);

            let dashboard = Dashboard::open(AppPaths::from_root(temp.path()))
                .expect("cutover fixture dashboard should open");
            let rows = dashboard
                .trends_daily(&QueryFilter {
                    source: Some(SourceKind::Antigravity),
                    timezone: ReportTimezone::Utc,
                    ..QueryFilter::default()
                })
                .expect("cutover trend query should succeed");
            assert_eq!(rows.len(), 1, "schema {schema_version}");
            assert_eq!(rows[0].total_tokens, 15, "schema {schema_version}");
        }
    }

    /// 三种 Antigravity 来源分散在三天，另有 Codex 与一个形近的未知来源。
    /// Antigravity 合计 10 次请求、100 Token；单看任一来源都少于 Codex 的 7 次。
    fn create_antigravity_fixture(root: &std::path::Path) -> Dashboard {
        use crate::fixtures::{SeedBucket, SeedEvent, seed_bucket, seed_event};
        let paths = crate::fixtures::create_projection_db(root);
        let conn = Connection::open(&paths.db_path).expect("fixture db should open");
        for (index, (source, date, requests)) in [
            ("antigravity", "2026-07-01", 2),
            ("antigravity_ide", "2026-07-01", 3),
            ("antigravity_app", "2026-07-02", 4),
            ("codex", "2026-07-02", 7),
            ("antigravity_beta", "2026-07-02", 1),
            ("antigravity_app", "2026-07-03", 1),
        ]
        .into_iter()
        .enumerate()
        {
            seed_bucket(
                &conn,
                &SeedBucket {
                    source: source.into(),
                    hour_start: format!("{date}T12:00:00Z"),
                    event_count: requests,
                    total_tokens: requests * 10,
                    cost_with_cache_usd: requests as f64,
                    ..Default::default()
                },
            );
            seed_event(
                &conn,
                &SeedEvent {
                    event_key: format!("ev-{index}"),
                    source: source.into(),
                    event_at: format!("{date}T12:00:00Z"),
                    ..Default::default()
                },
            );
        }
        drop(conn);
        Dashboard::open(paths).expect("dashboard should open fixture db")
    }

    fn utc_filter(source: Option<SourceKind>) -> QueryFilter {
        QueryFilter {
            source,
            timezone: ReportTimezone::Utc,
            ..QueryFilter::default()
        }
    }

    #[test]
    fn home_overview_counts_every_antigravity_source_in_totals_and_daily_series() {
        let temp = tempfile::TempDir::new().expect("temp dir should be created");
        let payload = create_antigravity_fixture(temp.path())
            .home_overview(&utc_filter(None))
            .expect("home overview should query");

        let antigravity = &payload.by_platform["antigravity"];
        assert_eq!((antigravity.requests, antigravity.tokens), (10, 100));
        assert_eq!(
            payload
                .series
                .iter()
                .map(|day| (
                    day.date.as_str(),
                    day.antigravity.requests,
                    day.antigravity.tokens
                ))
                .collect::<Vec<_>>(),
            vec![
                ("2026-07-01", 5, 50),
                ("2026-07-02", 4, 40),
                ("2026-07-03", 1, 10),
            ]
        );
        assert!(!payload.by_platform.contains_key("antigravity_ide"));
        assert!(!payload.by_platform.contains_key("antigravity_app"));
        assert_eq!(payload.by_platform["antigravity_beta"].requests, 1);
        assert_eq!(payload.summary.platforms, 3);
        assert_eq!(payload.summary.total_requests, 18);
    }

    /// `(来源, 总请求, [(日期, 请求)])`，便于与手算表逐项对照。
    type DailyRequests<'a> = (&'a str, i64, Vec<(&'a str, i64)>);

    fn daily_requests(series: &[SourceDailySeries]) -> Vec<DailyRequests<'_>> {
        series
            .iter()
            .map(|source| {
                (
                    source.source.as_str(),
                    source.requests,
                    source
                        .days
                        .iter()
                        .map(|day| (day.date.as_str(), day.requests))
                        .collect(),
                )
            })
            .collect()
    }

    #[test]
    fn source_daily_series_covers_every_recorded_source_and_sums_to_its_total() {
        use crate::fixtures::{SeedBucket, seed_bucket};
        let temp = tempfile::TempDir::new().expect("temp dir should be created");
        let paths = crate::fixtures::create_projection_db(temp.path());
        let conn = Connection::open(&paths.db_path).expect("fixture db should open");
        // 8 个归并后的来源：Codex 是 Claude 的 50 倍；Grok 最少；Pi 只有一天有记录。
        for (source, date, requests) in [
            ("codex", "2026-07-01", 100),
            ("codex", "2026-07-03", 400),
            ("claude", "2026-07-01", 4),
            ("claude", "2026-07-02", 6),
            ("antigravity", "2026-07-01", 2),
            ("antigravity_ide", "2026-07-01", 3),
            ("antigravity_app", "2026-07-02", 4),
            ("opencode", "2026-07-02", 8),
            ("kimi_code", "2026-07-03", 7),
            ("omp", "2026-07-02", 5),
            ("pi", "2026-07-02", 1),
            ("grok", "2026-07-03", 1),
            ("mystery", "2026-07-01", 2),
            ("zcode", "2026-07-01", 0),
        ] {
            seed_bucket(
                &conn,
                &SeedBucket {
                    source: source.into(),
                    hour_start: format!("{date}T12:00:00Z"),
                    event_count: requests,
                    total_tokens: requests * 10,
                    ..Default::default()
                },
            );
        }
        drop(conn);
        let dashboard = Dashboard::open(paths).expect("dashboard should open fixture db");
        let series = dashboard
            .source_daily_series(&utc_filter(None))
            .expect("daily series should query");

        assert_eq!(
            daily_requests(&series),
            vec![
                ("codex", 500, vec![("2026-07-01", 100), ("2026-07-03", 400)]),
                ("claude", 10, vec![("2026-07-01", 4), ("2026-07-02", 6)]),
                ("antigravity", 9, vec![("2026-07-01", 5), ("2026-07-02", 4)]),
                ("opencode", 8, vec![("2026-07-02", 8)]),
                ("kimi_code", 7, vec![("2026-07-03", 7)]),
                ("pi", 6, vec![("2026-07-02", 6)]),
                ("mystery", 2, vec![("2026-07-01", 2)]),
                ("grok", 1, vec![("2026-07-03", 1)]),
            ]
        );
        for source in &series {
            assert_eq!(source.tokens, source.requests * 10, "{}", source.source);
            assert_eq!(
                source.days.iter().map(|day| day.tokens).sum::<i64>(),
                source.tokens,
                "{}",
                source.source
            );
        }
        // 与原有首页投影同源：合计一致，四字段结构照旧。
        let home = dashboard
            .home_overview(&utc_filter(None))
            .expect("home overview should query");
        assert_eq!(
            series.iter().map(|source| source.requests).sum::<i64>(),
            home.summary.total_requests
        );
        assert_eq!(home.by_platform["grok"].requests, 1);

        // 日期与来源筛选照常生效。
        let day = NaiveDate::from_ymd_opt(2026, 7, 2);
        let scoped = dashboard
            .source_daily_series(&QueryFilter {
                since: day,
                until: day,
                ..utc_filter(Some(SourceKind::Antigravity))
            })
            .expect("scoped daily series should query");
        assert_eq!(
            daily_requests(&scoped),
            vec![("antigravity", 4, vec![("2026-07-02", 4)])]
        );
    }

    #[test]
    fn source_daily_series_is_empty_without_records() {
        let temp = tempfile::TempDir::new().expect("temp dir should be created");
        let paths = crate::fixtures::create_projection_db(temp.path());
        let dashboard = Dashboard::open(paths).expect("dashboard should open fixture db");
        assert_eq!(
            dashboard
                .source_daily_series(&utc_filter(None))
                .expect("daily series should query"),
            Vec::new()
        );
    }

    #[test]
    fn source_ranking_has_one_antigravity_row_ordered_by_its_merged_total() {
        let temp = tempfile::TempDir::new().expect("temp dir should be created");
        let dashboard = create_antigravity_fixture(temp.path());
        for filter in [utc_filter(None), utc_filter(None).for_usage_page()] {
            let rows = dashboard
                .scoped_source_breakdown(&filter)
                .expect("source ranking should query");
            assert_eq!(
                rows.iter()
                    .map(|row| (
                        row.source.as_str(),
                        row.event_count,
                        row.total_tokens,
                        row.active_days
                    ))
                    .collect::<Vec<_>>(),
                vec![
                    ("antigravity", 10, 100, 3),
                    ("codex", 7, 70, 1),
                    ("antigravity_beta", 1, 10, 1),
                ],
                "{:?}",
                filter.source_projection
            );
            // 来源数与排行行数一致：三种 Antigravity 来源只算一个。
            assert_eq!(
                dashboard
                    .overview(&filter)
                    .expect("overview should query")
                    .source_count,
                3,
                "{:?}",
                filter.source_projection
            );
        }

        let insights = dashboard
            .insights(
                &utc_filter(None),
                NaiveDate::from_ymd_opt(2026, 7, 3).expect("fixture date"),
            )
            .expect("insights should query");
        assert_eq!(
            insights
                .sources
                .iter()
                .map(|row| (row.source.as_str(), row.requests))
                .collect::<Vec<_>>(),
            vec![("antigravity", 10), ("codex", 7), ("antigravity_beta", 1)]
        );
    }

    #[test]
    fn antigravity_filter_covers_every_stored_source_in_all_projections() {
        let temp = tempfile::TempDir::new().expect("temp dir should be created");
        let dashboard = create_antigravity_fixture(temp.path());
        let as_of = "2026-07-03T18:00:00Z".parse().expect("fixture instant");
        for filter in [
            utc_filter(Some(SourceKind::Antigravity)),
            utc_filter(Some(SourceKind::Antigravity)).for_usage_page(),
        ] {
            let scope = filter.source_projection;
            let overview = dashboard.overview(&filter).expect("overview");
            assert_eq!(overview.total_events, 10, "{scope:?} overview");
            assert_eq!(overview.source_count, 1, "{scope:?} overview");
            let trends = dashboard.trends_daily(&filter).expect("trends");
            assert_eq!(
                trends
                    .iter()
                    .map(|day| day.request_count)
                    .collect::<Vec<_>>(),
                vec![5, 4, 1],
                "{scope:?} daily"
            );
            let period = dashboard
                .usage_period_summary(&filter)
                .expect("period summary")
                .expect("period has usage");
            assert_eq!(
                (period.requests, period.tokens, period.active_days),
                (10, 100, 3),
                "{scope:?} period"
            );
            assert_eq!(
                dashboard.recorded_cost(&filter).expect("recorded cost"),
                RecordedCost::Known(10.0),
                "{scope:?} cost"
            );
            let models = dashboard.model_breakdown(&filter).expect("models");
            assert_eq!(models[0].event_count, 10, "{scope:?} models");
            let providers = dashboard.provider_breakdown(&filter).expect("providers");
            assert_eq!(providers[0].request_count, 10, "{scope:?} providers");
            let projects = dashboard.project_breakdown(&filter).expect("projects");
            assert_eq!(projects[0].event_count, 10, "{scope:?} projects");
            let heatmap = dashboard.heatmap_at(&filter, 3, as_of).expect("heatmap");
            assert_eq!(
                heatmap
                    .iter()
                    .map(|day| day.event_count)
                    .collect::<Vec<_>>(),
                vec![5, 4, 1],
                "{scope:?} heatmap"
            );
            let home = dashboard.home_overview(&filter).expect("home overview");
            assert_eq!(home.summary.total_requests, 10, "{scope:?} home");
            let insights = dashboard
                .insights(
                    &filter,
                    NaiveDate::from_ymd_opt(2026, 7, 3).expect("fixture date"),
                )
                .expect("insights");
            assert_eq!(insights.requests, 10, "{scope:?} insights");

            // 分页跨越归并后的来源：四条记录都以 Antigravity 展示。
            let mut query = LogsQuery {
                filter,
                page_size: 3,
                cursor: None,
                include_total: true,
                include_raw_json: false,
            };
            let first = dashboard.logs(&query).expect("records");
            assert_eq!(first.total, Some(4), "{scope:?} records");
            query.cursor = first.next_cursor.clone();
            let second = dashboard.logs(&query).expect("next records");
            let records = [first.records, second.records].concat();
            assert_eq!(records.len(), 4, "{scope:?} records");
            assert!(
                records
                    .iter()
                    .all(|row| row.platform == "antigravity" && row.source_id == "antigravity"),
                "{scope:?} records"
            );
        }
    }

    #[test]
    fn legacy_gemini_rows_keep_their_totals_and_filter_results() {
        let temp = tempfile::TempDir::new().expect("temp dir should be created");
        let paths = crate::fixtures::create_projection_db(temp.path());
        let conn = Connection::open(&paths.db_path).expect("fixture db should open");
        for (source, event_count) in [("gemini", 6), ("codex", 9)] {
            crate::fixtures::seed_bucket(
                &conn,
                &crate::fixtures::SeedBucket {
                    source: source.into(),
                    event_count,
                    ..Default::default()
                },
            );
        }
        drop(conn);
        crate::fixtures::set_schema_version(&paths, 12);
        let dashboard = Dashboard::open(paths).expect("legacy schema should open");

        let home = dashboard
            .home_overview(&utc_filter(None))
            .expect("home overview should query");
        assert_eq!(home.by_platform["antigravity"].requests, 6);
        assert_eq!(home.series[0].antigravity.requests, 6);
        assert!(!home.by_platform.contains_key("gemini"));
        let filtered = dashboard
            .overview(&utc_filter(Some(SourceKind::Antigravity)))
            .expect("overview should query");
        assert_eq!(filtered.total_events, 6);
    }

    #[test]
    fn source_breakdown_respects_date_range_and_ignores_source_filter() {
        let temp = tempfile::TempDir::new().expect("temp dir should be created");
        let db_path = temp.path().join("llmusage.db");
        let conn = Connection::open(&db_path).expect("test db should open");
        conn.execute_batch(
            r#"
            CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
            INSERT INTO meta(key, value) VALUES ('schema_version', '10');
            CREATE TABLE usage_bucket_30m(
                source TEXT NOT NULL,
                hour_start TEXT NOT NULL,
                input_tokens INTEGER NOT NULL,
                cache_read_tokens INTEGER NOT NULL,
                cache_creation_tokens INTEGER NOT NULL,
                output_tokens INTEGER NOT NULL,
                reasoning_output_tokens INTEGER NOT NULL,
                total_tokens INTEGER NOT NULL,
                event_count INTEGER NOT NULL,
                cost_with_cache_usd REAL NOT NULL
            );
            INSERT INTO usage_bucket_30m VALUES
              ('claude', '2026-05-20T00:00:00Z', 10, 0, 0, 5, 0, 15, 1, 0.30),
              ('codex', '2026-05-20T12:00:00Z', 20, 0, 0, 10, 0, 30, 2, 0.70),
              ('gemini', '2026-05-21T00:00:00Z', 40, 0, 0, 20, 0, 60, 3, 1.00),
              ('legacy', '2026-05-21T12:00:00Z', 400, 0, 0, 200, 0, 600, 5, 9.00),
              ('codex', '2026-05-22T00:00:00Z', 80, 0, 0, 40, 0, 120, 4, 5.00);
            "#,
        )
        .expect("test schema should be created");
        drop(conn);

        let dashboard = Dashboard::open(AppPaths::from_root(temp.path()))
            .expect("dashboard should open test db");
        let stats = dashboard
            .source_breakdown(&QueryFilter {
                source: Some(SourceKind::Claude),
                since: NaiveDate::from_ymd_opt(2026, 5, 20),
                until: NaiveDate::from_ymd_opt(2026, 5, 21),
                timezone: ReportTimezone::Utc,
                ..QueryFilter::default()
            })
            .expect("source breakdown should query");

        assert_eq!(
            stats
                .iter()
                .map(|row| row.source.as_str())
                .collect::<Vec<_>>(),
            vec!["legacy", "antigravity", "codex", "claude"]
        );
        assert_eq!(stats.iter().map(|row| row.total_tokens).sum::<i64>(), 705);
        assert_eq!(
            stats
                .iter()
                .find(|row| row.source == "codex")
                .expect("codex row should exist")
                .event_count,
            2
        );
        assert!((stats.iter().map(|row| row.share_tokens).sum::<f64>() - 1.0).abs() < f64::EPSILON);
        assert!(stats.iter().all(|row| row.source != "opencode"));
    }

    #[test]
    fn home_overview_aggregates_platform_totals_and_series() {
        let temp = tempfile::TempDir::new().expect("temp dir should be created");
        let dashboard = create_provider_fixture(temp.path());

        let payload = dashboard
            .home_overview(&QueryFilter::default())
            .expect("home overview should query");

        assert_eq!(payload.summary.total_tokens, 200);
        assert_eq!(payload.summary.total_requests, 5);
        assert_eq!(payload.summary.platforms, 2);
        for (platform, expected_tokens) in [
            ("codex", 150),
            ("claude", 50),
            ("antigravity", 0),
            ("kimi_code", 0),
            ("pi", 0),
            ("grok", 0),
        ] {
            assert_eq!(
                payload
                    .by_platform
                    .get(platform)
                    .expect("platform key should exist")
                    .tokens,
                expected_tokens
            );
        }
        assert_eq!(payload.series.len(), 1);
        assert_eq!(payload.series[0].codex.tokens, 150);
    }

    fn create_logs_fixture(root: &std::path::Path) -> Dashboard {
        let db_path = root.join("llmusage.db");
        let conn = Connection::open(&db_path).expect("test db should open");
        conn.execute_batch(
            r#"
            CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
            INSERT INTO meta(key, value) VALUES ('schema_version', '10');
            CREATE TABLE usage_event(
                event_key TEXT NOT NULL,
                source TEXT NOT NULL,
                model TEXT NOT NULL,
                event_at TEXT NOT NULL,
                input_tokens INTEGER NOT NULL,
                cache_read_tokens INTEGER NOT NULL,
                cache_creation_tokens INTEGER NOT NULL,
                output_tokens INTEGER NOT NULL,
                reasoning_output_tokens INTEGER NOT NULL,
                total_tokens INTEGER NOT NULL,
                project_hash TEXT NOT NULL DEFAULT '',
                project_label TEXT NOT NULL DEFAULT '',
                project_ref TEXT,
                project_path TEXT,
                cost_with_cache_usd REAL NOT NULL,
                cost_without_cache_usd REAL NOT NULL,
                pricing_status TEXT NOT NULL,
                pricing_source TEXT
            );
            INSERT INTO usage_event VALUES
              ('ev-3', 'codex', 'gpt-5', '2026-07-01T02:00:00Z', 10, 0, 0, 5, 1, 16, 'p1', 'Project 1', NULL, '/repo/p1', 0.03, 0.04, 'priced', 'catalog'),
              ('ev-2', 'gemini', 'gemini-pro', '2026-07-01T01:00:00Z', 10, 0, 0, 5, 1, 16, 'p1', 'Project 1', NULL, '/repo/p1', 0.03, 0.04, 'priced', 'catalog'),
              ('ev-1', 'claude', 'claude-sonnet', '2026-07-01T00:00:00Z', 10, 0, 0, 5, 1, 16, 'p2', 'Project 2', NULL, NULL, 0.03, 0.04, 'priced', 'catalog');
            "#,
        )
        .expect("logs fixture should be created");
        drop(conn);

        Dashboard::open(AppPaths::from_root(root)).expect("dashboard should open test db")
    }

    #[test]
    fn logs_paginate_with_cursor_and_expose_total() {
        let temp = tempfile::TempDir::new().expect("temp dir should be created");
        let dashboard = create_logs_fixture(temp.path());

        let first_page = dashboard
            .logs(&LogsQuery {
                filter: QueryFilter::default(),
                page_size: 2,
                cursor: None,
                include_total: true,
                include_raw_json: false,
            })
            .expect("logs should query");

        assert_eq!(first_page.records.len(), 2);
        assert_eq!(first_page.total, Some(3));
        assert_eq!(first_page.records[0].id, "ev-3");
        assert_eq!(first_page.records[0].output_tokens, 6);
        assert_eq!(first_page.records[0].project_path, "/repo/p1");
        assert_eq!(first_page.records[1].id, "ev-2");
        assert_eq!(first_page.records[1].platform, "antigravity");
        assert_eq!(first_page.records[1].source_id, "antigravity");
        let cursor = first_page.next_cursor.expect("first page must have cursor");

        let second_page = dashboard
            .logs(&LogsQuery {
                filter: QueryFilter::default(),
                page_size: 2,
                cursor: Some(cursor),
                include_total: false,
                include_raw_json: false,
            })
            .expect("second page should query");

        assert_eq!(second_page.records.len(), 1);
        assert_eq!(second_page.records[0].id, "ev-1");
        // project_path 为 NULL 时回退 project_label 链
        assert_eq!(second_page.records[0].project_path, "Project 2");
        assert_eq!(second_page.next_cursor, None);
        assert_eq!(second_page.total, None);
    }

    #[test]
    fn diagnostics_aggregate_file_states_by_source() {
        let temp = tempfile::TempDir::new().expect("temp dir should be created");
        let db_path = temp.path().join("llmusage.db");
        let conn = Connection::open(&db_path).expect("test db should open");
        conn.execute_batch(
            r#"
            CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
            INSERT INTO meta(key, value) VALUES ('schema_version', '10');
            CREATE TABLE source_file(source TEXT NOT NULL, state TEXT NOT NULL);
            CREATE TABLE source_sync_status(
                source TEXT NOT NULL,
                recent_completed_at TEXT,
                history_completed_at TEXT
            );
            INSERT INTO source_file VALUES
              ('claude', 'live'), ('claude', 'live'), ('claude', 'missing'),
              ('gemini', 'live'), ('gemini', 'deleted_by_user'),
              ('antigravity_ide', 'live'), ('antigravity_app', 'missing');
            INSERT INTO source_sync_status VALUES
              ('antigravity_app', '2026-07-02T00:00:00Z', NULL),
              ('claude', '2026-07-01T00:00:00Z', '2026-06-30T00:00:00Z');
            "#,
        )
        .expect("diagnostics fixture should be created");
        drop(conn);

        let dashboard = Dashboard::open(AppPaths::from_root(temp.path()))
            .expect("dashboard should open test db");
        let payload = dashboard.diagnostics().expect("diagnostics should query");

        assert_eq!(payload.by_source.len(), 2);
        let antigravity = &payload.by_source[0];
        assert_eq!(antigravity.source, "antigravity");
        assert_eq!(antigravity.live_files, 2);
        assert_eq!(antigravity.missing_files, 1);
        assert_eq!(antigravity.deleted_files, 1);
        assert_eq!(
            antigravity.recent_completed_at.as_deref(),
            Some("2026-07-02T00:00:00Z")
        );
        assert_eq!(antigravity.history_completed_at, None);
        let claude = &payload.by_source[1];
        assert_eq!(claude.source, "claude");
        assert_eq!(claude.live_files, 2);
        assert_eq!(claude.missing_files, 1);
        assert_eq!(
            claude.recent_completed_at.as_deref(),
            Some("2026-07-01T00:00:00Z")
        );
    }
}
