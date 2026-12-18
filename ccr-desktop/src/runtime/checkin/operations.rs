//! App-owned Check-in mutations; all storage, encryption and HTTP are domain-owned.
use super::*;
use ccr_app::environments::EnvironmentPolicy;
mod credentials;
mod crypto_guard;
mod human;
mod jobs;
mod notifications;
mod sampling;
mod scheduler;
#[path = "transfer.rs"]
mod transfer;
pub use credentials::{AccountCredentials, Enrollment};
pub use jobs::{
    AccountJob, BalanceRefresh, JobAction, JobCounts, JobItem, JobReport, JobScope, JobStatus,
    JobTarget, MAX_JOB_TARGETS,
};
#[path = "extended.rs"]
mod extended;
use ccr_app::runtime::Completion;
use ccr_checkin::account_manager::AccountError;
pub use ccr_checkin::account_manager::{AccountChange, AccountIdentity, AccountVersion};
use ccr_checkin::builtin_providers::get_builtin_provider_by_id;
use ccr_checkin::notifications::{
    Request as NotificationRequest, Settings as NotificationSettings,
};
use ccr_checkin::protocol::{ProviderAction, ProviderCapabilities};
use ccr_checkin::provider_manager::ProviderError;
use ccr_checkin::{AccountManager, CheckinService, ProviderManager};
use ccr_db::{
    database::{self, DbAccess},
    models::checkin::*,
};
pub use extended::{
    ChangeTarget, CredentialTarget, ExtendedCommand, ExtendedReport, InspectionCommand,
    InspectionReport,
};
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

pub enum Operation {
    Daily(chrono::DateTime<chrono::Local>),
    Notifications(NotificationSettings, NotificationSettings),
    Schedule(
        Arc<ccr_checkin::schedule::Preview>,
        ccr_checkin::schedule::Edit,
    ),
    Manage,
    Job(AccountJob),
    BalancePolicy(ccr_checkin::balance_policy::ThresholdEdit),
    BalancePlan(ccr_checkin::balance_policy::ScheduleEdit),
    AdvanceBalancePlan(ccr_checkin::balance_policy::Plan),
    Extended(ExtendedCommand),
    AddBuiltin(String),
    AddProvider(CreateProviderRequest),
    UpdateProvider(EnrollmentTarget, Box<UpdateProviderRequest>, usize),
    DeleteProvider(EnrollmentTarget),
    AddAccount(CreateAccountRequest, EnrollmentTarget),
    AddToken(ccr_checkin::access::TokenEnrollment, EnrollmentTarget),
    ForgetToken(CredentialTarget),
    EditAccount(UpdateAccountRequest, Box<AccountReview>),
    Checkin(String),
    Balance(String),
}

