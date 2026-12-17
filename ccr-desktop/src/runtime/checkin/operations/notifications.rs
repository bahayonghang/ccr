//! Convert only terminal, classified outcomes to durable receipts.
use super::*;
use ccr_checkin::notifications::{Event, Item, Kind, ResultKind};

impl Services {
    /// Check once at startup and when the local date changes, even off page.
    pub(crate) async fn daily_tick(&self, key: RequestKey) -> Result<(), OperationError> {
        if !self.checkin_timer_available()
            || EnvironmentPolicy::Independent
                .admit(&key.environment)
                .is_err()
        {
            return Err(OperationError::Unsupported);
        }
        let now = self.checkin_now();
        let source = self.source.clone();
        let read = self
            .executor
            .read(key.clone(), move |_, _| {
                let Some(path) = database_path(&source)? else {
                    return Ok(false);
                };
                ccr_checkin::notifications::Summary::due(&open_reader(&path)?, now)
                    .map_err(|_| OperationError::Storage)
            })
            .map_err(|_| OperationError::Interrupted)?;
        if sampling::terminal(read).await? {
            self.run_background_checkin(key, Operation::Daily(now))
                .await?;
        }
        Ok(())
    }

    pub(crate) fn subscribe_notifications(
        &self,
    ) -> tokio::sync::broadcast::Receiver<NotificationRequest> {
        self.checkin_operations.notifications.subscribe()
    }
}

pub(super) fn record(
    db: &DbAccess,
    owner: &CheckinOperations,
    report: &JobReport,
    at: chrono::DateTime<chrono::Utc>,
) -> Result<(), OperationError> {
    let kind = match report.action {
        JobAction::Balance if report.periodic => Kind::Periodic,
        JobAction::Balance => Kind::ManualBalance,
        JobAction::Checkin if report.scheduled => Kind::Scheduled,
        JobAction::Checkin => Kind::ManualCheckin,
    };
    let items = report
        .items
        .iter()
        .map(|item| {
            let result = match item.status {
                JobStatus::Checked(CheckinStatus::Success) => ResultKind::Completed,
                JobStatus::Checked(CheckinStatus::AlreadyCheckedIn) => ResultKind::Already,
                JobStatus::Checked(CheckinStatus::Skipped) | JobStatus::NotRun => {
                    ResultKind::Skipped
                }
                JobStatus::Checked(CheckinStatus::Failed) | JobStatus::Failed
                    if item.checkin_outcome()
                        == Some(ccr_checkin::record_manager::AccountDay::PendingConfirmation)
                        || item.admission_error == Some(OperationError::PendingConfirmation) =>
                {
                    if !item.submitted_here {
                        return Ok(Item::pending_verification(&item.target.identity));
                    }
                    ResultKind::Unconfirmed
                }
                JobStatus::Checked(CheckinStatus::Failed) | JobStatus::Failed => ResultKind::Failed,
                JobStatus::Updated => ResultKind::Updated,
                JobStatus::Recent => ResultKind::Recent,
                JobStatus::Queued | JobStatus::Checking | JobStatus::Submitted => {
                    return Err(OperationError::Interrupted);
                }
            };
            Ok(Item::new(
                &item.target.identity,
                result,
                matches!(item.balance, Some(BalanceRefresh::Failed(_))),
            ))
        })
        .collect::<Result<_, _>>()?;
    let event = Event {
        summary: None,
        id: report.receipt.clone(),
        at,
        kind,
        items,
    };
    if let Some(request) = event.record(db)? {
        let _ = owner.notifications.send(request);
    }
    Ok(())
}
