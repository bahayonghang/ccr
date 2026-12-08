//! Execution environment Settings tab (search entries + 980px host wrapper).

use super::search::SearchEntry;
use crate::{locales::text, runtime::preferences::SettingsTab as Section, shell::Shell, theme};
use gpui_kit::{
    App, Context, Div, InteractiveElement, ParentElement, Styled, base::TestSupportExt,
    component::ActiveTheme, div, prelude::FluentBuilder, px,
};

/// Declarative search entries for the Execution Environment tab.
pub fn search_entries(cx: &App) -> Vec<SearchEntry> {
    vec![
        SearchEntry {
            id: "environment-local",
            target_id: "settings-env-local",
            tab: Section::Environment,
            parent_expander: None,
            title: text(cx, "Local execution environment", "本地执行环境"),
            summary: text(
                cx,
                "Switch between local machine and remote SSH environments",
                "切换本地环境或管理远程 SSH 执行环境",
            ),
            keywords: "environment local wsl host 执行环境 本地 环境",
        },
        SearchEntry {
            id: "environment-ssh",
            target_id: "settings-env-remote",
            tab: Section::Environment,
            parent_expander: None,
            title: text(cx, "Remote SSH hosts", "远程 SSH 主机"),
            summary: text(
                cx,
                "Configure SSH host connections, credentials and detection",
                "配置远程 SSH 主机连接、密钥校验与工具检测",
            ),
            keywords: "ssh remote host key connection 远程 主机 连接 密钥",
        },
    ]
}

impl Shell {
    pub(super) fn environment_page(&self, cx: &mut Context<Self>) -> Div {
        self.environments
            .update(cx, |view, _| view.diagnostics = false);
        self.remote.update(cx, |view, cx| {
            view.set_connection_status(self.active_environment.state.label(cx), cx)
        });
        let hl_local = self.settings_nav.is_highlighted("settings-env-local");
        let hl_remote = self.settings_nav.is_highlighted("settings-env-remote");
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(theme::SECTION_GAP))
            .child(
                div()
                    .id("settings-env-local")
                    .test_support()
                    .when(hl_local, |el| {
                        el.rounded(px(theme::INPUT_RADIUS))
                            .border_1()
                            .border_color(cx.theme().primary)
                    })
                    .child(self.environments.clone()),
            )
            .child(
                div()
                    .id("settings-env-remote")
                    .test_support()
                    .when(hl_remote, |el| {
                        el.rounded(px(theme::INPUT_RADIUS))
                            .border_1()
                            .border_color(cx.theme().primary)
                    })
                    .child(self.remote.clone()),
            )
    }
}
