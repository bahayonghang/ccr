use super::*;
use crate::runtime::checkin::{JobAction, Operation, OperationError};
use crate::shell::notifications::Delivery;
use ccr_checkin::notifications::{Event, Inbox, Kind, ResultKind, Settings};
use std::time::Duration;

#[derive(Default)]
pub(in crate::features::checkin) struct Notices {
    selected: Option<String>,
    pending_account: Option<(String, usize)>,
    daily_error: bool,
    last: Option<Delivery>,
    deferred: Option<String>,
}

impl CheckinView {
    pub(in crate::features::checkin) fn start_daily(
        services: &Services,
        cx: &mut Context<Self>,
    ) -> Option<Task<()>> {
        if !services.checkin_timer_available() {
            return None;
        }
        let services = services.clone();
        Some(cx.spawn(async move |weak, cx| {
            let mut generation = 0;
            loop {
                let today = services.checkin_now().date_naive();
                generation += 1;
                let result = services
                    .daily_tick(RequestKey {
                        environment: EnvironmentId::Local("application".into()),
                        platform: Platform::Claude,
                        generation,
                        request_id: generation,
                    })
                    .await;
                if result == Err(OperationError::Busy) {
                    if services.wait_checkin_idle().await.is_err() {
                        break;
                    }
                    continue;
                }
                if weak
                    .update(cx, |this, cx| {
                        if this.notices.daily_error != result.is_err() {
                            this.notices.daily_error = result.is_err();
                            if this.tab == CheckinTab::Schedule {
                                cx.notify();
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
                if result.is_err() {
                    cx.background_executor()
                        .timer(Duration::from_secs(300))
                        .await;
                    continue;
                }
                // 休眠或时区改变后重新核对本机日期，不定时刷新页面或读库。
                while services.checkin_now().date_naive() == today {
                    cx.background_executor()
                        .timer(Duration::from_secs(60))
                        .await;
                }
            }
        }))
    }
}

fn result_label(cx: &App, result: ResultKind) -> &'static str {
    match result {
        ResultKind::Completed => text(cx, "Completed", "签到完成"),
        ResultKind::Already => text(cx, "Already checked in", "已签到"),
        ResultKind::Updated => text(cx, "Balance updated", "余额已更新"),
        ResultKind::Recent => text(cx, "Recent sample reused", "沿用近期采样"),
        ResultKind::Failed => text(cx, "Failed", "失败"),
        ResultKind::Skipped => text(cx, "Skipped", "跳过"),
        ResultKind::Unconfirmed => text(cx, "Awaiting confirmation", "待确认"),
    }
}

fn caption(cx: &App, event: &Event) -> String {
    let kind = match event.kind {
        Kind::ManualCheckin => text(cx, "Manual check-in", "手动签到"),
        Kind::ManualBalance => text(cx, "Manual balance refresh", "手动刷新余额"),
        Kind::Scheduled => text(cx, "Scheduled check-in", "定时签到"),
        Kind::Periodic => text(cx, "Balance sampling", "余额采样"),
        Kind::Daily => text(cx, "Daily summary", "每日汇总"),
    };
    if let Some(day) = &event.summary {
        let mut label = format!(
            "{kind} · {} · {} {}/{} · {} {} · {} {} · {} {}",
            day.date,
            text(cx, "Completed", "完成"),
            day.completed,
            day.targets,
            text(cx, "Failed", "失败"),
            day.failed,
            text(cx, "Skipped", "跳过"),
            day.skipped,
            text(cx, "Awaiting confirmation", "待确认"),
            day.pending
        );
        for (unit, value) in &day.rewards {
            if let Some(unit) = ccr_checkin::overview::projected_unit(unit) {
                label.push_str(&format!(" · {} {value} {unit}", text(cx, "Reward", "奖励")));
            }
        }
        return label;
    }
    let mut label = format!(
        "{kind} · {}",
        event.at.with_timezone(&Local).format("%Y-%m-%d %H:%M:%S")
    );
    for result in [
        ResultKind::Failed,
        ResultKind::Unconfirmed,
        ResultKind::Skipped,
        ResultKind::Completed,
        ResultKind::Already,
        ResultKind::Updated,
        ResultKind::Recent,
    ] {
        let n = event
            .items
            .iter()
            .filter(|item| item.result == result)
            .count();
        if n > 0 {
            label.push_str(&format!(" · {} {n}", result_label(cx, result)));
        }
    }
    if event.items.iter().any(|item| item.balance_failed) {
        label.push_str(text(cx, " · Balance refresh failed", " · 余额刷新失败"));
    }
    if event.items.iter().any(|item| item.low_since.is_some()) {
        label.push_str(text(cx, " · Low balance", " · 余额偏低"));
    }
    label
}

impl CheckinView {
    pub(in crate::features::checkin) fn open_notice_account(&mut self, cx: &mut Context<Self>) {
        let Some((id, index)) = self.notices.pending_account.take() else {
            return;
        };
        if self.tab != CheckinTab::Schedule || self.notices.selected.as_ref() != Some(&id) {
            return;
        }
        let Some(inbox) = self.data().and_then(|data| data.inbox.as_ref()) else {
            return;
        };
        let Some(item) = inbox
            .events
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.items.get(index))
        else {
            return;
        };
        if let Some(row) = self
            .rows()
            .iter()
            .find(|row| item.matches(&row.version.identity))
        {
            self.open_account_detail(&row.id.clone(), &format!("notice-account-{index}"), cx);
        }
    }

    pub(crate) fn delivery_status(&mut self, status: Delivery, cx: &mut Context<Self>) {
        self.notices.last = Some(status);
        if self.tab == CheckinTab::Schedule {
            cx.notify();
        }
    }

    fn notice_would_discard_draft(&self, cx: &App) -> bool {
        self.editor.is_some()
            || self.confirmation.is_some()
            || self.schedule_draft.is_some()
            || self.threshold.is_some()
            || self.cdk.is_some()
            || self.extended.as_ref().is_some_and(|editor| {
                self.tab != CheckinTab::Transfer || editor.has_transfer_draft(cx)
            })
    }

    pub(crate) fn activate_notice(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.notice_would_discard_draft(cx) {
            self.notices.deferred = Some(id);
            cx.notify();
            return;
        }
        self.notices.deferred = None;
        self.switch_tab(CheckinTab::Schedule, window, cx);
        self.select_notice(id, cx);
    }

    pub(in crate::features::checkin) fn deferred_notice(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let id = self.notices.deferred.clone()?;
        let held = self.notice_would_discard_draft(cx);
        Some(
            semantics::ghost_button(
                Button::new("notice-pending")
                    .label(if held {
                        text(
                            cx,
                            "Finish editing to view the message",
                            "完成编辑后可查看通知",
                        )
                    } else {
                        text(cx, "Open pending message", "打开待查看通知")
                    })
                    .on_click(
                        cx.listener(move |this, _, w, cx| this.activate_notice(id.clone(), w, cx)),
                    ),
                held,
                false,
                cx,
            )
            .into_any_element(),
        )
    }

    fn select_notice(&mut self, id: String, cx: &mut Context<Self>) {
        for slot in [None, Some(JobAction::Checkin), Some(JobAction::Balance)] {
            if self
                .operation
                .report(slot)
                .is_some_and(|report| report.receipt == id)
            {
                self.job_panel.select_report(slot);
                break;
            }
        }
        self.notices.selected = Some(id);
        self.focus_control("notice-back");
        cx.notify();
    }

    pub(super) fn notification_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let empty = Inbox::default();
        let inbox = match self.data() {
            None => &empty,
            Some(data) => match &data.inbox {
                Some(inbox) => inbox,
                None => {
                    return operations::warning(
                        "notice-error",
                        text(
                            cx,
                            "Cannot read notifications. Reload local data.",
                            "无法读取通知，请重读本机数据。",
                        ),
                    );
                }
            },
        };
        let mut panel = surface(cx).child(badge::section_heading(
            text(cx, "Notifications", "通知"),
            None,
            cx,
        ));
        if inbox.damaged {
            panel = panel.child(operations::warning(
                "notice-damaged",
                text(cx, "Some messages could not be read.", "部分通知无法读取。"),
            ));
        }
        if self.operation.inbox_error || self.notices.daily_error {
            panel = panel.child(operations::warning(
                "notice-write-error",
                text(
                    cx,
                    "Could not save a notification. Check the task results.",
                    "通知未保存，请查看任务结果。",
                ),
            ));
        }
        if let Some(id) = &self.notices.selected {
            let previous = id.clone();
            panel = panel.child(
                self.origin_control(
                    "notice-back",
                    semantics::ghost_button(
                        Button::new("notice-back")
                            .label(text(cx, "Back to messages", "返回消息列表"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.notices.selected = None;
                                this.focus_control(&previous);
                                cx.notify();
                            })),
                        false,
                        false,
                        cx,
                    ),
                ),
            );
            let Some(event) = inbox.events.iter().find(|event| event.id == *id) else {
                return panel
                    .child(operations::warning(
                        "notice-missing",
                        text(
                            cx,
                            "This message is no longer available.",
                            "该消息已不在记录中。",
                        ),
                    ))
                    .into_any_element();
            };
            return self.notice_detail(panel, event, cx).into_any_element();
        }
        panel = panel.child(self.notification_settings(inbox.settings, cx));
        if inbox.events.is_empty() {
            panel = panel.child(text(cx, "No messages yet.", "暂无消息。"));
        }
        for (index, event) in inbox.events.iter().enumerate() {
            panel = panel.child(self.notification_row(index, event, cx));
        }
        panel.into_any_element()
    }

