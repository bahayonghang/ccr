//! Enrollment is scoped to one editor. Only explicit confirmation enters the writer.
use super::*;
use crate::runtime::checkin::{
    AccountIdentity, Enrollment, EnrollmentTarget, Operation, OperationError, Outcome,
};
use crate::runtime::checkin::{JobAction, JobItem, JobScope, JobStatus};
use crate::shell::badge;
use crate::theme::Tone;
use ccr_checkin::record_manager::AccountDay;
use ccr_db::models::checkin::CheckinStatus;
use ccr_db::models::checkin::CreateAccountRequest;
use gpui_kit::Focusable;
use gpui_kit::component::ActiveTheme;
use gpui_kit::prelude::FluentBuilder;
use operations::{EditorKind, feedback, warning};

pub(super) enum Step {
    Site,
    Method,
    Credentials,
    Failed(OperationError),
    Testing {
        generation: u64,
        _task: Task<()>,
        deadline: Option<human::ReviewWindow>,
    },
    Review(Review),
    Saving(Review),
}

#[derive(Clone)]
pub(super) struct Review {
    request: Enrollment,
    verified: Option<String>,
}

impl Step {
    pub(super) fn entering(&self) -> bool {
        matches!(self, Self::Credentials | Self::Failed(_))
    }
}

/// 站点是否提供令牌这一可选认证方式。
pub(super) fn token_choice(target: &EnrollmentTarget) -> bool {
    target.enabled && target.token_supported
}

/// 只有一种认证方式时跳过「认证方式」步骤，直接填写凭据。
pub(super) fn auth_step(target: &EnrollmentTarget) -> Step {
    if token_choice(target) {
        Step::Method
    } else {
        Step::Credentials
    }
}

/// 站点目录与协议元数据投影（只包含公开声明，不含任何凭据）。
#[derive(Clone, Copy, Default)]
pub(super) struct SiteGuideInfo {
    pub(super) dialect: &'static str,
    pub(super) has_github_oauth: bool,
    pub(super) has_linuxdo_oauth: bool,
    pub(super) requires_waf_bypass: bool,
    pub(super) requires_cf_clearance: bool,
    pub(super) waf_cookie_names: &'static [String],
    pub(super) login_path: Option<&'static str>,
    pub(super) cdk_type: Option<&'static str>,
}

impl SiteGuideInfo {
    fn resolve(
        data: Option<&crate::runtime::checkin::CheckinData>,
        target: &EnrollmentTarget,
    ) -> Self {
        let entry = data
            .and_then(|d| d.providers.iter().find(|p| p.id == target.id))
            .and_then(|p| p.builtin_id.as_deref())
            .and_then(ccr_checkin::builtin_providers::get_catalog_entry_by_id)
            .or_else(|| {
                let origin = target.origin.as_deref()?.trim_end_matches('/');
                ccr_checkin::builtin_providers::get_providers_catalog()
                    .providers
                    .iter()
                    .find(|entry| {
                        entry.checkin.as_ref().is_some_and(|c| {
                            c.base_url
                                .trim_end_matches('/')
                                .eq_ignore_ascii_case(origin)
                        })
                    })
            });
        let Some(entry) = entry else {
            return Self::default();
        };
        let Some(checkin) = entry.checkin.as_ref() else {
            return Self::default();
        };
        let oauth = checkin.oauth.as_ref();
        Self {
            dialect: match checkin.dialect.as_deref() {
                Some(ccr_checkin::builtin_providers::NEW_API_V1) => {
                    ccr_checkin::builtin_providers::NEW_API_V1
                }
                Some(ccr_checkin::builtin_providers::NEW_API_LEGACY) => {
                    ccr_checkin::builtin_providers::NEW_API_LEGACY
                }
                Some(ccr_checkin::builtin_providers::VELOERA) => {
                    ccr_checkin::builtin_providers::VELOERA
                }
                Some(ccr_checkin::builtin_providers::WONG) => ccr_checkin::builtin_providers::WONG,
                Some(ccr_checkin::builtin_providers::SUB2API) => {
                    ccr_checkin::builtin_providers::SUB2API
                }
                Some(ccr_checkin::builtin_providers::SELF_AUTO) => {
                    ccr_checkin::builtin_providers::SELF_AUTO
                }
                Some(ccr_checkin::builtin_providers::CDK) => ccr_checkin::builtin_providers::CDK,
                _ if checkin.cdk.is_some() => ccr_checkin::builtin_providers::CDK,
                _ if checkin.checkin_bugged => ccr_checkin::builtin_providers::SELF_AUTO,
                _ if checkin.checkin_path.as_deref() == Some("/api/user/check_in") => {
                    ccr_checkin::builtin_providers::VELOERA
                }
                _ if checkin.checkin_path.as_deref() == Some("/api/user/checkin") => {
                    ccr_checkin::builtin_providers::WONG
                }
                _ => "",
            },
            has_github_oauth: oauth
                .and_then(|o| o.github_client_id.as_deref())
                .is_some_and(|s| !s.is_empty()),
            has_linuxdo_oauth: oauth
                .and_then(|o| o.linuxdo_client_id.as_deref())
                .is_some_and(|s| !s.is_empty()),
            requires_waf_bypass: checkin.requires_waf_bypass,
            requires_cf_clearance: checkin.requires_cf_clearance,
            waf_cookie_names: checkin.waf_cookie_names.as_deref().unwrap_or(&[]),
            login_path: checkin
                .login_path
                .as_deref()
                .filter(|path| path.starts_with('/') && !path.starts_with("//")),
            cdk_type: checkin.cdk.as_ref().map(|cdk| cdk.cdk_type.as_str()),
        }
    }

    fn effective_dialect(&self, sub2api: bool) -> &'static str {
        if sub2api {
            ccr_checkin::builtin_providers::SUB2API
        } else {
            self.dialect
        }
    }
}

fn dialect_badge_label(dialect: &str, cx: &App) -> Option<&'static str> {
    match dialect {
        ccr_checkin::builtin_providers::NEW_API_V1 => Some("New API v1"),
        ccr_checkin::builtin_providers::NEW_API_LEGACY => {
            Some(text(cx, "New API Legacy", "New API 兼容版"))
        }
        ccr_checkin::builtin_providers::VELOERA => Some("Veloera"),
        ccr_checkin::builtin_providers::WONG => Some("Wong"),
        ccr_checkin::builtin_providers::SUB2API => {
            Some(text(cx, "Sub2API · Bearer JWT", "Sub2API · Bearer JWT"))
        }
        ccr_checkin::builtin_providers::SELF_AUTO => Some(text(cx, "SelfAuto", "查询自签")),
        ccr_checkin::builtin_providers::CDK => Some("CDK"),
        _ => None,
    }
}

