//! Typed, explicit-path insights reads through the application-owned bounded executor.
use ccr_app::environments::EnvironmentPolicy;
#[cfg(test)]
use ccr_app::runtime::EnvironmentId;
pub mod capabilities;
pub mod claude_workbench;
pub mod data_status;
pub mod import;
pub(crate) mod index;
pub mod observer;
pub mod policies;
pub mod remote;
pub mod session_operations;
use super::Services;
use ccr_app::{
    runtime::{AdmissionError, Completion, RequestKey, TaskSubscription},
    sessions::{
        self, SessionDetail, SessionError, SessionListRequest, SessionPage,
        archive_index::{ArchiveCoverage, ArchiveIndex, SessionWindow, read_session_window},
    },
    usage::{
        home::{
            HomeInsightsSnapshot, InsightsSessionCounts, assemble_home_insights,
            merge_home_insights,
        },
        read::{
            PreviousPeriod, UsageComparison, UsageSnapshot, read_comparison, read_dashboard_at,
            read_usage_page_at,
        },
        report_clock::ReportClock,
    },
};
use ccr_db::database::{self, DbPool};
use ccr_store::sessions::{AgentSessionProviderRegistry, AgentSessionProviderStatus};
use ccr_usage::{
    AppPaths, HomeOverviewPlatformStats, HomeOverviewSeriesItem, LogsPage, LogsQuery, QueryFilter,
    RecordedCost, SourceKind, UsageError, UsageRecordContext,
};
use chrono::{DateTime, NaiveDate, Utc};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

/// Explicit roots captured before the window opens. Production resolves the installed
/// llmusage and CCR archive files once; it does not create them. Fixture launches stay empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InsightsPaths {
    pub usage_root: PathBuf,
    pub archive_db: PathBuf,
    pub provider_home: PathBuf,
}

/// Resolve the same llmusage and CCR archive locations the installed tools already use.
/// Capture paths even before the first import. This function does not create directories
/// or databases, and opening the page never starts an import.
pub fn local_insights_paths() -> Option<InsightsPaths> {
    let usage = ccr_usage::AppPaths::discover().ok()?;
    let home = std::env::var_os("USERPROFILE")
        .filter(|value| !value.is_empty())
        .or_else(|| std::env::var_os("HOME").filter(|value| !value.is_empty()))
        .map(PathBuf::from)?;
    let ccr_root = std::env::var_os("CCR_DATA_DIR")
        .filter(|value| !value.is_empty())
        .or_else(|| std::env::var_os("CCR_ROOT").filter(|value| !value.is_empty()))
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".ccr"));
    Some(InsightsPaths {
        usage_root: usage.root_dir,
        archive_db: ccr_root.join("analytics").join("usage.db"),
        provider_home: home,
    })
}

