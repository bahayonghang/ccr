//! App-owned Check-in mutations; all storage, encryption and HTTP are domain-owned.
use super::*;
use ccr_app::environments::EnvironmentPolicy;
mod credentials;
mod crypto_guard;
mod jobs;
#[path = "transfer.rs"]
mod transfer;
pub use credentials::AccountCredentials;
pub use jobs::{
    AccountJob, JobAction, JobItem, JobReport, JobScope, JobStatus, JobTarget, MAX_JOB_TARGETS,
};
#[path = "extended.rs"]
mod extended;
use ccr_app::runtime::Completion;
use ccr_checkin::builtin_providers::get_builtin_provider_by_id;
use ccr_checkin::{AccountManager, CheckinService, ProviderManager};
use ccr_db::{
    database::{self, DbAccess},
    models::checkin::*,
};
pub use extended::{ExtendedCommand, ExtendedReport, InspectionCommand, InspectionReport};
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

pub enum Operation {
    Manage,
    Job(AccountJob),
    Extended(ExtendedCommand),
    AddBuiltin(String),
    AddProvider(CreateProviderRequest),
    UpdateProvider(String, UpdateProviderRequest),
    DeleteProvider(String),
    AddAccount(CreateAccountRequest, EnrollmentTarget),
    UpdateAccount(String, UpdateAccountRequest),
    DeleteAccount(String),
    Checkin(String),
    Balance(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperationError {
    Storage,
    Invalid,
    Busy,
    Unsupported,
    FixtureNetwork,
    FixturePath,
    Interrupted,
    ProviderInUse,
    DuplicateProvider,
    Network,
    Challenge,
    Credentials,
    CryptoKeyUnavailable,
    ImportCredentials,
    ImportConflict,
    ImportInvalid,
    ExportDestinationExists,
    TargetsChanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Loaded,
    JobFinished,
    Extended,
    Saved,
    Deleted,
    Checked(CheckinStatus),
    BalanceUpdated,
}

#[derive(Clone)]
pub struct AccountSummary {
    pub id: String,
    pub provider_id: String,
    pub name: String,
    pub enabled: bool,
}
#[derive(Clone, Default)]
pub struct ManagementSnapshot {
    pub providers: Vec<CheckinProvider>,
    pub accounts: Vec<AccountSummary>,
}
#[derive(Clone, Default)]
pub struct OperationState {
    pub busy: bool,
    pub last_job: Option<Arc<JobReport>>,
    pub environment: Option<EnvironmentId>,
    pub result: Option<Result<Outcome, OperationError>>,
    pub created_account: Option<String>,
    pub snapshot: Option<ManagementSnapshot>,
    pub extended: Option<Arc<ExtendedReport>>,
}
pub struct CheckinOperations {
    state: Mutex<OperationState>,
    updates: watch::Sender<Arc<OperationState>>,
    storage: Mutex<Option<Storage>>,
    #[cfg(any(test, feature = "native-checkin-fixture"))]
    loopback_fixture: bool,
}
impl Default for CheckinOperations {
    fn default() -> Self {
        Self {
            state: Mutex::new(OperationState::default()),
            updates: watch::channel(Arc::new(OperationState::default())).0,
            storage: Mutex::new(None),
            #[cfg(any(test, feature = "native-checkin-fixture"))]
            loopback_fixture: false,
        }
    }
}
#[derive(Clone)]
struct Storage {
    db: DbAccess,
    crypto: PathBuf,
    locks: Option<PathBuf>,
}
impl Storage {
    // Only synchronous domain calls may enter the thread-local writer scope.
    fn scoped<T>(
        &self,
        work: impl FnOnce() -> Result<T, OperationError>,
    ) -> Result<T, OperationError> {
        match &self.locks {
            Some(locks) => ccr_core::core::LockManager::with_scoped_directory(locks, || Ok(work()))
                .map_err(|_| OperationError::Storage)?,
            None => work(),
        }
    }
    fn accounts(&self) -> AccountManager {
        AccountManager::with_db(&self.crypto, self.db.clone())
    }
    fn providers(&self) -> ProviderManager {
        ProviderManager::with_db(self.db.clone())
    }
    fn snapshot(&self) -> Result<ManagementSnapshot, OperationError> {
        Ok(ManagementSnapshot {
            providers: self
                .providers()
                .list()
                .map_err(|_| OperationError::Storage)?
                .providers,
            accounts: self
                .accounts()
                .list()
                .map_err(|_| OperationError::Storage)?
                .accounts
                .into_iter()
                .map(|a| AccountSummary {
                    id: a.id,
                    provider_id: a.provider_id,
                    name: redact_log_text(&a.name),
                    enabled: a.enabled,
                })
                .collect(),
        })
    }
}
fn reject_links(path: &Path) -> Result<(), OperationError> {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(OperationError::Storage);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err(OperationError::Storage);
            }
        }
        if meta.is_dir() {
            for child in std::fs::read_dir(path).map_err(|_| OperationError::Storage)? {
                reject_links(&child.map_err(|_| OperationError::Storage)?.path())?;
            }
        }
    }
    Ok(())
}
impl CheckinOperations {
    fn storage(&self, source: &ConfigSource) -> Result<Storage, OperationError> {
        let mut cache = self.storage.lock().map_err(|_| OperationError::Storage)?;
        if let Some(storage) = cache.as_ref() {
            return Ok(storage.clone());
        }
        let storage = match source {
            ConfigSource::Benchmark(layout) => Storage {
                db: DbAccess::Pool(layout.main_pool().map_err(|_| OperationError::Storage)?),
                crypto: layout.path("crypto/checkin"),
                locks: Some(layout.path("locks")),
            },
            ConfigSource::Local => Storage {
                db: DbAccess::Pool(match database::get_pool() {
                    Some(pool) => pool.clone(),
                    None => database::initialize_app_pool().map_err(|_| OperationError::Storage)?,
                }),
                crypto: CheckinService::default_checkin_dir()
                    .map_err(|_| OperationError::Storage)?,
                locks: None,
            },
            ConfigSource::Fixture { registry, .. } => {
                if !registry.is_absolute() {
                    return Err(OperationError::Storage);
                }
                let root = registry.parent().ok_or(OperationError::Storage)?;
                let canonical = root.canonicalize().map_err(|_| OperationError::Storage)?;
                let database_path = canonical.join("checkin.db");
                let crypto = canonical.join("checkin-crypto");
                let home = canonical.join("checkin-migration-home");
                let locks = canonical.join("checkin-locks");
                for path in [&database_path, &crypto, &home, &locks] {
                    reject_links(path)?;
                }
                std::fs::create_dir_all(&home).map_err(|_| OperationError::Storage)?;
                if std::fs::read_dir(&home)
                    .map_err(|_| OperationError::Storage)?
                    .next()
                    .is_some()
                {
                    return Err(OperationError::Storage);
                }
                let pool = database::create_pool(&database_path, None)
                    .map_err(|_| OperationError::Storage)?;
                {
                    let conn = pool.get().map_err(|_| OperationError::Storage)?;
                    database::migrations::run_all_migrations(&conn, &home)
                        .map_err(|_| OperationError::Storage)?;
                }
                Storage {
                    db: DbAccess::Pool(pool),
                    crypto,
                    locks: Some(locks),
                }
            }
        };
        *cache = Some(storage.clone());
        Ok(storage)
    }
    fn run_operation(
        &self,
        source: &ConfigSource,
        operation: Operation,
    ) -> (Result<Outcome, OperationError>, Option<ManagementSnapshot>) {
        if let Operation::Extended(ExtendedCommand::Import { session, overwrite }) = operation {
            let outcome = self
                .commit_transfer(source, &session, overwrite)
                .and_then(|report| {
                    self.state
                        .lock()
                        .map_err(|_| OperationError::Storage)?
                        .extended = Some(Arc::new(report));
                    Ok(Outcome::Extended)
                });
            return (outcome, None);
        }
        let account_job = matches!(operation, Operation::Job(_));
        let exporting = matches!(
            operation,
            Operation::Extended(ExtendedCommand::Export(_) | ExtendedCommand::ExportStats(_))
        );
        let storage = if exporting {
            transfer::existing_export_storage(source)
        } else {
            validate_first_save(source, &operation).and_then(|()| self.storage(source))
        };
        let result = storage.as_ref().map_err(|e| *e).and_then(|storage| {
            tokio::runtime::Handle::try_current()
                .map_err(|_| OperationError::Interrupted)?
                .block_on(execute(storage, source, self, operation))
        });
        let snapshot = if exporting || account_job {
            None
        } else {
            storage.ok().and_then(|s| s.snapshot().ok())
        };
        (result, snapshot)
    }

