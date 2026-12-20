//! File delivery and recoverable trash use the same retained session writer.
use super::*;
use ccr_app::environments::EnvironmentPolicy;
use ccr_codex::{CodexSessionRestoreCandidate, CodexSessionRestorePlan};
use ccr_core::core::guarded_write::{VersionedWriteOutcome, WriteOptions, write_guarded_versioned};

#[derive(Clone, Debug)]
pub struct TrashItem {
    pub session_id: String,
    pub title: String,
    pub deleted_at: String,
    pub relative_path: String,
    pub codex_home: PathBuf,
    candidate: CodexSessionRestoreCandidate,
}

#[derive(Clone, Debug)]
pub struct PreparedRestore {
    pub item: TrashItem,
    plan: CodexSessionRestorePlan,
}

impl InsightsRequests {
    /// Initial native dialog location; never resolves a process HOME fallback.
    pub fn session_save_directory(&self) -> Option<PathBuf> {
        self.paths
            .as_ref()
            .map(|p| p.provider_home.clone())
            .or_else(|| self.services.local_delivery_root.clone())
    }
    pub fn list_session_trash(
        &self,
        key: RequestKey,
    ) -> Result<TaskSubscription<Arc<Vec<TrashItem>>, Failure>, AdmissionError> {
        let requests = self.clone();
        let local = EnvironmentPolicy::LocalOnly.admit(&key.environment).is_ok();
        self.services.executor.read(key, move |cancel, _| {
            if !local {
                return Err(Failure::LocalOnly);
            }
            requests
                .read_session_trash_cancelled(|| cancel.is_cancelled())
                .map(Arc::new)
        })
    }
    #[cfg(test)]
    pub(super) fn read_session_trash(&self) -> Result<Vec<TrashItem>, Failure> {
        self.read_session_trash_cancelled(|| false)
    }
    pub(super) fn read_session_trash_cancelled(
        &self,
        cancelled: impl Fn() -> bool,
    ) -> Result<Vec<TrashItem>, Failure> {
        if !self.codex_actions_allowed() {
            return Err(Failure::Unsupported);
        }
        let home = self
            .paths
            .as_ref()
            .ok_or(Failure::Storage)?
            .provider_home
            .join(".codex");
        CodexSessionTrashService::with_codex_home(&home)
            .list_restore_candidates(cancelled)
            .map_err(|_| Failure::Source)
            .and_then(|items| items.ok_or(Failure::Interrupted))
            .map(|candidates| {
                candidates
                    .into_iter()
                    .map(|candidate| TrashItem {
                        session_id: candidate.record().session_id.clone(),
                        title: candidate.record().title.chars().take(512).collect(),
                        deleted_at: candidate.record().deleted_at.to_rfc3339(),
                        relative_path: candidate.record().original_relative_path.clone(),
                        codex_home: home.clone(),
                        candidate,
                    })
                    .collect()
            })
    }
    pub fn prepare_session_restore(
        &self,
        key: RequestKey,
        item: TrashItem,
    ) -> Result<TaskSubscription<Arc<PreparedRestore>, Failure>, AdmissionError> {
        let requests = self.clone();
        let local = EnvironmentPolicy::LocalOnly.admit(&key.environment).is_ok();
        self.services.executor.read(key, move |cancel, _| {
            if !local {
                return Err(Failure::LocalOnly);
            }
            requests.prepare_session_restore_item(item, || cancel.is_cancelled())
        })
    }
    pub(super) fn prepare_session_restore_item(
        &self,
        item: TrashItem,
        cancelled: impl Fn() -> bool,
    ) -> Result<Arc<PreparedRestore>, Failure> {
        if !self.codex_actions_allowed() {
            return Err(Failure::Unsupported);
        }
        let paths = self.paths.as_ref().ok_or(Failure::Storage)?;
        if item.codex_home != paths.provider_home.join(".codex") {
            return Err(Failure::Conflict);
        }
        let plan = CodexSessionTrashService::with_codex_home(&item.codex_home)
            .prepare_restore(&item.candidate, &cancelled)
            .map_err(|_| Failure::Source)?;
        if cancelled() {
            return Err(Failure::Interrupted);
        }
        let plan = plan.ok_or(Failure::Conflict)?;
        Ok(Arc::new(PreparedRestore { item, plan }))
    }
    pub fn start_session_restore(
        &self,
        key: RequestKey,
        prepared: Arc<PreparedRestore>,
    ) -> Result<(), Failure> {
        if !self.codex_actions_allowed() {
            return Err(Failure::Unsupported);
        }
        let requests = self.clone();
        self.start_session_work(key, move || requests.restore_session(&prepared))
    }
    pub(super) fn restore_session(&self, prepared: &PreparedRestore) -> Result<Outcome, Failure> {
        if !self.codex_actions_allowed() {
            return Err(Failure::Unsupported);
        }
        let _writer = self.services.session_index.local_writer();
        let item = &prepared.item;
        let paths = self.paths.as_ref().ok_or(Failure::Storage)?;
        if item.codex_home != paths.provider_home.join(".codex") {
            return Err(Failure::Conflict);
        }
        self.with_session_locks(|| {
            if !CodexSessionTrashService::with_codex_home(&item.codex_home)
                .restore_versioned(&prepared.plan)
                .map_err(|_| Failure::Partial)?
            {
                return Err(Failure::Conflict);
            }
            Ok(())
        })?;
        let archive_updated = self.archive_pool(paths).ok().is_some_and(|pool| {
            let registry = AgentSessionProviderRegistry::new(paths.provider_home.clone())
                .without_environment_overrides();
            sessions::refresh::refresh_archive_with_registry(&pool, &registry)
                .is_ok_and(|report| report.total.errors == 0)
        });
        Ok(Outcome {
            archive_id: String::new(),
            action: Action::Restore,
            session_id: item.session_id.clone(),
            archive_updated,
            codex_home: item.codex_home.clone(),
        })
    }
    pub fn start_session_save(
        &self,
        mut key: RequestKey,
        archive_id: String,
        export: Arc<CodexSessionExport>,
        destination: PathBuf,
    ) -> Result<(), Failure> {
        let requests = self.clone();
        let remote = if matches!(key.environment, ccr_app::runtime::EnvironmentId::Ssh(_)) {
            let snapshot = self
                .remote
                .try_lock()
                .map_err(|_| Failure::Storage)?
                .clone()
                .ok_or(Failure::LocalOnly)?;
            if snapshot.io().environment() != &key.environment
                || snapshot.io().check_authority().is_err()
            {
                return Err(Failure::Conflict);
            }
            Some(snapshot)
        } else {
            None
        };
        // 已显式选择的导出文件属于本机交付，不授予远端会话改写权限。
        if matches!(key.environment, ccr_app::runtime::EnvironmentId::Ssh(_)) {
            key.environment =
                ccr_app::runtime::EnvironmentId::Local("application-session-export".into());
        }
        self.start_session_work(key, move || {
            if let Some(snapshot) = remote {
                let (source, _) = sessions::resolve_source_with_registry(
                    &snapshot.pool,
                    &snapshot.registry,
                    &archive_id,
                )
                .map_err(|_| Failure::Source)?;
                if source.agent != AgentSessionAgentId::Codex || source.variant != "codex-live" {
                    return Err(Failure::Unsupported);
                }
                snapshot
                    .verify_source(&source.physical_path)
                    .map_err(|_| Failure::Conflict)?;
                let expected = CodexSessionService::new(snapshot.root().join(".codex"))
                    .export_session_markdown(&source.physical_path, None)
                    .map_err(|_| Failure::Source)?;
                if expected.session_id != export.session_id
                    || expected.file_name != export.file_name
                    || expected.content != export.content
                    || expected.truncated != export.truncated
                    || expected.max_messages != export.max_messages
                {
                    return Err(Failure::Conflict);
                }
            }
            requests.save_session_export(&archive_id, &export, &destination)
        })
    }
    pub(super) fn save_session_export(
        &self,
        archive_id: &str,
        export: &CodexSessionExport,
        destination: &std::path::Path,
    ) -> Result<Outcome, Failure> {
        // The preview is explicit view-owned data. The retained writer holds it
        // only until completion; terminal state never contains transcript bytes.
        let codex_home = self
            .paths
            .as_ref()
            .map(|paths| paths.provider_home.join(".codex"))
            .or_else(|| {
                self.remote.lock().ok().and_then(|snapshot| {
                    snapshot
                        .as_ref()
                        .map(|snapshot| snapshot.root().join(".codex"))
                })
            })
            .ok_or(Failure::Storage)?;
        if !destination.is_absolute()
            || destination
                .components()
                .any(|part| matches!(part, std::path::Component::ParentDir))
        {
            return Err(Failure::Storage);
        }
        reject_destination_links(destination)?;
        if let Some(layout) = self.services.source.benchmark() {
            layout
                .check_path(destination)
                .map_err(|_| Failure::Storage)?;
        } else if self.services.source.is_fixture() {
            let root = self
                .paths
                .as_ref()
                .and_then(|paths| paths.archive_db.parent())
                .or(self.services.local_delivery_root.as_deref())
                .ok_or(Failure::Storage)?;
            let root = root.canonicalize().map_err(|_| Failure::Storage)?;
            let parent = destination
                .parent()
                .ok_or(Failure::Storage)?
                .canonicalize()
                .map_err(|_| Failure::Storage)?;
            if !parent.starts_with(&root) {
                return Err(Failure::Storage);
            }
        }
        self.with_session_locks(|| {
            reject_destination_links(destination)?;
            match write_guarded_versioned(
                destination,
                export.content.as_bytes(),
                "",
                &WriteOptions {
                    secret: true,
                    ..Default::default()
                },
            )
            .map_err(|_| Failure::Storage)?
            {
                VersionedWriteOutcome::Conflict => Err(Failure::Conflict),
                VersionedWriteOutcome::Written => Ok(()),
            }
        })?;
        Ok(Outcome {
            archive_id: archive_id.into(),
            action: Action::Save,
            session_id: export.session_id.clone(),
            archive_updated: true,
            codex_home,
        })
    }
    fn with_session_locks<T>(
        &self,
        run: impl FnOnce() -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        if let Some(layout) = self.services.source.benchmark() {
            LockManager::with_scoped_directory(&layout.roots.locks, || Ok(run()))
                .map_err(|_| Failure::Storage)?
        } else if self.services.source.is_fixture() {
            let root = self
                .paths
                .as_ref()
                .and_then(|p| p.archive_db.parent())
                .or(self.services.local_delivery_root.as_deref())
                .ok_or(Failure::Storage)?;
            LockManager::with_scoped_directory(&root.join("locks"), || Ok(run()))
                .map_err(|_| Failure::Storage)?
        } else {
            run()
        }
    }
}

fn reject_destination_links(path: &std::path::Path) -> Result<(), Failure> {
    for ancestor in path.ancestors() {
        match std::fs::symlink_metadata(ancestor) {
            Ok(metadata) => {
                let linked = metadata.file_type().is_symlink();
                #[cfg(windows)]
                let linked = {
                    use std::os::windows::fs::MetadataExt;
                    linked || metadata.file_attributes() & 0x400 != 0
                };
                if linked {
                    return Err(Failure::Storage);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(_) => return Err(Failure::Storage),
        }
    }
    Ok(())
}
