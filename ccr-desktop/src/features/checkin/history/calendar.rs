use super::*;
use crate::runtime::checkin::{AttemptStatus, DayBalance, HistoryDay};
use chrono::Months;
use gpui_kit::component::ActiveTheme;
use std::collections::BTreeSet;

fn balance_text(balance: &DayBalance, cx: &App) -> String {
    match balance {
        DayBalance::Missing => text(cx, "No balance sample", "缺少余额样本").into(),
        DayBalance::Unavailable => text(cx, "Balance history unavailable", "余额历史不可用").into(),
        DayBalance::Unusable { source, unit } => format!(
            "{} · {} · {source}",
            text(cx, "Unusable sample", "样本不可用"),
            unit.as_deref()
                .unwrap_or(text(cx, "Unknown unit", "单位未知"))
        ),
        DayBalance::Measured(n) | DayBalance::CarriedForward(n) => {
            let state = if matches!(balance, DayBalance::Measured(_)) {
                text(cx, "Measured", "实测")
            } else {
                text(cx, "Carried forward", "延续")
            };
            format!(
                "{state} · {} {} · {} {} · {} {} · {} {}{}",
                n.remaining,
                n.unit,
                text(cx, "Total", "额度"),
                n.total,
                text(cx, "Used", "已用"),
                n.used,
                text(cx, "Source", "来源"),
                n.source,
                if n.stale {
                    text(
                        cx,
                        " · Stale as of refresh (>24 h)",
                        " · 重读时已过期（超过 24 小时）",
                    )
                } else {
                    ""
                }
            )
        }
    }
}

fn day_text(day: &HistoryDay, cx: &App) -> String {
    let statuses = &day.attempts.statuses;
    let status = if statuses.is_empty() {
        text(cx, "No check-in record", "无签到记录").to_owned()
    } else {
        [
            AttemptStatus::Success,
            AttemptStatus::AlreadyCheckedIn,
            AttemptStatus::Failed,
            AttemptStatus::Unconfirmed,
            AttemptStatus::Skipped,
        ]
        .into_iter()
        .filter_map(|status| {
            let count = statuses.iter().filter(|s| **s == status).count();
            (count > 0).then(|| format!("{} × {count}", CheckinView::attempt_label(status, cx).1))
        })
        .collect::<Vec<_>>()
        .join(" · ")
    };
    let mut line = format!(
        "{} · {status} · {}",
        day.date,
        balance_text(&day.balance, cx)
    );
    if let Some((unit, amount)) = &day.attempts.reward {
        line.push_str(&format!(
            " · {} {amount} {unit}",
            text(cx, "Reward", "奖励")
        ));
    } else {
        line.push_str(text(cx, " · No verified reward", " · 无可核实奖励"));
    }
    line
}

