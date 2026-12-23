//! Isolated sidebar navigation entity mounted as a GPUI cached view.
use super::{Destination, Lens, Shell};
use crate::{locales::text, theme};
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{ActiveTheme, IconNamed};
use gpui_kit::{
    Context, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render, ScrollHandle,
    StatefulInteractiveElement, Styled, WeakEntity, Window, div, px,
};

/// 侧栏目的地：控件 id、目的地、英文名、中文名。
type NavItem = (&'static str, Destination, &'static str, &'static str);

/// 侧栏分组：可选标题（id、英文、中文）与组内目的地。
struct NavGroup {
    heading: Option<(&'static str, &'static str, &'static str)>,
    items: &'static [NavItem],
}

/// 可滚动区的分组；显示顺序也是上下键与 Tab 的顺序。
const ROUTE_GROUPS: [NavGroup; 4] = [
    NavGroup {
        heading: None,
        items: &[(
            "nav-dashboard",
            Destination::Dashboard,
            "Overview",
            "运行概览",
        )],
    },
    NavGroup {
        heading: Some(("nav-group-activity", "Activity", "活动")),
        items: &[
            ("nav-usage", Destination::Usage, "Usage", "用量"),
            (
                "nav-agent-sessions",
                Destination::AgentSessions,
                "Agent sessions",
                "Agent 会话",
            ),
        ],
    },
    NavGroup {
        heading: Some(("nav-group-platforms", "Platforms", "平台")),
        items: &[
            (
                "nav-claude-code",
                Destination::ClaudeCode,
                "Claude Code",
                "Claude Code",
            ),
            ("nav-codex", Destination::Codex, "Codex", "Codex"),
            ("nav-grok", Destination::Grok, "Grok", "Grok"),
            (
                "nav-antigravity",
                Destination::Antigravity,
                "Antigravity",
                "Antigravity",
            ),
            (
                "nav-opencode",
                Destination::OpenCode,
                "OpenCode",
                "OpenCode",
            ),
        ],
    },
    NavGroup {
        heading: Some(("nav-group-management", "Management", "管理")),
        items: &[
            (
                "nav-mcp-manager",
                Destination::McpManager,
                "MCP Manager",
                "MCP 管理",
            ),
            ("nav-commands", Destination::Commands, "Commands", "命令"),
            ("nav-checkin", Destination::Checkin, "Check-ins", "签到管理"),
            ("nav-sync", Destination::Sync, "Sync", "同步"),
        ],
    },
];

/// 固定在底部、不随中间区域滚动的设置入口。
const SETTINGS_ITEM: NavItem = ("nav-settings", Destination::Settings, "Settings", "设置");

pub(super) struct SidebarView {
    shell: WeakEntity<Shell>,
    brand: std::sync::Arc<gpui_kit::Image>,
    /// 滚动区内每个目的地一个焦点，按显示顺序排列。
    route_focus: Vec<FocusHandle>,
    scroll: ScrollHandle,
    /// 上一帧获得焦点的行（滚动区内的子元素序号）；只有它变化时才滚动，不与滚轮争抢。
    focused_route: Option<usize>,
    renders: usize,
}

impl SidebarView {
    pub(super) fn new(shell: WeakEntity<Shell>, cx: &mut Context<Self>) -> Self {
        Self {
            shell,
            brand: std::sync::Arc::new(gpui_kit::Image::from_bytes(
                gpui_kit::ImageFormat::Png,
                include_bytes!("../../../ccr-ui/public/icons/icon.png").to_vec(),
            )),
            route_focus: ROUTE_GROUPS
                .iter()
                .flat_map(|group| group.items)
                .map(|_| cx.focus_handle())
                .collect(),
            scroll: ScrollHandle::new(),
            focused_route: None,
            renders: 0,
        }
    }

    pub(super) fn render_count(&self) -> usize {
        self.renders
    }

    /// 键盘把焦点移到另一行时，把该行滚入可视区；设置入口不在滚动区内。
    fn reveal_keyboard_focus(&mut self, focused: Option<usize>, window: &Window) {
        if focused == self.focused_route {
            return;
        }
        self.focused_route = focused;
        // 鼠标按下也会移动焦点，此时滚动会让行离开指针，点击就落空了。
        if let Some(child) = focused
            && window.last_input_was_keyboard()
        {
            self.scroll.scroll_to_item(child);
        }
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
            // 侧栏底色：Mica 下透明，直接露出窗口材质；不透明时露出 Root 插件铺的 window-bg；
            // Acrylic 与 Vibrancy 亮度不受控，铺回面层。顶部以 1px sheet-edge 与标题栏分隔。
            .bg(cx.theme().sidebar)
            .border_t(px(theme::SHEET_EDGE))
            .border_color(cx.theme().border)
            .gap(px(theme::NAV_ROW_GAP));
        if !diag.skip_chrome {
            navigation = navigation.child(brand_header(self.brand.clone(), fixture, cx));
            let mut routes = div()
                .id("shell-nav-routes")
                .test_support()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .flex()
                .flex_col()
                .gap(px(theme::NAV_ROW_GAP));
            let mut route_focus = self.route_focus.iter();
            // 分组标题也是滚动区的子元素，序号要把它们算进去。
            let mut child = 0;
            let mut focused_route = None;
            for group in &ROUTE_GROUPS {
                if let Some((id, en, zh)) = group.heading {
                    routes = routes.child(section_title(id, en, zh, cx));
                    child += 1;
                }
                for (item, focus) in group.items.iter().zip(&mut route_focus) {
                    if focus.is_focused(window) {
                        focused_route = Some(child);
                    }
                    child += 1;
                    routes = routes.child(
                        nav_button(self.shell.clone(), *item, active_destination == item.1, cx)
                            .track_focus(focus),
                    );
                }
            }
            self.reveal_keyboard_focus(focused_route, window);
            navigation = navigation.child(routes);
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
                        SETTINGS_ITEM,
                        active_destination == SETTINGS_ITEM.1,
                        cx,
                    )),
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
    let context = if fixture {
        text(cx, "Demo data", "演示数据")
    } else {
        text(cx, "Workbench", "运行工作台")
    };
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
                        .flex()
                        .items_baseline()
                        .gap(px(theme::CONTROL_GAP))
                        .child(
                            div()
                                .id("shell-brand-name")
                                .test_support()
                                .flex_shrink_0()
                                .text_size(crate::theme::text_size(16.))
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .child("CCR"),
                        )
                        .child(brand_version(cx)),
                )
                .child(
                    div()
                        .id("shell-brand-context")
                        .test_support()
                        .aria_label(context)
                        .text_color(theme::sidebar_muted(cx))
                        .text_size(crate::theme::text_size(theme::META_SIZE))
                        .child(context),
                ),
        )
}

