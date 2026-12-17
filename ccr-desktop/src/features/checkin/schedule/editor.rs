//! Explicit edits and previews share one validated draft. A batch never retargets itself.
use super::*;
use crate::runtime::checkin::Operation;
use ccr_checkin::schedule::{Edit, Invalid, Schedule};
use gpui_kit::component::input::Input;
use std::collections::BTreeSet;

#[derive(PartialEq, Clone, Copy)]
enum Mode {
    Inherit,
    Off,
    Custom,
}

struct Fields {
    start: Entity<InputState>,
    end: Entity<InputState>,
    retry_minutes: Entity<InputState>,
    parallel: Entity<InputState>,
    per_site: Entity<InputState>,
}

pub(in crate::features::checkin) struct Draft {
    base: Arc<Preview>,
    targets: Option<BTreeSet<String>>,
    mode: Option<Mode>,
    enabled: bool,
    catch_up: bool,
    refresh: bool,
    fields: Fields,
    _changes: Vec<Subscription>,
    review: Option<Edit>,
    preview: Option<Preview>,
    error: Option<&'static str>,
    submitted: bool,
}

fn minute(input: &str) -> Result<u16, Invalid> {
    let (hour, minute) = input.split_once(':').ok_or(Invalid::Window)?;
    if hour.len() != 2
        || minute.len() != 2
        || !hour
            .bytes()
            .chain(minute.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return Err(Invalid::Window);
    }
    let h = hour.parse::<u16>().map_err(|_| Invalid::Window)?;
    let m = minute.parse::<u16>().map_err(|_| Invalid::Window)?;
    if m >= 60 || h > 24 {
        return Err(Invalid::Window);
    }
    Ok(h * 60 + m)
}

fn invalid(cx: &App, why: Invalid) -> &'static str {
    match why {
        Invalid::Window => text(
            cx,
            "Use HH:MM. Start must precede end on the same day (00:00 to 24:00).",
            "请按 HH:MM 填写，当天开始须早于结束（00:00 至 24:00）。",
        ),
        Invalid::Concurrency => text(
            cx,
            "Use 1–16 total and at least 1 per site, up to the total.",
            "总并发须为 1–16，同站至少为 1，且不能超过总并发。",
        ),
        Invalid::Retry => text(
            cx,
            "Use up to two increasing delays of 1–1439 minutes, separated by a comma. Leave blank for none.",
            "重试间隔须为 1–1439 分钟，最多两次，按递增顺序用逗号分隔。留空不重试。",
        ),
    }
}

impl Draft {
    fn changed(&mut self) {
        self.review = None;
        self.preview = None;
        self.error = None;
        self.submitted = false;
    }

    pub(in crate::features::checkin) fn refresh_preview(&mut self, current: &Preview) {
        self.preview = self
            .review
            .as_ref()
            .filter(|_| current.book == self.base.book)
            .and_then(|edit| current.edited(edit).ok());
    }

    fn policy(&self, cx: &App) -> Result<Policy, Invalid> {
        let retries = self.fields.retry_minutes.read(cx).value();
        let retry_minutes = if retries.trim().is_empty() {
            vec![]
        } else {
            retries
                .split([',', '，'])
                .map(|value| value.trim().parse::<u16>().map_err(|_| Invalid::Retry))
                .collect::<Result<_, _>>()?
        };
        let policy = Policy {
            start: minute(self.fields.start.read(cx).value().trim())?,
            end: minute(self.fields.end.read(cx).value().trim())?,
            catch_up: self.catch_up,
            refresh_balance: self.refresh,
            retry_minutes,
        };
        policy.validate()?;
        Ok(policy)
    }

