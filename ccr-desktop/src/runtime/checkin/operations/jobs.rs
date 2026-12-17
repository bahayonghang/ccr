//! Confirm stable identities against the saved account projection before dispatch.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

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
            };
            if included {
                selected += 1;
                if row.enabled || action == JobAction::Checkin || matches!(self, Self::Single(_)) {
                    eligible.push(row);
                }
            }
        }
        if matches!(self, Self::Selected(ids) if ids.len() != selected)
            || matches!(self, Self::Single(_) if selected == 0)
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
}

#[derive(Clone)]
pub struct AccountJob {
    pub(super) periodic: Option<ccr_checkin::balance_policy::Plan>,
    pub(super) stop: tokio_util::sync::CancellationToken,
    pub action: JobAction,
    scope: JobScope,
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
                    .unwrap_or_else(|| row.provider_id.clone()),
                provider_revision: provider.map(|p| p.target.clone()),
                enabled: row.enabled,
                provider_enabled: provider.map(|p| p.enabled),
                verify_only: action == JobAction::Checkin
                    && row.today == ccr_checkin::record_manager::AccountDay::PendingConfirmation,
            });
        }
        targets.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(Self {
            periodic: None,
            stop: tokio_util::sync::CancellationToken::new(),
            action,
            scope,
            targets,
        })
    }

    pub fn current_targets_match(&self, data: &CheckinData) -> Result<bool, OperationError> {
        Ok(Self::prepare(data, self.action, self.scope.clone())?.targets == self.targets)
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
    Checked(CheckinStatus),
    Updated,
    Recent,
    Failed,
}

#[derive(Clone, Debug)]
pub struct JobItem {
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
    pub action: JobAction,
    pub items: Vec<JobItem>,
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
    let mut items = Vec::with_capacity(job.targets.len());
    // Sequential dispatch also serializes accounts sharing a provider origin.
    for target in job.targets {
        if job.stop.is_cancelled() {
            break;
        }
        let mut item = JobItem {
            reward: None,
            target,
            status: JobStatus::Failed,
            error_code: None,
            skip_reason: None,
            message: None,
            admission_error: None,
        };
        let service = sampling::check_plan(storage, job.periodic.as_ref(), &item.target)
            .and_then(|()| service_for_item(storage, source, owner, &item.target, throttle));
        match service {
            Err(error) => item.admission_error = Some(error),
            Ok(None) => item.status = JobStatus::Recent,
            Ok(Some(_)) if job.stop.is_cancelled() => break,
            Ok(Some(service)) => {
                let result = match job.action {
                    JobAction::Checkin => if item.target.verify_only {
                        service.verify_pending(&item.target.id).await
                    } else {
                        service.checkin(&item.target.id).await
                    }
                    .map(|r| {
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
                        _ if job.action == JobAction::Balance => owner.observe_result(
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
        items.push(item);
    }
    JobReport {
        action: job.action,
        items,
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
    if throttle && (!account.enabled || !provider.enabled) {
        return Err(OperationError::ProviderUnavailable);
    }
    if throttle
        && ccr_checkin::balance_policy::recent(account.last_balance_check_at, owner.balance_now())
    {
        return Ok(None);
    }
    service_for_provider(storage, source, owner, provider)
        .map(|s| Some(s.with_account_identity(target.identity.clone())))
}
