//! The browser receives an origin only. The user requests a separate identity check.
use super::*;
use crate::runtime::checkin::{
    AccountJob, CredentialTarget, EnrollmentTarget, JobAction, JobScope, Operation, OperationError,
};
use crate::shell::badge;
use crate::theme::Tone;
use operations::{feedback, warning};
use std::time::{Duration, Instant};

pub(super) const REVIEW_LIMIT: Duration = Duration::from_secs(600);
pub(super) type ReviewWindow = (Instant, Task<()>);

pub(super) struct Review {
    source: String,
    attempt: Option<ccr_checkin::record_manager::Recovery>,
    site: EnrollmentTarget,
    account: Option<CredentialTarget>,
    offset: Point<Pixels>,
    opened: Option<ReviewWindow>,
    result: Option<Result<(), OperationError>>,
    pending: Option<(u64, Task<()>)>,
}

impl CheckinView {
    #[cfg(test)]
    pub(super) fn set_review_elapsed(&mut self, elapsed: Duration) -> bool {
        let Some((start, _)) = self
            .human
            .as_mut()
            .and_then(|review| review.opened.as_mut())
        else {
            return false;
        };
        *start = Instant::now() - elapsed;
        true
    }

    fn review_window(cx: &mut Context<Self>) -> ReviewWindow {
        let start = Instant::now();
        let deadline = cx.background_executor().timer(REVIEW_LIMIT);
        let task = cx.spawn(async move |weak, cx| {
            deadline.await;
            let _ = weak.update(cx, |this, cx| {
                let Some(review) = this.human.as_mut() else {
                    this.expire_enrollment_recheck(start, cx);
                    return;
                };
                if review.opened.as_ref().is_some_and(|(at, _)| *at == start) {
                    review.pending = None;
                    review.opened = None;
                    review.result = Some(Err(OperationError::Interrupted));
                    this.focus_control("human");
                    cx.notify();
                }
            });
        });
        (start, task)
    }

    pub(super) fn human_control(
        &self,
        account: &CheckinAccountRow,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        self.manual_control(account, "human-review", cx)
    }