impl CheckinView {
    pub(in crate::features::checkin) fn calendar_panel(
        &self,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let month = self.history.month;
        let mut panel = div().flex().flex_col().min_w_0().gap(px(8.)).child(
            crate::shell::badge::section_heading(text(cx, "Calendar", "签到月历"), None, cx),
        );
        let mut nav = div().flex().flex_wrap().gap(px(4.)).items_center();
        for (id, label, step) in [
            ("prev", text(cx, "Previous month", "上个月"), -1),
            ("next", text(cx, "Next month", "下个月"), 1),
        ] {
            let target = if step < 0 {
                month.checked_sub_months(Months::new(1))
            } else {
                month.checked_add_months(Months::new(1))
            }
            .filter(|d| (1..=9999).contains(&d.year()));
            nav = nav.child(semantics::ghost_button(
                Button::new(format!("checkin-month-{id}"))
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(date) = target {
                            this.history.month = date;
                            this.history.selected_day = None;
                            cx.notify();
                        }
                    })),
                target.is_none(),
                false,
                cx,
            ));
        }
        panel = panel.child(nav.child(note(
            "checkin-history-month",
            month.format("%Y-%m").to_string(),
        )));
        panel = panel.child(
            div().flex().child(semantics::ghost_button(
                Button::new("checkin-history-custom")
                    .label(text(cx, "Choose month or range", "选择月份或天数"))
                    .on_click(cx.listener(|this, _, w, cx| {
                        let h = &mut this.history;
                        h.range_editor = !h.range_editor;
                        h.range_invalid = false;
                        h.month_field.update(cx, |s, cx| {
                            s.set_value(h.month.format("%Y-%m").to_string(), w, cx)
                        });
                        h.days_field
                            .update(cx, |s, cx| s.set_value(h.trend_days.to_string(), w, cx));
                        cx.notify();
                    })),
                false,
                false,
                cx,
            )),
        );
        if self.history.range_editor {
            let month_label = text(cx, "Month (YYYY-MM)", "月份（YYYY-MM）");
            let days_label = text(
                cx,
                "Trend days (0 for selected month)",
                "趋势天数（0 表示所选月）",
            );
            panel = panel.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(4.))
                    .child(month_label)
                    .child(
                        div().w(px(100.)).child(
                            Input::new(&self.history.month_field)
                                .id("checkin-range-month")
                                .aria_label(month_label),
                        ),
                    )
                    .child(days_label)
                    .child(
                        div().w(px(64.)).child(
                            Input::new(&self.history.days_field)
                                .id("checkin-range-days")
                                .aria_label(days_label),
                        ),
                    )
                    .child(semantics::button(
                        Button::new("checkin-apply-range")
                            .label(text(cx, "Apply", "应用"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let h = &mut this.history;
                                let month = format!("{}-01", h.month_field.read(cx).value().trim())
                                    .parse::<NaiveDate>();
                                let days = h.days_field.read(cx).value().trim().parse::<u32>();
                                match (month, days) {
                                    (Ok(m), Ok(days @ 0..=366))
                                        if (1..=9999).contains(&m.year()) =>
                                    {
                                        h.month = m;
                                        h.trend_days = days;
                                        h.range_editor = false;
                                        h.range_invalid = false;
                                        h.selected_day = None;
                                    }
                                    _ => h.range_invalid = true,
                                }
                                cx.notify();
                            })),
                        false,
                        false,
                        cx,
                    )),
            );
            if self.history.range_invalid {
                panel = panel.child(text(
                    cx,
                    "Enter a month as YYYY-MM and 0–366 days.",
                    "请输入 YYYY-MM 格式的月份及 0–366 天。",
                ));
            }
        }
        let unavailable = || {
            operations::warning(
                "checkin-history-unavailable",
                text(
                    cx,
                    "This account or provider is no longer available. Refresh the account list.",
                    "原账户或提供商已不可用，请刷新账户列表。",
                ),
            )
        };
        let Some(detail) = self.current_detail_query() else {
            return panel.child(unavailable()).into_any_element();
        };
        let history = match self
            .history
            .detail
            .as_ref()
            .filter(|(q, _)| q == &detail)
            .map(|(_, v)| v)
        {
            Some(Ok(Some(h))) => h,
            Some(Ok(None)) => return panel.child(unavailable()).into_any_element(),
            Some(Err(_)) => return panel.child(self.history_error(cx)).into_any_element(),
            None => {
                return panel
                    .child(text(cx, "Reading account history…", "正在读取账户历史…"))
                    .into_any_element();
            }
        };
        let days: Vec<_> = history
            .days
            .iter()
            .filter(|d| d.date.year() == month.year() && d.date.month() == month.month())
            .collect();
        let checked = days.iter().filter(|d| d.checked).count();
        let rate = if days.is_empty() {
            0.0
        } else {
            checked as f64 / days.len() as f64 * 100.0
        };
        let summary = format!(
            "{}: {checked} · {}: {}",
            text(cx, "Checked days", "签到天数"),
            text(cx, "Current streak", "当前连续签到"),
            history.current_streak
        );
        let streak_strip = {
            let layers = theme::layers(cx);
            let mode = cx.theme().mode;
            let mut strip = div()
                .id("checkin-streak-stats")
                .test_support()
                .flex()
                .flex_wrap()
                .gap(px(6.));
            for (label, value, ink) in [
                (
                    text(cx, "Current streak", "当前连续"),
                    format!("{}", history.current_streak),
                    theme::tone_colors(theme::Tone::Success, mode).ink,
                ),
                (
                    text(cx, "Longest streak", "最长连续"),
                    format!("{}", history.longest_streak),
                    cx.theme().primary,
                ),
                (
                    text(cx, "Total days", "总签到天数"),
                    format!("{}", history.total_checked_days),
                    cx.theme().foreground,
                ),
                (
                    text(cx, "Month rate", "本月签到率"),
                    format!("{rate:.1}%"),
                    theme::tone_colors(theme::Tone::Info, mode).ink,
                ),
            ] {
                strip = strip.child(
                    div()
                        .flex_1()
                        .min_w(px(88.))
                        .flex()
                        .flex_col()
                        .px(px(8.))
                        .py(px(4.))
                        .rounded(px(theme::INPUT_RADIUS))
                        .bg(layers.well.color())
                        .border_1()
                        .border_color(layers.divider.color())
                        .child(
                            div()
                                .text_size(theme::text_size(theme::META_SIZE))
                                .text_color(cx.theme().muted_foreground)
                                .child(label),
                        )
                        .child(
                            div()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .font_features(theme::tabular_figures())
                                .text_color(ink)
                                .child(value),
                        ),
                );
            }
            strip
        };
        panel = panel
            .child(note("checkin-calendar-summary", summary))
            .child(streak_strip);
        let offset = month.weekday().num_days_from_monday() as usize;
        let mut headings = div().flex().gap(px(4.));
        for (en, zh) in [
            ("Mo", "一"),
            ("Tu", "二"),
            ("We", "三"),
            ("Th", "四"),
            ("Fr", "五"),
            ("Sa", "六"),
            ("Su", "日"),
        ] {
            headings = headings.child(div().flex_1().text_center().child(text(cx, en, zh)));
        }
        panel = panel.child(headings);
        for week in 0..(days.len() + offset).div_ceil(7) {
            let mut row = div().flex().gap(px(4.));
            for col in 0..7 {
                let cell = div().flex_1().min_w_0();
                if let Some(d) = (week * 7 + col)
                    .checked_sub(offset)
                    .and_then(|i| days.get(i))
                {
                    let date = d.date;
                    let label = format!("{}{}", date.day(), if d.checked { " ✓" } else { "" });
                    let button = Button::new(format!("checkin-calendar-{date}"))
                        .w_full()
                        .label(label)
                        .accessibility_label(day_text(d, cx))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.history.selected_day = Some(date);
                            cx.notify();
                        }));
                    row = row.child(cell.child(crate::shell::badge::filter_chip(
                        button,
                        self.history.selected_day == Some(date),
                        false,
                        cx,
                    )));
                } else {
                    row = row.child(cell);
                }
            }
            panel = panel.child(row);
        }
        if let Some(d) = days
            .iter()
            .find(|d| Some(d.date) == self.history.selected_day)
        {
            panel = panel.child(note("checkin-selected-day", day_text(d, cx)));
        }
        let mut ranges = div()
            .flex()
            .flex_wrap()
            .gap(px(4.))
            .items_center()
            .child(text(cx, "Trend window", "趋势范围"));
        for (n, label) in [
            (0, text(cx, "This month", "所选月").into()),
            (7, format!("7 {}", text(cx, "days", "天"))),
            (30, format!("30 {}", text(cx, "days", "天"))),
            (90, format!("90 {}", text(cx, "days", "天"))),
        ] {
            ranges = ranges.child(crate::shell::badge::filter_chip(
                Button::new(format!("checkin-range-{n}"))
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.history.trend_days = n;
                        cx.notify();
                    })),
                self.history.trend_days == n,
                false,
                cx,
            ));
        }
        panel = panel
            .child(crate::shell::badge::section_heading(
                text(cx, "Balance and reward trends", "余额与奖励趋势"),
                None,
                cx,
            ))
            .child(ranges);
        let trend: Vec<_> = history
            .days
            .iter()
            .filter(|d| (history.trend_from..=history.trend_to).contains(&d.date))
            .collect();
        let range = format!("{} – {}", history.trend_from, history.trend_to);
        panel = panel.child(note("checkin-trend-range", range));
        for metric in [Metric::Balance, Metric::Reward] {
            let units: BTreeSet<_> = trend
                .iter()
                .filter_map(|d| metric.value(d).map(|(unit, _)| unit))
                .collect();
            if units.is_empty() {
                let message = match metric {
                    Metric::Balance
                        if trend
                            .iter()
                            .any(|d| matches!(d.balance, DayBalance::Unavailable)) =>
                    {
                        text(cx, "Balance history unavailable", "余额历史不可用")
                    }
                    Metric::Balance => text(
                        cx,
                        "No usable balance samples in this window.",
                        "此范围内没有可用的余额样本。",
                    ),
                    Metric::Reward => text(
                        cx,
                        "No verified rewards in this window.",
                        "此范围内没有可核实奖励。",
                    ),
                };
                panel = panel.child(note(format!("checkin-{}-empty", metric.id()), message));
            }
            for unit in units {
                panel = panel.child(unit_chart(metric, unit, &trend, cx));
            }
        }
        for (id, label, expanded) in [
            (
                "values",
                text(cx, "Daily values", "逐日数值"),
                self.history.show_values,
            ),
            (
                "samples",
                text(cx, "Saved balance samples", "原始余额快照"),
                self.history.show_samples,
            ),
        ] {
            panel = panel.child(
                div().flex().child(semantics::ghost_button(
                    Button::new(format!("checkin-history-{id}"))
                        .label(label)
                        .selected(expanded)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if id == "values" {
                                this.history.show_values = !expanded;
                                if !expanded && let Some(focus) = this.history.daily_focus.first() {
                                    window.focus(focus, cx);
                                }
                            } else {
                                this.history.show_samples = !expanded;
                            }
                            cx.notify();
                        })),
                    false,
                    false,
                    cx,
                )),
            );
            if expanded && id == "values" {
                for (d, focus) in trend.iter().zip(&self.history.daily_focus) {
                    let value = day_text(d, cx);
                    panel = panel.child(
                        div()
                            .id(format!("checkin-trend-day-{}", d.date))
                            .test_support()
                            .track_focus(focus)
                            .tab_stop(true)
                            .role(gpui_kit::Role::Label)
                            .aria_label(value.clone())
                            .border_2()
                            .border_color(gpui_kit::transparent_black())
                            .focus_visible(|style| style.border_color(cx.theme().ring))
                            .child(value),
                    );
                }
            } else if expanded {
                let mut count = 0;
                for (at, balance) in history
                    .samples
                    .iter()
                    .rev()
                    .filter(|(t, _)| t.with_timezone(&Local).date_naive() >= month)
                {
                    count += 1;
                    panel = panel.child(format!(
                        "{} · {}",
                        at.to_rfc3339(),
                        balance_text(balance, cx)
                    ));
                }
                if days
                    .iter()
                    .any(|d| matches!(d.balance, DayBalance::Unavailable))
                {
                    panel = panel.child(text(cx, "Balance history unavailable", "余额历史不可用"));
                } else if count == 0 {
                    panel = panel.child(text(
                        cx,
                        "No samples recorded this month.",
                        "此月没有原始余额快照。",
                    ));
                }
            }
        }
        panel.into_any_element()
    }

    pub(super) fn history_error(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        div()
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .items_center()
            .child(operations::warning(
                "checkin-history-error",
                text(cx, "Could not read local history.", "无法读取本机历史。"),
            ))
            .child(semantics::ghost_button(
                Button::new("checkin-history-retry")
                    .label(text(cx, "Retry", "重试"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.history.invalidate();
                        cx.notify();
                    })),
                false,
                false,
                cx,
            ))
            .into_any_element()
    }
}

