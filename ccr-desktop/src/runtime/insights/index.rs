//! App-owned archive runner with a replayable terminal state for returning views.
use super::{InsightsError, InsightsRequests, RefreshStatus};
use ccr_app::{
    runtime::{AdmissionError, Completion, EnvironmentId, RequestKey, TaskSubscription},
    sessions::{
        refresh::{RefreshIssue, RefreshReport, refresh_archive_with_registry},
        remote::SessionSnapshot,
    },
};
use ccr_store::sessions::{
    AgentSessionProviderRegistry, AgentSessionProviderStatus, ProviderAvailability,
};
use chrono::{DateTime, Utc};
use std::sync::{Arc, Weak};
use tokio::sync::watch;

#[derive(Clone)]
struct RemotePublication {
    data: Weak<SessionSnapshot>,
    readings: Arc<[AgentSessionProviderStatus]>,
}

#[derive(Clone)]
pub(crate) struct Snapshot {
    pub status: RefreshStatus,
    pub last_success: Option<DateTime<Utc>>,
    // 即使观察者合并了 Finished → Running，也要重读已经提交的那次结果。
    pub committed: u64,
    pub attempt: u64,
    // 本地索引或 SSH 捕获失败且无新报告时，重试期间旧报告仍可读，但不能重新授权。
    retrying_failed_index: bool,
    // 新任务启动或失败不丢弃上次已提交的来源读数和失败标记。
    report: Option<Arc<RefreshReport>>,
    // 不延长远程快照生命周期。重连即使主机标识相同，也不得沿用原连接的成功时间。
    remote: Option<RemotePublication>,
}

impl Snapshot {
    fn commit_report(&mut self, report: Arc<RefreshReport>) {
        // 排队序号不代表事务提交顺序，归档操作也能提交新版本。
        self.committed = (self.committed + 1).max(self.attempt);
        self.retrying_failed_index = false;
        if report.total.errors == 0 {
            // 本机沿用已写入归档的时间，重启前后显示一致；SSH 快照只记在进程内。
            self.last_success = Some(report.completed_at.unwrap_or_else(Utc::now));
        }
        self.report = Some(report);
    }

    pub(super) fn matches_publication(&self, snapshot: &Arc<SessionSnapshot>) -> bool {
        // 首次直接读取可以先于显式刷新；已有报告则必须属于同一份数据。
        self.remote
            .as_ref()
            .is_none_or(|remote| std::ptr::eq(remote.data.as_ptr(), Arc::as_ptr(snapshot)))
    }

    pub(super) fn remote_readings(
        &self,
        snapshot: &Arc<SessionSnapshot>,
    ) -> Vec<AgentSessionProviderStatus> {
        if let Some(remote) = &self.remote
            && self.matches_publication(snapshot)
        {
            return remote.readings.to_vec();
        }
        provider_readings(&snapshot.registry, Some(&snapshot.report))
    }

    pub(crate) fn remote_failed(&self) -> bool {
        self.remote.is_some()
            && self
                .report
                .as_ref()
                .is_some_and(|r| !super::remote::indexed(r))
    }

    fn failed_without_report(&self) -> bool {
        matches!(
            self.status,
            RefreshStatus::Failed(..) | RefreshStatus::Interrupted(_)
        )
    }

    pub(crate) fn codex_verified(&self, id: &str) -> bool {
        !self.remote_failed()
            && !self.failed_without_report()
            && !self.retrying_failed_index
            && self
                .report
                .as_ref()
                .is_none_or(|report| report.codex_verified(id))
    }

    fn stale(&self, environment: &EnvironmentId) -> bool {
        self.remote.as_ref().is_some_and(|remote| {
            remote.data.upgrade().is_none_or(|snapshot| {
                snapshot.io().environment() != environment
                    || snapshot.io().check_authority().is_err()
            })
        })
    }
}

pub(crate) struct Owner(
    watch::Sender<Snapshot>,
    std::sync::Mutex<()>,
    watch::Sender<usize>,
);

impl Owner {
    // 同一归档的独立请求只共享在途写任务数及其变化，不发布视图反馈或伪造索引提交。
    pub(super) fn session_writers(&self) -> &watch::Sender<usize> {
        &self.2
    }

