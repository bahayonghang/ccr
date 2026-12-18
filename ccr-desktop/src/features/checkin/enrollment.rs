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

pub(super) struct Receipt {
    identity: AccountIdentity,
    verified: bool,
    first: Option<Arc<JobItem>>,
}

impl Editor {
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
            for field in &mut editor.fields[1..=3] {
                *field = cx.new(|cx| InputState::new(window, cx).masked(true));
            }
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
        if matches!(step, Step::Method) || token && !matches!(step, Step::Site) {
            parts.body.push(token_notice(target, cx));
        }
        match step {
            Step::Site => self.enroll_site_step(target, &mut parts, cx),
            Step::Method => self.enroll_method_step(target, locked, &mut parts, cx),
            Step::Credentials | Step::Failed(_) => {
                self.enroll_credentials_step(target, step, token, locked, &mut parts, cx)
            }
            Step::Testing { .. } => parts.body.push(feedback(
                "enroll-testing",
                text(cx, "Checking identity…", "正在核对身份…"),
                true,
            )),
            Step::Review(review) | Step::Saving(review) => {
                self.enroll_review_step(step, review, token, locked, &mut parts, cx)
            }
        }
        let footer = self.enrollment_footer(step, parts.actions, cx);
        let body = div()
            .flex()
            .flex_col()
            .gap(px(theme::CONTROL_GAP + 2.))
            .min_w_0()
            .children(parts.body);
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
                                && current != &choice
                            {
                                *current = choice.clone();
                                // 换站时重建凭据输入框，撤销也不能恢复原站凭据。
                                for field in &mut editor.fields[1..=3] {
                                    *field = cx.new(|cx| InputState::new(window, cx).masked(true));
                                }
                            }
                            this.enrollment_step(Step::Method, window, cx);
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
        let token_available = target.enabled && target.token_supported;
        parts
            .body
            .push(text(cx, "Choose how to sign in", "选择认证方式").into_any_element());
        parts.actions.push(
            semantics::button(
                Button::new("enroll-cookie")
                    .primary()
                    .label(text(cx, "Use cookies", "使用 Cookie"))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.choose_auth(false, window, cx)),
                    ),
                locked,
                false,
                cx,
            )
            .into_any_element(),
        );
        parts.actions.push(
            semantics::ghost_button(
                Button::new("enroll-token")
                    .label(text(
                        cx,
                        "Use New API personal token",
                        "使用 New API 用户令牌",
                    ))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.choose_auth(true, window, cx)),
                    ),
                locked || !token_available,
                false,
                cx,
            )
            .into_any_element(),
        );
    }

    #[inline(never)]
    fn enroll_credentials_step(
        &self,
        target: &EnrollmentTarget,
        step: &Step,
        token: bool,
        locked: bool,
        parts: &mut StepParts,
        cx: &mut Context<Self>,
    ) {
        if let Step::Failed(error) = step {
            parts
                .body
                .push(warning("enroll-failed", failure_message(*error, token, cx)));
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
        if !token {
            parts
                .body
                .push(self.enroll_browser_guide(target, locked, cx));
        }
        if target.enabled && target.capabilities.identity.available() {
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
        locked: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let oauth = self
            .data()
            .and_then(|d| d.providers.iter().find(|p| p.id == target.id))
            .and_then(|p| p.builtin_id.as_deref())
            .and_then(ccr_checkin::builtin_providers::get_builtin_provider_by_id)
            .and_then(|p| p.oauth_config);
        let has_github = oauth
            .as_ref()
            .is_some_and(|o| o.github_client_id.as_deref().is_some_and(|s| !s.is_empty()));
        let has_linuxdo = oauth.as_ref().is_some_and(|o| {
            o.linuxdo_client_id
                .as_deref()
                .is_some_and(|s| !s.is_empty())
        });
        let layers = theme::layers(cx);
        let open_target = target.clone();
        div()
            .id("enroll-browser-guide")
            .test_support()
            .rounded(px(theme::INPUT_RADIUS))
            .bg(layers.well.color())
            .border_1()
            .border_color(layers.divider.color())
            .px(px(10.))
            .py(px(6.))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(6.))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(4.))
                    .text_size(theme::text_size(theme::META_SIZE))
                    .text_color(cx.theme().muted_foreground)
                    .child(text(
                        cx,
                        "Sign in via your system browser (including site OAuth if offered), then paste the Cookie string or JSON above. No automatic OAuth callback.",
                        "在系统浏览器中登录（支持该站自带 OAuth），再将 Cookie 串或 JSON 粘贴到上方。不会自动回调或读取浏览器 Cookie。",
                    ))
                    .when(has_github, |d| {
                        d.child(badge::tag("enroll-oauth-github", "GitHub", Tone::Neutral, cx))
                    })
                    .when(has_linuxdo, |d| {
                        d.child(badge::tag("enroll-oauth-linuxdo", "LinuxDO", Tone::Neutral, cx))
                    }),
            )
            .child(surface::outlined_button(
                Button::new("enroll-open-site")
                    .label(text(cx, "Open login page", "打开登录页"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_site_in_browser(open_target.clone(), cx);
                    })),
                locked || !target.available() || !target.enabled,
                false,
                cx,
            ))
            .into_any_element()
    }

    #[inline(never)]
    fn enroll_review_step(
        &self,
        step: &Step,
        review: &Review,
        token: bool,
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
        let note = if token {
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
                            Some(EditorKind::AddAccount(_, step)) if step.entering() => {
                                Step::Method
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
fn token_notice(target: &EnrollmentTarget, cx: &App) -> gpui_kit::AnyElement {
    if target.enabled && target.token_supported {
        feedback(
            "enroll-token-info",
            text(
                cx,
                "Only choose this for a trusted New API v1.0.0-rc.52 site. Identity and quota need profile:read. Status needs wallet:read. Check-in needs wallet:write and may require verification.",
                "仅限你信任的 New API v1.0.0-rc.52 站点。身份与额度需 profile:read，查询签到状态需 wallet:read，提交需 wallet:write，可能另需人工验证。",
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

fn failure_message(error: OperationError, token: bool, cx: &App) -> &'static str {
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

pub(super) fn step_indicator(step: &Step, cx: &App) -> gpui_kit::Div {
    let current = match step {
        Step::Site => 0usize,
        Step::Method => 1,
        Step::Credentials | Step::Failed(_) | Step::Testing { .. } => 2,
        Step::Review(_) | Step::Saving(_) => 3,
    };
    let mut row = div().flex().flex_wrap().items_center().gap(px(6.));
    for (idx, (id, en, zh)) in [
        ("enroll-step-site", "1. Provider", "1. 选择站点"),
        ("enroll-step-method", "2. Auth", "2. 认证方式"),
        ("enroll-step-credentials", "3. Credentials", "3. 填写凭据"),
        ("enroll-step-review", "4. Review", "4. 核对保存"),
    ]
    .into_iter()
    .enumerate()
    {
        let tone = if idx < current {
            Tone::Success
        } else if idx == current {
            Tone::Info
        } else {
            Tone::Neutral
        };
        row = row.child(badge::tag(id, text(cx, en, zh), tone, cx));
    }
    row
}
