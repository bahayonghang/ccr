//! Opaque archived Codex identity to the existing session/export/trash owners.
use super::*;
use ccr_app::environments::EnvironmentPolicy;
use ccr_codex::{CodexSessionExport, CodexSessionService, CodexSessionTrashService};
use ccr_core::core::LockManager;
use ccr_store::sessions::{
    AgentSessionAgentId, AgentSessionFidelity, AgentSessionSourceKind, AgentSessionSourceRef,
};
use tokio::sync::watch;
mod delivery;
pub use delivery::{PreparedRestore, TrashItem};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Clone,
    Trash,
    Save,
    Restore,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    LocalOnly,
    Source,
    Unsupported,
    Conflict,
    Storage,
    Busy,
    Interrupted,
    Partial,
}
#[derive(Clone, Debug)]
pub struct Outcome {
    pub archive_id: String,
    pub action: Action,
    pub session_id: String,
    pub archive_updated: bool,
    pub codex_home: PathBuf,
}
#[derive(Clone, Debug, Default)]
pub struct State {
    scope: Option<(Arc<()>, ccr_app::runtime::EnvironmentId)>,
    pub busy: bool,
    pub result: Option<Result<Outcome, Failure>>,
}
impl State {
    fn project(self: &Arc<Self>, scope: &Arc<()>, services: &Services) -> Arc<Self> {
        if self.scope.as_ref().is_some_and(|(origin, environment)| {
            Arc::ptr_eq(origin, scope) && *environment == services.environment()
        }) {
            self.clone()
        } else {
            Arc::new(Self {
                busy: self.busy,
                ..Self::default()
            })
        }
    }

    pub(crate) fn visible_busy(&self) -> bool {
        self.busy && self.scope.is_some()
    }
}

/// Project retained and late feedback to the initiating view, preserving global exclusion.
pub struct OperationUpdates {
    updates: watch::Receiver<Arc<State>>,
    scope: Arc<()>,
    services: Services,
}

impl OperationUpdates {
    pub fn borrow(&self) -> Arc<State> {
        self.updates.borrow().project(&self.scope, &self.services)
    }
    pub fn borrow_and_update(&mut self) -> Arc<State> {
        self.updates
            .borrow_and_update()
            .project(&self.scope, &self.services)
    }
    pub async fn changed(&mut self) -> Result<(), watch::error::RecvError> {
        self.updates.changed().await
    }
}

pub struct Owner {
    #[cfg(test)]
    after_prepare: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    state: Mutex<State>,
    updates: watch::Sender<Arc<State>>,
}
impl Default for Owner {
    fn default() -> Self {
        Self {
            #[cfg(test)]
            after_prepare: Default::default(),
            state: Default::default(),
            updates: watch::channel(Arc::new(State::default())).0,
        }
    }
}
impl Owner {
    fn update(&self, apply: impl FnOnce(&mut State)) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        apply(&mut state);
        self.updates.send_replace(Arc::new(state.clone()));
    }
}
/// No source bytes in the confirmation or retained operation state.
pub struct Prepared {
    archive_id: String,
    path: PathBuf,
    codex_home: PathBuf,
    version: String,
}
struct Pending {
    owner: Arc<Owner>,
    done: bool,
}
impl Drop for Pending {
    fn drop(&mut self) {
        if !self.done {
            self.owner.update(|s| {
                s.busy = false;
                s.result = Some(Err(Failure::Interrupted));
            });
        }
    }
}
// 导出、交付和本地操作共用元数据准入，确认时仍复核原件版本。
fn live_codex_source(
    pool: &DbPool,
    registry: &AgentSessionProviderRegistry,
    id: &str,
) -> Result<AgentSessionSourceRef, Failure> {
    if id.is_empty() || id.len() > 128 {
        return Err(Failure::Source);
    }
    let conn = pool.get().map_err(|_| Failure::Source)?;
    let path = database::repositories::usage_repo::live_codex_session_path(&conn, id)
        .map_err(|_| Failure::Source)?
        .ok_or(Failure::Unsupported)?;
    drop(conn);
    registry
        .restore_source(
            AgentSessionAgentId::Codex,
            "codex-live",
            path.into(),
            AgentSessionSourceKind::File,
            None,
        )
        .map_err(|_| Failure::Source)
}

fn verify_full_read(
    registry: &AgentSessionProviderRegistry,
    source: &AgentSessionSourceRef,
) -> Result<(), Failure> {
    // 最新页读取至文件末尾，仅保留一条消息。旧索引的完整度不能证明当前原件仍可完整解析。
    let page = registry
        .read_message_page(source, None, 1)
        .map_err(|_| Failure::Source)?;
    if page.fidelity != AgentSessionFidelity::Full {
        return Err(Failure::Unsupported);
    }
    Ok(())
}