#[cfg(test)]
pub(crate) fn insights_paths_if_present(
    usage_root: PathBuf,
    usage_db: &Path,
    archive_db: PathBuf,
    provider_home: PathBuf,
) -> Option<InsightsPaths> {
    // Either existing file is enough. The missing one stays unread and is not created.
    if usage_db.is_file() || archive_db.is_file() {
        Some(InsightsPaths {
            usage_root,
            archive_db,
            provider_home,
        })
    } else {
        None
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InsightsError {
    Unconfigured,
    LocalOnly,
    Missing,
    Unreadable,
    Unsupported,
    Query,
    Archive,
    Session(SessionError),
    Remote,
    RemoteSnapshot,
}
impl InsightsError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Remote => {
                "Cannot read this SSH session snapshot. Reconnect or refresh the remote source. / 无法读取此 SSH 会话快照，请重连或刷新远程来源。"
            }
            Self::RemoteSnapshot => {
                "Remote usage is unavailable. The SSH host needs Python3 with sqlite3 and a readable ~/.llmusage/llmusage.db; snapshot cleanup must succeed. / 远端用量不可用。SSH 主机需要带 sqlite3 的 Python3、可读的 ~/.llmusage/llmusage.db，且快照必须成功清理。"
            }
            Self::Unconfigured => {
                "Select explicit usage, archive and provider roots with the insights launch options. / 请通过启动参数指定用量、归档和会话根目录"
            }
            Self::LocalOnly => "Insights are local-only. / 观测仅支持本地环境",
            Self::Missing => {
                "No llmusage database at the supplied root. Sync with existing tools, then retry. / 指定目录尚无用量数据库，请通过现有工具同步后重试"
            }
            Self::Unreadable => {
                "Cannot read the usage database. Check file access. / 无法读取用量数据库，请检查访问权限"
            }
            Self::Unsupported => {
                "This database cannot support the selected report or provider filter. / 当前数据库不支持所选报告或提供商筛选"
            }
            Self::Query => {
                "Invalid filters or failed usage query. Check the reporting dates. / 筛选无效或用量查询失败，请检查报告日期"
            }
            Self::Archive => {
                "Cannot read the supplied session archive. Initialize it with existing CCR tools. / 无法读取指定会话归档，请先通过现有 CCR 工具初始化"
            }
            Self::Session(SessionError::SourceUnavailable) => {
                "The original session is unavailable. Its indexed summary remains. / 原始会话已不可用，归档摘要仍保留"
            }
            Self::Session(
                SessionError::SourceValidation
                | SessionError::UnknownSourceKind
                | SessionError::UnknownProvider,
            ) => {
                "The session source failed provider validation. No transcript was opened. / 会话来源未通过提供方验证，未打开正文"
            }
            Self::Session(SessionError::NotFound) => {
                "This archived session no longer exists. Refresh the list. / 归档会话已不存在，请刷新列表"
            }
            Self::Session(_) => {
                "Cannot read sessions. Check the filters and archive. / 会话读取失败，请检查筛选与归档"
            }
        }
    }
}
impl From<UsageError> for InsightsError {
    fn from(error: UsageError) -> Self {
        match error {
            UsageError::DbMissing(_) => Self::Missing,
            UsageError::DbUnreadable(_) => Self::Unreadable,
            UsageError::SchemaUnsupported { .. } | UsageError::FeatureUnavailable { .. } => {
                Self::Unsupported
            }
            UsageError::Query(_) => Self::Query,
        }
    }
}