    fn notification_settings(&self, prefs: Settings, cx: &mut Context<Self>) -> Div {
        let mut switches = div().flex().flex_wrap().gap(px(theme::CONTROL_GAP));
        for (id, label, enabled, next) in [
            (
                "notice-system",
                text(cx, "System notifications", "系统通知"),
                prefs.system,
                Settings {
                    system: !prefs.system,
                    ..prefs
                },
            ),
            (
                "notice-failures",
                text(cx, "Failures only", "仅失败"),
                prefs.failures_only,
                Settings {
                    failures_only: !prefs.failures_only,
                    ..prefs
                },
            ),
            (
                "notice-daily",
                text(cx, "Daily summary", "每日汇总"),
                prefs.daily,
                Settings {
                    daily: !prefs.daily,
                    ..prefs
                },
            ),
            (
                "notice-exceptions",
                text(cx, "Exception alerts", "异常提醒"),
                prefs.exceptions,
                Settings {
                    exceptions: !prefs.exceptions,
                    ..prefs
                },
            ),
        ] {
            switches = switches.child(
                self.origin_control(
                    id,
                    semantics::ghost_button(
                        Button::new(id)
                            .label(format!("{label} · {}", flag(cx, enabled)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.focus_control(id);
                                if this.start(Operation::Notifications(prefs, next), cx)
                                    && prefs.system != next.system
                                {
                                    this.notices.last = None;
                                }
                            })),
                        self.operation.busy || self.busy,
                        false,
                        cx,
                    ),
                ),
            );
        }
        let state = if !prefs.system {
            text(cx, "System notifications off", "系统通知已关闭")
        } else if let Some(status) = self.notices.last {
            status.label(cx)
        } else if self.services.is_fixture() || !cfg!(windows) {
            text(
                cx,
                "Unavailable here. Messages remain in CCR.",
                "当前系统通知不可用，消息仍可在 CCR 查看。",
            )
        } else {
            text(cx, "System notifications unverified", "系统通知尚未验证")
        };
        let guidance = text(
            cx,
            "Daily summaries cover the previous local day. Failures only silences other alerts, including low balances and unconfirmed results.",
            "每日汇总覆盖本机前一天。仅失败模式会静音其他提醒，包括低余额和待确认。",
        );
        div()
            .flex()
            .flex_col()
            .gap(px(theme::CONTROL_GAP))
            .child(switches)
            .child(readable(
                cx,
                None,
                "notice-status".into(),
                IconName::Info,
                state.into(),
            ))
            .child(guidance)
    }

    fn notification_row(&self, index: usize, event: &Event, cx: &mut Context<Self>) -> Div {
        let key = event.id.clone();
        let alert = event.items.iter().any(|item| {
            item.balance_failed
                || item.low_since.is_some()
                || matches!(item.result, ResultKind::Failed | ResultKind::Unconfirmed)
        });
        div()
            .flex()
            .items_center()
            .gap(px(theme::CONTROL_GAP))
            .child(div().flex_1().min_w_0().child(readable(
                cx,
                None,
                format!("notice-event-{index}"),
                if alert {
                    IconName::TriangleAlert
                } else {
                    IconName::Info
                },
                caption(cx, event),
            )))
            .child(
                self.origin_control(
                    &event.id,
                    semantics::ghost_button(
                        Button::new(format!("notice-read-{index}"))
                            .label(text(cx, "Details", "查看详情"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select_notice(key.clone(), cx)
                            })),
                        false,
                        false,
                        cx,
                    ),
                ),
            )
    }

    fn notice_detail(&self, mut panel: Div, event: &Event, cx: &mut Context<Self>) -> Div {
        panel = panel.child(readable(
            cx,
            None,
            "notice-summary".into(),
            IconName::Info,
            caption(cx, event),
        ));
        for (index, item) in event.items.iter().enumerate() {
            let row = self
                .rows()
                .iter()
                .find(|row| item.matches(&row.version.identity));
            let who = row.map(|r| identity(r, cx)).unwrap_or_else(|| {
                text(
                    cx,
                    "Account missing or changed, or original identity unverified",
                    "账户不存在、已变更或无法核实原身份",
                )
                .into()
            });
            let mut label = format!("{who} · {}", result_label(cx, item.result));
            if item.balance_failed {
                label.push_str(text(cx, " · Balance refresh failed", " · 余额刷新失败"));
            }
            if let Some(since) = item.low_since {
                label.push_str(&format!(
                    " · {} {}",
                    text(cx, "Low balance since", "余额偏低始于"),
                    since.with_timezone(&Local).format("%Y-%m-%d %H:%M")
                ));
            }
            let mut line = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(theme::CONTROL_GAP))
                .child(readable(
                    cx,
                    None,
                    format!("notice-result-{index}"),
                    IconName::Info,
                    label,
                ));
            if row.is_some() {
                let key = event.id.clone();
                let source = format!("notice-account-{index}");
                line = line.child(
                    self.origin_control(
                        &source,
                        semantics::ghost_button(
                            Button::new(source.clone())
                                .label(text(cx, "Open account", "打开账户"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.notices.pending_account = Some((key.clone(), index));
                                    this.refresh(cx);
                                })),
                            self.busy,
                            false,
                            cx,
                        ),
                    ),
                );
            }
            panel = panel.child(line);
        }
        panel
    }
}
