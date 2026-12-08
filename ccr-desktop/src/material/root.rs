//! 根节点底色插件：Mica 时透明让窗口材质透出，不透明时铺实色 `window-bg`。

use gpui_kit::base::RootPlugin;
use gpui_kit::{
    App, Context, Div, IntoElement, Refineable, Render, Stateful, StyleRefinement, Styled, Window,
    div,
};

use super::{MaterialPlan, plan};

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
        let fill = match plan(cx) {
            MaterialPlan::Mica => gpui_kit::transparent_black(),
            MaterialPlan::Opaque => crate::theme::layers(cx).window_bg.color(),
        };
        surface.style().refine(&StyleRefinement::default().bg(fill));
    }

    fn has_open_layers(&self, _cx: &App) -> bool {
        false
    }
}
