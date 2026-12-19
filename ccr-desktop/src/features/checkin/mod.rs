//! Saved check-in accounts. Balances appear only when a local row stores them.
mod account_actions;
mod account_table;
mod balances;
mod catalog;
pub use catalog::CatalogPreferencesChanged;
mod catalog_drawer;
mod credentials;
mod enrollment;
mod extended;
mod history;
mod human;
mod jobs;
mod navigation;
mod operations;
mod overview;
mod providers;
mod recovery;
mod sampling;
mod schedule;
mod status;
mod surface;
mod workbench;
use crate::runtime::checkin::OperationState;
use account_actions::{CdkDraft, Confirmation};
use operations::Editor;
use std::sync::Arc;
use workbench::CheckinTab;

use crate::{
    locales::{is_chinese, service_error, text},
    runtime::{
        Services,
        checkin::{
            CheckinAccountRow, CheckinData, CheckinError, CheckinSnapshot, StoredBalance,
            StoredNumbers,
        },
    },
    shell::semantics,
    theme,
};
use ccr_app::runtime::{Completion, EnvironmentId, Platform, RequestKey, ResponseGate, TaskEvent};
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{
    Selectable,
    button::{Button, ButtonVariants},
};
use gpui_kit::{
    App, Context, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Task, Window, div, px,
};
use gpui_kit::{AppContext, Entity, Pixels, Point, ScrollHandle, Subscription};

// 字母、数字、连字符和下划线也能组成密钥。仅保留无需脱敏的普通标识符，并预留摘要前缀。
fn account_control_id(id: &str) -> std::borrow::Cow<'_, str> {
    if !id.starts_with("legacy-")
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        && ccr_checkin::services::checkin_service::redact_provider_feedback(id) == id
    {
        return id.into();
    }
    let digest = ccr_core::core::guarded_write::content_version_token(id.as_bytes());
    format!("legacy-{digest}").into()
}

#[derive(PartialEq, Eq)]
struct PriorAccount {
    created: chrono::DateTime<chrono::Utc>,
    provider_id: String,
    provider_created: Option<chrono::DateTime<chrono::Utc>>,
}

impl From<&CheckinAccountRow> for PriorAccount {
    fn from(row: &CheckinAccountRow) -> Self {
        Self {
            created: row.created,
            provider_id: row.provider_id.clone(),
            provider_created: row.provider_created,
        }
    }
}

pub struct CheckinView {
    services: Services,
    snapshot: Option<CheckinSnapshot>,
    // 只在读成功后切换分段，重读期间不从已清空的快照推断账户状态。
    show_overview: bool,
    dashboard: overview::Dashboard,
    selected: Option<String>,
    checked_ids: std::collections::BTreeSet<String>,
    // 重读时快照会被释放；仅保留有交互的账户身份，防止其他客户端复用旧 ID。
    prior_accounts: std::collections::HashMap<String, PriorAccount>,
    tab: CheckinTab,
    job_tab: CheckinTab,
    job_panel: jobs::JobPanel,
    search: Entity<InputState>,
    placeholder_chinese: bool,
    query: String,
    provider_filter: Option<String>,
    table: account_table::AccountTable,
    scroll: ScrollHandle,
    history: history::HistoryUi,
    navigation: navigation::Navigation,
    _search_changed: Subscription,
    generation: u64,
    gate: ResponseGate,
    task: Option<Task<()>>,
    busy: bool,
    message: Option<&'static str>,
    admission_error: Option<crate::runtime::checkin::OperationError>,
    focus: FocusHandle,
    operation: Arc<OperationState>,
    detail_operation: Option<(
        crate::runtime::checkin::RecordTarget,
        crate::runtime::checkin::CredentialTarget,
    )>,
    observation: Option<Task<()>>,
    _balance_timer: Option<Task<()>>,
    interval_options: bool,
    threshold: Option<sampling::Draft>,
    editor: Option<Editor>,
    schedule_draft: Option<schedule::Draft>,
    _schedule_task: Option<Task<()>>,
    _daily_task: Option<Task<()>>,
    notices: schedule::Notices,
    schedule_calendar: Option<Task<()>>,
    schedule_error: Option<crate::runtime::checkin::OperationError>,
    schedule_focus: Vec<FocusHandle>,
    enrollment_receipt: Option<enrollment::Receipt>,
    confirmation: Option<Confirmation>,
    human: Option<human::Review>,
    cdk: Option<CdkDraft>,
    directory: catalog::Directory,
    provider_detail: Option<String>,
    extended: Option<extended::ExtendedUi>,
}

