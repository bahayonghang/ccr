//! Isolated sidebar navigation entity mounted as a GPUI cached view.
use super::{Destination, Lens, Shell};
use crate::{locales::text, theme};
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{ActiveTheme, IconNamed};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    Context, InteractiveElement, IntoElement, ParentElement, Render, StatefulInteractiveElement,
    Styled, WeakEntity, Window, div, px,
};

pub(super) struct SidebarView {
    shell: WeakEntity<Shell>,
    brand: std::sync::Arc<gpui_kit::Image>,
    renders: usize,
}

impl SidebarView {
    pub(super) fn new(shell: WeakEntity<Shell>) -> Self {
        Self {
            shell,
            brand: std::sync::Arc::new(gpui_kit::Image::from_bytes(
                gpui_kit::ImageFormat::Png,
                include_bytes!("../../../ccr-ui/public/icons/icon.png").to_vec(),
            )),
            renders: 0,
        }
    }

    pub(super) fn render_count(&self) -> usize {
        self.renders
    }
}

impl Render for SidebarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders = self.renders.wrapping_add(1);
        let Some(shell) = self.shell.upgrade() else {
            return div().size_full().into_any_element();
        };
        let (active_destination, fixture, navigation_focus, main_focus) = {
            let shell = shell.read(cx);
            (
                shell.destination,
                shell.fixture,
                shell.navigation_focus.clone(),
                shell.main_focus.clone(),
            )
        };
        let mode = cx.theme().mode;
        let material = theme::material(mode, window.viewport_size());
        let diag = crate::frame_diagnostics::overrides();
        let chrome_bg = if diag.skip_material {
            cx.theme().muted
        } else {
            material.chrome
        };
        let nav_focus_key = navigation_focus.clone();
        let main_focus_key = main_focus.clone();
        let mut navigation = div()
            .id("shell-navigation")
            .test_support()
            .role(gpui_kit::Role::Navigation)
            .aria_label(text(cx, "Navigation", "导航"))
            .track_focus(&navigation_focus)
            .tab_stop(false)
            .on_key_down(move |event: &gpui_kit::KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "down" => {
                        window.focus_next(cx);
                        if !nav_focus_key.contains_focused(window, cx) {
                            window.focus(&nav_focus_key, cx);
                            window.focus_next(cx);
                        }
                    }
                    "up" => {
                        window.focus_prev(cx);
                        if !nav_focus_key.contains_focused(window, cx) {
                            window.focus(&main_focus_key, cx);
                            window.focus_prev(cx);
                        }
                    }
                    _ => return,
                }
                cx.stop_propagation();
            })
            .size_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .p(px(theme::NAV_PADDING))
            .gap(px(theme::NAV_ROW_GAP))
            // chrome 导轨：与纸面并列（不嵌套），左侧 20px 外角，右侧亮边即分隔线。
            .bg(chrome_bg)
            .rounded_l(px(theme::SHEET_RADIUS))
            .border_1()
            .border_color(if diag.skip_material {
                cx.theme().border
            } else {
                material.highlight
            });
        if !diag.skip_material {
            navigation = navigation.shadow(vec![material.rim.clone()]);
        }
        if !diag.skip_chrome {
            navigation = navigation.child(brand_header(self.brand.clone(), fixture, cx));
            let items = Shell::nav_items();
            let (primary, pinned) = items.split_at(12);
            let mut routes = div()
                .id("shell-nav-routes")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(theme::NAV_ROW_GAP));
            for (index, (id, destination, en, zh)) in primary.iter().copied().enumerate() {
                if index == 1 {
                    routes = routes.child(section_title("Configuration", "配置中心", cx));
                } else if index == 3 {
                    routes = routes.child(section_title("Platforms", "平台", cx));
                } else if index == 8 {
                    routes = routes.child(section_title("Tools", "工具", cx));
                }
                routes = routes.child(nav_button(
                    self.shell.clone(),
                    id,
                    destination,
                    active_destination == destination,
                    en,
                    zh,
                    cx,
                ));
            }
            navigation = navigation.child(routes);
            for (id, destination, en, zh) in pinned.iter().copied() {
                navigation = navigation.child(
                    div()
                        .flex_shrink_0()
                        .border_t_1()
                        .border_color(cx.theme().sidebar_border)
                        .pt(px(theme::NAV_ROW_GAP))
                        .child(nav_button(
                            self.shell.clone(),
                            id,
                            destination,
                            active_destination == destination,
                            en,
                            zh,
                            cx,
                        )),
                );
            }
            navigation = navigation.child(
                div()
                    .flex_shrink_0()
                    .px(px(theme::CONTROL_GAP))
                    .text_size(crate::theme::text_size(theme::META_SIZE))
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("CCR {}", env!("CARGO_PKG_VERSION"))),
            );
        }
        navigation.into_any_element()
    }
}

