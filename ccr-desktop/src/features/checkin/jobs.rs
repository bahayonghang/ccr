use super::*;
use crate::runtime::checkin::{
    AccountJob, BalanceRefresh, JobAction, JobCounts, JobItem, JobReport, JobScope, JobStatus,
    Operation, OperationError,
};
use crate::shell::badge;
use crate::theme::Tone;
use ccr_checkin::record_manager::AccountDay;
use ccr_checkin::services::checkin_service::redact_provider_feedback;
use ccr_db::models::checkin::CheckinStatus;
use gpui_kit::component::{ActiveTheme, Icon, IconName};

const PAGE_SIZE: usize = 12;
const PREVIEW_SIZE: usize = 6;

#[derive(Default)]
pub(super) struct JobPanel {
    collapsed: bool,
    background: Option<JobAction>,
    page: usize,
    pub(super) preview: usize,
}

impl JobPanel {
    pub(super) fn select_report(&mut self, background: Option<JobAction>) {
        self.background = background;
        self.page = 0;
        self.collapsed = false;
    }
}

fn progress_label(report: &JobReport, c: &JobCounts, cx: &App) -> String {
    let progress = format!("{}/{}", c.completed, report.items.len());
    let stopping = if c.completed < report.items.len() && report.stopping() {
        text(cx, "Stopping · ", "正在停止 · ")
    } else {
        ""
    };
    if report.action == JobAction::Balance {
        return if is_chinese(cx) {
            format!(
                "{stopping}余额刷新 {progress} · 已更新 {} · 失败 {} · 30 秒内已刷新 {} · 未执行 {}",
                c.success, c.failed, c.recent, c.not_run
            )
        } else {
            format!(
                "{stopping}Balances {progress} · {} updated · {} failed · {} refreshed within 30 seconds · {} not run",
                c.success, c.failed, c.recent, c.not_run
            )
        };
    }
    if is_chinese(cx) {
        format!(
            "{stopping}签到 {progress} · 成功 {} · 已签到 {} · 停用 {} · 待确认 {} · 失败 {} · 未执行 {}",
            c.success, c.already, c.disabled, c.pending, c.failed, c.not_run
        )
    } else {
        format!(
            "{stopping}Check-ins {progress} · {} success · {} already checked in · {} disabled · {} to verify · {} failed · {} not run",
            c.success, c.already, c.disabled, c.pending, c.failed, c.not_run
        )
    }
}

fn balance_label(balance: BalanceRefresh, cx: &App) -> String {
    match balance {
        BalanceRefresh::Refreshing => text(cx, "Refreshing balance", "余额刷新中").into(),
        BalanceRefresh::Updated => text(cx, "Balance updated", "余额已更新").into(),
        BalanceRefresh::Recent => text(
            cx,
            "Balance refreshed within 30 seconds",
            "余额在 30 秒内已刷新",
        )
        .into(),
        BalanceRefresh::Stopped => {
            text(cx, "Balance not refreshed · stopped", "已停止，余额未刷新").into()
        }
        BalanceRefresh::Failed(error) => format!(
            "{} · {}",
            text(cx, "Balance refresh failed", "余额刷新失败"),
            operations::error(cx, error)
        ),
    }
}

