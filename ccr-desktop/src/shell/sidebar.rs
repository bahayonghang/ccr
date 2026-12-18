//! Isolated sidebar navigation entity mounted as a GPUI cached view.
use super::{Destination, Lens, Shell};
use crate::{locales::text, theme};
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{ActiveTheme, IconNamed};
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        let diag = crate::frame_diagnostics::overrides();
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
            // 侧栏与主内容区共用 sheet 雾面层，顶部以 1px sheet-edge 与标题栏分隔。
            .bg(theme::layers(cx).sheet.color())
            .border_t(px(theme::SHEET_EDGE))
            .border_color(cx.theme().border)
            .gap(px(theme::NAV_ROW_GAP));
        if !diag.skip_chrome {
            navigation = navigation.child(brand_header(self.brand.clone(), fixture, cx));
            let items = Shell::nav_items();
            let (primary, pinned) = items.split_at(12);
            let mut routes = div()
                .id("shell-nav-routes")
                .test_support()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(theme::NAV_ROW_GAP));
            for (index, (id, destination, en, zh)) in primary.iter().copied().enumerate() {
                if index == 1 {
                    routes = routes.child(section_title(
                        "nav-group-configuration",
                        "Configuration",
                        "配置中心",
                        cx,
                    ));
                } else if index == 3 {
                    routes = routes.child(section_title(
                        "nav-group-platforms",
                        "Platforms",
                        "平台",
                        cx,
                    ));
                } else if index == 8 {
                    routes = routes.child(section_title("nav-group-tools", "Tools", "工具", cx));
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
                        .id("shell-settings-dock")
                        .test_support()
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
            let version = format!("CCR {}", env!("CARGO_PKG_VERSION"));
            navigation = navigation.child(
                div()
                    .id("shell-version")
                    .test_support()
                    .aria_label(version.clone())
                    .flex_shrink_0()
                    .px(px(theme::CONTROL_GAP))
                    .text_size(crate::theme::text_size(theme::META_SIZE))
                    .text_color(cx.theme().muted_foreground)
                    .child(version),
            );
        }
        navigation.into_any_element()
    }
}

#[inline(never)]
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

// 平台图标默认中性，hover / 选中时显示平台身份色；非平台图标选中时为主色。
fn nav_icon_colors(
    destination: Destination,
    selected: bool,
    cx: &gpui_kit::App,
) -> (gpui_kit::Hsla, gpui_kit::Hsla) {
    let colors = cx.theme();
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
    (icon_ink, icon_hover)
}

