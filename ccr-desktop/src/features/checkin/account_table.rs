//! Account filters, stable ordering and virtualized rows.
use super::*;
use crate::shell::badge;
use ccr_checkin::record_manager::AccountDay;
use gpui_kit::component::{ActiveTheme, Disableable, Icon, IconName, checkbox::Checkbox};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{AnyElement, ScrollStrategy, UniformListScrollHandle, uniform_list};
use std::cmp::Ordering;
use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Column {
    Name,
    Provider,
    Today,
    Balance,
}

#[derive(Default)]
pub(super) struct AccountTable {
    expanded: bool,
    status: Option<AccountDay>,
    group: Option<String>,
    tag: Option<String>,
    sort: Option<Column>,
    reverse: bool,
    scroll: UniformListScrollHandle,
}

impl AccountTable {
    pub(super) fn matches(&self, row: &CheckinAccountRow) -> bool {
        self.status.is_none_or(|s| row.today == s)
            && self.group.as_ref().is_none_or(|g| &row.profile.group == g)
            && self
                .tag
                .as_ref()
                .is_none_or(|t| row.profile.tags.contains(t))
    }

    pub(super) fn rewind(&self) {
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    pub(super) fn clear_filters(&mut self) {
        self.status = None;
        self.group = None;
        self.tag = None;
        self.rewind();
    }
}

fn status_label(status: AccountDay, cx: &App) -> &'static str {
    match status {
        AccountDay::Unknown => text(cx, "Unknown", "未知"),
        AccountDay::NoRecord => text(cx, "No record", "无记录"),
        AccountDay::Completed => text(cx, "Completed", "已完成"),
        AccountDay::Failed => text(cx, "Failed", "失败"),
        AccountDay::Credentials => text(cx, "Credentials expired", "凭据失效"),
        AccountDay::Skipped => text(cx, "Skipped", "已跳过"),
        AccountDay::Disabled => text(cx, "Disabled", "已停用"),
    }
}

fn compare_balance(a: &StoredBalance, b: &StoredBalance) -> Ordering {
    match (a, b) {
        (StoredBalance::Numbers(x), StoredBalance::Numbers(y)) => {
            x.currency.cmp(&y.currency).then_with(|| {
                x.remaining
                    .parse::<f64>()
                    .unwrap_or_default()
                    .total_cmp(&y.remaining.parse().unwrap_or_default())
            })
        }
        (StoredBalance::Numbers(_), _) => Ordering::Less,
        (_, StoredBalance::Numbers(_)) => Ordering::Greater,
        _ => Ordering::Equal,
    }
}

