//! Explicit provider diagnostics using the existing domain services.
use super::*;

pub enum InspectionCommand {
    Connection(CredentialTarget, EnrollmentTarget),
    Waf(CredentialTarget, EnrollmentTarget),
}
#[derive(Clone)]
pub enum InspectionReport {
    Connection {
        target: EnrollmentTarget,
        account: CredentialTarget,
        success: bool,
    },
    Waf {
        target: EnrollmentTarget,
        account: CredentialTarget,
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
    let (row, provider) = super::super::network_target(storage, source, &account.id)?;
    let target = EnrollmentTarget::capture(&provider);
    if !target.available() || &target != expected || !account.identity.matches(&row, &provider) {
        return Err(OperationError::TargetsChanged);
    }
    let service = super::super::service_for_provider(storage, source, owner, provider)?
        .with_account_identity(account.identity.clone());
    match command {
        InspectionCommand::Connection(account, _) => {
            let result = service.test_connection(&account.id).await;
            owner.observe_result(&target, ProviderAction::Identity, result.as_ref().copied());
            let success = result.map_err(service_error)?;
            Ok(InspectionReport::Connection {
                target,
                account,
                success,
            })
        }
        InspectionCommand::Waf(account, _) => {
            let result = service.validate_cached_waf_access(&account.id).await;
            if result.as_ref().is_ok_and(|r| r.status_code.is_none()) {
                owner.invalidate_verification(&target.id);
            } else {
                owner.observe_result(
                    &target,
                    ProviderAction::Verification,
                    result.as_ref().map(|r| r.success),
                );
            }
            let result = result.map_err(service_error)?;
            Ok(InspectionReport::Waf {
                target,
                account,
                success: result.success,
                status: result.status_code,
                challenge: redact_log_text(&result.challenge),
            })
        }
    }
}