    fn edit(&self, cx: &App) -> Result<Edit, &'static str> {
        let policy = || self.policy(cx).map_err(|e| invalid(cx, e));
        if let Some(ids) = &self.targets {
            let rule = match self.mode {
                Some(Mode::Inherit) => Rule::Inherit,
                Some(Mode::Off) => Rule::Off,
                Some(Mode::Custom) => Rule::Custom(policy()?),
                None => {
                    return Err(text(
                        cx,
                        "Choose a policy for the selected accounts.",
                        "请先为所选账户选择策略。",
                    ));
                }
            };
            return Ok(Edit::Accounts(ids.clone(), rule));
        }
        let limit = |field: &Entity<InputState>| {
            field
                .read(cx)
                .value()
                .trim()
                .parse::<u8>()
                .map_err(|_| invalid(cx, Invalid::Concurrency))
        };
        let plan = Schedule {
            enabled: self.enabled,
            parallel: limit(&self.fields.parallel)?,
            per_site: limit(&self.fields.per_site)?,
            policy: policy()?,
        };
        plan.validate().map_err(|e| invalid(cx, e))?;
        Ok(Edit::Global(plan))
    }
}

impl CheckinView {
    pub(super) fn edit_schedule(
        &mut self,
        source: &str,
        targets: Option<BTreeSet<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(base) = self.current_preview() else {
            return;
        };
        let global = base.book.global();
        let mut mode = None;
        let mut policy = global.policy.clone();
        if let Some(ids) = &targets
            && ids.len() == 1
            && let Some(id) = ids.first()
        {
            mode = Some(match base.book.rule(id) {
                Rule::Inherit => Mode::Inherit,
                Rule::Off => Mode::Off,
                Rule::Custom(p) => {
                    policy = p;
                    Mode::Custom
                }
            });
        }
        let mut changes = Vec::new();
        let mut field = |value: String| {
            let input = cx.new(|cx| InputState::new(window, cx));
            input.update(cx, |s, cx| s.set_value(value, window, cx));
            changes.push(cx.subscribe(&input, |this, _, event, cx| {
                if matches!(event, InputEvent::Change)
                    && let Some(draft) = &mut this.schedule_draft
                {
                    draft.changed();
                    cx.notify();
                }
            }));
            input
        };
        let fields = Fields {
            start: field(time(policy.start)),
            end: field(time(policy.end)),
            retry_minutes: field(
                policy
                    .retry_minutes
                    .iter()
                    .map(u16::to_string)
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
            parallel: field(global.parallel.to_string()),
            per_site: field(global.per_site.to_string()),
        };
        self.remember_editor_source(source);
        self.focus_control(if targets.is_some() {
            "schedule-inherit"
        } else {
            "schedule-enabled"
        });
        self.scroll.set_offset(Default::default());
        self.schedule_draft = Some(Draft {
            enabled: global.enabled,
            catch_up: policy.catch_up,
            refresh: policy.refresh_balance,
            base,
            targets,
            mode,
            fields,
            _changes: changes,
            review: None,
            preview: None,
            error: None,
            submitted: false,
        });
        cx.notify();
    }

    pub(in crate::features::checkin) fn schedule_action(
        &self,
        id: impl Into<String>,
        ids: BTreeSet<String>,
        target: Option<&CheckinAccountRow>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = id.into();
        let source = id.clone();
        let label = text(cx, "Auto check-in policy", "自动签到策略");
        let accessible = target.map_or_else(
            || label.to_owned(),
            |row| format!("{label} · {}", identity(row, cx)),
        );
        let disabled = self.operation.busy
            || self.current_preview().is_none()
            || ids.len() > crate::runtime::checkin::MAX_JOB_TARGETS;
        self.origin_control(
            &id,
            semantics::ghost_button(
                Button::new(id.clone())
                    .label(label)
                    .accessibility_label(accessible)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.edit_schedule(&source, Some(ids.clone()), w, cx)
                    })),
                disabled,
                false,
                cx,
            ),
        )
        .into_any_element()
    }

    pub(in crate::features::checkin) fn schedule_detail(
        &self,
        row: &CheckinAccountRow,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut panel = div().flex().flex_col().gap(px(theme::CONTROL_GAP));
        if let Some(plan) = self.current_preview() {
            let rule = plan.book.rule(&row.id);
            let values = match &rule {
                Rule::Custom(policy) => policy_text(cx, policy),
                Rule::Inherit => policy_text(cx, &plan.book.global().policy),
                Rule::Off => String::new(),
            };
            let state = format!(
                "{} · {} · {} {values}",
                text(cx, "Auto check-in", "自动签到"),
                if plan.book.global().enabled {
                    text(cx, "Global on", "全局开启")
                } else {
                    text(cx, "Global off", "全局关闭")
                },
                rule_label(cx, &rule)
            );
            panel = panel.child(readable(
                cx,
                None,
                "schedule-detail-status".into(),
                IconName::Info,
                state,
            ));
        } else {
            panel = panel.child(operations::warning(
                "schedule-detail-error",
                text(
                    cx,
                    "Cannot read the automatic policy.",
                    "自动签到策略读取失败。",
                ),
            ));
        }
        panel.child(self.schedule_action("schedule-detail", [row.id.clone()].into(), Some(row), cx))
    }

    fn apply_schedule(&mut self, save: bool, cx: &mut Context<Self>) {
        let Some(plan) = self.current_preview() else {
            return;
        };
        let Some(draft) = self.schedule_draft.as_mut() else {
            return;
        };
        if plan.book != draft.base.book || self.operation.busy {
            return;
        }
        match draft.edit(cx) {
            Ok(edit) if save => {
                if self.start(Operation::Schedule(plan, edit), cx)
                    && let Some(draft) = &mut self.schedule_draft
                {
                    draft.changed();
                    draft.submitted = true;
                }
            }
            Ok(edit) => {
                // 编辑期间可能跨日或被其他客户端完成签到。预览时只重读本机快照。
                draft.changed();
                draft.review = Some(edit);
                self.refresh(cx);
            }
            Err(error) => {
                draft.changed();
                draft.error = Some(error);
            }
        }
        cx.notify();
    }

    pub(in crate::features::checkin) fn schedule_editor(
        &self,
        draft: &Draft,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let locked = self.operation.busy;
        let stale = self
            .current_preview()
            .is_none_or(|plan| plan.book != draft.base.book);
        let disabled = locked || stale;
        let mut panel = surface(cx).id("schedule-editor").on_key_down(cx.listener(
            |this, event: &gpui_kit::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && !this.operation.foreground_busy() {
                    this.close_editor();
                    cx.stop_propagation();
                    cx.notify();
                }
            },
        ));
        if let Some(ids) = &draft.targets {
            let mut modes = div().flex().flex_wrap().gap(px(theme::CONTROL_GAP));
            for (id, label, mode) in [
                (
                    "schedule-inherit",
                    text(cx, "Inherit", "继承全局"),
                    Mode::Inherit,
                ),
                (
                    "schedule-off",
                    text(cx, "Account off", "账户关闭"),
                    Mode::Off,
                ),
                (
                    "schedule-custom",
                    text(cx, "Override", "单独设置"),
                    Mode::Custom,
                ),
            ] {
                modes = modes.child(self.origin_control(
                    id,
                    badge::filter_chip(
                        Button::new(id).label(label).on_click(cx.listener(
                            move |this, _, _, cx| {
                                if let Some(d) = &mut this.schedule_draft {
                                    d.mode = Some(mode);
                                    d.changed();
                                    cx.notify();
                                }
                            },
                        )),
                        draft.mode == Some(mode),
                        disabled,
                        cx,
                    ),
                ));
            }
            panel = panel.child(modes);
            if !stale {
                let targets = self
                    .rows()
                    .iter()
                    .filter(|row| ids.contains(&row.id))
                    .map(|a| identity(a, cx))
                    .collect::<Vec<_>>()
                    .join(" · ");
                panel = panel.child(readable(
                    cx,
                    None,
                    "schedule-targets".into(),
                    IconName::Info,
                    format!(
                        "{} {} · {targets}",
                        ids.len(),
                        text(cx, "selected", "项已选")
                    ),
                ));
            }
        }
        let global = draft.targets.is_none();
        let policy = global || draft.mode == Some(Mode::Custom);
        let mut toggles = div().flex().flex_wrap().gap(px(theme::CONTROL_GAP));
        for (id, label, active, shown) in [
            (
                "schedule-enabled",
                text(cx, "Auto check-in", "自动签到"),
                draft.enabled,
                global,
            ),
            (
                "schedule-catch",
                text(cx, "Catch up today", "启动补当日遗漏"),
                draft.catch_up,
                policy,
            ),
            (
                "schedule-refresh",
                text(cx, "Refresh balance after check-in", "签到后刷新余额"),
                draft.refresh,
                policy,
            ),
        ] {
            if !shown {
                continue;
            }
            toggles = toggles.child(
                self.origin_control(
                    id,
                    badge::filter_chip(
                        Button::new(id)
                            .label(format!("{label} · {}", flag(cx, active)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(d) = &mut this.schedule_draft {
                                    match id {
                                        "schedule-enabled" => d.enabled = !d.enabled,
                                        "schedule-catch" => d.catch_up = !d.catch_up,
                                        _ => d.refresh = !d.refresh,
                                    }
                                    d.changed();
                                    cx.notify();
                                }
                            })),
                        active,
                        disabled,
                        cx,
                    ),
                ),
            );
        }
        panel = panel.child(toggles);
        if policy {
            let mut fields = div().flex().flex_wrap().gap(px(theme::CONTROL_GAP));
            let inputs = &draft.fields;
            for (id, label, input, shown) in [
                (
                    "schedule-start",
                    text(cx, "Daily start (HH:MM)", "每日开始（HH:MM）"),
                    &inputs.start,
                    true,
                ),
                (
                    "schedule-end",
                    text(cx, "End, exclusive (HH:MM)", "结束，不含（HH:MM）"),
                    &inputs.end,
                    true,
                ),
                (
                    "schedule-retry",
                    text(
                        cx,
                        "Retry minutes (blank for none)",
                        "重试间隔（分钟，留空不重试）",
                    ),
                    &inputs.retry_minutes,
                    true,
                ),
                (
                    "schedule-parallel",
                    text(cx, "Total concurrency", "总并发"),
                    &inputs.parallel,
                    global,
                ),
                (
                    "schedule-site",
                    text(cx, "Per site", "同站并发"),
                    &inputs.per_site,
                    global,
                ),
            ] {
                if !shown {
                    continue;
                }
                fields = fields.child(
                    div()
                        .flex()
                        .flex_col()
                        .w(theme::text_size(216.))
                        .gap(px(4.))
                        .child(label)
                        .child(
                            Input::new(input)
                                .id(id)
                                .aria_label(label)
                                .disabled(disabled),
                        ),
                );
            }
            panel = panel.child(fields);
        }
        if matches!(self.snapshot, Some(CheckinSnapshot::NoDatabase)) {
            panel = panel.child(text(
                cx,
                "Saving creates the local database.",
                "保存将创建本机数据库。",
            ));
        }
        if stale && !self.busy {
            panel = panel.child(operations::warning(
                "schedule-changed",
                text(
                    cx,
                    "Review the targets again. Cancel and reopen the policy.",
                    "策略或账户已变化或不可用。请取消，再次核对操作对象。",
                ),
            ));
        } else if let Some(error) = draft.error {
            panel = panel.child(operations::warning("schedule-invalid", error));
        } else if draft.submitted
            && let Some(Err(err)) = self.operation.result
        {
            panel = panel.child(operations::warning(
                "schedule-save-error",
                operations::error(cx, err),
            ));
        }
        panel = panel.child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(theme::CONTROL_GAP))
                .child(semantics::ghost_button(
                    Button::new("schedule-preview")
                        .label(text(cx, "Preview", "预览计划"))
                        .on_click(cx.listener(|this, _, _, cx| this.apply_schedule(false, cx))),
                    disabled,
                    false,
                    cx,
                ))
                .child(semantics::button(
                    Button::new("schedule-save")
                        .primary()
                        .label(text(cx, "Save policy", "保存策略"))
                        .on_click(cx.listener(|this, _, _, cx| this.apply_schedule(true, cx))),
                    disabled,
                    locked,
                    cx,
                ))
                .child(semantics::ghost_button(
                    Button::new("schedule-cancel")
                        .label(text(cx, "Cancel", "取消"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.close_editor();
                            cx.notify();
                        })),
                    self.operation.foreground_busy(),
                    false,
                    cx,
                )),
        );
        let mut result = div()
            .flex()
            .flex_col()
            .gap(px(theme::SECTION_GAP))
            .child(panel);
        if !stale && let Some(preview) = &draft.preview {
            result = result.child(self.show_plan(preview, window, cx));
        }
        result
    }
}
