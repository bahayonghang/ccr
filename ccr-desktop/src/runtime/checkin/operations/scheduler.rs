//! The owner outlives page navigation. Only a due, admitted batch opens a writer.
use super::*;
use ccr_app::runtime::TaskEvent;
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
        Self::scheduled_batch(data, trigger, &HashMap::new())
    }

    fn scheduled_batch(
        data: &CheckinData,
        trigger: Trigger,
        dispatched: &HashMap<String, Permit>,
    ) -> Result<Option<Self>, OperationError> {
        let plan = data.schedule.as_ref().ok_or(OperationError::Storage)?;
        // 记录写入失败不能变成无限次预查。业务日、策略、账户身份或临时失败证据变化才重新授权。
        let max = if trigger == Trigger::Due {
            MAX_JOB_TARGETS
        } else {
            usize::MAX
        };
        let permits: BTreeMap<_, _> = data
            .accounts
            .iter()
            .filter_map(|a| {
                plan.permit(&a.id, trigger)
                    .filter(|p| dispatched.get(&a.id) != Some(p))
                    .map(|permit| (a.id.clone(), permit))
            })
            .take(max)
            .collect();
        if permits.is_empty() {
            return Ok(None);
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

enum Wake {
    Sleep(Option<Duration>),
    Dispatch(AccountJob),
}

impl Services {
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
            && let Some(report) = state.background_job.as_ref().or(state.last_job.as_ref())
            && report.scheduled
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
        let now = Local::now();
        #[cfg(test)]
        let now = self.checkin_at.unwrap_or(now);
        let CheckinSnapshot::Accounts(data) = read_source_at(&self.source, now)? else {
            return Ok(Wake::Sleep(None));
        };
        let plan = data.schedule.as_ref().ok_or(OperationError::Storage)?;
        if !plan.book.global().enabled {
            return Ok(Wake::Sleep(None));
        }
        let mut dispatched = self
            .checkin_operations
            .dispatched
            .lock()
            .map_err(|_| OperationError::Storage)?;
        dispatched.retain(|id, old| plan.permit(id, Trigger::Due).as_ref() == Some(old));
        if let Some(job) = AccountJob::scheduled_batch(&data, Trigger::Due, &dispatched)? {
            return Ok(Wake::Dispatch(job));
        }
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
            .filter(|a| !dispatched.contains_key(&a.id))
            .filter_map(|a| plan.slot(&a.id).ok())
            .fold(tomorrow.to_utc(), std::cmp::min);
        Ok(Wake::Sleep((next - now.to_utc()).to_std().ok()))
    }

    fn dispatch_due(&self, cancel: CancellationToken) -> Result<Option<Duration>, OperationError> {
        let mut job = match self.wake()? {
            Wake::Sleep(delay) => return Ok(delay),
            Wake::Dispatch(job) => job,
        };
        let owner = &self.checkin_operations;
        {
            let mut state = owner.state.lock().map_err(|_| OperationError::Storage)?;
            if state.busy {
                return Err(OperationError::Busy);
            }
            if state.schedule_paused {
                return Ok(None);
            }
            if cancel.is_cancelled() {
                return Err(OperationError::Interrupted);
            }
            state.busy = true;
            state.background = true;
        }
        let mut pending = Pending {
            owner: owner.clone(),
            finished: false,
        };
        job.stop = cancel;
        #[cfg(test)]
        if let Some(d) = job.schedule.as_mut() {
            d.clock = self.checkin_at;
        }
        let (result, _) = owner.run_operation(&self.source, Operation::Job(job));
        owner.finish(result, None);
        pending.finished = true;
        result?;
        match self.wake()? {
            Wake::Sleep(delay) => Ok(delay),
            Wake::Dispatch(_) => Ok(Some(Duration::ZERO)),
        }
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
        let services = self.clone();
        let mut task = self
            .executor
            .job(key, move |cancel, _| match services.dispatch_due(cancel) {
                Ok(wait) => Completion::Success(wait),
                Err(error) => Completion::Failed(error),
            })
            .map_err(|_| OperationError::Interrupted)?;
        while let Some(event) = task.next().await {
            if let TaskEvent::Terminal(result) = event {
                return match result.as_ref() {
                    Completion::Success(wait) => Ok(*wait),
                    Completion::Failed(err) => Err(*err),
                    _ => Err(OperationError::Interrupted),
                };
            }
        }
        Err(OperationError::Interrupted)
    }
}