    pub(super) fn marker_committed(&self) {
        // 仅归档状态改变，不伪造扫描成功时间。
        self.0.send_modify(|state| state.committed += 1);
    }

    // 只在阻塞任务内串行化文件写入、归档事务及其版本发布，UI 准入和读取不取写锁。
    pub(super) fn writer(&self) -> std::sync::MutexGuard<'_, ()> {
        self.1
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Default for Owner {
    fn default() -> Self {
        Self(
            watch::channel(Snapshot {
                status: RefreshStatus::Idle,
                last_success: None,
                committed: 0,
                attempt: 0,
                retrying_failed_index: false,
                report: None,
                remote: None,
            })
            .0,
            std::sync::Mutex::new(()),
            watch::channel(0).0,
        )
    }
}

struct Run {
    owner: Arc<Owner>,
    id: u64,
}

impl Run {
    fn finish(&self, status: RefreshStatus, remote: Option<RemotePublication>) {
        self.owner.0.send_if_modified(|state| {
            if !matches!(state.status, RefreshStatus::Running(id) if id == self.id) {
                return false;
            }
            if let RefreshStatus::Finished(_, report) = &status {
                state.remote = remote;
                state.commit_report(report.clone());
            }
            state.status = status;
            true
        });
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        // 未获准、排队时取消或 worker 提前退出，均不能遗留正在索引的假象。
        self.finish(RefreshStatus::Interrupted(self.id), None);
    }
}

type RefreshTask = TaskSubscription<Arc<RefreshReport>, InsightsError>;

impl InsightsRequests {
    pub(super) fn index_owner(&self, environment: &EnvironmentId) -> &Arc<Owner> {
        if matches!(environment, EnvironmentId::Local(_)) {
            &self.services.session_index
        } else {
            &self.remote_index
        }
    }

    pub(crate) fn observe_index(&self) -> watch::Receiver<Snapshot> {
        self.index_owner(&self.environment()).0.subscribe()
    }

    pub(crate) fn index_snapshot(&self) -> Snapshot {
        let environment = self.environment();
        let mut snapshot = self.index_owner(&environment).0.borrow().clone();
        if snapshot.stale(&environment) {
            snapshot.last_success = None;
            snapshot.committed = 0;
            snapshot.report = None;
            if !matches!(snapshot.status, RefreshStatus::Running(_)) {
                snapshot.status = RefreshStatus::Idle;
            }
        }
        snapshot
    }

    pub fn refresh_status(&self) -> RefreshStatus {
        self.index_snapshot().status
    }

    /// Refresh only CCR summaries. Dropping the subscription leaves the runner attached to the app.
    pub fn refresh_archive(&self, key: RequestKey) -> Result<Option<RefreshTask>, AdmissionError> {
        self.try_refresh_archive(key, None)
    }

    pub(crate) fn try_refresh_archive(
        &self,
        key: RequestKey,
        expected: Option<u64>,
    ) -> Result<Option<RefreshTask>, AdmissionError> {
        let environment = self.environment();
        let local = match (&environment, &key.environment) {
            (EnvironmentId::Local(_), EnvironmentId::Local(_)) => true,
            (EnvironmentId::Ssh(active), EnvironmentId::Ssh(requested))
                if expected.is_none() && active == requested =>
            {
                false
            }
            _ => return Ok(None),
        };
        let owner = self.index_owner(&environment).clone();
        let mut id = 0;
        if !owner.0.send_if_modified(|state| {
            if matches!(state.status, RefreshStatus::Running(_))
                || expected.is_some_and(|n| n != state.attempt)
            {
                return false;
            }
            if state.stale(&environment) {
                state.remote = None;
                state.last_success = None;
                state.committed = 0;
                state.report = None;
            }
            state.attempt += 1;
            id = state.attempt;
            state.retrying_failed_index = state.failed_without_report();
            state.status = RefreshStatus::Running(id);
            true
        }) {
            return Ok(None);
        }
        let run = Run { owner, id };
        let requests = self.clone();
        let remote = (!local).then(|| self.services.remote_configuration_io(&key.environment));
        self.services
            .executor
            .job(key, move |cancel, _| {
                let _writer = local.then(|| requests.services.session_index.writer());
                let result = if let Some(remote) = remote {
                    requests
                        .capture_remote(remote, cancel, true)
                        .map(|(snapshot, failed)| {
                            let (report, readings) = failed.unwrap_or_else(|| {
                                let report = &snapshot.report;
                                (
                                    report.clone(),
                                    provider_readings(&snapshot.registry, Some(report)),
                                )
                            });
                            let publication = RemotePublication {
                                data: Arc::downgrade(&snapshot),
                                readings: readings.into(),
                            };
                            (Arc::new(report), Some(publication))
                        })
                } else {
                    requests
                        .refresh_local()
                        .map(|report| (Arc::new(report), None))
                };
                // SSH 的网络捕获不占交付锁，只有报告发布和交付互斥。
                let _publication = (!local).then(|| requests.remote_index.writer());
                match result {
                    Ok((report, authority)) => {
                        run.finish(RefreshStatus::Finished(id, report.clone()), authority);
                        Completion::Success(report)
                    }
                    Err(error) => {
                        run.finish(RefreshStatus::Failed(id, error), None);
                        Completion::Failed(error)
                    }
                }
            })
            .map(Some)
    }