pub(super) fn build_browser_guide_copy(
    guide: SiteGuideInfo,
    sub2api: bool,
    token_supported: bool,
    cx: &App,
) -> String {
    let dialect = guide.effective_dialect(sub2api);
    let mut copy = match dialect {
        ccr_checkin::builtin_providers::SUB2API => {
            return super::credentials::sub2api_guide_copy(cx).to_owned();
        }
        ccr_checkin::builtin_providers::NEW_API_V1 => {
            if token_supported {
                text(
                    cx,
                    "New API v1: sign in via browser and paste Cookie string, HTTP headers, JSON, or a cURL snippet containing new_api_refresh (auto-renews), or switch to a personal access token. CCR never reads browser cookies.",
                    "New API v1：在浏览器登录后粘贴含 new_api_refresh（自动续期）的 Cookie 串、请求头、JSON 或 cURL 片段，也可切换为个人访问令牌。CCR 不会读取浏览器 Cookie。",
                )
                .to_owned()
            } else {
                text(
                    cx,
                    "New API v1: sign in via browser and paste Cookie string, HTTP headers, JSON, or a cURL snippet containing new_api_refresh (auto-renews). CCR never reads browser cookies.",
                    "New API v1：在浏览器登录后粘贴含 new_api_refresh（自动续期）的 Cookie 串、请求头、JSON 或 cURL 片段。CCR 不会读取浏览器 Cookie。",
                )
                .to_owned()
            }
        }
        ccr_checkin::builtin_providers::NEW_API_LEGACY => text(
            cx,
            "New API Legacy: sign in on the site and paste your session Cookie (Cookie string, headers, JSON, or cURL) plus optional New-Api-User ID. CCR never reads browser cookies.",
            "New API 兼容版：在站点登录后粘贴 session Cookie（支持 Cookie 串、请求头、JSON 或 cURL），并可附带 New-Api-User 用户标识。CCR 不会读取浏览器 Cookie。",
        )
        .to_owned(),
        ccr_checkin::builtin_providers::VELOERA => text(
            cx,
            "Veloera: sign in on the site and paste your session Cookie (Cookie string, headers, JSON, or cURL). Veloera-User or New-Api-User will be auto-detected when included.",
            "Veloera：在站点登录后粘贴 session Cookie（支持 Cookie 串、请求头、JSON 或 cURL）；若包含 Veloera-User 或 New-Api-User 将自动识别。",
        )
        .to_owned(),
        ccr_checkin::builtin_providers::WONG => text(
            cx,
            "Wong: sign in on the site and paste your session Cookie (Cookie string, headers, JSON, or cURL) with optional New-Api-User. Uses GET/POST /api/user/checkin.",
            "Wong：在站点登录后粘贴 session Cookie（支持 Cookie 串、请求头、JSON 或 cURL），并可附带 New-Api-User；接口遵循 GET/POST /api/user/checkin。",
        )
        .to_owned(),
        ccr_checkin::builtin_providers::SELF_AUTO => text(
            cx,
            "SelfAuto: querying /api/user/self triggers check-in automatically on this site. Testing identity may trigger today's check-in; paste Cookie, headers, JSON, or cURL.",
            "查询自签：此站点查询 /api/user/self 即会自动触发签到，测试身份可能直接完成当日签到；支持粘贴 Cookie、请求头、JSON 或 cURL。",
        )
        .to_owned(),
        ccr_checkin::builtin_providers::CDK => {
            if let Some(cdk_type) = guide.cdk_type {
                if is_chinese(cx) {
                    format!(
                        "CDK 站点（{cdk_type}）：先粘贴主站登录 Cookie / 请求头 / JSON / cURL 完成开户；保存后可在账户详情继续配置 CDK 兑换凭据。"
                    )
                } else {
                    format!(
                        "CDK site ({cdk_type}): sign in and paste the primary Cookie, headers, JSON, or cURL to save the account first. Configure extra CDK credentials in account detail afterwards."
                    )
                }
            } else {
                text(
                    cx,
                    "CDK site: sign in and paste the primary Cookie, headers, JSON, or cURL first. Extra CDK recharge credentials can be configured in account detail.",
                    "CDK 站点：先粘贴主站 Cookie、请求头、JSON 或 cURL 完成开户，保存后可在账户详情补充 CDK 兑换凭据。",
                )
                .to_owned()
            }
        }
        _ => text(
            cx,
            "Sign in with your browser, then paste a Cookie string, HTTP headers, JSON, cURL snippet, or Bearer JWT above. CCR never reads browser cookies.",
            "在浏览器中登录后，将 Cookie 串、请求头、JSON、cURL 片段或 Bearer JWT 粘贴到上方。CCR 不会读取浏览器 Cookie。",
        )
        .to_owned(),
    };
    if guide.has_github_oauth || guide.has_linuxdo_oauth {
        copy.push(' ');
        copy.push_str(text(
            cx,
            "Browser OAuth sign-in is supported on this site.",
            "该站点支持通过浏览器 OAuth 登录。",
        ));
    }
    if guide.requires_waf_bypass {
        copy.push(' ');
        if !guide.waf_cookie_names.is_empty() {
            let names = guide.waf_cookie_names.join(", ");
            if is_chinese(cx) {
                copy.push_str(&format!("需 WAF 验证 Cookie：{names}。"));
            } else {
                copy.push_str(&format!("Requires WAF cookies: {names}."));
            }
        } else {
            copy.push_str(text(
                cx,
                "WAF verification cookies may be required.",
                "可能需要附带 WAF 验证 Cookie。",
            ));
        }
    }
    if guide.requires_cf_clearance {
        copy.push(' ');
        copy.push_str(text(
            cx,
            "Cloudflare cf_clearance is required; complete verification in your browser first if challenged.",
            "需 Cloudflare cf_clearance 验证 Cookie；若遇拦截请先在浏览器完成人工验证。",
        ));
    }
    copy
}

/// 判断目录或地址是否属于 Sub2API 协议方言（不修改 `EnrollmentTarget` 既有签名）。
pub(super) fn is_sub2api_target(
    data: Option<&crate::runtime::checkin::CheckinData>,
    target: &EnrollmentTarget,
) -> bool {
    if let Some(row) = data.and_then(|d| d.providers.iter().find(|p| p.id == target.id))
        && let Some(builtin_id) = row.builtin_id.as_deref()
    {
        return ccr_checkin::builtin_providers::get_catalog_entry_by_id(builtin_id)
            .and_then(|entry| entry.checkin.as_ref())
            .and_then(|checkin| checkin.dialect.as_deref())
            == Some(ccr_checkin::builtin_providers::SUB2API);
    }
    let Some(origin) = target.origin.as_deref() else {
        return false;
    };
    let normalized = origin.trim_end_matches('/');
    ccr_checkin::builtin_providers::get_builtin_providers()
        .into_iter()
        .any(|bp| {
            bp.dialect.as_deref() == Some(ccr_checkin::builtin_providers::SUB2API)
                && bp
                    .base_url
                    .trim_end_matches('/')
                    .eq_ignore_ascii_case(normalized)
        })
}

