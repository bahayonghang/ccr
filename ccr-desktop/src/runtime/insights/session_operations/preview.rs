use super::*;
use ccr_app::runtime::EnvironmentId;
use sessions::remote::SessionSnapshot;
use std::sync::{OnceLock, Weak};

/// A view-owned Markdown projection bound to the source reviewed by the user.
#[cfg_attr(test, derive(Clone))]
pub struct Preview {
    pub(crate) markdown: CodexSessionExport,
    binding: Binding,
    local_version: Option<String>,
    // 只撤销这一次导出的交付资格；不依赖写任务终态是否已被观察或合并。
    revoked: OnceLock<()>,
}

impl std::ops::Deref for Preview {
    type Target = CodexSessionExport;

    fn deref(&self) -> &Self::Target {
        &self.markdown
    }
}

// 环境切换或快照争锁只拒绝本次交付，并不证明已核对的原件失效。
enum ReadFailure {
    Binding(Failure),
    Source(Failure),
}

impl From<ReadFailure> for Failure {
    fn from(error: ReadFailure) -> Self {
        match error {
            ReadFailure::Binding(error) | ReadFailure::Source(error) => error,
        }
    }
}

#[cfg_attr(test, derive(Clone))]
struct Binding {
    scope: Weak<()>,
    environment: EnvironmentId,
    archive_id: String,
    revision: u64,
    // 草稿不能延长旧快照的寿命，也不能用同名主机的新快照替换它。
    remote: Option<Weak<SessionSnapshot>>,
}

impl Binding {
    fn capture(
        requests: &InsightsRequests,
        environment: EnvironmentId,
        archive_id: String,
    ) -> Result<Self, Failure> {
        let remote = match &environment {
            EnvironmentId::Local(_) => None,
            EnvironmentId::Ssh(_) => Some(Arc::downgrade(
                &requests
                    .admitted_snapshot(&environment)
                    .map_err(|_| Failure::Source)?,
            )),
            EnvironmentId::Wsl(_) => return Err(Failure::Unsupported),
        };
        Ok(Self {
            scope: Arc::downgrade(&requests.session_feedback_scope),
            environment,
            archive_id,
            revision: requests.index_snapshot().committed,
            remote,
        })
    }

    // 只读内存状态，不持有发布锁进行数据库、文件或网络操作。
    fn verify(&self, requests: &InsightsRequests) -> Result<Option<Arc<SessionSnapshot>>, Failure> {
        if !requests.codex_actions_allowed() {
            return Err(Failure::Unsupported);
        }
        if self.environment != requests.environment()
            || self.scope.as_ptr() != Arc::as_ptr(&requests.session_feedback_scope)
        {
            return Err(Failure::Conflict);
        }
        let index = requests.index_snapshot();
        if !index.codex_verified(&self.archive_id) {
            return Err(Failure::Unsupported);
        }
        if index.committed != self.revision {
            return Err(Failure::Conflict);
        }
        let Some(expected) = &self.remote else {
            return Ok(None);
        };
        let current = requests
            .admitted_snapshot(&self.environment)
            .map_err(|_| Failure::Conflict)?;
        if expected.as_ptr() != Arc::as_ptr(&current) || !index.matches_publication(&current) {
            return Err(Failure::Conflict);
        }
        Ok(Some(current))
    }

    fn read(
        &self,
        requests: &InsightsRequests,
    ) -> Result<(CodexSessionExport, Option<String>), ReadFailure> {
        let result = if let Some(snapshot) = self.verify(requests).map_err(ReadFailure::Binding)? {
            let markdown = requests
                .remote_export_markdown(&snapshot, &self.archive_id)
                .map_err(ReadFailure::Source)?;
            (markdown, None)
        } else {
            let (markdown, version) = requests
                .local_export_markdown(&self.archive_id)
                .map_err(ReadFailure::Source)?;
            (markdown, Some(version))
        };
        self.verify(requests).map_err(ReadFailure::Binding)?;
        Ok(result)
    }
}

impl Preview {
    pub(crate) fn current(&self, requests: &InsightsRequests) -> bool {
        self.revoked.get().is_none() && self.binding.verify(requests).is_ok()
    }

    pub(super) fn environment(&self) -> &EnvironmentId {
        &self.binding.environment
    }

    pub(super) fn check_delivery(
        &self,
        requests: &InsightsRequests,
        archive_id: &str,
    ) -> Result<(), Failure> {
        if self.binding.archive_id != archive_id {
            return Err(Failure::Conflict);
        }
        self.binding.verify(requests).map(|_| ())
    }

    pub(super) fn revalidate_save(&self, requests: &InsightsRequests) -> Result<(), Failure> {
        // 仅记录来源复核失败；目标已存在等交付错误也可能返回 Conflict。
        self.revalidate(requests).map_err(|error| {
            if matches!(error, ReadFailure::Source(_)) {
                let _ = self.revoked.set(());
            }
            error.into()
        })
    }

    fn revalidate(&self, requests: &InsightsRequests) -> Result<(), ReadFailure> {
        if self.revoked.get().is_some() {
            return Err(ReadFailure::Source(Failure::Conflict));
        }
        let (expected, version) = self.binding.read(requests)?;
        if version != self.local_version
            || expected.session_id != self.session_id
            || expected.file_name != self.file_name
            || expected.content != self.content
            || expected.truncated != self.truncated
            || expected.max_messages != self.max_messages
        {
            return Err(ReadFailure::Source(Failure::Conflict));
        }
        Ok(())
    }
}

impl InsightsRequests {
    /// Create a source-bound preview for the current session scope.
    pub fn export_session(
        &self,
        key: RequestKey,
        archive_id: String,
    ) -> Result<TaskSubscription<Arc<Preview>, Failure>, AdmissionError> {
        let requests = self.clone();
        let binding = Binding::capture(self, key.environment.clone(), archive_id);
        self.services.executor.read(key, move |cancel, _| {
            let binding = binding?;
            if cancel.is_cancelled() {
                return Err(Failure::Conflict);
            }
            let (markdown, local_version) = binding.read(&requests)?;
            if cancel.is_cancelled() {
                return Err(Failure::Conflict);
            }
            Ok(Arc::new(Preview {
                markdown,
                binding,
                local_version,
                revoked: OnceLock::new(),
            }))
        })
    }

    /// Validate the reviewed preview on a worker without publishing any plaintext.
    pub(crate) fn validate_session_copy(
        &self,
        key: RequestKey,
        preview: &Arc<Preview>,
    ) -> Result<TaskSubscription<(), Failure>, AdmissionError> {
        let requests = self.clone();
        let preview = Arc::downgrade(preview);
        self.services.executor.read(key, move |_, _| {
            let preview = preview.upgrade().ok_or(Failure::Interrupted)?;
            preview.revalidate(&requests).map_err(Into::into)
        })
    }

    #[cfg(test)]
    #[allow(clippy::unwrap_used)]
    pub(crate) fn fixture_preview(&self, id: String, markdown: CodexSessionExport) -> Arc<Preview> {
        Arc::new(Preview {
            markdown,
            binding: Binding::capture(self, self.environment(), id).unwrap(),
            local_version: None,
            revoked: OnceLock::new(),
        })
    }
}
