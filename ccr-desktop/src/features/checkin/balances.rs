use super::*;
use crate::shell::badge;
use crate::theme::Tone;
use gpui_kit::component::{ActiveTheme, Icon, IconName};
use gpui_kit::prelude::FluentBuilder;

pub(super) fn amount(value: f64, cx: &App) -> String {
    if !value.is_finite() {
        return text(cx, "Unavailable", "不可用").to_string();
    }
    // Keep small nonzero balances visible while suppressing floating-point sum noise.
    let rounded = format!("{value:.6}");
    if value != 0. && rounded.parse::<f64>() == Ok(0.) {
        return value.to_string();
    }
    rounded
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}

fn asset_readout(
    label: &'static str,
    value: String,
    ink: gpui_kit::Hsla,
    primary: bool,
    cx: &App,
) -> gpui_kit::Div {
    div()
        .flex()
        .flex_col()
        .items_end()
        .gap(px(1.))
        .min_w(theme::text_size(84.))
        .child(
            div()
                .text_size(theme::text_size(theme::META_SIZE))
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(
            div()
                .text_size(theme::text_size(if primary { 17. } else { 14. }))
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .font_features(theme::tabular_figures())
                .text_color(ink)
                .child(value),
        )
}

#[inline(never)]
pub(super) fn summary(
    data: &CheckinData,
    dashboard: Option<&overview::Dashboard>,
    cx: &App,
) -> gpui_kit::AnyElement {
    if dashboard.is_some_and(|d| d.scope_changed) {
        return super::operations::warning(
            "overview-scope-changed",
            text(
                cx,
                "The selected provider or account changed. Select it again or clear filters.",
                "所选站点或账户已变更，请重新选择或清除筛选。",
            ),
        );
    }
    let (balances, count) = match dashboard {
        Some(d) => (&d.report.balances, d.report.targets + d.report.excluded),
        None => (&data.balances, data.accounts.len()),
    };
    let layers = theme::layers(cx);
    let mode = cx.theme().mode;
    let mut labels = Vec::new();
    let mut panel = surface::surface_card(cx)
        .id("checkin-balance-summary")
        .test_support()
        .flex()
        .flex_col()
        .gap(px(5.))
        .px(px(14.))
        .py(px(if dashboard.is_some() { 8. } else { 6. }));

    if let Some(d) = dashboard {
        let r = &d.report;
        let progress = d.progress(cx);
        let reward = d.reward_line(cx);
        labels.extend([progress.clone(), reward.clone()]);

        let pending_count = r
            .attention
            .len()
            .saturating_sub(r.pending_confirmation + r.failed + r.skipped);
        let ratio_block = if !r.history_available {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    Icon::new(IconName::TriangleAlert)
                        .size(px(theme::NAV_ICON_SIZE))
                        .text_color(theme::tone_colors(Tone::Warning, mode).ink),
                )
                .child(
                    div()
                        .text_size(theme::text_size(theme::SECTION_TITLE_SIZE))
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child(text(cx, "Check-in history unavailable", "签到历史不可用")),
                )
        } else if r.targets == 0 {
            div()
                .flex()
                .flex_wrap()
                .items_baseline()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(theme::text_size(20.))
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .font_features(theme::tabular_figures())
                        .text_color(cx.theme().muted_foreground)
                        .child("0/0"),
                )
                .child(
                    div()
                        .text_size(theme::text_size(theme::BODY_SIZE))
                        .text_color(cx.theme().muted_foreground)
                        .child(text(cx, "No eligible accounts today", "今日无签到目标")),
                )
        } else {
            let pct = (r.completed as f32 / r.targets as f32).clamp(0., 1.);
            let track_fill = if r.completed >= r.targets {
                theme::tone_colors(Tone::Success, mode).ink
            } else {
                cx.theme().primary
            };
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .min_w(px(180.))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_baseline()
                        .gap(px(8.))
                        .child(
                            div()
                                .text_size(theme::text_size(theme::META_SIZE))
                                .text_color(cx.theme().muted_foreground)
                                .child(text(cx, "Today", "今日完成")),
                        )
                        .child(
                            div()
                                .text_size(theme::text_size(theme::DISPLAY_SIZE))
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .font_features(theme::tabular_figures())
                                .child(format!("{}/{}", r.completed, r.targets)),
                        )
                        .when(r.attention.is_empty(), |row| {
                            row.child(
                                badge::icon_tag(
                                    "overview-progress-done",
                                    IconName::Check,
                                    text(cx, "All done", "已完成"),
                                    Tone::Success,
                                    cx,
                                )
                                .test_support(),
                            )
                        })
                        .when(pending_count > 0, |row| {
                            row.child(
                                badge::icon_tag(
                                    "overview-progress-pending",
                                    IconName::Info,
                                    format!("{} {pending_count}", text(cx, "Pending", "待签到")),
                                    Tone::Info,
                                    cx,
                                )
                                .test_support(),
                            )
                        })
                        .when(r.pending_confirmation > 0, |row| {
                            row.child(
                                badge::icon_tag(
                                    "overview-progress-confirm",
                                    IconName::TriangleAlert,
                                    format!(
                                        "{} {}",
                                        text(cx, "To verify", "待确认"),
                                        r.pending_confirmation
                                    ),
                                    Tone::Warning,
                                    cx,
                                )
                                .test_support(),
                            )
                        })
                        .when(r.failed > 0, |row| {
                            row.child(
                                badge::icon_tag(
                                    "overview-progress-failed",
                                    IconName::CircleAlert,
                                    format!("{} {}", text(cx, "Failed", "失败"), r.failed),
                                    Tone::Danger,
                                    cx,
                                )
                                .test_support(),
                            )
                        })
                        .when(r.skipped > 0, |row| {
                            row.child(
                                badge::icon_tag(
                                    "overview-progress-skipped",
                                    IconName::Info,
                                    format!("{} {}", text(cx, "Skipped", "跳过"), r.skipped),
                                    Tone::Neutral,
                                    cx,
                                )
                                .test_support(),
                            )
                        }),
                )
                .child(
                    div()
                        .w(px(220.))
                        .max_w_full()
                        .h(px(3.))
                        .rounded_full()
                        .bg(layers.well.color())
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(gpui_kit::relative(pct))
                                .rounded_full()
                                .bg(track_fill),
                        ),
                )
        };

        let reward_block = div()
            .flex()
            .flex_col()
            .items_end()
            .gap(px(2.))
            .font_features(theme::tabular_figures())
            .child(
                div()
                    .text_size(theme::text_size(theme::META_SIZE))
                    .text_color(cx.theme().muted_foreground)
                    .child(if r.history_available {
                        text(cx, "Verified rewards", "已核实奖励")
                    } else {
                        text(cx, "Rewards", "奖励")
                    }),
            )
            .child(
                div()
                    .text_size(theme::text_size(theme::BODY_SIZE))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_right()
                    .child(reward),
            );

        panel = panel.child(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .justify_between()
                .gap(px(theme::CONTROL_GAP + 4.))
                .child(div().flex_1().min_w(px(200.)).child(ratio_block))
                .child(reward_block),
        );
        let scope = format!(
            "{} · {} {} · {}",
            r.today,
            r.excluded,
            text(
                cx,
                "excluded (disabled, unavailable or unsupported)",
                "个排除项（停用、缺失或不支持）"
            ),
            text(
                cx,
                "Current balance · last 24 hours",
                "当前余额 · 最近 24 小时"
            )
        );
        labels.push(scope.clone());
        panel = panel.child(
            div()
                .text_color(cx.theme().muted_foreground)
                .text_size(theme::text_size(theme::META_SIZE))
                .font_features(theme::tabular_figures())
                .child(scope),
        );
        if balances.groups.is_empty() {
            let empty = text(cx, "No matching current balances", "当前范围暂无有效余额");
            labels.push(empty.into());
            panel = panel.child(
                div()
                    .pt(px(8.))
                    .border_t_1()
                    .border_color(layers.divider.color())
                    .text_size(theme::text_size(theme::META_SIZE))
                    .text_color(cx.theme().muted_foreground)
                    .child(empty),
            );
        }
    }

    for (row_idx, (currency, group)) in balances.groups.iter().enumerate() {
        let from = group.from.format("%Y-%m-%d %H:%M:%S");
        let to = group.to.format("%Y-%m-%d %H:%M:%S");
        let range = if group.from == group.to {
            format!("{from} UTC")
        } else {
            format!("{from} – {to} UTC")
        };
        let coverage = format!(
            "{}/{} {} · {range}",
            group.accounts,
            count,
            if count == 1 {
                text(cx, "account", "个账户")
            } else {
                text(cx, "accounts", "个账户")
            }
        );
        labels.push(format!("{currency} · {coverage}"));

        let balance_val = amount(group.remaining, cx);
        let total_val = amount(group.total, cx);
        let used_val = amount(group.used, cx);
        labels.push(format!("{} {balance_val}", text(cx, "Balance", "当前余额")));
        labels.push(format!("{} {total_val}", text(cx, "Total quota", "总额度")));
        labels.push(format!("{} {used_val}", text(cx, "Used", "已消耗")));

        let metrics = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(theme::SECTION_GAP))
            .child(asset_readout(
                text(cx, "Balance", "当前余额"),
                balance_val,
                theme::tone_colors(Tone::Success, mode).ink,
                true,
                cx,
            ))
            .child(
                div()
                    .pl(px(theme::CONTROL_GAP + 4.))
                    .border_l_1()
                    .border_color(layers.divider.color())
                    .child(asset_readout(
                        text(cx, "Total quota", "总额度"),
                        total_val,
                        cx.theme().primary,
                        false,
                        cx,
                    )),
            )
            .child(
                div()
                    .pl(px(theme::CONTROL_GAP + 4.))
                    .border_l_1()
                    .border_color(layers.divider.color())
                    .child(asset_readout(
                        text(cx, "Used", "已消耗"),
                        used_val,
                        theme::tone_colors(Tone::Warning, mode).ink,
                        false,
                        cx,
                    )),
            );

        panel = panel.child(
            div()
                .when(dashboard.is_some() || row_idx > 0, |row| {
                    row.pt(px(5.))
                        .border_t_1()
                        .border_color(layers.divider.color())
                })
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(theme::CONTROL_GAP + 4.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .min_w(px(160.))
                        .child(div().flex().items_center().child(badge::tag(
                            SharedString::from(format!("checkin-currency-{currency}")),
                            currency.clone(),
                            Tone::Neutral,
                            cx,
                        )))
                        .child(
                            div()
                                .text_size(theme::text_size(theme::META_SIZE))
                                .text_color(cx.theme().muted_foreground)
                                .font_features(theme::tabular_figures())
                                .child(coverage),
                        ),
                )
                .child(metrics),
        );
    }
    let mut omitted = Vec::new();
    for (n, label) in [
        (
            balances.missing,
            text(cx, "No stored balance", "无余额快照"),
        ),
        (balances.unusable, text(cx, "Unusable values", "读数不可用")),
        (
            balances.stale,
            text(cx, "Stale (>24h)", "已过期（超过 24 小时）"),
        ),
        (balances.unknown_unit, text(cx, "Unknown unit", "单位未知")),
    ] {
        if n > 0 {
            omitted.push(format!("{label} · {n}/{count}"));
        }
    }
    if !omitted.is_empty() {
        let note = omitted.join("   ·   ");
        labels.push(note.clone());
        panel = panel.child(
            div()
                .when(!balances.groups.is_empty(), |row| {
                    row.pt(px(6.))
                        .border_t_1()
                        .border_color(layers.divider.color())
                })
                .text_color(cx.theme().muted_foreground)
                .text_size(theme::text_size(theme::META_SIZE))
                .font_features(theme::tabular_figures())
                .child(note),
        );
    }
    panel
        .aria_label(SharedString::from(labels.join(" · ")))
        .into_any_element()
}