/// 判断自定义路径组合是否属于 Sub2API（如 `/api/v1/auth/me`、`/api/v1/redeem/checkin`）。
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn is_sub2api_paths(
    checkin_path: &str,
    balance_path: &str,
    user_info_path: &str,
) -> bool {
    ccr_checkin::sub2api::is_sub2api_route_hint(user_info_path, balance_path, checkin_path)
}

pub(super) struct Receipt {
    identity: AccountIdentity,
    verified: bool,
    first: Option<Arc<JobItem>>,
}

impl Editor {
    /// 凭据中带 New API v1 刷新 Cookie；它每次使用都会轮换，不能在保存前测试。
    fn has_refresh_cookie(&self, cx: &App) -> bool {
        self.cookie_patch(cx)
            .ok()
            .flatten()
            .and_then(|secret| serde_json::from_str::<serde_json::Value>(secret.expose()).ok())
            .is_some_and(|cookies| {
                cookies
                    .get("new_api_refresh")
                    .and_then(|value| value.as_str())
                    .is_some_and(|value| !value.is_empty())
            })
    }

    fn enrollment_request(&self, cx: &App) -> Option<Enrollment> {
        let EditorKind::AddAccount(target, step) = &self.kind else {
            return None;
        };
        if !step.entering() {
            return None;
        }
        let value = |index: usize| self.fields[index].read(cx).value().to_string();
        let name = value(0);
        let api_user = {
            let entered = value(2);
            if entered.is_empty() {
                self.extracted_api_user(cx).unwrap_or_default()
            } else {
                entered
            }
        };
        let profile = ccr_checkin::AccountProfile::from_fields(&value(4), &value(5), &value(6))
            .initial_config();
        if self.token {
            let draft = ccr_checkin::access::TokenEnrollment {
                name,
                user: api_user,
                token: value(3).into(),
                provider_id: target.id.clone(),
                profile,
            };
            return (target.token_supported && draft.valid()).then_some(Enrollment::Token(draft));
        }
        let cookies_json = self.cookie_patch(cx).ok()??;
        if name.trim().is_empty()
            || name.chars().any(char::is_control)
            || ccr_checkin::access::contains_token(&name)
            || ccr_checkin::access::contains_token(&profile)
        {
            return None;
        }
        ccr_checkin::CheckinService::validate_enrollment(&cookies_json, &api_user).ok()?;
        Some(Enrollment::Cookie(CreateAccountRequest {
            name,
            cookies_json,
            api_user,
            provider_id: target.id.clone(),
            extra_config: profile,
        }))
    }
}

impl CheckinView {
    fn choose_auth(&mut self, token: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if !matches!(&editor.kind, EditorKind::AddAccount(site,Step::Method) if !token || site.token_supported && site.enabled)
        {
            return;
        }
        if token != editor.token {
            editor.token = token;
            editor.credentials.advanced = false;
            editor.auto_filled_api_user = None;
            for field in &mut editor.fields[1..=3] {
                *field = cx.new(|cx| InputState::new(window, cx).masked(true));
            }
            let site_for_sub2api = match &editor.kind {
                EditorKind::AddAccount(site, _) => Some(site.clone()),
                _ => None,
            };
            let sub2api = site_for_sub2api
                .as_ref()
                .is_some_and(|site| is_sub2api_target(self.data(), site));
            if let Some(editor) = self.editor.as_mut() {
                editor.sync_placeholders(sub2api, window, cx);
            }
            self.attach_editor_subscriptions(window, cx);
        }
        self.enrollment_step(Step::Credentials, window, cx);
    }

    pub(super) fn invalidate_enrollment(&mut self, snapshot: &CheckinSnapshot) {
        let Some(EditorKind::AddAccount(target, step)) =
            self.editor.as_mut().map(|editor| &mut editor.kind)
        else {
            return;
        };
        if matches!(
            step,
            Step::Testing { .. }
                | Step::Review(Review {
                    verified: Some(_),
                    ..
                })
        ) && !matches!(snapshot, CheckinSnapshot::Accounts(data) if data.providers.iter().any(|row| &row.target == target))
        {
            *step = Step::Site;
            self.focus_control("enroll-step");
        }
    }

    pub(super) fn enrolling(&self) -> bool {
        matches!(
            self.editor.as_ref().map(|editor| &editor.kind),
            Some(EditorKind::AddAccount(..))
        )
    }

    fn enrollment_step(&mut self, next: Step, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        let EditorKind::AddAccount(_, step) = &mut editor.kind else {
            return;
        };
        if self.operation.foreground_busy() || matches!(step, Step::Saving(_)) {
            return;
        }
        self.admission_error = None;
        *step = next;
        if step.entering() {
            window.focus(&editor.fields[0].read(cx).focus_handle(cx), cx);
        } else {
            self.focus_control("enroll-step");
        }
        Arc::make_mut(&mut self.operation).result = None;
        cx.notify();
    }

    pub(super) fn expire_enrollment_recheck(
        &mut self,
        start: std::time::Instant,
        cx: &mut Context<Self>,
    ) {
        let Some(EditorKind::AddAccount(_, step)) =
            self.editor.as_mut().map(|editor| &mut editor.kind)
        else {
            return;
        };
        if matches!(step, Step::Testing { deadline: Some((opened, _)), .. } if *opened == start) {
            *step = Step::Failed(OperationError::Interrupted);
            self.focus_control("enroll-step");
            cx.notify();
        }
    }

    pub(super) fn review_enrollment(
        &mut self,
        test: bool,
        deadline: Option<human::ReviewWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = &self.editor else { return };
        let EditorKind::AddAccount(target, step) = &editor.kind else {
            return;
        };
        if !step.entering() || self.busy || self.operation.busy {
            return;
        }
        let Some(request) = editor.enrollment_request(cx) else {
            return self.enrollment_step(Step::Failed(OperationError::Invalid), window, cx);
        };
        if !test {
            return self.enrollment_step(
                Step::Review(Review {
                    request,
                    verified: None,
                }),
                window,
                cx,
            );
        }
        self.generation += 1;
        let generation = self.generation;
        let key = RequestKey {
            environment: EnvironmentId::Local("application".into()),
            platform: Platform::Claude,
            generation,
            request_id: generation,
        };
        let Ok(mut subscription) =
            self.services
                .test_checkin_enrollment(key, target.clone(), request.clone())
        else {
            return self.enrollment_step(Step::Failed(OperationError::Interrupted), window, cx);
        };
        // 结果只属于本次测试的不可编辑草稿。上一步、换站和取消会释放订阅。
        let task = cx.spawn(async move |weak, cx| {
            while let Some(event) = subscription.next().await {
                if let TaskEvent::Terminal(result) = event {
                    let _ = weak.update(cx, |this, cx| {
                        let Some(EditorKind::AddAccount(_, step)) =
                            this.editor.as_mut().map(|editor| &mut editor.kind)
                        else {
                            return;
                        };
                        let Step::Testing {
                            generation: current,
                            deadline,
                            ..
                        } = step
                        else {
                            return;
                        };
                        if *current != generation {
                            return;
                        }
                        *step = if deadline
                            .as_ref()
                            .is_some_and(|(start, _)| start.elapsed() >= human::REVIEW_LIMIT)
                        {
                            Step::Failed(OperationError::Interrupted)
                        } else {
                            match result.as_ref() {
                                Completion::Success(id) => Step::Review(Review {
                                    request,
                                    verified: Some(id.clone()),
                                }),
                                Completion::Failed(error) | Completion::CleanupFailed(error) => {
                                    Step::Failed(*error)
                                }
                                _ => Step::Failed(OperationError::Interrupted),
                            }
                        };
                        this.focus_control("enroll-step");
                        cx.notify();
                    });
                    break;
                }
            }
        });
        self.enrollment_step(
            Step::Testing {
                generation,
                _task: task,
                deadline,
            },
            window,
            cx,
        );
    }