pub(super) const PROFILE_DRAFT_PLATFORMS: [(Platform, &str); 2] =
    [(Platform::Claude, "claude"), (Platform::Codex, "codex")];

/// Non-sensitive handoff payload from a check-in catalog entry or configured provider
/// into a coding platform's unsaved profile draft.
///
/// Strictly omits cookies, access tokens, `api_user`, Authorization headers, and any
/// check-in credentials.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlatformProfileDraft {
    pub platform: Platform,
    pub suggested_name: String,
    pub base_url: String,
    pub source_provider_name: String,
}

impl gpui_kit::EventEmitter<PlatformProfileDraft> for CheckinView {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PlatformDraftAvailability {
    Ready(PlatformProfileDraft),
    Blocked {
        platform: Platform,
        key: &'static str,
        reason_en: &'static str,
        reason_zh: &'static str,
    },
}

pub(super) fn platform_key(platform: Platform) -> &'static str {
    match platform {
        Platform::Claude => "claude",
        Platform::Codex => "codex",
        _ => "other",
    }
}

pub(super) fn platform_draft_action_label(platform: Platform, cx: &App) -> &'static str {
    match platform {
        Platform::Claude => text(
            cx,
            "Bring into Claude Code profile",
            "带入 Claude Code 配置方案",
        ),
        Platform::Codex => text(cx, "Bring into Codex profile", "带入 Codex 配置方案"),
        _ => text(cx, "Bring into profile", "带入配置方案"),
    }
}

/// Strictly validate and normalize a declared platform endpoint URL.
///
/// Accepts canonical HTTPS URLs without userinfo, query strings, fragments,
/// backslashes, whitespace, or control characters, trimming only a trailing `/`.
pub(super) fn validate_platform_base_url(
    raw: &str,
) -> Result<String, (&'static str, &'static str)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err((
            "Platform endpoint URL is missing.",
            "未声明有效的平台接口地址。",
        ));
    }
    if trimmed.contains('\\') || trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err((
            "Invalid endpoint URL: contains whitespace, backslash, or control characters.",
            "接口地址非法：包含空白、反斜杠或控制字符。",
        ));
    }
    if trimmed.contains(['?', '#']) {
        return Err((
            "Invalid endpoint URL: query parameters and fragments are not allowed.",
            "接口地址非法：不允许包含查询参数或片段。",
        ));
    }
    let parsed = reqwest::Url::parse(trimmed)
        .map_err(|_| ("Invalid endpoint URL format.", "接口地址格式非法。"))?;
    if parsed.scheme() != "https" {
        return Err((
            "Endpoint URL must use HTTPS.",
            "接口地址必须使用 HTTPS 协议。",
        ));
    }
    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err((
            "Invalid endpoint URL: userinfo, query, and fragment are not allowed.",
            "接口地址非法：不允许包含 userinfo、query 或 fragment。",
        ));
    }
    if parsed.host_str().is_none_or(str::is_empty) {
        return Err((
            "Invalid endpoint URL: missing hostname.",
            "接口地址非法：缺少主机名。",
        ));
    }
    Ok(parsed.as_str().trim_end_matches('/').to_owned())
}

/// Build strictly non-sensitive draft availability descriptors for Claude Code and Codex
/// from a catalog entry's `platforms` declarations.
pub(super) fn collect_platform_drafts(
    entry: Option<&ccr_checkin::builtin_providers::CatalogProviderEntry>,
    source_provider_name: &str,
    provider_available: bool,
) -> Vec<PlatformDraftAvailability> {
    let Some(entry) = entry else {
        return Vec::new();
    };
    let Some(platforms) = entry.platforms.as_ref().and_then(|v| v.as_object()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (platform, key) in PROFILE_DRAFT_PLATFORMS {
        if !platforms.contains_key(key) {
            continue;
        }
        if !provider_available {
            out.push(PlatformDraftAvailability::Blocked {
                platform,
                key,
                reason_en: "Review provider address or protocol before creating a profile draft.",
                reason_zh: "请先核对提供商地址或协议，再带入配置方案草稿。",
            });
            continue;
        }
        let Some(raw_url) = entry.platform_base_url(key) else {
            out.push(PlatformDraftAvailability::Blocked {
                platform,
                key,
                reason_en: "Platform endpoint URL is missing.",
                reason_zh: "未声明有效的平台接口地址。",
            });
            continue;
        };
        match validate_platform_base_url(&raw_url) {
            Ok(base_url) => {
                let safe_source = ccr_checkin::services::checkin_service::redact_provider_feedback(
                    source_provider_name.trim(),
                );
                let suggested_name = if safe_source.is_empty() {
                    entry.id.clone()
                } else {
                    safe_source.clone()
                };
                out.push(PlatformDraftAvailability::Ready(PlatformProfileDraft {
                    platform,
                    suggested_name,
                    base_url,
                    source_provider_name: safe_source,
                }));
            }
            Err((reason_en, reason_zh)) => {
                out.push(PlatformDraftAvailability::Blocked {
                    platform,
                    key,
                    reason_en,
                    reason_zh,
                });
            }
        }
    }
    out
}

fn search_placeholder(cx: &App) -> &'static str {
    text(cx, "Search accounts or providers", "搜索账户或提供商")
}

