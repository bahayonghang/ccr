//! Explicit provider diagnostics using the existing domain services.
use super::*;

pub enum InspectionCommand {
    Connection(String, EnrollmentTarget),
    Waf(String, EnrollmentTarget),
}
#[derive(Clone)]
pub enum InspectionReport {
    Connection {
        account: String,
        success: bool,
    },
    Waf {
        account: String,
        success: bool,
        status: Option<u16>,
        challenge: String,
    },
}
pub(super) async fn inspect(
    storage: &Storage,
    source: &ConfigSource,
    owner: &CheckinOperations,
    command: InspectionCommand,
) -> Result<InspectionReport, OperationError> {
    let (account, expected) = match &command {
        InspectionCommand::Connection(id, expected) | InspectionCommand::Waf(id, expected) => {
            (id, expected)
        }
    };
    let (service, target) = super::super::service_for_account(storage, source, owner, account)?;
    if !target.available() || &target != expected {
        return Err(OperationError::TargetsChanged);
    }
    match command {
        InspectionCommand::Connection(account, _) => {
            let result = service.test_connection(&account).await;
            owner.observe_provider(
                &target,
                ProviderAction::Identity,
                matches!(result, Ok(true)),
            );
            let success = result.map_err(service_error)?;
            Ok(InspectionReport::Connection { account, success })
        }
        InspectionCommand::Waf(account, _) => {
            let result = service
                .validate_cached_waf_access(&account)
                .await
                .map_err(service_error)?;
            if result.status_code.is_some() {
                owner.observe_provider(&target, ProviderAction::Verification, result.success);
            }
            Ok(InspectionReport::Waf {
                account,
                success: result.success,
                status: result.status_code,
                challenge: redact_log_text(&result.challenge),
            })
        }
    }
}