/// 版本号只显示数字，可访问名称带产品名，读屏时不会只听到一串数字。
fn brand_version(cx: &gpui_kit::App) -> impl IntoElement {
    div()
        .id("shell-version")
        .test_support()
        .role(gpui_kit::Role::Label)
        .aria_label(concat!("CCR ", env!("CARGO_PKG_VERSION")))
        .flex_shrink_0()
        .text_size(crate::theme::text_size(theme::META_SIZE))
        .text_color(theme::sidebar_muted(cx))
        .child(env!("CARGO_PKG_VERSION"))
}

// 平台图标默认中性，hover / 选中时显示平台身份色；非平台图标选中时为主色。
pub(super) fn nav_icon_colors(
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
    (id, destination, en, zh): NavItem,
    selected: bool,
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
                .text_color(theme::sidebar_muted(cx))
                .child(summary),
        );
    }
    let row_style = super::nav_indicator::sidebar_row_style(cx);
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
        .text_color(theme::sidebar_muted(cx))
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
    // 去掉右侧 hairline，用留白分组：组前 24px（容器行距 4px + 顶部内边距 20px），
    // 标题到首行 4px（仅容器行距），文字左缘与导航图标列对齐（10px）。
    div()
        .flex_shrink_0()
        .pt(px(theme::NAV_GROUP_GAP - theme::NAV_ROW_GAP))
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
                    let mut row = nav_button(weak.clone(), (id, dest, en, zh), selected, cx);
                    assert!(
                        row.style().box_shadow.is_none(),
                        "sidebar nav_button ({id}) must not carry rim or drop shadow"
                    );
                    assert_eq!(
                        row.style().text.font_weight,
                        Some(gpui_kit::FontWeight(if selected { 600. } else { 400. })),
                        "sidebar nav_button ({id}) weight"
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
                let nav = theme::sidebar_nav_colors(cx);
                let claude_bounds = window
                    .find("nav-claude-code")
                    .bounds()
                    .scale(window.scale_factor());
                let quads = window.painted_quads();
                assert!(
                    quads.iter().any(|quad| {
                        quad.bounds == claude_bounds
                            && quad.background == gpui_kit::Background::from(nav.selected)
                            && quad.corner_radii.top_left.as_f32() == 6. * window.scale_factor()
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

                let mut heading = section_title_label("probe-group", "Activity", cx);
                let style = heading.style();
                assert_eq!(
                    style.text.font_size,
                    Some(gpui_kit::AbsoluteLength::Rems(theme::text_size(
                        theme::META_SIZE
                    )))
                );
                assert_eq!(style.text.font_weight, Some(gpui_kit::FontWeight::NORMAL));
                assert_eq!(style.text.color, Some(theme::sidebar_muted(cx)));
                assert!(style.background.is_none());
                assert!(style.box_shadow.is_none());
            }

            // 中英文分组标题文案。
            for (language, expected) in [
                (
                    crate::locales::Language::English,
                    [
                        ("nav-group-activity", "Activity"),
                        ("nav-group-platforms", "Platforms"),
                        ("nav-group-management", "Management"),
                    ],
                ),
                (
                    crate::locales::Language::Chinese,
                    [
                        ("nav-group-activity", "活动"),
                        ("nav-group-platforms", "平台"),
                        ("nav-group-management", "管理"),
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