    fn save_enrollment(&mut self, cx: &mut Context<Self>) {
        if self.operation.busy || self.busy {
            return;
        }
        let Some(EditorKind::AddAccount(target, step)) = self.editor.as_ref().map(|e| &e.kind)
        else {
            return;
        };
        let Step::Review(review) = step else { return };
        let operation = match review.request.clone() {
            Enrollment::Cookie(request) => Operation::AddAccount(request, target.clone()),
            Enrollment::Token(request) => Operation::AddToken(request, target.clone()),
        };
        if self.start(operation, cx)
            && let Some(EditorKind::AddAccount(_, step)) = self.editor.as_mut().map(|e| &mut e.kind)
            && let Step::Review(review) = step
        {
            *step = Step::Saving(review.clone());
        }
    }

    pub(super) fn finish_enrollment(&mut self, state: &OperationState) {
        let Some(EditorKind::AddAccount(_, step)) = self.editor.as_mut().map(|e| &mut e.kind)
        else {
            return;
        };
        let Step::Saving(review) = step else { return };
        if let (Some(Ok(Outcome::Saved)), Some(id), Some(identity)) = (
            state.result,
            &state.created_account,
            &state.created_identity,
        ) {
            self.enrollment_receipt = Some(Receipt {
                identity: identity.clone(),
                verified: review.verified.is_some(),
                first: None,
            });
            self.show_created_account(id);
        } else if matches!(state.result, Some(Err(_))) {
            *step = Step::Review(review.clone());
        }
    }

    pub(super) fn record_first_checkin(&mut self, state: &OperationState) {
        if let Some(receipt) = &mut self.enrollment_receipt
            && receipt.first.is_none()
            && state.result == Some(Ok(Outcome::JobFinished))
            && let Some(report) = &state.last_job
            && report.action == JobAction::Checkin
            && let Some(item) = report
                .items
                .iter()
                .find(|item| item.target.identity == receipt.identity)
        {
            receipt.first = Some(item.clone());
        }
    }

    pub(super) fn first_checkin_available(&self) -> bool {
        let Some(receipt) = self.enrollment_receipt.as_ref() else {
            return false;
        };
        receipt.first.is_none()
            && self.rows().iter().any(|account| {
                self.selected.as_ref() == Some(&account.id)
                    && account.version.identity == receipt.identity
                    && self.data().is_some_and(|data| {
                        data.providers.iter().any(|provider| {
                            provider.id == account.provider_id
                                && provider.enabled
                                && provider.target.capabilities.checkin.available()
                        })
                    })
            })
    }

