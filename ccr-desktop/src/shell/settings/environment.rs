//! Execution environment Settings tab (search entries + 980px responsive host wrapper, #356).

use super::controls::CARD_RADIUS;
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
            keywords: "environment local wsl host switch 执行环境 本地 环境 切换",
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
            keywords: "ssh remote host key credentials connection probe 远程 主机 连接 密钥 凭据",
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
        let layers = theme::layers(cx);
        let primary = cx.theme().primary;

        div()
            .w_full()
            .min_w_0()
            .overflow_x_hidden()
            .flex()
            .flex_col()
            .gap(px(theme::SECTION_GAP))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .children(self.settings_nav.scroll_reveal_marker("settings-env-local"))
                    .child(
                        div()
                            .id("settings-env-local")
                            .test_support()
                            .w_full()
                            .min_w_0()
                            .when(hl_local, |el| {
                                el.rounded(px(CARD_RADIUS))
                                    .border_1()
                                    .border_color(primary)
                                    .bg(layers.card_hover.color())
                                    .p(px(4.))
                            })
                            .child(self.environments.clone()),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .children(
                        self.settings_nav
                            .scroll_reveal_marker("settings-env-remote"),
                    )
                    .child(
                        div()
                            .id("settings-env-remote")
                            .test_support()
                            .w_full()
                            .min_w_0()
                            .when(hl_remote, |el| {
                                el.rounded(px(CARD_RADIUS))
                                    .border_1()
                                    .border_color(primary)
                                    .bg(layers.card_hover.color())
                                    .p(px(4.))
                            })
                            .child(self.remote.clone()),
                    ),
            )
    }
}