impl CheckinView {
    pub(super) fn job_button(
        &self,
        key: &str,
        label: &'static str,
        action: JobAction,
        scope: JobScope,
        primary: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let blocked = self.busy
            || self.operation.busy
            || self.confirmation.is_some()
            || self.editor.is_some()
            || self
                .extended
                .as_ref()
                .is_some_and(|editor| editor.blocks_jobs())
            || !scope.can_start(action, self.rows());
        let source = key.to_owned();
        let button = Button::new(key.to_owned())
            .label(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                let Some(data) = this.data() else { return };
                let job = match AccountJob::prepare(data, action, scope.clone()) {
                    Ok(job) => job,
                    Err(error) => {
                        Arc::make_mut(&mut this.operation).result = Some(Err(error));
                        cx.notify();
                        return;
                    }
                };
                let scope_name = match scope {
                    JobScope::AllEnabled => text(cx, "All enabled accounts", "全部已启用账户"),
                    JobScope::Selected(_) => text(cx, "Selection only", "仅所选账户"),
                    JobScope::Single(_) | JobScope::Recover { .. } => {
                        text(cx, "This account only", "仅此账户")
                    }
                };
                let notice = format!(
                    "{label} · {scope_name} · {} {}",
                    job.targets.len(),
                    if job.targets.len() == 1 {
                        text(cx, "account", "个账户")
                    } else {
                        text(cx, "accounts", "个账户")
                    }
                );
                this.confirm_entry(Operation::Job(job), notice, &source, cx);
            }));
        let styled = if primary && !blocked {
            semantics::button(button.primary(), blocked, false, cx)
        } else {
            surface::outlined_button(button, blocked, false, cx)
        };
        self.origin_control(key, styled).into_any_element()
    }

    pub(super) fn header_job_actions(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        if self.rows().is_empty() {
            return None;
        }
        let n = self.rows().iter().filter(|row| row.enabled).count();
        let mut actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(theme::CONTROL_GAP))
            .child(self.job_button(
                "checkin-all",
                text(cx, "Check in all", "一键签到"),
                JobAction::Checkin,
                JobScope::AllEnabled,
                true,
                cx,
            ))
            .child(self.job_button(
                "checkin-refresh-balances",
                text(cx, "Refresh balances", "刷新余额"),
                JobAction::Balance,
                JobScope::AllEnabled,
                false,
                cx,
            ));
        if n == 0 {
            actions = actions.child(text(cx, "No enabled accounts", "没有已启用的账户"));
        } else if n > crate::runtime::checkin::MAX_JOB_TARGETS {
            let limit = text(
                cx,
                "Select up to 1,000 accounts",
                "每批最多选择 1000 个账户",
            );
            actions = actions.child(
                div()
                    .id("checkin-job-limit")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(limit)
                    .child(limit),
            );
        }
        Some(actions.into_any_element())
    }

    pub(super) fn selection_actions(&self, cx: &mut Context<Self>) -> Option<gpui_kit::AnyElement> {
        if self.checked_ids.is_empty() {
            return None;
        }
        use crate::runtime::checkin::AccountChange;
        let mut controls = Vec::new();
        for (id, label, action, source) in [
            (
                "checkin-selected-enable",
                text(cx, "Enable", "启用"),
                AccountChange::Enabled(true),
                "batch-enable",
            ),
            (
                "checkin-selected-disable",
                text(cx, "Disable", "停用"),
                AccountChange::Enabled(false),
                "batch-disable",
            ),
            (
                "checkin-batch-delete",
                text(cx, "Delete selected", "删除所选"),
                AccountChange::Delete,
                "batch-delete",
            ),
        ] {
            let button =
                Button::new(id)
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.confirm_change(action, this.checked_ids.clone(), source, cx)
                    }));
            controls.push(self.origin_control(
                source,
                semantics::ghost_button(
                    button,
                    self.operation.busy
                        || self.checked_ids.len() > crate::runtime::checkin::MAX_JOB_TARGETS,
                    false,
                    cx,
                ),
            ));
        }
        let scope = JobScope::Selected(self.checked_ids.clone());
        let selected = self
            .rows()
            .iter()
            .filter(|r| self.checked_ids.contains(&r.id));
        let enabled = selected.clone().filter(|r| r.enabled).count();
        let hidden = selected.filter(|r| !self.matches_account(r)).count();
        let counts = format!(
            "{} {} · {} {enabled} · {} {hidden}",
            self.checked_ids.len(),
            text(cx, "selected", "项已选"),
            text(cx, "Balance targets", "余额目标"),
            text(cx, "Hidden", "已隐藏")
        );
        let balance_enabled = scope.can_start(JobAction::Balance, self.rows());
        let hint = if self.checked_ids.len() > crate::runtime::checkin::MAX_JOB_TARGETS {
            Some(text(
                cx,
                "Each batch accepts up to 1,000 target accounts. Balance refresh counts enabled accounts only.",
                "每批最多处理 1000 个目标账户。刷新余额仅计入启用账户。",
            ))
        } else if !balance_enabled {
            Some(text(
                cx,
                "No enabled accounts selected for balance refresh",
                "所选账户中没有可刷新余额的启用账户",
            ))
        } else {
            None
        };
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(theme::CONTROL_GAP))
                .child(
                    div()
                        .id("checkin-selection-count")
                        .test_support()
                        .role(gpui_kit::Role::Status)
                        .aria_label(counts.clone())
                        .child(counts),
                )
                .child(self.job_button(
                    "checkin-selected-run",
                    text(cx, "Check in selected", "签到所选"),
                    JobAction::Checkin,
                    scope.clone(),
                    false,
                    cx,
                ))
                .child(self.job_button(
                    "checkin-selected-balances",
                    text(cx, "Refresh selected balances", "刷新所选余额"),
                    JobAction::Balance,
                    scope,
                    false,
                    cx,
                ))
                .children(hint.map(|message| {
                    div()
                        .id("checkin-selection-hint")
                        .test_support()
                        .role(gpui_kit::Role::Status)
                        .aria_label(message)
                        .child(message)
                }))
                .children(controls)
                .child(self.schedule_action("schedule-batch", self.checked_ids.clone(), None, cx))
                .child(semantics::ghost_button(
                    Button::new("checkin-unselect")
                        .label(text(cx, "Clear selection", "取消选择"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.checked_ids.clear();
                            cx.notify();
                        })),
                    self.operation.busy,
                    false,
                    cx,
                ))
                .into_any_element(),
        )
    }

    pub(super) fn row_job_actions(
        &self,
        row: &CheckinAccountRow,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let scope = JobScope::Single(row.id.clone());
        let id = row.id.clone();
        let key = account_control_id(&row.id);
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(
                self.origin_control(
                    &format!("more-{key}"),
                    semantics::ghost_button(
                        Button::new(format!("checkin-more-{key}"))
                            .label(text(cx, "More", "更多"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_account_detail(
                                    &id,
                                    &format!("more-{}", account_control_id(&id)),
                                    cx,
                                )
                            })),
                        false,
                        false,
                        cx,
                    ),
                ),
            )
            .child(self.job_button(
                &format!("checkin-run-{key}"),
                if row.today == ccr_checkin::record_manager::AccountDay::PendingConfirmation {
                    text(cx, "Verify status", "核实状态")
                } else {
                    text(cx, "Check in", "签到")
                },
                JobAction::Checkin,
                scope.clone(),
                false,
                cx,
            ))
            .child(self.job_button(
                &format!("checkin-refresh-{key}"),
                text(cx, "Balance", "刷新余额"),
                JobAction::Balance,
                scope,
                false,
                cx,
            ))
            .into_any_element()
    }

    pub(super) fn preview_targets(
        &self,
        job: &AccountJob,
        cx: &mut Context<Self>,
    ) -> (String, Option<gpui_kit::AnyElement>) {
        let pages = job.targets.len().div_ceil(PREVIEW_SIZE);
        let page = self.job_panel.preview.min(pages.saturating_sub(1));
        let names = job
            .targets
            .iter()
            .skip(page * PREVIEW_SIZE)
            .take(PREVIEW_SIZE)
            .map(|target| {
                let site = target
                    .provider_revision
                    .as_ref()
                    .and_then(|site| site.origin.as_deref())
                    .unwrap_or_else(|| text(cx, "Check address", "核对地址"));
                let id = redact_provider_feedback(&target.id);
                format!("{} · {} ({id}) · {site}", target.name, target.provider)
            })
            .collect::<Vec<_>>()
            .join("\n");
        (names, self.job_pages(page, pages, true, cx))
    }

    fn job_pages(
        &self,
        page: usize,
        pages: usize,
        preview: bool,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        if pages <= 1 {
            return None;
        }
        let mut controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(theme::CONTROL_GAP))
            .child(format!("{} / {pages}", page + 1));
        for (id, label, destination) in [
            ("checkin-job-first", text(cx, "First page", "首页"), 0),
            (
                "checkin-job-prev",
                text(cx, "Previous page", "上一页"),
                page.saturating_sub(1),
            ),
            (
                "checkin-job-next",
                text(cx, "Next page", "下一页"),
                (page + 1).min(pages - 1),
            ),
            ("checkin-job-last", text(cx, "Last page", "末页"), pages - 1),
        ] {
            controls = controls.child(semantics::ghost_button(
                Button::new(id)
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if preview {
                            this.job_panel.preview = destination;
                        } else {
                            this.job_panel.page = destination;
                        }
                        cx.notify();
                    })),
                destination == page,
                false,
                cx,
            ));
        }
        Some(controls.into_any_element())
    }

    fn report_tabs(
        &self,
        selected: Option<JobAction>,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::Div> {
        let options = [
            ("job-report-manual", text(cx, "Manual", "手动任务"), None),
            (
                "job-report-checkin",
                text(cx, "Scheduled check-in", "定时签到"),
                Some(JobAction::Checkin),
            ),
            (
                "job-report-background",
                text(cx, "Balance sampling", "余额采样"),
                Some(JobAction::Balance),
            ),
        ];
        let available = options
            .into_iter()
            .filter(|(_, _, source)| self.operation.report(*source).is_some());
        if available.clone().count() < 2 {
            return None;
        }
        let mut tabs = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(theme::CONTROL_GAP));
        for (id, label, background) in available {
            tabs = tabs.child(semantics::tab(
                Button::new(id).ghost().label(label).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.job_panel.select_report(background);
                        cx.notify();
                    },
                )),
                selected == background,
                false,
                cx,
            ));
        }
        Some(tabs)
    }

    pub(super) fn job_report(&self, cx: &mut Context<Self>) -> Option<gpui_kit::AnyElement> {
        let selected = if self.operation.report(self.job_panel.background).is_some() {
            self.job_panel.background
        } else {
            self.operation.background_job.as_ref().map(|r| r.action)
        };
        let report = self.operation.report(selected)?;
        let counts = report.counts();
        let progress = progress_label(report, &counts, cx);
        let running = self.operation.busy && counts.completed < report.items.len();
        let icon = if counts.failed + counts.pending > 0 {
            IconName::TriangleAlert
        } else if running || counts.not_run + counts.disabled + counts.recent > 0 {
            IconName::Info
        } else {
            IconName::Check
        };
        let mut chips = div().flex().flex_wrap().items_center().gap(px(6.));
        if report.action == JobAction::Balance {
            for (key, n, en, zh, tone) in [
                ("ok", counts.success, "updated", "已更新", Tone::Success),
                ("fail", counts.failed, "failed", "失败", Tone::Danger),
                ("recent", counts.recent, "recent", "近期已刷", Tone::Info),
            ] {
                if n > 0 {
                    chips = chips.child(badge::tag(
                        SharedString::from(format!("checkin-job-chip-{key}")),
                        format!("{n} {}", text(cx, en, zh)),
                        tone,
                        cx,
                    ));
                }
            }
        } else {
            for (key, n, en, zh, tone) in [
                ("ok", counts.success, "success", "成功", Tone::Success),
                ("already", counts.already, "already", "已签到", Tone::Info),
                (
                    "pending",
                    counts.pending,
                    "to verify",
                    "待确认",
                    Tone::Warning,
                ),
                ("fail", counts.failed, "failed", "失败", Tone::Danger),
                (
                    "skip",
                    counts.disabled + counts.not_run,
                    "skipped",
                    "跳过",
                    Tone::Neutral,
                ),
            ] {
                if n > 0 {
                    chips = chips.child(badge::tag(
                        SharedString::from(format!("checkin-job-chip-{key}")),
                        format!("{n} {}", text(cx, en, zh)),
                        tone,
                        cx,
                    ));
                }
            }
        }
        let mut header_actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(theme::CONTROL_GAP))
            .child(
                self.origin_control(
                    "job-toggle",
                    surface::outlined_button(
                        Button::new("checkin-job-toggle")
                            .label(if self.job_panel.collapsed {
                                text(cx, "Show results", "展开任务")
                            } else {
                                text(cx, "Collapse", "收起任务")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.job_panel.collapsed = !this.job_panel.collapsed;
                                cx.notify();
                            })),
                        false,
                        false,
                        cx,
                    ),
                ),
            );
        if running && !report.stopping() {
            let active = Arc::clone(report);
            header_actions = header_actions.child(surface::outlined_button(
                Button::new("checkin-job-stop")
                    .label(text(cx, "Stop remaining", "停止后续任务"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        active.stop();
                        if active.scheduled {
                            this.services.pause_checkins(true);
                        }
                        this.focus_control("job-toggle");
                        cx.notify();
                    })),
                false,
                false,
                cx,
            ));
        }
        let header_tone = if counts.failed > 0 {
            Tone::Danger
        } else if counts.pending > 0 {
            Tone::Warning
        } else if running {
            Tone::Info
        } else if counts.success + counts.already > 0 {
            Tone::Success
        } else {
            Tone::Neutral
        };
        let progress_count = format!("{}/{}", counts.completed, report.items.len());
        let stopping = if running && report.stopping() {
            text(cx, "Stopping · ", "正在停止 · ")
        } else {
            ""
        };
        let action_title = if report.action == JobAction::Balance {
            text(cx, "Balances", "余额刷新")
        } else {
            text(cx, "Check-ins", "签到")
        };
        let short_progress = format!("{stopping}{action_title} {progress_count}");
        let header = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(theme::CONTROL_GAP))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(theme::CONTROL_GAP))
                    .child(
                        Icon::new(icon)
                            .size(px(16.))
                            .text_color(theme::tone_colors(header_tone, cx.theme().mode).ink),
                    )
                    .child(
                        div()
                            .id("checkin-job-progress")
                            .test_support()
                            .role(gpui_kit::Role::Status)
                            .aria_label(progress.clone())
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(short_progress),
                    )
                    .child(chips),
            )
            .child(header_actions);
        let mut list = surface::surface_card(cx)
            .id("checkin-job-results")
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(progress)
            .px(px(10.))
            .py(px(6.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .children(self.report_tabs(selected, cx))
            .child(header);
        if self.job_panel.collapsed {
            return Some(list.into_any_element());
        }
        let pages = report.items.len().div_ceil(PAGE_SIZE);
        let page = self.job_panel.page.min(pages.saturating_sub(1));
        list = list.children(self.job_pages(page, pages, false, cx));
        for (index, item) in report
            .items
            .iter()
            .enumerate()
            .skip(page * PAGE_SIZE)
            .take(PAGE_SIZE)
        {
            list = list.child(self.job_receipt(index, item, cx));
        }
        Some(list.into_any_element())
    }

    fn job_receipt(
        &self,
        index: usize,
        item: &JobItem,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let target = &item.target;
        let display_id = redact_provider_feedback(&target.id);
        let line = receipt_label(item, &display_id, cx);
        let icon = if matches!(item.balance, Some(BalanceRefresh::Failed(_))) {
            IconName::TriangleAlert
        } else {
            item.checkin_outcome()
                .map(status::icon)
                .unwrap_or(match item.status {
                    JobStatus::Failed => IconName::TriangleAlert,
                    JobStatus::Updated => IconName::Check,
                    _ => IconName::Info,
                })
        };
        // 历史 ID 可能含凭据，节点标识也不能暴露原文。用批次内的固定位置区分同名项。
        let control_id = |prefix: &str| {
            if display_id == target.id {
                format!("{prefix}-{}", target.id)
            } else {
                format!("masked-{prefix}-{index}")
            }
        };
        let tone = if matches!(item.balance, Some(BalanceRefresh::Failed(_))) {
            Tone::Warning
        } else {
            item.checkin_outcome()
                .map(status::tone)
                .unwrap_or(match item.status {
                    JobStatus::Failed => Tone::Danger,
                    JobStatus::Updated => Tone::Success,
                    JobStatus::Queued
                    | JobStatus::Checking
                    | JobStatus::Submitted
                    | JobStatus::Recent => Tone::Info,
                    JobStatus::NotRun | JobStatus::Checked(_) => Tone::Neutral,
                })
        };
        let colors = theme::tone_colors(tone, cx.theme().mode);
        let status_text = receipt_status_label(item, cx);
        let prefix = format!("{status_text} · ");
        let visible_line = line.strip_prefix(&prefix).unwrap_or(&line).to_owned();
        let mut row = div()
            .id(control_id("checkin-result"))
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(line)
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(theme::CONTROL_GAP))
            .px(px(8.))
            .py(px(4.))
            .rounded(px(theme::INPUT_RADIUS))
            .border_1()
            .border_color(colors.edge)
            .bg(colors.fill)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(badge::icon_tag(
                        SharedString::from(format!("checkin-result-tag-{index}")),
                        icon,
                        status_text,
                        tone,
                        cx,
                    ))
                    .child(div().min_w_0().flex_1().child(visible_line)),
            );
        if !self.operation.busy
            && let Some(account) = self.rows().iter().find(|r| {
                r.id == target.id
                    && (r.version.identity == target.identity
                        || (item.recovery.is_some()
                            && item.recovery == r.recovery
                            && self.operation.repaired(r, Some(&target.identity)).is_some()))
            })
        {
            let edit = account.version.identity == target.identity
                && (crate::runtime::checkin::credential_error_code(item.error_code.as_deref())
                    || matches!(
                        item.balance,
                        Some(BalanceRefresh::Failed(OperationError::Credentials))
                    ));
            let (prefix, label) = if edit {
                ("result-edit", text(cx, "Edit credentials", "编辑凭据"))
            } else {
                ("result-account", text(cx, "Account details", "账户详情"))
            };
            let id = target.id.clone();
            let identity = account.version.identity.clone();
            let selected = item.recovery.clone();
            let controls = navigation::RepairControls {
                retry: format!("result-retry-{}", account_control_id(&id)),
                fallback: control_id("checkin-result"),
            };
            let source = control_id(prefix);
            let control = source.clone();
            let action = Button::new(control.clone())
                .label(label)
                .accessibility_label(format!("{label} · {} · {}", target.name, target.provider))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this
                        .rows()
                        .iter()
                        .any(|r| r.id == id && r.version.identity == identity)
                    {
                        if edit {
                            this.open_credential_repair(
                                &id,
                                &control,
                                selected.as_ref(),
                                controls.clone(),
                                window,
                                cx,
                            );
                        } else {
                            this.open_account_detail(&id, &control, cx);
                        }
                    }
                }));
            let mut row_actions =
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(theme::CONTROL_GAP))
                    .child(self.origin_control(
                        &source,
                        surface::outlined_button(action, false, false, cx),
                    ));
            if item.recovery.is_some() && item.recovery == account.recovery {
                row_actions = row_actions.children(self.recovery_action(
                    account,
                    "result",
                    &account_control_id(&account.id),
                    cx,
                ));
            }
            row = row.child(row_actions);
        } else if !self.operation.busy
            && let Some(focus) = self.receipt_focus(&control_id("checkin-result"))
        {
            return self
                .origin_control(
                    &control_id("checkin-result"),
                    row.track_focus(focus).tab_stop(true),
                )
                .into_any_element();
        }
        row.into_any_element()
    }
}

