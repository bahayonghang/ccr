use super::*;
use crate::runtime::checkin::{
    EnrollmentTarget, ExtendedCommand, ExtendedReport, Operation, OperationError, Outcome,
};
use ccr_checkin::{AccountProfile, protocol::ProviderTemplate};
use ccr_db::models::checkin::{
    CheckinStatus, CreateProviderRequest, UpdateAccountRequest, UpdateProviderRequest,
};
use gpui_kit::component::{
    ActiveTheme,
    input::{Input, InputState},
};
use gpui_kit::{AppContext, Entity};
use std::sync::Arc;

pub(super) enum EditorKind {
    Provider(Option<EnrollmentTarget>),
    Account(String),
    AddAccount(EnrollmentTarget, enrollment::Step),
}
pub(super) struct Editor {
    pub(super) token: bool,
    pub(super) kind: EditorKind,
    pub(super) fields: Vec<Entity<InputState>>,
    pub(super) initial_name: Option<String>,
    pub(super) reviewed_site: Option<EnrollmentTarget>,
    pub(super) initial_account: Option<CheckinAccountRow>,
    show_profile: bool,
    initial_enabled: bool,
    enabled: bool,
    pub(super) template: Option<ProviderTemplate>,
    pub(super) advanced_provider: bool,
    pub(super) credentials: super::credentials::CredentialRead,
    pub(super) auto_filled_api_user: Option<String>,
    placeholder_state: Option<(bool, bool, bool, bool)>,
    pub(super) _field_subscriptions: Vec<Subscription>,
    pub(super) focus: FocusHandle,
}

impl Editor {
    pub(super) fn sync_placeholders(&mut self, sub2api: bool, window: &mut Window, cx: &mut App) {
        let provider = matches!(self.kind, EditorKind::Provider(_));
        let state = (
            is_chinese(cx),
            sub2api,
            self.token,
            self.credentials.advanced,
        );
        if self.placeholder_state == Some(state) {
            return;
        }
        self.placeholder_state = Some(state);
        for (index, field) in self.fields.iter().enumerate() {
            let prompt = field_placeholder(index, provider, self.token, sub2api, cx);
            field.update(cx, |input, cx| input.set_placeholder(prompt, window, cx));
        }
    }
}

/// Structured sections rendered inside the check-in setup modal dialog.
pub(super) struct EditorModalParts {
    pub(super) title: &'static str,
    pub(super) subtitle: Option<gpui_kit::AnyElement>,
    pub(super) steps: Option<gpui_kit::AnyElement>,
    pub(super) body: gpui_kit::AnyElement,
    pub(super) footer: gpui_kit::AnyElement,
}
pub(super) fn status(cx: &App, value: CheckinStatus) -> &'static str {
    match value {
        CheckinStatus::Success => text(cx, "Check-in succeeded.", "签到成功。"),
        CheckinStatus::AlreadyCheckedIn => text(cx, "Already checked in.", "已签到。"),
        CheckinStatus::Failed => text(
            cx,
            "Check-in failed. Check the account credentials and provider access.",
            "签到失败，请检查账户凭据和提供商访问情况。",
        ),
        CheckinStatus::Skipped => text(
            cx,
            "Check-in skipped: account or provider disabled, or provider does not support it.",
            "已跳过：账户或提供商已停用，或提供商不支持签到。",
        ),
    }
}
pub(super) fn warning(id: &'static str, message: &'static str) -> gpui_kit::AnyElement {
    feedback(id, message, false)
}

pub(super) fn feedback(
    id: &'static str,
    message: &'static str,
    success: bool,
) -> gpui_kit::AnyElement {
    use gpui_kit::component::{Icon, IconName};
    div()
        .id(id)
        .test_support()
        .role(gpui_kit::Role::Status)
        .aria_label(message)
        .flex()
        .gap(px(theme::CONTROL_GAP))
        .child(
            div()
                .id(format!("{id}-icon"))
                .test_support()
                .flex_shrink_0()
                .child(
                    Icon::new(if success {
                        IconName::Info
                    } else {
                        IconName::TriangleAlert
                    })
                    .size(px(theme::NAV_ICON_SIZE)),
                ),
        )
        .child(div().min_w_0().flex_1().child(message))
        .into_any_element()
}

