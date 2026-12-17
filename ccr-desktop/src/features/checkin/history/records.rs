use super::*;
use crate::runtime::checkin::{
    AttemptStatus, HistoryRecord, RECORDS_PER_PAGE, RecordProvider, RecordTarget,
};
use crate::shell::badge;
use gpui_kit::component::{ActiveTheme, Icon, IconName};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Pick {
    Account,
    Provider,
}

enum Choice {
    Account(RecordTarget),
    Provider(RecordProvider),
}

fn indexed(index: usize, name: &str) -> String {
    format!(
        "#{} · {}",
        index + 1,
        ccr_checkin::services::checkin_service::redact_provider_feedback(name)
    )
}

impl CheckinView {
    pub(in crate::features::checkin) fn records_panel(
        &self,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let mut panel = div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(px(theme::CONTROL_GAP));
        if matches!(self.snapshot, Some(CheckinSnapshot::NoDatabase)) {
            return panel
                .child(note(
                    "checkin-records-empty",
                    text(
                        cx,
                        "No local database or check-in records.",
                        "尚无本机数据库和签到记录。",
                    ),
                ))
                .into_any_element();
        }
        let filter = &self.history.filter;
        let mut status = div().flex().flex_wrap().items_center().gap(px(4.));
        for (id, value, en, zh) in [
            ("all", None, "All statuses", "全部状态"),
            ("success", Some(AttemptStatus::Success), "Succeeded", "成功"),
            (
                "already",
                Some(AttemptStatus::AlreadyCheckedIn),
                "Already checked in",
                "已签到",
            ),
            ("failed", Some(AttemptStatus::Failed), "Failed", "失败"),
            ("skipped", Some(AttemptStatus::Skipped), "Skipped", "跳过"),
            (
                "unknown",
                Some(AttemptStatus::Unconfirmed),
                "Unconfirmed",
                "待确认",
            ),
        ] {
            status = status.child(badge::filter_chip(
                Button::new(format!("checkin-filter-{id}"))
                    .label(text(cx, en, zh))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.history.filter.status = value;
                        this.history.filter.page = 1;
                        cx.notify();
                    })),
                filter.status == value,
                false,
                cx,
            ));
        }
        let keyword = record_search_hint(cx);
        let mut tools = div().flex().flex_wrap().items_center().gap(px(8.)).child(
            div().w(px(232.)).child(
                Input::new(&self.history.keyword)
                    .id("checkin-record-keyword")
                    .aria_label(keyword),
            ),
        );
        for (kind, id, en, zh) in [
            (Pick::Provider, "provider", "All providers", "全部提供商"),
            (Pick::Account, "account", "All accounts", "全部账户"),
        ] {
            let name = match kind {
                Pick::Account => filter.account.as_ref().and_then(|account| {
                    self.rows()
                        .iter()
                        .enumerate()
                        .find(|(_, r)| {
                            r.id == account.account && r.record_target().as_ref() == Some(account)
                        })
                        .map(|(i, r)| indexed(i, &r.name))
                }),
                Pick::Provider => self.data().and_then(|d| {
                    d.providers
                        .iter()
                        .enumerate()
                        .find(|(_, r)| {
                            filter
                                .provider
                                .as_ref()
                                .is_some_and(|p| p.id == r.id && p.created == r.target.created)
                        })
                        .map(|(i, r)| indexed(i, &r.name))
                }),
            };
            tools = tools.child(semantics::ghost_button(
                Button::new(format!("checkin-record-choose-{id}"))
                    .label(name.unwrap_or_else(|| {
                        match kind {
                            Pick::Account if filter.account.is_some() => {
                                text(cx, "Account unavailable", "原账户不可用")
                            }
                            Pick::Provider if filter.provider.is_some() => {
                                text(cx, "Provider unavailable", "原提供商不可用")
                            }
                            _ => text(cx, en, zh),
                        }
                        .into()
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.history.picker = if this.history.picker == Some(kind) {
                            None
                        } else {
                            Some(kind)
                        };
                        cx.notify();
                    })),
                false,
                false,
                cx,
            ));
        }
        tools = tools.child(semantics::ghost_button(
            Button::new("checkin-record-clear")
                .label(text(cx, "Clear filters", "清除筛选"))
                .on_click(cx.listener(|this, _, w, cx| this.clear_record_filters(w, cx))),
            !filter.filtered() && !self.history.invalid_dates,
            false,
            cx,
        ));
        let mut dates = div().flex().flex_wrap().items_center().gap(px(8.));
        for (id, label, input) in [
            (
                "from",
                text(cx, "From (local)", "本机起始日"),
                &self.history.dates[0],
            ),
            (
                "through",
                text(cx, "Through (local)", "本机截止日"),
                &self.history.dates[1],
            ),
        ] {
            dates = dates.child(
                div().flex().gap(px(4.)).items_center().child(label).child(
                    div().w(px(152.)).child(
                        Input::new(input)
                            .id(format!("checkin-record-{id}"))
                            .aria_label(label),
                    ),
                ),
            );
        }
        panel = panel.child(tools).child(dates).child(status);
        if let (Some(kind), Some(data)) = (self.history.picker, self.data()) {
            let mut choices = div().flex().flex_wrap().gap(px(4.));
            let (all, items): (_, Vec<_>) = match kind {
                Pick::Account => (
                    text(cx, "All accounts", "全部账户"),
                    data.accounts
                        .iter()
                        .map(|r| (r.record_target().map(Choice::Account), r.name.as_str()))
                        .collect(),
                ),
                Pick::Provider => (
                    text(cx, "All providers", "全部提供商"),
                    data.providers
                        .iter()
                        .map(|r| {
                            (
                                Some(Choice::Provider(RecordProvider {
                                    id: r.id.clone(),
                                    created: r.target.created,
                                })),
                                r.name.as_str(),
                            )
                        })
                        .collect(),
                ),
            };
            for (index, (value, label)) in std::iter::once((None, all)).chain(items).enumerate() {
                let unavailable = index > 0 && value.is_none();
                choices = choices.child(semantics::ghost_button(
                    Button::new(format!("checkin-record-option-{index}"))
                        .label(if index == 0 {
                            label.to_owned()
                        } else {
                            indexed(index - 1, label)
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let filter = &mut this.history.filter;
                            match &value {
                                Some(Choice::Account(target)) => {
                                    filter.account = Some(target.clone())
                                }
                                Some(Choice::Provider(site)) => {
                                    filter.provider = Some(site.clone())
                                }
                                None => match kind {
                                    Pick::Account => filter.account = None,
                                    Pick::Provider => filter.provider = None,
                                },
                            }
                            filter.page = 1;
                            this.history.picker = None;
                            cx.notify();
                        })),
                    unavailable,
                    false,
                    cx,
                ));
            }
            panel = panel.child(choices);
        }
        if self.history.invalid_dates {
            return panel
                .child(operations::warning(
                    "checkin-record-date-error",
                    text(
                        cx,
                        "Use YYYY-MM-DD. The start date must not be after the end date.",
                        "请按 YYYY-MM-DD 输入日期，起始日不能晚于截止日。",
                    ),
                ))
                .into_any_element();
        }
        let page = match self
            .history
            .records
            .as_ref()
            .filter(|(q, _)| q == filter)
            .map(|(_, v)| v)
        {
            Some(Ok(Some(v))) => v,
            Some(Ok(None)) => {
                return panel
                    .child(note(
                        "checkin-records-empty",
                        text(cx, "No local check-in database.", "尚无本机签到数据库。"),
                    ))
                    .into_any_element();
            }
            Some(Err(_)) => return panel.child(self.history_error(cx)).into_any_element(),
            None => {
                return panel
                    .child(text(cx, "Reading records…", "正在读取记录…"))
                    .into_any_element();
            }
        };
        if page.filter_changed {
            return panel.child(operations::warning(
                "checkin-record-filter-changed",
                text(cx,
                    "The selected account or provider was deleted or replaced. Clear filters or refresh and select again.",
                    "筛选中的账户或提供商已删除或被替换。请清除筛选，或刷新后重新选择。",
                ),
            )).into_any_element();
        }
        if self.history.navigation_failed {
            panel = panel.child(self.history_error(cx));
        }
        let today = status::summary(
            cx,
            page.enabled,
            page.checked,
            page.failed,
            page.unknown,
            page.skipped,
        );
        panel = panel.child(note("checkin-today-summary", today));
        if page.rows.is_empty() {
            let (id, label) = if filter.filtered() && page.has_records {
                (
                    "checkin-record-no-match",
                    text(
                        cx,
                        "Matching records: 0 · Clear filters to see all records.",
                        "匹配记录 0 条，清除筛选可查看全部记录。",
                    ),
                )
            } else {
                (
                    "checkin-records-empty",
                    text(cx, "No saved check-in records.", "尚无签到记录。"),
                )
            };
            return panel.child(note(id, label)).into_any_element();
        }
        let last = page.total.div_ceil(RECORDS_PER_PAGE);
        let label = format!(
            "{}: {} · {} {}/{}",
            text(cx, "Matching records", "匹配记录"),
            page.total,
            text(cx, "Page", "页"),
            page.page,
            last
        );
        let mut pages = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(note("checkin-record-count", label));
        for (id, en, zh, target, disabled) in [
            (
                "prev",
                "Previous",
                "上一页",
                page.page.saturating_sub(1),
                page.page <= 1,
            ),
            ("next", "Next", "下一页", page.page + 1, page.page >= last),
        ] {
            pages = pages.child(semantics::ghost_button(
                Button::new(format!("checkin-records-{id}"))
                    .label(text(cx, en, zh))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.history.filter.page = target;
                        cx.notify();
                    })),
                disabled,
                false,
                cx,
            ));
        }
        panel = panel.child(pages);
        panel
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .bg(gpui_kit::rgb(theme::palette(cx.theme().mode).surface))
                    .rounded(px(theme::INPUT_RADIUS))
                    .children(page.rows.iter().map(|row| self.record_row(row, cx))),
            )
            .into_any_element()
    }

    pub(super) fn attempt_label(status: AttemptStatus, cx: &App) -> (IconName, &'static str) {
        match status {
            AttemptStatus::Success => (IconName::Check, text(cx, "Succeeded", "成功")),
            AttemptStatus::AlreadyCheckedIn => {
                (IconName::Check, text(cx, "Already checked in", "当日已签"))
            }
            AttemptStatus::Skipped => (IconName::Info, text(cx, "Skipped", "跳过")),
            AttemptStatus::Failed => (IconName::TriangleAlert, text(cx, "Failed", "失败")),
            AttemptStatus::Unconfirmed => (
                IconName::Info,
                text(
                    cx,
                    "Unconfirmed · Verify on the site",
                    "待确认，请到站点核实",
                ),
            ),
        }
    }

    fn record_row(&self, row: &HistoryRecord, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let control_id = account_control_id(&row.id);
        let (icon, status) = Self::attempt_label(row.status, cx);
        let account = row
            .account
            .as_deref()
            .unwrap_or(text(cx, "Former account", "原账户"));
        let account = self
            .rows()
            .iter()
            .position(|a| {
                a.id == row.account_id
                    && row.target.as_ref().is_some_and(|t| t.created == a.created)
            })
            .map_or_else(|| account.to_owned(), |index| indexed(index, account));
        let title = format!(
            "{} · {account} · {} · {status}",
            row.at,
            row.provider
                .as_deref()
                .unwrap_or(text(cx, "Unknown provider", "未知提供商")),
        );
        let mut result = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .border_b_1()
            .border_color(cx.theme().border)
            .py(px(8.))
            .px(px(12.))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .items_start()
                    .child(Icon::new(icon).size(px(theme::NAV_ICON_SIZE)))
                    .child(
                        div()
                            .min_w_0()
                            .child(note(format!("checkin-record-row-{control_id}"), title)),
                    ),
            );
        if row.status != AttemptStatus::Unconfirmed
            && let Some(message) = status::advice(row.error_code.as_deref(), cx)
        {
            result = result.child(note(
                format!("checkin-advice-{control_id}"),
                message.to_owned(),
            ));
        }
        let mut fields = Vec::new();
        for (label, value) in [
            (text(cx, "Reward", "奖励"), row.reward.as_ref()),
            (text(cx, "Before", "签到前余额"), row.before.as_ref()),
            (text(cx, "After", "签到后余额"), row.after.as_ref()),
        ] {
            if let Some(v) = value {
                fields.push(format!("{label} {v}"));
            }
        }
        if !fields.is_empty() {
            result = result.child(
                div()
                    .text_right()
                    .font_features(theme::tabular_figures())
                    .child(note(
                        format!("checkin-record-amounts-{control_id}"),
                        fields.join(" · "),
                    )),
            );
        }
        // 旧回执中的“今日”是记录当日。仅转换固定文案，保留站点自定义原因。
        let message = match (row.status, row.reason.as_deref()) {
            (AttemptStatus::AlreadyCheckedIn, Some("今日已签到")) => Some(status),
            (AttemptStatus::AlreadyCheckedIn, Some("今日已签到（远程预查）")) => {
                Some(text(
                    cx,
                    "Already checked in (provider check)",
                    "当日已签（远程预查）",
                ))
            }
            (_, value) => value,
        };
        let mut reason = Vec::new();
        for (label, value) in [
            (text(cx, "Reason", "原因"), message),
            (text(cx, "Code", "错误码"), row.error_code.as_deref()),
        ] {
            if let Some(value) = value {
                reason.push(format!("{label} {value}"));
            }
        }
        if !reason.is_empty()
            && let Some(focus) = self.history.reasons.get(&row.id)
        {
            let label = reason.join(" · ");
            result = result.child(
                div()
                    .id(format!("checkin-record-fields-{control_id}"))
                    .test_support()
                    .track_focus(focus)
                    .tab_stop(true)
                    .role(gpui_kit::Role::Label)
                    .aria_label(label.clone())
                    .min_w_0()
                    .border_2()
                    .border_color(gpui_kit::transparent_black())
                    .focus_visible(|style| style.border_color(cx.theme().ring))
                    .child(label),
            );
        }
        if let Some(target) = &row.target {
            let mut actions = div().flex().flex_wrap().gap(px(8.));
            for repair in [false, true] {
                if repair
                    && (!row.needs_credentials()
                        || !self.rows().iter().any(|a| row.matches_identity(a)))
                {
                    continue;
                }
                let target = target.clone();
                let id = row.id.clone();
                let kind = if repair { "repair" } else { "detail" };
                let key = format!("checkin-record-{kind}-{control_id}");
                actions = actions.child(
                    self.origin_control(
                        &key,
                        semantics::ghost_button(
                            Button::new(key.clone())
                                .label(if repair {
                                    text(cx, "Repair credentials", "修复凭据")
                                } else {
                                    text(cx, "Account details", "账户详情")
                                })
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.follow_record(target.clone(), id.clone(), repair, w, cx)
                                })),
                            self.history.navigation.is_some() || repair && self.operation.busy,
                            false,
                            cx,
                        ),
                    ),
                );
            }
            if let Some(account) = self.rows().iter().find(|account| {
                account.record_target().as_ref() == Some(target)
                    && account
                        .recovery
                        .as_ref()
                        .is_some_and(|r| r.matches_record(&row.id))
            }) {
                actions = actions.children(self.recovery_action(
                    account,
                    "checkin-record",
                    &control_id,
                    cx,
                ));
            }
            result = result.child(actions);
        } else {
            let key = format!("checkin-record-unavailable-{control_id}");
            let label = text(
                cx,
                "The account or provider changed or is unavailable. Reload to review it.",
                "账户或提供商已变化或不可用，请重新读取后核对。",
            );
            result = result.child(
                self.origin_control(
                    &key,
                    div()
                        .id(key.clone())
                        .test_support()
                        .focusable()
                        .tab_stop(true)
                        .role(gpui_kit::Role::Status)
                        .aria_label(label)
                        .child(label),
                ),
            );
        }
        result
    }
}