impl CheckinView {
    pub fn new(services: Services, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(search_placeholder(cx)));
        let search_changed = cx.subscribe(&search, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let catalog_sources_root = if services.is_fixture() {
            services
                .profile_export_directory()
                .map(|dir| dir.join("catalog-sources"))
        } else {
            crate::runtime::checkin::catalog_sources::CatalogSourcesController::default_root_dir()
        };
        Self {
            search,
            placeholder_chinese: is_chinese(cx),
            query: String::new(),
            provider_filter: None,
            table: account_table::AccountTable::default(),
            scroll: ScrollHandle::new(),
            history: history::HistoryUi::new(window, cx),
            navigation: navigation::Navigation::new(cx),
            _search_changed: search_changed,
            operation: services.checkin_operation_state(),
            observation: None,
            _balance_timer: services
                .balance_timer_available()
                .then(|| sampling::timer(services.clone(), cx)),
            interval_options: false,
            threshold: None,
            editor: None,
            schedule_draft: None,
            _schedule_task: Self::start_schedule(&services, cx),
            _daily_task: Self::start_daily(&services, cx),
            notices: Default::default(),
            schedule_calendar: None,
            schedule_error: None,
            schedule_focus: Vec::new(),
            enrollment_receipt: None,
            confirmation: None,
            human: None,
            cdk: None,
            directory: catalog::Directory::new(catalog_sources_root, window, cx),
            provider_detail: None,
            extended: None,
            services,
            snapshot: None,
            show_overview: false,
            dashboard: Default::default(),
            selected: None,
            detail_operation: None,
            checked_ids: Default::default(),
            prior_accounts: Default::default(),
            tab: CheckinTab::Overview,
            job_tab: CheckinTab::Accounts,
            job_panel: jobs::JobPanel::default(),
            generation: 0,
            gate: ResponseGate::default(),
            task: None,
            busy: false,
            message: None,
            admission_error: None,
            focus: cx.focus_handle().tab_stop(false),
        }
    }

    pub(super) fn emit_profile_draft(
        &mut self,
        draft: PlatformProfileDraft,
        cx: &mut Context<Self>,
    ) {
        // 不提前关闭抽屉：若目标/当前页存在脏草稿且用户取消离开，签到页保持原状。
        cx.emit(draft);
    }

    pub fn focus_main(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        window.focus_next(cx);
    }

    #[cfg(test)]
    pub(super) fn set_catalog_sources_controller(
        &mut self,
        controller: crate::runtime::checkin::catalog_sources::CatalogSourcesController,
        cx: &mut Context<Self>,
    ) {
        self.directory.set_sources_controller(controller);
        cx.notify();
    }

    pub fn suspend(&mut self, cx: &mut Context<Self>) {
        self.human = None;
        self.admission_error = None;
        self.threshold = None;
        self.interval_options = false;
        self.task = None;
        self.observation = None;
        self.schedule_calendar = None;
        self.schedule_draft = None;
        self.editor = None;
        self.enrollment_receipt = None;
        self.extended = None;
        self.directory.suspend();
        self.provider_detail = None;
        self.tab = if self.operation.busy {
            self.job_tab
        } else {
            CheckinTab::Overview
        };
        self.checked_ids.clear();
        self.prior_accounts.clear();
        self.selected = None;
        self.history.invalidate();
        self.navigation.clear();
        self.operation = self.services.checkin_operation_state();
        self.confirmation = None;
        self.cdk = None;
        self.gate.clear();
        self.generation += 1;
        self.busy = false;
        cx.notify();
    }

