//! Independent balance sampling. The task lives with the shell's persistent view.
use super::*;
use crate::runtime::checkin::{Operation, OperationError};
use std::time::Duration;

pub(super) fn timer(services: Services, cx: &mut Context<CheckinView>) -> Task<()> {
    let mut changes = services.observe_balance_plan();
    cx.spawn(async move |_, cx| {
        let mut n = 0;
        loop {
            n += 1;
            let key = RequestKey {
                environment: EnvironmentId::Local("application".into()),
                platform: Platform::Claude,
                generation: n,
                request_id: n,
            };
            let delay = match services.balance_tick(key).await {
                Ok(Some(delay)) => delay,
                Ok(None) => {
                    if changes.changed().await.is_err() {
                        break;
                    }
                    continue;
                }
                Err(OperationError::Busy) => {
                    if services.wait_checkin_idle().await.is_err() {
                        return;
                    }
                    continue;
                }
                Err(_) => Duration::from_secs(300),
            };
            tokio::select! {
                _ = cx.background_executor().timer(delay) => {}
                changed = changes.changed() => if changed.is_err() { break; }
            }
        }
    })
}

use crate::runtime::checkin::{AccountIdentity, MAX_JOB_TARGETS};
use gpui_kit::component::{Icon, IconName, input::Input};

pub(super) struct Draft {
    identity: AccountIdentity,
    amount: Entity<InputState>,
    unit: Entity<InputState>,
    invalid: bool,
}

impl Draft {
    pub(super) fn matches(&self, row: &CheckinAccountRow) -> bool {
        row.version.identity == self.identity
    }
}

fn low_warning(
    data: &CheckinData,
    index: usize,
    account: &CheckinAccountRow,
    cx: &App,
) -> Option<gpui_kit::AnyElement> {
    let policy = data.balance_policy.as_ref()?;
    let since = policy.low_since(&account.id)?;
    let StoredBalance::Numbers(sample) = &account.balance else {
        return None;
    };
    let unit = sample.currency.as_deref()?;
    let (_, limit) = policy
        .limits(&account.id)
        .find(|(u, _)| u.as_str() == unit)?;
    let note = format!(
        "{} · {} · {} · {} {unit} < {limit} {unit} · {} {} UTC · {} {}",
        text(cx, "Low balance", "余额偏低"),
        account.name,
        account.provider_name.as_deref().unwrap_or("—"),
        sample.remaining,
        text(cx, "Since", "始于"),
        since.format("%Y-%m-%d %H:%M:%S"),
        text(cx, "Saved sample", "已保存样本"),
        sample.recorded_at
    );
    Some(
        div()
            .id(format!("balance-low-{index}"))
            .test_support()
            .role(gpui_kit::Role::Status)
            .aria_label(note.clone())
            .flex()
            .gap(px(theme::CONTROL_GAP))
            .child(Icon::new(IconName::TriangleAlert))
            .child(div().min_w_0().child(note))
            .into_any_element(),
    )
}

impl CheckinView {
    fn confirm_sampling(&mut self, hours: u16, cx: &mut Context<Self>) {
        let Some(data) = self.data() else { return };
        let Some(edit) = data.balance_schedule(Some(hours)) else {
            return;
        };
        let targets = data
            .sampling_rows()
            .filter_map(|row| {
                let site = data
                    .providers
                    .iter()
                    .find(|site| site.id == row.provider_id)?;
                Some(format!(
                    "{} · {} · {}",
                    row.name,
                    site.name,
                    site.target.origin.as_deref()?
                ))
            })
            .collect::<Vec<_>>()
            .join("\n");
        let notice = format!(
            "{} {hours} h · {}\n{targets}",
            text(cx, "Refresh balances every", "定期刷新余额，间隔"),
            text(
                cx,
                "Runs while CCR is open. Quitting stops sampling. New or changed accounts need confirmation. No check-in requests.",
                "仅在 CCR 运行时采样，完全退出即停止。新增或变更账户需重新确认。不会发起签到。"
            )
        );
        self.interval_options = false;
        self.confirm_entry(Operation::BalancePlan(edit), notice, "balance-enable", cx);
    }

