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
    let statuses = match view.snapshot.as_deref() {
        Some(InsightsSnapshot::Sessions { statuses, .. }) => statuses.as_slice(),
        _ => &[],
    };
    // 平台作用域锁定提供方：不渲染 chip，只写一行说明。
    if let Some(agent) = view.locked_agent() {
        let short = match statuses.iter().find(|s| s.agent == agent) {
            Some(status) => reading(status, cx).1,
            None => text(cx, "unknown", "未知").to_string(),
        };
        let line = text(
            cx,
            "Showing {name} sessions · Source scan: {state}",
            "只显示 {name} 会话 · 来源探测：{state}",
        )
        .replace("{name}", agent_name(agent))
        .replace("{state}", &short);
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
    for agent in AgentSessionAgentId::ALL {
        let status = statuses.iter().find(|s| s.agent == agent);
        let pressed = view.agents.contains(&agent);
        row = row.child(provider_chip(agent, status, pressed, cx));
    }
    row.into_any_element()
}

fn reading(status: &AgentSessionProviderStatus, cx: &App) -> (bool, String) {
    let short = match status.availability {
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
    };
    // 探测不可用时，归档中仍可能有历史摘要。
    (true, short)
}

// 每个 chip 在独立函数里构建，避免增大 render 栈帧（Windows UI 线程只有 1 MiB）。
fn provider_chip(
    agent: AgentSessionAgentId,
    status: Option<&AgentSessionProviderStatus>,
    pressed: bool,
    cx: &mut Context<InsightsView>,
) -> AnyElement {
    let name = agent_name(agent);
    let availability = status.map(|s| s.availability);
    let (selectable, short) = match status {
        Some(status) => reading(status, cx),
        None => (true, text(cx, "unknown", "未知").to_string()),
    };
    let mode = cx.theme().mode;
    let label = format!("{name} · {short}");
    let indicator: AnyElement = match availability {
        Some(ProviderAvailability::Available) => {
            badge::dot(theme::platform_color(agent.as_str(), mode)).into_any_element()
        }
        Some(ProviderAvailability::NoData) | None => {
            badge::dot(cx.theme().muted_foreground).into_any_element()
        }
        Some(ProviderAvailability::NotInstalled) => {
            badge::hollow_dot(cx.theme().muted_foreground).into_any_element()
        }
        Some(ProviderAvailability::Error) => Icon::new(IconName::CircleAlert)
            .size(px(theme::META_SIZE))
            .text_color(theme::tone_colors(Tone::Danger, mode).ink)
            .into_any_element(),
    };
    let mut button = Button::new(SharedString::from(format!(
        "session-provider-{}",
        agent.as_str()
    )))
    .accessibility_label(label.clone())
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
    // 不可读时 tooltip 给出提供方报告的错误类别，不含路径或正文；挂在外层包装上，禁用时也可见。
    let error_tip = (availability == Some(ProviderAvailability::Error)).then(|| {
        status
            .and_then(|s| s.error_category.clone())
            .unwrap_or_else(|| text(cx, "Unknown error", "未知错误").into())
    });
    if selectable {
        let agent_id = agent;
        button = button
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_session_agent(agent_id, cx)));
    }
    let chip = badge::filter_chip(button, pressed && selectable, !selectable, cx);
    if let Some(category) = error_tip {
        // 类别来自提供方，只有完整匹配的静态文案能进入提示和无障碍描述。
        let message = match category.as_str() {
            "discovery_failed" => text(cx, "Source scan failed", "来源探测失败"),
            "permission_denied" => text(cx, "Permission denied", "权限不足"),
            _ => text(cx, "Unknown error", "未知错误"),
        };
        return crate::shell::flat_tooltip::button(
            SharedString::from(format!("session-provider-tip-{}", agent.as_str())),
            chip,
            message,
        )
        .into_any_element();
    }
    if availability == Some(ProviderAvailability::NotInstalled) {
        chip.border_dashed()
            .border_color(rgb(theme::palette(mode).subtle))
            .into_any_element()
    } else {
        chip.into_any_element()
    }
}
