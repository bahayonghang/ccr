//! How current the local usage data and the local session archive are.
//!
//! 独立于概览报告的后台读数：任何表面都能单独读取，判断规则只在这里写一次。
use super::{InsightsError, InsightsRequests};
use ccr_app::{
    environments::EnvironmentPolicy,
    runtime::{AdmissionError, RequestKey, TaskSubscription},
    sessions::archive_index::ArchiveIndex,
    usage::report_clock::ReportClock,
};
use ccr_usage::{AppPaths, SyncRunState, UsageError, UsageSyncStatus};
use chrono::{DateTime, Utc};

/// The local usage database, as far as its import records can tell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UsageDataStatus {
    /// No usage database exists yet, and this app is not importing one.
    Missing,
    /// The database exists, but its import records cannot be read.
    Unreadable,
    Known(UsageSyncReading),
}

/// Finish time of the last successful import, in the report timezone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LastSuccess {
    NotRecorded,
    /// Recorded, but not as a time this app can parse.
    UnknownTime,
    /// `MM-DD HH:mm`.
    At(String),
}

/// Import records evaluated against one report clock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsageSyncReading {
    pub last_success: LastSuccess,
    /// The last success precedes the report date, or no success is known.
    pub stale: bool,
    /// `None` when no import is recorded, or this llmusage version cannot tell.
    pub latest: Option<SyncRunState>,
}

impl UsageSyncReading {
    /// Evaluate stored import records against one report clock.
    pub fn at(status: &UsageSyncStatus, clock: ReportClock) -> Self {
        let (last_success, stale) = match status.last_success_at.as_deref() {
            None => (LastSuccess::NotRecorded, true),
            Some(raw) => match DateTime::parse_from_rfc3339(raw) {
                Err(_) => (LastSuccess::UnknownTime, true),
                Ok(instant) => {
                    let local = clock.local_time(instant.with_timezone(&Utc));
                    (
                        LastSuccess::At(local.format("%m-%d %H:%M").to_string()),
                        local.date() < clock.date(),
                    )
                }
            },
        };
        Self {
            last_success,
            stale,
            latest: status.latest,
        }
    }

    pub fn syncing(&self) -> bool {
        self.latest == Some(SyncRunState::Running)
    }

    /// The latest import did not complete: interrupted, failed or aborted.
    pub fn abnormal(&self) -> bool {
        matches!(
            self.latest,
            Some(SyncRunState::Interrupted | SyncRunState::Failed | SyncRunState::Aborted)
        )
    }

    /// Whether a new import would help. An import in progress always wins.
    pub fn needs_sync(&self) -> bool {
        !self.syncing() && (self.stale || self.abnormal())
    }
}

/// The local session archive. Its age depends on the selected report range, so readers
/// judge it through [`ArchiveIndex::coverage`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionArchiveStatus {
    /// The archive exists, but cannot be read.
    Unreadable,
    /// A missing archive is `ArchiveIndex::Unindexed`.
    Known(ArchiveIndex),
}

impl InsightsRequests {
    /// Read the saved index state of the local session archive in the background.
    /// It never creates, migrates or indexes the archive. SSH environments are refused.
    pub fn load_session_archive_status(
        &self,
        key: RequestKey,
    ) -> Result<TaskSubscription<SessionArchiveStatus, InsightsError>, AdmissionError> {
        let requests = self.clone();
        self.services.executor.read(key.clone(), move |_, _| {
            if EnvironmentPolicy::LocalOnly
                .admit(&key.environment)
                .is_err()
            {
                return Err(InsightsError::LocalOnly);
            }
            let paths = requests.paths.as_ref().ok_or(InsightsError::Unconfigured)?;
            Ok(requests
                .local_archive_index(paths)
                .map_or(SessionArchiveStatus::Unreadable, |(index, _)| {
                    SessionArchiveStatus::Known(index)
                }))
        })
    }

    /// Read the local usage data status in the background, independently of any
    /// report. SSH environments have no local status and are refused.
    pub fn load_usage_status(
        &self,
        key: RequestKey,
    ) -> Result<TaskSubscription<UsageDataStatus, InsightsError>, AdmissionError> {
        let requests = self.clone();
        self.services.executor.read(key.clone(), move |_, _| {
            if EnvironmentPolicy::LocalOnly
                .admit(&key.environment)
                .is_err()
            {
                return Err(InsightsError::LocalOnly);
            }
            requests.read_usage_status()
        })
    }

    pub(crate) fn read_usage_status(&self) -> Result<UsageDataStatus, InsightsError> {
        let paths = self.paths.as_ref().ok_or(InsightsError::Unconfigured)?;
        let clock = self.report_clock();
        let importing = self.local_import_active();
        let status = match ccr_usage::open_dashboard(AppPaths::from_root(paths.usage_root.clone()))
            .and_then(|dashboard| dashboard.usage_sync_status(clock.as_of))
        {
            Ok(status) => status,
            // 首次导入由 llmusage 自己建库：库还没出现也是正在同步，不是没有安装。
            Err(UsageError::DbMissing(_)) if importing => UsageSyncStatus {
                last_success_at: None,
                latest: None,
            },
            Err(UsageError::DbMissing(_)) => return Ok(UsageDataStatus::Missing),
            Err(_) => return Ok(UsageDataStatus::Unreadable),
        };
        let mut reading = UsageSyncReading::at(&status, clock);
        // 本应用启动的导入先排队、等锁，之后 llmusage 才写运行记录；这段时间同样是正在同步。
        if importing {
            reading.latest = Some(SyncRunState::Running);
        }
        Ok(UsageDataStatus::Known(reading))
    }

    fn local_import_active(&self) -> bool {
        let import = self.import_snapshot();
        import.status.active()
            && import
                .environment
                .as_ref()
                .is_some_and(|environment| EnvironmentPolicy::LocalOnly.admit(environment).is_ok())
    }
}

#[cfg(test)]
mod tests;
