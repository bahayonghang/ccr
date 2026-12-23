use super::*;
use ccr_app::environments::io::{EnvironmentIo, Error};
use tokio_util::sync::CancellationToken;

// 捕获报告总是本轮的；全失败时，阅读数据可以来自同一授权下的上次发布。
type Capture = (
    Arc<sessions::remote::SessionSnapshot>,
    Option<(
        sessions::refresh::RefreshReport,
        Vec<AgentSessionProviderStatus>,
    )>,
);

pub(super) fn indexed(report: &sessions::refresh::RefreshReport) -> bool {
    report.total.errors == 0 || report.total.upserted > 0
}

pub struct PlatformSummary {
    pub platform: ccr_app::runtime::Platform,
    pub cli: bool,
    pub configuration: bool,
    pub session_sources: Option<usize>,
}
pub struct Overview {
    pub platforms: Vec<PlatformSummary>,
    pub usage: Result<WorkbenchReport, InsightsError>,
}

impl InsightsRequests {
    pub fn load_remote_overview(
        &self,
        key: RequestKey,
        platform: Option<ccr_app::runtime::Platform>,
        days: u16,
    ) -> Result<TaskSubscription<Arc<Overview>, InsightsError>, AdmissionError> {
        let requests = self.clone();
        let io = self.services.remote_configuration_io(&key.environment);
        self.services.executor.read(key, move |cancel, _| {
            let io = io.map_err(|_| InsightsError::Remote)?;
            let handle =
                tokio::runtime::Handle::try_current().map_err(|_| InsightsError::Remote)?;
            let cli = handle
                .block_on(io.detect_execution_cli(cancel.clone()))
                .map_err(|_| InsightsError::Remote)?;
            let sessions = requests
                .capture_remote(Ok(io.clone()), cancel.clone(), false)
                .ok();
            let statuses = sessions
                .as_ref()
                .map(|(s, _)| s.registry.provider_statuses());
            let mut platforms = Vec::new();
            use ccr_app::runtime::Platform;
            for (id, config, tool, agent) in [
                (
                    Platform::Claude,
                    ".claude/settings.json",
                    "claude",
                    "claude",
                ),
                (Platform::Codex, ".codex/config.toml", "codex", "codex"),
                (Platform::Grok, ".grok/config.toml", "grok", "grok"),
                (
                    Platform::Gemini,
                    ".gemini/antigravity-cli/settings.json",
                    "gemini",
                    "antigravity",
                ),
                (
                    Platform::OpenCode,
                    ".config/opencode/opencode.json",
                    "opencode",
                    "opencode",
                ),
            ] {
                if platform.is_some_and(|platform| platform != id) {
                    continue;
                }
                let configuration = handle
                    .block_on(io.metadata(config, cancel.clone()))
                    .map_err(|_| InsightsError::Remote)?
                    .is_some();
                let session_sources = statuses
                    .as_ref()
                    .and_then(|statuses| statuses.iter().find(|s| s.agent.as_str() == agent))
                    .filter(|s| s.error_category.is_none())
                    .map(|s| s.source_count);
                platforms.push(PlatformSummary {
                    platform: id,
                    configuration,
                    cli: cli.iter().any(|cli| cli.name == tool && cli.installed),
                    session_sources,
                });
            }
            io.check_authority().map_err(|_| InsightsError::Remote)?;
            let usage = requests
                .scoped(platform)
                .remote_usage(&io, cancel.clone())
                .and_then(|(requests, _snapshot)| requests.read_workbench(days));
            io.check_authority().map_err(|_| InsightsError::Remote)?;
            Ok(Arc::new(Overview { platforms, usage }))
        })
    }
    pub(super) fn remote_cache(&self) -> Result<PathBuf, InsightsError> {
        match &self.services.source {
            super::super::ConfigSource::Local => dirs::data_local_dir()
                .map(|root| root.join("ccr/desktop-gpui/session-cache-v1"))
                .ok_or(InsightsError::Remote),
            super::super::ConfigSource::Fixture { registry, .. } => registry
                .parent()
                .map(|root| root.join("session-cache-v1"))
                .ok_or(InsightsError::Remote),
            _ => Err(InsightsError::Remote),
        }
    }
    pub(super) fn capture_remote(
        &self,
        io: Result<EnvironmentIo, Error>,
        cancel: CancellationToken,
        refresh: bool,
    ) -> Result<Capture, InsightsError> {
        let io = io.map_err(|_| InsightsError::Remote)?;
        io.check_authority().map_err(|_| InsightsError::Remote)?;
        // 捕获之间串行；已发布快照的锁不跨越网络、磁盘或旧快照的销毁。
        let _capture = self
            .remote_capture
            .lock()
            .map_err(|_| InsightsError::Remote)?;
        io.check_authority().map_err(|_| InsightsError::Remote)?;
        if !refresh && let Some(snapshot) = self.snapshot_at_admission(io.environment())? {
            return Ok((snapshot, None));
        }
        // 新快照通过权限检查前保留可用旧快照，读取时仍须重验授权。
        let handle = tokio::runtime::Handle::try_current().map_err(|_| InsightsError::Remote)?;
        let snapshot = handle
            .block_on(sessions::remote::SessionSnapshot::capture(
                io,
                &self.remote_cache()?,
                cancel.clone(),
            ))
            .map_err(|_| InsightsError::Remote)?;
        // 只在捕获结束后等待交付，等锁期间连接和取消状态仍可能改变。
        let publication = self.remote_index.writer();
        snapshot
            .io()
            .check_authority()
            .map_err(|_| InsightsError::Remote)?;
        if cancel.is_cancelled() || self.environment() != *snapshot.io().environment() {
            return Err(InsightsError::Remote);
        }
        if refresh && !indexed(&snapshot.report) {
            // 不能只比主机名：重连后的旧快照没有当前连接的读取权限。
            let previous = self
                .remote
                .lock()
                .map_err(|_| InsightsError::Remote)?
                .clone();
            if let Some(previous) = previous
                && previous.report.total.upserted > 0
                && previous.io().environment() == snapshot.io().environment()
                && previous.io().check_authority().is_ok()
            {
                // 失败快照销毁前固定同轮的根目录读数，不从保留的旧数据推断安装状态。
                let readings = index::provider_readings(&snapshot.registry, Some(&snapshot.report));
                return Ok((previous, Some((snapshot.report, readings))));
            }
        }
        let snapshot = Arc::new(snapshot);
        let previous = self
            .remote
            .lock()
            .map_err(|_| InsightsError::Remote)?
            .replace(snapshot.clone());
        drop(publication);
        drop(previous);
        Ok((snapshot, None))
    }