    pub(super) fn manual_control(
        &self,
        account: &CheckinAccountRow,
        key: &str,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let site = self
            .data()
            .and_then(|data| data.providers.iter().find(|p| p.id == account.provider_id))
            .filter(|p| {
                p.target.available() && p.enabled && p.target.capabilities.identity.available()
            })
            .map(|p| p.target.clone());
        let disabled = self.operation.busy || site.is_none();
        let target = CredentialTarget::from(account);
        let source = key.to_owned();
        self.origin_control(
            key,
            semantics::ghost_button(
                Button::new(key.to_owned())
                    .label(text(cx, "Manual verification", "人工验证"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(site) = site.clone() {
                            this.begin_human(site, Some(target.clone()), &source, cx)
                        }
                    })),
                disabled,
                false,
                cx,
            ),
        )
        .into_any_element()
    }

    pub(super) fn open_site_in_browser(&mut self, site: EnrollmentTarget, cx: &mut Context<Self>) {
        self.generation += 1;
        let request = self.generation;
        let key = RequestKey {
            environment: EnvironmentId::Local("application".into()),
            platform: Platform::Claude,
            generation: request,
            request_id: request,
        };
        match self.services.checkin_open_site(key, site) {
            Ok(mut subscription) => {
                self.admission_error = None;
                cx.spawn(async move |weak, cx| {
                    while let Some(event) = subscription.next().await {
                        if let TaskEvent::Terminal(result) = event {
                            let _ = weak.update(cx, |this, cx| {
                                match result.as_ref() {
                                    Completion::Success(()) => (),
                                    Completion::Failed(error)
                                    | Completion::CleanupFailed(error) => {
                                        this.admission_error = Some(*error);
                                    }
                                    _ => this.admission_error = Some(OperationError::Interrupted),
                                }
                                cx.notify();
                            });
                            break;
                        }
                    }
                })
                .detach();
            }
            Err(_) => {
                self.admission_error = Some(OperationError::Interrupted);
            }
        }
        cx.notify();
    }

    pub(super) fn begin_human(
        &mut self,
        site: EnrollmentTarget,
        account: Option<CredentialTarget>,
        source: &str,
        cx: &mut Context<Self>,
    ) {
        let attempt = account
            .as_ref()
            .and_then(|target| {
                self.rows().iter().find(|row| {
                    row.id == target.id
                        && row.version.identity == target.identity
                        && row.today == ccr_checkin::record_manager::AccountDay::Verification
                })
            })
            .and_then(|row| {
                row.recovery
                    .clone()
                    .filter(|a| a.permits(&row.version.identity))
            });
        self.human = Some(Review {
            source: source.to_owned(),
            attempt,
            site,
            account,
            offset: self.scroll.offset(),
            opened: None,
            result: None,
            pending: None,
        });
        if self.editor.is_none() {
            self.scroll.set_offset(Default::default());
        }
        self.focus_control("human");
        cx.notify();
    }

    pub(super) fn end_human(&mut self, cx: &mut Context<Self>) {
        if let Some(review) = self.human.take() {
            if self.editor.is_none() {
                self.scroll.set_offset(review.offset);
            }
            self.focus_control(&review.source);
            cx.notify();
        }
    }

    fn retry_after_review(&mut self, cx: &mut Context<Self>) {
        let Some(review) = &self.human else {
            return;
        };
        let (Some(target), Some(attempt), Some((start, _))) =
            (&review.account, &review.attempt, &review.opened)
        else {
            return;
        };
        if review.pending.is_some()
            || review.result != Some(Ok(()))
            || self.busy
            || self.operation.busy
        {
            return;
        }
        let scope = JobScope::Recover {
            id: target.id.clone(),
            identity: target.identity.clone(),
            attempt: attempt.clone(),
            verified_until: Some(*start + REVIEW_LIMIT),
        };
        let source = review.source.clone();
        let Some(job) = self
            .data()
            .and_then(|data| AccountJob::prepare(data, JobAction::Checkin, scope).ok())
        else {
            if let Some(review) = &mut self.human {
                review.result = Some(Err(OperationError::TargetsChanged));
                cx.notify();
            }
            return;
        };
        self.end_human(cx);
        self.confirm_entry(
            Operation::Job(job),
            text(
                cx,
                "Retry check-in · This account only",
                "再试签到 · 仅此账户",
            )
            .to_owned(),
            &source,
            cx,
        );
    }

    fn human_action(&mut self, recheck: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.human.as_mut() else {
            return;
        };
        if review.pending.is_some() || self.busy || self.operation.busy {
            return;
        }
        if recheck {
            let Some((opened, _)) = &review.opened else {
                return;
            };
            if opened.elapsed() >= REVIEW_LIMIT {
                review.opened = None;
                review.result = Some(Err(OperationError::Interrupted));
                cx.notify();
                return;
            }
            if review.account.is_none() {
                let deadline = review.opened.take();
                self.end_human(cx);
                self.review_enrollment(true, deadline, window, cx);
                return;
            }
        } else {
            review.opened = None;
        }
        self.generation += 1;
        let generation = self.generation;
        let key = RequestKey {
            environment: EnvironmentId::Local("application".into()),
            platform: Platform::Claude,
            generation,
            request_id: generation,
        };
        let Ok(mut sub) = self.services.checkin_human_review(
            key,
            review.site.clone(),
            review.account.clone(),
            review.attempt.clone(),
            recheck,
        ) else {
            review.result = Some(Err(OperationError::Busy));
            cx.notify();
            return;
        };
        review.pending = Some((
            generation,
            cx.spawn(async move |weak, cx| {
                while let Some(event) = sub.next().await {
                    if let TaskEvent::Terminal(reply) = event {
                        let _ = weak.update(cx, |this, cx| {
                            let Some(review) = this.human.as_mut() else {
                                return;
                            };
                            if !matches!(&review.pending,Some((id,_)) if *id==generation) {
                                return;
                            }
                            review.pending = None;
                            review.result = match reply.as_ref() {
                                // 超时回调可能仍在排队，回执本身也必须在期限内到达。
                                _ if recheck
                                    && review.opened.as_ref().is_none_or(|(start, _)| {
                                        start.elapsed() >= REVIEW_LIMIT
                                    }) =>
                                {
                                    review.opened = None;
                                    Some(Err(OperationError::Interrupted))
                                }
                                Completion::Success(_) if !recheck => {
                                    review.opened = Some(Self::review_window(cx));
                                    None
                                }
                                Completion::Success(attempt) => {
                                    review.attempt = attempt.clone();
                                    Some(Ok(()))
                                }
                                Completion::Failed(e) | Completion::CleanupFailed(e) => {
                                    Some(Err(*e))
                                }
                                _ => Some(Err(OperationError::Interrupted)),
                            };
                            this.focus_control("human");
                            cx.notify();
                        });
                        break;
                    }
                }
            }),
        ));
        cx.notify();
    }

    pub(super) fn human_panel(
        &self,
        review: &Review,
        in_modal: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let locked = review.pending.is_some() || self.busy || self.operation.busy;
        let stale = review.result == Some(Err(OperationError::TargetsChanged));
        let origin = review.site.origin.clone().unwrap_or_default();
        let state = if review.pending.is_some() {
            feedback(
                "human-wait",
                text(
                    cx,
                    "Waiting for the browser or site…",
                    "正在等待浏览器或站点响应…",
                ),
                true,
            )
        } else {
            match review.result {
                Some(Ok(())) => feedback(
                    "human-identity",
                    text(
                        cx,
                        "Saved identity verified. Check-in access and today's result remain unconfirmed.",
                        "已核对保存的身份。尚未确认签到权限和今日结果。",
                    ),
                    true,
                ),
                Some(Err(OperationError::Browser)) => warning(
                    "human-launch-failed",
                    operations::error(cx, OperationError::Browser),
                ),
                Some(Err(OperationError::TargetsChanged)) => warning(
                    "human-stale",
                    operations::error(cx, OperationError::TargetsChanged),
                ),
                Some(Err(OperationError::Interrupted)) => warning(
                    "human-expired",
                    text(
                        cx,
                        "Verification timed out or was interrupted. Reopen the site.",
                        "验证超时或中断，请重新打开站点。",
                    ),
                ),
                Some(Err(OperationError::Credentials | OperationError::TokenInvalid)) => warning(
                    "human-expired",
                    text(
                        cx,
                        "Saved credentials expired or could not be verified. Return to edit the account, then recheck.",
                        "凭据过期或未通过核对，请返回编辑账户后复查。",
                    ),
                ),
                Some(Err(OperationError::Challenge)) => warning(
                    "human-challenge",
                    text(
                        cx,
                        "Verification still required. Finish it on the site. No browser cookies are imported.",
                        "仍需人工验证，请在站点完成。不会读取浏览器 Cookie。",
                    ),
                ),
                Some(Err(e)) => warning("human-error", operations::error(cx, e)),
                None if review.opened.is_some() => feedback(
                    "human-opened",
                    text(
                        cx,
                        "Browser requested. Finish the challenge there, then recheck within 10 minutes. No credentials are copied.",
                        "已请求打开浏览器。请完成验证，并在 10 分钟内返回复查。不会复制凭据。",
                    ),
                    true,
                ),
                None => feedback(
                    "human-reason",
                    text(
                        cx,
                        "For site security challenges, verify the domain before using your browser. Rechecking only tests your saved or entered credentials.",
                        "遇到站点安全验证时，请先核对域名，再用系统浏览器完成。复查只测试已保存或当前填写的凭据。",
                    ),
                    true,
                ),
            }
        };
        let mut actions = div().flex().flex_wrap().gap(px(theme::CONTROL_GAP));
        let opened = review.opened.is_some();
        if opened && review.attempt.is_some() && review.result == Some(Ok(())) {
            actions = actions.child(semantics::button(
                Button::new("human-retry")
                    .primary()
                    .label(text(cx, "Retry check-in", "再试签到"))
                    .on_click(cx.listener(|this, _, _, cx| this.retry_after_review(cx))),
                locked,
                false,
                cx,
            ));
        } else if opened && !stale {
            actions = actions.child(semantics::button(
                Button::new("human-recheck")
                    .primary()
                    .label(text(cx, "Recheck identity", "返回复查身份"))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.human_action(true, window, cx)),
                    ),
                locked,
                false,
                cx,
            ));
        }
        if !stale {
            let open = Button::new("human-open")
                .label(text(cx, "Open site in browser", "在浏览器打开站点"))
                .on_click(cx.listener(|this, _, window, cx| this.human_action(false, window, cx)));
            actions = actions.child(if opened {
                surface::outlined_button(open, locked, false, cx)
            } else {
                semantics::button(open.primary(), locked, false, cx)
            });
        }
        actions = actions.child(surface::outlined_button(
            Button::new("human-cancel")
                .label(text(cx, "Back", "返回"))
                .on_click(cx.listener(|this, _, _, cx| this.end_human(cx))),
            false,
            false,
            cx,
        ));
        let verified = review.result == Some(Ok(()));
        let steps = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .child(badge::tag(
                "human-step-open",
                text(cx, "1. Open site", "1. 打开站点"),
                if opened { Tone::Success } else { Tone::Neutral },
                cx,
            ))
            .child(badge::tag(
                "human-step-verify",
                text(cx, "2. Complete check", "2. 完成验证"),
                if verified {
                    Tone::Success
                } else {
                    Tone::Neutral
                },
                cx,
            ))
            .child(badge::tag(
                "human-step-recheck",
                text(cx, "3. Recheck", "3. 返回复查"),
                if verified {
                    Tone::Success
                } else {
                    Tone::Neutral
                },
                cx,
            ));
        let container = if in_modal {
            div().min_w_0()
        } else {
            surface::surface_card(cx).p(px(14.))
        };
        container
            .flex()
            .flex_col()
            .gap(px(theme::CONTROL_GAP))
            .on_key_down(cx.listener(|this, event: &gpui_kit::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.end_human(cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .id("human-origin")
                    .test_support()
                    .role(gpui_kit::Role::Heading)
                    .aria_label(origin.clone())
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(origin),
            )
            .child(steps)
            .child(state)
            .child(self.origin_control("human", actions))
    }
}
