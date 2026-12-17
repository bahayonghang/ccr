//! The schedule tab and its read-only, keyboard-accessible participation list.
use super::*;
use crate::shell::badge;
use ccr_checkin::schedule::{Exclusion, Policy, Preview, Rule};
use chrono::{DateTime, Local, Utc};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, Div,
    component::{ActiveTheme, Icon, IconName},
};

mod controls;
mod editor;
mod notifications;
pub(super) use editor::Draft;
pub(super) use notifications::Notices;

fn time(minutes: u16) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

fn flag(cx: &App, enabled: bool) -> &'static str {
    if enabled {
        text(cx, "On", "开启")
    } else {
        text(cx, "Off", "关闭")
    }
}

fn policy_text(cx: &App, policy: &Policy) -> String {
    let delays = policy
        .retry_minutes
        .iter()
        .map(u16::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let retries = if delays.is_empty() {
        text(cx, "No retries", "不重试").to_owned()
    } else {
        format!(
            "{} {delays} {}",
            text(cx, "Temporary error retries", "临时失败重试"),
            text(cx, "min", "分钟")
        )
    };
    format!(
        "{} {}–{} · {} {} · {} {} · {retries}",
        text(cx, "Daily random", "每日随机"),
        time(policy.start),
        time(policy.end),
        text(cx, "Catch up today", "启动补当日遗漏"),
        flag(cx, policy.catch_up),
        text(cx, "Refresh balance after check-in", "签到后刷新余额"),
        flag(cx, policy.refresh_balance)
    )
}

fn rule_label(cx: &App, rule: &Rule) -> &'static str {
    match rule {
        Rule::Off => text(cx, "Account off", "账户关闭"),
        Rule::Inherit => text(cx, "Inherit", "继承"),
        Rule::Custom(_) => text(cx, "Override", "单独设置"),
    }
}

fn timing(cx: &App, now: DateTime<Local>, at: DateTime<Utc>) -> String {
    let stamp = at
        .with_timezone(&Local)
        .format("%Y-%m-%d %H:%M %:z")
        .to_string();
    let seconds = (at - now.to_utc()).num_seconds();
    if seconds <= 0 {
        format!("{stamp} · {}", text(cx, "Due today", "今日已到期"))
    } else {
        format!(
            "{stamp} · {} {}",
            (seconds + 59) / 60,
            text(cx, "min left", "分钟后")
        )
    }
}

fn readable(
    cx: &App,
    focus: Option<&FocusHandle>,
    id: String,
    icon: IconName,
    label: String,
) -> impl IntoElement + use<> {
    let line = div().id(id).test_support();
    let line = match focus {
        Some(handle) => line.track_focus(handle),
        None => line.focusable(),
    };
    line.tab_stop(true)
        .border_2()
        .border_color(gpui_kit::transparent_black())
        .focus_visible(|style| style.border_color(cx.theme().ring))
        .role(gpui_kit::Role::Status)
        .aria_label(label.clone())
        .flex()
        .min_w_0()
        .gap(px(theme::CONTROL_GAP))
        .child(Icon::new(icon).size(px(theme::NAV_ICON_SIZE)))
        .child(div().min_w_0().child(label))
}

fn surface(cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .gap(px(theme::CONTROL_GAP))
        .p(px(12.))
        .bg(gpui_kit::rgb(theme::palette(cx.theme().mode).surface))
}

fn identity(row: &CheckinAccountRow, cx: &App) -> String {
    let site = row
        .provider_name
        .as_deref()
        .unwrap_or_else(|| text(cx, "Missing provider", "缺少提供商"));
    let id = ccr_checkin::services::checkin_service::redact_provider_feedback(&row.id);
    format!("{} · {site} · {id}", row.name)
}