pub(super) fn error(cx: &App, value: OperationError) -> &'static str {
    match value {
        OperationError::TooManyTargets => text(
            cx,
            "Run now supports up to 1,000 accounts. Reduce the participating accounts.",
            "立即执行最多支持 1000 个账户，请减少参与账户。",
        ),
        OperationError::TargetsChanged => text(
            cx,
            "The accounts or providers changed. Review the targets again.",
            "账户或提供商已变化，请重新核对操作对象。",
        ),
        OperationError::ExportFailed => text(
            cx,
            "Could not export. Choose a new file in a writable folder and check disk space.",
            "导出失败。请在有写入权限的目录选择新文件，并检查剩余空间。",
        ),
        OperationError::ExportDestinationExists => text(
            cx,
            "That file already exists. Choose a new export path.",
            "目标文件已存在，请选择新的导出路径。",
        ),
        OperationError::FixturePath => text(
            cx,
            "Choose an absolute file path inside the fixture directory. Its parent directory must already exist.",
            "请选择演示数据目录内的绝对文件路径，且父目录必须已存在。",
        ),
        OperationError::ImportCredentials => text(
            cx,
            "Import rejected: encrypted cookies require the matching existing key, or a source with readable cookies. Existing credentials were retained.",
            "导入被拒绝：加密 Cookies 需要匹配的既有密钥，或使用可解密的来源；已有凭据已保留。",
        ),
        OperationError::ImportAssociation => text(
            cx,
            "Import blocked. Include a site for each account. Existing accounts must keep their site and user ID. Check request paths, authentication and cached credentials.",
            "导入已阻止。每个账户需要来源站点，已有账户不能改绑站点或用户 ID。请核对站点地址、请求路径、认证方式和缓存凭据。",
        ),
        OperationError::NoBackup => text(
            cx,
            "No import to undo. A first-time import has no previous database.",
            "没有可撤销的导入。首次建库没有旧库备份。",
        ),
        OperationError::RestoreConflict => text(
            cx,
            "Recovery stopped. Check the backup, changed configuration or new account history and site cache. No rows restored.",
            "恢复已停止。请检查备份、配置变更、新增流水或站点缓存。未恢复任何记录。",
        ),
        OperationError::PickerUnavailable => text(
            cx,
            "File picker unavailable. Enter an absolute file path below.",
            "文件选择器不可用，请手动输入绝对路径。",
        ),
        OperationError::ImportConflict => text(
            cx,
            "Source, key or local configuration changed. Preview again before importing.",
            "来源、密钥或本地配置已变化，请重新预览后导入。",
        ),
        OperationError::ImportInvalid => text(
            cx,
            "Import rejected. Check the legacy configuration format, file path and unsupported fields.",
            "导入被拒绝。请检查旧版配置格式、文件路径及不受支持的字段。",
        ),
        OperationError::Incompatible => text(
            cx,
            "Incompatible local database. Use a compatible version of CCR before saving.",
            "本机数据库版本不兼容，请使用匹配的 CCR 版本后再保存。",
        ),
        OperationError::BackupFailed => text(
            cx,
            "Could not verify the backup. The operation stopped. Check free space and permissions, then retry.",
            "备份未能通过校验，操作已停止。检查磁盘空间和写入权限后重试。",
        ),
        OperationError::MigrationFailed => text(
            cx,
            "Upgrade failed. Reload first. If unreadable, close all CCR clients and review the checkin-pre-*.bak backup alongside the shared database before restoring.",
            "升级失败，请先重读。若仍无法读取，请关闭所有 CCR 客户端，核对共享库同目录的 checkin-pre-*.bak 备份后再恢复。",
        ),
        OperationError::Storage => text(
            cx,
            "The operation did not finish. Read saved data before retrying; earlier items may already be saved.",
            "操作未完成。重试前请读取已保存数据，前面的条目可能已保存。",
        ),
        OperationError::Invalid => text(
            cx,
            "Check the required fields, unique provider name and cookies JSON object.",
            "请检查必填项、提供商名称是否重复，以及 Cookies JSON 对象。",
        ),
        OperationError::Busy => text(
            cx,
            "Another check-in task was running. This action was not submitted. Try again when it finishes.",
            "其他签到任务正在运行，本次操作未提交。请在任务结束后重试。",
        ),
        OperationError::Unsupported => text(
            cx,
            "Check-in is available only in Local.",
            "签到仅在本地环境可用。",
        ),
        OperationError::FixtureNetwork => text(
            cx,
            "Provider requests are disabled in fixture mode.",
            "演示数据模式禁止请求提供商。",
        ),
        OperationError::Interrupted => text(
            cx,
            "Operation interrupted; read saved data before retrying.",
            "操作中断，重试前请读取已保存的数据。",
        ),
        OperationError::DuplicateProvider => text(
            cx,
            "This provider is already configured.",
            "此提供商已配置。",
        ),
        OperationError::ProviderInUse => text(
            cx,
            "Linked accounts block deletion and endpoint changes. Add a separate site to change destinations.",
            "关联账户阻止删除或更改请求目标。更换地址请另建站点。",
        ),
        OperationError::ProviderUnavailable => text(
            cx,
            "This operation is unavailable for the selected provider. Check the protocol and enabled state.",
            "此站点暂不支持该操作，请核对协议和启停状态。",
        ),
        OperationError::CdkConfiguration => text(
            cx,
            "Check the CDK credentials and redemption method for this provider.",
            "请检查该提供商的 CDK 凭据和兑换方式。",
        ),
        OperationError::VerificationCookies => text(
            cx,
            "Use only the listed challenge cookies. Do not include session credentials.",
            "请只填写列出的验证 Cookie，不要包含会话凭据。",
        ),
        OperationError::PendingConfirmation => text(
            cx,
            "Check-in needs confirmation. Verify the status on the site.",
            "签到结果待确认，请到站点核实。",
        ),
        OperationError::Temporary => text(
            cx,
            "No check-in was submitted. Try again later.",
            "暂时无法查询，尚未提交签到，请稍后重试。",
        ),
        OperationError::BalanceUnit(issue) => match issue {
            ccr_checkin::BalanceUnitError::Unrecognized => text(
                cx,
                "Unknown balance unit. Balance unchanged.",
                "无法识别余额单位，余额未更新。",
            ),
            ccr_checkin::BalanceUnitError::Conflicting => text(
                cx,
                "Conflicting balance units. Balance unchanged.",
                "响应中的余额单位不一致，余额未更新。",
            ),
            ccr_checkin::BalanceUnitError::Conversion => text(
                cx,
                "Unsupported quota conversion. Balance unchanged.",
                "不支持该额度单位的换算，余额未更新。",
            ),
        },
        OperationError::Network => text(
            cx,
            "Provider request failed. Check connectivity and credentials.",
            "提供商请求失败，请检查连接和凭据。",
        ),
        OperationError::ProviderResponse => text(
            cx,
            "Check the provider's response before trying again.",
            "请先核对站点返回的原因。",
        ),
        OperationError::Challenge => text(
            cx,
            "Use manual verification on the site, then recheck the account.",
            "请到站点完成人工验证，再返回复查账户。",
        ),
        OperationError::Browser => text(
            cx,
            "Could not open the system browser. Check its settings and retry.",
            "无法打开系统浏览器，请检查默认浏览器设置后重试。",
        ),
        OperationError::ProfileDenied => text(
            cx,
            "Identity denied. Check profile:read on the site.",
            "身份查询被拒，请在站点核对 profile:read 权限。",
        ),
        OperationError::TokenInvalid => text(
            cx,
            "Check the name, numeric user ID and nap_ personal token. Model keys are unsupported.",
            "请核对账户名、数字用户 ID 和 nap_ 用户令牌。不能使用模型调用密钥。",
        ),
        OperationError::Credentials => text(
            cx,
            "Cookies are invalid or expired. Edit this account to replace them.",
            "Cookies 无效或已过期，请编辑账户并替换。",
        ),
        OperationError::CryptoKeyUnavailable => text(
            cx,
            "Restore the original device key and reopen the editor. If the database needs an upgrade, restore the key before any edit.",
            "请恢复原设备密钥后重新打开编辑器。若数据库需要升级，修改名称或启停状态前也须恢复密钥。",
        ),
    }
}
impl CheckinView {
    pub(super) fn observe(&mut self, cx: &mut Context<Self>) {
        if self.observation.is_some() {
            return;
        }
        let mut updates = self.services.observe_checkin();
        self.operation = updates.borrow_and_update().clone();
        if let Some(action) = self.operation.running_background_action() {
            self.job_panel.select_report(Some(action));
        }
        // 切页和打开工具会同步操作状态。只有观察者真正处理完成事件后才能推进这两个版本。
        let mut foreground_seen = self.operation.foreground_revision;
        let mut background_seen = self.operation.background_revision;
        self.observation = Some(cx.spawn(async move |weak, cx| {
            while updates.changed().await.is_ok() {
                let state = updates.borrow_and_update().clone();
                if weak
                    .update(cx, |this, cx| {
                        let foreground = foreground_seen != state.foreground_revision;
                        let refresh = foreground || background_seen != state.background_revision;
                        background_seen = state.background_revision;
                        // 每轮只自动切换一次，后续进度不能打断用户查阅另一份回执。
                        if let Some(action) = state.running_background_action()
                            && this.operation.running_background_action() != Some(action)
                        {
                            this.job_panel.select_report(Some(action));
                        }
                        // watch 可合并多次更新。只消费一次前台回执，后台进度不能重复关闭编辑器。
                        if foreground {
                            foreground_seen = state.foreground_revision;
                            this.record_first_checkin(&state);
                            if this.enrolling() {
                                this.finish_enrollment(&state);
                            } else if this.directory.pending.is_none()
                                && matches!(
                                    state.result,
                                    Some(Ok(Outcome::Saved | Outcome::Deleted))
                                )
                            {
                                if this
                                    .editor
                                    .as_ref()
                                    .and_then(|editor| editor.initial_account.as_ref())
                                    .is_some_and(|row| state.replaces_repair_link(row))
                                {
                                    this.focus_repaired_attempt();
                                }
                                this.close_editor();
                            }
                        }
                        this.operation = state;
                        if refresh {
                            // Replace any read started before the write completed.
                            this.busy = false;
                            this.refresh(cx);
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }
    pub(super) fn start(&mut self, operation: Operation, cx: &mut Context<Self>) -> bool {
        self.try_start(&mut Some(operation), cx)
    }

    pub(super) fn try_start(
        &mut self,
        operation: &mut Option<Operation>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.observe(cx);
        let generation = self.generation + 1;
        let key = RequestKey {
            environment: EnvironmentId::Local("application".into()),
            platform: Platform::Claude,
            generation,
            request_id: generation,
        };
        let is_job = matches!(operation, Some(Operation::Job(_)));
        let admission = if self.operation.busy {
            Err(OperationError::Busy)
        } else {
            self.services.try_start_checkin(key, operation)
        };
        // 未受理的点击没有前台回执，提示须独立于后台完成后的自动重读。
        if let Err(error) = admission {
            self.admission_error = Some(error);
            cx.notify();
            return false;
        }
        self.admission_error = None;
        self.generation = generation;
        self.confirmation = None;
        self.detail_operation = self
            .selected
            .as_deref()
            .and_then(|id| self.rows().iter().find(|row| row.id == id))
            .and_then(|row| Some((row.record_target()?, row.into())));
        if is_job {
            self.job_tab = self.tab;
            self.job_panel = Default::default();
            self.scroll.set_offset(Default::default());
            self.focus_control("job-toggle");
        }
        self.operation = self.services.checkin_operation_state();
        cx.notify();
        true
    }
    pub(super) fn edit(&mut self, kind: EditorKind, window: &mut Window, cx: &mut Context<Self>) {
        if self.operation.busy {
            return;
        }
        // 站点只有一种认证方式时直接进入填写凭据。
        let kind = match kind {
            EditorKind::AddAccount(target, enrollment::Step::Method)
                if !enrollment::token_choice(&target) =>
            {
                EditorKind::AddAccount(target, enrollment::Step::Credentials)
            }
            kind => kind,
        };
        let provider = matches!(kind, EditorKind::Provider(_));
        let mut initial_account = None;
        let mut account_name = None;
        let mut reviewed_site = None;
        let mut enabled = true;
        match &kind {
            EditorKind::Provider(Some(target)) => {
                enabled = target.enabled;
            }
            EditorKind::Account(id) => {
                if let Some(a) = self.rows().iter().find(|a| &a.id == id) {
                    account_name = Some(a.name.clone());
                    initial_account = Some(a.clone());
                    enabled = a.enabled;
                    reviewed_site = self
                        .data()
                        .and_then(|data| data.providers.iter().find(|p| p.id == a.provider_id))
                        .map(|p| p.target.clone());
                }
            }
            _ => {}
        }
        self.editor = Some(Editor {
            token: initial_account
                .as_ref()
                .is_some_and(|a| a.version.uses_token),
            kind,
            reviewed_site,
            enabled,
            template: None,
            advanced_provider: false,
            initial_enabled: enabled,
            credentials: super::credentials::CredentialRead::default(),
            auto_filled_api_user: None,
            placeholder_state: None,
            _field_subscriptions: Vec::new(),
            initial_name: account_name.clone(),
            fields: (0..7)
                .map(|index| {
                    let field = cx.new(|cx| {
                        InputState::new(window, cx).masked(!provider && (1..=3).contains(&index))
                    });
                    if let Some(row) = &initial_account {
                        let value = match index {
                            4 => row.profile.note.clone(),
                            5 => row.profile.group.clone(),
                            6 => row.profile.tags.join(", "),
                            _ => return field,
                        };
                        field.update(cx, |state, cx| state.set_value(value, window, cx));
                    }
                    field
                })
                .collect(),
            initial_account,
            show_profile: false,
            focus: cx.focus_handle().tab_stop(false),
        });
        if self.enrolling() {
            let entering = self.editor.as_ref().is_some_and(
                |editor| matches!(&editor.kind, EditorKind::AddAccount(_, step) if step.entering()),
            );
            if entering && let Some(field) = self.editor.as_ref().and_then(|e| e.fields.first()) {
                use gpui_kit::Focusable;
                window.focus(&field.read(cx).focus_handle(cx), cx);
            } else {
                self.focus_control("enroll-step");
            }
            self.enrollment_receipt = None;
            Arc::make_mut(&mut self.operation).result = None;
        } else if let Some(field) = self
            .editor
            .as_ref()
            .and_then(|editor| editor.fields.first())
        {
            use gpui_kit::Focusable;
            if let Some(name) = account_name {
                field.update(cx, |state, cx| state.set_value(name, window, cx));
            }
            window.focus(&field.read(cx).focus_handle(cx), cx);
        }
        self.attach_editor_subscriptions(window, cx);
        let sub2api = self
            .editor
            .as_ref()
            .and_then(|editor| match &editor.kind {
                EditorKind::AddAccount(target, _) => Some(target),
                _ => editor.reviewed_site.as_ref(),
            })
            .is_some_and(|target| super::enrollment::is_sub2api_target(self.data(), target));
        if let Some(editor) = self.editor.as_mut() {
            editor.sync_placeholders(sub2api, window, cx);
        }
        self.load_account_credentials(cx);
        self.confirmation = None;
        cx.notify();
    }

    pub(super) fn attach_editor_subscriptions(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(fields) = self.editor.as_ref().map(|e| e.fields.clone()) else {
            return;
        };
        let subscriptions: Vec<Subscription> = fields
            .iter()
            .enumerate()
            .map(|(index, field)| {
                cx.subscribe_in(field, window, move |this, _, event, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        if index == 3 {
                            this.sync_smart_api_user(window, cx);
                        } else if index == 2
                            && let Some(editor) = this.editor.as_mut()
                        {
                            let val = editor.fields[2].read(cx).value();
                            if editor.auto_filled_api_user.as_deref() != Some(val.as_str()) {
                                editor.auto_filled_api_user = None;
                            }
                        }
                        cx.notify();
                    }
                })
            })
            .collect();
        if let Some(editor) = self.editor.as_mut() {
            editor._field_subscriptions = subscriptions;
        }
    }
    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        if editor.credentials.loading || self.provider_review_pending(editor) {
            return;
        }
        let cookies = if !editor.token && !matches!(editor.kind, EditorKind::Provider(_)) {
            match editor.cookie_patch(cx) {
                Ok(value) => value,
                Err(error) => {
                    let mut state = (*self.operation).clone();
                    state.result = Some(Err(error));
                    self.operation = Arc::new(state);
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        let value = |index: usize| editor.fields[index].read(cx).value().to_string();
        let optional = |index: usize| {
            let field = value(index);
            (!field.is_empty()).then_some(field)
        };
        let enabled = (editor.enabled != editor.initial_enabled).then_some(editor.enabled);
        let profile = || AccountProfile::from_fields(&value(4), &value(5), &value(6));
        let operation = match &editor.kind {
            EditorKind::Provider(target) => {
                let mut request = UpdateProviderRequest {
                    name: optional(0),
                    base_url: optional(1),
                    checkin_path: optional(2),
                    balance_path: optional(3),
                    user_info_path: optional(4),
                    auth_header: optional(5),
                    auth_prefix: optional(6),
                    enabled,
                };
                if let Some(template) = editor.template {
                    template.apply(&mut request);
                }
                if let Some(target) = target {
                    Operation::UpdateProvider(
                        target.clone(),
                        Box::new(request),
                        self.linked_accounts(editor),
                    )
                } else {
                    Operation::AddProvider(CreateProviderRequest {
                        name: value(0),
                        base_url: value(1),
                        checkin_path: request.checkin_path,
                        balance_path: request.balance_path,
                        user_info_path: request.user_info_path,
                        auth_header: request.auth_header,
                        auth_prefix: request.auth_prefix,
                        builtin_id: None,
                    })
                }
            }
            EditorKind::AddAccount(..) => return,
            EditorKind::Account(_) => {
                let token = editor
                    .token
                    .then(|| optional(3))
                    .flatten()
                    .map(ccr_core::Secret::from);
                let request = UpdateAccountRequest {
                    name: optional(0).filter(|name| Some(name) != editor.initial_name.as_ref()),
                    cookies_json: cookies,
                    api_user: editor
                        .api_user_patch(optional(2).or_else(|| editor.extracted_api_user(cx))),
                    enabled,
                    extra_config: None,
                };
                let Some(initial) = &editor.initial_account else {
                    return;
                };
                let mut next = profile();
                // 仅规范化改过的输入，保留旧备注的空格和含逗号的单个标签。
                if value(4) == initial.profile.note {
                    next.note.clone_from(&initial.profile.note);
                }
                if value(5) == initial.profile.group {
                    next.group.clone_from(&initial.profile.group);
                }
                if value(6) == initial.profile.tags.join(", ") {
                    next.tags.clone_from(&initial.profile.tags);
                }
                let revision = if self.tab == CheckinTab::Records
                    || token.is_some()
                    || request.cookies_json.is_some()
                    || request.api_user.is_some()
                {
                    let Some(revision) = &editor.credentials.revision else {
                        return;
                    };
                    Some(revision.clone())
                } else {
                    None
                };
                Operation::EditAccount(
                    request,
                    Box::new(crate::runtime::checkin::AccountReview {
                        token,
                        initial: initial.clone(),
                        revision,
                        profile: (next != initial.profile).then_some(next),
                    }),
                )
            }
        };
        self.start(operation, cx);
    }
    pub(super) fn render_operation_result(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let locked = self.operation.busy;
        let mut section = div().flex_shrink_0();
        if !locked
            && self.tab == CheckinTab::Transfer
            && self.extended.as_ref().is_some_and(|e| e.hide_previous)
        {
            return section;
        }
        if self.tab == CheckinTab::Transfer
            && matches!(
                self.operation.extended.as_deref(),
                Some(
                    crate::runtime::checkin::ExtendedReport::Imported(_)
                        | crate::runtime::checkin::ExtendedReport::Restored { .. }
                        | crate::runtime::checkin::ExtendedReport::Exported { .. }
                )
            )
            && self.operation.result == Some(Ok(Outcome::Extended))
        {
            return section;
        }
        if locked {
            section=section.child(text(cx,"Operation running. You may leave this page; it will retain the result. Active provider calls cannot be cancelled.","操作正在运行。离开此页仍会保留结果；进行中的提供商请求无法取消。"));
        } else if let Some(ExtendedReport::Changed {
            action,
            backup,
            completed,
            failed,
            skipped,
        }) = self.operation.extended.as_deref()
        {
            use crate::runtime::checkin::AccountChange;
            let verb = match action {
                AccountChange::Delete => text(cx, "Deleted", "已删除"),
                AccountChange::Enabled(true) => text(cx, "Enabled", "已启用"),
                AccountChange::Enabled(false) => text(cx, "Disabled", "已停用"),
            };
            let mut summary = format!(
                "{}: {}; {}: {}",
                verb,
                completed.len(),
                text(cx, "Failed", "失败"),
                failed.len()
            );
            let not_attempted = text(cx, "Not attempted", "未尝试");
            if let Some(name) = backup {
                summary.push_str(&format!(
                    " · {} · backups/{name}",
                    text(cx, "Verified database backup", "已验证数据库备份")
                ));
            }
            if let Some(Err(value)) = self.operation.result {
                section = section.child(warning("checkin-operation-status", error(cx, value)));
                summary = format!("{summary}; {not_attempted}: {}", skipped.len());
            }
            let mut report = div()
                .id("checkin-tools-result")
                .test_support()
                .role(gpui_kit::Role::Status)
                .aria_label(summary.clone())
                .flex()
                .flex_col()
                .child(summary);
            for (items, verb) in [
                (completed, verb),
                (failed, text(cx, "Failed", "失败")),
                (skipped, not_attempted),
            ] {
                for account in items {
                    let line = format!("{verb} · {account}");
                    report = report.child(
                        div()
                            .id(format!("result-{verb}-{account}"))
                            .test_support()
                            .aria_label(line.clone())
                            .child(line),
                    );
                }
            }
            section = section.child(report);
        } else if let Some(result) = self.operation.result {
            let message = match result {
                Ok(Outcome::Extended)
                    if matches!(
                        self.operation.extended.as_deref(),
                        Some(
                            ExtendedReport::Inspection(_)
                                | ExtendedReport::WafSaved(_)
                                | ExtendedReport::CdkSaved { .. }
                                | ExtendedReport::Recharged { .. }
                        )
                    ) =>
                {
                    return section;
                }
                Ok(Outcome::Extended) => text(
                    cx,
                    "Account operation completed; see the result below.",
                    "账户操作完成，请查看下方结果。",
                ),
                Ok(Outcome::JobFinished) => text(cx, "Account results", "逐账户结果"),
                Ok(Outcome::Loaded) => text(cx, "Management data loaded.", "管理数据已读取。"),
                Ok(Outcome::Saved) => text(cx, "Check-in settings saved.", "签到设置已保存。"),
                Ok(Outcome::Deleted) => text(cx, "Deleted.", "已删除。"),
                Ok(Outcome::Checked(value)) => status(cx, value),
                Ok(Outcome::NoBalanceTargets) => text(
                    cx,
                    "No eligible accounts for this cycle. Review your balance refresh settings.",
                    "本轮无可刷新的账户，请核对定期刷新范围。",
                ),
                Ok(Outcome::BalanceRecent) => text(
                    cx,
                    "Refreshed in the last 30 seconds. Skipped.",
                    "30 秒内已刷新，已跳过。",
                ),
                Ok(Outcome::BalanceUpdated) => {
                    text(cx, "Balance refreshed and stored.", "余额已刷新并保存。")
                }
                Err(OperationError::Invalid)
                    if matches!(
                        self.editor.as_ref().map(|e| &e.kind),
                        Some(EditorKind::Provider(_))
                    ) =>
                {
                    return section.child(warning("checkin-operation-status", text(
                        cx,
                        "Check the required fields, HTTPS address and paths starting with /. Built-in names must match the catalog address.",
                        "请核对必填项、HTTPS 地址和以 / 开头的路径。内置名称须匹配目录地址。",
                    )));
                }
                Err(value) => {
                    return section.child(warning("checkin-operation-status", error(cx, value)));
                }
            };
            section = section.child(feedback(
                "checkin-operation-status",
                message,
                !matches!(result, Ok(Outcome::Checked(CheckinStatus::Failed))),
            ));
        }
        section
    }
    pub(super) fn render_selected_actions(
        &self,
        today: ccr_checkin::record_manager::AccountDay,
        cx: &mut Context<Self>,
    ) -> Vec<gpui_kit::AnyElement> {
        let mut children = Vec::new();
        let locked = self.operation.busy;
        if let Some(id) = self.selected.clone() {
            let records = self.record_target_for(&id);
            let records_locked = locked || records.is_none();
            children.push(
                (div()
                    .flex()
                    .flex_wrap()
                    .gap(px(theme::CONTROL_GAP))
                    .children((!self.first_checkin_available()).then(|| {
                        self.job_button(
                            "checkin-execute",
                            if today == ccr_checkin::record_manager::AccountDay::PendingConfirmation
                            {
                                text(cx, "Verify status", "核实状态")
                            } else {
                                text(cx, "Check in now", "立即签到")
                            },
                            crate::runtime::checkin::JobAction::Checkin,
                            crate::runtime::checkin::JobScope::Single(id.clone()),
                            false,
                            cx,
                        )
                    }))
                    .child(self.job_button(
                        "checkin-balance",
                        text(cx, "Refresh balance", "刷新余额"),
                        crate::runtime::checkin::JobAction::Balance,
                        crate::runtime::checkin::JobScope::Single(id),
                        false,
                        cx,
                    ))
                    .child(semantics::button(
                        Button::new("checkin-records")
                            .label(text(cx, "Read records", "读取记录"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_records(records.clone(), window, cx)
                            })),
                        records_locked,
                        false,
                        cx,
                    )))
                .into_any_element(),
            );
        }

        children
    }

    pub(super) fn account_controls(
        &self,
        index: usize,
        a: &CheckinAccountRow,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let locked = self.operation.busy;
        let id = a.id.clone();

        let toggle = crate::runtime::checkin::ChangeTarget::from(a);
        let enabled = a.enabled;
        div()
            .flex()
            .flex_wrap()
            .gap(px(theme::CONTROL_GAP))
            .child(
                self.origin_control(
                    "toggle",
                    semantics::ghost_button(
                        Button::new("checkin-toggle-account")
                            .label(if enabled {
                                text(cx, "Disable account", "停用账户")
                            } else {
                                text(cx, "Enable account", "启用账户")
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.focus_control("toggle");
                                this.start(
                                    Operation::Extended(ExtendedCommand::Change(
                                        crate::runtime::checkin::AccountChange::Enabled(!enabled),
                                        vec![toggle.clone()],
                                    )),
                                    cx,
                                );
                            })),
                        locked,
                        false,
                        cx,
                    ),
                ),
            )
            .child(
                self.origin_control(
                    "edit",
                    semantics::button(
                        Button::new(("checkin-edit-account", index))
                            .label(text(cx, "Edit account", "编辑账户"))
                            .ghost()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_account_credentials(&id, "edit", window, cx)
                            })),
                        locked,
                        false,
                        cx,
                    ),
                ),
            )
    }

    pub(super) fn account_danger(
        &self,
        account: &CheckinAccountRow,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let delete = account.id.clone();
        let message = text(
            cx,
            "Deleting this account removes its credentials, notes, tags, groups, check-in records and balance history. A local database backup is verified first.",
            "删除此账户会移除凭据、备注、标签、分组、签到记录和余额历史。删除前会备份并校验本机数据库。",
        );
        div()
            .flex()
            .flex_col()
            .gap(px(theme::CONTROL_GAP))
            .child(crate::shell::badge::section_heading(
                text(cx, "Danger zone", "危险操作"),
                None,
                cx,
            ))
            .child(warning("checkin-danger", message))
            .child(
                div().flex().child(
                    self.origin_control(
                        "account-delete",
                        semantics::ghost_button(
                            Button::new("checkin-detail-delete")
                                .label(text(cx, "Delete account", "删除账户"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.confirm_change(
                                        crate::runtime::checkin::AccountChange::Delete,
                                        [delete.clone()].into(),
                                        "account-delete",
                                        cx,
                                    );
                                })),
                            self.operation.busy,
                            false,
                            cx,
                        ),
                    ),
                ),
            )
    }

    pub(super) fn render_editor_modal(&self, cx: &mut Context<Self>) -> Option<EditorModalParts> {
        // 副标题、表单、字段行与页脚各自放进不内联的函数：debug 构建下元素临时值只在
        // 各自调用期间占栈，避免与开户步骤叠加后撑爆 Windows 主线程栈。
        let editor = self.editor.as_ref()?;
        let target = match &editor.kind {
            EditorKind::AddAccount(target, _) => Some(target),
            _ => editor.reviewed_site.as_ref(),
        };
        let enrollment = target.and_then(|target| {
            self.data()
                .and_then(|data| data.providers.iter().find(|p| &p.target == target))
        });
        let adding_account = self.enrolling();
        let locked = self.operation.busy
            || editor.credentials.loading
            || (self.tab == CheckinTab::Records && editor.credentials_locked())
            || self.provider_review_pending(editor)
            || (adding_account && enrollment.is_none());
        let provider = matches!(editor.kind, EditorKind::Provider(_));
        let title = match &editor.kind {
            EditorKind::Provider(None) => text(cx, "Custom provider", "自定义提供商"),
            EditorKind::Provider(Some(_)) => text(cx, "Edit provider", "编辑提供商"),
            EditorKind::Account(_) => text(cx, "Edit account", "编辑账户"),
            EditorKind::AddAccount(..) => text(cx, "Add check-in account", "添加签到账户"),
        };
        let subtitle = (!provider && self.snapshot.is_some()).then(|| {
            let label = enrollment
                .map(|p| p.address_label(cx))
                .unwrap_or_else(|| error(cx, OperationError::TargetsChanged).to_owned());
            enrollment_target_label(label, cx)
        });
        let steps = match &editor.kind {
            EditorKind::AddAccount(target, step) => {
                Some(self.enrollment_step_indicator(step, target, locked, cx))
            }
            _ => None,
        };
        let (extra, footer) = match &editor.kind {
            EditorKind::AddAccount(target, step) => {
                let (extra, footer) = self.enrollment_modal_parts(target, step, locked, cx);
                (Some(extra), footer)
            }
            _ => (None, self.editor_footer(editor, locked, cx)),
        };
        let body = self.editor_form(editor, adding_account, locked, extra, cx);
        Some(EditorModalParts {
            title,
            subtitle,
            steps,
            body,
            footer,
        })
    }

    /// 开户步骤的正文（追加在表单末尾）与页脚。
    #[inline(never)]
    fn enrollment_modal_parts(
        &self,
        target: &EnrollmentTarget,
        step: &enrollment::Step,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> (gpui_kit::AnyElement, gpui_kit::AnyElement) {
        // 焦点锚点由 enrollment_parts 按步骤放在正文或页脚主操作上。
        let (enroll_body, enroll_footer) = self.enrollment_parts(target, step, locked, cx);
        (
            enroll_body.into_any_element(),
            enroll_footer.into_any_element(),
        )
    }

    #[inline(never)]
    fn editor_form(
        &self,
        editor: &Editor,
        adding_account: bool,
        locked: bool,
        extra: Option<gpui_kit::AnyElement>,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let provider = matches!(editor.kind, EditorKind::Provider(_));
        let mut form = div()
            .id("checkin-editor")
            .test_support()
            .flex()
            .flex_col()
            .gap(px(theme::CONTROL_GAP + 4.))
            .min_w_0();
        if let Some(notice) = editor_notice(editor, provider, adding_account, cx) {
            form = form.child(notice);
        }
        if editor.credentials.loading {
            form = form.child(credential_loading(cx));
        }
        if let Some(error) = editor.credentials.failed {
            form =
                form.child(self.credential_read_error_row(error, editor.credentials.loading, cx));
        }
        let order: &[usize] = if matches!(editor.kind, EditorKind::AddAccount(_, ref step) if !step.entering())
        {
            &[]
        } else if provider
            && (!editor.advanced_provider
                || editor.provider_template() == ProviderTemplate::Unknown)
        {
            &[0, 1]
        } else if provider && editor.provider_template() == ProviderTemplate::BalanceOnly {
            &[0, 1, 3, 4, 5, 6]
        } else if provider {
            &[0, 1, 2, 3, 4, 5, 6]
        } else if editor.token && !adding_account {
            &[0, 3, 4, 5, 6]
        } else if editor.credentials.advanced {
            &[0, 1, 2, 4, 5, 6]
        } else {
            &[0, 3, 2, 4, 5, 6]
        };
        let sub2api = match &editor.kind {
            EditorKind::AddAccount(target, _) => Some(target),
            _ => editor.reviewed_site.as_ref(),
        }
        .is_some_and(|target| super::enrollment::is_sub2api_target(self.data(), target));
        for &index in order {
            if !provider && !editor.token && index == 1 && editor.credentials.advanced {
                form = form.child(self.advanced_cookies_button(editor, locked, cx));
            }
            if !provider && index == 4 {
                if !editor.token && !editor.credentials.advanced && order.contains(&3) {
                    form = form.child(self.advanced_cookies_button(editor, locked, cx));
                }
                form = form.child(self.profile_disclosure(editor, locked, cx));
            }
            if !provider && index >= 4 && !editor.show_profile {
                continue;
            }
            form = form.child(self.editor_field_row(
                editor,
                index,
                provider,
                adding_account,
                sub2api,
                locked,
                cx,
            ));
            if provider && index == 1 {
                form = form.child(self.provider_settings(editor, locked, cx));
            }
        }
        form.children(extra).into_any_element()
    }

    #[inline(never)]
    fn credential_read_error_row(
        &self,
        error: OperationError,
        loading: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(theme::CONTROL_GAP))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(super::credentials::read_error_notice(error, cx)),
            )
            .child(surface::outlined_button(
                Button::new("checkin-credential-retry")
                    .label(text(cx, "Retry", "重试"))
                    .on_click(cx.listener(|this, _, _, cx| this.load_account_credentials(cx))),
                self.operation.busy || loading,
                loading,
                cx,
            ))
            .into_any_element()
    }

