//! Read-only llmusage projections shared by CCR surfaces.
//!
//! This crate only discovers and reads the installed llmusage SQLite database.
//! It does not run the llmusage CLI, create/migrate the DB, parse raw provider
//! logs, or write CCR state.

mod capabilities;
mod db;
mod error;
#[cfg(any(test, feature = "test-fixtures"))]
pub mod fixtures;
mod insights;
mod paths;
mod queries;
pub mod snapshot;
mod source;
mod sync_status;
mod timezone;

pub use capabilities::{
    DB_BACKED_FEATURES, DbCapabilities, FeatureCapability, FeatureKey,
    MIN_SUPPORTED_SCHEMA_VERSION, PROVIDER_BREAKDOWN_SCHEMA_VERSION, UnsupportedReason,
    required_columns,
};
pub use db::{
    Dashboard, DiagnosticsPayload, LogsPage, LogsQuery, QueryFilter, ReportTimezone,
    SourceDiagnostics, SourceProjection, UsageRecordContext, build_filter, open_dashboard,
};
pub use error::UsageError;
pub use insights::{
    INSIGHTS_WEEKS, InsightsDay, InsightsPayload, InsightsSourceTally, InsightsTally,
    InsightsTrendSeries, InsightsUsageWindow,
};
pub use paths::{AppPaths, discover_llmusage_paths};
pub use queries::{
    DailyTrendDto, HeatmapPoint, HomeOverviewPayload, HomeOverviewPlatformStats,
    HomeOverviewSeriesItem, HomeOverviewSummary, ModelBreakdown, OverviewPayload, ProjectBreakdown,
    ProviderBreakdownDto, RecordedCost, SourceBreakdownDto, SourceDailySeries, SourceDay,
    TaggedProviderBreakdown, TokenSummary, UsagePeriodSummary, UsageRecordDto, generated_at,
};
pub use source::{SourceKind, canonical_source_id, parse_source_filter, platform_scope_label};
pub use sync_status::{SyncRunState, UsageSyncStatus};