fn exclusion(cx: &App, why: Exclusion) -> (IconName, &'static str) {
    let reason = match why {
        Exclusion::AnotherClient => text(
            cx,
            "Another client held the account. Reload to check its result.",
            "其他客户端曾占用此账户，可重新读取结果。",
        ),
        Exclusion::Unrecorded => text(
            cx,
            "No result saved. Automatic retry paused.",
            "结果未保存，已暂停自动重试。",
        ),
        Exclusion::Status(day) => return (status::icon(day), status::label(day, cx)),
        Exclusion::GlobalOff => text(cx, "Global off", "全局关闭"),
        Exclusion::AccountOff => text(cx, "Account off", "账户关闭"),
        Exclusion::RetryLimit => text(cx, "No retries left today", "今日无可用重试次数"),
        Exclusion::RetryAfterReset => text(
            cx,
            "Retry would cross the daily reset",
            "重试时间超过本日重置点",
        ),
        Exclusion::NoSlot => text(cx, "No valid local time", "没有可用的本机时间"),
    };
    (IconName::Info, reason)
}

impl CheckinView {
    pub(super) fn refresh_draft_preview(&mut self) {
        if self.schedule_draft.is_some()
            && let Some(plan) = self.current_preview()
            && let Some(draft) = self.schedule_draft.as_mut()
        {
            draft.refresh_preview(&plan);
        }
    }

    fn current_preview(&self) -> Option<Arc<Preview>> {
        match self.snapshot.as_ref()? {
            CheckinSnapshot::NoDatabase => Some(Arc::new(Preview::empty(Local::now()))),
            CheckinSnapshot::Accounts(data) => data.schedule.clone(),
        }
    }