    pub(super) fn local_provider_readings(
        &self,
        registry: &AgentSessionProviderRegistry,
    ) -> Vec<AgentSessionProviderStatus> {
        let report = self.services.session_index.0.borrow().report.clone();
        provider_readings(registry, report.as_deref())
    }

    // 克隆及恢复已经持有本地写锁；复用原本的一次扫描，不排入第二个刷新任务。
    pub(super) fn refresh_after_operation(&self) -> bool {
        let result = self.refresh_local().map(Arc::new);
        let complete = result.as_ref().is_ok_and(|report| report.total.errors == 0);
        self.services.session_index.0.send_modify(|state| {
            state.attempt += 1;
            let status = match result {
                Ok(report) => {
                    state.commit_report(report.clone());
                    RefreshStatus::Finished(state.attempt, report)
                }
                Err(error) => {
                    // 等锁的后台任务已经准入，不能等下次准入才撤销旧报告的授权。
                    state.retrying_failed_index = true;
                    RefreshStatus::Failed(state.attempt, error)
                }
            };
            // 已准入的后台任务仍在等写锁，保留其单飞资格与后续终态。
            if !matches!(state.status, RefreshStatus::Running(_)) {
                state.status = status;
            }
        });
        complete
    }

    fn refresh_local(&self) -> Result<RefreshReport, InsightsError> {
        let paths = self.paths.as_ref().ok_or(InsightsError::Unconfigured)?;
        let pool = self.archive_pool(paths)?;
        let registry = AgentSessionProviderRegistry::new(paths.provider_home.clone())
            .without_environment_overrides();
        refresh_archive_with_registry(&pool, &registry).map_err(|_| InsightsError::Archive)
    }
}

// 列表只复用索引任务的发现结果。首次索引前只能判断根目录是否存在，不能编造零来源。
pub(super) fn provider_readings(
    registry: &AgentSessionProviderRegistry,
    report: Option<&RefreshReport>,
) -> Vec<AgentSessionProviderStatus> {
    AgentSessionProviderRegistry::definitions()
        .into_iter()
        .filter_map(|definition| {
            let agent = definition.agent;
            let reading = report.and_then(|r| r.providers.iter().find(|p| p.agent == agent));
            let count = reading.map_or(0, |p| p.counters.discovered as usize);
            let availability =
                if reading.is_some_and(|p| p.issues.contains(&RefreshIssue::Discovery)) {
                    ProviderAvailability::Error
                } else if count > 0 {
                    ProviderAvailability::Available
                } else {
                    match registry.has_provider_root(agent) {
                        Err(_) => ProviderAvailability::Error,
                        Ok(false) => ProviderAvailability::NotInstalled,
                        Ok(true) if reading.is_some() => ProviderAvailability::NoData,
                        Ok(true) => return None,
                    }
                };
            Some(AgentSessionProviderStatus {
                agent,
                availability,
                variants: definition
                    .variants
                    .iter()
                    .map(ToString::to_string)
                    .collect(),
                source_count: count,
                fidelity: None,
                error_category: (availability == ProviderAvailability::Error)
                    .then(|| "discovery_failed".into()),
            })
        })
        .collect()
}
