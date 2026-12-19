//! Local overview. Filtering only reprojects the captured snapshot.
use super::*;
use crate::shell::badge;
use ccr_checkin::overview::{Filter, Outcome, Report};
use chrono::{Datelike, Duration, NaiveDate};
use gpui_kit::component::{ActiveTheme, Icon, IconName};
use gpui_kit::prelude::FluentBuilder;

mod charts;

#[derive(Default, PartialEq, Eq)]
struct Scope {
    provider_created: Option<chrono::DateTime<chrono::Utc>>,
    account: Option<PriorAccount>,
}

impl Scope {
    fn capture(data: &CheckinData, filter: &Filter) -> Self {
        Self {
            provider_created: filter.provider.as_ref().and_then(|id| {
                data.providers
                    .iter()
                    .find(|p| &p.id == id)
                    .map(|p| p.target.created)
            }),
            account: filter.account.as_ref().and_then(|id| {
                data.accounts
                    .iter()
                    .find(|a| &a.id == id)
                    .map(PriorAccount::from)
            }),
        }
    }
}

#[derive(Default)]
pub(super) struct Dashboard {
    filter: Filter,
    scope: Scope,
    pub scope_changed: bool,
    pub report: Report,
    period: i64,
    pub(super) trend_days: i64,
    day: Option<NaiveDate>,
    expanded: bool,
    more: bool,
}

impl Dashboard {
    pub fn refresh(&mut self, data: &CheckinData) {
        if self.scope_changed {
            return;
        }
        // 站点或账户被替换后，在用户重新选择前不展示另一身份的数据和修复入口。
        if self.scope != Scope::capture(data, &self.filter) {
            *self = Self {
                scope_changed: true,
                expanded: true,
                ..Default::default()
            };
            return;
        }
        if self
            .filter
            .unit
            .as_ref()
            .is_some_and(|u| !data.overview.units.contains(u))
        {
            self.filter.unit = None;
        }
        self.day = None;
        self.report = data.overview.report(&self.filter);
    }

    pub fn progress(&self, cx: &App) -> String {
        let r = &self.report;
        if !r.history_available {
            return text(cx, "Check-in history unavailable", "签到历史不可用").into();
        }
        if r.targets == 0 {
            return text(
                cx,
                "No eligible accounts today · 0/0",
                "今日无签到目标 · 0/0",
            )
            .into();
        }
        format!(
            "{} {}/{} · {} {} · {}",
            text(cx, "Today", "今日完成"),
            r.completed,
            r.targets,
            text(cx, "Needs attention", "待处理"),
            r.attention.len(),
            status::breakdown(
                cx,
                r.attention.len() - r.pending_confirmation - r.failed - r.skipped,
                r.pending_confirmation,
                r.failed,
                r.skipped
            )
        )
    }

    pub fn reward_line(&self, cx: &App) -> String {
        if !self.report.history_available {
            return text(cx, "Rewards unavailable", "奖励不可用").into();
        }
        let days = self.period.max(1);
        let amount = reward_text(&self.report.rewards(days), cx);
        format!(
            "{} · {days}{} · {amount}",
            text(cx, "Verified rewards", "已核实奖励"),
            text(cx, "d", "天")
        )
    }
}

fn reward_text(amounts: &std::collections::BTreeMap<String, f64>, cx: &App) -> String {
    if amounts.is_empty() {
        return text(cx, "None verified", "暂无可核实奖励").into();
    }
    amounts
        .iter()
        .map(|(u, v)| format!("{u} {}", balances::amount(*v, cx)))
        .collect::<Vec<_>>()
        .join(" · ")
}

fn reason(status: Outcome, cx: &App) -> &'static str {
    match status {
        Outcome::Completed => text(cx, "Checked in", "签到成功"),
        Outcome::Already => text(cx, "Already checked in", "当日已签"),
        Outcome::Pending => text(cx, "Pending · no record", "待签到 · 无记录"),
        Outcome::Credentials => text(cx, "Credentials expired", "凭据失效"),
        Outcome::IdentityChanged => text(cx, "Credentials or site changed", "凭据或站点已变更"),
        Outcome::Permission(code) => {
            status::advice(Some(code), cx).unwrap_or(text(cx, "Permission denied", "权限不足"))
        }
        Outcome::DeviceKey => text(cx, "Restore the original device key", "请恢复原设备密钥"),
        Outcome::Verification => text(cx, "Site verification required", "需要站点验证"),
        Outcome::Temporary => status::label(ccr_checkin::record_manager::AccountDay::Temporary, cx),
        Outcome::Failed => text(cx, "Check-in failed", "签到失败"),
        Outcome::Unconfirmed => text(
            cx,
            "Verify before retrying · Check the site if status is unclear",
            "结果待确认 · 无法核实时请到站点确认",
        ),
        Outcome::Skipped => text(cx, "Skipped", "已跳过"),
        Outcome::Disabled => text(cx, "Account disabled", "账户已停用"),
        Outcome::SiteDisabled => text(cx, "Provider disabled", "提供商已停用"),
        Outcome::Unsupported => text(cx, "Check-in unsupported", "不支持签到"),
        Outcome::MissingSite => text(cx, "Missing provider", "提供商缺失"),
    }
}

