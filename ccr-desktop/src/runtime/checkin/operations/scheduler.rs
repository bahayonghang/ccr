//! The owner outlives page navigation. Only a due, admitted batch opens a writer.
use super::*;
use ccr_checkin::schedule::{Permit, Trigger};
use chrono::Local;
use std::collections::BTreeMap;
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub(super) struct Dispatch {
    pub(super) parallel: u8,
    pub(super) per_site: u8,
    pub(super) permits: BTreeMap<String, Permit>,
    #[cfg(test)]
    pub(super) clock: Option<chrono::DateTime<Local>>,
}

impl Dispatch {
    pub(super) fn record(
        mut self,
        report: &JobReport,
        history: &mut ccr_checkin::schedule::DispatchHistory,
    ) {
        let now = Local::now();
        #[cfg(test)]
        let now = self.clock.unwrap_or(now);
        for item in &report.items {
            let Some(permit) = self.permits.remove(&item.target.id) else {
                continue;
            };
            match item.skip_reason.as_deref() {
                Some("stopped" | "policy_changed" | "day_changed") => {}
                Some("in_progress") => history.remember(permit, Some(now.to_utc())),
                _ => history.remember(permit, None),
            }
        }
    }
    pub(super) fn refresh(&self, id: &str) -> bool {
        self.permits.get(id).is_some_and(Permit::refresh_balance)
    }
    pub(super) fn admit(
        &self,
        service: CheckinService,
        id: &str,
        stop: &CancellationToken,
    ) -> Result<CheckinService, OperationError> {
        let permit = self.permits.get(id).ok_or(OperationError::TargetsChanged)?;
        #[cfg(test)]
        let service = if let Some(now) = self.clock {
            service.with_fixture_day(move || now.to_utc(), None)
        } else {
            service
        };
        let stop = stop.clone();
        Ok(service.with_schedule(permit.clone(), move || !stop.is_cancelled()))
    }
}

impl AccountJob {
    pub fn scheduled(data: &CheckinData, trigger: Trigger) -> Result<Option<Self>, OperationError> {
        let plan = data.schedule.as_ref().ok_or(OperationError::Storage)?;
        let max = if trigger == Trigger::Due {
            MAX_JOB_TARGETS
        } else {
            MAX_JOB_TARGETS + 1
        };
        let permits: BTreeMap<_, _> = data
            .accounts
            .iter()
            .filter_map(|a| {
                plan.permit(&a.id, trigger)
                    .map(|permit| (a.id.clone(), permit))
            })
            .take(max)
            .collect();
        if permits.is_empty() {
            return Ok(None);
        }
        if permits.len() > MAX_JOB_TARGETS {
            return Err(OperationError::TooManyTargets);
        }
        let scope = JobScope::Selected(permits.keys().cloned().collect());
        let mut job = Self::prepare(data, JobAction::Checkin, scope)?;
        job.schedule = Some(Dispatch {
            parallel: plan.book.global().parallel,
            per_site: plan.book.global().per_site,
            permits,
            #[cfg(test)]
            clock: None,
        });
        Ok(Some(job))
    }
}

#[derive(Clone)]
enum Wake {
    Sleep(Option<Duration>),
    Dispatch(AccountJob),
}

impl Services {
    pub(in crate::runtime::checkin) fn checkin_snapshot(
        &self,
    ) -> Result<CheckinSnapshot, CheckinError> {
        // 防止读旧快照误清刚结束任务的未落库记录。锁不跨网络请求。
        let mut dispatched = self
            .checkin_operations
            .dispatched
            .lock()
            .map_err(|_| CheckinError::Storage)?;
        let previous = self.checkin_operation_state();
        let mut snapshot = read_source_at(&self.source, self.checkin_now())?;
        if let CheckinSnapshot::Accounts(data) = &mut snapshot
            && let Some(plan) = data.schedule.as_mut()
        {
            Arc::make_mut(plan).apply_history(&mut dispatched);
        }
        drop(dispatched);
        if !previous.busy && !previous.repaired.is_empty() {
            let owner = &self.checkin_operations;
            let mut state = owner.state.lock().map_err(|_| CheckinError::Storage)?;
            // 仅在读取期间无写入时清理。旧快照不能撤销刚保存的其他账户的修复。
            if !state.busy
                && state.foreground_revision == previous.foreground_revision
                && state.background_revision == previous.background_revision
            {
                let rows = match &snapshot {
                    CheckinSnapshot::Accounts(data) => data.accounts.as_slice(),
                    CheckinSnapshot::NoDatabase => &[],
                };
                let current: std::collections::HashSet<_> = rows
                    .iter()
                    .filter(|row| state.repaired(row, None).is_some())
                    .map(|row| &row.id)
                    .collect();
                if current.len() != state.repaired.len() {
                    state.repaired.retain(|id, _| current.contains(id));
                    owner.updates.send_replace(Arc::new(state.clone()));
                }
            }
        }
        Ok(snapshot)
    }