impl InsightsRequests {
    fn prepare_session(&self, archive_id: &str) -> Result<Arc<Prepared>, Failure> {
        if !self.codex_actions_allowed() {
            return Err(Failure::Unsupported);
        }
        let paths = self.paths.as_ref().ok_or(Failure::Storage)?;
        let pool = self.archive_pool(paths).map_err(|_| Failure::Storage)?;
        let registry = AgentSessionProviderRegistry::new(paths.provider_home.clone())
            .without_environment_overrides();
        if !self.index_snapshot().codex_verified(archive_id) {
            return Err(Failure::Unsupported);
        }
        let source = live_codex_source(&pool, &registry, archive_id)?;
        let codex_home = paths.provider_home.join(".codex");
        let service = CodexSessionService::new(codex_home.clone());
        let version = service
            .source_version(&source.physical_path)
            .map_err(|_| Failure::Source)?;
        verify_full_read(&registry, &source)?;
        let path = source.physical_path;
        if service.source_version(&path).map_err(|_| Failure::Source)? != version {
            return Err(Failure::Conflict);
        }
        #[cfg(test)]
        if let Some(change) = self
            .session_operations
            .after_prepare
            .lock()
            .map_err(|_| Failure::Interrupted)?
            .take()
        {
            change();
        }
        Ok(Arc::new(Prepared {
            archive_id: archive_id.into(),
            path,
            codex_home,
            version,
        }))
    }
    pub fn prepare_session_operation(
        &self,
        key: RequestKey,
        archive_id: String,
    ) -> Result<TaskSubscription<Arc<Prepared>, Failure>, AdmissionError> {
        let requests = self.clone();
        let local = EnvironmentPolicy::LocalOnly.admit(&key.environment).is_ok();
        self.services.executor.read(key, move |_, _| {
            if !local {
                return Err(Failure::LocalOnly);
            }
            requests.prepare_session(&archive_id)
        })
    }
    // 导出服务会按路径重新打开文件，预览与交付都须在返回前复核原版本。
    fn local_export_markdown(&self, archive_id: &str) -> Result<CodexSessionExport, Failure> {
        let prepared = self.prepare_session(archive_id)?;
        let service = CodexSessionService::new(prepared.codex_home.clone());
        let export = service
            .export_session_markdown(&prepared.path, None)
            .map_err(|_| Failure::Source)?;
        if service
            .source_version(&prepared.path)
            .map_err(|_| Failure::Source)?
            != prepared.version
        {
            return Err(Failure::Conflict);
        }
        Ok(export)
    }

