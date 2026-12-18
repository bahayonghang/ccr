use super::*;
use crate::theme::Tone;
use std::collections::BTreeSet;

fn reading_surface(cx: &App) -> gpui_kit::Div {
    surface::surface_card(cx)
        .flex()
        .flex_col()
        .w_full()
        .gap(px(theme::CONTROL_GAP))
        .p(px(12.))
        .font_features(theme::tabular_figures())
}

impl Dashboard {
    pub(super) fn trend(&self, cx: &mut Context<CheckinView>) -> gpui_kit::Div {
        let today = self.report.today;
        let window_days = if self.trend_days == 0 {
            30
        } else {
            self.trend_days
        };
        let first = (today - Duration::days(window_days - 1)).max(self.report.trend_start());
        let days = &self.report.days;
        let units: BTreeSet<_> = days
            .range(first..=today)
            .flat_map(|(_, d)| d.trend.keys())
            .collect();
        let mut switcher = div().flex().items_center().gap(px(4.));
        for n in [7_i64, 14, 30] {
            switcher = switcher.child(badge::filter_chip(
                Button::new(format!("overview-trend-window-{n}"))
                    .label(format!("{n}{}", text(cx, "d", "天")))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dashboard.trend_days = n;
                        cx.notify();
                    })),
                window_days == n,
                false,
                cx,
            ));
        }
        let mut panel = reading_surface(cx)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(theme::CONTROL_GAP))
                    .child(badge::section_heading(
                        if is_chinese(cx) {
                            format!("余额趋势 · 近 {window_days} 天")
                        } else {
                            format!("Balance · {window_days} days")
                        },
                        None,
                        cx,
                    ))
                    .child(switcher),
            )
            .child(
                div()
                    .text_size(theme::text_size(theme::META_SIZE))
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "{first} – {today} · {}",
                        text(
                            cx,
                            "Last daily samples only · gaps are missing data",
                            "仅计各账户当日末次采样 · 缺测留空"
                        )
                    )),
            );
        if units.is_empty() {
            return panel.child(text(cx, "No usable balance samples", "暂无可用的余额样本"));
        }
        let ink = cx.theme().primary;
        let total_slots = (today - first).num_days() + 1;
        for unit in units {
            let mut min = f64::INFINITY;
            let mut max = f64::NEG_INFINITY;
            let mut points = Vec::with_capacity(total_slots as usize);
            for offset in 0..total_slots {
                let date = first + Duration::days(offset);
                let value = days
                    .get(&date)
                    .and_then(|d| d.trend.get(unit))
                    .map(|b| b.remaining)
                    .filter(|v| v.is_finite());
                if let Some(v) = value {
                    min = min.min(v);
                    max = max.max(v);
                }
                points.push(surface::PlotPoint {
                    id: format!("overview-point-{unit}-{date}"),
                    date_label: date.format("%m-%d").to_string(),
                    tooltip: self.day_text(date, cx),
                    value,
                    dot_color: ink,
                });
            }
            let range = format!(
                "{unit} · {} – {}",
                balances::amount(min, cx),
                balances::amount(max, cx)
            );
            let chart = surface::line_chart(
                format!("overview-trend-{unit}"),
                range.clone(),
                points,
                80.,
                ink,
                cx,
            );
            panel = panel
                .child(
                    div()
                        .text_size(theme::text_size(theme::META_SIZE))
                        .text_color(cx.theme().muted_foreground)
                        .text_right()
                        .child(range),
                )
                .child(chart);
        }
        panel
    }

    fn day_text(&self, date: NaiveDate, cx: &App) -> String {
        let day = self.report.days.get(&date);
        let mut line = if !self.report.history_available {
            format!("{date} · {} · {}", self.progress(cx), self.reward_line(cx))
        } else if let Some(day) = day {
            format!(
                "{date} · {} {} · {}",
                text(cx, "Checked in", "已签账户"),
                day.completed,
                reward_text(&day.rewards, cx)
            )
        } else {
            return format!("{date} · {}", text(cx, "No observations", "无记录或采样"));
        };
        for (unit, b) in day.into_iter().flat_map(|d| &d.trend) {
            line.push_str(&format!(
                " · {} {unit} {} ({}/{})",
                text(cx, "Balance", "余额"),
                balances::amount(b.remaining, cx),
                b.accounts,
                self.report.targets + self.report.excluded
            ));
        }
        line
    }

    pub(super) fn calendar(&self, cx: &mut Context<CheckinView>) -> gpui_kit::Div {
        let today = self.report.today;
        let selected = self.day.unwrap_or(today);
        let start = selected - Duration::days(i64::from(selected.day0()));
        let first = self.report.calendar_start();
        let mut heading = div()
            .flex()
            .flex_wrap()
            .gap(px(theme::CONTROL_GAP))
            .items_center()
            .child(badge::section_heading(
                text(cx, "Calendar · local", "签到月历 · 本机"),
                None,
                cx,
            ))
            .child(start.format("%Y-%m").to_string());
        // 近 30 天可能跨三个月。每次只退到相邻月份，另有直接返回本月的入口。
        for (key, label, destination) in [
            (
                "overview-toggle-month",
                text(cx, "Previous month", "上月"),
                start.pred_opt().filter(|d| *d >= first),
            ),
            (
                "overview-this-month",
                text(cx, "This month", "本月"),
                (selected.month() != today.month()).then_some(today),
            ),
        ] {
            let Some(destination) = destination else {
                continue;
            };
            heading = heading.child(semantics::ghost_button(
                Button::new(key)
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dashboard.day = Some(destination);
                        cx.notify();
                    })),
                false,
                false,
                cx,
            ));
        }
        let mut panel = reading_surface(cx).child(heading);
        let offset = start.weekday().num_days_from_monday() as i64;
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
        for week in 0..6 {
            let monday = start + Duration::days(week * 7 - offset);
            if monday > start && monday.month() != start.month() {
                break;
            }
            let mut row = div().flex().gap(px(4.));
            for col in 0..7 {
                let date = monday + Duration::days(col);
                let mut cell = div().flex_1().min_w_0().text_center();
                if date.month() == start.month() {
                    let label = date.day().to_string();
                    if (first..=today).contains(&date) {
                        let completed =
                            self.report.days.get(&date).is_some_and(|d| d.completed > 0);
                        let button = Button::new(format!("overview-day-{date}"))
                            .w_full()
                            .label(if completed {
                                format!("{label} ✓")
                            } else {
                                label
                            })
                            .accessibility_label(self.day_text(date, cx))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.dashboard.day = Some(date);
                                cx.notify();
                            }));
                        let mut chip = badge::filter_chip(button, date == selected, false, cx);
                        if completed && date != selected {
                            let ok = theme::tone_colors(Tone::Success, cx.theme().mode);
                            chip = chip.bg(ok.fill).border_color(ok.edge).text_color(ok.ink);
                        }
                        cell = cell.child(chip);
                    } else {
                        cell = cell.text_color(cx.theme().muted_foreground).child(label);
                    }
                }
                row = row.child(cell);
            }
            panel = panel.child(row);
        }
        let line = self.day_text(selected, cx);
        panel.child(
            div()
                .id("overview-day-detail")
                .test_support()
                .text_right()
                .aria_label(line.clone())
                .child(line),
        )
    }
}