// 导航项构建放在独立函数中，避免增大 render 栈帧（Windows UI 线程只有 1 MiB）。
#[inline(never)]
fn nav_button(
    shell: WeakEntity<Shell>,
    id: &'static str,
    destination: Destination,
    selected: bool,
    en: &'static str,
    zh: &'static str,
    cx: &gpui_kit::App,
) -> gpui_kit::base::Button {
    let colors = cx.theme();
    let settings = destination == Destination::Settings;
    let (icon_ink, icon_hover) = nav_icon_colors(destination, selected, cx);
    let mut copy = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(3.))
        .child(div().text_ellipsis().child(text(cx, en, zh)));
    if settings {
        let mode = match theme::color_scheme(cx) {
            theme::ColorScheme::Oled => text(cx, "OLED", "纯黑"),
            theme::ColorScheme::Dark => text(cx, "Dark", "深色"),
            theme::ColorScheme::Light => text(cx, "Light", "浅色"),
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
    let row_style = super::nav_indicator::row_style(cx);
    let mut button = gpui_kit::base::Button::new(id)
        .accessibility_label(text(cx, en, zh))
        .aria_toggled(if selected {
            gpui_kit::accesskit::Toggled::True
        } else {
            gpui_kit::accesskit::Toggled::False
        })
        .group(id)
        .relative()
        .w_full()
        .flex_shrink_0()
        .h(theme::text_size(if settings {
            50.
        } else {
            theme::NAV_ROW_HEIGHT
        }))
        .px(px(theme::CONTROL_GAP))
        .rounded(px(super::nav_indicator::NAV_SELECTION_RADIUS))
        // 2px 透明边框只为键盘焦点环预留位置，选中态不画边框。
        .border_2()
        .border_color(gpui_kit::transparent_black())
        .bg(if selected {
            row_style.selected
        } else {
            gpui_kit::transparent_black()
        })
        .text_color(colors.sidebar_foreground)
        .font_weight(if selected {
            gpui_kit::FontWeight::SEMIBOLD
        } else {
            gpui_kit::FontWeight::NORMAL
        })
        .hover(move |style| {
            style.bg(if selected {
                row_style.selected
            } else {
                row_style.hover
            })
        })
        .active(move |style| {
            style.bg(if selected {
                row_style.selected
            } else {
                row_style.pressed
            })
        })
        .focus_visible(|style| style.border_color(colors.ring));
    if selected {
        button = button.child(super::nav_indicator::left_pill(cx));
    }
    button
        .child(
            div()
                .id(gpui_kit::SharedString::from(format!("{id}-content")))
                .test_support()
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

/// 导航按钮含 2px 透明焦点预留边框与 8px 水平内边距，图标列左缘距路由区左缘 10px。
const NAV_ICON_INSET: f32 = theme::CONTROL_GAP + 2.;

fn section_title_label(
    id: &'static str,
    label: &'static str,
    cx: &gpui_kit::App,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .line_height(gpui_kit::relative(1.))
        .text_size(crate::theme::text_size(theme::META_SIZE))
        .font_weight(gpui_kit::FontWeight::NORMAL)
        .text_color(cx.theme().muted_foreground)
        .child(label)
}

#[inline(never)]
fn section_title(
    id: &'static str,
    en: &'static str,
    zh: &'static str,
    cx: &gpui_kit::App,
) -> impl IntoElement {
    let label = text(cx, en, zh);
    // 去掉右侧 hairline，用留白分组：组前 16px（容器行距 4px + 顶部内边距 12px），
    // 标题到首行 4px（仅容器行距），文字左缘与导航图标列对齐（10px）。
    div()
        .flex_shrink_0()
        .pt(px(theme::SECTION_GAP - theme::NAV_ROW_GAP))
        .pl(px(NAV_ICON_INSET))
        .pr(px(theme::CONTROL_GAP))
        .child(
            section_title_label(id, label, cx)
                .test_support()
                .aria_label(label),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{ConfigSource, Services};
    use ccr_app::runtime::RuntimeOwner;
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{AppContext, TestAppContext, WindowOptions};
    use std::time::Duration;

    #[gpui_kit::test]
    fn sidebar_tonal_selection_omits_rim_shadow_and_keeps_platform_icon_rule(
        cx: &mut TestAppContext,
    ) {
        cx.executor().allow_parking();
        let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
        let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
        let (handle, shell) = cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    Shell::new_with_preferences(
                        Services::new(
                            owner.handle(),
                            ConfigSource::Fixture {
                                profiles: root.path().join("missing.toml"),
                                registry: root.path().join("registry.toml"),
                                delay: Duration::ZERO,
                            },
                        ),
                        Ok(Default::default()),
                        window,
                        cx,
                    )
                })
            })
            .unwrap_or_else(|e| panic!("window: {e}"))
        });
        cx.update_window(handle, |_, window, cx| {
            let weak = shell.downgrade();
            for preference in [theme::Preference::Light, theme::Preference::Dark] {
                theme::apply(preference, window, cx);
                window.render_frame(cx);
                let mode = cx.theme().mode;
                let colors = cx.theme();

                // 侧栏选中项不带内高光或投影。
                for (selected, dest, id, en, zh) in [
                    (
                        true,
                        Destination::Dashboard,
                        "probe-dashboard",
                        "Overview",
                        "运行概览",
                    ),
                    (
                        false,
                        Destination::ClaudeCode,
                        "probe-claude",
                        "Claude Code",
                        "Claude Code",
                    ),
                    (
                        true,
                        Destination::ClaudeCode,
                        "probe-claude-sel",
                        "Claude Code",
                        "Claude Code",
                    ),
                ] {
                    let mut row = nav_button(weak.clone(), id, dest, selected, en, zh, cx);
                    assert!(
                        row.style().box_shadow.is_none(),
                        "sidebar nav_button ({id}) must not carry rim or drop shadow"
                    );
                }

                // 平台图标默认中性、hover 或选中时显示平台身份色；非平台图标选中时为主色。
                let claude_identity = theme::platform_color("claude", mode);
                assert_eq!(
                    nav_icon_colors(Destination::ClaudeCode, false, cx),
                    (colors.muted_foreground, claude_identity)
                );
                assert_eq!(
                    nav_icon_colors(Destination::ClaudeCode, true, cx),
                    (claude_identity, claude_identity)
                );
                assert_eq!(
                    nav_icon_colors(Destination::Dashboard, false, cx),
                    (colors.muted_foreground, colors.sidebar_foreground)
                );
                assert_eq!(
                    nav_icon_colors(Destination::Dashboard, true, cx),
                    (colors.primary, colors.primary)
                );

                // 点击切换侧栏目的地后，新选中项绘出 tonal tint 且无未聚焦边框。
                window.click("nav-claude-code", cx);
                window.render_frame(cx);
                let nav = theme::nav_colors(cx);
                let claude_bounds = window
                    .find("nav-claude-code")
                    .bounds()
                    .scale(window.scale_factor());
                let quads = window.painted_quads();
                assert!(
                    quads.iter().any(|quad| {
                        quad.bounds == claude_bounds
                            && quad.background == gpui_kit::Background::from(nav.selected)
                    }),
                    "missing neutral selection fill on selected sidebar row"
                );
                // 选中项左侧绘出 3px 宽圆角强调色竖条。
                let accent = gpui_kit::Background::from(cx.theme().primary);
                let pill_w =
                    crate::shell::nav_indicator::NAV_INDICATOR_WIDTH * window.scale_factor();
                assert!(
                    quads.iter().any(|quad| {
                        quad.background == accent
                            && (quad.bounds.size.width.as_f32() - pill_w).abs() <= 0.5
                            && quad.bounds.origin.y.as_f32() >= claude_bounds.origin.y.as_f32()
                            && quad.bounds.bottom().as_f32() <= claude_bounds.bottom().as_f32()
                    }),
                    "missing 3px left accent indicator pill on selected sidebar row"
                );
                assert!(
                    !quads.iter().any(|quad| {
                        quad.bounds == claude_bounds
                            && quad.border_widths.left.as_f32() > 0.
                            && quad.border_color.a > 0.
                    }),
                    "unfocused selected sidebar row must not paint a visible border"
                );

                window.click("nav-dashboard", cx);
                window.render_frame(cx);
            }
            window.remove_window();
        })
        .unwrap_or_else(|e| panic!("sidebar tonal test: {e}"));
        owner.shutdown();
    }

    #[gpui_kit::test]
    fn sidebar_group_headings_use_quiet_muted_typography_and_preserve_locales(
        cx: &mut TestAppContext,
    ) {
        cx.executor().allow_parking();
        let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
        let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
        let (handle, _) = cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    Shell::new_with_preferences(
                        Services::new(
                            owner.handle(),
                            ConfigSource::Fixture {
                                profiles: root.path().join("missing.toml"),
                                registry: root.path().join("registry.toml"),
                                delay: Duration::ZERO,
                            },
                        ),
                        Ok(Default::default()),
                        window,
                        cx,
                    )
                })
            })
            .unwrap_or_else(|e| panic!("window: {e}"))
        });
        cx.update_window(handle, |_, window, cx| {
            for preference in [theme::Preference::Light, theme::Preference::Dark] {
                theme::apply(preference, window, cx);
                let mode = cx.theme().mode;
                let expected_muted: gpui_kit::Hsla =
                    gpui_kit::rgb(theme::palette(mode).muted).into();
                assert_eq!(cx.theme().muted_foreground, expected_muted);

                let mut heading = section_title_label("probe-group", "Configuration", cx);
                let style = heading.style();
                assert_eq!(
                    style.text.font_size,
                    Some(gpui_kit::AbsoluteLength::Rems(theme::text_size(
                        theme::META_SIZE
                    )))
                );
                assert_eq!(style.text.font_weight, Some(gpui_kit::FontWeight::NORMAL));
                assert_eq!(style.text.color, Some(expected_muted));
                assert!(style.background.is_none());
                assert!(style.box_shadow.is_none());
            }

            // 中英文分组标题文案保持不变。
            for (language, expected) in [
                (
                    crate::locales::Language::English,
                    [
                        ("nav-group-configuration", "Configuration"),
                        ("nav-group-platforms", "Platforms"),
                        ("nav-group-tools", "Tools"),
                    ],
                ),
                (
                    crate::locales::Language::Chinese,
                    [
                        ("nav-group-configuration", "配置中心"),
                        ("nav-group-platforms", "平台"),
                        ("nav-group-tools", "工具"),
                    ],
                ),
            ] {
                cx.set_global(language);
                cx.refresh_windows();
                window.render_frame(cx);
                for (id, label) in expected {
                    assert_eq!(window.find(id).label(), Some(label));
                }
            }
            window.remove_window();
        })
        .unwrap_or_else(|e| panic!("sidebar headings typography test: {e}"));
        owner.shutdown();
    }
}