    #[inline(never)]
    fn profile_disclosure(
        &self,
        editor: &Editor,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        use gpui_kit::component::{IconName, button::ButtonRounded};
        let layers = theme::layers(cx);
        let filled = [4usize, 5, 6]
            .into_iter()
            .filter(|&idx| !editor.fields[idx].read(cx).value().trim().is_empty())
            .count();
        let label = if filled > 0 {
            if is_chinese(cx) {
                format!("备注、分组和标签（{filled}）")
            } else {
                format!("Note, group and tags ({filled})")
            }
        } else {
            text(cx, "Note, group and tags", "备注、分组和标签").to_owned()
        };
        let chevron = if editor.show_profile {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        let button = Button::new("checkin-edit-profile")
            .w_full()
            .justify_start()
            .outline()
            .shadow_none()
            .bg(layers.well.color())
            .border_color(if editor.show_profile {
                layers.stroke_strong.color()
            } else {
                layers.divider.color()
            })
            .rounded(ButtonRounded::Size(px(theme::INPUT_RADIUS)))
            .icon(chevron)
            .label(label)
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(editor) = this.editor.as_mut() {
                    editor.show_profile = !editor.show_profile;
                }
                cx.notify();
            }));
        semantics::disclosure(
            semantics::button(button, locked, false, cx),
            editor.show_profile,
        )
        .rounded(ButtonRounded::Size(px(theme::INPUT_RADIUS)))
        .into_any_element()
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn editor_field_row(
        &self,
        editor: &Editor,
        index: usize,
        provider: bool,
        adding_account: bool,
        sub2api: bool,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let (en, zh) = field_label(index, provider, editor.token);
        let label = text(cx, en, zh);
        let required = field_is_required(
            index,
            provider,
            adding_account,
            editor.token,
            sub2api,
            editor.credentials.advanced,
        );
        let requirement_label = if required {
            text(cx, "Required", "必填")
        } else {
            text(cx, "Optional", "选填")
        };
        let field = &editor.fields[index];
        let summary_el = if !provider && !editor.token && !editor.credentials.advanced && index == 3
        {
            editor
                .smart_summary(cx)
                .map(|result| smart_paste_summary_view(index, result, cx))
        } else {
            None
        };
        let inline_error = if summary_el.is_some()
            && !provider
            && !editor.token
            && !editor.credentials.advanced
            && index == 3
        {
            None
        } else {
            inline_field_error(editor, index, provider, sub2api, cx)
                .map(|message| field_inline_error(index, message, cx))
        };
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .min_w_0()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .child(
                        div()
                            .id(format!("checkin-caption-{index}"))
                            .test_support()
                            .role(gpui_kit::Role::Label)
                            .aria_label(label)
                            .text_size(theme::text_size(theme::META_SIZE))
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .child(label),
                    )
                    .child(
                        div()
                            .id(format!("checkin-required-{index}"))
                            .test_support()
                            .text_size(theme::text_size(theme::META_SIZE - 1.))
                            .text_color(if required {
                                cx.theme().primary
                            } else {
                                cx.theme().muted_foreground
                            })
                            .child(requirement_label),
                    ),
            )
            .child(
                div().min_w_0().w_full().child(
                    Input::new(field)
                        .id(format!("checkin-input-{index}"))
                        .disabled(
                            locked
                                || ((1..=3).contains(&index) && editor.credentials_locked())
                                || (provider && index != 0 && self.linked_accounts(editor) > 0),
                        )
                        .aria_label(label)
                        .accessibility_id(format!("checkin-field-{index}")),
                ),
            )
            .children(summary_el)
            .children(inline_error)
            .into_any_element()
    }

    #[inline(never)]
    fn advanced_cookies_button(
        &self,
        editor: &Editor,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        use gpui_kit::component::{IconName, button::ButtonRounded};
        let layers = theme::layers(cx);
        let expanded = editor.credentials.advanced;
        let chevron = if expanded {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        let button = Button::new("checkin-advanced-cookies")
            .self_start()
            .outline()
            .shadow_none()
            .bg(layers.well.color())
            .border_color(if expanded {
                layers.stroke_strong.color()
            } else {
                layers.divider.color()
            })
            .px(px(10.))
            .text_size(theme::text_size(theme::META_SIZE))
            .icon(chevron)
            .label(text(
                cx,
                "Edit all cookies (advanced)",
                "编辑全部 Cookie（高级）",
            ))
            .on_click(cx.listener(|this, _, window, cx| this.advanced_cookies(window, cx)));
        semantics::disclosure(
            semantics::button(button, locked || editor.credentials_locked(), false, cx),
            expanded,
        )
        .rounded(ButtonRounded::Size(px(theme::INPUT_RADIUS)))
        .into_any_element()
    }

    #[inline(never)]
    fn editor_footer(
        &self,
        editor: &Editor,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let mut footer_left = div().flex().items_center().gap(px(theme::CONTROL_GAP));
        if matches!(
            editor.kind,
            EditorKind::Account(_) | EditorKind::Provider(Some(_))
        ) {
            footer_left = footer_left.child(surface::outlined_button(
                Button::new("checkin-editor-enabled")
                    .label(if editor.enabled {
                        text(cx, "Enabled", "已启用")
                    } else {
                        text(cx, "Disabled", "已停用")
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(editor) = &mut this.editor {
                            editor.enabled = !editor.enabled;
                        }
                        cx.notify();
                    })),
                locked,
                false,
                cx,
            ));
        }
        let footer_right = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(theme::CONTROL_GAP))
            .child(semantics::button(
                Button::new("checkin-cancel-edit")
                    .label(text(cx, "Cancel editing", "取消编辑"))
                    .ghost()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_editor();
                        cx.notify();
                    })),
                self.operation.foreground_busy(),
                false,
                cx,
            ))
            .child(semantics::button(
                Button::new("checkin-save")
                    .primary()
                    .label(text(cx, "Save", "保存"))
                    .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                locked,
                false,
                cx,
            ));
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(theme::CONTROL_GAP))
            .child(footer_left)
            .child(footer_right)
            .into_any_element()
    }
}