    pub(super) fn enrollment_result(
        &self,
        account: &CheckinAccountRow,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        let receipt = self.enrollment_receipt.as_ref()?;
        if receipt.identity != account.version.identity {
            return None;
        }
        if let Some(result) = &receipt.first {
            return Some(match result.status {
                _ if result.status == JobStatus::NotRun
                    || result.skip_reason.as_deref() == Some("stopped") =>
                {
                    warning(
                        "enroll-checkin-not-run",
                        text(
                            cx,
                            "Account saved. First check-in did not run.",
                            "账户已保存，首次签到未执行。",
                        ),
                    )
                }
                _ if result.checkin_outcome() == Some(AccountDay::PendingConfirmation) => {
                    // 首次回执只描述原请求，核实入口跟随该账户当日的持久状态。
                    let history = text(
                        cx,
                        "Account saved. The first request could not confirm check-in.",
                        "账户已保存，首次请求时未能确认签到结果。",
                    );
                    if account.today == AccountDay::PendingConfirmation {
                        warning("enroll-checkin-pending", history)
                    } else {
                        feedback("enroll-checkin-history", history, true)
                    }
                }
                JobStatus::Checked(CheckinStatus::Success) => feedback(
                    "enroll-checked",
                    text(
                        cx,
                        "Account saved. First check-in succeeded.",
                        "账户已保存，首次签到成功。",
                    ),
                    true,
                ),
                JobStatus::Checked(CheckinStatus::AlreadyCheckedIn) => feedback(
                    "enroll-checked",
                    text(
                        cx,
                        "Account saved. Already checked in at the time of the first request.",
                        "账户已保存，首次请求时已签到。",
                    ),
                    true,
                ),
                JobStatus::Checked(CheckinStatus::Skipped) => warning(
                    "enroll-skipped",
                    text(
                        cx,
                        "Account saved. First check-in skipped.",
                        "账户已保存，已跳过首次签到。",
                    ),
                ),
                _ => warning(
                    "enroll-checkin-failed",
                    text(
                        cx,
                        "Account saved. First check-in failed. Check the result before retrying.",
                        "账户已保存，首次签到失败。请先核对结果，无需再次开户。",
                    ),
                ),
            });
        }
        let mut result = div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(theme::CONTROL_GAP))
            .child(feedback(
                "enroll-saved",
                if receipt.verified {
                    text(
                        cx,
                        "Account saved. Identity verified.",
                        "账户已保存，身份已验证。",
                    )
                } else {
                    text(cx, "Account saved. Not verified.", "账户已保存。尚未验证。")
                },
                receipt.verified,
            ));
        if self.first_checkin_available() {
            result = result.child(self.job_button(
                "enroll-first-checkin",
                text(cx, "First check-in", "首次签到"),
                JobAction::Checkin,
                JobScope::Single(account.id.clone()),
                true,
                cx,
            ));
        } else {
            result = result.child(warning(
                "enroll-checkin-unavailable",
                text(
                    cx,
                    "Check-in is unavailable for this provider.",
                    "该提供商当前无法签到。",
                ),
            ));
        }
        Some(result.into_any_element())
    }

    pub(super) fn enrollment_parts(
        &self,
        target: &EnrollmentTarget,
        step: &Step,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> (gpui_kit::Div, gpui_kit::Div) {
        // 每个步骤拆为独立且不内联的函数：debug 构建下元素临时值只在各自调用期间占栈，
        // 避免整条弹窗渲染链叠加数百 KB 栈帧撑爆 Windows 主线程栈。
        let mut parts = StepParts::default();
        let token = self.editor.as_ref().is_some_and(|e| e.token);
        let sub2api = is_sub2api_target(self.data(), target);
        // 令牌说明只跟随已选的令牌方式出现，未选择前不提前警告。
        if token && !matches!(step, Step::Site | Step::Method) {
            parts.body.push(token_notice(target, sub2api, cx));
        }
        match step {
            Step::Site => self.enroll_site_step(target, &mut parts, cx),
            Step::Method => self.enroll_method_step(target, locked, &mut parts, cx),
            Step::Credentials | Step::Failed(_) => {
                self.enroll_credentials_step(target, step, token, sub2api, locked, &mut parts, cx)
            }
            Step::Testing { .. } => parts.body.push(feedback(
                "enroll-testing",
                text(cx, "Checking identity…", "正在核对身份…"),
                true,
            )),
            Step::Review(review) | Step::Saving(review) => {
                self.enroll_review_step(step, review, token, sub2api, locked, &mut parts, cx)
            }
        }
        // 选择类步骤把焦点交给正文首个选项，其余步骤交给页脚首个主操作，而非「上一步」。
        let choosing = matches!(step, Step::Site | Step::Method);
        let footer = self.enrollment_footer(step, parts.actions, !choosing, cx);
        let body = div()
            .flex()
            .flex_col()
            .gap(px(theme::CONTROL_GAP + 2.))
            .min_w_0()
            .children(parts.body);
        let body = if choosing {
            div()
                .min_w_0()
                .child(self.origin_control("enroll-step", body))
        } else {
            body
        };
        (body, footer)
    }

    #[inline(never)]
    fn enroll_site_step(
        &self,
        target: &EnrollmentTarget,
        parts: &mut StepParts,
        cx: &mut Context<Self>,
    ) {
        parts
            .body
            .push(text(cx, "Choose a provider", "选择提供商").into_any_element());
        let Some(snapshot) = self.data() else {
            return;
        };
        for (index, p) in snapshot.providers.iter().enumerate() {
            let choice = p.target.clone();
            parts.body.push(
                semantics::button(
                    Button::new(("checkin-provider-choice", index))
                        .self_start()
                        .label(p.address_label(cx))
                        .selected(target == &choice)
                        .ghost()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(editor) = &mut this.editor
                                && let EditorKind::AddAccount(current, Step::Site) =
                                    &mut editor.kind
                            {
                                if current != &choice {
                                    *current = choice.clone();
                                    // 换站时重建凭据输入框，撤销也不能恢复原站凭据。
                                    editor.auto_filled_api_user = None;
                                    for field in &mut editor.fields[1..=3] {
                                        *field =
                                            cx.new(|cx| InputState::new(window, cx).masked(true));
                                    }
                                    if !token_choice(&choice) {
                                        editor.token = false;
                                        editor.credentials.advanced = false;
                                    }
                                    this.attach_editor_subscriptions(window, cx);
                                } else if !token_choice(&choice) {
                                    if let Some(editor) = &mut this.editor {
                                        editor.token = false;
                                        editor.credentials.advanced = false;
                                    }
                                }
                            }
                            this.enrollment_step(auth_step(&choice), window, cx);
                        })),
                    self.operation.busy || !p.target.available(),
                    false,
                    cx,
                )
                .into_any_element(),
            );
        }
    }

    #[inline(never)]
    fn enroll_method_step(
        &self,
        target: &EnrollmentTarget,
        locked: bool,
        parts: &mut StepParts,
        cx: &mut Context<Self>,
    ) {
        let token_available = token_choice(target);
        parts.body.push(
            text(
                cx,
                "Choose how CCR signs in to this site",
                "选择 CCR 登录该站点的方式",
            )
            .into_any_element(),
        );
        // 选项放在正文；页脚只保留上一步与取消。可用令牌时推荐令牌（新版 New API 不再接受旧会话）。
        parts
            .body
            .push(self.auth_option(true, token_available, !token_available, locked, cx));
        parts
            .body
            .push(self.auth_option(false, !token_available, false, locked, cx));
    }

    #[inline(never)]
    fn auth_option(
        &self,
        token: bool,
        recommended: bool,
        unavailable: bool,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let (id, label, detail) = if token {
            (
                "enroll-token",
                text(cx, "Use a New API access token", "使用 New API 访问令牌"),
                if unavailable {
                    text(
                        cx,
                        "This site does not declare the New API v1 token routes.",
                        "该站点未声明 New API v1 令牌接口，暂不可用。",
                    )
                } else {
                    text(
                        cx,
                        "Create one in the site's personal settings with profile:read, wallet:read and wallet:write.",
                        "在站点个人设置中创建，勾选 profile:read、wallet:read、wallet:write。",
                    )
                },
            )
        } else {
            (
                "enroll-cookie",
                text(cx, "Use browser cookies", "使用浏览器 Cookie"),
                text(
                    cx,
                    "Sign in on the site, then paste its cookies. New API v1 sites need new_api_refresh, which CCR renews automatically.",
                    "在浏览器登录站点后粘贴 Cookie。新版 New API 需包含 new_api_refresh，CCR 会自动续期。",
                ),
            )
        };
        let button = Button::new(id)
            .label(label)
            .on_click(cx.listener(move |this, _, window, cx| this.choose_auth(token, window, cx)));
        let button = if recommended {
            semantics::button(button.primary(), locked || unavailable, false, cx)
        } else {
            surface::outlined_button(button, locked || unavailable, false, cx)
        };
        let layers = theme::layers(cx);
        div()
            .id(format!("{id}-option"))
            .test_support()
            .w_full()
            .min_w_0()
            .rounded(px(theme::INPUT_RADIUS))
            .border_1()
            .border_color(layers.divider.color())
            .px(px(12.))
            .py(px(10.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(button)
                    .when(recommended && !unavailable, |row| {
                        row.child(badge::tag(
                            format!("{id}-recommended"),
                            text(cx, "Recommended", "推荐"),
                            Tone::Info,
                            cx,
                        ))
                    }),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_size(theme::text_size(theme::META_SIZE))
                    .text_color(cx.theme().muted_foreground)
                    .child(detail),
            )
            .into_any_element()
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn enroll_credentials_step(
        &self,
        target: &EnrollmentTarget,
        step: &Step,
        token: bool,
        sub2api: bool,
        locked: bool,
        parts: &mut StepParts,
        cx: &mut Context<Self>,
    ) {
        if let Step::Failed(error) = step {
            parts.body.push(warning(
                "enroll-failed",
                failure_message(*error, token, sub2api, cx),
            ));
            if *error == OperationError::Challenge {
                let site = target.clone();
                parts.actions.push(
                    semantics::ghost_button(
                        Button::new("human-enroll")
                            .label(text(cx, "Manual verification", "人工验证"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.begin_human(site.clone(), None, "enroll-step", cx)
                            })),
                        locked,
                        false,
                        cx,
                    )
                    .into_any_element(),
                );
            }
        }
        if token {
            parts
                .body
                .push(self.enroll_token_guide(target, sub2api, locked, cx));
        } else {
            parts
                .body
                .push(self.enroll_browser_guide(target, sub2api, locked, cx));
        }
        let refresh = !token
            && !sub2api
            && self
                .editor
                .as_ref()
                .is_some_and(|editor| editor.has_refresh_cookie(cx));
        if refresh {
            parts.body.push(feedback(
                "enroll-refresh-note",
                text(
                    cx,
                    "This refresh cookie rotates on every use, so it is not tested before saving. Run the first check-in to verify it.",
                    "刷新 Cookie 每次使用都会轮换，保存前不做测试；保存后用「首次签到」验证。",
                ),
                true,
            ));
        } else if target.enabled && target.capabilities.identity.available() {
            parts.actions.push(
                semantics::button(
                    Button::new("enroll-test")
                        .primary()
                        .label(text(cx, "Test identity", "测试身份"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.review_enrollment(true, None, window, cx)
                        })),
                    locked,
                    false,
                    cx,
                )
                .into_any_element(),
            );
        } else {
            parts.body.push(warning(
                "enroll-unavailable",
                operations::error(cx, OperationError::ProviderUnavailable),
            ));
        }
        parts.actions.push(
            semantics::button(
                Button::new("enroll-skip")
                    .label(text(cx, "Skip test", "跳过测试"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.review_enrollment(false, None, window, cx);
                    })),
                locked,
                false,
                cx,
            )
            .into_any_element(),
        );
    }

    #[inline(never)]
    fn enroll_browser_guide(
        &self,
        target: &EnrollmentTarget,
        sub2api: bool,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let guide = SiteGuideInfo::resolve(self.data(), target);
        let dialect = guide.effective_dialect(sub2api);
        let layers = theme::layers(cx);
        let open_target = target.clone();
        let guide_text: SharedString =
            build_browser_guide_copy(guide, sub2api, token_choice(target), cx).into();
        let dialect_tag = dialect_badge_label(dialect, cx);
        let login_hint = guide.login_path.map(|path| {
            if is_chinese(cx) {
                format!("登录路径：{path}")
            } else {
                format!("Login: {path}")
            }
        });
        // 两行结构：说明独占整行并可换行；协议/OAuth/WAF/CF 标签与按钮另起一行，按钮不再压住文字。
        div()
            .id("enroll-browser-guide")
            .test_support()
            .w_full()
            .min_w_0()
            .rounded(px(theme::INPUT_RADIUS))
            .bg(layers.well.color())
            .border_1()
            .border_color(layers.divider.color())
            .px(px(10.))
            .py(px(8.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .id("enroll-browser-guide-text")
                    .test_support()
                    .role(gpui_kit::Role::Label)
                    .aria_label(guide_text.clone())
                    .w_full()
                    .min_w_0()
                    .text_size(theme::text_size(theme::META_SIZE))
                    .text_color(cx.theme().muted_foreground)
                    .child(guide_text),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .when_some(dialect_tag, |d, label| {
                                let badge_id = if sub2api {
                                    "enroll-sub2api-badge"
                                } else {
                                    "enroll-dialect-badge"
                                };
                                let tone = if dialect == ccr_checkin::builtin_providers::SELF_AUTO {
                                    Tone::Warning
                                } else {
                                    Tone::Info
                                };
                                d.child(badge::tag(badge_id, label, tone, cx).test_support())
                            })
                            .when(guide.has_github_oauth, |d| {
                                d.child(
                                    badge::tag("enroll-oauth-github", "GitHub", Tone::Neutral, cx)
                                        .test_support(),
                                )
                            })
                            .when(guide.has_linuxdo_oauth, |d| {
                                d.child(
                                    badge::tag(
                                        "enroll-oauth-linuxdo",
                                        "LinuxDO",
                                        Tone::Neutral,
                                        cx,
                                    )
                                    .test_support(),
                                )
                            })
                            .when(guide.requires_waf_bypass, |d| {
                                d.child(
                                    badge::tag("enroll-waf-badge", "WAF", Tone::Warning, cx)
                                        .test_support(),
                                )
                            })
                            .when(guide.requires_cf_clearance, |d| {
                                d.child(
                                    badge::tag("enroll-cf-badge", "Cloudflare", Tone::Warning, cx)
                                        .test_support(),
                                )
                            })
                            .when_some(login_hint, |d, hint| {
                                d.child(
                                    div()
                                        .id("enroll-login-path")
                                        .test_support()
                                        .text_size(theme::text_size(theme::META_SIZE - 1.))
                                        .text_color(cx.theme().muted_foreground)
                                        .child(hint),
                                )
                            }),
                    )
                    .child(
                        div().flex_none().child(surface::outlined_button(
                            Button::new("enroll-open-site")
                                .label(text(cx, "Open login page", "打开登录页"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_site_in_browser(open_target.clone(), cx);
                                })),
                            locked || !target.available() || !target.enabled,
                            false,
                            cx,
                        )),
                    ),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn enroll_token_guide(
        &self,
        target: &EnrollmentTarget,
        sub2api: bool,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let guide = SiteGuideInfo::resolve(self.data(), target);
        let layers = theme::layers(cx);
        let open_target = target.clone();
        let guide_text: SharedString = if sub2api {
            super::credentials::sub2api_guide_copy(cx).to_owned().into()
        } else {
            let mut copy = text(
                cx,
                "Create a personal access token in your account settings with profile:read, wallet:read and wallet:write scopes, then paste it above.",
                "在站点个人设置中创建用户访问令牌，勾选 profile:read、wallet:read 与 wallet:write 权限后粘贴到上方。",
            )
            .to_owned();
            if guide.requires_cf_clearance {
                copy.push(' ');
                copy.push_str(text(
                    cx,
                    "If the site challenges requests with Cloudflare, complete verification in your browser first.",
                    "若站点启用 Cloudflare 验证，请先在浏览器完成人工验证。",
                ));
            }
            copy.into()
        };
        let login_hint = guide.login_path.map(|path| {
            if is_chinese(cx) {
                format!("登录路径：{path}")
            } else {
                format!("Login: {path}")
            }
        });
        // 与 Cookie 引导一致的两行结构：说明独占整行，标签与打开登录页按钮单独一行靠右。
        div()
            .id("enroll-token-guide")
            .test_support()
            .w_full()
            .min_w_0()
            .rounded(px(theme::INPUT_RADIUS))
            .bg(layers.well.color())
            .border_1()
            .border_color(layers.divider.color())
            .px(px(10.))
            .py(px(8.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .id("enroll-token-guide-text")
                    .test_support()
                    .role(gpui_kit::Role::Label)
                    .aria_label(guide_text.clone())
                    .w_full()
                    .min_w_0()
                    .text_size(theme::text_size(theme::META_SIZE))
                    .text_color(cx.theme().muted_foreground)
                    .child(guide_text),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .when_some(
                                dialect_badge_label(guide.effective_dialect(sub2api), cx),
                                |d, label| {
                                    d.child(
                                        badge::tag(
                                            if sub2api {
                                                "enroll-sub2api-badge"
                                            } else {
                                                "enroll-dialect-badge"
                                            },
                                            label,
                                            Tone::Info,
                                            cx,
                                        )
                                        .test_support(),
                                    )
                                },
                            )
                            .when(guide.requires_waf_bypass, |d| {
                                d.child(
                                    badge::tag("enroll-waf-badge", "WAF", Tone::Warning, cx)
                                        .test_support(),
                                )
                            })
                            .when(guide.requires_cf_clearance, |d| {
                                d.child(
                                    badge::tag("enroll-cf-badge", "Cloudflare", Tone::Warning, cx)
                                        .test_support(),
                                )
                            })
                            .when_some(login_hint, |d, hint| {
                                d.child(
                                    div()
                                        .id("enroll-login-path")
                                        .test_support()
                                        .text_size(theme::text_size(theme::META_SIZE - 1.))
                                        .text_color(cx.theme().muted_foreground)
                                        .child(hint),
                                )
                            }),
                    )
                    .child(
                        div().flex_none().child(surface::outlined_button(
                            Button::new("enroll-open-site")
                                .label(text(cx, "Open login page", "打开登录页"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_site_in_browser(open_target.clone(), cx);
                                })),
                            locked || !target.available() || !target.enabled,
                            false,
                            cx,
                        )),
                    ),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn enroll_review_step(
        &self,
        step: &Step,
        review: &Review,
        token: bool,
        sub2api: bool,
        locked: bool,
        parts: &mut StepParts,
        cx: &mut Context<Self>,
    ) {
        if self.snapshot.is_some()
            && let Some(id) = &review.verified
        {
            parts.body.push(feedback(
                "enroll-verified",
                text(
                    cx,
                    "Identity verified. Confirm the site user before saving.",
                    "身份验证通过。请核对站点用户后保存。",
                ),
                true,
            ));
            parts.body.push(
                div()
                    .id("enroll-user")
                    .test_support()
                    .role(gpui_kit::Role::Label)
                    .aria_label(id.clone())
                    .child(id.clone())
                    .into_any_element(),
            );
        } else if review.verified.is_none() {
            parts.body.push(warning(
                "enroll-unverified",
                text(cx, "Not verified.", "尚未验证。"),
            ));
        }
        let note = if sub2api {
            text(
                cx,
                "Saving encrypts the Sub2API Bearer JWT and does not check in.",
                "保存时将加密 Sub2API Bearer JWT，不会自动签到。",
            )
        } else if token {
            text(
                cx,
                "Saving encrypts the token. Identity alone does not confirm check-in access.",
                "保存时加密令牌。身份核对不代表已获签到权限。",
            )
        } else {
            text(
                cx,
                "Saving encrypts the cookies and does not check in.",
                "保存时将加密 Cookie，不会自动签到。",
            )
        };
        parts.body.push(note.into_any_element());
        parts.actions.push(
            semantics::button(
                Button::new("checkin-save")
                    .primary()
                    .label(text(cx, "Save account", "保存账户"))
                    .on_click(cx.listener(|this, _, _, cx| this.save_enrollment(cx))),
                locked || matches!(step, Step::Saving(_)),
                false,
                cx,
            )
            .into_any_element(),
        );
    }

    #[inline(never)]
    fn enrollment_footer(
        &self,
        step: &Step,
        actions: Vec<gpui_kit::AnyElement>,
        anchor_actions: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let mut footer_left = div().flex().items_center().gap(px(theme::CONTROL_GAP));
        if !matches!(step, Step::Site) {
            footer_left = footer_left.child(semantics::ghost_button(
                Button::new("enroll-back")
                    .label(text(cx, "Back", "上一步"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        let next = match this.editor.as_ref().map(|e| &e.kind) {
                            Some(EditorKind::AddAccount(_, Step::Method)) => Step::Site,
                            // 认证方式被自动跳过时，上一步直接回到选择站点。
                            Some(EditorKind::AddAccount(site, step)) if step.entering() => {
                                if token_choice(site) {
                                    Step::Method
                                } else {
                                    Step::Site
                                }
                            }
                            _ => Step::Credentials,
                        };
                        this.enrollment_step(next, window, cx);
                    })),
                self.operation.foreground_busy(),
                false,
                cx,
            ));
        }
        let footer_right = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(theme::CONTROL_GAP))
            .children(actions)
            .child(semantics::ghost_button(
                Button::new("checkin-cancel-edit")
                    .label(text(cx, "Cancel", "取消"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_editor();
                        cx.notify();
                    })),
                self.operation.foreground_busy(),
                false,
                cx,
            ));
        let footer_right = if anchor_actions {
            div().child(self.origin_control("enroll-step", footer_right))
        } else {
            footer_right
        };
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(theme::CONTROL_GAP))
            .child(footer_left)
            .child(footer_right)
    }
}