fn outcome_meta(status: Outcome, cx: &App) -> (IconName, theme::Tone) {
    let _ = cx;
    match status {
        Outcome::Completed | Outcome::Already => (IconName::Check, theme::Tone::Success),
        Outcome::Credentials | Outcome::Failed => (IconName::CircleAlert, theme::Tone::Danger),
        Outcome::Verification
        | Outcome::Temporary
        | Outcome::Unconfirmed
        | Outcome::DeviceKey
        | Outcome::IdentityChanged
        | Outcome::Permission(_) => (IconName::TriangleAlert, theme::Tone::Warning),
        Outcome::Pending => (IconName::Info, theme::Tone::Info),
        Outcome::Skipped
        | Outcome::Disabled
        | Outcome::SiteDisabled
        | Outcome::Unsupported
        | Outcome::MissingSite => (IconName::Info, theme::Tone::Neutral),
    }
}

impl CheckinView {
    #[inline(never)]
    fn overview_attention_card(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let report = &self.dashboard.report;
        let layers = theme::layers(cx);
        let total = report.attention.len() + report.excluded;
        let count_tone = if !report.attention.is_empty() {
            theme::Tone::Warning
        } else {
            theme::Tone::Neutral
        };
        let mut card = surface::surface_card(cx)
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(14.))
            .py(px(12.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(theme::CONTROL_GAP))
                    .child(badge::section_heading(
                        text(cx, "Needs attention", "待处理"),
                        None,
                        cx,
                    ))
                    .child(
                        badge::tag(
                            "overview-attention-count",
                            total.to_string(),
                            count_tone,
                            cx,
                        )
                        .test_support(),
                    ),
            );
        if report.attention.is_empty() {
            card = card.child(
                div()
                    .pt(px(6.))
                    .border_t_1()
                    .border_color(layers.divider.color())
                    .text_size(theme::text_size(theme::META_SIZE))
                    .text_color(cx.theme().muted_foreground)
                    .child(if report.targets == 0 {
                        text(cx, "No eligible accounts", "暂无签到目标")
                    } else {
                        text(cx, "All targets completed", "今日目标已完成")
                    }),
            );
        }
        let accounts: std::collections::HashMap<_, _> = self
            .rows()
            .iter()
            .enumerate()
            .map(|(i, a)| (&a.id, (i, a)))
            .collect();
        let limit = if self.dashboard.more { usize::MAX } else { 8 };
        for (id, status) in report
            .attention
            .iter()
            .chain(&report.exclusions)
            .take(limit)
        {
            let Some((i, account)) = accounts.get(id) else {
                continue;
            };
            let repair = matches!(status, Outcome::Credentials | Outcome::Permission(_));
            let key = if repair {
                format!("overview-fix-{}", account_control_id(id))
            } else {
                format!("overview-open-{}", account_control_id(id))
            };
            let source = key.clone();
            let id = id.clone();
            let identity = account.version.identity.clone();
            let selected = account.recovery.clone();
            let status_text = reason(*status, cx);
            let account_name = account_label(*i, account);
            let label = format!("{status_text} · {account_name}");
            let action = if repair {
                text(cx, "Edit credentials", "编辑凭据")
            } else {
                text(cx, "View account", "查看账户")
            };
            let button = Button::new(key.clone())
                .label(action)
                .accessibility_label(format!("{action} · {label}"))
                .on_click(cx.listener(move |this, _, w, cx| {
                    if repair {
                        if this
                            .rows()
                            .iter()
                            .any(|r| r.id == id && r.version.identity == identity)
                        {
                            let key = account_control_id(&id);
                            this.open_credential_repair(
                                &id,
                                &source,
                                selected.as_ref(),
                                navigation::RepairControls {
                                    retry: format!("overview-retry-{key}"),
                                    fallback: format!("overview-open-{key}"),
                                },
                                w,
                                cx,
                            );
                        }
                    } else {
                        this.open_account_detail(&id, &source, cx);
                    }
                }));
            let (icon, tone) = outcome_meta(*status, cx);
            card = card.child(
                div()
                    .pt(px(8.))
                    .border_t_1()
                    .border_color(layers.divider.color())
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(theme::CONTROL_GAP))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(200.))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(theme::CONTROL_GAP))
                            .child(badge::icon_tag(
                                format!(
                                    "overview-attention-tag-{}",
                                    account_control_id(&account.id)
                                ),
                                icon,
                                status_text,
                                tone,
                                cx,
                            ))
                            .child(
                                div()
                                    .min_w_0()
                                    .text_size(theme::text_size(theme::BODY_SIZE))
                                    .child(account_name),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.))
                            .child(self.origin_control(
                                &key,
                                surface::outlined_button(button, self.operation.busy, false, cx),
                            ))
                            .children(self.recovery_action(
                                account,
                                "overview",
                                &account_control_id(&account.id),
                                cx,
                            )),
                    ),
            );
        }
        if total > 8 {
            card = card.child(
                div()
                    .pt(px(6.))
                    .border_t_1()
                    .border_color(layers.divider.color())
                    .child(semantics::ghost_button(
                        Button::new("overview-more")
                            .label(if self.dashboard.more {
                                text(cx, "Show less", "收起")
                            } else {
                                text(
                                    cx,
                                    "Show all pending and excluded accounts",
                                    "展开全部待处理和排除项",
                                )
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dashboard.more = !this.dashboard.more;
                                cx.notify();
                            })),
                        false,
                        false,
                        cx,
                    )),
            );
        }
        card.into_any_element()
    }

    #[inline(never)]
    fn overview_recent_card(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let report = &self.dashboard.report;
        let layers = theme::layers(cx);
        let mode = cx.theme().mode;
        let accounts: std::collections::HashMap<_, _> = self
            .rows()
            .iter()
            .enumerate()
            .map(|(i, a)| (&a.id, (i, a)))
            .collect();
        let mut recent = surface::surface_card(cx)
            .id("overview-recent")
            .test_support()
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(14.))
            .py(px(12.))
            .child(badge::section_heading(
                text(cx, "Recent attempts · last 30 days", "最近签到 · 近 30 天"),
                None,
                cx,
            ));
        if report.recent.is_empty() {
            recent = recent.child(
                div()
                    .pt(px(6.))
                    .border_t_1()
                    .border_color(layers.divider.color())
                    .text_size(theme::text_size(theme::META_SIZE))
                    .text_color(cx.theme().muted_foreground)
                    .child(text(
                        cx,
                        "No check-in records in this period",
                        "此期间暂无签到记录",
                    )),
            );
        }
        for (index, row) in report.recent.iter().enumerate() {
            let Some((i, a)) = accounts.get(&row.account) else {
                continue;
            };
            let (icon, tone) = outcome_meta(row.outcome, cx);
            let ink = theme::tone_colors(tone, mode).ink;
            let when = row.at.format("%m-%d %H:%M").to_string();
            let state_text = reason(row.outcome, cx);
            let account_name = account_label(*i, a);
            let line = format!("{when} · {state_text} · {account_name}");
            recent = recent.child(
                div()
                    .id(format!("overview-attempt-{index}"))
                    .test_support()
                    .aria_label(line)
                    .pt(px(6.))
                    .border_t_1()
                    .border_color(layers.divider.color())
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(theme::CONTROL_GAP))
                    .child(
                        div()
                            .w(theme::text_size(84.))
                            .flex_shrink_0()
                            .font_features(theme::tabular_figures())
                            .text_size(theme::text_size(theme::META_SIZE))
                            .text_color(cx.theme().muted_foreground)
                            .child(when),
                    )
                    .child(
                        Icon::new(icon)
                            .size(px(theme::NAV_ICON_SIZE - 2.))
                            .text_color(ink),
                    )
                    .child(
                        div()
                            .text_size(theme::text_size(theme::META_SIZE))
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .text_color(ink)
                            .child(state_text),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_size(theme::text_size(theme::META_SIZE))
                            .text_color(cx.theme().muted_foreground)
                            .child(account_name),
                    ),
            );
        }
        recent.into_any_element()
    }

    pub(super) fn overview_panel(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let report = &self.dashboard.report;
        let mut panel = div()
            .flex()
            .flex_col()
            .gap(px(theme::CONTROL_GAP + 4.))
            .child(self.overview_filters(cx));
        if self.dashboard.scope_changed {
            return panel.into_any_element();
        }
        let wide = window.viewport_size().width >= px(1150.);
        let charts = div()
            .flex()
            .when(!wide, |d| d.flex_col())
            .gap(px(theme::SECTION_GAP))
            .child(self.dashboard.trend(cx).when(wide, |d| d.flex_1()))
            .child(self.dashboard.calendar(cx).when(wide, |d| d.flex_1()));
        panel = panel.child(charts);
        if !report.history_available {
            return panel
                .child(super::operations::warning(
                    "overview-history-error",
                    text(
                        cx,
                        "Could not read local history. Reload to retry.",
                        "读取本机历史失败，请重新读取。",
                    ),
                ))
                .into_any_element();
        }
        panel
            .child(self.overview_attention_card(cx))
            .child(self.overview_recent_card(cx))
            .into_any_element()
    }
}