/// What the session reading of one report range means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionScope {
    /// The count covers exactly the selected report range.
    Window,
    /// The count covers the range, but the last complete index ended on this earlier date.
    Through(NaiveDate),
    /// Not a measured count: the last complete index precedes the range, or its date
    /// is unknown.
    Stale(Option<NaiveDate>),
    Unindexed,
    /// A local archive exists but cannot be read.
    Unreadable,
    /// No session count for this environment.
    Unavailable,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorkbenchReport {
    pub as_of: String,
    pub window_days: u16,
    pub requests: i64,
    pub tokens: i64,
    /// Recorded cost with its estimate coverage, the same reading as the Usage page.
    pub recorded_cost: RecordedCost,
    /// Requests, tokens and recorded cost of the adjacent, equally long period.
    pub comparison: UsageComparison,
    pub sessions_indexed: bool,
    pub session_count: Option<i64>,
    pub session_scope: SessionScope,
    /// Sessions of the period in `comparison`, only when the scope is `Window`.
    /// `None` there means the previous period could not be read.
    pub previous_session_count: Option<i64>,
    pub other_requests: i64,
    pub platforms: Vec<WorkbenchPlatform>,
    pub days: Vec<WorkbenchDay>,
    /// All-history activity; `None` only when the usage projection cannot be read.
    pub activity: Option<HomeInsightsSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkbenchPlatform {
    pub id: String,
    pub requests: i64,
    pub tokens: i64,
    pub requests_by_day: Vec<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkbenchDay {
    pub label: String,
    pub claude: i64,
    pub codex: i64,
    pub antigravity: i64,
    pub opencode: i64,
}

fn platform_stats(
    map: &BTreeMap<String, HomeOverviewPlatformStats>,
    key: &str,
) -> HomeOverviewPlatformStats {
    map.get(key).cloned().unwrap_or_default()
}

fn dense_days(
    series: &[HomeOverviewSeriesItem],
    since: NaiveDate,
    until: NaiveDate,
) -> Vec<WorkbenchDay> {
    let mut cursor = since;
    let mut days = Vec::new();
    loop {
        let key = cursor.format("%Y-%m-%d").to_string();
        let found = series.iter().find(|item| item.date == key);
        days.push(WorkbenchDay {
            label: key.get(5..10).unwrap_or(&key).to_string(),
            claude: found.map(|item| item.claude.requests).unwrap_or(0),
            codex: found.map(|item| item.codex.requests).unwrap_or(0),
            antigravity: found.map(|item| item.antigravity.requests).unwrap_or(0),
            opencode: found.map(|item| item.opencode.requests).unwrap_or(0),
        });
        if cursor >= until || days.len() == 366 {
            break;
        }
        let Some(next) = cursor.succ_opt() else {
            break;
        };
        cursor = next;
    }
    days
}

fn day_column(days: &[WorkbenchDay], pick: fn(&WorkbenchDay) -> i64) -> Vec<i64> {
    days.iter().map(pick).collect()
}

fn canonical_source_id(raw: &str) -> String {
    SourceKind::parse_id(raw)
        .map(|kind| kind.as_str().to_string())
        .unwrap_or_else(|| raw.to_string())
}

fn fold_platform_stats(
    map: &BTreeMap<String, HomeOverviewPlatformStats>,
) -> BTreeMap<String, HomeOverviewPlatformStats> {
    let mut folded: BTreeMap<String, HomeOverviewPlatformStats> = BTreeMap::new();
    for (id, stats) in map {
        let entry = folded.entry(canonical_source_id(id)).or_default();
        entry.requests += stats.requests;
        entry.tokens += stats.tokens;
        entry.sessions += stats.sessions;
    }
    folded
}

fn workbench_platforms(
    map: &BTreeMap<String, HomeOverviewPlatformStats>,
    days: &[WorkbenchDay],
) -> Vec<WorkbenchPlatform> {
    const PRIMARY: [&str; 4] = ["claude", "codex", "antigravity", "opencode"];
    let map = fold_platform_stats(map);
    let mut platforms = Vec::new();
    for id in PRIMARY {
        let stats = platform_stats(&map, id);
        let requests_by_day = match id {
            "claude" => day_column(days, |day| day.claude),
            "codex" => day_column(days, |day| day.codex),
            "antigravity" => day_column(days, |day| day.antigravity),
            _ => day_column(days, |day| day.opencode),
        };
        // The fixed daily series only contains stored claude/codex/antigravity/opencode
        // keys. Alias totals stay on the card and are left out of a zero sparkline.
        let requests_by_day = if requests_by_day.iter().sum::<i64>() == stats.requests {
            requests_by_day
        } else {
            Vec::new()
        };
        platforms.push(WorkbenchPlatform {
            id: id.to_string(),
            requests: stats.requests,
            tokens: stats.tokens,
            requests_by_day,
        });
    }
    let mut extras: Vec<_> = map
        .iter()
        .filter(|(id, stats)| {
            !PRIMARY.contains(&id.as_str()) && (stats.requests > 0 || stats.tokens > 0)
        })
        .collect();
    extras.sort_by(|left, right| left.0.cmp(right.0));
    for (id, stats) in extras {
        platforms.push(WorkbenchPlatform {
            id: id.clone(),
            requests: stats.requests,
            tokens: stats.tokens,
            requests_by_day: Vec::new(),
        });
    }
    platforms
}

pub enum InsightsQuery {
    Home {
        as_of: NaiveDate,
        generated_at: DateTime<Utc>,
    },
    Usage(QueryFilter),
    UsagePage {
        filter: QueryFilter,
        as_of: DateTime<Utc>,
    },
    Logs {
        filter: QueryFilter,
        cursor: Option<String>,
        usage_page: bool,
    },
    Sessions(SessionListRequest),
    SessionsWithOpened(SessionListRequest, String),
    Detail {
        archive_id: String,
        before: Option<u32>,
    },
}
impl InsightsQuery {
    fn is_session(&self) -> bool {
        matches!(
            self,
            Self::Sessions(_) | Self::SessionsWithOpened(..) | Self::Detail { .. }
        )
    }

    fn split_opened(self) -> (Self, Option<String>) {
        match self {
            Self::SessionsWithOpened(page, id) => (Self::Sessions(page), Some(id)),
            other => (other, None),
        }
    }
}

pub enum InsightsSnapshot {
    Home(HomeInsightsSnapshot),
    Usage(UsageSnapshot),
    Logs(LogsPage, Option<UsageRecordContext>),
    Sessions {
        page: SessionPage,
        /// Known provider readings only. A missing reading is unknown, not zero.
        statuses: Vec<AgentSessionProviderStatus>,
        /// A compatible, initialized archive exists, even if it has no summaries yet.
        archive_present: bool,
        /// Saved index state of the local archive; `None` for SSH snapshots, which keep
        /// their own in-process completion time.
        index: Option<ArchiveIndex>,
        /// False means the archive has no indexed summaries. An empty page is not a measured zero.
        indexed: bool,
    },
    Detail(SessionDetail),
}

#[derive(Clone, Debug)]
pub enum RefreshStatus {
    Idle,
    Running(u64),
    Finished(u64, Arc<sessions::refresh::RefreshReport>),
    Failed(u64, InsightsError),
    /// The queued/started runner did not publish a result. No success/cancellation is inferred.
    Interrupted(u64),
}
#[derive(Clone)]
pub struct InsightsRequests {
    services: Services,
    paths: Option<InsightsPaths>,
    archive: Arc<Mutex<Option<DbPool>>>,
    remote_index: Arc<index::Owner>,
    remote_capture: Arc<Mutex<()>>,
    session_operations: Arc<session_operations::Owner>,
    // 切换时只使旧反馈失效，不能替换仍负责写入互斥的操作所有者。
    session_feedback_scope: Arc<()>,
    remote: Arc<Mutex<Option<Arc<sessions::remote::SessionSnapshot>>>>,
}
impl InsightsRequests {
    pub fn environment(&self) -> ccr_app::runtime::EnvironmentId {
        self.services.environment()
    }
    pub fn ssh_offline(&self) -> bool {
        matches!(self.environment(), ccr_app::runtime::EnvironmentId::Ssh(id) if !self.services.ssh_connected(&id))
    }
    pub fn scoped(mut self, platform: Option<ccr_app::runtime::Platform>) -> Self {
        if self.services.platform_scope != platform {
            self.session_feedback_scope = Arc::new(());
        }
        self.services = self.services.scoped(platform);
        self
    }

    pub(super) fn codex_actions_allowed(&self) -> bool {
        self.services
            .platform_scope
            .is_none_or(|platform| platform == ccr_app::runtime::Platform::Codex)
    }
    /// Capture configuration only. No filesystem work until admitted on a worker.
    pub fn new(services: &Services) -> Self {
        Self {
            services: services.clone(),
            paths: services.insights_paths(),
            archive: Default::default(),
            remote_index: Default::default(),
            remote_capture: Default::default(),
            session_operations: Default::default(),
            session_feedback_scope: Default::default(),
            remote: Default::default(),
        }
    }
    pub fn report_clock(&self) -> ccr_app::usage::report_clock::ReportClock {
        self.services.report_clock()
    }
    pub fn configured(&self) -> bool {
        matches!(self.environment(), ccr_app::runtime::EnvironmentId::Ssh(_))
            || self.paths.is_some()
    }
    fn read_sessions(
        &self,
        paths: &InsightsPaths,
        request: sessions::SessionListRequest,
        opened: Option<&str>,
    ) -> Result<InsightsSnapshot, InsightsError> {
        let registry = AgentSessionProviderRegistry::new(paths.provider_home.clone())
            .without_environment_overrides();
        let statuses = self.local_provider_readings(&registry);
        let empty = SessionPage {
            items: Vec::new(),
            next_cursor: None,
            off_page_title: None,
        };
        // 空表本身不能证明索引完成，已保存的完整索引时间可以。
        let (index, pool) = self.local_archive_index(paths)?;
        let archive_present = pool.is_some();
        let Some(pool) = pool.filter(|_| index != ArchiveIndex::Unindexed) else {
            return Ok(InsightsSnapshot::Sessions {
                page: empty,
                statuses,
                archive_present,
                index: Some(index),
                indexed: false,
            });
        };
        let page = sessions::list_sessions_with_opened(&pool, request, opened)
            .map_err(InsightsError::Session)?;
        Ok(InsightsSnapshot::Sessions {
            page,
            statuses,
            archive_present: true,
            index: Some(index),
            indexed: true,
        })
    }

    /// The local archive if its file exists. `None` is an archive that was never created.
    fn existing_archive(&self, paths: &InsightsPaths) -> Result<Option<DbPool>, InsightsError> {
        if !paths
            .archive_db
            .try_exists()
            .map_err(|_| InsightsError::Archive)?
        {
            return Ok(None);
        }
        self.archive_pool(paths).map(Some)
    }

    /// The saved index state, and the archive unless its file does not exist.
    fn local_archive_index(
        &self,
        paths: &InsightsPaths,
    ) -> Result<(ArchiveIndex, Option<DbPool>), InsightsError> {
        let Some(pool) = self.existing_archive(paths)? else {
            return Ok((ArchiveIndex::Unindexed, None));
        };
        let index = {
            let conn = pool.get().map_err(|_| InsightsError::Archive)?;
            ArchiveIndex::read(&conn).map_err(|_| InsightsError::Archive)?
        };
        Ok((index, Some(pool)))
    }

    fn archive_pool(&self, paths: &InsightsPaths) -> Result<DbPool, InsightsError> {
        let mut cached = self.archive.lock().map_err(|_| InsightsError::Archive)?;
        if let Some(pool) = cached.as_ref() {
            return Ok(pool.clone());
        }
        // 不初始化、不迁移、不发现旧存储。只消费调用方已有的归档。
        if !paths.archive_db.is_file() {
            return Err(InsightsError::Archive);
        }
        let pool = ccr_core::core::sqlite::open_existing_sqlite_pool(&paths.archive_db)
            .map_err(|_| InsightsError::Archive)?;
        *cached = Some(pool.clone());
        Ok(pool)
    }
    fn detail_source(
        &self,
        pool: &DbPool,
        archive_id: &str,
    ) -> Result<sessions::DetailSource, InsightsError> {
        let stored =
            sessions::DetailSource::lookup(pool, archive_id).map_err(InsightsError::Session)?;
        if let Some(scope) = self.services.platform_scope
            && !matches!(
                (scope, stored.platform()),
                (ccr_app::runtime::Platform::Claude, "claude")
                    | (ccr_app::runtime::Platform::Codex, "codex")
            )
        {
            return Err(InsightsError::Unsupported);
        }
        Ok(stored)
    }

    fn read(&self, query: InsightsQuery) -> Result<InsightsSnapshot, InsightsError> {
        let (query, opened) = query.split_opened();
        if let Some(platform) = self.services.platform_scope {
            let source =
                SourceKind::parse_id(platform.short_name()).ok_or(InsightsError::Unsupported)?;
            match &query {
                InsightsQuery::Usage(filter)
                | InsightsQuery::UsagePage { filter, .. }
                | InsightsQuery::Logs { filter, .. }
                    if filter.source == Some(source) => {}
                InsightsQuery::Sessions(request)
                    if request.agents.as_ref().is_some_and(|agents| {
                        agents.len() == 1
                            && matches!(
                                (platform, agents[0]),
                                (
                                    ccr_app::runtime::Platform::Claude,
                                    ccr_store::sessions::AgentSessionAgentId::Claude
                                ) | (
                                    ccr_app::runtime::Platform::Codex,
                                    ccr_store::sessions::AgentSessionAgentId::Codex
                                )
                            )
                    }) => {}
                InsightsQuery::Detail { .. } => {}
                _ => return Err(InsightsError::Unsupported),
            }
        }
        let paths = self.paths.as_ref().ok_or(InsightsError::Unconfigured)?;
        match query {
            InsightsQuery::Sessions(request) => {
                self.read_sessions(paths, request, opened.as_deref())
            }
            InsightsQuery::Detail { archive_id, before } => {
                let pool = self.archive_pool(paths)?;
                let registry = AgentSessionProviderRegistry::new(paths.provider_home.clone())
                    .without_environment_overrides();
                self.detail_source(&pool, &archive_id)?
                    .read(&registry, before, Some(100))
                    .map(InsightsSnapshot::Detail)
                    .map_err(InsightsError::Session)
            }
            query => {
                let dashboard =
                    ccr_usage::open_dashboard(AppPaths::from_root(paths.usage_root.clone()))?;
                match query {
                    InsightsQuery::Home {
                        as_of,
                        generated_at,
                    } => {
                        let projected = dashboard.insights(
                            &QueryFilter {
                                timezone: self.report_clock().timezone,
                                ..Default::default()
                            },
                            as_of,
                        )?;
                        assemble_home_insights(projected, &self.archive_pool(paths)?, generated_at)
                            .map(InsightsSnapshot::Home)
                            .map_err(|_| InsightsError::Archive)
                    }
                    InsightsQuery::Usage(filter) => self.read_usage(&dashboard, &filter, None),
                    InsightsQuery::UsagePage { filter, as_of } => {
                        self.read_usage(&dashboard, &filter, Some(as_of))
                    }
                    InsightsQuery::Logs {
                        filter,
                        cursor,
                        usage_page,
                    } => dashboard
                        .with_read_snapshot(|dashboard| {
                            let context =
                                usage_page.then(|| dashboard.usage_record_context(&filter));
                            let page = dashboard.logs(&LogsQuery {
                                filter,
                                cursor,
                                page_size: 100,
                                include_total: true,
                                include_raw_json: false,
                            })?;
                            Ok(InsightsSnapshot::Logs(page, context))
                        })
                        .map_err(Into::into),
                    _ => unreachable!("session reads returned before opening usage"),
                }
            }
        }
    }

    fn read_usage(
        &self,
        dashboard: &ccr_usage::Dashboard,
        filter: &QueryFilter,
        page_clock: Option<DateTime<Utc>>,
    ) -> Result<InsightsSnapshot, InsightsError> {
        // Cohort: successful report body after DB open. Excludes
        // admission/queue, open_dashboard, failures, join and UI.
        let started = std::time::Instant::now();
        let report = if let Some(as_of) = page_clock {
            read_usage_page_at(dashboard, filter, as_of)
        } else {
            let as_of = self.services.benchmark_clock().map(|(as_of, _)| as_of);
            read_dashboard_at(dashboard, filter, Some(366), as_of)
        };
        if report.is_ok() {
            self.services
                .usage_report_latency
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .record(started.elapsed());
        }
        report.map(InsightsSnapshot::Usage).map_err(Into::into)
    }

    pub fn load_workbench(
        &self,
        key: RequestKey,
        days: u16,
    ) -> Result<TaskSubscription<Arc<WorkbenchReport>, InsightsError>, AdmissionError> {
        let requests = self.clone();
        let local = EnvironmentPolicy::LocalOnly.admit(&key.environment).is_ok();
        let remote = (!local).then(|| requests.services.remote_configuration_io(&key.environment));
        self.services.executor.read(key, move |cancel, _| {
            if !local {
                let io = remote
                    .ok_or(InsightsError::Remote)?
                    .map_err(|_| InsightsError::Remote)?;
                let (requests, _snapshot) = requests.remote_usage(&io, cancel.clone())?;
                let report = requests.read_workbench(days).map(Arc::new);
                io.check_authority().map_err(|_| InsightsError::Remote)?;
                if cancel.is_cancelled() {
                    return Err(InsightsError::Remote);
                }
                return report;
            }
            requests.read_workbench(days).map(Arc::new)
        })
    }

    fn read_workbench(&self, days: u16) -> Result<WorkbenchReport, InsightsError> {
        let paths = self.paths.as_ref().ok_or(InsightsError::Unconfigured)?;
        let dashboard = ccr_usage::open_dashboard(AppPaths::from_root(paths.usage_root.clone()))?;
        let days = days.clamp(1, 366);
        let clock = self.report_clock();
        let as_of = clock.date();
        let span = i64::from(days.saturating_sub(1));
        let since = as_of
            .checked_sub_signed(chrono::Duration::days(span))
            .unwrap_or(as_of);
        let filter = QueryFilter {
            timezone: clock.timezone,
            source: self
                .services
                .platform_scope
                .and_then(|platform| SourceKind::parse_id(platform.short_name())),
            since: Some(since),
            until: Some(as_of),
            ..QueryFilter::default()
        };
        // 当前读数与上一周期取自同一个数据库版本，导入期间也不会错位。
        let (home, recorded_cost, comparison) = dashboard.with_read_snapshot(|dashboard| {
            Ok((
                dashboard.home_overview(&filter)?,
                dashboard
                    .recorded_cost(&filter)
                    .unwrap_or(RecordedCost::Unavailable),
                read_comparison(dashboard, &filter, clock.as_of),
            ))
        })?;
        let activity = self.read_activity(paths, &dashboard, clock);
        let sessions = self.read_sessions_in(paths, &dashboard, clock, (since, as_of), &comparison);
        let (session_scope, session_count, previous_session_count) = match sessions {
            Err(scope) => (scope, None, None),
            Ok(window) => match window.coverage {
                ArchiveCoverage::Unindexed => (SessionScope::Unindexed, None, None),
                ArchiveCoverage::Stale(date) => (SessionScope::Stale(date), None, None),
                ArchiveCoverage::Through(date) => {
                    (SessionScope::Through(date), Some(window.count), None)
                }
                ArchiveCoverage::Full => {
                    (SessionScope::Window, Some(window.count), window.previous)
                }
            },
        };
        let series = dense_days(&home.series, since, as_of);
        let drawn_requests: i64 = series
            .iter()
            .map(|day| day.claude + day.codex + day.antigravity + day.opencode)
            .sum();
        Ok(WorkbenchReport {
            as_of: as_of.format("%Y-%m-%d").to_string(),
            window_days: days,
            requests: home.summary.total_requests,
            tokens: home.summary.total_tokens,
            recorded_cost,
            comparison,
            sessions_indexed: matches!(
                session_scope,
                SessionScope::Window | SessionScope::Through(_) | SessionScope::Stale(_)
            ),
            session_count,
            session_scope,
            previous_session_count,
            other_requests: home.summary.total_requests.saturating_sub(drawn_requests),
            platforms: workbench_platforms(&home.by_platform, &series),
            days: series,
            activity,
        })
    }

    /// All-history activity. Without the usage projection there is none; without the
    /// archive the usage half stays.
    fn read_activity(
        &self,
        paths: &InsightsPaths,
        dashboard: &ccr_usage::Dashboard,
        clock: ReportClock,
    ) -> Option<HomeInsightsSnapshot> {
        let projected = dashboard
            .insights(
                &QueryFilter {
                    timezone: clock.timezone,
                    ..Default::default()
                },
                clock.date(),
            )
            .ok()?;
        // assemble 会消费投影；留一份给归档读取失败时的纯用量快照。
        self.archive_pool(paths)
            .ok()
            .and_then(|pool| assemble_home_insights(projected.clone(), &pool, clock.as_of).ok())
            .or_else(|| {
                Some(merge_home_insights(
                    projected,
                    InsightsSessionCounts::default(),
                    clock.as_of,
                ))
            })
    }

    /// Session readings for the report dates, or the reason there are none.
    fn read_sessions_in(
        &self,
        paths: &InsightsPaths,
        dashboard: &ccr_usage::Dashboard,
        clock: ReportClock,
        dates: (NaiveDate, NaiveDate),
        comparison: &UsageComparison,
    ) -> Result<SessionWindow, SessionScope> {
        // SSH 环境没有本机归档可读，本机的索引时间也不适用。
        if EnvironmentPolicy::LocalOnly
            .admit(&self.environment())
            .is_err()
        {
            return Err(SessionScope::Unavailable);
        }
        let pool = self
            .existing_archive(paths)
            .map_err(|_| SessionScope::Unreadable)?
            .ok_or(SessionScope::Unindexed)?;
        // 会话与用量使用同一报告时区的日期边界；范围读不出时不退回全部历史。
        let range = |since, until| {
            dashboard
                .report_range_utc(clock.timezone, since, until)
                .ok()
        };
        let current = range(dates.0, dates.1).ok_or(SessionScope::Unavailable)?;
        // 上一周期直接取用量对比的日期，两者始终是同一段。
        let previous = match comparison.previous {
            PreviousPeriod::Bounded { since, until, .. } => range(since, until),
            PreviousPeriod::AllHistory | PreviousPeriod::IncompleteBounds => None,
        };
        read_session_window(&pool, clock, dates, current, previous)
            .map_err(|_| SessionScope::Unreadable)
    }

    pub fn load(
        &self,
        key: RequestKey,
        query: InsightsQuery,
    ) -> Result<TaskSubscription<Arc<InsightsSnapshot>, InsightsError>, AdmissionError> {
        let requests = self.clone();
        let local = EnvironmentPolicy::LocalOnly.admit(&key.environment).is_ok();
        if matches!(key.environment, ccr_app::runtime::EnvironmentId::Ssh(_))
            && query.is_session()
            && let admitted = self.snapshot_at_admission(&key.environment)
            && !matches!(admitted, Ok(None))
        {
            // 只有确认从未发布快照的显式请求能捕获；争锁或失权不能改成重新扫描。
            return self.load_admitted_session(
                key,
                query,
                admitted.and_then(|s| s.ok_or(InsightsError::Remote)),
            );
        }
        let remote = (!local).then(|| requests.services.remote_configuration_io(&key.environment));
        self.services.executor.read(key, move |cancel, _| {
            if !local {
                let io = remote.ok_or(InsightsError::Remote)?;
                return requests.read_remote(io, query, cancel).map(Arc::new);
            }
            requests.read(query).map(Arc::new)
        })
    }
}

#[cfg(test)]
mod tests;
