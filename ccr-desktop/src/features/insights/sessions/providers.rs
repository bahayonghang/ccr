//! Provider chips show discovery results but filter the archive independently.
use crate::features::insights::{InsightsSnapshot, InsightsView};
use crate::{
    locales::text,
    shell::badge,
    theme::{self, Tone},
};
use ccr_store::sessions::{AgentSessionAgentId, AgentSessionProviderStatus, ProviderAvailability};
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{ActiveTheme, Icon, IconName, button::Button};
use gpui_kit::{
    AnyElement, App, Context, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, div, px, rgb,
};

/// Display name of a session family.
pub(super) fn agent_name(agent: AgentSessionAgentId) -> &'static str {
    match agent {
        AgentSessionAgentId::Grok => "Grok",
        AgentSessionAgentId::Claude => "Claude",
        AgentSessionAgentId::Codex => "Codex",
        AgentSessionAgentId::OpenCode => "OpenCode",
        AgentSessionAgentId::Pi => "Pi",
        AgentSessionAgentId::Omp => "OMP",
        AgentSessionAgentId::Antigravity => "Antigravity",
        AgentSessionAgentId::Kimi => "Kimi",
    }
}

pub(super) fn providers(
    view: &InsightsView,
    narrow: bool,
    cx: &mut Context<InsightsView>,
) -> AnyElement {
    // 平台作用域锁定提供方：不渲染 chip，只写一行说明。
    if let Some(agent) = view.locked_agent() {
        let mut line = text(cx, "Showing {name} sessions", "只显示 {name} 会话")
            .replace("{name}", agent_name(agent));
        if let Some(InsightsSnapshot::Sessions { statuses, .. }) = view.snapshot.as_deref()
            && let Some(status) = statuses.iter().find(|status| status.agent == agent)
        {
            line.push_str(text(cx, " · Source scan: ", " · 来源探测："));
            line.push_str(&reading(status, cx));
        }
        return div()
            .id("session-providers-locked")
            .test_support()
            .role(Role::Status)
            .aria_label(line.clone())
            .flex_shrink_0()
            .text_size(crate::theme::text_size(theme::META_SIZE))
            .text_color(cx.theme().muted_foreground)
            .child(line)
            .into_any_element();
    }
    let Some(InsightsSnapshot::Sessions { statuses, .. }) = view.snapshot.as_deref() else {
        return div().into_any_element();
    };
    let scope = text(cx, "Source scan · Filter archive", "来源探测 · 筛选归档");
    let mut row = div()
        .id("session-providers")
        .test_support()
        .role(Role::Group)
        .aria_label(scope)
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(theme::CONTROL_GAP))
        .child(
            div()
                .flex_shrink_0()
                .text_size(theme::text_size(theme::META_SIZE))
                .text_color(cx.theme().muted_foreground)
                .child(scope),
        );
    if narrow {
        row = row.overflow_x_scroll().restrict_scroll_to_axis();
    } else {
        row = row.flex_wrap();
    }
    for status in statuses {
        let pressed = view.agents.contains(&status.agent);
        row = row.child(provider_chip(status, pressed, cx));
    }
    row.into_any_element()
}

fn reading(status: &AgentSessionProviderStatus, cx: &App) -> String {
    match status.availability {
        ProviderAvailability::Available => {
            let count = status.source_count;
            if count == 1 {
                text(cx, "1 source", "1 个来源").to_string()
            } else {
                text(cx, "{n} sources", "{n} 个来源").replace("{n}", &count.to_string())
            }
        }
        ProviderAvailability::NoData => text(cx, "no files", "无文件").into(),
        ProviderAvailability::NotInstalled => text(cx, "not installed", "未安装").into(),
        ProviderAvailability::Error => text(cx, "unreadable", "不可读").into(),
    }
}

// 每个 chip 在独立函数里构建，避免增大 render 栈帧（Windows UI 线程只有 1 MiB）。
fn provider_chip(
    status: &AgentSessionProviderStatus,
    pressed: bool,
    cx: &mut Context<InsightsView>,
) -> AnyElement {
    let agent = status.agent;
    let name = agent_name(agent);
    let short = reading(status, cx);
    let mode = cx.theme().mode;
    let label = format!("{name} · {short}");
    let indicator: AnyElement = match status.availability {
        ProviderAvailability::Available => {
            badge::dot(theme::platform_color(agent.as_str(), mode)).into_any_element()
        }
        ProviderAvailability::NoData => badge::dot(cx.theme().muted_foreground).into_any_element(),
        ProviderAvailability::NotInstalled => {
            badge::hollow_dot(cx.theme().muted_foreground).into_any_element()
        }
        ProviderAvailability::Error => Icon::new(IconName::CircleAlert)
            .size(px(theme::META_SIZE))
            .text_color(theme::tone_colors(Tone::Danger, mode).ink)
            .into_any_element(),
    };
    let button = Button::new(SharedString::from(format!(
        "session-provider-{}",
        agent.as_str()
    )))
    .accessibility_label(label.clone())
    .on_click(cx.listener(move |this, _, _, cx| this.toggle_session_agent(agent, cx)))
    .child(
        div()
            .flex()
            .items_center()
            .gap(px(theme::SELECTION_RADIUS + 2.))
            .font_features(theme::tabular_figures())
            .whitespace_nowrap()
            .child(indicator)
            .child(label),
    );
    // 未安装或不可读只说明本次探测结果，归档中仍可能有历史摘要。
    let chip = badge::filter_chip(button, pressed, false, cx);
    if status.availability == ProviderAvailability::NotInstalled {
        chip.border_dashed()
            .border_color(rgb(theme::palette(mode).subtle))
            .into_any_element()
    } else {
        chip.into_any_element()
    }
}