/// 编辑器第 `index` 个输入框的中英文 placeholder 与格式示例（不含真实凭据）。
fn field_placeholder(
    index: usize,
    provider: bool,
    token: bool,
    sub2api: bool,
    cx: &App,
) -> &'static str {
    if provider {
        return match index {
            0 => text(cx, "e.g. My Relay Site", "例如：常用中转站"),
            1 => text(cx, "https://api.example.com", "https://api.example.com"),
            2 => text(cx, "/api/user/checkin", "/api/user/checkin"),
            3 => text(cx, "/api/user/self", "/api/user/self"),
            4 => text(cx, "/api/user/self", "/api/user/self"),
            5 => text(cx, "New-Api-User", "New-Api-User"),
            6 => text(cx, "Bearer ", "Bearer "),
            _ => "",
        };
    }
    match index {
        0 => text(cx, "e.g. Main Account", "例如：主账号"),
        1 => text(
            cx,
            r#"{"session":"...","cf_clearance":"..."}"#,
            r#"{"session":"...","cf_clearance":"..."}"#,
        ),
        2 => text(
            cx,
            "e.g. 12345 (auto-filled when pasted)",
            "例如：12345（智能粘贴可自动填入）",
        ),
        3 if sub2api => text(
            cx,
            "Paste JWT, Authorization: Bearer <jwt>, JSON, or cURL",
            "粘贴 JWT、Authorization: Bearer <jwt>、JSON 或 cURL",
        ),
        3 if token => text(cx, "nap_...", "nap_..."),
        3 => text(
            cx,
            "Cookie, headers, JSON, cURL, or Bearer JWT",
            "支持粘贴 Cookie 串、请求头、JSON、cURL 或 Bearer JWT",
        ),
        4 => text(cx, "Optional note for this account", "可选：账户备注说明"),
        5 => text(cx, "e.g. personal / team", "例如：个人 / 团队"),
        6 => text(cx, "e.g. primary, backup", "例如：主力, 备用"),
        _ => "",
    }
}