fn account_label(index: usize, a: &CheckinAccountRow) -> String {
    format!(
        "{} · {} #{}",
        a.name,
        a.provider_name.as_deref().unwrap_or("—"),
        index + 1
    )
}

impl CheckinView {
    fn overview_filters(&self, cx: &mut Context<Self>) -> gpui_kit::Div {
        let d = &self.dashboard;
        let mut tools = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(theme::CONTROL_GAP));
        for (days, en, zh) in [
            (1, "Today", "今日"),
            (7, "7 days", "近 7 天"),
            (30, "30 days", "近 30 天"),
        ] {
            tools = tools.child(badge::filter_chip(
                Button::new(format!("overview-period-{days}"))
                    .label(text(cx, en, zh))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dashboard.period = days;
                        cx.notify();
                    })),
                d.period.max(1) == days,
                !d.report.history_available,
                cx,
            ));
        }
        let Some(data) = self.data() else {
            return tools;
        };
        let filter = &d.filter;
        for unit in data.overview.units.iter().filter(|_| !d.scope_changed) {
            let mut next = filter.clone();
            let selected = filter.unit.as_ref() == Some(unit);
            next.unit = (!selected).then(|| unit.clone());
            tools = tools.child(self.filter_option(
                format!("overview-unit-{unit}"),
                unit.clone(),
                selected,
                next,
                cx,
            ));
        }
        tools = tools.child(semantics::ghost_button(
            Button::new("overview-clear")
                .label(text(cx, "Clear filters", "清除筛选"))
                .on_click(
                    cx.listener(|this, _, _, cx| this.filter_overview(Filter::default(), cx)),
                ),
            !d.scope_changed && *filter == Filter::default(),
            false,
            cx,
        ));
        let mut output = surface::surface_card(cx)
            .flex()
            .flex_col()
            .gap(px(4.))
            .px(px(12.))
            .py(px(6.))
            .child(tools);
        let mut scopes = div().flex().flex_wrap().gap(px(4.)).items_center();
        if data.accounts.len() > 4 {
            scopes = scopes.child(badge::filter_chip(
                Button::new("overview-expand")
                    .label(text(cx, "Providers and accounts", "站点和账户"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.dashboard.expanded = !this.dashboard.expanded;
                        cx.notify();
                    })),
                d.expanded,
                false,
                cx,
            ));
        }
        let show = d.expanded || data.accounts.len() <= 4;
        for (i, p) in data.providers.iter().enumerate() {
            let selected = filter.provider.as_ref() == Some(&p.id);
            if !show && !selected {
                continue;
            }
            let mut next = filter.clone();
            next.provider = (!selected).then(|| p.id.clone());
            next.account = None;
            scopes = scopes.child(self.filter_option(
                format!("overview-site-{}", p.id),
                format!("{} #{}", p.name, i + 1),
                selected,
                next,
                cx,
            ));
        }
        for (i, a) in data.accounts.iter().enumerate() {
            let selected = filter.account.as_ref() == Some(&a.id);
            if (!show && !selected)
                || filter
                    .provider
                    .as_ref()
                    .is_some_and(|p| p != &a.provider_id)
            {
                continue;
            }
            let mut next = filter.clone();
            next.account = (!selected).then(|| a.id.clone());
            scopes = scopes.child(self.filter_option(
                format!("overview-account-{}", account_control_id(&a.id)),
                account_label(i, a),
                selected,
                next,
                cx,
            ));
        }
        output = output.child(scopes);
        output.child(div().text_size(theme::text_size(theme::META_SIZE)).text_color(cx.theme().muted_foreground)
            .child(text(cx,"Provider and account filter this overview. Unit filters amounts. Period filters rewards. Header actions cover all enabled accounts.",
                "站点和账户筛选本页，单位仅筛选金额，时间仅筛选奖励。页头操作始终面向全部启用账户。")))
    }

    fn filter_option(
        &self,
        key: String,
        label: String,
        selected: bool,
        next: Filter,
        cx: &mut Context<Self>,
    ) -> Button {
        badge::filter_chip(
            Button::new(key).label(label).on_click(
                cx.listener(move |this, _, _, cx| this.filter_overview(next.clone(), cx)),
            ),
            selected,
            false,
            cx,
        )
    }

    fn filter_overview(&mut self, filter: Filter, cx: &mut Context<Self>) {
        if let Some(data) = self.data() {
            let report = data.overview.report(&filter);
            self.dashboard.scope = Scope::capture(data, &filter);
            self.dashboard.scope_changed = false;
            self.dashboard.filter = filter;
            self.dashboard.report = report;
            self.dashboard.more = false;
            cx.notify();
        }
    }
}