    pub fn checkin_timer_available(&self) -> bool {
        #[cfg(any(test, feature = "native-checkin-fixture"))]
        if self.source.is_fixture() {
            return self.checkin_operations.loopback_fixture && !self.source.is_benchmark();
        }
        matches!(self.source, ConfigSource::Local) && !cfg!(test)
    }

    pub fn observe_schedule(&self) -> watch::Receiver<()> {
        self.checkin_operations.schedule_changes.subscribe()
    }

    pub fn pause_checkins(&self, paused: bool) {
        let owner = &self.checkin_operations;
        let mut state = owner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.schedule_paused = paused;
        if paused
            && state.busy
            && let Some(report) = (if state.background {
                state.background_job.as_ref()
            } else {
                state.last_job.as_ref()
            })
            && report.scheduled
            && report.counts().completed < report.items.len()
        {
            report.stop();
        }
        owner.updates.send_replace(Arc::new(state.clone()));
        owner.schedule_changes.send_replace(());
    }

    fn wake(&self) -> Result<Wake, OperationError> {
        if self.checkin_operation_state().schedule_paused {
            return Ok(Wake::Sleep(None));
        }
        let CheckinSnapshot::Accounts(data) = self.checkin_snapshot()? else {
            return Ok(Wake::Sleep(None));
        };
        let plan = data.schedule.as_ref().ok_or(OperationError::Storage)?;
        if !plan.book.global().enabled {
            return Ok(Wake::Sleep(None));
        }
        if let Some(job) = AccountJob::scheduled(&data, Trigger::Due)? {
            return Ok(Wake::Dispatch(job));
        }
        let now = plan.now;
        // 即使全员已完成，也要在本地业务日切换后重新抽签。
        let tomorrow = now
            .date_naive()
            .succ_opt()
            .and_then(|day| {
                day.and_time(chrono::NaiveTime::MIN)
                    .and_local_timezone(Local)
                    .earliest()
            })
            .ok_or(OperationError::Invalid)?;
        let next = data
            .accounts
            .iter()
            .filter_map(|a| plan.slot(&a.id).ok())
            .chain(plan.recheck_at)
            .fold(tomorrow.to_utc(), std::cmp::min);
        Ok(Wake::Sleep((next - now.to_utc()).to_std().ok()))
    }

    async fn schedule_wake(&self, key: RequestKey) -> Result<Wake, OperationError> {
        let services = self.clone();
        let read = self
            .executor
            .read(key, move |_, _| services.wake())
            .map_err(|_| OperationError::Interrupted)?;
        sampling::terminal(read).await
    }

    /// Resolve one wakeup. A disabled schedule has no timer.
    pub async fn checkin_tick(&self, key: RequestKey) -> Result<Option<Duration>, OperationError> {
        if !self.checkin_timer_available()
            || EnvironmentPolicy::Independent
                .admit(&key.environment)
                .is_err()
        {
            return Err(OperationError::Unsupported);
        }
        let job = match self.schedule_wake(key.clone()).await? {
            Wake::Sleep(delay) => return Ok(delay),
            Wake::Dispatch(job) => job,
        };
        self.run_background_checkin(key.clone(), Operation::Job(job))
            .await?;
        match self.schedule_wake(key).await? {
            Wake::Sleep(delay) => Ok(delay),
            Wake::Dispatch(_) => Ok(Some(Duration::ZERO)),
        }
    }
}