    fn remember_active_accounts(&mut self) {
        if self.snapshot.is_some() {
            let editing = match self.editor.as_ref().map(|editor| &editor.kind) {
                Some(operations::EditorKind::Account(id)) => Some(id),
                _ => None,
            };
            self.prior_accounts = self
                .rows()
                .iter()
                .filter(|row| {
                    self.checked_ids.contains(&row.id)
                        || self.selected.as_ref() == Some(&row.id)
                        || editing == Some(&row.id)
                        || self
                            .extended
                            .as_ref()
                            .is_some_and(|ui| ui.accounts.contains(&row.id))
                })
                .map(|row| (row.id.clone(), PriorAccount::from(row)))
                .collect();
        }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.observe(cx);
        if self.tab == CheckinTab::Schedule {
            self.schedule_calendar = Some(Self::watch_schedule_day(&self.services, cx));
        }
        if self.busy {
            return;
        }
        self.generation += 1;
        let key = RequestKey {
            environment: EnvironmentId::Local("application".into()),
            platform: Platform::Claude,
            generation: self.generation,
            request_id: self.generation,
        };
        self.gate.replace(key.clone());
        self.busy = true;
        self.message = None;
        self.history.invalidate();
        self.remember_active_accounts();
        self.snapshot = None;
        match self.services.checkin_request(key.clone()) {
            Ok(mut subscription) => {
                self.task = Some(cx.spawn(async move |weak, cx| {
                    while let Some(event) = subscription.next().await {
                        if let TaskEvent::Terminal(result) = event {
                            let _ = weak.update(cx, |this, cx| {
                                if !this.gate.accepts(&key) {
                                    return;
                                }
                                this.busy = false;
                                match result.as_ref() {
                                    Completion::Success(snapshot) => {
                                        this.accept(snapshot.clone());
                                        this.open_notice_account(cx);
                                    }
                                    Completion::Failed(error) | Completion::CleanupFailed(error) => {
                                        this.message = Some(error.message());
                                    }
                                    Completion::Cancelled => {
                                        this.message = Some(
                                            "The check-in read did not finish. / 签到读取没有完成",
                                        );
                                    }
                                    Completion::WorkerFailed => {
                                        this.message = Some(
                                            "The check-in reader stopped without a result. / 签到读取没有返回结果",
                                        );
                                    }
                                }
                                cx.notify();
                            });
                            break;
                        }
                    }
                }));
            }
            Err(_) => {
                self.busy = false;
                self.message = Some(CheckinError::Storage.message());
            }
        }
        cx.notify();
    }

    fn accept(&mut self, snapshot: CheckinSnapshot) {
        self.invalidate_enrollment(&snapshot);
        if let CheckinSnapshot::Accounts(data) = &snapshot {
            self.dashboard.refresh(data);
        }
        let prior = std::mem::take(&mut self.prior_accounts);
        let rows = match &snapshot {
            CheckinSnapshot::Accounts(data) => data.accounts.as_slice(),
            CheckinSnapshot::NoDatabase => &[],
        };
        let current: std::collections::HashSet<_> = rows
            .iter()
            .filter(|row| {
                prior.get(&row.id).is_none_or(|previous| {
                    previous.provider_id == row.provider_id
                        && previous.created == row.created
                        && previous.provider_created == row.provider_created
                })
            })
            .map(|row| &row.id)
            .collect();
        self.checked_ids.retain(|id| current.contains(id));
        if let Some(ui) = &mut self.extended {
            ui.accounts.retain(|id| current.contains(id));
        }
        if let Some(operations::EditorKind::Account(id)) =
            self.editor.as_ref().map(|editor| &editor.kind)
            && !current.contains(id)
        {
            self.close_editor();
        }
        if self
            .selected
            .as_ref()
            .is_some_and(|id| !current.contains(id))
        {
            self.close_detail();
        }
        self.snapshot = Some(snapshot);
        self.refresh_draft_preview();
        self.reconcile_account_actions();
        self.show_overview = self.rows().is_empty();
        if self.tab == CheckinTab::Overview && self.show_overview {
            self.tab = CheckinTab::Accounts;
        }
        if self.tab == CheckinTab::Accounts && self.show_overview {
            self.extended = None;
        }
        if self.provider_filter.as_ref().is_some_and(|id| {
            !self
                .data()
                .is_some_and(|d| d.providers.iter().any(|p| &p.id == id))
        }) {
            self.provider_filter = None;
        }
    }

    fn matches_account(&self, a: &CheckinAccountRow) -> bool {
        self.table.matches(a)
            && self
                .provider_filter
                .as_ref()
                .is_none_or(|id| id == &a.provider_id)
            && (self.query.is_empty()
                || a.name.to_lowercase().contains(&self.query)
                || a.provider_name
                    .as_deref()
                    .is_some_and(|p| p.to_lowercase().contains(&self.query)))
    }

    fn reconcile_selection(&mut self) {
        if self.snapshot.is_some()
            && self
                .selected
                .as_ref()
                .is_some_and(|id| !self.rows().iter().any(|a| &a.id == id))
        {
            self.close_detail();
        }
    }