pub struct AccountReview {
    pub token: Option<ccr_core::Secret>,
    pub initial: CheckinAccountRow,
    pub revision: Option<String>,
    pub profile: Option<ccr_checkin::AccountProfile>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperationError {
    TooManyTargets,
    Storage,
    Incompatible,
    BackupFailed,
    MigrationFailed,
    Invalid,
    Busy,
    Unsupported,
    FixtureNetwork,
    FixturePath,
    Interrupted,
    ProviderInUse,
    ProviderUnavailable,
    VerificationCookies,
    CdkConfiguration,
    DuplicateProvider,
    BalanceUnit(ccr_checkin::BalanceUnitError),
    Network,
    ProviderResponse,
    Challenge,
    PendingConfirmation,
    Temporary,
    Credentials,
    TokenInvalid,
    ProfileDenied,
    Browser,
    CryptoKeyUnavailable,
    ImportCredentials,
    ImportConflict,
    ImportInvalid,
    ImportAssociation,
    NoBackup,
    RestoreConflict,
    PickerUnavailable,
    ExportDestinationExists,
    ExportFailed,
    TargetsChanged,
}

impl From<CheckinError> for OperationError {
    fn from(error: CheckinError) -> Self {
        match error {
            CheckinError::Incompatible => Self::Incompatible,
            CheckinError::Unsupported => Self::Unsupported,
            CheckinError::Storage => Self::Storage,
        }
    }
}

impl From<database::checkin_compat::CompatibilityError> for OperationError {
    fn from(error: database::checkin_compat::CompatibilityError) -> Self {
        use database::checkin_compat::CompatibilityError as Error;
        match error {
            Error::Storage(_) => Self::Storage,
            Error::Conflict => Self::TargetsChanged,
            Error::Incompatible => Self::Incompatible,
            Error::BackupFailed(_) => Self::BackupFailed,
            Error::MigrationFailed(_) => Self::MigrationFailed,
            Error::KeyUnavailable => Self::CryptoKeyUnavailable,
        }
    }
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
    BalanceRecent,
    NoBalanceTargets,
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
    repaired: std::collections::HashMap<String, CredentialRepair>,
    pub inbox_error: bool,
    observations: std::collections::HashMap<String, (EnrollmentTarget, ProviderCapabilities)>,
    pub busy: bool,
    background: bool,
    pub foreground_revision: u64,
    pub background_revision: u64,
    pub schedule_paused: bool,
    pub last_job: Option<Arc<JobReport>>,
    pub background_job: Option<Arc<JobReport>>,
    other_background_job: Option<Arc<JobReport>>,
    pub environment: Option<EnvironmentId>,
    pub result: Option<Result<Outcome, OperationError>>,
    pub created_account: Option<String>,
    pub created_identity: Option<AccountIdentity>,
    pub snapshot: Option<ManagementSnapshot>,
    pub extended: Option<Arc<ExtendedReport>>,
}
#[derive(Clone)]
struct CredentialRepair {
    attempt: ccr_checkin::record_manager::Recovery,
    before: AccountIdentity,
}

impl CredentialRepair {
    fn current(&self, row: &CheckinAccountRow) -> bool {
        row.recovery
            .as_ref()
            .is_some_and(|attempt| attempt.same_attempt(&self.attempt))
            && self.attempt.permits(&row.version.identity)
    }
}

impl OperationState {
    pub fn replaces_repair_link(&self, row: &CheckinAccountRow) -> bool {
        self.repaired.get(&row.id).is_some_and(|repair| {
            repair.attempt.replaces_repair_link()
                && repair.before == row.version.identity
                && row
                    .recovery
                    .as_ref()
                    .is_some_and(|r| r.same_attempt(&repair.attempt))
        })
    }

    pub fn repaired(
        &self,
        row: &CheckinAccountRow,
        before: Option<&AccountIdentity>,
    ) -> Option<&ccr_checkin::record_manager::Recovery> {
        let repair = self.repaired.get(&row.id)?;
        (repair.current(row) && before.is_none_or(|source| source == &repair.before))
            .then_some(&repair.attempt)
    }

    fn store_job(&mut self, report: JobReport) {
        let slot = if self.background {
            // 两类计时器各保留最新一批。进度更新只替换同源回执。
            if self
                .background_job
                .as_ref()
                .is_some_and(|old| old.action != report.action)
            {
                self.other_background_job = self.background_job.take();
            }
            &mut self.background_job
        } else {
            &mut self.last_job
        };
        *slot = Some(Arc::new(report));
    }

    pub(crate) fn foreground_busy(&self) -> bool {
        self.busy && !self.background
    }

    pub(crate) fn report(&self, background: Option<JobAction>) -> Option<&Arc<JobReport>> {
        match background {
            None => self.last_job.as_ref(),
            Some(action) => self
                .background_job
                .iter()
                .chain(&self.other_background_job)
                .find(|r| r.action == action),
        }
    }

    pub(crate) fn running_background_action(&self) -> Option<JobAction> {
        self.background_job
            .as_ref()
            .filter(|r| self.background && r.counts().completed < r.items.len())
            .map(|r| r.action)
    }