fn receipt_status_label(item: &JobItem, cx: &App) -> &'static str {
    let code = item.error_code.as_deref().or(item.skip_reason.as_deref());
    let day = item.checkin_outcome();
    match item.status {
        JobStatus::Queued => text(cx, "Queued", "排队中"),
        JobStatus::Checking => text(cx, "Checking", "核对中"),
        JobStatus::Submitted => text(cx, "Submitted · awaiting result", "已提交 · 等待结果"),
        JobStatus::NotRun => text(cx, "Not run", "未执行"),
        JobStatus::Checked(CheckinStatus::Success) => text(cx, "Success", "成功"),
        JobStatus::Checked(CheckinStatus::AlreadyCheckedIn) => {
            text(cx, "Already checked in", "已签到")
        }
        JobStatus::Checked(CheckinStatus::Skipped) if code == Some("stopped") => {
            text(cx, "Not run", "未执行")
        }
        JobStatus::Checked(CheckinStatus::Skipped) => {
            status::label(day.unwrap_or(AccountDay::Skipped), cx)
        }
        JobStatus::Failed | JobStatus::Checked(CheckinStatus::Failed) => day
            .map(|day| status::label(day, cx))
            .unwrap_or(text(cx, "Failed", "失败")),
        JobStatus::Updated => text(cx, "Updated", "已更新"),
        JobStatus::Recent => text(
            cx,
            "Skipped · refreshed within 30 seconds",
            "跳过 · 30 秒内已刷新",
        ),
    }
}

