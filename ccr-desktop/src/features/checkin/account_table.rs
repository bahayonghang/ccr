//! Account filters, stable ordering and virtualized rows.
use super::*;
use crate::shell::badge;
use crate::theme::Tone;
use ccr_checkin::record_manager::AccountDay;
use gpui_kit::component::{ActiveTheme, Disableable, checkbox::Checkbox};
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

use super::status::label as status_label;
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
                .unwrap_or(text(cx, "unknown unit", "单位未知"));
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

fn amount_display(balance: &StoredBalance, cx: &App) -> (String, String) {
    match balance {
        StoredBalance::Missing => ("—".to_owned(), String::new()),
        StoredBalance::Unusable => (text(cx, "Unavailable", "不可用").into(), String::new()),
        StoredBalance::Numbers(_) => amount(balance, cx),
    }
}

fn format_local_short(raw: Option<&str>) -> String {
    raw.and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "—".to_owned())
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
            ("verification", AccountDay::Verification),
            ("pending", AccountDay::PendingConfirmation),
            ("temporary", AccountDay::Temporary),
            ("unsupported", AccountDay::Unsupported),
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

    fn account_header(&self, compact: bool, wide: bool, cx: &mut Context<Self>) -> AnyElement {
        let layers = theme::layers(cx);
        let mut header = div()
            .flex()
            .items_center()
            .when(compact, |h| h.flex_wrap())
            .pl(px(36.))
            .py(px(2.))
            .gap(px(6.))
            .bg(layers.well.color())
            .border_b_1()
            .border_color(layers.divider.color())
            .text_size(theme::text_size(theme::META_SIZE))
            .text_color(cx.theme().muted_foreground);
        let sort_btn =
            |column: Column, key: &'static str, label: &'static str, cx: &mut Context<Self>| {
                let text_label = if Some(column) == self.table.sort {
                    format!("{label} {}", if self.table.reverse { "↓" } else { "↑" })
                } else {
                    label.to_owned()
                };
                semantics::ghost_button(
                    Button::new(format!("checkin-sort-{key}"))
                        .label(text_label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.table.reverse =
                                this.table.sort == Some(column) && !this.table.reverse;
                            this.table.sort = Some(column);
                            this.table.rewind();
                            cx.notify();
                        })),
                    false,
                    false,
                    cx,
                )
            };
        let mut cells = div().flex_1().min_w_0().flex().items_center().gap(px(6.));
        for (column, key, label, width, right) in [
            (Column::Name, "name", text(cx, "Name", "名称"), 0., false),
            (
                Column::Provider,
                "provider",
                text(cx, "Provider", "提供商"),
                148.,
                false,
            ),
            (
                Column::Today,
                "today",
                text(cx, "Today", "今日状态"),
                140.,
                false,
            ),
            (
                Column::Balance,
                "balance",
                text(cx, "Balance", "余额"),
                96.,
                true,
            ),
        ] {
            cells = cells.child(
                div()
                    .flex()
                    .when(!compact, |cell| {
                        if width == 0. {
                            cell.flex_1().min_w_0()
                        } else if right {
                            cell.w(theme::text_size(width)).justify_end()
                        } else {
                            cell.w(theme::text_size(width)).justify_start()
                        }
                    })
                    .child(sort_btn(column, key, label, cx)),
            );
        }
        if !compact && wide {
            cells = cells
                .child(div().w(theme::text_size(78.)).text_right().child(text(
                    cx,
                    "Total",
                    "总额度",
                )))
                .child(div().w(theme::text_size(78.)).text_right().child(text(
                    cx,
                    "Used",
                    "已消耗",
                )))
                .child(
                    div()
                        .w(theme::text_size(86.))
                        .child(text(cx, "Last check-in", "上次签到")),
                );
        }
        if !compact {
            cells = cells.child(div().w(theme::text_size(84.)).child(text(
                cx,
                "Auto check-in",
                "自动签到",
            )));
        }
        header = header.child(cells);
        if !compact {
            header = header.child(
                div()
                    .w(theme::text_size(216.))
                    .pr(px(8.))
                    .text_right()
                    .child(text(cx, "Actions", "操作")),
            );
        }
        header.into_any_element()
    }

    pub(super) fn account_table(
        &self,
        rows: Vec<usize>,
        compact: bool,
        wide: bool,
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
                        Some(this.account_row(account, index, position, compact, wide, cx))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.table.scroll)
        .w_full()
        .h(height * (count.min(if compact { 4 } else { 7 }) as f32));
        surface::surface_card(cx)
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(self.account_header(compact, wide, cx))
            .child(list)
            .into_any_element()
    }

    fn account_row(
        &self,
        row: &CheckinAccountRow,
        index: usize,
        position: usize,
        compact: bool,
        wide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use ccr_checkin::services::checkin_service::redact_provider_feedback;
        let provider = row
            .provider_name
            .clone()
            .unwrap_or_else(|| redact_provider_feedback(&row.provider_id));
        let id = row.id.clone();
        let identity = redact_provider_feedback(&id);
        let key = account_control_id(&row.id);
        let provider_row = self
            .data()
            .and_then(|d| d.providers.iter().find(|p| p.id == row.provider_id));
        let meta =
            provider_row.map(|p| status::provider_meta(p, &self.directory, &self.operation, cx));
        let state = status_label(row.today, cx);
        let auto = self.schedule_label(row, cx);
        let last = row
            .last_checkin_at
            .as_deref()
            .unwrap_or_else(|| missing_last_checkin_time(cx));
        let (balance, time) = amount(&row.balance, cx);
        let meta_aria = meta
            .as_ref()
            .map(|m| format!(" · {} · {}", m.dialect_label, m.primary_source_label))
            .unwrap_or_default();
        let label = format!(
            "{} · {identity} · {provider}{meta_aria} · {state} · {balance} {time} · {} · {auto} · {last}",
            row.name,
            text(cx, "Auto check-in", "自动签到")
        );
        let checked = self.checked_ids.contains(&id);
        let checkbox = Checkbox::new(format!("checkin-pick-{key}"))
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
        let mode = cx.theme().mode;
        let id = row.id.clone();
        let status = badge::icon_tag(
            SharedString::from(format!("checkin-today-tag-{key}")),
            status::icon(row.today),
            state,
            status::tone(row.today),
            cx,
        );
        let muted = || {
            div()
                .min_w_0()
                .truncate()
                .text_size(theme::text_size(theme::META_SIZE))
                .text_color(cx.theme().muted_foreground)
        };
        let (balance_vis, time_vis) = amount_display(&row.balance, cx);
        let balance_ink = match &row.balance {
            StoredBalance::Numbers(_) => theme::tone_colors(Tone::Success, mode).ink,
            StoredBalance::Unusable => theme::tone_colors(Tone::Warning, mode).ink,
            StoredBalance::Missing => cx.theme().muted_foreground,
        };
        let amount = div()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .items_end()
            .font_features(theme::tabular_figures())
            .text_right()
            .child(
                div()
                    .max_w_full()
                    .truncate()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(balance_ink)
                    .child(balance_vis),
            )
            .child(muted().child(time_vis));
        let (total_vis, used_vis) = match &row.balance {
            StoredBalance::Numbers(n) => (n.total.clone(), n.used.clone()),
            _ => ("—".to_owned(), "—".to_owned()),
        };
        let last_vis = format_local_short(row.last_checkin_at.as_deref());
        let dot_color = if row.enabled {
            theme::tone_colors(Tone::Success, mode).ink
        } else {
            cx.theme().muted_foreground
        };
        let name = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .min_w_0()
                    .child(badge::dot(dot_color))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(row.name.clone()),
                    ),
            )
            .child(muted().child(identity));
        let line = || div().flex().items_center().gap(px(6.)).min_w_0();
        let provider_cell = |width: Option<f32>| {
            let mut col = div()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(1.))
                .when_some(width, |el, w| el.w(theme::text_size(w)).flex_shrink_0())
                .child(div().min_w_0().truncate().child(provider.clone()));
            if let Some(m) = &meta {
                let source_ink = if m.primary_source_tone == Tone::Neutral {
                    cx.theme().muted_foreground
                } else {
                    theme::tone_colors(m.primary_source_tone, mode).ink
                };
                let tip = format!(
                    "{}: {} · {}: {} · {}",
                    text(cx, "Dialect", "协议方言"),
                    m.dialect_label,
                    text(cx, "Source", "状态来源"),
                    m.primary_source_label,
                    m.primary_source_tooltip
                );
                col = col.child(
                    div()
                        .id(format!("checkin-account-meta-{key}"))
                        .test_support()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_size(theme::text_size(theme::META_SIZE))
                        .tooltip(crate::shell::flat_tooltip::flat(tip))
                        .child(
                            gpui_kit::component::Icon::new(gpui_kit::assets::IconName::GitBranch)
                                .size(px(11.))
                                .text_color(cx.theme().muted_foreground),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_color(cx.theme().muted_foreground)
                                .child(m.dialect_label),
                        )
                        .child(div().text_color(cx.theme().muted_foreground).child("·"))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .flex()
                                .items_center()
                                .gap(px(2.))
                                .text_color(source_ink)
                                .child(
                                    gpui_kit::component::Icon::new(m.primary_source_icon.clone())
                                        .size(px(11.))
                                        .text_color(source_ink),
                                )
                                .child(m.primary_source_label.clone()),
                        ),
                );
            }
            col
        };
        let contents = if compact {
            let mut meta_line = line()
                .flex_wrap()
                .justify_between()
                .gap(px(4.))
                .child(status);
            if let Some(m) = &meta {
                meta_line = meta_line
                    .child(
                        status::dialect_tag(
                            SharedString::from(format!("checkin-account-dialect-{key}")),
                            m.dialect_label,
                            cx,
                        )
                        .test_support(),
                    )
                    .child(
                        badge::icon_tag(
                            SharedString::from(format!("checkin-account-source-{key}")),
                            m.primary_source_icon.clone(),
                            m.primary_source_label.clone(),
                            m.primary_source_tone,
                            cx,
                        )
                        .test_support()
                        .tooltip(crate::shell::flat_tooltip::flat(
                            m.primary_source_tooltip.clone(),
                        )),
                    );
            }
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .w_full()
                .child(
                    line()
                        .child(name)
                        .child(
                            muted()
                                .max_w(theme::text_size(136.))
                                .child(provider.clone()),
                        )
                        .child(amount),
                )
                .child(
                    meta_line
                        .child(muted().child(format!("{} · {auto}", text(cx, "Auto", "自动签到")))),
                )
        } else {
            let mut row_line = line()
                .w_full()
                .child(name)
                .child(provider_cell(Some(148.)))
                .child(
                    div()
                        .w(theme::text_size(140.))
                        .overflow_hidden()
                        .child(status),
                )
                .child(div().w(theme::text_size(96.)).child(amount));
            if wide {
                row_line = row_line
                    .child(
                        div()
                            .w(theme::text_size(78.))
                            .truncate()
                            .text_right()
                            .font_features(theme::tabular_figures())
                            .text_color(if matches!(row.balance, StoredBalance::Numbers(_)) {
                                cx.theme().primary
                            } else {
                                cx.theme().muted_foreground
                            })
                            .child(total_vis),
                    )
                    .child(
                        div()
                            .w(theme::text_size(78.))
                            .truncate()
                            .text_right()
                            .font_features(theme::tabular_figures())
                            .text_color(if matches!(row.balance, StoredBalance::Numbers(_)) {
                                theme::tone_colors(Tone::Warning, mode).ink
                            } else {
                                cx.theme().muted_foreground
                            })
                            .child(used_vis),
                    )
                    .child(
                        muted()
                            .w(theme::text_size(86.))
                            .font_features(theme::tabular_figures())
                            .child(last_vis),
                    );
            }
            row_line.child(muted().w(theme::text_size(84.)).child(auto))
        };
        let details = Button::new(format!("checkin-account-{index}"))
            .w_full()
            .h(theme::data_row_height(if compact { 72. } else { 56. }, cx))
            .px(px(4.))
            .child(contents)
            .accessibility_label(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_account_detail(&id, &format!("row-{}", account_control_id(&id)), cx)
            }));
        let data = self.origin_control(
            &format!("row-{key}"),
            semantics::ghost_button(details, false, false, cx),
        );
        let controls = self.row_job_actions(row, cx);
        let cells = line()
            .w_full()
            .child(div().w(px(32.)).flex().justify_center().child(checkbox))
            .child(div().flex_1().min_w_0().child(data));
        let height = theme::data_row_height(if compact { 112. } else { 60. }, cx);
        div()
            .id(format!("checkin-row-{key}"))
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
                        this.focus_control(&format!(
                            "row-{}",
                            account_control_id(&this.rows()[*index].id)
                        ));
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