fn amount(balance: &StoredBalance, cx: &App) -> (String, String) {
    match balance {
        StoredBalance::Missing => (
            text(cx, "No stored balance.", "无余额快照").into(),
            String::new(),
        ),
        StoredBalance::Unusable => (
            text(cx, "Balance unavailable", "余额不可用").into(),
            String::new(),
        ),
        StoredBalance::Numbers(n) => {
            let currency = n
                .currency
                .as_deref()
                .unwrap_or(text(cx, "unknown unit", "单位未保存"));
            let time = chrono::DateTime::parse_from_rfc3339(&n.recorded_at)
                .map(|t| {
                    t.with_timezone(&chrono::Local)
                        .format("%m-%d %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            (format!("{} {currency}", n.remaining), time)
        }
    }
}

impl CheckinView {
    pub(super) fn visible_accounts(&self) -> Vec<usize> {
        let rows = self.rows();
        let mut indices: Vec<_> = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| self.matches_account(r))
            .map(|(i, _)| i)
            .collect();
        if let Some(column) = self.table.sort {
            indices.sort_by(|a, b| {
                let (x, y) = (&rows[*a], &rows[*b]);
                let order = match column {
                    Column::Name => x.name.to_lowercase().cmp(&y.name.to_lowercase()),
                    Column::Provider => x.provider_name.cmp(&y.provider_name),
                    Column::Today => x.today.cmp(&y.today),
                    Column::Balance => compare_balance(&x.balance, &y.balance),
                };
                (if self.table.reverse {
                    order.reverse()
                } else {
                    order
                })
                .then_with(|| x.id.cmp(&y.id))
            });
        }
        indices
    }

    pub(super) fn filters_toggle(&self, cx: &mut Context<Self>) -> Button {
        let active = usize::from(self.table.status.is_some())
            + usize::from(self.table.group.is_some())
            + usize::from(self.table.tag.is_some());
        badge::filter_chip(
            Button::new("checkin-filters")
                .label(format!("{} · {active}", text(cx, "Filters", "筛选")))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.table.expanded = !this.table.expanded;
                    cx.notify();
                })),
            self.table.expanded,
            false,
            cx,
        )
    }

    pub(super) fn account_filters(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.table.expanded {
            return None;
        }
        let line = || div().flex().flex_wrap().items_center().gap(px(4.));
        let mut states = line().child(text(cx, "Today", "今日状态"));
        for (key, state) in [
            ("credentials", AccountDay::Credentials),
            ("failed", AccountDay::Failed),
            ("completed", AccountDay::Completed),
            ("empty", AccountDay::NoRecord),
            ("skipped", AccountDay::Skipped),
            ("disabled", AccountDay::Disabled),
            ("unknown", AccountDay::Unknown),
        ] {
            let on = self.table.status == Some(state);
            states = states.child(badge::filter_chip(
                Button::new(format!("checkin-status-{key}"))
                    .label(status_label(state, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.table.status = (!on).then_some(state);
                        this.table.rewind();
                        cx.notify();
                    })),
                on,
                false,
                cx,
            ));
        }
        let mut filters = div().flex().flex_col().gap(px(4.)).child(states);
        let groups: BTreeSet<_> = self
            .rows()
            .iter()
            .map(|a| &a.profile.group)
            .filter(|s| !s.is_empty())
            .collect();
        let tags: BTreeSet<_> = self
            .rows()
            .iter()
            .flat_map(|a| a.profile.tags.iter())
            .collect();
        for (key, label, values, current) in [
            (
                "group",
                text(cx, "Group", "分组"),
                groups,
                &self.table.group,
            ),
            ("tag", text(cx, "Tag", "标签"), tags, &self.table.tag),
        ] {
            if values.is_empty() {
                continue;
            }
            let mut options = line().child(label);
            for (index, value) in values.into_iter().enumerate() {
                let selected = current.as_ref() == Some(value);
                let value = value.clone();
                options = options.child(badge::filter_chip(
                    Button::new(format!("checkin-{key}-{index}"))
                        .label(value.clone())
                        .max_w_full()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let selection = (!selected).then(|| value.clone());
                            if key == "group" {
                                this.table.group = selection;
                            } else {
                                this.table.tag = selection;
                            }
                            this.table.rewind();
                            cx.notify();
                        })),
                    selected,
                    false,
                    cx,
                ));
            }
            filters = filters.child(options);
        }
        Some(filters.into_any_element())
    }

    fn account_header(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let mut header = div()
            .flex()
            .items_center()
            .flex_wrap()
            .pl(px(36.))
            .gap(px(4.));
        for (column, key, label, width) in [
            (Column::Name, "name", text(cx, "Name", "名称"), 0.),
            (
                Column::Provider,
                "provider",
                text(cx, "Provider", "提供商"),
                112.,
            ),
            (Column::Today, "today", text(cx, "Today", "今日状态"), 144.),
            (
                Column::Balance,
                "balance",
                text(cx, "Balance", "余额"),
                132.,
            ),
        ] {
            let label = if Some(column) == self.table.sort {
                format!("{label} {}", if self.table.reverse { "↓" } else { "↑" })
            } else {
                label.to_owned()
            };
            let button = semantics::ghost_button(
                Button::new(format!("checkin-sort-{key}"))
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.table.reverse = this.table.sort == Some(column) && !this.table.reverse;
                        this.table.sort = Some(column);
                        this.table.rewind();
                        cx.notify();
                    })),
                false,
                false,
                cx,
            );
            header = header.child(
                div()
                    .flex()
                    .when(!compact, |cell| {
                        if width == 0. {
                            cell.flex_1().min_w_0()
                        } else {
                            cell.w(theme::text_size(width)).justify_center()
                        }
                    })
                    .child(button),
            );
        }
        if !compact {
            header = header
                .child(
                    div()
                        .w(theme::text_size(116.))
                        .child(text(cx, "Auto check-in", "自动签到")),
                )
                .child(
                    div()
                        .w(theme::text_size(216.))
                        .child(text(cx, "Actions", "操作")),
                );
        }
        header.into_any_element()
    }

    pub(super) fn account_table(
        &self,
        rows: Vec<usize>,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        for &index in &rows {
            self.expect_row_focus(&self.rows()[index].id);
        }
        let height = theme::data_row_height(if compact { 112. } else { 60. }, cx);
        let count = rows.len();
        let list = uniform_list(
            "checkin-account-list",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|position| {
                        let index = *rows.get(position)?;
                        let account = this.rows().get(index)?;
                        Some(this.account_row(account, index, position, compact, cx))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.table.scroll)
        .w_full()
        .h(height * (count.min(if compact { 4 } else { 7 }) as f32));
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .bg(gpui_kit::rgb(theme::palette(cx.theme().mode).surface))
            .rounded(px(theme::INPUT_RADIUS))
            .overflow_hidden()
            .child(self.account_header(compact, cx))
            .child(list)
            .into_any_element()
    }

    fn account_row(
        &self,
        row: &CheckinAccountRow,
        index: usize,
        position: usize,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let provider = row
            .provider_name
            .clone()
            .unwrap_or_else(|| ccr_core::core::log_redact::redact_log_text(&row.provider_id));
        let id = row.id.clone();
        let identity = ccr_core::core::log_redact::redact_log_text(&id);
        let state = status_label(row.today, cx);
        let auto = text(cx, "Not configured", "未配置");
        let last = row.last_checkin_at.as_deref().unwrap_or(text(
            cx,
            "No check-in is recorded for this account.",
            "尚无签到记录",
        ));
        let (balance, time) = amount(&row.balance, cx);
        let label = format!(
            "{} · {identity} · {provider} · {state} · {balance} {time} · {} · {auto} · {last}",
            row.name,
            text(cx, "Auto check-in", "自动签到")
        );
        let checked = self.checked_ids.contains(&id);
        let checkbox = Checkbox::new(format!("checkin-pick-{id}"))
            .checked(checked)
            .accessibility_label(format!(
                "{} · {} · {provider} · {identity}",
                text(cx, "Select account", "选择账户"),
                row.name
            ))
            .disabled(self.operation.busy)
            .on_change(cx.listener(move |this, picked: &bool, _, cx| {
                if *picked {
                    this.checked_ids.insert(id.clone());
                } else {
                    this.checked_ids.remove(&id);
                }
                cx.notify();
            }));
        let id = row.id.clone();
        let status = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .text_size(theme::text_size(theme::META_SIZE))
            .child(
                Icon::new(match row.today {
                    AccountDay::Credentials | AccountDay::Failed => IconName::TriangleAlert,
                    AccountDay::Completed => IconName::Check,
                    _ => IconName::Info,
                })
                .size(px(16.)),
            )
            .child(state);
        let muted = || {
            div()
                .min_w_0()
                .truncate()
                .text_size(theme::text_size(theme::META_SIZE))
                .text_color(cx.theme().muted_foreground)
        };
        let amount = div()
            .flex()
            .flex_col()
            .items_end()
            .font_features(theme::tabular_figures())
            .text_right()
            .child(div().max_w_full().truncate().child(balance))
            .child(muted().child(time));
        let name = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(div().truncate().child(row.name.clone()))
            .child(muted().child(identity));
        let line = || div().flex().items_center().gap(px(4.)).min_w_0();
        let contents = if compact {
            div()
                .flex()
                .flex_col()
                .w_full()
                .child(
                    line()
                        .child(name)
                        .child(muted().max_w(theme::text_size(136.)).child(provider))
                        .child(amount),
                )
                .child(
                    line()
                        .justify_between()
                        .child(status)
                        .child(muted().child(format!("{} · {auto}", text(cx, "Auto", "自动签到")))),
                )
        } else {
            line()
                .w_full()
                .child(name)
                .child(div().w(theme::text_size(112.)).truncate().child(provider))
                .child(div().w(theme::text_size(144.)).child(status))
                .child(div().w(theme::text_size(132.)).child(amount))
                .child(muted().w(theme::text_size(116.)).child(auto))
        };
        let details = Button::new(format!("checkin-account-{index}"))
            .w_full()
            .h(theme::data_row_height(if compact { 72. } else { 56. }, cx))
            .px(px(4.))
            .child(contents)
            .accessibility_label(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_account_detail(&id, &format!("row-{id}"), cx)
            }));
        let data = self.origin_control(
            &format!("row-{}", row.id),
            semantics::ghost_button(details, false, false, cx),
        );
        let controls = self.row_job_actions(row, cx);
        let cells = line()
            .w_full()
            .child(div().w(px(32.)).flex().justify_center().child(checkbox))
            .child(div().flex_1().min_w_0().child(data));
        let height = theme::data_row_height(if compact { 112. } else { 60. }, cx);
        div()
            .id(format!("checkin-row-{}", row.id))
            .test_support()
            .on_key_down(
                cx.listener(move |this, event: &gpui_kit::KeyDownEvent, _, cx| {
                    let next = match event.keystroke.key.as_str() {
                        "down" => position + 1,
                        "up" => position.saturating_sub(1),
                        "home" => 0,
                        "end" => usize::MAX,
                        _ => return,
                    };
                    let indices = this.visible_accounts();
                    let next = next.min(indices.len().saturating_sub(1));
                    if let Some(index) = indices.get(next) {
                        this.table.scroll.scroll_to_item(next, ScrollStrategy::Top);
                        this.focus_control(&format!("row-{}", this.rows()[*index].id));
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
            .flex()
            .h(height)
            .w_full()
            .border_b_1()
            .border_color(gpui_kit::rgb(theme::palette(cx.theme().mode).subtle))
            .when(checked, |r| r.bg(cx.theme().list_active))
            .when(compact, |r| r.flex_col())
            .child(div().flex_1().min_w_0().child(cells))
            .child(
                div()
                    .flex()
                    .items_center()
                    .when(!compact, |r| r.w(theme::text_size(216.)))
                    .child(controls),
            )
            .into_any_element()
    }
}