fn receipt_label(item: &JobItem, display_id: &str, cx: &App) -> String {
    let code = item.error_code.as_deref().or(item.skip_reason.as_deref());
    let status = receipt_status_label(item, cx);
    let mut line = format!(
        "{status} · {} · {} ({display_id})",
        item.target.name, item.target.provider
    );
    for detail in [
        item.reward.as_deref(),
        status::advice(code, cx),
        code,
        // 跨日保留原回执时，只展示与业务日无关的已签状态。
        item.message
            .as_deref()
            .filter(|_| item.status != JobStatus::Checked(CheckinStatus::AlreadyCheckedIn)),
        item.admission_error
            .or_else(|| {
                (item.error_code.as_deref() == Some("crypto_error"))
                    .then_some(OperationError::CryptoKeyUnavailable)
            })
            .map(|error| operations::error(cx, error)),
    ]
    .into_iter()
    .flatten()
    {
        line.push_str(" · ");
        line.push_str(detail);
    }
    if let Some(balance) = item.balance {
        line.push_str(" · ");
        line.push_str(&balance_label(balance, cx));
    }
    if (matches!(
        item.status,
        JobStatus::Failed | JobStatus::Checked(CheckinStatus::Failed)
    ) && item.error_code.is_none())
        || (item.status == JobStatus::Checked(CheckinStatus::Skipped) && item.skip_reason.is_none())
    {
        line.push_str(text(cx, " · provider detail unknown", " · 提供商明细未知"));
    }
    line
}