    // 只隔离阻塞队列，保留同一个会话索引、连接、快照与操作所有者。
    #[cfg(test)]
    pub(crate) fn fixture_on_executor(&self, executor: ccr_app::runtime::RuntimeHandle) -> Self {
        let mut requests = self.clone();
        requests.services.executor = executor;
        requests
    }

    #[cfg(test)]
    pub(crate) fn during_snapshot_publication<T>(&self, submit: impl FnOnce() -> T) -> T {
        let _publishing = self
            .remote
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        submit()
    }

    pub(super) fn admitted_snapshot(
        &self,
        environment: &ccr_app::runtime::EnvironmentId,
    ) -> Result<Arc<sessions::remote::SessionSnapshot>, InsightsError> {
        self.snapshot_at_admission(environment)?
            .ok_or(InsightsError::Remote)
    }

    pub(super) fn snapshot_at_admission(
        &self,
        environment: &ccr_app::runtime::EnvironmentId,
    ) -> Result<Option<Arc<sessions::remote::SessionSnapshot>>, InsightsError> {
        let Some(snapshot) = self
            .remote
            .try_lock()
            .map_err(|_| InsightsError::Remote)?
            .clone()
        else {
            return Ok(None);
        };
        if snapshot.io().environment() != environment || self.environment() != *environment {
            return Err(InsightsError::Remote);
        }
        snapshot
            .io()
            .check_authority()
            .map_err(|_| InsightsError::Remote)?;
        Ok(Some(snapshot))
    }
    pub(super) fn read_remote(
        &self,
        io: Result<EnvironmentIo, Error>,
        query: InsightsQuery,
        cancel: CancellationToken,
    ) -> Result<InsightsSnapshot, InsightsError> {
        if !query.is_session() {
            let io = io.map_err(|_| InsightsError::Remote)?;
            let (requests, _snapshot) = self.remote_usage(&io, cancel.clone())?;
            let result = match query {
                InsightsQuery::Home {
                    as_of,
                    generated_at,
                } => {
                    if self.services.platform_scope.is_some() {
                        return Err(InsightsError::Unsupported);
                    }
                    let paths = requests.paths.as_ref().ok_or(InsightsError::Remote)?;
                    let dashboard =
                        ccr_usage::open_dashboard(AppPaths::from_root(&paths.usage_root))?;
                    let projected = dashboard.insights(
                        &QueryFilter {
                            timezone: self.report_clock().timezone,
                            ..Default::default()
                        },
                        as_of,
                    )?;
                    Ok(InsightsSnapshot::Home(merge_home_insights(
                        projected,
                        InsightsSessionCounts::default(),
                        generated_at,
                    )))
                }
                query => requests.read(query),
            };
            io.check_authority().map_err(|_| InsightsError::Remote)?;
            if cancel.is_cancelled() {
                return Err(InsightsError::Remote);
            }
            return result;
        }
        let (snapshot, _) = self.capture_remote(io, cancel.clone(), false)?;
        let result = self.read_remote_session(&snapshot, query)?;
        snapshot
            .io()
            .check_authority()
            .map_err(|_| InsightsError::Remote)?;
        if cancel.is_cancelled() || self.environment() != *snapshot.io().environment() {
            return Err(InsightsError::Remote);
        }
        Ok(result)
    }