    fn remote_export_markdown(
        &self,
        snapshot: &sessions::remote::SessionSnapshot,
        archive_id: &str,
    ) -> Result<CodexSessionExport, Failure> {
        if !self.codex_actions_allowed() {
            return Err(Failure::Unsupported);
        }
        if self.environment() != *snapshot.io().environment()
            || snapshot.io().check_authority().is_err()
        {
            return Err(Failure::Conflict);
        }
        // 旧快照仅供阅读；预览和交付都必须通过最近一次显式索引的授权检查。
        if !self.index_snapshot().codex_verified(archive_id)
            || !snapshot.report.codex_verified(archive_id)
        {
            return Err(Failure::Unsupported);
        }
        let source = live_codex_source(&snapshot.pool, &snapshot.registry, archive_id)?;
        snapshot
            .verify_source(&source.physical_path)
            .map_err(|_| Failure::Conflict)?;
        verify_full_read(&snapshot.registry, &source)?;
        snapshot
            .verify_source(&source.physical_path)
            .map_err(|_| Failure::Conflict)?;
        let export = CodexSessionService::new(snapshot.root().join(".codex"))
            .export_session_markdown(&source.physical_path, None)
            .map_err(|_| Failure::Source)?;
        snapshot
            .verify_source(&source.physical_path)
            .map_err(|_| Failure::Conflict)?;
        Ok(export)
    }
    pub fn export_session(
        &self,
        key: RequestKey,
        archive_id: String,
    ) -> Result<TaskSubscription<Arc<CodexSessionExport>, Failure>, AdmissionError> {
        let requests = self.clone();
        let local = EnvironmentPolicy::LocalOnly.admit(&key.environment).is_ok();
        let remote = (!local).then(|| self.admitted_snapshot(&key.environment));
        self.services.executor.read(key, move |cancel, _| {
            if let Some(admitted) = remote {
                let snapshot = admitted.map_err(|_| Failure::Source)?;
                if cancel.is_cancelled() {
                    return Err(Failure::Conflict);
                }
                let export = requests.remote_export_markdown(&snapshot, &archive_id)?;
                snapshot
                    .io()
                    .check_authority()
                    .map_err(|_| Failure::Conflict)?;
                if cancel.is_cancelled() || requests.environment() != *snapshot.io().environment() {
                    return Err(Failure::Conflict);
                }
                return Ok(Arc::new(export));
            }
            requests.local_export_markdown(&archive_id).map(Arc::new)
        })
    }
    pub fn session_operation_snapshot(&self) -> Arc<State> {
        self.session_operations
            .updates
            .borrow()
            .project(&self.session_feedback_scope, &self.services)
    }
    pub fn observe_session_operations(&self) -> OperationUpdates {
        OperationUpdates {
            updates: self.session_operations.updates.subscribe(),
            scope: self.session_feedback_scope.clone(),
            services: self.services.clone(),
        }
    }
    pub fn start_session_operation(
        &self,
        key: RequestKey,
        prepared: Arc<Prepared>,
        action: Action,
    ) -> Result<(), Failure> {
        let requests = self.clone();
        self.start_session_work(key, move || {
            requests.run_session_operation(&prepared, action)
        })
    }
    fn start_session_work(
        &self,
        key: RequestKey,
        work: impl FnOnce() -> Result<Outcome, Failure> + Send + 'static,
    ) -> Result<(), Failure> {
        if !self.codex_actions_allowed() {
            return Err(Failure::Unsupported);
        }
        if EnvironmentPolicy::LocalOnly
            .admit(&key.environment)
            .is_err()
        {
            return Err(Failure::LocalOnly);
        }
        let owner = self.session_operations.clone();
        {
            let mut state = owner
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if state.busy {
                return Err(Failure::Busy);
            }
            *state = State {
                scope: Some((self.session_feedback_scope.clone(), self.environment())),
                busy: true,
                result: None,
            };
            owner.updates.send_replace(Arc::new(state.clone()));
        }
        let pending = Pending {
            owner: owner.clone(),
            done: false,
        };
        self.services
            .executor
            .job(key, move |_, _| {
                let mut pending = pending;
                let result = work();
                owner.update(|state| {
                    state.busy = false;
                    state.result = Some(result.clone());
                });
                pending.done = true;
                match result {
                    Ok(value) => Completion::Success(value),
                    Err(error) => Completion::Failed(error),
                }
            })
            .map(|_| ())
            .map_err(|_| Failure::Interrupted)
    }
    fn run_session_operation(
        &self,
        prepared: &Prepared,
        action: Action,
    ) -> Result<Outcome, Failure> {
        if !self.codex_actions_allowed() {
            return Err(Failure::Unsupported);
        }
        let _writer = self.services.session_index.local_writer();
        let current = self.prepare_session(&prepared.archive_id)?;
        if current.path != prepared.path
            || current.codex_home != prepared.codex_home
            || current.version != prepared.version
        {
            return Err(Failure::Conflict);
        }
        let paths = self.paths.as_ref().ok_or(Failure::Storage)?;
        let run = || -> Result<String, Failure> {
            let service = CodexSessionService::new(prepared.codex_home.clone());
            match action {
                Action::Clone => service
                    .clone_session_versioned(&prepared.path, &prepared.version)
                    .map_err(|_| Failure::Partial)?
                    .map(|s| s.session_id)
                    .ok_or(Failure::Conflict),
                Action::Trash => {
                    let summary = CodexSessionTrashService::with_codex_home(&prepared.codex_home)
                        .trash_session_versioned(&prepared.path, &prepared.version)
                        .map_err(|_| Failure::Partial)?
                        .ok_or(Failure::Conflict)?;
                    service
                        .invalidate_inventory_cache()
                        .map_err(|_| Failure::Partial)?;
                    summary
                        .trashed_sessions
                        .first()
                        .map(|s| s.session_id.clone())
                        .ok_or(Failure::Partial)
                }
                Action::Save | Action::Restore => Err(Failure::Unsupported),
            }
        };
        let session_id = if let Some(layout) = self.services.source.benchmark() {
            LockManager::with_scoped_directory(&layout.roots.locks, || Ok(run()))
                .map_err(|_| Failure::Storage)??
        } else if self.services.source.is_fixture() {
            let root = paths.archive_db.parent().ok_or(Failure::Storage)?;
            LockManager::with_scoped_directory(&root.join("locks"), || Ok(run()))
                .map_err(|_| Failure::Storage)??
        } else {
            run()?
        };
        let archive_updated = if action == Action::Trash {
            let updated = (|| {
                let pool = self.archive_pool(paths).map_err(|_| ())?;
                let mut connection = pool.get().map_err(|_| ())?;
                let conn = connection.transaction().map_err(|_| ())?;
                let path = prepared.path.to_string_lossy();
                database::repositories::usage_repo::mark_source_deleted_by_path(
                    &conn, "codex", &path,
                )
                .map_err(|_| ())?;
                let marked =
                    database::repositories::usage_repo::mark_session_archive_deleted_by_path(
                        &conn, "codex", &path,
                    )
                    .map_err(|_| ())?;
                conn.commit().map_err(|_| ())?;
                Ok::<_, ()>(marked > 0)
            })()
            .unwrap_or(false);
            if updated {
                self.services.session_index.marker_committed();
            }
            updated
        } else {
            self.refresh_after_operation()
        };
        Ok(Outcome {
            archive_id: prepared.archive_id.clone(),
            action,
            session_id,
            archive_updated,
            codex_home: prepared.codex_home.clone(),
        })
    }
}

#[cfg(test)]
mod index_interleave_tests;
#[cfg(test)]
pub(crate) mod tests;
