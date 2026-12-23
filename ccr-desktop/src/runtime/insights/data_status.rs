//! How current the local usage data is.
//!
//! 独立于概览报告的后台读数：任何表面都能单独读取，判断规则只在这里写一次。
use super::{InsightsError, InsightsRequests};
use ccr_app::{
    environments::EnvironmentPolicy,
    runtime::{AdmissionError, RequestKey, TaskSubscription},
    usage::report_clock::ReportClock,
};
use ccr_usage::{AppPaths, ReportTimezone, SyncRunState, UsageError, UsageSyncStatus};
use chrono::DateTime;

/// The local usage database, as far as its import records can tell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UsageDataStatus {
    /// No usage database exists yet.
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
                    let local = match clock.timezone {
                        ReportTimezone::Utc => instant.naive_utc(),
                        ReportTimezone::Local => {
                            instant.with_timezone(&chrono::Local).naive_local()
                        }
                    };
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

impl InsightsRequests {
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
        let status = match ccr_usage::open_dashboard(AppPaths::from_root(paths.usage_root.clone()))
            .and_then(|dashboard| dashboard.usage_sync_status(clock.as_of))
        {
            Ok(status) => status,
            Err(UsageError::DbMissing(_)) => return Ok(UsageDataStatus::Missing),
            Err(_) => return Ok(UsageDataStatus::Unreadable),
        };
        let mut reading = UsageSyncReading::at(&status, clock);
        // 本应用启动的导入先排队、等锁，之后 llmusage 才写运行记录；这段时间同样是正在同步。
        if self.local_import_active() {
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