fn field_is_required(
    index: usize,
    provider: bool,
    adding_account: bool,
    token: bool,
    sub2api: bool,
    advanced: bool,
) -> bool {
    if provider {
        return matches!(index, 0 | 1);
    }
    if !adding_account {
        return index == 0;
    }
    match index {
        0 => true,
        1 => advanced,
        2 => token && !sub2api,
        3 => !advanced,
        _ => false,
    }
}

fn inline_field_error(
    editor: &Editor,
    index: usize,
    provider: bool,
    sub2api: bool,
    cx: &App,
) -> Option<&'static str> {
    let raw = editor.fields[index].read(cx).value();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if provider {
        return match index {
            0 if raw.chars().any(char::is_control) => Some(text(
                cx,
                "Name cannot contain control characters.",
                "名称不能包含控制字符。",
            )),
            1 if ccr_checkin::protocol::normalized_address(trimmed).is_none() => Some(text(
                cx,
                "Use an HTTPS base URL (plain HTTP is allowed for localhost only).",
                "请填写 HTTPS 基础地址（仅 localhost 允许 HTTP）。",
            )),
            2..=4
                if !trimmed.starts_with('/')
                    || trimmed.starts_with("//")
                    || trimmed.contains(['\\', '?', '#', '%'])
                    || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
                    || trimmed.split('/').any(|s| matches!(s, "." | "..")) =>
            {
                Some(text(
                    cx,
                    "Paths must start with / without spaces, queries, or .. segments.",
                    "路径须以 / 开头，且不能含空格、查询参数或 .. 片段。",
                ))
            }
            _ => None,
        };
    }
    match index {
        0 if raw.chars().any(char::is_control) || ccr_checkin::access::contains_token(&raw) => {
            Some(text(
                cx,
                "Avoid control characters or secret tokens in account names.",
                "账户名称不能包含控制字符或密钥令牌。",
            ))
        }
        1 => ccr_checkin::credential_parse::parse_credentials_input(trimmed, false)
            .err()
            .map(|err| credential_parse_error_copy(err, cx)),
        2 if trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
            || (editor.token && !sub2api && !trimmed.bytes().all(|b| b.is_ascii_digit())) =>
        {
            Some(if editor.token && !sub2api {
                text(
                    cx,
                    "Personal token mode requires a numeric user ID.",
                    "访问令牌模式需填写数字用户 ID。",
                )
            } else {
                text(
                    cx,
                    "API user ID cannot contain spaces or control characters.",
                    "API 用户标识不能包含空格或控制字符。",
                )
            })
        }
        3 if editor.token => {
            let invalid = trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
                || (!sub2api && !trimmed.starts_with("nap_"));
            invalid.then(|| {
                if sub2api {
                    text(
                        cx,
                        "Enter a valid Sub2API Bearer JWT without spaces.",
                        "请输入不含空格的有效 Sub2API Bearer JWT。",
                    )
                } else {
                    text(
                        cx,
                        "Personal tokens start with nap_ and cannot contain spaces.",
                        "个人访问令牌须以 nap_ 开头且不能含空格。",
                    )
                }
            })
        }
        4..=6 if ccr_checkin::access::contains_token(&raw) => Some(text(
            cx,
            "Do not store secret tokens in notes, groups, or tags.",
            "请勿在备注、分组或标签中填写密钥令牌。",
        )),
        _ => None,
    }
}

