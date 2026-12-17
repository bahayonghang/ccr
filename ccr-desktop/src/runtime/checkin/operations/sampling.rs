//! The app timer and explicit refresh share the same admitted job and account checks.
use super::*;
use ccr_app::runtime::TaskEvent;
use ccr_checkin::balance_policy::{Plan, ScheduleEdit};

impl CheckinData {
    pub fn sampling_rows(&self) -> impl Iterator<Item = &CheckinAccountRow> {
        self.accounts.iter().filter(|a| {
            a.enabled
                && self.providers.iter().any(|p| {
                    p.id == a.provider_id
                        && p.enabled
                        && p.target.available()
                        && p.target.capabilities.balance.available()
                })
        })
    }

    pub fn balance_schedule(&self, hours: Option<u16>) -> Option<ScheduleEdit> {
        let rows = if hours.is_some() {
            self.sampling_rows()
                .map(|row| (row.id.clone(), row.version.identity.clone()))
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        if rows.len() > MAX_JOB_TARGETS {
            return None;
        }
        self.balance_plan.change(hours, rows)
    }
}

pub(super) fn check_plan(
    storage: &Storage,
    plan: Option<&Plan>,
    target: &JobTarget,
) -> Result<(), OperationError> {
    if let Some(plan) = plan {
        let current = storage
            .db
            .with_connection(|db| Ok(Plan::read(db)?))
            .map_err(|_| OperationError::Storage)?;
        if current != *plan || !plan.allows(&target.identity) {
            return Err(OperationError::TargetsChanged);
        }
    }
    Ok(())
}

#[derive(Clone)]
enum Wake {
    Wait(Option<Duration>),
    Empty(Plan),
    Refresh(AccountJob),
}

impl Services {
    /// Unmarked fixtures and benchmark sources never start a network timer.
    pub fn balance_timer_available(&self) -> bool {
        #[cfg(any(test, feature = "native-checkin-fixture"))]
        if self.source.is_fixture() {
            return self.checkin_operations.loopback_fixture;
        }
        !cfg!(test) && matches!(self.source, ConfigSource::Local)
    }

    pub fn observe_balance_plan(&self) -> watch::Receiver<()> {
        self.checkin_operations.plan_changes.subscribe()
    }

    /// Resolve a single wake-up on the worker, without touching storage in render.
    pub async fn balance_tick(&self, key: RequestKey) -> Result<Option<Duration>, OperationError> {
        let operation = match self.balance_wake(key.clone()).await? {
            Wake::Wait(delay) => return Ok(delay),
            Wake::Empty(plan) => Operation::AdvanceBalancePlan(plan),
            Wake::Refresh(job) => Operation::Job(job),
        };
        let mut changes = self.observe_checkin();
        self.start_checkin(key.clone(), operation)?;
        // 排队成功并不表示锁内已认领周期。失败应交给计时器重试，不得直接等整个周期。
        while changes.borrow_and_update().busy {
            changes
                .changed()
                .await
                .map_err(|_| OperationError::Interrupted)?;
        }
        if let Some(Err(error)) = changes.borrow().result {
            return Err(error);
        }
        // 以实际落库时间计算下一次唤醒，避免慢请求导致周期不断后移。
        match self.balance_wake(key).await? {
            Wake::Wait(delay) => Ok(delay),
            _ => Ok(Some(Duration::ZERO)),
        }
    }

    async fn balance_wake(&self, key: RequestKey) -> Result<Wake, OperationError> {
        let now = self.checkin_operations.balance_now();
        let source = self.source.clone();
        let mut read = self
            .executor
            .read(key, move |_, _| {
                let Some(path) = database_path(&source)? else {
                    return Ok::<_, OperationError>(Wake::Wait(None));
                };
                let conn = open_reader(&path)?;
                let plan = Plan::read(&conn).map_err(|_| OperationError::Storage)?;
                let Some(due) = plan.due() else {
                    return Ok(Wake::Wait(None));
                };
                if due > now {
                    return Ok(Wake::Wait((due - now).to_std().ok()));
                }
                let CheckinSnapshot::Accounts(data) =
                    read_connection(&conn, now.with_timezone(&chrono::Local))?
                else {
                    return Ok(Wake::Wait(None));
                };
                if data.balance_plan != plan {
                    return Err(OperationError::TargetsChanged);
                }
                let eligible = data
                    .sampling_rows()
                    .filter(|a| plan.allows(&a.version.identity))
                    .map(|a| a.id.clone())
                    .collect::<std::collections::BTreeSet<_>>();
                if eligible.is_empty() {
                    return Ok(Wake::Empty(plan));
                }
                let mut job =
                    AccountJob::prepare(&data, JobAction::Balance, JobScope::Selected(eligible))?;
                job.periodic = Some(plan);
                Ok(Wake::Refresh(job))
            })
            .map_err(|_| OperationError::Interrupted)?;
        while let Some(event) = read.next().await {
            if let TaskEvent::Terminal(result) = event {
                match result.as_ref() {
                    Completion::Success(wake) => return Ok(wake.clone()),
                    Completion::Failed(error) | Completion::CleanupFailed(error) => {
                        return Err(*error);
                    }
                    _ => break,
                }
            }
        }
        Err(OperationError::Interrupted)
    }
}
