//! 根节点底色插件：半透明材质时透明让窗口背板透出，不透明/实色时铺实色 `window-bg`。

use gpui_kit::base::RootPlugin;
use gpui_kit::component::ActiveTheme;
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
        // 晚于 Kit WindowState 注册，覆盖根底色并同步 CJK FontFallbacks 与字号，
        // 避免 Dialog/Tooltip 等挂在 Root 插件层的浮层回退到系统默认衬线/宋体。
        let fill = if plan(cx).uses_transparent_root() {
            gpui_kit::transparent_black()
        } else {
            crate::theme::layers(cx).window_bg.color()
        };
        surface.style().refine(
            &StyleRefinement::default()
                .bg(fill)
                .font(crate::theme::body_font(cx))
                .text_size(cx.theme().font_size),
        );
    }

    fn has_open_layers(&self, _cx: &App) -> bool {
        false
    }
}