/// 开户弹窗单个步骤产出的正文与操作按钮，按渲染顺序排列。
#[derive(Default)]
struct StepParts {
    body: Vec<gpui_kit::AnyElement>,
    actions: Vec<gpui_kit::AnyElement>,
}

#[inline(never)]
fn token_notice(target: &EnrollmentTarget, sub2api: bool, cx: &App) -> gpui_kit::AnyElement {
    if sub2api {
        feedback(
            "enroll-sub2api-notice",
            super::credentials::sub2api_guide_copy(cx),
            true,
        )
    } else if target.enabled && target.token_supported {
        feedback(
            "enroll-token-info",
            text(
                cx,
                "New API v1 (rc.41+) personal token: grant profile:read, wallet:read and wallet:write. Site verification may still be required.",
                "New API v1（rc.41+）个人令牌：需勾选 profile:read、wallet:read、wallet:write；站点启用验证时可能仍需人工验证。",
            ),
            true,
        )
    } else {
        warning(
            "enroll-no-token",
            text(
                cx,
                "No documented token protocol for this site. Choose an enabled custom New API site with standard routes.",
                "此站点缺少令牌协议依据。请选择已启用、使用标准路径的自定义 New API 站点。",
            ),
        )
    }
}

pub(super) fn failure_message(
    error: OperationError,
    token: bool,
    sub2api: bool,
    cx: &App,
) -> &'static str {
    if sub2api {
        return super::credentials::sub2api_failure_copy(error, cx);
    }
    match error {
        OperationError::Invalid if token => operations::error(cx, OperationError::TokenInvalid),
        OperationError::Invalid => text(
            cx,
            "Enter the required fields. Use a session value, Cookie header/string, or JSON object of cookie strings. The optional API user must not contain spaces.",
            "请填写账户名称和 Session 值、Cookie 串/请求头，或字符串键值对的 Cookie JSON。可选的 API 用户标识不能含空格。",
        ),
        OperationError::Credentials => text(
            cx,
            "Could not verify this user. Check the cookies and API user, then test again.",
            "未能核对身份。请检查 Cookie 和 API 用户标识，然后重新测试。",
        ),
        OperationError::Temporary => text(
            cx,
            "The provider is rate limiting requests or temporarily unavailable. Try again later.",
            "站点正在限流或暂时不可用，请稍后再试。",
        ),
        OperationError::Interrupted => text(
            cx,
            "Identity verification timed out or was interrupted. Test again.",
            "身份验证超时或中断，请重新测试。",
        ),
        OperationError::Network => text(
            cx,
            "Identity test failed or timed out. Check the connection and retry.",
            "身份测试失败或超时，请检查网络后重试。",
        ),
        value => operations::error(cx, value),
    }
}