fn credential_parse_error_copy(
    error: ccr_checkin::credential_parse::CredentialParseError,
    cx: &App,
) -> &'static str {
    use ccr_checkin::credential_parse::CredentialParseError;
    match error {
        CredentialParseError::Empty => text(cx, "Credential input is empty.", "凭据内容为空。"),
        CredentialParseError::DuplicateCookieKey => text(
            cx,
            "Conflicting duplicate credential keys were detected.",
            "检测到冲突的重复键名，请移除重复项。",
        ),
        CredentialParseError::InvalidApiUser => text(
            cx,
            "Extracted API user ID is invalid or conflicting.",
            "提取的 API 用户标识格式无效或存在冲突。",
        ),
        CredentialParseError::InvalidFormat => text(
            cx,
            "Unrecognized credential format. Paste a Cookie string, headers, JSON, cURL, or Bearer token.",
            "未能识别凭据格式，请粘贴 Cookie 串、请求头、JSON、cURL 或 Bearer 令牌。",
        ),
    }
}

#[inline(never)]
fn field_inline_error(index: usize, message: &'static str, cx: &App) -> gpui_kit::AnyElement {
    use gpui_kit::component::{Icon, IconName};
    let danger = theme::tone_colors(theme::Tone::Danger, cx.theme().mode);
    div()
        .id(format!("checkin-inline-error-{index}"))
        .test_support()
        .role(gpui_kit::Role::Status)
        .aria_label(message)
        .flex()
        .items_start()
        .gap(px(4.))
        .text_size(theme::text_size(theme::META_SIZE - 1.))
        .text_color(danger.ink)
        .child(
            div()
                .flex_shrink_0()
                .pt(px(1.))
                .child(Icon::new(IconName::TriangleAlert).size(px(12.))),
        )
        .child(div().min_w_0().flex_1().child(message))
        .into_any_element()
}

