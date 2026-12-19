//! Explicit browser handoff and read-only identity recheck.
use super::*;
use ccr_checkin::record_manager::Recovery;

#[cfg(test)]
pub(super) type Browser = Arc<dyn Fn(&str) -> bool + Send + Sync>;

#[cfg(target_os = "windows")]
fn launch(origin: &str) -> bool {
    use windows::{
        Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
        core::{HSTRING, w},
    };
    let url = HSTRING::from(origin);
    // 只传已验证的 HTTPS 源，无凭据、参数、命令行或页面返回地址。
    let result = unsafe { ShellExecuteW(None, w!("open"), &url, None, None, SW_SHOWNORMAL) };
    result.0 as isize > 32
}

#[cfg(not(target_os = "windows"))]
fn launch(origin: &str) -> bool {
    let tool = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(tool)
        .arg(origin)
        .output()
        .is_ok_and(|o| o.status.success())
}

fn open_browser(
    _owner: &CheckinOperations,
    source: &ConfigSource,
    origin: &str,
) -> Result<(), OperationError> {
    let launched = match source {
        ConfigSource::Local if !cfg!(test) && origin.starts_with("https://") => launch(origin),
        #[cfg(test)]
        ConfigSource::Fixture { .. } => _owner
            .browser
            .as_ref()
            .is_some_and(|browser| browser(origin)),
        _ => return Err(OperationError::FixtureNetwork),
    };
    launched.then_some(()).ok_or(OperationError::Browser)
}

impl Services {
    #[cfg(test)]
    pub(crate) fn with_checkin_browser(
        mut self,
        browser: impl Fn(&str) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.checkin_operations = Arc::new(CheckinOperations {
            loopback_fixture: true,
            browser: Some(Arc::new(browser)),
            ..Default::default()
        });
        self
    }

    pub fn checkin_open_site(
        &self,
        key: RequestKey,
        site: EnrollmentTarget,
    ) -> Result<TaskSubscription<(), OperationError>, AdmissionError> {
        let local = EnvironmentPolicy::Independent
            .admit(&key.environment)
            .is_ok();
        let source = self.source.clone();
        let owner = self.checkin_operations.clone();
        self.executor.read(key, move |cancel, _| {
            if !local || source.is_benchmark() || !site.available() || !site.enabled {
                return Err(OperationError::ProviderUnavailable);
            }
            if cancel.is_cancelled() {
                return Err(OperationError::Interrupted);
            }
            let path = database_path(&source)?.ok_or(OperationError::TargetsChanged)?;
            let conn = open_reader(&path)?;
            let tx = conn
                .unchecked_transaction()
                .map_err(|_| OperationError::Storage)?;
            let provider = checkin_repo::get_provider_by_id(&tx, &site.id)
                .map_err(|_| OperationError::Storage)?
                .filter(|p| EnrollmentTarget::capture(p) == site)
                .ok_or(OperationError::TargetsChanged)?;
            drop(tx);
            let target_url = ccr_checkin::builtin_providers::safe_login_url(&provider)
                .or_else(|| site.origin.clone())
                .ok_or(OperationError::Invalid)?;
            open_browser(&owner, &source, &target_url)
        })
    }

    pub fn checkin_human_review(
        &self,
        key: RequestKey,
        site: EnrollmentTarget,
        account: Option<CredentialTarget>,
        mut attempt: Option<Recovery>,
        recheck: bool,
    ) -> Result<TaskSubscription<Option<Recovery>, OperationError>, AdmissionError> {
        let local = EnvironmentPolicy::Independent
            .admit(&key.environment)
            .is_ok();
        let source = self.source.clone();
        let owner = self.checkin_operations.clone();
        self.executor.read(key,move |cancel,_|{
            if !local || source.is_benchmark() || !site.available() || !site.enabled || !site.capabilities.identity.available(){
                return Err(OperationError::ProviderUnavailable);
            }
            let current=||{
                if cancel.is_cancelled(){return Err(OperationError::Interrupted)}
                let path=database_path(&source)?.ok_or(OperationError::TargetsChanged)?;
                let conn=open_reader(&path)?;
                let tx=conn.unchecked_transaction().map_err(|_|OperationError::Storage)?;
                let provider=checkin_repo::get_provider_by_id(&tx,&site.id)
                    .map_err(|_|OperationError::Storage)?
                    .filter(|p|EnrollmentTarget::capture(p)==site)
                    .ok_or(OperationError::TargetsChanged)?;
                if let Some(expected)=&account{
                    checkin_repo::get_account_by_id(&tx,&expected.id)
                        .map_err(|_|OperationError::Storage)?
                        .filter(|row|row.provider_id==provider.id && expected.identity.matches(row,&provider))
                        .ok_or(OperationError::TargetsChanged)?;
                }
                Ok(provider)
            };
            let provider=current()?;
            let result=if recheck{
                let expected=account.as_ref().ok_or(OperationError::Invalid)?;
                let storage=transfer::existing_export_storage(&source)?;
                let service=service_for_provider(&storage,&source,&owner,provider)?.with_account_identity(expected.identity.clone());
                tokio::runtime::Handle::try_current().map_err(|_|OperationError::Interrupted)?.block_on(async{
                    tokio::select!{
                        biased;
                        _=cancel.cancelled()=>Err(OperationError::Interrupted),
                        result=service.test_connection_for_recovery(&expected.id, attempt.as_mut())=>result.map_err(service_error)?.then_some(()).ok_or(OperationError::Credentials),
                    }
                })
            }else{
                let origin=site.origin.as_deref().ok_or(OperationError::Invalid)?;
                open_browser(&owner,&source,origin)
            };
            current()?;
            result.map(|()| attempt)
        })
    }
}