    pub(super) fn schedule_label(&self, row: &CheckinAccountRow, cx: &App) -> &'static str {
        let Some(plan) = self.data().and_then(|d| d.schedule.as_ref()) else {
            return text(cx, "Unavailable", "不可用");
        };
        if !plan.book.global().enabled {
            return text(cx, "Global off", "全局关闭");
        }
        rule_label(cx, &plan.book.rule(&row.id))
    }

    pub(super) fn schedule_panel(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let plan = match self.current_preview() {
            Some(plan) => self.show_plan(&plan, window, cx).into_any_element(),
            None => operations::warning(
                "schedule-unavailable",
                text(
                    cx,
                    "Cannot read policies or check-in history. Reload local data.",
                    "策略或签到流水读取失败，请重读本机数据。",
                ),
            ),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(theme::SECTION_GAP))
            .child(plan)
            .when(self.schedule_draft.is_none(), |view| {
                view.child(self.notification_panel(cx))
            })
            .into_any_element()
    }

    fn show_plan(&self, plan: &Preview, window: &Window, cx: &mut Context<Self>) -> Div {
        let global = plan.book.global();
        let editing = self.schedule_draft.is_some();
        let mut left = surface(cx)
            .child(badge::section_heading(
                text(cx, "Global policy", "全局策略"),
                None,
                cx,
            ))
            .child(readable(
                cx,
                None,
                "schedule-global".into(),
                IconName::Info,
                format!(
                    "{} · {} {} · {} {}",
                    policy_text(cx, &global.policy),
                    text(cx, "Total concurrency", "总并发"),
                    global.parallel,
                    text(cx, "Per site", "同站"),
                    global.per_site
                ),
            ));
        if !editing {
            left = left.child(
                self.origin_control(
                    "schedule-edit-global",
                    semantics::button(
                        Button::new("schedule-edit-global")
                            .primary()
                            .label(text(cx, "Edit global policy", "修改全局策略"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.edit_schedule("schedule-edit-global", None, window, cx)
                            })),
                        self.operation.busy,
                        false,
                        cx,
                    ),
                ),
            );
        }
        let mut right = surface(cx).child(badge::section_heading(
            text(cx, "Account overrides", "账户策略"),
            None,
            cx,
        ));
        let paused = global.enabled && self.operation.schedule_paused && !editing;
        let mut slots = Vec::new();
        for (index, row) in self.rows().iter().enumerate() {
            let (icon, reason) = match plan.slot(&row.id) {
                Ok(_) if paused => (IconName::Info, text(cx, "Paused", "已暂停").into()),
                Ok(at) => {
                    slots.push(at);
                    (IconName::Info, timing(cx, plan.now, at))
                }
                Err(why) => {
                    let (icon, label) = exclusion(cx, why);
                    (
                        icon,
                        format!("{} · {label}", text(cx, "Excluded", "不参与")),
                    )
                }
            };
            let rule = plan.book.rule(&row.id);
            let mut line = format!(
                "{} · {} · {reason}",
                identity(row, cx),
                rule_label(cx, &rule)
            );
            if let Rule::Custom(policy) = &rule {
                line.push_str(&format!(" · {}", policy_text(cx, policy)));
            }
            right = right.child(readable(
                cx,
                self.schedule_focus.get(index),
                format!("schedule-account-{index}"),
                icon,
                line,
            ));
            if !editing {
                right = right.child(self.schedule_action(
                    format!("schedule-edit-account-{}", account_control_id(&row.id)),
                    [row.id.clone()].into(),
                    Some(row),
                    cx,
                ));
            }
        }
        if self.rows().is_empty() {
            right = right.child(text(
                cx,
                "No accounts yet. Add an account in the overview.",
                "尚无账户，可在总览添加。",
            ));
        }
        let state = if paused {
            text(
                cx,
                "Paused until resumed or restarted",
                "已暂停，恢复或重启后继续",
            )
        } else if global.enabled {
            text(cx, "Global on", "全局开启")
        } else {
            text(cx, "Global off", "全局关闭")
        };
        let next = slots
            .iter()
            .min()
            .map(|at| timing(cx, plan.now, *at))
            .unwrap_or_else(|| text(cx, "No eligible accounts", "无参与账户").into());
        let last = plan
            .recent
            .first()
            .map(|attempt| self.attempt(attempt, cx))
            .unwrap_or_else(|| text(cx, "No automatic runs", "暂无自动执行结果").into());
        let next = if paused {
            text(cx, "Paused", "已暂停").to_string()
        } else {
            next
        };
        let mut summary = format!(
            "{state} · {} {} · {} {next} · {} {last} · {} {}",
            slots.len(),
            text(cx, "participating", "个账户参与"),
            text(cx, "Next", "下次计划"),
            text(cx, "Last saved", "上次保存的结果"),
            text(cx, "As of", "读取于"),
            plan.now.format("%H:%M %:z")
        );
        if plan.unrecorded_count() > 0 {
            summary.push_str(&format!(
                " · {} {}",
                plan.unrecorded_count(),
                text(cx, "without a saved result", "个账户结果未保存")
            ));
        }
        let wide = window.viewport_size().width >= px(1150.);
        let columns = if wide {
            div()
                .flex()
                .items_start()
                .child(left.flex_1())
                .child(right.flex_1())
        } else {
            div().flex().flex_col().child(left).child(right)
        };
        div()
            .flex()
            .flex_col()
            .gap(px(theme::CONTROL_GAP))
            .child(readable(
                cx,
                None,
                "schedule-summary".into(),
                IconName::Info,
                summary,
            ))
            .when(!editing, |view| view.child(self.run_controls(plan, cx)))
            .child(columns.gap(px(theme::SECTION_GAP)))
            .when(!editing && !plan.recent.is_empty(), |view| {
                let mut history = surface(cx).child(badge::section_heading(
                    text(
                        cx,
                        "Recent automatic attempts · up to 20",
                        "自动执行历史 · 最近 20 条",
                    ),
                    None,
                    cx,
                ));
                for (index, attempt) in plan.recent.iter().enumerate() {
                    history = history.child(readable(
                        cx,
                        None,
                        format!("schedule-attempt-{index}"),
                        status::icon(attempt.result),
                        self.attempt(attempt, cx),
                    ));
                }
                view.child(history)
            })
    }
}