#[derive(Clone, Copy)]
enum Metric {
    Balance,
    Reward,
}

impl Metric {
    fn id(self) -> &'static str {
        match self {
            Self::Balance => "trend",
            Self::Reward => "reward",
        }
    }

    fn value(self, day: &HistoryDay) -> Option<(&str, f64)> {
        match self {
            Self::Balance => day
                .balance
                .numbers()
                .map(|n| (n.unit.as_str(), n.remaining)),
            Self::Reward => day
                .attempts
                .reward
                .as_ref()
                .map(|(unit, value)| (unit.as_str(), *value)),
        }
    }
}

fn unit_chart(
    metric: Metric,
    unit: &str,
    days: &[&HistoryDay],
    cx: &App,
) -> impl IntoElement + use<> {
    let value = |d: &HistoryDay| {
        metric
            .value(d)
            .filter(|(u, _)| *u == unit)
            .map(|(_, amount)| amount)
    };
    let label = match metric {
        Metric::Balance => text(cx, "Remaining balance", "剩余余额"),
        Metric::Reward => text(cx, "Verified reward", "已核实奖励"),
    };
    let (min, max) = days
        .iter()
        .filter_map(|d| value(d))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(min, max), v| {
            (min.min(v), max.max(v))
        });
    let points: Vec<surface::PlotPoint> = days
        .iter()
        .map(|day| {
            let dot_color = if matches!(metric, Metric::Reward)
                || matches!(day.balance, DayBalance::Measured(_))
            {
                cx.theme().primary
            } else {
                cx.theme().muted_foreground
            };
            surface::PlotPoint {
                id: format!("checkin-{}-point-{unit}-{}", metric.id(), day.date),
                date_label: day.date.format("%m-%d").to_string(),
                tooltip: day_text(day, cx),
                value: value(day),
                dot_color,
            }
        })
        .collect();
    let heading = format!(
        "{label} · {unit} · {} – {}",
        balances::amount(min, cx),
        balances::amount(max, cx)
    );
    let chart = surface::line_chart(
        format!("checkin-{}-chart-{unit}", metric.id()),
        heading.clone(),
        points,
        64.,
        cx.theme().primary,
        cx,
    );
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .text_size(theme::text_size(theme::META_SIZE))
                .text_color(cx.theme().muted_foreground)
                .text_right()
                .child(heading),
        )
        .child(chart)
}