fn brand_header(
    brand: std::sync::Arc<gpui_kit::Image>,
    fixture: bool,
    cx: &gpui_kit::App,
) -> impl IntoElement {
    div()
        .h(px(theme::NAV_BRAND_HEIGHT))
        .mb(px(theme::CONTROL_GAP))
        .line_height(gpui_kit::relative(1.3))
        .flex()
        .items_center()
        .gap(px(theme::CONTROL_GAP))
        .child(
            div()
                .id("brand-mark")
                .test_support()
                .role(gpui_kit::Role::Image)
                .aria_label("CCR")
                .size(px(28.))
                .flex_shrink_0()
                .child(gpui_kit::img(brand).size_full()),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(crate::theme::text_size(16.))
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child("CCR"),
                )
                .child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .text_size(crate::theme::text_size(theme::META_SIZE))
                        .child(if fixture {
                            text(cx, "Demo data", "演示数据")
                        } else {
                            text(cx, "Workbench", "运行工作台")
                        }),
                ),
        )
}

// 导航项构建放在独立函数中，避免增大 render 栈帧（Windows UI 线程只有 1 MiB）。
fn nav_button(
    shell: WeakEntity<Shell>,
    id: &'static str,
    destination: Destination,
    selected: bool,
    en: &'static str,
    zh: &'static str,
    cx: &gpui_kit::App,
) -> impl IntoElement {
    let colors = cx.theme();
    let settings = destination == Destination::Settings;
    let nav = theme::nav_colors(colors.mode);
    // 平台图标默认中性，hover / 选中时显示平台身份色；非平台图标选中时为主色。
    let identity = destination
        .platform()
        .map(|p| theme::platform_color(p.short_name(), colors.mode));
    let icon_ink = match (selected, identity) {
        (true, Some(identity)) => identity,
        (true, None) => colors.primary,
        (false, _) => colors.muted_foreground,
    };
    let icon_hover = identity.unwrap_or(if selected {
        colors.primary
    } else {
        colors.sidebar_foreground
    });
    let mut copy = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(3.))
        .child(div().text_ellipsis().child(text(cx, en, zh)));
    if settings {
        let mode = if colors.mode.is_dark() {
            text(cx, "Dark", "深色")
        } else {
            text(cx, "Light", "浅色")
        };
        let summary = format!("{mode} · {}", text(cx, "English", "中文"));
        copy = copy.child(
            div()
                .id("nav-settings-summary")
                .test_support()
                .aria_label(summary.clone())
                .text_size(crate::theme::text_size(theme::META_SIZE))
                .font_weight(gpui_kit::FontWeight::NORMAL)
                .text_color(colors.muted_foreground)
                .child(summary),
        );
    }
    gpui_kit::base::Button::new(id)
        .accessibility_label(text(cx, en, zh))
        .aria_toggled(if selected {
            gpui_kit::accesskit::Toggled::True
        } else {
            gpui_kit::accesskit::Toggled::False
        })
        .group(id)
        .w_full()
        .flex_shrink_0()
        .h(theme::text_size(if settings {
            50.
        } else {
            theme::NAV_ROW_HEIGHT
        }))
        .px(px(theme::CONTROL_GAP))
        .rounded(px(theme::PILL_RADIUS))
        // 2px 透明边框只为键盘焦点环预留位置，选中态不画边框。
        .border_2()
        .border_color(gpui_kit::transparent_black())
        .bg(if selected {
            nav.selected
        } else {
            gpui_kit::transparent_black()
        })
        .when(selected, |el| el.shadow(vec![nav.rim.clone()]))
        .text_color(if selected {
            colors.primary
        } else {
            colors.sidebar_foreground
        })
        .font_weight(if selected {
            gpui_kit::FontWeight::SEMIBOLD
        } else {
            gpui_kit::FontWeight::NORMAL
        })
        .hover(|style| style.bg(if selected { nav.selected } else { nav.hover }))
        .active(|style| style.bg(nav.pressed))
        .focus_visible(|style| style.border_color(colors.ring))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_start()
                .gap(px(theme::CONTROL_GAP))
                .child(
                    gpui_kit::svg()
                        .path(destination.icon().path())
                        .flex_shrink_0()
                        .size(px(theme::NAV_ICON_SIZE))
                        .text_color(icon_ink)
                        .group_hover(id, |style| style.text_color(icon_hover)),
                )
                .child(copy),
        )
        .on_click(move |_, window, cx| {
            if let Some(shell) = shell.upgrade() {
                shell.update(cx, |shell, cx| {
                    shell.go(destination, Lens::Primary, window, cx)
                });
            }
        })
}

fn section_title(en: &'static str, zh: &'static str, cx: &gpui_kit::App) -> impl IntoElement {
    // 与上一组间距 12px（8px + 列间距 4px），标题到首行 4px。
    div()
        .pt(px(theme::CONTROL_GAP))
        .px(px(theme::CONTROL_GAP))
        .line_height(gpui_kit::relative(1.))
        .flex()
        .items_center()
        .gap(px(theme::CONTROL_GAP))
        .text_size(crate::theme::text_size(theme::META_SIZE))
        .font_weight(gpui_kit::FontWeight::MEDIUM)
        .text_color(cx.theme().muted_foreground)
        .child(text(cx, en, zh))
        .child(div().flex_1().h(px(1.)).bg(cx.theme().border))
}
