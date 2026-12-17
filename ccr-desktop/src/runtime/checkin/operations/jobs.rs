//! Confirm stable identities against the saved account projection before dispatch.
use super::*;
use ccr_checkin::record_manager::{AccountDay, Recovery};
use ccr_checkin::services::checkin_service::BalanceIdentity;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobAction {
    Checkin,
    Balance,
}

#[derive(Clone, Debug)]
pub enum JobScope {
    AllEnabled,
    Selected(BTreeSet<String>),
    Single(String),
    Recover {
        id: String,
        identity: AccountIdentity,
        attempt: Recovery,
        verified_until: Option<std::time::Instant>,
    },
}

pub const MAX_JOB_TARGETS: usize = 1000;

impl JobScope {
    fn eligible_rows<'a>(
        &self,
        action: JobAction,
        rows: &'a [CheckinAccountRow],
    ) -> Result<Vec<&'a CheckinAccountRow>, OperationError> {
        let mut selected = 0;
        let mut eligible = Vec::new();
        for row in rows {
            let included = match self {
                Self::AllEnabled => row.enabled,
                Self::Selected(ids) => ids.contains(&row.id),
                Self::Single(id) => id == &row.id,
                Self::Recover {
                    id,
                    identity,
                    attempt,
                    verified_until,
                } => {
                    if id != &row.id {
                        continue;
                    }
                    if action != JobAction::Checkin
                        || identity != &row.version.identity
                        || row.today != attempt.day()
                        || !attempt.permits(identity)
                        || !row
                            .recovery
                            .as_ref()
                            .is_some_and(|r| r.same_attempt(attempt))
                        || (row.today == AccountDay::Verification
                            && verified_until.is_none_or(|end| end <= std::time::Instant::now()))
                    {
                        return Err(OperationError::TargetsChanged);
                    }
                    true
                }
            };
            if included {
                selected += 1;
                if row.enabled || action == JobAction::Checkin || matches!(self, Self::Single(_)) {
                    eligible.push(row);
                }
            }
        }
        if matches!(self, Self::Selected(ids) if ids.len() != selected)
            || matches!(self, Self::Single(_) | Self::Recover { .. } if selected != 1)
        {
            return Err(OperationError::TargetsChanged);
        }
        if eligible.is_empty() || eligible.len() > MAX_JOB_TARGETS {
            return Err(OperationError::Invalid);
        }
        Ok(eligible)
    }

    /// Single-account controls are attached to an existing row. Revalidate its ID on click.
    pub fn can_start(&self, action: JobAction, rows: &[CheckinAccountRow]) -> bool {
        matches!(self, Self::Single(_)) || self.eligible_rows(action, rows).is_ok()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobTarget {
    pub id: String,
    pub name: String,
    pub provider: String,
    provider_id: String,
    pub identity: AccountIdentity,
    pub provider_revision: Option<EnrollmentTarget>,
    enabled: bool,
    provider_enabled: Option<bool>,
    verify_only: bool,
    recovery: Option<(Recovery, Option<std::time::Instant>)>,
}

#[derive(Clone)]
pub struct AccountJob {
    receipt: String,
    pub(super) periodic: Option<ccr_checkin::balance_policy::Plan>,
    pub(super) schedule: Option<scheduler::Dispatch>,
    pub(super) stop: CancellationToken,
    pub action: JobAction,
    scope: Box<JobScope>,
    pub targets: Vec<JobTarget>,
}

impl AccountJob {
    pub fn prepare(
        data: &CheckinData,
        action: JobAction,
        scope: JobScope,
    ) -> Result<Self, OperationError> {
        let providers: BTreeMap<_, _> = data.providers.iter().map(|p| (&p.id, p)).collect();
        let rows = scope.eligible_rows(action, &data.accounts)?;
        let mut targets = Vec::with_capacity(rows.len());
        for row in rows {
            let provider = providers.get(&row.provider_id);
            targets.push(JobTarget {
                id: row.id.clone(),
                name: row.name.clone(),
                provider_id: row.provider_id.clone(),
                identity: row.version.identity.clone(),
                provider: row
                    .provider_name
                    .clone()
                    .unwrap_or_else(|| redact_provider_feedback(&row.provider_id)),
                provider_revision: provider.map(|p| p.target.clone()),
                enabled: row.enabled,
                provider_enabled: provider.map(|p| p.enabled),
                recovery: match &scope {
                    JobScope::Recover {
                        attempt,
                        verified_until,
                        ..
                    } => Some((attempt.clone(), *verified_until)),
                    _ if action == JobAction::Checkin
                        && row.today == AccountDay::PendingConfirmation =>
                    {
                        row.recovery.clone().map(|r| (r, None))
                    }
                    _ => None,
                },
                verify_only: action == JobAction::Checkin
                    && row.today == ccr_checkin::record_manager::AccountDay::PendingConfirmation,
            });
        }
        targets.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(Self {
            receipt: ccr_checkin::notifications::new_receipt(),
            periodic: None,
            schedule: None,
            stop: CancellationToken::new(),
            action,
            scope: Box::new(scope),
            targets,
        })
    }

    pub fn current_targets_match(&self, data: &CheckinData) -> Result<bool, OperationError> {
        Ok(Self::prepare(data, self.action, (*self.scope).clone())?.targets == self.targets)
    }

    pub(super) fn revalidate(&self, source: &ConfigSource) -> Result<(), OperationError> {
        let CheckinSnapshot::Accounts(data) = read_source(source)? else {
            return Err(OperationError::TargetsChanged);
        };
        if !self.current_targets_match(&data).unwrap_or(false) {
            return Err(OperationError::TargetsChanged);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobStatus {
    Queued,
    Checking,
    Submitted,
    NotRun,
    Checked(CheckinStatus),
    Updated,
    Recent,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BalanceRefresh {
    Refreshing,
    Recent,
    Updated,
    Stopped,
    Failed(OperationError),
}

#[derive(Clone, Debug)]
pub struct JobItem {
    pub recovery: Option<Recovery>,
    pub(super) submitted_here: bool,
    pub balance: Option<BalanceRefresh>,
    pub reward: Option<String>,
    pub target: JobTarget,
    pub status: JobStatus,
    pub error_code: Option<String>,
    pub skip_reason: Option<String>,
    pub message: Option<String>,
    pub admission_error: Option<OperationError>,
}

impl JobItem {
    /// Classify the original check-in attempt independently of the current day.
    pub fn checkin_outcome(&self) -> Option<ccr_checkin::record_manager::AccountDay> {
        let JobStatus::Checked(status) = self.status else {
            return None;
        };
        Some(ccr_checkin::record_manager::AccountDay::classify(
            status,
            self.error_code.as_deref().or(self.skip_reason.as_deref()),
        ))
    }
}

#[derive(Clone, Debug)]
pub struct JobReport {
    pub(crate) receipt: String,
    pub(super) periodic: bool,
    pub scheduled: bool,
    pub action: JobAction,
    pub items: Vec<Arc<JobItem>>,
    pub(super) stop: CancellationToken,
}

#[derive(Default)]
pub struct JobCounts {
    pub completed: usize,
    pub success: usize,
    pub already: usize,
    pub disabled: usize,
    pub pending: usize,
    pub failed: usize,
    pub recent: usize,
    pub not_run: usize,
}

impl JobReport {
    /// This signal belongs only to this batch, including its retained snapshots.
    pub fn stop(&self) {
        self.stop.cancel();
    }

    pub fn stopping(&self) -> bool {
        self.stop.is_cancelled()
    }

    pub fn counts(&self) -> JobCounts {
        let mut counts = JobCounts::default();
        for item in &self.items {
            if item.balance == Some(BalanceRefresh::Refreshing) {
                continue;
            }
            match item.status {
                JobStatus::Queued | JobStatus::Checking | JobStatus::Submitted => continue,
                JobStatus::Checked(CheckinStatus::Success) | JobStatus::Updated => {
                    counts.success += 1
                }
                JobStatus::Checked(CheckinStatus::AlreadyCheckedIn) => counts.already += 1,
                JobStatus::Checked(CheckinStatus::Skipped)
                    if item.checkin_outcome() == Some(AccountDay::Disabled) =>
                {
                    counts.disabled += 1
                }
                JobStatus::Checked(CheckinStatus::Failed)
                    if item.checkin_outcome() == Some(AccountDay::PendingConfirmation) =>
                {
                    counts.pending += 1
                }
                JobStatus::Checked(CheckinStatus::Failed) | JobStatus::Failed => counts.failed += 1,
                JobStatus::Recent => counts.recent += 1,
                JobStatus::NotRun | JobStatus::Checked(CheckinStatus::Skipped) => {
                    counts.not_run += 1
                }
            }
            counts.completed += 1;
        }
        counts
    }
}

fn safe_message(raw: &str) -> Option<String> {
    let scrubbed = ccr_checkin::services::checkin_service::redact_provider_feedback(raw);
    let message: String = scrubbed
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(240)
        .collect();
    (!message.is_empty()).then_some(message)
}

pub(super) async fn run_job(
    storage: &Storage,
    source: &ConfigSource,
    owner: &CheckinOperations,
    job: AccountJob,
) -> JobReport {
    let throttle = job.action == JobAction::Balance;
    let (parallel, per_site) = match &job.schedule {
        Some(plan) => (plan.parallel, plan.per_site),
        None if job.action == JobAction::Checkin => (3, 1),
        None => (1, 1),
    };
    // 每个来源按同站上限分队列，签到和后续余额查询占用同一名额。
    let mut sites = BTreeMap::<_, VecDeque<_>>::new();
    for (index, target) in job.targets.iter().enumerate() {
        let origin = target
            .provider_revision
            .as_ref()
            .and_then(|site| site.origin.as_deref());
        sites.entry(origin).or_default().push_back(index);
    }
    let mut slots = VecDeque::new();
    for site in sites.into_values() {
        let count = site.len().min(usize::from(per_site));
        let mut lanes = vec![VecDeque::new(); count];
        for (i, index) in site.into_iter().enumerate() {
            lanes[i % count].push_back(index);
        }
        slots.extend(lanes);
    }
    let queues = RefCell::new(slots);
    let stop = job.stop.child_token();
    let items = RefCell::new(
        job.targets
            .into_iter()
            .map(|target| {
                Arc::new(JobItem {
                    recovery: None,
                    submitted_here: false,
                    balance: None,
                    reward: None,
                    target,
                    status: JobStatus::Queued,
                    error_code: None,
                    skip_reason: None,
                    message: None,
                    admission_error: None,
                })
            })
            .collect::<Vec<_>>(),
    );
    let changed = tokio::sync::Notify::new();
    let publish = || {
        let mut state = owner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.schedule_paused && job.schedule.is_some() {
            stop.cancel();
        }
        state.store_job(JobReport {
            receipt: job.receipt.clone(),
            periodic: job.periodic.is_some(),
            scheduled: job.schedule.is_some(),
            action: job.action,
            items: items.borrow().clone(),
            stop: stop.clone(),
        });
        owner.updates.send_replace(Arc::new(state.clone()));
    };
    let mark_stopped = || {
        queues.borrow_mut().clear();
        for item in items.borrow_mut().iter_mut() {
            if item.status == JobStatus::Queued {
                let row = Arc::make_mut(item);
                row.status = JobStatus::NotRun;
                row.skip_reason = Some("stopped".into());
            }
        }
    };
    let runner = JobRunner {
        schedule: job.schedule.as_ref(),
        periodic: job.periodic.as_ref(),
        storage,
        source,
        owner,
        action: job.action,
        throttle,
        stop: &stop,
    };
    let worker = || async {
        while !stop.is_cancelled() {
            let Some(mut site) = queues.borrow_mut().pop_front() else {
                break;
            };
            let Some(index) = site.pop_front() else {
                continue;
            };
            let mut item = (*items.borrow()[index]).clone();
            let progress = |status| {
                Arc::make_mut(&mut items.borrow_mut()[index]).status = status;
                changed.notify_one();
            };
            progress(JobStatus::Checking);
            let mut identity = BalanceIdentity::default();
            runner
                .execute(&mut item, || progress(JobStatus::Submitted), &mut identity)
                .await;
            if !item.target.verify_only
                && item.checkin_outcome() == Some(AccountDay::Completed)
                && runner.schedule.is_none_or(|s| s.refresh(&item.target.id))
            {
                item.balance = Some(BalanceRefresh::Refreshing);
                items.borrow_mut()[index] = Arc::new(item.clone());
                changed.notify_one();
                item.balance = Some(runner.refresh_after(&item.target, &identity).await);
                if runner.schedule.is_some()
                    && matches!(item.balance, Some(BalanceRefresh::Failed(_)))
                    && storage
                        .accounts()
                        .record_refresh_failure(&item.target.identity, &identity)
                        .is_err()
                {
                    item.admission_error = Some(OperationError::Storage);
                }
            }
            items.borrow_mut()[index] = Arc::new(item);
            changed.notify_one();
            if !site.is_empty() {
                queues.borrow_mut().push_back(site);
            }
            tokio::task::yield_now().await;
        }
    };
    publish();
    let work = async {
        // 每个工作协程都可借用同一批任务。只在网络或队列唤醒后继续，最多 16 路。
        let mut workers = (0..parallel)
            .map(|_| Box::pin(worker()))
            .collect::<Vec<_>>();
        std::future::poll_fn(|cx| {
            workers.retain_mut(|worker| worker.as_mut().poll(cx).is_pending());
            if workers.is_empty() {
                std::task::Poll::Ready(())
            } else {
                std::task::Poll::Pending
            }
        })
        .await
    };
    tokio::pin!(work);
    // 有变化才启动合并定时器；慢请求等待期间不轮询。终态由操作完成事件立即发布。
    let mut stopped = false;
    let mut dirty = false;
    let mut next = tokio::time::Instant::now();
    loop {
        tokio::select! {
            () = &mut work => break,
            () = stop.cancelled(), if !stopped => {
                stopped = true;
                mark_stopped();
                publish();
            }
            () = changed.notified() => dirty = true,
            () = tokio::time::sleep_until(next), if dirty => {
                publish();
                dirty = false;
                next = tokio::time::Instant::now() + Duration::from_millis(50);
            }
        }
    }
    if stop.is_cancelled() {
        mark_stopped();
    }
    JobReport {
        receipt: job.receipt.clone(),
        periodic: job.periodic.is_some(),
        scheduled: job.schedule.is_some(),
        action: job.action,
        items: items.take(),
        stop: stop.clone(),
    }
}

struct JobRunner<'a> {
    schedule: Option<&'a scheduler::Dispatch>,
    periodic: Option<&'a ccr_checkin::balance_policy::Plan>,
    storage: &'a Storage,
    source: &'a ConfigSource,
    owner: &'a CheckinOperations,
    action: JobAction,
    throttle: bool,
    stop: &'a CancellationToken,
}

impl JobRunner<'_> {
    async fn refresh_after(
        &self,
        target: &JobTarget,
        identity: &BalanceIdentity,
    ) -> BalanceRefresh {
        if self.stop.is_cancelled() {
            return BalanceRefresh::Stopped;
        }
        let service = match service_for_item(self.storage, self.source, self.owner, target, true) {
            Err(error) => return BalanceRefresh::Failed(error),
            Ok(None) => return BalanceRefresh::Recent,
            Ok(Some(_)) if self.stop.is_cancelled() => return BalanceRefresh::Stopped,
            Ok(Some(service)) => service,
        };
        let service = match self.schedule {
            Some(plan) => match plan.admit(service, &target.id, self.stop) {
                Ok(s) => s,
                Err(e) => return BalanceRefresh::Failed(e),
            },
            None => service,
        };
        let result = service.query_balance_after(&target.id, identity).await;
        if let Some(site) = &target.provider_revision {
            self.owner
                .observe_result(site, ProviderAction::Balance, result.as_ref().map(|_| true));
        }
        match result {
            Ok(_) => BalanceRefresh::Updated,
            Err(error) => BalanceRefresh::Failed(service_error(error)),
        }
    }

    async fn execute(
        &self,
        item: &mut JobItem,
        submitted: impl FnOnce(),
        identity: &mut BalanceIdentity,
    ) {
        let Self {
            schedule,
            periodic,
            storage,
            source,
            owner,
            action,
            throttle,
            stop,
        } = *self;
        item.status = JobStatus::Failed;
        let service = sampling::check_plan(storage, periodic, &item.target)
            .and_then(|()| service_for_item(storage, source, owner, &item.target, throttle));
        match service {
            Err(error) => {
                item.admission_error = Some(error);
                if action == JobAction::Checkin {
                    item.status = JobStatus::NotRun;
                }
            }
            Ok(None) => item.status = JobStatus::Recent,
            Ok(Some(_)) if stop.is_cancelled() => {
                item.status = JobStatus::NotRun;
                item.skip_reason = Some("stopped".into());
            }
            Ok(Some(service)) => {
                let service = match schedule {
                    Some(plan) => match plan.admit(service, &item.target.id, self.stop) {
                        Ok(s) => s,
                        Err(e) => {
                            item.admission_error = Some(e);
                            item.status = JobStatus::NotRun;
                            return;
                        }
                    },
                    None => service,
                };
                let result = match action {
                    JobAction::Checkin => {
                        let permitted = || {
                            !stop.is_cancelled()
                                && item
                                    .target
                                    .recovery
                                    .as_ref()
                                    .and_then(|(_, until)| *until)
                                    .is_none_or(|end| std::time::Instant::now() < end)
                        };
                        let mark_submitted = || {
                            // 只有本次获得持久提交占位，才可能产生新的待确认提醒。
                            item.submitted_here = true;
                            submitted();
                        };
                        let id = &item.target.id;
                        if let Some((attempt, _)) = &item.target.recovery {
                            service
                                .recover_checkin(id, attempt, permitted, mark_submitted, identity)
                                .await
                        } else if item.target.verify_only {
                            service.verify_pending(id).await
                        } else {
                            service
                                .checkin_controlled(id, permitted, mark_submitted, identity)
                                .await
                        }
                    }
                    .map(|r| {
                        item.recovery = identity.recovery.take();
                        item.status = JobStatus::Checked(r.status);
                        item.reward = r.reward.as_deref().and_then(safe_message);
                        item.error_code = r.error_code;
                        item.skip_reason = r.skip_reason;
                        item.message = r.message.as_deref().and_then(safe_message);
                    }),
                    JobAction::Balance => service
                        .query_balance(&item.target.id)
                        .await
                        .map(|_| item.status = JobStatus::Updated),
                };
                if let Some(provider) = &item.target.provider_revision {
                    match item.status {
                        JobStatus::Checked(status)
                            if !matches!(
                                item.error_code.as_deref(),
                                Some("result_unknown" | "temporary")
                            ) =>
                        {
                            owner.observe_checkin(provider, status)
                        }
                        _ if action == JobAction::Balance => owner.observe_result(
                            provider,
                            ProviderAction::Balance,
                            result.as_ref().map(|_| true),
                        ),
                        _ => {}
                    }
                }
                if let Err(error) = result {
                    item.error_code = Some(error.error_code().to_owned());
                    if matches!(
                        error,
                        ccr_checkin::CheckinServiceError::ProviderResponse { .. }
                            | ccr_checkin::CheckinServiceError::Api(_)
                    ) {
                        item.message = safe_message(&error.to_string());
                    } else {
                        item.admission_error = Some(service_error(error));
                    }
                }
            }
        }
    }
}

// Recheck the next item after the preceding provider request has finished. Another
// client can disable an account, move it, or persist a newer sample during that wait.
fn service_for_item(
    storage: &Storage,
    source: &ConfigSource,
    owner: &CheckinOperations,
    target: &JobTarget,
    throttle: bool,
) -> Result<Option<CheckinService>, OperationError> {
    let (account, provider) = network_target(storage, source, &target.id)?;
    if account.enabled != target.enabled
        || !target.identity.matches(&account, &provider)
        || account.provider_id != target.provider_id
        || redact_provider_feedback(&account.name) != target.name
        || redact_provider_feedback(&provider.name) != target.provider
        || Some(provider.enabled) != target.provider_enabled
        || Some(EnrollmentTarget::capture(&provider)) != target.provider_revision
    {
        return Err(OperationError::TargetsChanged);
    }
    if throttle && owner.balance_recent(&account, &provider)? {
        return Ok(None);
    }
    service_for_provider(storage, source, owner, provider)
        .map(|s| Some(s.with_account_identity(target.identity.clone())))
}