    fn finish(
        &self,
        result: Result<Outcome, OperationError>,
        snapshot: Option<ManagementSnapshot>,
    ) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.busy = false;
        state.result = Some(result);
        if snapshot.is_some() {
            state.snapshot = snapshot;
        }
        self.updates.send_replace(Arc::new(state.clone()));
    }
}
struct Pending {
    owner: Arc<CheckinOperations>,
    finished: bool,
}
impl Drop for Pending {
    fn drop(&mut self) {
        if !self.finished {
            self.owner.finish(Err(OperationError::Interrupted), None);
        }
    }
}
impl Services {
    #[cfg(any(test, feature = "native-checkin-fixture"))]
    pub(crate) fn with_checkin_loopback_fixture(mut self) -> Self {
        self.checkin_operations = Arc::new(CheckinOperations {
            loopback_fixture: true,
            ..Default::default()
        });
        self
    }
    pub fn checkin_operation_state(&self) -> Arc<OperationState> {
        self.checkin_operations.updates.borrow().clone()
    }
    pub fn observe_checkin(&self) -> watch::Receiver<Arc<OperationState>> {
        self.checkin_operations.updates.subscribe()
    }
    pub fn start_checkin(
        &self,
        key: RequestKey,
        operation: Operation,
    ) -> Result<(), OperationError> {
        if EnvironmentPolicy::Independent
            .admit(&key.environment)
            .is_err()
        {
            return Err(OperationError::Unsupported);
        }
        let owner = self.checkin_operations.clone();
        {
            let mut state = owner.state.lock().map_err(|_| OperationError::Storage)?;
            if state.busy {
                return Err(OperationError::Busy);
            }
            if matches!(
                operation,
                Operation::Extended(
                    ExtendedCommand::Import { .. }
                        | ExtendedCommand::Export(_)
                        | ExtendedCommand::ExportStats(_)
                )
            ) {
                state.snapshot = None;
            }
            state.busy = true;
            state.result = None;
            state.created_account = None;
            state.extended = None;
            state.environment = Some(key.environment.clone());
            owner.updates.send_replace(Arc::new(state.clone()));
        }
        let pending = Pending {
            owner: owner.clone(),
            finished: false,
        };
        let source = self.source.clone();
        let monitoring = self.monitoring.clone();
        self.executor
            .job(key, move |_, _| {
                let mut pending = pending;
                let (outcome, snapshot) = owner.run_operation(&source, operation);
                monitoring.terminal(
                    &source,
                    "checkin",
                    if outcome.is_ok() {
                        "checkin.operation.completed"
                    } else {
                        "checkin.operation.failed"
                    },
                    outcome.is_err(),
                );
                owner.finish(outcome, snapshot);
                pending.finished = true;
                match outcome {
                    Ok(value) => Completion::Success(value),
                    Err(error) => Completion::Failed(error),
                }
            })
            .map(|_| ())
            .map_err(|_| OperationError::Interrupted)
    }
}
/// Check creation against the existing local database before opening a writer.
fn validate_first_save(source: &ConfigSource, operation: &Operation) -> Result<(), OperationError> {
    match operation {
        Operation::Job(job) => job.revalidate(source),
        Operation::AddBuiltin(id) => {
            get_builtin_provider_by_id(id).ok_or(OperationError::Invalid)?;
            database_path(source).map_err(|_| OperationError::Storage)?;
            Ok(())
        }
        Operation::AddProvider(request) => valid_provider(&request.name, &request.base_url),
        Operation::AddAccount(request, target) => {
            if request.name.trim().is_empty() {
                return Err(OperationError::Invalid);
            }
            valid_cookies(&request.cookies_json)?;
            let path = database_path(source)
                .map_err(|_| OperationError::Storage)?
                .ok_or(OperationError::Invalid)?;
            let conn = open_reader(&path).map_err(|_| OperationError::Storage)?;
            let provider = checkin_repo::get_provider_by_id(&conn, &request.provider_id)
                .map_err(|_| OperationError::Storage)?
                .ok_or(OperationError::Invalid)?;
            if !target.available() || EnrollmentTarget::capture(&provider) != *target {
                return Err(OperationError::TargetsChanged);
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn valid_provider(name: &str, url: &str) -> Result<(), OperationError> {
    if name.trim().is_empty() || provider_url(url).is_none() {
        return Err(OperationError::Invalid);
    }
    Ok(())
}

fn provider_url(url: &str) -> Option<reqwest::Url> {
    reqwest::Url::parse(url).ok().filter(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
    })
}

pub(super) fn enrollment_origin(provider: &CheckinProvider) -> Option<String> {
    let origin = provider_url(&provider.base_url)?.origin();
    let validation = ccr_checkin::WafCookieManager::policy_for_provider(provider)
        .and_then(|policy| policy.validation_path);
    let topup = ccr_checkin::builtin_providers::resolve_builtin_for_provider(provider)
        .and_then(|site| site.cdk_config)
        .and_then(|config| config.topup_path);
    // 请求层直接拼接字符串。URL::join 会掩盖旧库路径缺斜杠造成的主机变化。
    let base = provider.base_url.trim_end_matches('/');
    for path in [
        Some(provider.checkin_path.as_str()),
        Some(provider.balance_path.as_str()),
        Some(provider.user_info_path.as_str()),
        validation.as_deref(),
        topup.as_deref(),
    ]
    .into_iter()
    .flatten()
    .filter(|path| !path.is_empty())
    {
        let url = reqwest::Url::parse(&format!("{base}{path}")).ok()?;
        if !path.starts_with('/')
            || url.origin() != origin
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return None;
        }
    }
    Some(origin.ascii_serialization())
}

fn valid_cookies(secret: &ccr_core::Secret) -> Result<(), OperationError> {
    CookieCredentials::from_json(secret.expose(), String::new())
        .map_err(|_| OperationError::Invalid)?;
    Ok(())
}
fn service_error(error: ccr_checkin::CheckinServiceError) -> OperationError {
    match error.error_code() {
        "waf_blocked" | "cf_blocked" => OperationError::Challenge,
        "cookie_expired" => OperationError::Credentials,
        _ => OperationError::Network,
    }
}
fn service_for_account(
    storage: &Storage,
    source: &ConfigSource,
    owner: &CheckinOperations,
    id: &str,
) -> Result<CheckinService, OperationError> {
    let (_, provider) = network_target(storage, source, id)?;
    service_for_provider(storage, source, owner, provider)
}

fn network_target(
    storage: &Storage,
    source: &ConfigSource,
    id: &str,
) -> Result<(CheckinAccount, CheckinProvider), OperationError> {
    if source.is_benchmark() {
        return Err(OperationError::FixtureNetwork);
    }
    let account = storage
        .accounts()
        .get(id)
        .map_err(|_| OperationError::Invalid)?;
    let provider = storage
        .providers()
        .get(&account.provider_id)
        .map_err(|_| OperationError::Invalid)?;
    Ok((account, provider))
}

fn service_for_provider(
    storage: &Storage,
    source: &ConfigSource,
    owner: &CheckinOperations,
    provider: CheckinProvider,
) -> Result<CheckinService, OperationError> {
    storage.require_existing_crypto()?;
    if source.is_fixture() {
        #[cfg(any(test, feature = "native-checkin-fixture"))]
        if owner.loopback_fixture {
            let service = CheckinService::with_loopback_fixture(
                storage.crypto.clone(),
                storage.db.clone(),
                provider,
            )
            .map_err(|_| OperationError::FixtureNetwork)?;
            return Ok(service);
        }
        let _ = owner;
        return Err(OperationError::FixtureNetwork);
    }
    Ok(CheckinService::with_db_for_provider(
        storage.crypto.clone(),
        storage.db.clone(),
        provider,
    ))
}

fn provider_add_error(error: ccr_checkin::provider_manager::ProviderError) -> OperationError {
    match error {
        ccr_checkin::provider_manager::ProviderError::AlreadyExists(_) => {
            OperationError::DuplicateProvider
        }
        _ => OperationError::Storage,
    }
}

async fn execute(
    storage: &Storage,
    source: &ConfigSource,
    owner: &CheckinOperations,
    operation: Operation,
) -> Result<Outcome, OperationError> {
    let providers = storage.providers();
    let accounts = storage.accounts();
    let outcome = match operation {
        Operation::Manage => Outcome::Loaded,
        Operation::Job(job) => {
            let report = jobs::run_job(storage, source, owner, job).await;
            owner
                .state
                .lock()
                .map_err(|_| OperationError::Storage)?
                .last_job = Some(Arc::new(report));
            Outcome::JobFinished
        }
        Operation::Extended(command) => {
            let result = extended::execute_extended(storage, source, owner, command).await?;
            owner
                .state
                .lock()
                .map_err(|_| OperationError::Storage)?
                .extended = Some(Arc::new(result));
            Outcome::Extended
        }
        Operation::AddBuiltin(id) => {
            providers.add_builtin(&id).map_err(provider_add_error)?;
            Outcome::Saved
        }
        Operation::AddProvider(request) => {
            providers
                .add_distinct(&request.into_provider())
                .map_err(provider_add_error)?;
            Outcome::Saved
        }
        Operation::UpdateProvider(id, request) => {
            let old = providers.get(&id).map_err(|_| OperationError::Invalid)?;
            valid_provider(
                request.name.as_deref().unwrap_or(&old.name),
                request.base_url.as_deref().unwrap_or(&old.base_url),
            )?;
            providers
                .update(&id, request)
                .map_err(|_| OperationError::Invalid)?;
            Outcome::Saved
        }
        Operation::DeleteProvider(id) => {
            use ccr_checkin::provider_manager::ProviderError;
            providers.delete(&id, false).map_err(|error| match error {
                ProviderError::HasAccounts(_) => OperationError::ProviderInUse,
                _ => OperationError::Storage,
            })?;
            Outcome::Deleted
        }
        Operation::AddAccount(request, target) => {
            let account = storage.scoped(|| {
                storage.guard_crypto_initialization()?;
                use ccr_checkin::account_manager::AccountError;
                accounts
                    .create_checked(request, |p| EnrollmentTarget::capture(p) == target)
                    .map_err(|error| match error {
                        AccountError::ProviderNotFound(_) => OperationError::Invalid,
                        AccountError::ProviderChanged => OperationError::TargetsChanged,
                        _ => OperationError::Storage,
                    })
            })?;
            owner
                .state
                .lock()
                .map_err(|_| OperationError::Storage)?
                .created_account = Some(account.id);
            Outcome::Saved
        }
        Operation::UpdateAccount(id, request) => {
            if request.name.as_deref().is_some_and(|s| s.trim().is_empty()) {
                return Err(OperationError::Invalid);
            }
            if let Some(secret) = &request.cookies_json {
                valid_cookies(secret)?;
            }
            storage.scoped(|| {
                if request.cookies_json.is_some() {
                    storage.require_existing_crypto()?;
                }
                accounts
                    .update(&id, request)
                    .map_err(|_| OperationError::Storage)
            })?;
            Outcome::Saved
        }
        Operation::DeleteAccount(id) => {
            accounts.delete(&id).map_err(|_| OperationError::Storage)?;
            Outcome::Deleted
        }
        operation @ (Operation::Checkin(_) | Operation::Balance(_)) => {
            let (id, checkin) = match operation {
                Operation::Checkin(id) => (id, true),
                Operation::Balance(id) => (id, false),
                _ => return Err(OperationError::Invalid),
            };
            let service = service_for_account(storage, source, owner, &id)?;
            if checkin {
                let result = service.checkin(&id).await.map_err(service_error)?;
                if result.status == CheckinStatus::Failed {
                    match result.error_code.as_deref() {
                        Some("waf_blocked" | "cf_blocked") => {
                            return Err(OperationError::Challenge);
                        }
                        Some("cookie_expired") => return Err(OperationError::Credentials),
                        _ => {}
                    }
                }
                Outcome::Checked(result.status)
            } else {
                service.query_balance(&id).await.map_err(service_error)?;
                Outcome::BalanceUpdated
            }
        }
    };
    Ok(outcome)
}

#[cfg(test)]
mod tests;
