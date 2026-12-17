//! Additional Check-in operations reuse the captured database and domain services.
use super::*;
#[path = "inspection.rs"]
mod inspection;
use ccr_checkin::managers::checkin::export_manager::{ImportReceipt, ImportSession};
use ccr_checkin::{ExportManager, WafCookieManager};
use ccr_core::Secret;
pub use inspection::{InspectionCommand, InspectionReport};

fn waf_write_error(error: ccr_checkin::waf_cookie_manager::WafCookieError) -> OperationError {
    match error {
        ccr_checkin::waf_cookie_manager::WafCookieError::Compatibility(error) => error.into(),
        ccr_checkin::waf_cookie_manager::WafCookieError::ParseError(_) => {
            OperationError::VerificationCookies
        }
        _ => OperationError::Storage,
    }
}

#[derive(Clone)]
pub struct ChangeTarget {
    pub id: String,
    name: String,
    provider: String,
    version: AccountVersion,
}

impl From<&CheckinAccountRow> for ChangeTarget {
    fn from(row: &CheckinAccountRow) -> Self {
        Self {
            id: row.id.clone(),
            name: row.name.clone(),
            provider: row
                .provider_name
                .clone()
                .unwrap_or_else(|| redact_provider_feedback(&row.provider_id)),
            version: row.version.clone(),
        }
    }
}

impl ChangeTarget {
    pub fn label(&self) -> String {
        format!(
            "{} · {} · {}",
            self.name,
            redact_provider_feedback(&self.id),
            self.provider
        )
    }
}

#[derive(Clone)]
pub struct CredentialTarget {
    pub id: String,
    pub identity: AccountIdentity,
}

impl From<&CheckinAccountRow> for CredentialTarget {
    fn from(row: &CheckinAccountRow) -> Self {
        Self {
            id: row.id.clone(),
            identity: row.version.identity.clone(),
        }
    }
}

pub enum ExtendedCommand {
    Inspect(InspectionCommand),
    Checkin(Vec<String>),
    Change(AccountChange, Vec<ChangeTarget>),
    WafSave {
        provider: EnrollmentTarget,
        cookies: Secret,
    },
    WafDelete(EnrollmentTarget),
    Export(PathBuf),
    ExportStats(PathBuf),
    Restore(Arc<database::checkin_recovery::RecoveryPoint>),
    Import {
        session: Arc<ImportSession>,
        overwrite: bool,
    },
    CdkCredentials {
        target: EnrollmentTarget,
        account: CredentialTarget,
        patch: Secret,
    },
    Recharge {
        target: EnrollmentTarget,
        account: CredentialTarget,
        code: Secret,
    },
}
#[derive(Clone)]
pub struct BatchItem {
    pub account: String,
    pub result: Result<CheckinStatus, OperationError>,
}
#[derive(Clone)]
pub enum ExtendedReport {
    Inspection(Arc<InspectionReport>),
    Batch(Vec<BatchItem>),
    Changed {
        action: AccountChange,
        backup: Option<String>,
        completed: Vec<String>,
        failed: Vec<String>,
        skipped: Vec<String>,
    },
    WafSaved(EnrollmentTarget),
    Exported {
        stats: bool,
    },
    Imported(ImportReceipt),
    Restored {
        source: String,
        rollback: ccr_checkin::export_manager::ImportBackup,
    },
    CdkSaved {
        target: EnrollmentTarget,
        account: CredentialTarget,
    },
    Recharged {
        target: EnrollmentTarget,
        account: CredentialTarget,
        success: bool,
    },
}