#[inline(never)]
fn smart_paste_summary_view(
    index: usize,
    result: Result<
        ccr_checkin::credential_parse::SmartCredentialSummary,
        ccr_checkin::credential_parse::CredentialParseError,
    >,
    cx: &App,
) -> gpui_kit::AnyElement {
    use ccr_checkin::credential_parse::{DetectedCredentialKind, SmartCredentialFormat};
    use gpui_kit::component::{Icon, IconName};
    match result {
        Err(err) => field_inline_error(index, credential_parse_error_copy(err, cx), cx),
        Ok(summary) => {
            let format_label = match summary.format {
                SmartCredentialFormat::Cookie => "Cookie",
                SmartCredentialFormat::Header => text(cx, "Header", "请求头"),
                SmartCredentialFormat::Json => "JSON",
                SmartCredentialFormat::Curl => "cURL",
                SmartCredentialFormat::Bearer => "Bearer",
            };
            let keys = if is_chinese(cx) {
                summary.recognized_keys.join("、")
            } else {
                summary.recognized_keys.join(", ")
            };
            let kind_suffix = match summary.token_kind {
                Some(DetectedCredentialKind::PersonalToken) => Some(text(
                    cx,
                    "Personal token detected — switch to personal token auth if supported.",
                    "检测到个人访问令牌，若站点支持请切换为令牌方式。",
                )),
                Some(DetectedCredentialKind::RefreshCookie) => {
                    Some(text(cx, "Auto-renew cookie", "自动续期 Cookie"))
                }
                Some(DetectedCredentialKind::BearerToken) => Some("Bearer JWT"),
                Some(DetectedCredentialKind::LegacyCookie) | None => None,
            };
            let is_pat = summary.token_kind == Some(DetectedCredentialKind::PersonalToken);
            let tone = if is_pat {
                theme::Tone::Warning
            } else {
                theme::Tone::Info
            };
            let colors = theme::tone_colors(tone, cx.theme().mode);
            let mut text_line = if is_chinese(cx) {
                format!("{format_label} · 已识别：{keys}")
            } else {
                format!("{format_label} · Detected: {keys}")
            };
            if let Some(extra) = kind_suffix {
                text_line.push_str(" · ");
                text_line.push_str(extra);
            }
            div()
                .id("checkin-smart-paste-summary")
                .test_support()
                .role(gpui_kit::Role::Status)
                .aria_label(text_line.clone())
                .w_full()
                .min_w_0()
                .rounded(px(theme::INPUT_RADIUS))
                .bg(colors.fill)
                .border_1()
                .border_color(colors.edge)
                .px(px(8.))
                .py(px(4.))
                .flex()
                .items_start()
                .gap(px(6.))
                .text_size(theme::text_size(theme::META_SIZE - 1.))
                .text_color(colors.ink)
                .child(
                    div().flex_shrink_0().pt(px(1.)).child(
                        Icon::new(if is_pat {
                            IconName::TriangleAlert
                        } else {
                            IconName::Info
                        })
                        .size(px(12.)),
                    ),
                )
                .child(div().min_w_0().flex_1().child(text_line))
                .into_any_element()
        }
    }
}