    fn data(&self) -> Option<&CheckinData> {
        match self.snapshot.as_ref() {
            Some(CheckinSnapshot::Accounts(data)) => Some(data),
            _ => None,
        }
    }

    fn rows(&self) -> &[CheckinAccountRow] {
        match self.snapshot.as_ref() {
            Some(CheckinSnapshot::Accounts(data)) => &data.accounts,
            _ => &[],
        }
    }
}

fn balance_lines(cx: &App, balance: &StoredBalance) -> Vec<String> {
    match balance {
        StoredBalance::Missing => {
            vec![text(cx, "No stored balance.", "没有已保存的余额。").to_string()]
        }
        StoredBalance::Unusable => vec![
            text(
                cx,
                "A stored balance row could not be shown.",
                "有一条已保存的余额，但无法显示其中的数字。",
            )
            .to_string(),
        ],
        StoredBalance::Numbers(numbers) => vec![numbers_line(cx, numbers)],
    }
}

fn numbers_line(cx: &App, numbers: &StoredNumbers) -> String {
    let currency = numbers
        .currency
        .as_deref()
        .unwrap_or_else(|| text(cx, "unknown unit", "单位未知"));
    if is_chinese(cx) {
        format!(
            "已保存剩余 {} {currency}。已保存总额 {}。已保存已用 {}。记录时间 {}。",
            numbers.remaining, numbers.total, numbers.used, numbers.recorded_at
        )
    } else {
        format!(
            "Stored remaining {} {currency}. Stored total {}. Stored used {}. Recorded at {}.",
            numbers.remaining, numbers.total, numbers.used, numbers.recorded_at
        )
    }
}

fn missing_last_checkin_time(cx: &App) -> &'static str {
    text(
        cx,
        "Last check-in time was not recorded.",
        "未记录上次签到时间。",
    )
}

fn identity_lines(cx: &App, account: &CheckinAccountRow) -> Vec<String> {
    let mut lines = vec![account.name.clone()];
    lines.push(format!(
        "ID · {}",
        ccr_checkin::services::checkin_service::redact_provider_feedback(&account.id)
    ));
    if account.session_renewed {
        lines.push(text(cx, "Session auto-renewed", "凭据已自动续期").to_owned());
    }
    for (label, value) in [
        (text(cx, "Note", "备注"), account.profile.note.clone()),
        (text(cx, "Group", "分组"), account.profile.group.clone()),
        (text(cx, "Tags", "标签"), account.profile.tags.join(", ")),
    ] {
        if !value.is_empty() {
            let safe = ccr_checkin::services::checkin_service::redact_provider_feedback(&value);
            lines.push(format!("{label} · {safe}"));
        }
    }
    lines.push(match account.provider_name.as_deref() {
        Some(name) => {
            if is_chinese(cx) {
                format!("提供商：{name}")
            } else {
                format!("Provider: {name}")
            }
        }
        None => text(cx, "Provider name is not stored.", "未保存提供商名称。").to_string(),
    });
    lines.push(
        if account.enabled {
            text(cx, "Enabled in the saved account.", "已保存的账户为启用。")
        } else {
            text(cx, "Disabled in the saved account.", "已保存的账户为停用。")
        }
        .to_string(),
    );
    lines.push(match account.last_checkin_at.as_deref() {
        Some(time) => {
            if is_chinese(cx) {
                format!("上次签到时间：{time}")
            } else {
                format!("Last check-in at {time}.")
            }
        }
        None => missing_last_checkin_time(cx).to_string(),
    });
    lines
}

impl Render for CheckinView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let chinese = is_chinese(cx);
        if chinese != self.placeholder_chinese {
            self.placeholder_chinese = chinese;
            self.history.update_language(window, cx);
            self.directory.update_language(window, cx);
            let placeholder = search_placeholder(cx);
            self.search.update(cx, |state, cx| {
                state.set_placeholder(placeholder, window, cx)
            });
        }
        if self.show_overview && !self.query.is_empty() {
            self.search
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        let query = self.search.read(cx).value().trim().to_lowercase();
        if query != self.query {
            self.query = query;
            self.table.rewind();
            self.reconcile_selection();
        }
        self.finish_catalog_add(window, cx);
        self.fill_account_credentials(window, cx);
        self.read_visible_history(cx);
        if self.tab == CheckinTab::Schedule || self.schedule_draft.is_some() {
            let count = self.rows().len();
            self.schedule_focus
                .resize_with(count, || cx.focus_handle().tab_stop(true));
        }
        self.render_workbench(window, cx)
    }
}

#[cfg(test)]
mod tests;
