//! 根节点底色插件：半透明材质时透明让窗口背板透出，不透明/实色时铺实色 `window-bg`。

use gpui_kit::base::RootPlugin;
use gpui_kit::{
    App, Context, Div, IntoElement, Refineable, Render, Stateful, StyleRefinement, Styled, Window,
    div,
};

use super::plan;

/// Root fill that follows the installed material plan.
pub(super) struct MaterialRoot;

impl MaterialRoot {
    pub(super) fn new(_window: &mut Window, _cx: &mut Context<Self>) -> Self {
        Self
    }
}

impl Render for MaterialRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl RootPlugin for MaterialRoot {
    fn style(&self, surface: &mut Stateful<Div>, _window: &mut Window, cx: &mut App) {
        // 晚于 Kit WindowState 注册，因此覆盖其 tokens.background 底色。
        let fill = if plan(cx).uses_transparent_root() {
            gpui_kit::transparent_black()
        } else {
            crate::theme::layers(cx).window_bg.color()
        };
        surface.style().refine(&StyleRefinement::default().bg(fill));
    }

    fn has_open_layers(&self, _cx: &App) -> bool {
        false
    }
}