pub(super) async fn execute_extended(
    storage: &Storage,
    source: &ConfigSource,
    owner: &CheckinOperations,
    command: ExtendedCommand,
) -> Result<ExtendedReport, OperationError> {
    let accounts = storage.accounts();
    match command {
        ExtendedCommand::Inspect(command) => inspection::inspect(storage, source, owner, command)
            .await
            .map(|value| ExtendedReport::Inspection(Arc::new(value))),
        ExtendedCommand::Checkin(ids) => {
            if ids.is_empty() || ids.len() > 1000 {
                return Err(OperationError::Invalid);
            }
            let mut results = Vec::new();
            // Keep each existing admission/network restriction and domain check-in outcome.
            for id in ids {
                let result = Box::pin(super::execute(
                    storage,
                    source,
                    owner,
                    Operation::Checkin(id.clone()),
                ))
                .await
                .and_then(|value| match value {
                    Outcome::Checked(status) => Ok(status),
                    _ => Err(OperationError::Invalid),
                });
                results.push(BatchItem {
                    account: id,
                    result,
                });
            }
            Ok(ExtendedReport::Batch(results))
        }
        ExtendedCommand::Change(action, targets) => {
            if targets.is_empty() || targets.len() > MAX_JOB_TARGETS {
                return Err(OperationError::Invalid);
            }
            let mut batch = accounts.reviewed_batch(action);
            let mut completed = Vec::new();
            let mut failed = Vec::new();
            let mut remaining = targets.into_iter();
            let mut fatal = None;
            for target in remaining.by_ref() {
                let label = target.label();
                match batch.apply(&target.id, &target.version) {
                    Ok(()) => completed.push(label),
                    Err(AccountError::Compatibility(error)) => {
                        failed.push(label);
                        fatal = Some(error.into());
                        break;
                    }
                    Err(AccountError::Changed) => failed.push(label),
                    Err(_) => failed.push(label),
                }
            }
            let report = ExtendedReport::Changed {
                action,
                completed,
                failed,
                skipped: remaining.map(|t| redact_provider_feedback(&t.id)).collect(),
                backup: batch.backup_file().map(str::to_owned),
            };
            if let Some(error) = fatal {
                owner.retain_extended(report)?;
                return Err(error);
            }
            Ok(report)
        }
        ExtendedCommand::WafSave { provider, cookies } => {
            let entry = storage.provider_for_write(&provider.id)?;
            if !provider.available() || EnrollmentTarget::capture(&entry) != provider {
                return Err(OperationError::TargetsChanged);
            }
            if ccr_checkin::access::contains_token(cookies.expose()) {
                return Err(OperationError::Invalid);
            }
            let values: std::collections::HashMap<String, String> =
                serde_json::from_str(cookies.expose()).map_err(|_| OperationError::Invalid)?;
            if values.is_empty() {
                return Err(OperationError::Invalid);
            }
            if !WafCookieManager::with_db(storage.db.clone())
                .save_checked(&provider.id, values, |row| {
                    EnrollmentTarget::capture(row) == provider
                })
                .map_err(waf_write_error)?
            {
                return Err(OperationError::TargetsChanged);
            }
            owner.invalidate_verification(&provider.id);
            Ok(ExtendedReport::WafSaved(provider))
        }
        ExtendedCommand::WafDelete(target) => {
            if !WafCookieManager::with_db(storage.db.clone())
                .delete_checked(&target.id, |row| EnrollmentTarget::capture(row) == target)
                .map_err(waf_write_error)?
            {
                return Err(OperationError::TargetsChanged);
            }
            owner.invalidate_verification(&target.id);
            Ok(ExtendedReport::WafSaved(target))
        }
        ExtendedCommand::Export(path) => {
            validate_transfer_path(source, &path)?;
            storage.scoped(|| {
                ExportManager::with_db(&storage.crypto, storage.db.clone())
                    .export_file(&path)
                    .map_err(import_error)
            })?;
            Ok(ExtendedReport::Exported { stats: false })
        }
        ExtendedCommand::ExportStats(path) => {
            validate_transfer_path(source, &path)?;
            ExportManager::with_db(&storage.crypto, storage.db.clone())
                .export_stats_file(&path)
                .map_err(import_error)?;
            Ok(ExtendedReport::Exported { stats: true })
        }
        ExtendedCommand::Restore(point) => transfer::restore(source, &point),
        ExtendedCommand::Import { session, overwrite } => {
            owner.commit_transfer(source, &session, overwrite)
        }
        ExtendedCommand::CdkCredentials {
            target,
            account,
            patch,
        } => {
            storage.scoped(|| {
                ccr_checkin::services::cdk_recharge::update_account_credentials(
                    &storage.crypto,
                    storage.db.clone(),
                    &account.id,
                    &patch,
                    |row, site| {
                        account.identity.matches(row, site)
                            && EnrollmentTarget::capture(site) == target
                    },
                )
                .map_err(|error| match error {
                    AccountError::Compatibility(error) => error.into(),
                    AccountError::CryptoError(_) => OperationError::CryptoKeyUnavailable,
                    AccountError::ProviderChanged | AccountError::NotFound(_) => {
                        OperationError::TargetsChanged
                    }
                    _ => OperationError::Invalid,
                })
            })?;
            Ok(ExtendedReport::CdkSaved { target, account })
        }
        ExtendedCommand::Recharge {
            target,
            account,
            code,
        } => {
            // Explicit recharge can resolve external builtin endpoints. Fixtures never call it.
            if source.is_fixture() {
                return Err(OperationError::FixtureNetwork);
            }
            accounts
                .get(&account.id)
                .map_err(|_| OperationError::TargetsChanged)?;
            storage.require_existing_crypto()?;
            let client = ccr_checkin::services::checkin_service::provider_client_builder()
                .build()
                .map_err(|_| OperationError::Network)?;
            let expected = target.clone();
            let identity = account.identity.clone();
            let result = ccr_checkin::services::cdk_recharge::execute_for_account(
                &storage.crypto,
                storage.db.clone(),
                client,
                &account.id,
                &code,
                move |row, site| {
                    identity.matches(row, site) && EnrollmentTarget::capture(site) == expected
                },
            )
            .await;
            let confirmed = result
                .map(|result| ccr_checkin::services::cdk_recharge::redemption_observation(&result));
            if let Some(observed) = confirmed.as_ref().copied().transpose() {
                owner.observe_result(&target, ProviderAction::Cdk, observed);
            }
            let success = confirmed
                .map_err(|err| match err {
                    ccr_checkin::CheckinServiceError::Account(_) => OperationError::TargetsChanged,
                    ccr_checkin::CheckinServiceError::Provider(_) => {
                        OperationError::CdkConfiguration
                    }
                    e => service_error(e),
                })?
                .unwrap_or(false);
            Ok(ExtendedReport::Recharged {
                account,
                target,
                success,
            })
        }
    }
}