    /// Observations only apply to the exact provider revision used for the request.
    pub fn provider_status(&self, target: &EnrollmentTarget) -> ProviderCapabilities {
        self.observations
            .get(&target.id)
            .filter(|(saved, _)| saved == target)
            .map_or(target.capabilities, |(_, caps)| *caps)
    }
}
pub struct CheckinOperations {
    notifications: tokio::sync::broadcast::Sender<NotificationRequest>,
    dispatched: Mutex<ccr_checkin::schedule::DispatchHistory>,
    schedule_changes: watch::Sender<()>,
    plan_changes: watch::Sender<()>,
    state: Mutex<OperationState>,
    updates: watch::Sender<Arc<OperationState>>,
    storage: Mutex<Option<Storage>>,
    #[cfg(test)]
    balance_at: Mutex<Option<chrono::DateTime<chrono::Utc>>>,
    #[cfg(any(test, feature = "native-checkin-fixture"))]
    loopback_fixture: bool,
    #[cfg(test)]
    browser: Option<human::Browser>,
}
impl Default for CheckinOperations {
    fn default() -> Self {
        Self {
            notifications: tokio::sync::broadcast::channel(32).0,
            dispatched: Mutex::default(),
            schedule_changes: watch::channel(()).0,
            plan_changes: watch::channel(()).0,
            state: Mutex::new(OperationState::default()),
            updates: watch::channel(Arc::new(OperationState::default())).0,
            storage: Mutex::new(None),
            #[cfg(test)]
            balance_at: Mutex::new(None),
            #[cfg(any(test, feature = "native-checkin-fixture"))]
            loopback_fixture: false,
            #[cfg(test)]
            browser: None,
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
    fn provider_for_write(&self, id: &str) -> Result<CheckinProvider, OperationError> {
        // 在同一读快照检查版本和提供商，防止新版改列被误报为输入错误。实际写入仍在写锁内复核。
        self.db
            .transaction(|tx| {
                if let Err(error) = database::checkin_compat::validate_writer(tx) {
                    return Ok(Err(error.into()));
                }
                Ok(checkin_repo::get_provider_by_id(tx, id)?.ok_or(OperationError::Invalid))
            })
            .map_err(|_| OperationError::Storage)?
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
                    name: redact_provider_feedback(&a.name),
                    enabled: a.enabled,
                })
                .collect(),
        })
    }
}
pub fn checkin_export_records_csv(
    services: &Services,
    key: RequestKey,
    path: PathBuf,
    csv: String,
) -> Result<TaskSubscription<(), OperationError>, AdmissionError> {
    let local = EnvironmentPolicy::Independent
        .admit(&key.environment)
        .is_ok();
    let source = services.source.clone();
    services.executor.read(key, move |cancel, _| {
        if !local {
            return Err(OperationError::Unsupported);
        }
        if cancel.is_cancelled() {
            return Err(OperationError::Interrupted);
        }
        transfer::write_csv_export(&source, &path, &csv)
    })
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
    fn balance_now(&self) -> chrono::DateTime<chrono::Utc> {
        #[cfg(test)]
        if let Some(at) = *self
            .balance_at
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            return at;
        }
        chrono::Utc::now()
    }

    fn balance_recent(
        &self,
        account: &CheckinAccount,
        provider: &CheckinProvider,
    ) -> Result<bool, OperationError> {
        if !account.enabled || !provider.enabled {
            return Err(OperationError::ProviderUnavailable);
        }
        Ok(ccr_checkin::balance_policy::recent(
            account.last_balance_check_at,
            self.balance_now(),
        ))
    }

    fn invalidate_verification(&self, id: &str) {
        if let Ok(mut state) = self.state.lock()
            && let Some((target, caps)) = state.observations.get_mut(id)
        {
            caps.verification = target.capabilities.verification;
        }
    }

    fn observe_provider(&self, target: &EnrollmentTarget, action: ProviderAction, success: bool) {
        if let Ok(mut state) = self.state.lock() {
            let mut caps = state.provider_status(target);
            caps.observe(action, success);
            state
                .observations
                .insert(target.id.clone(), (target.clone(), caps));
        }
    }

    fn observe_checkin(&self, target: &EnrollmentTarget, status: CheckinStatus) {
        // 本地已有记录和被跳过的动作均不能作为接口实测。
        if matches!(status, CheckinStatus::Success | CheckinStatus::Failed) {
            self.observe_provider(
                target,
                ProviderAction::Checkin,
                status == CheckinStatus::Success,
            );
        }
    }

    fn observe_result(
        &self,
        target: &EnrollmentTarget,
        action: ProviderAction,
        result: Result<bool, &ccr_checkin::CheckinServiceError>,
    ) {
        use ccr_checkin::CheckinServiceError::{Api, BalanceUnit, Network, ProviderResponse};
        match result {
            Ok(verified) => self.observe_provider(target, action, verified),
            Err(Network(_) | Api(_) | BalanceUnit(_) | ProviderResponse { .. }) => {
                self.observe_provider(target, action, false)
            }
            // 密钥、数据库和本地配置均不能证明站点是否可用。
            Err(_) => {}
        }
    }
    fn storage(&self, source: &ConfigSource) -> Result<Storage, OperationError> {
        let mut cache = self.storage.lock().map_err(|_| OperationError::Storage)?;
        let paths = transfer::TransferPaths::capture(source)?;
        if existing_file(paths.database.clone())
            .map_err(|_| OperationError::Storage)?
            .is_none()
        {
            if cache.is_some() || source.is_benchmark() {
                return Err(OperationError::TargetsChanged);
            }
            database::checkin_compat::publish_initial_schema(&paths.database)?;
        }
        ccr_checkin::prepare_native_write(&paths.database, &paths.crypto)?;
        if let Some(storage) = cache.as_ref() {
            return Ok(storage.clone());
        }
        // 不把仅补齐签到列的数据库登记为已完成所有领域迁移的全局池。
        let pool = match source {
            ConfigSource::Benchmark(layout) => {
                layout.main_pool().map_err(|_| OperationError::Storage)?
            }
            ConfigSource::Local => {
                database::local_checkin_pool().map_err(|_| OperationError::Storage)?
            }
            ConfigSource::Fixture { .. } => {
                database::create_pool(&paths.database, None).map_err(|_| OperationError::Storage)?
            }
        };
        let storage = Storage {
            db: DbAccess::Pool(pool),
            crypto: paths.crypto,
            locks: paths.locks,
        };
        *cache = Some(storage.clone());
        Ok(storage)
    }
    fn retain_extended(&self, report: ExtendedReport) -> Result<(), OperationError> {
        self.state
            .lock()
            .map_err(|_| OperationError::Storage)?
            .extended = Some(Arc::new(report));
        Ok(())
    }

    fn run_operation(
        &self,
        source: &ConfigSource,
        operation: Operation,
    ) -> (Result<Outcome, OperationError>, Option<ManagementSnapshot>) {
        if let Operation::Extended(ExtendedCommand::Restore(point)) = operation {
            let outcome = transfer::restore(source, &point).and_then(|report| {
                self.retain_extended(report)?;
                Ok(Outcome::Extended)
            });
            return (outcome, None);
        }
        if let Operation::Extended(ExtendedCommand::Import { session, overwrite }) = operation {
            let outcome = self
                .commit_transfer(source, &session, overwrite)
                .and_then(|report| {
                    self.retain_extended(report)?;
                    Ok(Outcome::Extended)
                });
            return (outcome, None);
        }
        if matches!(operation, Operation::Manage) {
            let read = || match database_path(source).map_err(|_| OperationError::Storage)? {
                None => Ok(ManagementSnapshot::default()),
                Some(_) => transfer::existing_export_storage(source)?.snapshot(),
            };
            return match read() {
                Ok(snapshot) => (Ok(Outcome::Loaded), Some(snapshot)),
                Err(error) => (Err(error), None),
            };
        }
        let account_job = matches!(
            operation,
            Operation::Job(_) | Operation::AdvanceBalancePlan(_) | Operation::Daily(_)
        );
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
        if state.background {
            // 空的余额采样周期也会推进下次时间，但没有逐项回执。
            state.background_revision += 1;
        } else {
            state.foreground_revision += 1;
            self.schedule_changes.send_replace(());
            state.result = Some(result);
            if snapshot.is_some() {
                state.snapshot = snapshot;
            }
        }
        state.background = false;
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
        self.try_start_checkin(key, &mut Some(operation))
    }

    /// Take the reviewed operation only once the worker accepts it.
    pub(crate) fn try_start_checkin(
        &self,
        key: RequestKey,
        operation: &mut Option<Operation>,
    ) -> Result<(), OperationError> {
        self.submit_checkin(key, operation, false).map(drop)
    }

    /// Wait for this background job's own terminal, even if another job starts immediately.
    pub(crate) async fn run_background_checkin(
        &self,
        key: RequestKey,
        operation: Operation,
    ) -> Result<Outcome, OperationError> {
        if !matches!(
            operation,
            Operation::Job(_) | Operation::AdvanceBalancePlan(_) | Operation::Daily(_)
        ) {
            return Err(OperationError::Invalid);
        }
        let task = self.submit_checkin(key, &mut Some(operation), true)?;
        sampling::terminal(task).await
    }

    pub(crate) async fn wait_checkin_idle(&self) -> Result<(), OperationError> {
        let mut changes = self.observe_checkin();
        while changes.borrow_and_update().busy {
            changes
                .changed()
                .await
                .map_err(|_| OperationError::Interrupted)?;
        }
        Ok(())
    }

    fn submit_checkin(
        &self,
        key: RequestKey,
        operation: &mut Option<Operation>,
        background: bool,
    ) -> Result<TaskSubscription<Outcome, OperationError>, OperationError> {
        if EnvironmentPolicy::Independent
            .admit(&key.environment)
            .is_err()
        {
            return Err(OperationError::Unsupported);
        }
        let owner = &self.checkin_operations;
        let mut state = owner.state.lock().map_err(|_| OperationError::Storage)?;
        if state.busy {
            return Err(OperationError::Busy);
        }
        // 界面收到的忙碌状态可能落后。执行器接纳前不移交确认内容，也不复制其中的凭据。
        let (send, receive) = std::sync::mpsc::sync_channel::<(Pending, Operation)>(1);
        let environment = key.environment.clone();
        let source = self.source.clone();
        let monitoring = self.monitoring.clone();
        #[cfg(test)]
        let now = Some(self.checkin_now());
        let task = self
            .executor
            .job(key, move |cancel, _| {
                let Ok((mut pending, mut operation)) = receive.recv() else {
                    return Completion::Cancelled;
                };
                let owner = &pending.owner;
                if let Operation::Job(job) = &mut operation {
                    job.stop = cancel;
                    #[cfg(test)]
                    if let Some(d) = job.schedule.as_mut() {
                        d.clock = now;
                    }
                }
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
            .map_err(|_| OperationError::Interrupted)?;
        let accepted = operation.take().ok_or(OperationError::Invalid)?;
        let invalidate = matches!(
            accepted,
            Operation::Extended(
                ExtendedCommand::Import { .. }
                    | ExtendedCommand::Restore(_)
                    | ExtendedCommand::Export(_)
                    | ExtendedCommand::ExportStats(_)
            )
        );
        let pending = Pending {
            owner: owner.clone(),
            finished: false,
        };
        // 单次有缓冲投递不等待工作线程。投递失败时尚未发布忙碌，无需生成中断回执。
        if let Err(std::sync::mpsc::SendError((mut pending, rejected))) =
            send.send((pending, accepted))
        {
            pending.finished = true;
            *operation = Some(rejected);
            return Err(OperationError::Interrupted);
        }
        if invalidate {
            state.snapshot = None;
        }
        state.busy = true;
        state.background = background;
        // 定时任务只占用执行权，不清除尚未被前台消费的开户、签到或导入回执。
        if !background {
            state.result = None;
            state.created_account = None;
            state.created_identity = None;
            state.extended = None;
            state.environment = Some(environment);
        }
        owner.updates.send_replace(Arc::new(state.clone()));
        Ok(task)
    }
}
/// Check creation against the existing local database before opening a writer.
fn validate_first_save(source: &ConfigSource, operation: &Operation) -> Result<(), OperationError> {
    match operation {
        Operation::Schedule(plan, edit) => {
            plan.book
                .edited(edit)
                .map_err(|_| OperationError::Invalid)?;
            if database_path(source)?.is_none() && plan.book != Default::default() {
                return Err(OperationError::TargetsChanged);
            }
            Ok(())
        }
        Operation::EditAccount(request, review)
            if request.extra_config.is_some()
                || (review.revision.is_none()
                    && (review.token.is_some()
                        || request.cookies_json.is_some()
                        || request.api_user.is_some())) =>
        {
            Err(OperationError::TargetsChanged)
        }
        Operation::Job(job) => job.revalidate(source),
        Operation::AddBuiltin(id) => {
            get_builtin_provider_by_id(id).ok_or(OperationError::Invalid)?;
            database_path(source).map_err(|_| OperationError::Storage)?;
            Ok(())
        }
        Operation::AddProvider(request) => custom_provider(request.clone()).map(|_| ()),
        Operation::AddAccount(_, target) | Operation::AddToken(_, target) => {
            let provider_id = match operation {
                Operation::AddAccount(request, _)
                    if !request.name.trim().is_empty()
                        && !ccr_checkin::access::contains_token(&request.name)
                        && !ccr_checkin::access::contains_token(&request.extra_config) =>
                {
                    CheckinService::validate_enrollment(&request.cookies_json, &request.api_user)
                        .map_err(|_| OperationError::Invalid)?;
                    &request.provider_id
                }
                Operation::AddToken(request, _)
                    if request.valid() && target.token_supported && target.enabled =>
                {
                    &request.provider_id
                }
                _ => return Err(OperationError::Invalid),
            };
            let path = database_path(source)
                .map_err(|_| OperationError::Storage)?
                .ok_or(OperationError::Invalid)?;
            let conn = open_reader(&path)?;
            let provider = checkin_repo::get_provider_by_id(&conn, provider_id)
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

fn custom_provider(request: CreateProviderRequest) -> Result<CheckinProvider, OperationError> {
    use ccr_checkin::protocol::{normalized_address, validated_origin};
    let mut provider = request.into_provider();
    provider.name = provider.name.trim().to_owned();
    provider.base_url = normalized_address(&provider.base_url).ok_or(OperationError::Invalid)?;
    if provider.name.is_empty()
        || provider.name.chars().any(char::is_control)
        || provider.builtin_id.is_some()
        || validated_origin(&provider).is_none()
        || ccr_checkin::builtin_providers::CatalogBinding::inspect(&provider).requires_review()
    {
        return Err(OperationError::Invalid);
    }
    Ok(provider)
}

fn valid_cookies(secret: &ccr_core::Secret) -> Result<(), OperationError> {
    if ccr_checkin::access::contains_token(secret.expose()) {
        return Err(OperationError::TokenInvalid);
    }
    CookieCredentials::from_json(secret.expose(), String::new())
        .map_err(|_| OperationError::Invalid)?;
    Ok(())
}
fn service_error(error: ccr_checkin::CheckinServiceError) -> OperationError {
    use ccr_checkin::CheckinServiceError::*;
    match &error {
        Provider(_) => return OperationError::ProviderUnavailable,
        Account(_) => return OperationError::TargetsChanged,
        Record(_) | Balance(_) | Database(_) => return OperationError::Storage,
        InvalidCredentials => return OperationError::Credentials,
        ProviderResponse {
            code: "api_error", ..
        } => return OperationError::ProviderResponse,
        BalanceUnit(issue) => return OperationError::BalanceUnit(*issue),
        _ => {}
    }
    match error.error_code() {
        "waf_blocked" | "cf_blocked" => OperationError::Challenge,
        "temporary" => OperationError::Temporary,
        "cookie_expired" => OperationError::Credentials,
        "token_invalid" => OperationError::TokenInvalid,
        "profile_denied" => OperationError::ProfileDenied,
        "crypto_error" => OperationError::CryptoKeyUnavailable,
        _ => OperationError::Network,
    }
}
fn service_for_account(
    storage: &Storage,
    source: &ConfigSource,
    owner: &CheckinOperations,
    account: &CheckinAccount,
    provider: CheckinProvider,
) -> Result<(CheckinService, EnrollmentTarget), OperationError> {
    let identity = AccountIdentity::capture(account, Some(&provider));
    let target = EnrollmentTarget::capture(&provider);
    Ok((
        service_for_provider(storage, source, owner, provider)?.with_account_identity(identity),
        target,
    ))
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
    pinned_transport(storage, source, owner, provider)
}

fn pinned_transport(
    storage: &Storage,
    source: &ConfigSource,
    owner: &CheckinOperations,
    provider: CheckinProvider,
) -> Result<CheckinService, OperationError> {
    if source.is_benchmark() {
        return Err(OperationError::FixtureNetwork);
    }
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

fn update_account(
    storage: &Storage,
    request: UpdateAccountRequest,
    review: AccountReview,
) -> Result<Option<CredentialRepair>, OperationError> {
    let AccountReview {
        token,
        initial,
        revision,
        profile,
    } = review;
    if request
        .name
        .as_deref()
        .is_some_and(ccr_checkin::access::contains_token)
        || profile
            .as_ref()
            .is_some_and(|p| ccr_checkin::access::contains_token(&p.initial_config()))
        || request
            .api_user
            .as_deref()
            .is_some_and(ccr_checkin::access::contains_token)
    {
        return Err(OperationError::TokenInvalid);
    }
    if request.name.as_deref().is_some_and(|s| s.trim().is_empty()) {
        return Err(OperationError::Invalid);
    }
    if let Some(secret) = &request.cookies_json {
        valid_cookies(secret)?;
    }
    if request.extra_config.is_some()
        || revision.is_none()
            && (token.is_some() || request.cookies_json.is_some() || request.api_user.is_some())
    {
        return Err(OperationError::TargetsChanged);
    }
    // 只承认此编辑器实际替换的凭据，不能用重新读取到的任意版本替代保存回执。
    let replacement = initial.today == ccr_checkin::record_manager::AccountDay::Credentials
        && request.api_user.is_none()
        && request.enabled.is_none()
        && (request.cookies_json.is_some() || token.is_some());
    let mut site = None;
    let saved = storage.scoped(|| {
        let manager = storage.accounts();
        let patch = profile.map(|next| ccr_checkin::ProfileEdit {
            previous: initial.version.clone(),
            next,
        });
        let changed_name = request.name.is_some();
        let changed_enabled = request.enabled.is_some();
        manager
            .update_with_token(&initial.id, request, patch, token, |account, provider| {
                if replacement && initial.version.identity.matches(account, provider) {
                    site = Some(provider.clone());
                }
                account.created_at == initial.created
                    && (!initial.version.uses_token
                        || initial.version.identity.matches(account, provider))
                    && provider.id == initial.provider_id
                    && (!changed_name || initial.version.matches_name(&account.name))
                    && (!changed_enabled || account.enabled == initial.enabled)
                    && revision
                        .is_none_or(|expected| credentials::revision(account, provider) == expected)
            })
            .map_err(|error| match error {
                AccountError::Compatibility(error) => error.into(),
                AccountError::CryptoError(_) => OperationError::CryptoKeyUnavailable,
                AccountError::NotFound(_) | AccountError::Changed => OperationError::TargetsChanged,
                _ => OperationError::Storage,
            })
    })?;
    Ok(initial.recovery.zip(site).and_then(|(attempt, provider)| {
        let before = initial.version.identity;
        let after = AccountIdentity::capture(&saved, Some(&provider));
        Some(CredentialRepair {
            attempt: attempt.after_repair(&before, after)?,
            before,
        })
    }))
}

fn account_write_error(error: AccountError) -> OperationError {
    match error {
        AccountError::Compatibility(error) => error.into(),
        AccountError::CryptoError(_) => OperationError::CryptoKeyUnavailable,
        AccountError::ProviderNotFound(_) | AccountError::InvalidConfig => OperationError::Invalid,
        AccountError::ProviderChanged | AccountError::Changed | AccountError::NotFound(_) => {
            OperationError::TargetsChanged
        }
        _ => OperationError::Storage,
    }
}

fn provider_add_error(error: ProviderError) -> OperationError {
    match error {
        ProviderError::Compatibility(error) => error.into(),
        ProviderError::Invalid => OperationError::Invalid,
        ProviderError::Changed | ProviderError::NotFound(_) => OperationError::TargetsChanged,
        ProviderError::HasAccounts(_) => OperationError::ProviderInUse,
        ProviderError::AlreadyExists(_) => OperationError::DuplicateProvider,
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
        Operation::Daily(now) => {
            if let Some(request) = ccr_checkin::notifications::Summary::close(&storage.db, now)? {
                let _ = owner.notifications.send(request);
            }
            Outcome::Saved
        }
        Operation::Notifications(previous, next) => {
            previous.save(&storage.db, next)?;
            Outcome::Saved
        }
        Operation::Schedule(plan, edit) => {
            plan.book
                .save(&storage.db, &edit)
                .map_err(|error| match error {
                    AccountError::Changed => OperationError::TargetsChanged,
                    AccountError::Compatibility(error) => error.into(),
                    AccountError::InvalidConfig => OperationError::Invalid,
                    _ => OperationError::Storage,
                })?;
            Outcome::Saved
        }
        Operation::Manage => Outcome::Loaded,
        Operation::BalancePolicy(edit) => {
            edit.save(&storage.db)?;
            Outcome::Saved
        }
        Operation::BalancePlan(edit) => {
            edit.save(&storage.db, owner.balance_now())?;
            owner.plan_changes.send_replace(());
            Outcome::Saved
        }
        Operation::AdvanceBalancePlan(due) => {
            due.claim(&storage.db, owner.balance_now())?;
            Outcome::NoBalanceTargets
        }
        Operation::Job(mut job) => {
            if let Some(due) = &job.periodic {
                job.periodic = Some(due.claim(&storage.db, owner.balance_now())?);
            }
            let dispatch = job.schedule.clone();
            if let Some(plan) = &dispatch {
                let seen = owner
                    .dispatched
                    .lock()
                    .map_err(|_| OperationError::Storage)?;
                if plan.permits.values().any(|current| seen.contains(current)) {
                    return Err(OperationError::TargetsChanged);
                }
            }
            let report = jobs::run_job(storage, source, owner, job).await;
            let at = chrono::Utc::now();
            #[cfg(test)]
            let at = dispatch
                .as_ref()
                .and_then(|d| d.clock)
                .map_or(at, |t| t.to_utc());
            let inbox_error = notifications::record(&storage.db, owner, &report, at).is_err();
            if let Some(dispatch) = dispatch {
                let mut history = owner
                    .dispatched
                    .lock()
                    .map_err(|_| OperationError::Storage)?;
                dispatch.record(&report, &mut history);
            }
            let mut state = owner.state.lock().map_err(|_| OperationError::Storage)?;
            state.inbox_error = inbox_error;
            state.store_job(report);
            Outcome::JobFinished
        }
        Operation::Extended(command) => {
            let result = extended::execute_extended(storage, source, owner, command).await?;
            owner.retain_extended(result)?;
            Outcome::Extended
        }
        Operation::AddBuiltin(id) => {
            providers.add_builtin(&id).map_err(provider_add_error)?;
            Outcome::Saved
        }
        Operation::AddProvider(request) => {
            providers
                .add_distinct(&custom_provider(request)?)
                .map_err(provider_add_error)?;
            Outcome::Saved
        }
        Operation::UpdateProvider(target, request, linked) => {
            providers
                .update_reviewed(&target.id, *request, linked, |row| {
                    EnrollmentTarget::capture(row) == target
                })
                .map_err(provider_add_error)?;
            Outcome::Saved
        }
        Operation::DeleteProvider(target) => {
            providers
                .delete_checked(&target.id, |row| EnrollmentTarget::capture(row) == target)
                .map_err(provider_add_error)?;
            Outcome::Deleted
        }
        Operation::ForgetToken(target) => {
            storage.scoped(|| {
                accounts
                    .change_token(&target.id, &target.identity, None)
                    .map_err(account_write_error)
            })?;
            Outcome::Saved
        }
        operation @ (Operation::AddAccount(..) | Operation::AddToken(..)) => {
            let mut provider = None;
            let account = storage.scoped(|| {
                let mut reviewed = |p: &CheckinProvider, target| {
                    provider = Some(p.clone());
                    EnrollmentTarget::capture(p) == target
                };
                match operation {
                    Operation::AddToken(request, target) => {
                        accounts.create_token_checked(request, |p| reviewed(p, target))
                    }
                    Operation::AddAccount(request, target) => {
                        accounts.create_checked(request, |p| reviewed(p, target))
                    }
                    _ => return Err(OperationError::Invalid),
                }
                .map_err(account_write_error)
            })?;
            let mut state = owner.state.lock().map_err(|_| OperationError::Storage)?;
            state.created_identity = Some(AccountIdentity::capture(&account, provider.as_ref()));
            state.created_account = Some(account.id);
            Outcome::Saved
        }
        Operation::EditAccount(request, review) => {
            if let Some(token) = &review.token {
                let (account, site) = network_target(storage, source, &review.initial.id)?;
                if !review.initial.version.identity.matches(&account, &site)
                    || !ccr_checkin::access::uses_token(&account)
                    || review.revision.as_ref() != Some(&credentials::revision(&account, &site))
                {
                    return Err(OperationError::TargetsChanged);
                }
                service_for_provider(storage, source, owner, site)?
                    .test_token_enrollment(token, &account.api_user)
                    .await
                    .map_err(service_error)?;
            }
            let id = review.initial.id.clone();
            if let Some(repair) = update_account(storage, request, *review)? {
                owner
                    .state
                    .lock()
                    .map_err(|_| OperationError::Storage)?
                    .repaired
                    .insert(id, repair);
            }
            Outcome::Saved
        }
        operation @ (Operation::Checkin(_) | Operation::Balance(_)) => {
            let (id, checkin) = match operation {
                Operation::Checkin(id) => (id, true),
                Operation::Balance(id) => (id, false),
                _ => return Err(OperationError::Invalid),
            };
            let (account, provider) = network_target(storage, source, &id)?;
            // 仅传 ID 的旧调用没有绑定已核对的身份，不允许其发送令牌。
            if ccr_checkin::access::uses_token(&account) {
                return Err(OperationError::TargetsChanged);
            }
            if !checkin && owner.balance_recent(&account, &provider)? {
                return Ok(Outcome::BalanceRecent);
            }
            let (service, target) =
                service_for_account(storage, source, owner, &account, provider)?;
            if checkin {
                let result = service.checkin(&id).await.map_err(service_error)?;
                match result.error_code.as_deref() {
                    Some("result_unknown") => return Err(OperationError::PendingConfirmation),
                    Some("temporary") => return Err(OperationError::Temporary),
                    _ => {}
                }
                owner.observe_checkin(&target, result.status);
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
                let result = service.query_balance(&id).await;
                owner.observe_result(
                    &target,
                    ProviderAction::Balance,
                    result.as_ref().map(|_| true),
                );
                result.map_err(service_error)?;
                Outcome::BalanceUpdated
            }
        }
    };
    Ok(outcome)
}

#[cfg(test)]
mod tests;