    pub(crate) fn clear_remote_index(&mut self) {
        self.session_feedback_scope = Arc::new(());
        self.remote_index = Default::default();
        self.remote_capture = Default::default();
        self.remote = Default::default();
    }

    /// Page navigation may reuse a reviewed remote snapshot but must never create one.
    pub(crate) fn load_for_view(
        &self,
        key: RequestKey,
        query: InsightsQuery,
    ) -> Result<TaskSubscription<Arc<InsightsSnapshot>, InsightsError>, AdmissionError> {
        if !matches!(key.environment, ccr_app::runtime::EnvironmentId::Ssh(_))
            || !query.is_session()
        {
            return self.load(key, query);
        }
        let admitted = self.admitted_snapshot(&key.environment);
        self.load_admitted_session(key, query, admitted)
    }

    pub(super) fn load_admitted_session(
        &self,
        key: RequestKey,
        query: InsightsQuery,
        admitted: Result<Arc<sessions::remote::SessionSnapshot>, InsightsError>,
    ) -> Result<TaskSubscription<Arc<InsightsSnapshot>, InsightsError>, AdmissionError> {
        let requests = self.clone();
        let environment = key.environment.clone();
        self.services.executor.read(key, move |cancel, _| {
            let snapshot = admitted?;
            if requests.environment() != environment || cancel.is_cancelled() {
                return Err(InsightsError::Remote);
            }
            snapshot
                .io()
                .check_authority()
                .map_err(|_| InsightsError::Remote)?;
            let result = requests.read_remote_session(&snapshot, query)?;
            snapshot
                .io()
                .check_authority()
                .map_err(|_| InsightsError::Remote)?;
            if cancel.is_cancelled() || requests.environment() != environment {
                return Err(InsightsError::Remote);
            }
            Ok(Arc::new(result))
        })
    }

    fn read_remote_session(
        &self,
        snapshot: &Arc<sessions::remote::SessionSnapshot>,
        query: InsightsQuery,
    ) -> Result<InsightsSnapshot, InsightsError> {
        let (query, opened) = query.split_opened();
        match query {
            InsightsQuery::Sessions(request) => {
                if let Some(platform) = self.services.platform_scope {
                    let expected = match platform {
                        ccr_app::runtime::Platform::Claude => {
                            ccr_store::sessions::AgentSessionAgentId::Claude
                        }
                        ccr_app::runtime::Platform::Codex => {
                            ccr_store::sessions::AgentSessionAgentId::Codex
                        }
                        _ => return Err(InsightsError::Unsupported),
                    };
                    if request.agents.as_deref() != Some(&[expected]) {
                        return Err(InsightsError::Unsupported);
                    }
                }
                let page =
                    sessions::list_sessions_with_opened(&snapshot.pool, request, opened.as_deref())
                        .map_err(InsightsError::Session)?;
                let state = self.index_snapshot();
                Ok(InsightsSnapshot::Sessions {
                    page,
                    statuses: state.remote_readings(snapshot),
                    archive_present: true,
                    index: None,
                    // 可读性取自准入时的数据快照；失败报告不抹去旧行，也不能证明空库已索引。
                    indexed: indexed(&snapshot.report),
                })
            }
            InsightsQuery::Detail { archive_id, before } => {
                let stored = self.detail_source(&snapshot.pool, &archive_id)?;
                snapshot
                    .read_detail(&stored, before)
                    .map(InsightsSnapshot::Detail)
                    .map_err(|_| InsightsError::Remote)
            }
            _ => Err(InsightsError::Remote),
        }
    }

    pub(super) fn remote_usage(
        &self,
        io: &EnvironmentIo,
        cancel: CancellationToken,
    ) -> Result<(Self, ccr_app::usage::import::remote::Snapshot), InsightsError> {
        let handle = tokio::runtime::Handle::try_current().map_err(|_| InsightsError::Remote)?;
        let snapshot = handle
            .block_on(ccr_app::usage::import::remote::Snapshot::capture(
                io,
                &self.remote_cache()?.join("usage"),
                cancel,
            ))
            .map_err(|error| match error {
                ccr_app::usage::import::error::LlmusageAdapterError::DbMissing(_) => {
                    InsightsError::Missing
                }
                ccr_app::usage::import::error::LlmusageAdapterError::SchemaUnsupported {
                    ..
                }
                | ccr_app::usage::import::error::LlmusageAdapterError::FeatureUnavailable {
                    ..
                } => InsightsError::Unsupported,
                _ => InsightsError::RemoteSnapshot,
            })?;
        let root = snapshot.paths().root_dir;
        let mut requests = self.clone();
        // 远端报告的归档/Observer不可借用本机路径；无会话索引保持 unknown。
        requests.paths = Some(InsightsPaths {
            usage_root: root.clone(),
            archive_db: root.join("unavailable-archive.db"),
            provider_home: root,
        });
        requests.archive = Default::default();
        Ok((requests, snapshot))
    }
}