impl CheckinView {
    #[inline(never)]
    pub(super) fn enrollment_step_indicator(
        &self,
        step: &Step,
        target: &EnrollmentTarget,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        use gpui_kit::component::{Icon, IconName};
        let current = match step {
            Step::Site => 0usize,
            Step::Method => 1,
            Step::Credentials | Step::Failed(_) | Step::Testing { .. } => 2,
            Step::Review(_) | Step::Saving(_) => 3,
        };
        let skipped_to_cookie = !token_choice(target) && !matches!(step, Step::Site);
        let can_jump =
            !locked && !self.operation.foreground_busy() && !matches!(step, Step::Saving(_));
        let layers = theme::layers(cx);
        let success = theme::tone_colors(Tone::Success, cx.theme().mode);
        let method_label = if skipped_to_cookie {
            (
                "enroll-step-method",
                "2. Auth (Cookie)",
                "2. 认证（Cookie）",
            )
        } else {
            ("enroll-step-method", "2. Auth", "2. 认证")
        };
        let steps = [
            ("enroll-step-site", "1. Provider", "1. 站点"),
            method_label,
            ("enroll-step-credentials", "3. Credentials", "3. 凭据"),
            ("enroll-step-review", "4. Review", "4. 核对"),
        ];
        let mut row = div()
            .id("enroll-stepper")
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(text(cx, "Account setup progress", "账户开户进度"))
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.));
        for (idx, (id, en, zh)) in steps.into_iter().enumerate() {
            let completed = idx < current;
            let active = idx == current;
            let label = text(cx, en, zh);
            let short_label = label.split_once(". ").map_or(label, |(_, rest)| rest);
            let state_text = if completed {
                text(cx, "Completed", "已完成")
            } else if active {
                text(cx, "Current", "当前")
            } else {
                text(cx, "Upcoming", "待完成")
            };
            let dest = match idx {
                0 if completed => Some(0u8),
                1 if completed && token_choice(target) => Some(1),
                2 if completed => Some(2),
                _ => None,
            };
            let clickable = can_jump && dest.is_some();
            let circle = if completed {
                div()
                    .flex_shrink_0()
                    .size(px(20.))
                    .rounded(px(theme::PILL_RADIUS))
                    .bg(success.fill)
                    .border_1()
                    .border_color(success.edge)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new(IconName::Check)
                            .size(px(12.))
                            .text_color(success.ink),
                    )
            } else if active {
                div()
                    .flex_shrink_0()
                    .size(px(20.))
                    .rounded(px(theme::PILL_RADIUS))
                    .bg(cx.theme().primary)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(theme::text_size(theme::META_SIZE - 1.))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(cx.theme().primary_foreground)
                    .child((idx + 1).to_string())
            } else {
                div()
                    .flex_shrink_0()
                    .size(px(20.))
                    .rounded(px(theme::PILL_RADIUS))
                    .bg(layers.well.color())
                    .border_1()
                    .border_color(layers.divider.color())
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(theme::text_size(theme::META_SIZE - 1.))
                    .text_color(cx.theme().muted_foreground)
                    .child((idx + 1).to_string())
            };
            let label_color = if active {
                cx.theme().foreground
            } else if completed {
                success.ink
            } else {
                cx.theme().muted_foreground
            };
            let mut node = div()
                .id(id)
                .test_support()
                .flex_shrink_0()
                .rounded(px(theme::INPUT_RADIUS))
                .border_2()
                .border_color(gpui_kit::transparent_black())
                .px(px(4.))
                .py(px(2.))
                .flex()
                .items_center()
                .gap(px(4.))
                .aria_label(format!("{label} · {state_text}"))
                .child(circle)
                .child(
                    div()
                        .text_size(theme::text_size(theme::META_SIZE))
                        .font_weight(if active {
                            gpui_kit::FontWeight::SEMIBOLD
                        } else {
                            gpui_kit::FontWeight::NORMAL
                        })
                        .text_color(label_color)
                        .child(short_label),
                );
            if clickable && let Some(dest_click) = dest {
                let hover_bg = layers.hover.color();
                let focus_ring = cx.theme().ring;
                node = node
                    .role(gpui_kit::Role::Button)
                    .tab_stop(true)
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover_bg))
                    .focus_visible(move |style| style.border_color(focus_ring))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let next = match dest_click {
                            0 => Step::Site,
                            1 => Step::Method,
                            _ => Step::Credentials,
                        };
                        this.enrollment_step(next, window, cx);
                    }))
                    .on_key_down(cx.listener(
                        move |this, event: &gpui_kit::KeyDownEvent, window, cx| {
                            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                let next = match dest_click {
                                    0 => Step::Site,
                                    1 => Step::Method,
                                    _ => Step::Credentials,
                                };
                                this.enrollment_step(next, window, cx);
                                cx.stop_propagation();
                            }
                        },
                    ));
            } else {
                node = node.role(gpui_kit::Role::Label);
            }
            row = row.child(node);
            if idx + 1 < steps.len() {
                let edge_color = if idx < current {
                    success.edge
                } else {
                    layers.divider.color()
                };
                row = row.child(
                    div()
                        .id(format!("enroll-connector-{idx}"))
                        .test_support()
                        .flex_1()
                        .min_w(px(8.))
                        .h(px(2.))
                        .rounded(px(1.))
                        .bg(edge_color),
                );
            }
        }
        row.into_any_element()
    }
}