pub(super) fn import_error(
    error: ccr_checkin::managers::checkin::export_manager::ExportError,
) -> OperationError {
    use ccr_checkin::managers::checkin::export_manager::ExportError;
    match error {
        ExportError::Target(error) => error.into(),
        ExportError::DestinationExists => OperationError::ExportDestinationExists,
        ExportError::ExportFailed(_) => OperationError::ExportFailed,
        ExportError::ExistingKeyUnavailable => OperationError::CryptoKeyUnavailable,
        ExportError::CryptoError(_) => OperationError::ImportCredentials,
        ExportError::Conflict => OperationError::ImportConflict,
        ExportError::AssociationRisk => OperationError::ImportAssociation,
        ExportError::RestoreConflict => OperationError::RestoreConflict,
        ExportError::NoBackup => OperationError::NoBackup,
        ExportError::VersionIncompatible(_) | ExportError::ImportFailed(_) => {
            OperationError::ImportInvalid
        }
        _ => OperationError::Storage,
    }
}

pub(super) fn validate_transfer_path(
    source: &ConfigSource,
    path: &Path,
) -> Result<(), OperationError> {
    if let Some(layout) = source.benchmark() {
        return layout
            .check_path(path)
            .map_err(|_| OperationError::FixturePath);
    }
    if let ConfigSource::Fixture { registry, .. } = source {
        if !path.is_absolute() {
            return Err(OperationError::FixturePath);
        }
        let root = registry
            .parent()
            .ok_or(OperationError::FixturePath)?
            .canonicalize()
            .map_err(|_| OperationError::Storage)?;
        // Compare filesystem paths, not lock identities: on Windows the latter
        // strip verbatim prefixes and fold case. New fixture files require an
        // existing parent; canonicalization also catches linked parents escaping
        // the fixture. The domain transfer owner still rejects linked paths.
        let target = if path.exists() {
            path
        } else {
            path.parent().ok_or(OperationError::FixturePath)?
        }
        .canonicalize()
        .map_err(|_| OperationError::FixturePath)?;
        if !target.starts_with(&root) {
            return Err(OperationError::FixturePath);
        }
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn transfer_fixture_paths_accept_native_aliases_and_refuse_escapes() {
        let container = tempfile::tempdir().unwrap();
        let root = container.path().join("MixedCaseFixture");
        let sibling = container.path().join("MixedCaseFixture-other");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&sibling).unwrap();
        let source = ConfigSource::Fixture {
            profiles: root.join("profiles.toml"),
            registry: root.join("registry.toml"),
            delay: std::time::Duration::ZERO,
        };
        for parent in [&root, &root.canonicalize().unwrap()] {
            assert_eq!(
                validate_transfer_path(&source, &parent.join("today.json")),
                Ok(()),
                "ordinary and canonical paths identify the same fixture"
            );
        }
        for target in [
            sibling.join("today.json"),
            root.join("..").join("outside.json"),
            root.join("missing-parent").join("today.json"),
            PathBuf::from("relative.json"),
        ] {
            assert_eq!(
                validate_transfer_path(&source, &target),
                Err(OperationError::FixturePath)
            );
            assert!(!target.exists());
        }
    }
}
