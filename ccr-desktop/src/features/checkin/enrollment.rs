//! Cookie enrollment is scoped to one editor. Only explicit confirmation enters the writer.
use super::*;
use crate::runtime::checkin::{AccountIdentity, EnrollmentTarget, Operation, Outcome};
use ccr_db::models::checkin::CreateAccountRequest;
use gpui_kit::Focusable;
use operations::{EditorKind, feedback, warning};

pub(super) enum Step {
    Site,
    Method,
    Credentials,
    Invalid,
    Review(CreateAccountRequest),
    Saving(CreateAccountRequest),
}

impl Step {
    pub(super) fn entering(&self) -> bool {
        matches!(self, Self::Credentials | Self::Invalid)
    }
}

pub(super) struct Receipt {
    identity: AccountIdentity,
}

impl Editor {
    fn enrollment_request(&self, cx: &App) -> Option<CreateAccountRequest> {
        let EditorKind::AddAccount(target, step) = &self.kind else {
            return None;
        };
        if !step.entering() {
            return None;
        }
        let value = |index: usize| self.fields[index].read(cx).value().to_string();
        let name = value(0);
        let cookies_json = self.cookie_patch(cx).ok()??;
        let api_user = value(2);
        if name.trim().is_empty() || name.chars().any(char::is_control) {
            return None;
        }
        ccr_checkin::CheckinService::validate_enrollment(&cookies_json, &api_user).ok()?;
        Some(CreateAccountRequest {
            name,
            cookies_json,
            api_user,
            provider_id: target.id.clone(),
            extra_config: ccr_checkin::AccountProfile::from_fields(&value(4), &value(5), &value(6))
                .initial_config(),
        })
    }
}

impl CheckinView {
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
        if self.operation.busy || matches!(step, Step::Saving(_)) {
            return;
        }
        self.scroll.set_offset(Default::default());
        *step = next;
        if step.entering() {
            window.focus(&editor.fields[0].read(cx).focus_handle(cx), cx);
        } else {
            self.focus_control("enroll-step");
        }
        Arc::make_mut(&mut self.operation).result = None;
        cx.notify();
    }

    fn save_enrollment(&mut self, cx: &mut Context<Self>) {
        if self.operation.busy || self.busy {
            return;
        }
        let Some(EditorKind::AddAccount(target, step)) = self.editor.as_mut().map(|e| &mut e.kind)
        else {
            return;
        };
        let Step::Review(request) = step else { return };
        let operation = Operation::AddAccount(request.clone(), target.clone());
        *step = Step::Saving(request.clone());
        self.start(operation, cx);
        if !self.operation.busy && matches!(self.operation.result, Some(Err(_))) {
            self.finish_enrollment(&self.operation.clone());
        }
    }

    pub(super) fn finish_enrollment(&mut self, state: &OperationState) {
        let Some(EditorKind::AddAccount(_, step)) = self.editor.as_mut().map(|e| &mut e.kind)
        else {
            return;
        };
        let Step::Saving(request) = step else { return };
        if let (Some(Ok(Outcome::Saved)), Some(id), Some(identity)) = (
            state.result,
            &state.created_account,
            &state.created_identity,
        ) {
            self.enrollment_receipt = Some(Receipt {
                identity: identity.clone(),
            });
            self.show_created_account(id);
        } else if matches!(state.result, Some(Err(_))) {
            *step = Step::Review(request.clone());
        }
    }

    pub(super) fn enrollment_result(
        &self,
        account: &CheckinAccountRow,
        cx: &App,
    ) -> Option<gpui_kit::AnyElement> {
        let receipt = self.enrollment_receipt.as_ref()?;
        (receipt.identity == account.version.identity).then(|| {
            feedback(
                "enroll-saved",
                text(cx, "Account saved. Not verified.", "账户已保存。尚未验证。"),
                false,
            )
        })
    }

    pub(super) fn enrollment_controls(
        &self,
        target: &EnrollmentTarget,
        step: &Step,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let mut body = div().flex().flex_col().gap(px(theme::CONTROL_GAP));
        let mut actions = div().flex().flex_wrap().gap(px(theme::CONTROL_GAP));
        match step {
            Step::Site => {
                body = body.child(text(cx, "Choose a provider", "选择提供商"));
                if let Some(snapshot) = self.data() {
                    for (index, p) in snapshot.providers.iter().enumerate() {
                        let choice = p.target.clone();
                        body = body.child(semantics::button(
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
                                            *field = cx
                                                .new(|cx| InputState::new(window, cx).masked(true));
                                        }
                                    }
                                    this.enrollment_step(Step::Method, window, cx);
                                })),
                            self.operation.busy || !p.target.available(),
                            false,
                            cx,
                        ));
                    }
                }
            }
            Step::Method => {
                body = body.child(text(cx, "Choose how to sign in", "选择认证方式"));
                actions = actions.child(semantics::button(
                    Button::new("enroll-cookie")
                        .primary()
                        .label(text(cx, "Use cookies", "使用 Cookie"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.enrollment_step(Step::Credentials, window, cx)
                        })),
                    locked,
                    false,
                    cx,
                ));
            }
            Step::Credentials | Step::Invalid => {
                if matches!(step, Step::Invalid) {
                    body = body.child(warning("enroll-invalid", text(cx,
                        "Enter the required fields. Use a session value or a JSON object of cookie strings. The optional API user must not contain spaces.",
                        "请填写账户名称和 Session 值，或使用字符串键值对的 Cookie JSON。可选的 API 用户标识不能含空格。")));
                }
                actions = actions.child(semantics::button(
                    Button::new("enroll-skip")
                        .label(text(cx, "Skip test", "跳过测试"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            let request = this
                                .editor
                                .as_ref()
                                .and_then(|editor| editor.enrollment_request(cx));
                            this.enrollment_step(
                                request.map_or(Step::Invalid, Step::Review),
                                window,
                                cx,
                            );
                        })),
                    locked,
                    false,
                    cx,
                ));
            }
            Step::Review(_) | Step::Saving(_) => {
                body = body.child(warning(
                    "enroll-unverified",
                    text(
                        cx,
                        "Not verified. Saving encrypts the cookies and does not check in.",
                        "尚未验证。保存时将加密 Cookie，不会自动签到。",
                    ),
                ));
                actions = actions.child(semantics::button(
                    Button::new("checkin-save")
                        .primary()
                        .label(text(cx, "Save account", "保存账户"))
                        .on_click(cx.listener(|this, _, _, cx| this.save_enrollment(cx))),
                    locked || matches!(step, Step::Saving(_)),
                    false,
                    cx,
                ));
            }
        }
        if !matches!(step, Step::Site) {
            actions = actions.child(semantics::ghost_button(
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
                self.operation.busy,
                false,
                cx,
            ));
        }
        body.child(
            actions.child(semantics::ghost_button(
                Button::new("checkin-cancel-edit")
                    .label(text(cx, "Cancel", "取消"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_editor();
                        cx.notify();
                    })),
                self.operation.busy,
                false,
                cx,
            )),
        )
    }
}
