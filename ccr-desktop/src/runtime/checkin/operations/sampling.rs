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
                        && p.target.origin.is_some()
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
        let now = self.checkin_operations.balance_now();
        let source = self.source.clone();
        let mut read = self
            .executor
            .read(key.clone(), move |_, _| {
                let Some(path) = database_path(&source)? else {
                    return Ok::<_, OperationError>((None, None));
                };
                let conn = open_reader(&path)?;
                let plan = Plan::read(&conn).map_err(|_| OperationError::Storage)?;
                let Some(due) = plan.due() else {
                    return Ok((None, None));
                };
                if due > now {
                    return Ok(((due - now).to_std().ok(), None));
                }
                let CheckinSnapshot::Accounts(data) =
                    read_connection(&conn, now.with_timezone(&chrono::Local))?
                else {
                    return Ok((None, None));
                };
                if data.balance_plan != plan {
                    return Err(OperationError::TargetsChanged);
                }
                let eligible = data
                    .sampling_rows()
                    .filter(|a| plan.allows(&a.version.identity))
                    .map(|a| a.id.clone())
                    .collect::<std::collections::BTreeSet<_>>();
                let delay = Some(Duration::from_secs(u64::from(plan.hours()) * 3600));
                if eligible.is_empty() {
                    return Ok((delay, None));
                }
                let mut job =
                    AccountJob::prepare(&data, JobAction::Balance, JobScope::Selected(eligible))?;
                job.periodic = Some(plan);
                Ok((delay, Some(job)))
            })
            .map_err(|_| OperationError::Interrupted)?;
        while let Some(event) = read.next().await {
            if let TaskEvent::Terminal(result) = event {
                match result.as_ref() {
                    Completion::Success((delay, job)) => {
                        if let Some(job) = job {
                            self.start_checkin(key, Operation::Job(job.clone()))?;
                        }
                        return Ok(*delay);
                    }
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