/// 编辑器第 `index` 个输入框的中英文标签；顺序与 `Editor::fields` 一致。
fn field_label(index: usize, provider: bool, token: bool) -> (&'static str, &'static str) {
    const PROVIDER: [(&str, &str); 7] = [
        ("Name", "名称"),
        ("Base URL", "基础 URL"),
        ("Check-in path", "签到路径"),
        ("Balance path", "余额路径"),
        ("User info path", "用户信息路径"),
        ("Auth header", "认证头"),
        ("Auth prefix", "认证前缀"),
    ];
    const ACCOUNT: [(&str, &str); 7] = [
        ("Account name", "账户名称"),
        ("Cookies JSON", "Cookies JSON"),
        ("API user", "API 用户标识"),
        ("Session cookie", "Session Cookie"),
        ("Note", "备注"),
        ("Group", "分组"),
        ("Tags (comma separated)", "标签（逗号分隔）"),
    ];
    if provider {
        PROVIDER[index]
    } else if token && index == 3 {
        ("Personal token", "用户访问令牌")
    } else {
        ACCOUNT[index]
    }
}

#[inline(never)]
fn enrollment_target_label(label: String, cx: &App) -> gpui_kit::AnyElement {
    div()
        .id("checkin-enrollment-target")
        .test_support()
        .role(gpui_kit::Role::Label)
        .aria_label(label.clone())
        .text_size(theme::text_size(theme::META_SIZE))
        .text_color(cx.theme().muted_foreground)
        .child(label)
        .into_any_element()
}

#[inline(never)]
fn editor_notice(
    editor: &Editor,
    provider: bool,
    adding_account: bool,
    cx: &App,
) -> Option<gpui_kit::AnyElement> {
    let message = if editor.token && !adding_account {
        text(
            cx,
            "Leave blank to keep the token. Saving a replacement checks the same site user online first and backs up the database.",
            "留空保留令牌。保存新令牌前将联网核对此站点的原用户，并备份数据库。",
        )
    } else if !provider && !adding_account {
        text(
            cx,
            "For edits, blank fields retain saved values. Session changes keep other cookies. Credentials are encrypted before storage. Browser login is not available here.",
            "编辑时留空保留原值。修改 Session 会保留其他 Cookie，凭据写入前会加密。此处尚不支持浏览器登录。",
        )
    } else {
        return None;
    };
    Some(
        div()
            .w_full()
            .min_w_0()
            .text_size(theme::text_size(theme::META_SIZE))
            .text_color(cx.theme().muted_foreground)
            .child(message)
            .into_any_element(),
    )
}

#[inline(never)]
fn credential_loading(cx: &App) -> gpui_kit::AnyElement {
    let status = text(
        cx,
        "Loading this account's saved credentials…",
        "正在读取此账户的已保存凭据…",
    );
    div()
        .id("checkin-credential-loading")
        .test_support()
        .role(gpui_kit::Role::Status)
        .aria_label(status)
        .text_size(theme::text_size(theme::META_SIZE))
        .text_color(cx.theme().muted_foreground)
        .child(status)
        .into_any_element()
}