    pub(super) fn balance_sampling(
        &self,
        data: &CheckinData,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        // 提醒来自已保存的有效样本，不依赖定期刷新计划是否可读。
        div()
            .flex()
            .flex_col()
            .gap(px(theme::CONTROL_GAP))
            .child(self.sampling_controls(data, cx))
            .children(
                data.accounts
                    .iter()
                    .enumerate()
                    .filter_map(|(index, row)| low_warning(data, index, row, cx)),
            )
            .into_any_element()
    }

    fn sampling_controls(
        &self,
        data: &CheckinData,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let Some(plan) = &data.balance_plan else {
            return super::operations::warning(
                "balance-plan-unavailable",
                text(
                    cx,
                    "Cannot read the balance refresh plan. Check local data.",
                    "无法读取余额刷新计划，请检查本机数据。",
                ),
            );
        };
        let hours = plan.hours();
        let count = data.sampling_rows().count();
        let armed = data
            .sampling_rows()
            .filter(|a| plan.allows(&a.version.identity))
            .count();
        let label = if let Some(at) = plan.due() {
            format!(
                "{} · {hours} h · {armed}/{count} {} · {} {} UTC",
                text(cx, "Periodic balance refresh", "定期刷新余额"),
                text(cx, "eligible accounts confirmed", "个可用账户已确认"),
                if at <= chrono::Utc::now() {
                    text(cx, "Due since", "等待执行，原定")
                } else {
                    text(cx, "Next", "下次")
                },
                at.format("%Y-%m-%d %H:%M")
            )
        } else {
            format!(
                "{} · {hours} h",
                text(cx, "Periodic balance refresh off", "定期刷新余额已关闭")
            )
        };
        let disabled = self.operation.busy || !(1..=MAX_JOB_TARGETS).contains(&count);
        let mut controls = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(theme::CONTROL_GAP))
            .child(Icon::new(IconName::Info))
            .child(
                div()
                    .id("balance-schedule")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(label.clone())
                    .child(label),
            )
            .child(
                self.origin_control(
                    "balance-enable",
                    semantics::ghost_button(
                        Button::new("balance-enable")
                            .label(if plan.due().is_some() {
                                text(cx, "Review accounts", "重新确认账户")
                            } else {
                                text(cx, "Enable", "开启")
                            })
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.confirm_sampling(hours, cx)),
                            ),
                        disabled,
                        false,
                        cx,
                    ),
                ),
            )
            .child(semantics::ghost_button(
                Button::new("balance-interval")
                    .label(text(cx, "Interval", "调整周期"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.interval_options = !this.interval_options;
                        cx.notify();
                    })),
                disabled,
                false,
                cx,
            ));
        if plan.due().is_some() {
            controls = controls.child(semantics::ghost_button(
                Button::new("balance-pause")
                    .label(text(cx, "Pause", "暂停"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(edit) = this.data().and_then(|data| data.balance_schedule(None))
                        {
                            this.start(Operation::BalancePlan(edit), cx);
                        }
                    })),
                self.operation.busy,
                false,
                cx,
            ));
        }
        if self.interval_options {
            for hours in [1, 2, 3, 6, 12, 24] {
                controls = controls.child(semantics::ghost_button(
                    Button::new(format!("balance-interval-{hours}"))
                        .label(format!("{hours} h"))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.confirm_sampling(hours, cx)),
                        ),
                    disabled,
                    false,
                    cx,
                ));
            }
        }
        let mut section = div()
            .flex()
            .flex_col()
            .gap(px(theme::CONTROL_GAP))
            .child(controls);
        if !(1..=MAX_JOB_TARGETS).contains(&count) {
            section = section.child(operations::warning(
                "balance-scope-error",
                text(
                    cx,
                    "Sampling requires 1–1,000 enabled accounts on available sites.",
                    "定期刷新需要 1 至 1000 个已启用的可用站点账户。",
                ),
            ));
        }
        section.into_any_element()
    }

    fn save_threshold(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = &self.threshold else { return };
        let unit = draft.unit.read(cx).value();
        let amount = draft.amount.read(cx).value();
        let edit = self.selected.as_deref().and_then(|id| {
            self.data()?.balance_policy.as_ref()?.threshold(
                id,
                &draft.identity,
                ccr_checkin::overview::projected_unit(unit.trim())?,
                Some(amount.trim().parse().ok()?),
            )
        });
        if let Some(edit) = edit {
            if self.start(Operation::BalancePolicy(edit), cx) {
                self.threshold = None;
                self.focus_control("balance-rule-add");
            }
        } else if let Some(draft) = &mut self.threshold {
            draft.invalid = true;
            cx.notify();
        }
    }

    pub(super) fn threshold_controls(
        &self,
        index: usize,
        account: &CheckinAccountRow,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let mut panel = div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(px(theme::CONTROL_GAP));
        let Some(data) = self.data() else {
            return panel.into_any_element();
        };
        let Some(policy) = &data.balance_policy else {
            return super::operations::warning(
                "balance-rules-unavailable",
                text(
                    cx,
                    "Cannot read balance alerts. Check local data.",
                    "无法读取余额提醒，请检查本机数据。",
                ),
            );
        };
        let blocked = self.operation.busy;
        panel = panel.children(low_warning(data, index, account, cx));
        for (unit, limit) in policy.limits(&account.id) {
            let label = format!(
                "{} {limit} {unit}",
                text(cx, "Alert below", "余额低于此值时提醒")
            );
            let id = account.id.clone();
            let identity = account.version.identity.clone();
            let unit = unit.clone();
            let control = ccr_checkin::overview::known_unit(&unit).unwrap_or("site-quota");
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(theme::CONTROL_GAP))
                    .child(
                        div()
                            .id(format!("balance-rule-{control}"))
                            .test_support()
                            .aria_label(label.clone())
                            .child(label),
                    )
                    .child(semantics::ghost_button(
                        Button::new(format!("balance-disable-{control}"))
                            .label(text(cx, "Disable", "关闭"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(edit) = this.data().and_then(|data| {
                                    data.balance_policy
                                        .as_ref()?
                                        .threshold(&id, &identity, &unit, None)
                                }) {
                                    this.start(Operation::BalancePolicy(edit), cx);
                                }
                            })),
                        blocked,
                        false,
                        cx,
                    )),
            );
        }
        if let Some(draft) = self
            .threshold
            .as_ref()
            .filter(|draft| draft.matches(account))
        {
            let unit = text(
                cx,
                "Unit (e.g. USD, CNY, points)",
                "单位（如 USD、CNY、points）",
            );
            let amount = text(
                cx,
                "Alert below this amount on the next successful refresh",
                "下次成功刷新后，余额低于此值时提醒",
            );
            panel = panel
                .child(unit)
                .child(
                    Input::new(&draft.unit)
                        .id("balance-unit-input")
                        .aria_label(unit),
                )
                .child(amount)
                .child(
                    Input::new(&draft.amount)
                        .id("balance-limit-input")
                        .aria_label(amount),
                );
            if draft.invalid {
                panel = panel.child(operations::warning(
                    "balance-limit-error",
                    text(
                        cx,
                        "Enter a recognized unit and a positive amount.",
                        "请输入已识别的单位和正数金额。",
                    ),
                ));
            }
            panel = panel.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(theme::CONTROL_GAP))
                    .child(semantics::ghost_button(
                        Button::new("balance-limit-save")
                            .label(text(cx, "Save alert", "保存提醒"))
                            .on_click(cx.listener(|this, _, _, cx| this.save_threshold(cx))),
                        blocked,
                        false,
                        cx,
                    ))
                    .child(semantics::ghost_button(
                        Button::new("balance-limit-cancel")
                            .label(text(cx, "Cancel", "取消"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.threshold = None;
                                this.admission_error = None;
                                this.focus_control("balance-rule-add");
                                cx.notify();
                            })),
                        false,
                        false,
                        cx,
                    )),
            );
        } else {
            let identity = account.version.identity.clone();
            let unit = match &account.balance {
                StoredBalance::Numbers(n) => n.currency.clone(),
                _ => None,
            };
            panel = panel.child(
                self.origin_control(
                    "balance-rule-add",
                    semantics::ghost_button(
                        Button::new("balance-rule-add")
                            .label(text(cx, "Set low balance alert", "设置低余额提醒"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let input = cx.new(|cx| InputState::new(window, cx));
                                if let Some(unit) = &unit {
                                    input.update(cx, |s, cx| s.set_value(unit.clone(), window, cx));
                                }
                                this.threshold = Some(Draft {
                                    identity: identity.clone(),
                                    amount: cx.new(|cx| InputState::new(window, cx)),
                                    unit: input,
                                    invalid: false,
                                });
                                cx.notify();
                            })),
                        blocked,
                        false,
                        cx,
                    ),
                ),
            );
        }
        panel.into_any_element()
    }
}
