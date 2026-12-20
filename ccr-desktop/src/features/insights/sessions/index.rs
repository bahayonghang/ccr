//! Observe a captured archive independently of the list and transcript requests.
use crate::features::insights::{InsightsPage, InsightsView, Platform, RequestKey, Surface};
use crate::runtime::insights::{InsightsSnapshot, RefreshStatus};
use ccr_app::runtime::EnvironmentId;
use ccr_db::database::repositories::usage_repo::UsageSourceState;
use gpui_kit::Context;

impl InsightsView {
    pub(in crate::features::insights) fn observe_archive(&mut self, cx: &mut Context<Self>) {
        let environment = self.requests.environment();
        let scope = self.platform_scope;
        let mut updates = self.requests.observe_index();
        // 先订阅再读取；已完成的写入由首次查询读取，之后的提交由观察者补读。
        let initial = updates.borrow_and_update().clone();
        if self.surface == Surface::Sessions
            && matches!(environment, EnvironmentId::Local(_))
            && !matches!(initial.status, RefreshStatus::Running(_))
        {
            self.index_on_entry = Some(initial.attempt);
        }
        let mut committed = initial.committed;
        self.refresh_task = Some(cx.spawn(async move |weak, cx| {
            while updates.changed().await.is_ok() {
                let snapshot = updates.borrow_and_update().clone();
                let active = weak.update(cx, |this, cx| {
                    if this.page != InsightsPage::Sessions
                        || this.platform_scope != scope
                        || this.requests.environment() != environment
                        || this.refresh_task.is_none()
                    {
                        return false;
                    }
                    if snapshot.committed > committed {
                        committed = snapshot.committed;
                        if this.surface == Surface::Sessions {
                            this.submit_query(None, true, cx);
                        } else if this.opened_session().is_none() {
                            this.refresh(cx);
                        }
                    }
                    cx.notify();
                    true
                });
                if !matches!(active, Ok(true)) {
                    break;
                }
            }
        }));
    }

    pub(in crate::features::insights) fn session_source_valid(&self) -> bool {
        let Some(detail) = self.session_detail() else {
            return false;
        };
        let index = self.requests.index_snapshot();
        self.error.is_none()
            && self.detail.error.is_none()
            && detail.page.fidelity == ccr_store::sessions::AgentSessionFidelity::Full
            && detail.agent == ccr_store::sessions::AgentSessionAgentId::Codex
            && detail.variant == "codex-live"
            && self
                .platform_scope
                .is_none_or(|platform| platform == Platform::Codex)
            && self.opened_session() == Some(detail.archive_id.as_str())
            && self.detail.source_revision == index.committed
            && self.detail.row.as_ref().is_some_and(|row| {
                row.archive_id == detail.archive_id
                    && row.platform == detail.agent.as_str()
                    && row.source_variant == detail.variant
                    && row.source_state == UsageSourceState::Live
                    && row.source_fidelity == "full"
                    && index.codex_verified(&row.archive_id)
            })
    }

    pub(in crate::features::insights) fn index_after_cache(
        &mut self,
        present: bool,
        revision: u64,
        entry_attempt: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        self.list_revision = revision;
        // 只同步同一任务的标题；旧页正文、草稿及来源时间仍属于打开时的版本。
        if let Some(opened) = &mut self.detail.row
            && let Some(InsightsSnapshot::Sessions { page, .. }) = self.snapshot.as_deref()
        {
            let same = |id: &str, platform: &str, session: &str, variant: &str| {
                id == opened.archive_id
                    && platform == opened.platform
                    && session == opened.session_id
                    && variant == opened.source_variant
            };
            if let Some(row) = page.items.iter().find(|row| {
                same(
                    &row.archive_id,
                    &row.platform,
                    &row.session_id,
                    &row.source_variant,
                )
            }) {
                opened.title.clone_from(&row.title);
                if row.source_state == UsageSourceState::Live
                    && row.source_fidelity == "full"
                    && row.updated_at == opened.updated_at
                {
                    self.detail.source_revision = revision;
                }
            } else if let Some(row) = &page.off_page_title
                && same(
                    &row.archive_id,
                    &row.platform,
                    &row.session_id,
                    &row.source_variant,
                )
            {
                opened.title = Some(row.title.clone());
            }
        }
        if let Some(attempt) = entry_attempt
            && present
        {
            let _ = self
                .requests
                .try_refresh_archive(self.index_key(), Some(attempt));
            cx.notify();
        }
    }

    fn index_key(&self) -> RequestKey {
        RequestKey {
            environment: self.requests.environment(),
            platform: self.platform_scope.unwrap_or(Platform::Claude),
            generation: self.generation,
            request_id: self.generation,
        }
    }

    pub(in crate::features::insights) fn start_archive_refresh(&mut self, cx: &mut Context<Self>) {
        self.index_on_entry = None;
        // 任务由应用持有；即使准入失败，观察者也会收到中断状态。
        let _ = self.requests.refresh_archive(self.index_key());
        cx.notify();
    }
}
