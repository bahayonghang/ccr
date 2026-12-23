//! Core rendered shell interactions. Native OS IME/UIA are separate evidence.
use ccr_app::runtime::RuntimeOwner;
use ccr_gpui::{
    locales::Language,
    runtime::{ConfigSource, Services, profiles::context},
    shell::Shell,
};
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::test::{TestAppContextExt, TestQueryExt, TestWindowExt};
use gpui_kit::{AppContext, TestAppContext, WindowOptions};
use std::time::{Duration, Instant};

fn wait_for_environment(cx: &mut TestAppContext, handle: gpui_kit::AnyWindowHandle) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.run_until_parked();
        let ready = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                !window
                    .find("shell-status")
                    .label()
                    .unwrap_or_default()
                    .contains("Loading execution environment")
            })
            .unwrap_or_else(|e| panic!("environment startup: {e}"));
        if ready {
            break;
        }
        assert!(Instant::now() < deadline, "environment startup timed out");
        cx.executor().advance_clock(Duration::from_millis(10));
        std::thread::yield_now();
    }
}

fn wait_for_preferences(cx: &mut TestAppContext, handle: gpui_kit::AnyWindowHandle) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-settings", cx);
    })
    .unwrap_or_else(|error| panic!("preferences: {error}"));
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.run_until_parked();
        let ready = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.find("settings-theme-select").disabled() != Some(true)
            })
            .unwrap_or_else(|error| panic!("preferences: {error}"));
        if ready {
            break;
        }
        assert!(Instant::now() < deadline, "preferences startup timed out");
        cx.executor().advance_clock(Duration::from_millis(10));
        std::thread::yield_now();
    }
}

fn select_dropdown(
    window: &mut gpui_kit::Window,
    trigger: &'static str,
    option: &'static str,
    cx: &mut gpui_kit::App,
) {
    window.click(trigger, cx);
    window.render_frame(cx);
    window.click(option, cx);
    window.render_frame(cx);
}

#[gpui_kit::test]
async fn font_controls_select_independent_families_and_sizes_and_restore_after_restart(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    let source = ConfigSource::Fixture {
        profiles: root.path().join("profiles.toml"),
        registry: root.path().join("config.toml"),
        delay: Duration::ZERO,
    };
    let (handle, _) = cx.update(|cx| {
        gpui_kit::init(cx);
        // Headless text systems have no OS directory; seed only this test App.
        cx.set_global(ccr_gpui::theme::FontCatalog(vec![
            "Fixture Mono".into(),
            "Fixture UI".into(),
        ]));
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| Shell::new(Services::new(owner.handle(), source.clone()), window, cx))
        })
        .unwrap_or_else(|e| panic!("window: {e}"))
    });
    wait_for_environment(cx, handle);
    wait_for_preferences(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.click("settings-nav-appearance", cx);
        window.click("settings-ui-font", cx);
        window.input("Fixture UI", cx);
        window.press("enter", cx);
    })
    .unwrap_or_else(|e| panic!("font: {e}"));
    cx.wait_for(handle, Duration::from_secs(5), |window, _| {
        window.find("settings-ui-font").value() == Some("Fixture UI")
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.click("settings-mono-font", cx);
        window.input("Fixture Mono", cx);
        window.press("enter", cx);
    })
    .unwrap_or_else(|e| panic!("mono: {e}"));
    cx.wait_for(handle, Duration::from_secs(5), |window, _| {
        window.find("settings-mono-font").value() == Some("Fixture Mono")
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        for _ in 0..6 {
            window.click("settings-ui-larger", cx);
        }
        for _ in 0..3 {
            window.click("settings-mono-larger", cx);
        }
        assert_eq!(window.find("settings-ui-size").value(), Some("20"));
        assert_eq!(window.find("settings-mono-size").value(), Some("15"));
        window.click("settings-ui-larger", cx);
        assert_eq!(
            window.find("settings-ui-size").value(),
            Some("20"),
            "upper limit remains inert"
        );
        assert_eq!(Theme::global(cx).font_size, gpui_kit::px(20.));
        assert_eq!(Theme::global(cx).mono_font_size, gpui_kit::px(15.));
        window.click("settings-nav-appearance", cx);
        for (control, expected_mode) in [
            ("theme-dark", Some(ThemeMode::Dark)),
            ("theme-light", Some(ThemeMode::Light)),
            ("theme-system", None),
            ("theme-dark", Some(ThemeMode::Dark)),
        ] {
            select_dropdown(window, "settings-theme-select", control, cx);
            if let Some(mode) = expected_mode {
                assert_eq!(Theme::global(cx).mode, mode);
            }
            assert_eq!(Theme::global(cx).font_family.as_ref(), "Fixture UI");
            assert_eq!(Theme::global(cx).mono_font_family.as_ref(), "Fixture Mono");
            assert_eq!(Theme::global(cx).font_size, gpui_kit::px(20.));
            assert_eq!(Theme::global(cx).mono_font_size, gpui_kit::px(15.));
        }
    })
    .unwrap_or_else(|e| panic!("sizes: {e}"));
    let path = root.path().join("desktop-gpui/preferences.json");
    cx.wait_for(handle, Duration::from_secs(10), |_, _| {
        let value = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
        value.is_some_and(|v| {
            v["ui_font"] == "Fixture UI"
                && v["mono_font"] == "Fixture Mono"
                && v["ui_font_size"] == 20
                && v["mono_font_size"] == 15
                && v["theme"] == "dark"
                && v["window"].is_object()
        })
    })
    .await;
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap_or_else(|e| panic!("close: {e}"));
    let (reopened, _) = cx.update(|cx| {
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| Shell::new(Services::new(owner.handle(), source), window, cx))
        })
        .unwrap_or_else(|e| panic!("reopen: {e}"))
    });
    wait_for_preferences(cx, reopened);
    cx.update_window(reopened, |_, window, cx| {
        window.click("settings-nav-appearance", cx);
        assert_eq!(window.find("settings-ui-font").value(), Some("Fixture UI"));
        assert_eq!(
            window.find("settings-mono-font").value(),
            Some("Fixture Mono")
        );
        assert_eq!(window.find("settings-ui-size").value(), Some("20"));
        assert_eq!(window.find("settings-mono-size").value(), Some("15"));
        window.click("settings-fonts-reset", cx);
        assert_eq!(Theme::global(cx).font_size, gpui_kit::px(14.));
        assert_eq!(Theme::global(cx).mono_font_size, gpui_kit::px(12.));
        assert_eq!(Theme::global(cx).mode, ThemeMode::Dark);
    })
    .unwrap_or_else(|e| panic!("restored: {e}"));
    cx.wait_for(reopened, Duration::from_secs(10), |_, _| {
        std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .is_some_and(|v| {
                v["ui_font"].is_null()
                    && v["mono_font"].is_null()
                    && v["ui_font_size"] == 14
                    && v["mono_font_size"] == 12
            })
    })
    .await;
    std::fs::write(&path, b"{broken").unwrap_or_else(|e| panic!("fixture: {e}"));
    cx.update_window(reopened, |_, window, cx| {
        window.click("settings-ui-larger", cx)
    })
    .unwrap_or_else(|e| panic!("failed save: {e}"));
    cx.wait_for(reopened, Duration::from_secs(10), |window, _| {
        window.try_find("preferences-status").is_some_and(|node| {
            node.label()
                .is_some_and(|label| label.contains("could not be saved"))
        })
    })
    .await;
    cx.update_window(reopened, |_, window, cx| {
        assert_eq!(Theme::global(cx).font_size, gpui_kit::px(15.));
        assert_eq!(std::fs::read(&path).unwrap_or_default(), b"{broken");
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("cleanup: {e}"));
    owner.shutdown();
}

/// Ticket #330: the font picker is a self-drawn, shadow-free flyout menu with
/// full keyboard support and focus returning to its trigger.
#[gpui_kit::test]
async fn font_flyout_menu_keyboard_filters_chooses_and_returns_focus(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    let source = ConfigSource::Fixture {
        profiles: root.path().join("profiles.toml"),
        registry: root.path().join("config.toml"),
        delay: Duration::ZERO,
    };
    let (handle, _) = cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(ccr_gpui::theme::FontCatalog(vec![
            "Alpha Sans".into(),
            "Fixture Mono".into(),
            "Fixture UI".into(),
        ]));
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| Shell::new(Services::new(owner.handle(), source.clone()), window, cx))
        })
        .unwrap_or_else(|e| panic!("window: {e}"))
    });
    wait_for_environment(cx, handle);
    wait_for_preferences(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.click("settings-nav-appearance", cx);
        let trigger = window.find("settings-ui-font");
        assert_eq!(trigger.role(), Some(gpui_kit::Role::ComboBox));
        assert_eq!(trigger.label(), Some("Interface font"));
        assert_eq!(trigger.value(), Some("System default"));
        assert_eq!(trigger.expanded(), Some(false));
        assert!(window.try_find("settings-ui-font-menu").is_none());

        let layers = ccr_gpui::theme::layers(cx);
        let flyout = gpui_kit::Background::from(layers.flyout.color());
        let surfaces = |window: &gpui_kit::Window| {
            let quads = window.painted_quads();
            (
                quads.iter().filter(|quad| quad.background == flyout).count(),
                quads
                    .iter()
                    .filter(|quad| quad.border_color == layers.stroke_strong.color())
                    .count(),
            )
        };
        let closed = surfaces(window);
        // 指针打开：菜单角色、不透明 flyout 填充与 stroke-strong 描边（无阴影由 flyout::surface 保证）。
        window.click("settings-ui-font", cx);
        window.render_frame(cx);
        let menu = window.find("settings-ui-font-menu");
        assert_eq!(menu.role(), Some(gpui_kit::Role::Menu));
        assert_eq!(window.find("settings-ui-font").expanded(), Some(true));
        // 弹层在触发控件下方展开、左对齐同宽，不盖住当前值（原生复检 D2）。
        let trigger_box = window.find("settings-ui-font").bounds();
        let menu_box = menu.bounds();
        assert!(
            menu_box.top() >= trigger_box.bottom(),
            "the font flyout opens below its trigger: trigger {trigger_box:?}, menu {menu_box:?}"
        );
        assert!(
            menu_box.top() - trigger_box.bottom() <= gpui_kit::px(8.),
            "the font flyout stays attached to its trigger: trigger {trigger_box:?}, menu {menu_box:?}"
        );
        assert_eq!(menu_box.left(), trigger_box.left());
        assert_eq!(menu_box.size.width, trigger_box.size.width);
        let options = window.find_all_by_role(gpui_kit::Role::MenuItem);
        let labels: Vec<_> = options.iter().filter_map(|node| node.label()).collect();
        assert_eq!(
            labels,
            ["System default", "Alpha Sans", "Fixture Mono", "Fixture UI"]
        );
        // 当前项以菜单项的 toggled 状态暴露（UIA Toggle 模式），不只靠字重（原生复检 G1）。
        let checked: Vec<_> = options.iter().map(|node| node.checked()).collect();
        assert_eq!(checked, [Some(true), Some(false), Some(false), Some(false)]);
        let open = surfaces(window);
        assert!(
            open.0 > closed.0 && open.1 > closed.1,
            "the open menu paints an opaque flyout fill with a stroke-strong edge: {closed:?} -> {open:?}"
        );

        // ↓ ↑ 移动高亮（自当前值起），Escape 关闭并把焦点还给触发控件。
        window.press("down", cx);
        window.press("down", cx);
        window.press("up", cx);
        window.press("escape", cx);
        assert!(window.try_find("settings-ui-font-menu").is_none());
        assert_eq!(window.find("settings-ui-font").focused(), Some(true));
        assert_eq!(
            window.find("settings-ui-font").value(),
            Some("System default"),
            "Escape chooses nothing"
        );

        // 键盘打开（Space），End 跳到末项，筛选词为空时 Space 选择。
        window.press("space", cx);
        window.render_frame(cx);
        assert!(window.try_find("settings-ui-font-menu").is_some());
        window.press("end", cx);
        window.press("space", cx);
        assert!(window.try_find("settings-ui-font-menu").is_none());
        assert_eq!(window.find("settings-ui-font").focused(), Some(true));
    })
    .unwrap_or_else(|e| panic!("keyboard: {e}"));
    cx.wait_for(handle, Duration::from_secs(5), |window, _| {
        window.find("settings-ui-font").value() == Some("Fixture UI")
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        // ↓ 打开；键入筛选（含空格）只留下匹配项，Enter 选择。
        window.press("down", cx);
        window.render_frame(cx);
        window.input("alpha s", cx);
        let options = window.find_all_by_role(gpui_kit::Role::MenuItem);
        let labels: Vec<_> = options.iter().filter_map(|node| node.label()).collect();
        assert_eq!(labels, ["Alpha Sans"]);
        window.press("enter", cx);
        assert!(window.try_find("settings-ui-font-menu").is_none());
        assert_eq!(window.find("settings-ui-font").focused(), Some(true));
    })
    .unwrap_or_else(|e| panic!("filter: {e}"));
    cx.wait_for(handle, Duration::from_secs(5), |window, _| {
        window.find("settings-ui-font").value() == Some("Alpha Sans")
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        // 点外部关闭，不选择。
        window.click("settings-ui-font", cx);
        window.render_frame(cx);
        assert!(window.try_find("settings-ui-font-menu").is_some());
        window.click("settings-fonts-reset", cx);
        window.render_frame(cx);
        assert!(window.try_find("settings-ui-font-menu").is_none());
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("dismiss: {e}"));
    owner.shutdown();
}

#[gpui_kit::test]
fn actual_theme_controls_keep_base_component_palette_and_language_in_sync(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    let (handle, _) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| {
                Shell::new(
                    Services::new(
                        owner.handle(),
                        ConfigSource::Fixture {
                            profiles: root.path().join("profiles.toml"),
                            registry: root.path().join("config.toml"),
                            delay: Duration::ZERO,
                        },
                    ),
                    window,
                    cx,
                )
            })
        })
        .unwrap_or_else(|e| panic!("window: {e}"))
    });
    wait_for_environment(cx, handle);
    wait_for_preferences(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-claude-code", cx);
        window.click("tool-profiles", cx);
        window.click("configuration-filter", cx);
        window.input("retained query", cx);
        window.click("nav-settings", cx);
        window.press("f6", cx);
        assert_eq!(window.find("settings-search").focused(), Some(true));
        window.press("tab", cx);
        assert_eq!(window.find("settings-nav-appearance").focused(), Some(true));
        window.press("tab", cx);
        window.press("enter", cx);
        assert_eq!(window.find("settings-nav-workbench").checked(), Some(true));
        window.press("tab", cx);
        assert_eq!(window.find("settings-close-select").focused(), Some(true));
        for (nav, page, first_option) in [
            (
                "settings-nav-workbench",
                "settings-page-workbench",
                "settings-close-select",
            ),
            (
                "settings-nav-diagnostics",
                "settings-page-diagnostics",
                "env-notify",
            ),
            (
                "settings-nav-appearance",
                "settings-page-appearance",
                "settings-theme-select",
            ),
        ] {
            window.click(nav, cx);
            assert_eq!(window.find(nav).checked(), Some(true));
            assert!(window.try_find(page).is_some());
            window.press("tab", cx);
            assert_eq!(window.find(first_option).focused(), Some(true), "{nav}");
            assert!(window.try_find("ssh-add-host").is_none());
            let option = window.find(first_option).bounds();
            assert!(option.left() >= window.find("settings-nav-environment").bounds().right());
        }
        window.scroll(
            "settings-body",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(-10000.))),
            cx,
        );
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        assert_eq!(window.find("settings-nav-appearance").checked(), Some(true));
        assert!(window.try_find("env-notify").is_none());
        window.click("settings-nav-appearance", cx);
        select_dropdown(window, "settings-theme-select", "theme-dark", cx);
        assert_eq!(Theme::global(cx).mode, ThemeMode::Dark);
        assert_eq!(
            window.find("nav-settings-summary").label(),
            Some("Dark · English")
        );
        assert_eq!(
            Theme::global(cx).colors.background,
            gpui_kit::Hsla::from(gpui_kit::rgb(0x2b2b2b))
        );
        assert_eq!(
            gpui_kit::base::Theme::global(cx).tokens.colors,
            Theme::global(cx).semantic_tokens().colors
        );
        assert_eq!(
            Theme::global(cx).primary,
            gpui_kit::Hsla::from(gpui_kit::rgb(0x82c0ff))
        );
        select_dropdown(window, "settings-theme-select", "theme-light", cx);
        assert_eq!(Theme::global(cx).mode, ThemeMode::Light);
        assert_eq!(
            Theme::global(cx).colors.background,
            gpui_kit::Hsla::from(gpui_kit::rgb(0xffffff))
        );
        assert_eq!(
            Theme::global(cx).primary,
            gpui_kit::Hsla::from(gpui_kit::rgb(0x1f6cb0))
        );
        assert_eq!(
            gpui_kit::base::Theme::global(cx).tokens.colors,
            Theme::global(cx).semantic_tokens().colors
        );
        click_setting(window, "settings-language-select", cx);
        window.render_frame(cx);
        window.click("language-zh", cx);
        window.render_frame(cx);
        assert!(matches!(cx.global::<Language>(), Language::Chinese));
        assert_eq!(
            window.find("nav-settings-summary").label(),
            Some("浅色 · 中文")
        );
        assert_eq!(window.find("nav-dashboard").label(), Some("运行概览"));
        assert_eq!(
            window.find("settings-language-select").value(),
            Some("中文")
        );
        click_setting(window, "settings-theme-select", cx);
        window.render_frame(cx);
        assert_eq!(window.find("theme-system").label(), Some("跟随系统"));
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(
            window
                .find("settings-summary")
                .label()
                .is_some_and(|label| label.ends_with("浅色  ·  中文"))
        );
        click_setting(window, "settings-language-select", cx);
        window.render_frame(cx);
        window.click("language-en", cx);
        window.render_frame(cx);
        assert_eq!(window.find("nav-dashboard").label(), Some("Overview"));
        click_setting(window, "settings-theme-select", cx);
        window.render_frame(cx);
        window.click("theme-system", cx);
        window.render_frame(cx);
        assert_eq!(
            gpui_kit::base::Theme::global(cx).tokens.colors,
            Theme::global(cx).semantic_tokens().colors
        );
        window.click("nav-claude-code", cx);
        window.click("tool-profiles", cx);
        assert_eq!(
            window.find("configuration-filter").value(),
            Some("retained query")
        );
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("interaction: {e}"));
    owner.shutdown();
}

#[gpui_kit::test]
fn f6_tab_navigation_does_not_intercept_search_editing(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    let (handle, _) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| {
                Shell::new(
                    Services::new(
                        owner.handle(),
                        ConfigSource::Fixture {
                            profiles: root.path().join("profiles.toml"),
                            registry: root.path().join("config.toml"),
                            delay: Duration::ZERO,
                        },
                    ),
                    window,
                    cx,
                )
            })
        })
        .unwrap_or_else(|e| panic!("window: {e}"))
    });
    wait_for_environment(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        for preference in [
            ccr_gpui::theme::Preference::Dark,
            ccr_gpui::theme::Preference::Light,
        ] {
            ccr_gpui::theme::apply(preference, window, cx);
            window.render_frame(cx);
            assert!(window.find("brand-mark").visible());
            // 嵌入式 lens：胶囊在页面唯一 h1 的同一行，外壳不再渲染上方的胶囊行。
            assert!(window.try_find("lens-navigation").is_none());
            let heading = window.find("overview-heading").bounds();
            let lens = window.find("tool-overview").bounds();
            assert!(
                lens.top() < heading.bottom() && heading.top() < lens.bottom(),
                "lens capsule is not on the Overview heading row: {lens:?} vs {heading:?}"
            );
            assert_eq!(window.find("tool-overview").checked(), Some(true));
            assert_eq!(window.find("tool-monitoring").checked(), Some(false));
            window.click("tool-monitoring", cx);
            assert_eq!(window.find("tool-monitoring").checked(), Some(true));
            assert_eq!(window.find("tool-overview").checked(), Some(false));
            window.click("nav-dashboard", cx);
            assert_eq!(window.find("tool-overview").checked(), Some(true));
            // 状态栏整条删除：时钟和编号链接都不留，页面一直铺到窗口底边。
            for id in [
                "status-clock",
                "status-overview",
                "status-usage",
                "status-sessions",
                "status-commands",
            ] {
                assert!(window.try_find(id).is_none(), "{id} is still shown");
            }
            assert_eq!(
                window.find("page-dashboard").bounds().bottom(),
                window.viewport_size().height,
                "the page leaves a gap at the window bottom"
            );
        }
        // 键盘激活：嵌入式胶囊随页面切换换父节点（Kit 按钮焦点状态按元素路径保存），
        // 焦点必须回到刚激活的选项；恢复发生在新父节点绘制后的下一帧。
        for _ in 0..40 {
            if window.find("tool-monitoring").focused() == Some(true) {
                break;
            }
            window.press("tab", cx);
        }
        assert_eq!(window.find("tool-monitoring").focused(), Some(true));
        window.press("enter", cx);
        assert_eq!(window.find("tool-monitoring").checked(), Some(true));
        assert_eq!(window.simulate_next_frame(cx), 1);
        window.render_frame(cx);
        assert_eq!(
            window.find("tool-monitoring").focused(),
            Some(true),
            "keyboard focus left the lens capsule after activation"
        );
        window.press("shift-tab", cx);
        assert_eq!(window.find("tool-overview").focused(), Some(true));
        window.press("space", cx);
        assert_eq!(window.find("tool-overview").checked(), Some(true));
        assert_eq!(window.simulate_next_frame(cx), 1);
        window.render_frame(cx);
        assert_eq!(window.find("tool-overview").focused(), Some(true));
        window.click("nav-claude-code", cx);
        window.click("tool-profiles", cx);
        assert_eq!(window.find("tool-profiles").checked(), Some(true));
        assert_eq!(window.find("tool-home").checked(), Some(false));
        window.click("configuration-filter", cx);
        window.input("原生读取", cx);
        window.press("left", cx);
        window.press("backspace", cx);
        assert_eq!(window.find("configuration-filter").value(), Some("原生取"));
        window.press("f6", cx); // main -> status block
        assert_eq!(window.find("environment-switcher").focused(), Some(true));
        // 状态块只有切换按钮一个停靠点，前一站是设置，后一站回到内容区。
        window.press("shift-tab", cx);
        assert_eq!(window.find("nav-settings").focused(), Some(true));
        window.press("tab", cx);
        assert_eq!(window.find("environment-switcher").focused(), Some(true));
        window.press("tab", cx);
        assert_eq!(window.find("shell-sidebar").focused(), None);
        assert_eq!(window.find("shell-environment").focused(), Some(false));
        assert_eq!(window.find("shell-navigation").focused(), Some(false));
        // 焦点落在内容区的第一个停靠点，不是只离开了侧栏。
        assert_eq!(window.find("tool-home").focused(), Some(true));
        window.press("shift-tab", cx);
        assert_eq!(window.find("environment-switcher").focused(), Some(true));
        window.press("f6", cx); // status block -> navigation
        assert_eq!(window.find("nav-dashboard").focused(), Some(true));
        window.press("down", cx);
        assert_eq!(window.find("nav-usage").focused(), Some(true));
        window.press("up", cx);
        assert_eq!(window.find("nav-dashboard").focused(), Some(true));
        window.press("f6", cx); // navigation -> main
        assert_eq!(window.find("configuration-filter").focused(), Some(true));
        window.press("shift-f6", cx);
        assert_eq!(window.find("nav-dashboard").focused(), Some(true));
        window.press("tab", cx);
        assert_eq!(window.find("nav-usage").focused(), Some(true));
        window.press("shift-tab", cx);
        assert_eq!(window.find("nav-dashboard").focused(), Some(true));
        window.click("nav-usage", cx);
        assert_eq!(window.find("nav-usage").checked(), Some(true));
        assert_eq!(window.find("tool-report").checked(), Some(true));
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("interaction: {e}"));
    owner.shutdown();
}

#[gpui_kit::test]
fn navigation_clears_converter_plaintext_and_acknowledgement(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|_| panic!("runtime"));
    let root = tempfile::tempdir().unwrap_or_else(|_| panic!("fixture"));
    let (handle, _) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| {
                Shell::new(
                    Services::new(
                        owner.handle(),
                        ConfigSource::Fixture {
                            profiles: root.path().join("profiles.toml"),
                            registry: root.path().join("registry.toml"),
                            delay: Duration::ZERO,
                        },
                    ),
                    window,
                    cx,
                )
            })
        })
        .unwrap_or_else(|_| panic!("window"))
    });
    wait_for_environment(cx, handle);
    cx.update_window(handle,|_,window,cx|{
        window.render_frame(cx);window.click("nav-mcp-manager",cx);window.click("tool-converter",cx);window.click("converter-acknowledge",cx);
        let input=gpui_kit::base::test_support::snapshots(window).into_iter().find(|node|node.label()==Some("Source configuration")).unwrap_or_else(||panic!("source input"));
        // kit 0.12 起输入框的可观测节点统一为 `input-state`，以所属 View 作为唯一作用域。
        let input_view=input.path().len().checked_sub(2).and_then(|ix|input.path().get(ix)).cloned().unwrap_or_else(||panic!("input identity"));
        window.within(input_view).click("input-state",cx);
        window.input("{\"mcpServers\":{\"fixture\":{\"command\":\"fixture-command\",\"env\":{\"KEY\":\"converter-secret-sentinel\"}}}}",cx);
        window.click("converter-run",cx);window.click("nav-claude-code",cx);
        window.click("nav-mcp-manager",cx);window.click("tool-converter",cx);assert!(window.find("converter-acknowledge").visible());
        window.click("converter-acknowledge",cx);
        let nodes=gpui_kit::base::test_support::snapshots(window);
        assert_eq!(nodes.iter().find(|node|node.label()==Some("Source configuration")).and_then(|node|node.value()),Some(""));
        assert_eq!(nodes.iter().find(|node|node.label()==Some("Converted preview")).and_then(|node|node.value()),Some(""));
        window.remove_window();
    }).unwrap_or_else(|_|panic!("navigation"));
    owner.shutdown();
}

fn same_row(window: &gpui_kit::Window, left: &'static str, right: &'static str) {
    let (a, b) = (window.find(left).bounds(), window.find(right).bounds());
    assert!(
        a.top() < b.bottom() && b.top() < a.bottom(),
        "{left} {a:?} and {right} {b:?} are not on one row"
    );
}

/// MCP 管理与配置转换嵌入同一个 lens 胶囊：胶囊在各自 h1 的同一行，
/// 键盘激活换页后焦点回到刚激活的选项。
#[gpui_kit::test]
fn mcp_manager_and_converter_embed_the_lens_on_their_heading_row(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    let (handle, _) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| {
                Shell::new(
                    Services::new(
                        owner.handle(),
                        ConfigSource::Fixture {
                            profiles: root.path().join("profiles.toml"),
                            registry: root.path().join("registry.toml"),
                            delay: Duration::ZERO,
                        },
                    ),
                    window,
                    cx,
                )
            })
        })
        .unwrap_or_else(|e| panic!("window: {e}"))
    });
    wait_for_environment(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-mcp-manager", cx);
        window.render_frame(cx);
        assert!(window.try_find("lens-navigation").is_none());
        assert_eq!(
            window.find("mcp-heading").role(),
            Some(gpui_kit::Role::Heading)
        );
        same_row(window, "mcp-heading", "tool-mcp");
        assert_eq!(window.find("tool-mcp").checked(), Some(true));
        for _ in 0..40 {
            if window.find("tool-converter").focused() == Some(true) {
                break;
            }
            window.press("tab", cx);
        }
        assert_eq!(window.find("tool-converter").focused(), Some(true));
        window.press("enter", cx);
        assert_eq!(window.find("tool-converter").checked(), Some(true));
        assert_eq!(window.simulate_next_frame(cx), 1);
        window.render_frame(cx);
        assert_eq!(
            window.find("tool-converter").focused(),
            Some(true),
            "keyboard focus left the lens capsule after activation"
        );
        assert!(window.try_find("lens-navigation").is_none());
        assert_eq!(
            window.find("converter-heading").role(),
            Some(gpui_kit::Role::Heading)
        );
        same_row(window, "converter-heading", "tool-converter");
        window.press("shift-tab", cx);
        assert_eq!(window.find("tool-mcp").focused(), Some(true));
        window.press("space", cx);
        assert_eq!(window.find("tool-mcp").checked(), Some(true));
        assert_eq!(window.simulate_next_frame(cx), 1);
        window.render_frame(cx);
        assert_eq!(window.find("tool-mcp").focused(), Some(true));
        same_row(window, "mcp-heading", "tool-mcp");
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("embedded lens: {e}"));
    owner.shutdown();
}

#[gpui_kit::test]
fn sheet_keeps_its_start_corner_beside_a_transparent_sidebar(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    let (handle, _) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(
                    gpui_kit::Bounds::centered(
                        None,
                        gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(800.)),
                        cx,
                    ),
                )),
                ..Default::default()
            },
            cx,
            |window, cx| {
                cx.new(|cx| {
                    Shell::new(
                        Services::new(
                            owner.handle(),
                            ConfigSource::Fixture {
                                profiles: root.path().join("profiles.toml"),
                                registry: root.path().join("registry.toml"),
                                delay: Duration::ZERO,
                            },
                        ),
                        window,
                        cx,
                    )
                })
            },
        )
        .unwrap_or_else(|e| panic!("window: {e}"))
    });
    wait_for_environment(cx, handle);
    wait_for_preferences(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        for mode in ["theme-light", "theme-dark"] {
            window.click("nav-settings", cx);
            select_dropdown(window, "settings-theme-select", mode, cx);
            for page in [
                "nav-dashboard",
                "nav-agent-sessions",
                "nav-mcp-manager",
                "nav-claude-code",
                "nav-codex",
                "nav-grok",
                "nav-antigravity",
                "nav-opencode",
                "nav-commands",
                "nav-checkin",
                "nav-sync",
                "nav-usage",
                "nav-settings",
            ] {
                window.click(page, cx);
                if page == "nav-claude-code" {
                    window.click("tool-profiles", cx);
                }
                let quads = window.painted_quads();
                let scale = window.scale_factor();
                let layers = ccr_gpui::theme::layers(cx);
                let paper = shaped_quad(&quads, |quad| {
                    quad.background == gpui_kit::Background::from(layers.sheet.color())
                        && quad.bounds.size.width.as_f32() > 500. * scale
                        && quad.bounds.size.height.as_f32() > 100. * scale
                })
                .unwrap_or_else(|| panic!("painted sheet on {page}"));
                // 侧栏与内容区顶角齐平，不留 8px 暗角缺口。
                assert_eq!(paper.corner_radii.top_left.as_f32(), 0., "{page}");
                assert_eq!(paper.corner_radii.top_right.as_f32(), 0., "{page}");
                assert_eq!(paper.corner_radii.bottom_left.as_f32(), 0., "{page}");
                assert_eq!(paper.corner_radii.bottom_right.as_f32(), 0., "{page}");
                // 拆分后的边框条带保留整块 bounds、由 content mask 限定可见区域。
                let visible =
                    |quad: &gpui_kit::Quad| quad.bounds.intersect(&quad.content_mask.bounds);
                // sheet 只铺在内容区；侧栏直接露出窗口材质（#409）。
                assert!(
                    !quads.iter().any(|quad| {
                        let shown = visible(quad);
                        quad.background == gpui_kit::Background::from(layers.sheet.color())
                            && shown.right().as_f32() <= paper.bounds.left().as_f32() + scale
                            && shown.size.height.as_f32() > 100. * scale
                            && shown.size.width.as_f32() > 100. * scale
                    }),
                    "sidebar paints a sheet layer on {page}"
                );
                // 内容区一直铺到窗口底边，没有横贯的实色条。
                assert!(
                    !quads.iter().any(|quad| {
                        let shown = visible(quad);
                        quad.background != gpui_kit::Background::from(layers.sheet.color())
                            && shown.size.width.as_f32() > 500. * scale
                            && shown.size.height.as_f32() > 2. * scale
                            // 按整块高度判断：卡片圆角拆出的底部条带不算横条。
                            && quad.bounds.size.height.as_f32() < 40. * scale
                            && shown.origin.y.as_f32()
                                > paper.bounds.bottom_right().y.as_f32() - 40. * scale
                    }),
                    "an opaque strip covers the sheet bottom on {page}"
                );
            }
        }
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("painted corners: {e}"));
    owner.shutdown();
}

#[gpui_kit::test]
fn overview_states_missing_usage_without_sample_numbers(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    let (handle, _) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| {
                Shell::new(
                    Services::new(
                        owner.handle(),
                        ConfigSource::Fixture {
                            profiles: root.path().join("profiles.toml"),
                            registry: root.path().join("config.toml"),
                            delay: Duration::ZERO,
                        },
                    ),
                    window,
                    cx,
                )
            })
        })
        .unwrap_or_else(|e| panic!("window: {e}"))
    });
    wait_for_environment(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let status = window
            .find("overview-status")
            .label()
            .unwrap_or_default()
            .to_string();
        assert!(
            status.contains("No local usage source"),
            "missing source must be distinct from a zero-usage report: {status}"
        );
        assert_eq!(window.find("nav-dashboard").label(), Some("Overview"));
        let text = gpui_kit::base::test_support::snapshots(window)
            .into_iter()
            .filter_map(|node| node.label().map(str::to_string))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!text.contains("Synthetic owned-process"));
        assert!(!text.contains("264.98"));
        assert!(!text.contains("$0.00"));
        window.click("nav-commands", cx);
        let warning = window
            .find("jobs-fixture-warning")
            .label()
            .unwrap_or_default()
            .to_string();
        assert!(
            warning.contains("Synthetic owned-process"),
            "fixture command page keeps its closed synthetic warning"
        );
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("overview: {e}"));
    owner.shutdown();
}

/// Local noon on `day` as the UTC bucket time the usage projection reads back on `day`.
fn local_noon_bucket(day: chrono::NaiveDate) -> String {
    day.and_hms_opt(12, 0, 0)
        .and_then(|noon| noon.and_local_timezone(chrono::Local).earliest())
        .unwrap_or_else(|| panic!("local noon"))
        .with_timezone(&chrono::Utc)
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string()
}

#[gpui_kit::test]
async fn usage_landing_shares_the_inclusive_thirty_day_report_across_entries(
    cx: &mut TestAppContext,
) {
    use ccr_gpui::runtime::insights::InsightsPaths;
    use ccr_usage::fixtures::{SeedBucket, create_projection_db, seed_bucket};
    use chrono::{Duration as Days, Local};

    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    let paths = create_projection_db(&root.path().join("llmusage"));
    let today = Local::now().date_naive();
    let start = today - Days::days(29);
    let prior_start = start - Days::days(30);
    let prior_end = start - Days::days(1);
    let conn = rusqlite::Connection::open(&paths.db_path).unwrap_or_else(|e| panic!("db: {e}"));
    for (source, date, tokens, requests, cost) in [
        ("codex", today, 300, 3, 1.25),
        ("codex", today, 100, 1, 0.25),
        ("claude", start, 200, 2, 0.50),
        ("claude", prior_end, 600, 6, 7.50),
        ("codex", prior_start, 200, 2, 0.50),
        ("codex", prior_start - Days::days(1), 900, 9, 9.00),
        ("codex", today + Days::days(1), 900, 9, 9.00),
        ("codex", today - Days::days(2), 0, 0, 0.00),
    ] {
        seed_bucket(
            &conn,
            &SeedBucket {
                source: source.into(),
                hour_start: local_noon_bucket(date),
                total_tokens: tokens,
                event_count: requests,
                cost_with_cache_usd: cost,
                ..Default::default()
            },
        );
    }
    drop(conn);
    let services = Services::new(
        owner.handle(),
        ConfigSource::Fixture {
            profiles: root.path().join("profiles.toml"),
            registry: root.path().join("config.toml"),
            delay: Duration::ZERO,
        },
    )
    .with_insights_paths(InsightsPaths {
        usage_root: paths.root_dir,
        archive_db: root.path().join("archive.db"),
        provider_home: root.path().join("home"),
    });
    let (handle, _) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds::new(
                    gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(0.)),
                    gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(800.)),
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| cx.new(|cx| Shell::new(services, window, cx)),
        )
        .unwrap_or_else(|e| panic!("window: {e}"))
    });
    wait_for_environment(cx, handle);
    for (navigation, title, cost, tokens, requests, days, changes) in [
        (
            "nav-usage",
            "usage-heading",
            "$2.00",
            "600",
            "6",
            "2",
            [
                "Recorded cost (USD) · Down −75% · Previous value $8",
                "Tokens · Down −25% · Previous value 800",
                "Requests · Down −25% · Previous value 8",
                "Active days · Unchanged 0% · Previous value 2",
            ],
        ),
        (
            "nav-codex",
            "platform-tab-heading",
            "$1.50",
            "400",
            "4",
            "1",
            [
                "Recorded cost (USD) · Up +200% · Previous value $0.5",
                "Tokens · Up +100% · Previous value 200",
                "Requests · Up +100% · Previous value 2",
                "Active days · Unchanged 0% · Previous value 1",
            ],
        ),
    ] {
        cx.update_window(handle, |_, window, cx| {
            window.click(navigation, cx);
            if navigation != "nav-usage" {
                window.click("tool-platform-usage", cx);
            }
            assert_eq!(window.find(title).role(), Some(gpui_kit::Role::Heading));
            assert_eq!(window.find(title).label(), Some("Usage"));
            let headings = gpui_kit::base::test_support::snapshots(window)
                .into_iter()
                .filter(|node| {
                    node.role() == Some(gpui_kit::Role::Heading) && node.label() == Some("Usage")
                })
                .count();
            assert_eq!(headings, 1);
        })
        .unwrap_or_else(|e| panic!("navigation: {e}"));
        cx.wait_for(handle, Duration::from_secs(10), |window, _| {
            window.try_find("usage-cost").is_some_and(|node| {
                node.value()
                    .and_then(|value| value.strip_prefix("Recorded cost (USD) · "))
                    == Some(cost)
            })
        })
        .await;
        cx.update_window(handle, |_, window, _| {
            assert_eq!(
                window.find("usage-date-range").value(),
                Some(format!("{start} – {today} · Local").as_str())
            );
            assert_eq!(
                window.find("usage-tokens").value(),
                Some(format!("Tokens · {tokens}").as_str())
            );
            assert_eq!(
                window.find("usage-requests").value(),
                Some(format!("Requests · {requests}").as_str())
            );
            assert_eq!(
                window.find("usage-active-days").value(),
                Some(format!("Active days · {days}").as_str())
            );
            assert_eq!(
                window.find("usage-previous-date-range").value(),
                Some(format!("Previous period · {prior_start} – {prior_end}").as_str())
            );
            assert_eq!(
                window.find("usage-today-incomplete").label(),
                Some("Today is still in progress")
            );
            for (id, change) in [
                "usage-cost-change",
                "usage-tokens-change",
                "usage-requests-change",
                "usage-active-days-change",
            ]
            .into_iter()
            .zip(changes)
            {
                let reading = window.find(id);
                assert_eq!(reading.role(), Some(gpui_kit::Role::Label));
                assert_eq!(reading.value(), Some(change));
            }
        })
        .unwrap_or_else(|e| panic!("usage report: {e}"));
    }
    cx.update_window(handle, |_, window, cx| {
        window.click("usage-view-details", cx);
        window.click("insights-section-Sources", cx)
    })
    .unwrap_or_else(|e| panic!("open scoped sources: {e}"));
    cx.wait_for(handle, Duration::from_secs(3), |window, _| {
        window.try_find("insights-row:codex").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, _| {
        assert!(
            window.try_find("insights-row:claude").is_none(),
            "Codex Usage cannot expose Claude data"
        );
    })
    .unwrap_or_else(|e| panic!("scoped source rows: {e}"));
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap_or_else(|e| panic!("close: {e}"));
    owner.shutdown();
}

#[gpui_kit::test]
async fn usage_filters_keep_applied_dates_and_scope_during_rapid_navigation(
    cx: &mut TestAppContext,
) {
    use ccr_gpui::runtime::insights::InsightsPaths;
    use ccr_usage::fixtures::{SeedBucket, create_projection_db, seed_bucket};
    use chrono::{Duration as Days, Local};

    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    let paths = create_projection_db(&root.path().join("llmusage"));
    let today = Local::now().date_naive();
    let older = today - Days::days(12);
    let conn = rusqlite::Connection::open(&paths.db_path).unwrap_or_else(|e| panic!("db: {e}"));
    for (source, date, model, provider, project, tokens) in [
        ("codex", today, "gpt", "openai", "work", 700),
        ("claude", older, "sonnet", "anthropic", "work", 11),
        ("claude", older, "sonnet", "anthropic", "home", 31),
        ("claude", older, "sonnet", "other", "work", 43),
        ("claude", older, "haiku", "anthropic", "work", 19),
    ] {
        seed_bucket(
            &conn,
            &SeedBucket {
                source: source.into(),
                hour_start: local_noon_bucket(date),
                model: model.into(),
                provider_label: provider.into(),
                project_hash: project.into(),
                total_tokens: tokens,
                ..Default::default()
            },
        );
    }
    drop(conn);
    let services = Services::new(
        owner.handle(),
        ConfigSource::Fixture {
            profiles: root.path().join("profiles.toml"),
            registry: root.path().join("config.toml"),
            delay: Duration::ZERO,
        },
    )
    .with_insights_paths(InsightsPaths {
        usage_root: paths.root_dir,
        archive_db: root.path().join("archive.db"),
        provider_home: root.path().join("home"),
    });
    let (handle, _) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds::new(
                    gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(0.)),
                    gpui_kit::size(gpui_kit::px(960.), gpui_kit::px(640.)),
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| cx.new(|cx| Shell::new(services, window, cx)),
        )
        .unwrap_or_else(|e| panic!("window: {e}"))
    });
    wait_for_environment(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-usage", cx);
        assert_eq!(window.find("nav-usage").checked(), Some(true));
        assert!(
            window.try_find("usage-range-menu").is_some(),
            "missing reporting period control"
        );
        window.click("usage-range-menu", cx);
        window.click("usage-range-7", cx);
    })
    .unwrap_or_else(|e| panic!("seven-day report: {e}"));
    wait_for_usage_tokens(cx, handle, "700").await;
    cx.update_window(handle, |_, window, cx| {
        let cost = window.find("usage-cost").bounds();
        let tokens = window.find("usage-tokens").bounds();
        let requests = window.find("usage-requests").bounds();
        let days = window.find("usage-active-days").bounds();
        assert_eq!(cost.left(), requests.left());
        assert_eq!(tokens.left(), days.left());
        assert!(requests.top() > cost.bottom());
        for id in [
            "usage-range-menu",
            "usage-source",
            "usage-filters",
            "insights-refresh",
            "usage-sync-menu",
        ] {
            assert!(window.find(id).visible(), "{id} in the narrow toolbar");
        }
        window.click("usage-range-menu", cx);
        window.click("usage-range-custom", cx);
        for (id, value) in [
            ("insights-filter-4", "2025-02-30"),
            ("insights-filter-5", "2025-03-01"),
        ] {
            window.click(id, cx);
            window.press("ctrl-a", cx);
            window.input(value, cx);
        }
        window.click("usage-apply-dates", cx);
        assert!(window.find("usage-date-error").visible());
        assert_eq!(window.find("usage-tokens").value(), Some("Tokens · 700"));
        assert_eq!(
            window.find("usage-date-range").value(),
            Some(format!("{} – {today} · Local", today - Days::days(6)).as_str())
        );
        for id in ["insights-filter-4", "insights-filter-5"] {
            window.click(id, cx);
            window.press("ctrl-a", cx);
            window.input(&older.to_string(), cx);
        }
        window.click("usage-apply-dates", cx);
        window.click("usage-source", cx);
        window.click("usage-source-claude", cx);
        window.click("usage-filters", cx);
        for (id, value) in [
            ("insights-filter-1", "sonnet"),
            ("insights-filter-2", "anthropic"),
            ("insights-filter-3", "work"),
        ] {
            window.click(id, cx);
            window.input(value, cx);
        }
        window.click("usage-apply-filters", cx);
    })
    .unwrap_or_else(|e| panic!("custom report: {e}"));
    wait_for_usage_tokens(cx, handle, "11").await;
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(
            window.find("usage-date-range").value(),
            Some(format!("{older} – {older} · Local").as_str())
        );
        assert_eq!(
            window.find("usage-filter-chip-model").value(),
            Some("sonnet")
        );
        window.click("usage-clear-filters", cx);
    })
    .unwrap_or_else(|e| panic!("clear report filters: {e}"));
    wait_for_usage_tokens(cx, handle, "104").await;
    cx.update_window(handle, |_, window, cx| {
        window.click("usage-range-menu", cx);
        window.click("usage-range-90", cx);
        window.click("nav-grok", cx);
        window.click("tool-platform-usage", cx);
        assert!(
            window.try_find("usage-source").is_none(),
            "fixed platform has no source selector"
        );
        assert_eq!(window.find("usage-platform").value(), Some("grok"));
        window.click("nav-usage", cx);
    })
    .unwrap_or_else(|e| panic!("report navigation: {e}"));
    wait_for_usage_tokens(cx, handle, "804").await;
    cx.update_window(handle, |_, window, _| {
        assert_eq!(
            window.find("usage-date-range").value(),
            Some(format!("{} – {today} · Local", today - Days::days(29)).as_str())
        );
        assert!(window.try_find("usage-filter-chip-model").is_none());
    })
    .unwrap_or_else(|e| panic!("fresh report: {e}"));
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap_or_else(|e| panic!("close: {e}"));
    owner.shutdown();
}

async fn wait_for_usage_tokens(
    cx: &mut TestAppContext,
    handle: gpui_kit::AnyWindowHandle,
    tokens: &str,
) {
    cx.wait_for(handle, Duration::from_secs(3), |window, _| {
        // A same-scope refresh keeps the previous readings visible while it rechecks capabilities.
        window.try_find("insights-status").is_none()
            && window.try_find("usage-tokens").is_some_and(|node| {
                node.value()
                    .and_then(|value| value.strip_prefix("Tokens · "))
                    == Some(tokens)
            })
    })
    .await;
}

#[gpui_kit::test]
async fn usage_landing_distinguishes_missing_empty_and_pricing_states(cx: &mut TestAppContext) {
    use ccr_gpui::runtime::insights::InsightsPaths;
    use ccr_usage::fixtures::{
        SeedBucket, create_projection_db, seed_bucket, seed_run_log, set_schema_version,
    };
    use chrono::Local;

    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    let usage_root = root.path().join("llmusage");
    let services = Services::new(
        owner.handle(),
        ConfigSource::Fixture {
            profiles: root.path().join("profiles.toml"),
            registry: root.path().join("config.toml"),
            delay: Duration::ZERO,
        },
    )
    .with_insights_paths(InsightsPaths {
        usage_root: usage_root.clone(),
        archive_db: root.path().join("archive.db"),
        provider_home: root.path().join("home"),
    });
    let (handle, _) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds::new(
                    gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(0.)),
                    gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(800.)),
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| cx.new(|cx| Shell::new(services, window, cx)),
        )
        .unwrap_or_else(|e| panic!("window: {e}"))
    });
    wait_for_environment(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.click("nav-usage", cx);
        assert!(
            window.find("insights-status").label().is_some(),
            "report state must be accessible"
        );
    })
    .unwrap_or_else(|e| panic!("open usage: {e}"));
    wait_for_usage_status(cx, handle, "No llmusage database").await;
    assert!(!usage_root.exists());

    let paths = create_projection_db(&usage_root);
    cx.update_window(handle, |_, window, cx| window.click("insights-refresh", cx))
        .unwrap_or_else(|e| panic!("refresh empty DB: {e}"));
    wait_for_usage_status(cx, handle, "No records in this range").await;
    let conn = rusqlite::Connection::open(&paths.db_path).unwrap_or_else(|e| panic!("db: {e}"));
    let today = Local::now().date_naive();
    let sync = local_noon_bucket(today);
    for (model, status) in [("priced-zero", "static"), ("no-price", "unpriced")] {
        seed_bucket(
            &conn,
            &SeedBucket {
                model: model.into(),
                hour_start: local_noon_bucket(today),
                cost_with_cache_usd: 0.,
                pricing_status: status.into(),
                ..Default::default()
            },
        );
    }
    seed_run_log(&conn, "claude", "recent", &sync);
    drop(conn);
    cx.update_window(handle, |_, window, cx| window.click("insights-refresh", cx))
        .unwrap_or_else(|e| panic!("refresh populated DB: {e}"));
    wait_for_usage_tokens(cx, handle, "200").await;
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(
            window.find("usage-cost-state").label(),
            Some("Partial estimate")
        );
        assert!(
            window
                .find("usage-last-sync")
                .label()
                .is_some_and(|s| s.contains("any source") && s.contains("12:00"))
        );
        window.click("usage-filters", cx);
        window.click("insights-filter-1", cx);
        window.input("no-price", cx);
        window.click("usage-apply-filters", cx);
    })
    .unwrap_or_else(|e| panic!("filter unpriced: {e}"));
    wait_for_usage_tokens(cx, handle, "100").await;
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(
            window.find("usage-cost-state").label(),
            Some("Estimate unavailable")
        );
        window.click("usage-filters", cx);
        window.click("insights-filter-1", cx);
        window.press("ctrl-a", cx);
        window.input("priced-zero", cx);
        window.click("usage-apply-filters", cx);
    })
    .unwrap_or_else(|e| panic!("filter priced zero: {e}"));
    cx.wait_for(handle, Duration::from_secs(3), |window, _| {
        window
            .try_find("usage-cost")
            .is_some_and(|node| node.label() == Some("Recorded cost (USD) · $0.00"))
    })
    .await;
    set_schema_version(&paths, 10);
    cx.update_window(handle, |_, window, cx| window.click("insights-refresh", cx))
        .unwrap_or_else(|e| panic!("refresh old schema: {e}"));
    wait_for_usage_tokens(cx, handle, "100").await;
    cx.update_window(handle, |_, window, cx| {
        window.click("usage-filters", cx);
        window.click("insights-filter-2", cx);
        window.input("openai", cx);
        window.click("usage-apply-filters", cx);
        assert!(window.find("usage-provider-error").visible());
        assert_eq!(window.find("usage-tokens").value(), Some("Tokens · 100"));
    })
    .unwrap_or_else(|e| panic!("unsupported provider filter: {e}"));
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap_or_else(|e| panic!("close: {e}"));
    owner.shutdown();
}

async fn wait_for_usage_status(
    cx: &mut TestAppContext,
    handle: gpui_kit::AnyWindowHandle,
    prefix: &str,
) {
    cx.wait_for(handle, Duration::from_secs(3), |window, _| {
        window
            .try_find("insights-status")
            .is_some_and(|node| node.label().is_some_and(|label| label.starts_with(prefix)))
    })
    .await;
}

#[gpui_kit::test]
fn overview_layout_matches_the_real_shell_chrome(cx: &mut TestAppContext) {
    use ccr_gpui::runtime::insights::InsightsPaths;
    use ccr_usage::fixtures::{SeedBucket, create_projection_db, seed_bucket};
    use chrono::Datelike;
    use gpui_kit::px;

    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    let paths = create_projection_db(&root.path().join("llmusage"));
    // 今天与窗口第一周的周一各一条记录：两格都带 id，可以量到网格两端。
    let today = chrono::Local::now().date_naive();
    let monday = today - chrono::Duration::days(i64::from(today.weekday().num_days_from_monday()));
    let oldest = monday - chrono::Duration::weeks(52);
    let conn = rusqlite::Connection::open(&paths.db_path).unwrap_or_else(|e| panic!("db: {e}"));
    for day in [today, oldest] {
        seed_bucket(
            &conn,
            &SeedBucket {
                hour_start: local_noon_bucket(day),
                ..Default::default()
            },
        );
    }
    drop(conn);
    cx.update(gpui_kit::init);
    // 宽、高、内容宽、格子：与 Geometry 的公式和真实外壳同时一致。
    for (width, height, content, cell) in [
        (1280., 800., 1015., 14.),
        (2000., 1080., 1735., 14.),
        (2048., 1080., 1783., 14.),
        (2560., 1440., 2000., 14.),
        (1100., 800., 835., 12.),
        (960., 640., 743., 10.),
    ] {
        let services = Services::new(
            owner.handle(),
            ConfigSource::Fixture {
                profiles: root.path().join("profiles.toml"),
                registry: root.path().join("config.toml"),
                delay: Duration::ZERO,
            },
        )
        .with_insights_paths(InsightsPaths {
            usage_root: root.path().join("llmusage"),
            archive_db: root.path().join("missing-archive"),
            provider_home: root.path().join("home"),
        });
        let (handle, _) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds::new(
                        gpui_kit::point(px(0.), px(0.)),
                        gpui_kit::size(px(width), px(height)),
                    ))),
                    ..Default::default()
                },
                cx,
                |window, cx| cx.new(|cx| Shell::new(services, window, cx)),
            )
            .unwrap_or_else(|e| panic!("window: {e}"))
        });
        wait_for_environment(cx, handle);
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            cx.run_until_parked();
            let ready = cx
                .update_window(handle, |_, window, cx| {
                    window.render_frame(cx);
                    window.try_find("overview-heat-grid").is_some()
                })
                .unwrap_or_else(|e| panic!("overview: {e}"));
            if ready {
                break;
            }
            assert!(Instant::now() < deadline, "overview report timed out");
            cx.executor().advance_clock(Duration::from_millis(10));
            std::thread::yield_now();
        }
        cx.update_window(handle, |_, window, _| {
            let sheet = window.find("overview-root").bounds();
            // 宽屏第一行是指标、图表、平台对比；其余档位的指标独占一整行。
            let left = window.find("overview-kpis").bounds().left();
            let right = window
                .find("overview-kpis")
                .bounds()
                .right()
                .max(window.find("overview-platforms").bounds().right());
            assert_eq!(right - left, px(content), "content at {width}");
            assert_eq!(
                left - sheet.left(),
                sheet.right() - right,
                "content is centred at {width}"
            );
            if width >= 2048. {
                // 扣除真实标题栏后，最后一行面板仍在同一屏内。
                for id in [
                    "overview-activity",
                    "overview-distribution",
                    "overview-leaders",
                ] {
                    let bottom = window.find(id).bounds().bottom();
                    assert!(bottom <= sheet.bottom(), "{id} {bottom:?} at {width}");
                }
            }
            let weeks = window.find("overview-heat-weeks").bounds();
            let grid = window.find("overview-heat-grid").bounds();
            let expected_w = 53. * cell + 52. * ccr_gpui::theme::HEATMAP_GAP;
            let expected_h = 7. * cell + 6. * ccr_gpui::theme::HEATMAP_GAP;
            assert_eq!(grid.size.width, px(expected_w), "grid width at {width}");
            assert_eq!(grid.size.height, px(expected_h), "grid height at {width}");
            // 支持的窗口宽度都放得下 53 周：两端都在视口内，不需要面板内横滚。
            assert!(grid.right() <= weeks.right(), "{grid:?} vs {weeks:?}");
            assert!(grid.left() >= weeks.left(), "{grid:?} vs {weeks:?}");
            assert!(
                weeks.right() <= window.find("overview-activity").bounds().right(),
                "{weeks:?}"
            );
            window.remove_window();
        })
        .unwrap_or_else(|e| panic!("overview layout: {e}"));
    }
    owner.shutdown();
}

#[gpui_kit::test]
fn workbench_navigation_exposes_thirteen_destinations(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    let (handle, _) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(
                    gpui_kit::Bounds::centered(
                        None,
                        gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(800.)),
                        cx,
                    ),
                )),
                ..Default::default()
            },
            cx,
            |window, cx| {
                cx.new(|cx| {
                    Shell::new(
                        Services::new(
                            owner.handle(),
                            ConfigSource::Fixture {
                                profiles: root.path().join("profiles.toml"),
                                registry: root.path().join("config.toml"),
                                delay: Duration::ZERO,
                            },
                        ),
                        window,
                        cx,
                    )
                })
            },
        )
        .unwrap_or_else(|e| panic!("window: {e}"))
    });
    wait_for_environment(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let settings = window.find("nav-settings").bounds();
        let environment = window.find("shell-environment").bounds();
        assert!(
            settings.size.height >= gpui_kit::px(24.),
            "settings dock is clipped: {settings:?}"
        );
        // 设置在上、执行环境在下，两者不相交，也不能被侧栏裁切。
        assert!(
            settings.bottom() <= environment.top(),
            "settings dock overlaps the environment block: {settings:?} {environment:?}"
        );
        assert!(environment.bottom() <= window.find("shell-sidebar").bounds().bottom());
        assert!(
            settings.bottom() <= window.find("shell-navigation").bounds().bottom(),
            "settings dock is clipped by the navigation rail: {settings:?}"
        );
        for id in [
            "nav-overview",
            "nav-configurations",
            "nav-sessions",
            "nav-resources",
            "nav-platforms",
            "nav-favorites",
            "nav-recent",
            "nav-converter",
            "nav-insights",
            "nav-jobs",
            "nav-install",
        ] {
            assert!(
                window.try_find(id).is_none(),
                "{id} is still a sidebar entry"
            );
        }
        for (nav, page, label) in [
            ("nav-dashboard", "page-dashboard", "Overview"),
            (
                "nav-agent-sessions",
                "page-agent-sessions",
                "Agent sessions",
            ),
            ("nav-mcp-manager", "page-mcp-manager", "MCP Manager"),
            ("nav-claude-code", "page-claude-code", "Claude Code"),
            ("nav-codex", "page-codex", "Codex"),
            ("nav-grok", "page-grok", "Grok"),
            ("nav-antigravity", "page-antigravity", "Antigravity"),
            ("nav-opencode", "page-opencode", "OpenCode"),
            ("nav-commands", "page-commands", "Commands"),
            ("nav-checkin", "page-checkin", "Check-ins"),
            ("nav-sync", "page-sync", "Sync"),
            ("nav-usage", "page-usage", "Usage"),
            ("nav-settings", "page-settings", "Settings"),
        ] {
            window.click(nav, cx);
            assert_eq!(window.find(nav).label(), Some(label));
            assert_eq!(window.find(nav).checked(), Some(true), "{nav} selected");
            if nav != "nav-dashboard" {
                assert_eq!(
                    window.find("nav-dashboard").checked(),
                    Some(false),
                    "{nav} left Overview selected"
                );
            }
            assert!(window.find(page).visible(), "{page} missing");
            let text = gpui_kit::base::test_support::snapshots(window)
                .into_iter()
                .filter_map(|node| node.label().map(str::to_string))
                .collect::<Vec<_>>()
                .join("\n");
            assert!(
                !text.contains("Home insights"),
                "{nav} shows the insights bench"
            );
            assert!(
                !text.contains("Apply / refresh"),
                "{nav} shows refresh debug copy"
            );
        }
        window.click("nav-claude-code", cx);
        window.click("tool-profiles", cx);
        window.click("configuration-filter", cx);
        window.press("f6", cx);
        window.press("f6", cx);
        assert_eq!(window.find("nav-dashboard").focused(), Some(true));
        window.press("up", cx);
        assert_eq!(window.find("nav-settings").focused(), Some(true));
        assert_eq!(window.find("nav-claude-code").checked(), Some(true));
        window.press("down", cx);
        assert_eq!(window.find("nav-dashboard").focused(), Some(true));
        window.press("down", cx);
        assert_eq!(window.find("nav-usage").focused(), Some(true));
        assert_eq!(window.find("nav-claude-code").checked(), Some(true));
        assert_eq!(window.find("nav-usage").checked(), Some(false));
        window.press("enter", cx);
        assert!(window.find("page-usage").visible());
        assert_eq!(window.find("nav-usage").checked(), Some(true));
        window.press("tab", cx);
        assert_eq!(window.find("nav-agent-sessions").focused(), Some(true));
        assert_eq!(window.find("nav-usage").checked(), Some(true));
        window.press("enter", cx);
        assert!(window.find("page-agent-sessions").visible());
        window.click("nav-claude-code", cx);
        window.click("tool-profiles", cx);
        window.click("configuration-filter", cx);
        window.press("f6", cx);
        window.press("f6", cx);
        assert_eq!(window.find("nav-dashboard").focused(), Some(true));
        window.click("nav-checkin", cx);
        assert_eq!(window.find("nav-checkin").checked(), Some(true));
        assert_eq!(window.find("nav-dashboard").checked(), Some(false));
        assert_eq!(
            window.find("nav-checkin").focused(),
            Some(true),
            "Check-ins did not take the sidebar focus ring"
        );
        assert_ne!(
            window.find("nav-dashboard").focused(),
            Some(true),
            "Overview keeps the sidebar focus ring"
        );
        window.click("nav-settings", cx);
        assert_eq!(window.find("nav-settings").checked(), Some(true));
        assert_eq!(window.find("nav-settings").focused(), Some(true));
        assert_eq!(window.find("nav-dashboard").focused(), Some(false));
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("navigation: {e}"));
    owner.shutdown();
}

fn seed_catalog(source: &ConfigSource, platform: ccr_config::Platform, name: &str, current: bool) {
    let context = context(source, platform).unwrap_or_else(|_| panic!("context"));
    context
        .run(|| {
            let mut config = ccr_config::CcsConfig {
                default_config: name.into(),
                current_config: if current { name.into() } else { String::new() },
                settings: Default::default(),
                sections: Default::default(),
            };
            config.sections.insert(
                name.into(),
                ccr_config::ConfigSection {
                    description: Some("Fixture profile".into()),
                    base_url: Some("https://fixture.invalid".into()),
                    auth_token: Some(ccr_core::Secret::new("sk-native-profile-secret-sentinel")),
                    model: Some("fixture-model".into()),
                    enabled: Some(true),
                    ..Default::default()
                },
            );
            context.manager().save(&config)
        })
        .unwrap_or_else(|_| panic!("seed"));
}

fn page_labels(window: &gpui_kit::Window) -> String {
    gpui_kit::base::test_support::snapshots(window)
        .into_iter()
        .filter_map(|node| node.label().map(str::to_string))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Explicit QA preparation only. The supplied new directory must be beneath
/// this checkout's outputs/desktop; no user roots or existing fixture are read.
#[test]
#[ignore = "explicit isolated native workbench preparation"]
fn prepare_native_workbench_fixture() {
    use ccr_app::platform_settings::{Document, Format, SaveOutcome};
    use ccr_app::runtime::{EnvironmentId, Platform, RequestKey};
    use ccr_app::usage::observer::subscription::SubscriptionDto;
    use ccr_core::core::BackupPolicy;
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap_or_else(|| panic!("repo"));
    let output = repo
        .join("outputs/desktop")
        .canonicalize()
        .unwrap_or_else(|e| panic!("output: {e}"));
    let root = std::path::PathBuf::from(
        std::env::var_os("CCR_NATIVE_FIXTURE_ROOT")
            .unwrap_or_else(|| panic!("set CCR_NATIVE_FIXTURE_ROOT")),
    );
    assert!(root.is_absolute());
    let parent = root
        .parent()
        .unwrap_or_else(|| panic!("fixture parent"))
        .canonicalize()
        .unwrap_or_else(|e| panic!("parent: {e}"));
    assert!(
        parent.starts_with(&output),
        "fixture must stay in outputs/desktop"
    );
    assert!(!root.exists(), "refuse existing fixture");
    std::fs::create_dir(&root).unwrap_or_else(|e| panic!("fixture: {e}"));
    std::fs::write(
        root.join("CCR_NATIVE_DEMO_ONLY"),
        "Synthetic native workbench fixture. No real credentials.\n",
    )
    .unwrap_or_else(|e| panic!("sentinel: {e}"));
    let source = ConfigSource::Fixture {
        profiles: root.join("profiles.toml"),
        registry: root.join("registry.toml"),
        delay: Duration::ZERO,
    };
    for (platform, name) in [
        (ccr_config::Platform::Claude, "demo-claude"),
        (ccr_config::Platform::Codex, "demo-codex"),
        (ccr_config::Platform::Grok, "demo-grok"),
    ] {
        seed_catalog(&source, platform, name, true);
        let context = context(&source, platform).unwrap_or_else(|_| panic!("fixture context"));
        context
            .run(|| {
                let mut config = context.manager().load()?;
                let template = config.sections.get(name).cloned().unwrap_or_default();
                config.sections.insert(format!("{name}-backup"), template);
                context.manager().save(&config)
            })
            .unwrap_or_else(|_| panic!("fixture profiles"));
    }
    let save = |path: std::path::PathBuf, content: &str, format: Format| {
        let document = Document::new(
            path,
            None,
            BackupPolicy::Dir {
                dir: root.join("fixture-backups"),
                prefix: "native-qa".into(),
            },
            Some(root.join("fixture-locks")),
            format,
        );
        let snapshot = document.read().unwrap_or_else(|_| panic!("fixture read"));
        assert!(matches!(
            document.save_text(content, &snapshot),
            Ok(SaveOutcome::Saved { .. })
        ));
    };
    // Each existing adapter deliberately captures a separate fixture root.
    // Seed all of them explicitly, instead of falling through to a user's HOME.
    for directory in [
        "desktop-platform-fixture",
        "desktop-resource-fixture",
        "desktop-mcp-fixture",
    ] {
        let roots =
            ccr_cli::application::platform_roots::PlatformRoots::fixture(&root.join(directory))
                .unwrap_or_else(|_| panic!("captured roots"));
        for (relative, content) in [
            (
                "agents/reviewer.md",
                "---\nname: reviewer\ndescription: Synthetic local reviewer\n---\nNever execute this fixture.",
            ),
            (
                "skills/demo/SKILL.md",
                "---\nname: demo\ndescription: Synthetic skill\nversion: 1.0.0\n---\nNever execute this fixture.",
            ),
            (
                "commands/review.md",
                "Synthetic legacy command; never execute.",
            ),
            (
                "plugins/installed_plugins.json",
                r#"{"version":2,"plugins":{"demo@fixture":[{"version":"1.0.0","scope":"user"}]}}"#,
            ),
        ] {
            let path = roots.claude.config_dir.join(relative);
            std::fs::create_dir_all(path.parent().unwrap_or_else(|| panic!("fixture parent")))
                .unwrap_or_else(|e| panic!("fixture directory: {e}"));
            std::fs::write(path, content).unwrap_or_else(|e| panic!("fixture metadata: {e}"));
        }
        save(
            roots.claude.settings_file,
            r#"{"model":"demo-sonnet","agents":[{"name":"reviewer","model":"demo-sonnet","tools":[]}],"plugins":[{"id":"demo-plugin","name":"demo-plugin","version":"0.0.0","enabled":false}],"slashCommands":[{"name":"review","description":"Synthetic command","command":"fixture-do-not-run"}],"mcpServers":{"demo-files":{"command":"fixture-do-not-run"}}}"#,
            Format::Json,
        );
        save(
            roots.codex_runtime.join("config.toml"),
            "model = 'demo-codex-model'\n[mcp_servers.demo]\ncommand = 'fixture-do-not-run'\n",
            Format::Toml,
        );
        save(
            roots.grok_runtime.join("config.toml"),
            "[models]\ndefault = 'demo-grok-model'\n",
            Format::Toml,
        );
        save(
            roots.home.join(".config/opencode/opencode.json"),
            r#"{"model":"demo/provider","provider":{"demo":{"name":"Synthetic provider"}}}"#,
            Format::Json,
        );
    }
    let paths = ccr_usage::fixtures::create_projection_db(&root.join("usage"));
    let conn = rusqlite::Connection::open(&paths.db_path)
        .unwrap_or_else(|e| panic!("fixture database: {e}"));
    let today = chrono::Local::now().date_naive();
    for day in 0..30 {
        if day % 7 == 3 {
            continue;
        }
        let date = today - chrono::Duration::days(day);
        ccr_usage::fixtures::seed_bucket(
            &conn,
            &ccr_usage::fixtures::SeedBucket {
                source: "claude".into(),
                provider_label: "Synthetic provider".into(),
                model: format!("demo-model-{}", day % 7),
                hour_start: format!("{date}T12:00:00Z"),
                cost_with_cache_usd: if day == 0 {
                    0.004
                } else {
                    (day % 6) as f64 * 0.37
                },
                ..Default::default()
            },
        );
    }
    ccr_usage::fixtures::seed_run_log(&conn, "claude", "recent", &chrono::Utc::now().to_rfc3339());
    drop(conn);
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let services = Services::new(owner.handle(), source);
    let requests = ccr_gpui::runtime::insights::InsightsRequests::new(&services);
    requests
        .observer_save(
            RequestKey {
                environment: EnvironmentId::Local("native-demo".into()),
                platform: Platform::Claude,
                generation: 1,
                request_id: 1,
            },
            None,
            SubscriptionDto {
                mode: "subscription".into(),
                plan: "custom".into(),
                monthly_usd: 20.0,
            },
        )
        .unwrap_or_else(|_| panic!("fixture subscription"));
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match requests.observer_update() {
            ccr_gpui::runtime::insights::observer::Update::Finished(Ok(_)) => break,
            ccr_gpui::runtime::insights::observer::Update::Finished(Err(_)) => {
                panic!("fixture observer write")
            }
            _ => {}
        }
        assert!(Instant::now() < deadline, "fixture observer timeout");
        std::thread::sleep(Duration::from_millis(10));
    }
    owner.shutdown();
    std::fs::write(root.join("fixture.json"),serde_json::to_string_pretty(&serde_json::json!({"demo":true,"profiles":root.join("profiles.toml"),"registry":root.join("registry.toml"),"observer_db":root.join("observer.db")})).unwrap_or_else(|e|panic!("manifest: {e}"))).unwrap_or_else(|e|panic!("manifest: {e}"));
}

#[gpui_kit::test]
fn narrow_codex_navigation_reveals_each_keyboard_selection(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    let source = ConfigSource::Fixture {
        profiles: root.path().join("missing.toml"),
        registry: root.path().join("registry.toml"),
        delay: Duration::ZERO,
    };
    let (handle, _) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds::new(
                    gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(0.)),
                    gpui_kit::size(gpui_kit::px(960.), gpui_kit::px(640.)),
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| cx.new(|cx| Shell::new(Services::new(owner.handle(), source), window, cx)),
        )
        .unwrap_or_else(|e| panic!("window: {e}"))
    });
    wait_for_environment(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-codex", cx);
        for _ in 0..128 {
            if window.find("tool-home").focused() == Some(true) {
                break;
            }
            window.press("tab", cx);
        }
        for (id, title) in [
            ("tool-home", "Workbench"),
            ("tool-profiles", "Profiles"),
            ("tool-auth", "Accounts"),
            ("tool-settings", "Settings"),
            ("tool-providers", "Providers"),
            ("tool-models", "Models"),
            ("tool-platform-mcp", "MCP"),
            ("tool-files", "Instructions"),
            ("tool-extensions", "Extensions"),
            ("tool-platform-usage", "Usage"),
            ("tool-platform-sessions", "Sessions"),
        ] {
            window.simulate_next_frame(cx);
            window.render_frame(cx);
            let tab = window.find(id);
            let navigation = window.find("platform-tab-scroll").bounds();
            assert_eq!(tab.focused(), Some(true), "{id}");
            assert_eq!(window.find("platform-tab-heading").label(), Some(title));
            assert!(
                tab.bounds().left() >= navigation.left() - gpui_kit::px(1.)
                    && tab.bounds().right() <= navigation.right() + gpui_kit::px(1.),
                "selected tab clipped: {id}: {:?} in {navigation:?}",
                tab.bounds()
            );
            window.press("right", cx);
        }
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        assert_eq!(window.find("tool-home").focused(), Some(true));
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("Codex navigation: {e}"));
    owner.shutdown();
}

#[gpui_kit::test]
async fn platform_workbench_is_default_and_scoped_navigation_keeps_platform(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    let source = ConfigSource::Fixture {
        profiles: root.path().join("profiles.toml"),
        registry: root.path().join("registry.toml"),
        delay: Duration::ZERO,
    };
    seed_catalog(
        &source,
        ccr_config::Platform::Claude,
        "claude-workbench",
        true,
    );
    seed_catalog(
        &source,
        ccr_config::Platform::Codex,
        "codex-workbench",
        false,
    );
    let (handle, _) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| Shell::new(Services::new(owner.handle(), source), window, cx))
        })
        .unwrap_or_else(|e| panic!("window: {e}"))
    });
    wait_for_environment(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-claude-code", cx);
        assert!(window.find("platform-workbench").visible());
        assert!(window.try_find("configuration-filter").is_none());
        assert_eq!(
            window.find("platform-tab-heading").label(),
            Some("Workbench")
        );
        for id in [
            "tool-profiles",
            "tool-auth",
            "tool-platform-mcp",
            "tool-extensions",
            "tool-settings",
            "tool-files",
            "tool-platform-usage",
            "tool-platform-sessions",
        ] {
            assert!(window.find(id).visible(), "missing scoped link {id}");
        }
        for id in [
            "workbench-files",
            "workbench-mcp",
            "workbench-agents",
            "workbench-plugins",
            "workbench-commands",
            "workbench-sessions",
        ] {
            assert!(window.try_find(id).is_none(), "duplicate home link {id}");
        }
    })
    .unwrap_or_else(|e| panic!("default: {e}"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window
            .find("workbench-current-profile")
            .label()
            .is_some_and(|label| label.contains("claude-workbench"))
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.click("tool-auth", cx);
        assert_eq!(window.find("tool-auth").checked(), Some(true));
        window.click("tool-extensions", cx);
        assert!(window.find("page-claude-code").visible());
        assert!(window.try_find("claude-resource-agents").is_none());
        window.click("tool-profiles", cx);
    })
    .unwrap_or_else(|e| panic!("scoped agents: {e}"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("configuration:claude-workbench").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.click("nav-codex", cx);
        assert!(window.find("platform-workbench").visible());
        assert_eq!(
            window.find("platform-tab-heading").label(),
            Some("Workbench")
        );
        assert!(window.try_find("claude-cost-month").is_none());
        assert!(!page_labels(window).contains("claude-workbench"));
        window.click("tool-platform-usage", cx);
        assert!(window.find("page-codex").visible());
        assert_eq!(window.find("usage-platform").value(), Some("codex"));
        window.click("nav-usage", cx);
        assert_eq!(window.find("usage-source").label(), Some("All sources"));
        window.click("nav-grok", cx);
        assert!(window.try_find("tool-platform-mcp").is_none());
        assert!(window.try_find("workbench-mcp").is_none());
        assert!(window.try_find("tool-plugins").is_none());
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("platform isolation: {e}"));
    owner.shutdown();
}

#[gpui_kit::test]
async fn platform_workbench_claude_partial_costs_recover_and_link_to_daily_report(
    cx: &mut TestAppContext,
) {
    use ccr_gpui::runtime::insights::InsightsPaths;
    use ccr_usage::fixtures::{SeedBucket, create_projection_db, seed_bucket};
    use chrono::{Datelike, Local, Utc};

    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    let today = Local::now().date_naive();
    let paths = InsightsPaths {
        usage_root: root.path().join("usage"),
        archive_db: root.path().join("archive.db"),
        provider_home: root.path().join("home"),
    };
    let db = create_projection_db(&paths.usage_root);
    let conn = rusqlite::Connection::open(db.db_path).unwrap_or_else(|e| panic!("usage: {e}"));
    for (days_ago, source, cost) in [
        (45, "claude", 8.0),
        (1, "claude", 2.75),
        (0, "claude", 0.0),
        (0, "codex", 99.0),
    ] {
        let day = today - chrono::Duration::days(days_ago);
        let noon = day
            .and_hms_opt(12, 0, 0)
            .and_then(|time| time.and_local_timezone(Local).earliest())
            .unwrap_or_else(|| panic!("local noon"));
        seed_bucket(
            &conn,
            &SeedBucket {
                source: source.into(),
                hour_start: noon
                    .with_timezone(&Utc)
                    .format("%Y-%m-%dT%H:%M:%SZ")
                    .to_string(),
                cost_with_cache_usd: cost,
                ..Default::default()
            },
        );
    }
    drop(conn);
    let source = ConfigSource::Fixture {
        registry: root.path().join("registry.toml"),
        profiles: root.path().join("profiles.toml"),
        delay: Duration::ZERO,
    };
    let profile = "Claude 平台开发环境 · west coast integration workspace · shared team project · 复杂配置名称";
    seed_catalog(&source, ccr_config::Platform::Claude, profile, true);
    let services = Services::new(owner.handle(), source).with_insights_paths(paths);
    let (handle, _) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| Shell::new(services, window, cx))
        })
        .unwrap_or_else(|e| panic!("window: {e}"))
    });
    wait_for_environment(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-claude-code", cx);
    })
    .unwrap_or_else(|e| panic!("workbench: {e}"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("workbench-claude-trend-plot").is_some()
            && window
                .try_find("claude-subscription")
                .is_some_and(|node| node.label().is_some_and(|s| s == "Not configured"))
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        let current = window.find("workbench-current-profile");
        assert!(current.label().is_some_and(|label| label.contains(profile)));
        assert!(current.bounds().right() <= window.find("platform-workbench").bounds().right());
        assert!(window.find("workbench-refresh").visible());
        assert_eq!(
            window.find("workbench-access-toggle").expanded(),
            Some(false)
        );
        assert!(window.try_find("workbench-access-details").is_none());
        let compact_top = window.find("claude-cost-today").bounds().top();
        window.click("workbench-access-toggle", cx);
        assert_eq!(
            window.find("workbench-access-toggle").expanded(),
            Some(true)
        );
        assert!(window.find("workbench-access-details").visible());
        assert!(window.find("claude-cost-today").bounds().top() > compact_top);
        assert!(window.find("workbench-credential").visible());
        window.click("workbench-access-toggle", cx);
        assert_eq!(window.find("claude-cost-today").bounds().top(), compact_top);
        assert!(
            window
                .find("claude-cost-today")
                .label()
                .is_some_and(|label| label.contains("$0.00"))
        );
        assert!(
            window
                .find("claude-cost-total")
                .label()
                .is_some_and(|label| label.contains("$10.75"))
        );
    })
    .unwrap_or_else(|e| panic!("partial report: {e}"));

    drop(
        ccr_db::database::create_app_pool_at(&root.path().join("observer.db"), root.path())
            .unwrap_or_else(|e| panic!("observer: {e}")),
    );
    cx.update_window(handle, |_, window, cx| {
        window.click("workbench-refresh", cx)
    })
    .unwrap_or_else(|e| panic!("refresh: {e}"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window
            .try_find("claude-cost-total")
            .is_some_and(|node| node.label().is_some_and(|s| s.contains("10.75")))
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        for (id, amount) in [
            ("claude-cost-today", "$0.00"),
            (
                "claude-cost-month",
                if today.day() == 1 { "$0.00" } else { "$2.75" },
            ),
        ] {
            let metric = window.find(id);
            assert!(
                metric.label().is_some_and(|s| s.contains(amount)),
                "{metric:?}"
            );
        }
        window.click("claude-cost-exact-toggle", cx);
        assert!(window.find("claude-cost-exact-table").visible());
        assert!(window.try_find("workbench-usage").is_none());
        window.click("tool-platform-usage", cx);
        assert_eq!(window.find("usage-platform").value(), Some("claude"));
        window.click("tool-home", cx);
        assert!(window.find("platform-workbench").visible());
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("metrics/report: {e}"));
    owner.shutdown();
}

#[gpui_kit::test]
async fn profile_pages_show_only_their_catalog(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    let source = ConfigSource::Fixture {
        profiles: root.path().join("profiles.toml"),
        registry: root.path().join("registry.toml"),
        delay: Duration::ZERO,
    };
    seed_catalog(&source, ccr_config::Platform::Claude, "claude-kept", true);
    seed_catalog(&source, ccr_config::Platform::Codex, "codex-kept", false);
    let claude =
        context(&source, ccr_config::Platform::Claude).unwrap_or_else(|_| panic!("fixture"));
    claude
        .run(|| {
            claude.instance().apply_profile("claude-kept")?;
            claude.manager().mutate(|catalog| {
                if let Some(row) = catalog.sections.get_mut("claude-kept") {
                    row.enabled = Some(false);
                }
                Ok(())
            })
        })
        .unwrap_or_else(|_| panic!("seed matched disabled profile"));
    let codex = context(&source, ccr_config::Platform::Codex).unwrap_or_else(|_| panic!("fixture"));
    write_fixture(&codex.instance().get_settings_path(), "[");
    let retry_source = source.clone();
    let (handle, _) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(
                    gpui_kit::Bounds::centered(
                        None,
                        gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(800.)),
                        cx,
                    ),
                )),
                ..Default::default()
            },
            cx,
            |window, cx| cx.new(|cx| Shell::new(Services::new(owner.handle(), source), window, cx)),
        )
        .unwrap_or_else(|e| panic!("window: {e}"))
    });
    wait_for_environment(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("nav-converter").is_none());
        window.click("nav-claude-code", cx);
        window.click("tool-profiles", cx);
    })
    .unwrap_or_else(|e| panic!("open claude: {e}"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("configuration:claude-kept").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("page-claude-code").visible());
        let text = page_labels(window);
        assert_eq!(
            window.find("configuration:claude-kept").label(),
            Some("claude-kept, Runtime config matches, Disabled")
        );
        assert_eq!(
            window.find("configuration-runtime-summary").label(),
            Some("Local · settings.json · CCR marker claude-kept · Runtime config matches")
        );
        assert_eq!(
            window.find("configuration-status").label(),
            Some("1 / 1 profile")
        );
        assert!(!text.contains("codex-kept"));
        assert!(!text.contains("sk-native-profile-secret-sentinel"));
        assert!(!text.contains("Home insights"));
        assert!(!text.contains("Apply / refresh"));
        window.click("configuration:claude-kept", cx);
        window.render_frame(cx);
        let credential = window
            .find("configuration-credential")
            .label()
            .unwrap_or_default()
            .to_string();
        assert!(credential.contains("••••"), "{credential}");
        assert!(!credential.contains("sk-n"));
        assert!(!credential.contains("sk-native-profile-secret-sentinel"));
        assert!(!page_labels(window).contains("sk-native-profile-secret-sentinel"));
        window.click("nav-codex", cx);
        window.click("tool-profiles", cx);
    })
    .unwrap_or_else(|e| panic!("open codex: {e}"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("configuration:codex-kept").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("page-codex").visible());
        assert_eq!(
            window.find("configuration-runtime-summary").label(),
            Some("Local · config.toml · Cannot verify · invalid format")
        );
        let text = page_labels(window);
        assert_eq!(
            window.find("configuration:codex-kept").label(),
            Some("codex-kept")
        );
        assert_eq!(
            window.find("configuration-status").label(),
            Some("1 / 1 profile")
        );
        assert!(!text.contains("claude-kept"));
        assert!(!text.contains("sk-native-profile-secret-sentinel"));
        window.click("nav-grok", cx);
        window.click("tool-profiles", cx);
    })
    .unwrap_or_else(|e| panic!("open grok: {e}"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window
            .try_find("configuration-status")
            .and_then(|node| {
                node.label()
                    .map(|label| label.contains("Catalog or profile not found"))
            })
            .unwrap_or(false)
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("page-grok").visible());
        let text = page_labels(window);
        assert!(text.contains("Catalog or profile not found"));
        assert!(!text.contains("claude-kept"));
        assert!(!text.contains("codex-kept"));
        assert!(window.try_find("configuration:claude-kept").is_none());
        assert!(window.try_find("configuration:codex-kept").is_none());
        assert!(!text.contains("sk-native-profile-secret-sentinel"));
        assert!(!text.contains("Home insights"));
        assert!(!text.contains("Apply / refresh"));
        seed_catalog(&retry_source, ccr_config::Platform::Grok, "grok-kept", true);
        window.click("configuration-refresh", cx);
    })
    .unwrap_or_else(|e| panic!("grok: {e}"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("configuration:grok-kept").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, _| {
        assert_eq!(
            window.find("configuration-runtime-summary").label(),
            Some("Local · config.toml · grok-kept · Recovery baseline missing")
        );
        assert_eq!(
            window.find("configuration:grok-kept").label(),
            Some("grok-kept, Recovery baseline missing")
        );
        window.remove_window();
    })
    .unwrap_or_else(|_| panic!("grok retry"));
    owner.shutdown();
}

fn write_fixture(path: &std::path::Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap_or_else(|| panic!("parent")))
        .unwrap_or_else(|e| panic!("dir: {e}"));
    std::fs::write(path, body).unwrap_or_else(|e| panic!("write: {e}"));
}

#[gpui_kit::test]
async fn platform_routes_show_supported_local_status_without_secrets(cx: &mut TestAppContext) {
    // A newly mounted button may omit its disabled snapshot. Wait for a visible
    // read result instead; successful values are asserted separately below.
    async fn loaded(cx: &mut TestAppContext, handle: gpui_kit::AnyWindowHandle) {
        cx.wait_for(handle, Duration::from_secs(10), |window, _| {
            // 设置类 tab 陈述设置文件，账户 tab 陈述凭据观测；任一出现即已读完。
            window.try_find("platform-file-status").is_some()
                || window.try_find("platform-auth-status").is_some()
                || window.try_find("platform-operation-status").is_some()
        })
        .await;
    }
    fn safe_state(window: &gpui_kit::Window) -> String {
        let nodes = gpui_kit::base::test_support::snapshots(window);
        let ids: Vec<_> = nodes
            .iter()
            .filter_map(|node| {
                let id = format!("{:?}", node.path().last()?);
                id.contains("platform-").then_some(id)
            })
            .collect();
        let statuses: Vec<_> = [
            "platform-file-status",
            "platform-auth-status",
            "platform-provider-status",
            "platform-operation-status",
        ]
        .into_iter()
        .filter_map(|id| {
            window
                .try_find(id)
                .map(|node| (id, node.label().map(str::to_owned)))
        })
        .collect();
        format!("field paths={ids:?}; safe statuses={statuses:?}")
    }
    fn private_projection(window: &gpui_kit::Window, secret: &str, foreign_models: &[&str]) {
        for node in gpui_kit::base::test_support::snapshots(window) {
            for value in [node.label(), node.value()].into_iter().flatten() {
                assert!(
                    !value.contains(secret),
                    "stored secret reached a visible projection"
                );
                for model in foreign_models {
                    assert!(
                        !value.contains(model),
                        "another platform's model reached this projection"
                    );
                }
            }
        }
    }
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    let home = root.path().join("desktop-platform-fixture").join("home");
    let secret = "sk-platform-route-sentinel";
    write_fixture(
        &home.join(".claude/settings.json"),
        &format!(r#"{{"model":"sonnet","env":{{"TOKEN":"{secret}"}}}}"#),
    );
    write_fixture(
        &home.join(".codex/config.toml"),
        "model = \"gpt-5\"\ncli_auth_credentials_store = \"file\"\n",
    );
    write_fixture(
        &home.join(".grok/config.toml"),
        "[models]\ndefault = \"grok-3\"\n",
    );
    let scope = "https://auth.x.ai::fixture-client";
    let grok_auth = home.join(".grok/auth.json");
    write_fixture(
        &grok_auth,
        &serde_json::json!({(scope): {
            "auth_mode": "oidc",
            "oidc_issuer": "https://auth.x.ai",
            "oidc_client_id": "fixture-client",
            "key": secret,
            "user_id": "synthetic-grok-user",
            "create_time": "2026-01-01T00:00:00Z"
        }})
        .to_string(),
    );
    let captured = ccr_cli::application::platform_roots::PlatformRoots::fixture(
        &root
            .path()
            .join("desktop-platform-fixture")
            .canonicalize()
            .unwrap_or_else(|error| panic!("fixture root: {error}")),
    )
    .unwrap_or_else(|error| panic!("captured roots: {error}"));
    let grok = ccr_cli::services::GrokAuthService::from_roots(captured);
    let revision = grok
        .read_snapshot()
        .unwrap_or_else(|error| panic!("fixture Grok state: {error}"))
        .revision;
    grok.save_current("grok-fixture-only", scope, &revision, false)
        .unwrap_or_else(|error| panic!("fixture Grok account: {error}"));
    // A saved fixture account must be visible even without runtime credentials.
    std::fs::remove_file(&grok_auth)
        .unwrap_or_else(|error| panic!("clear fixture runtime: {error}"));
    write_fixture(
        &home.join(".config/opencode/opencode.json"),
        &format!(
            r#"{{"model":"opencode-model","provider":{{"fixture-provider":{{"apiKey":"{secret}"}}}}}}"#
        ),
    );
    write_fixture(
        &home.join(".gemini/antigravity-cli/settings.json"),
        &format!(r#"{{"apiKey":"{secret}","theme":"dark"}}"#),
    );
    let original_sources: Vec<_> = [
        ".claude/settings.json",
        ".codex/config.toml",
        ".grok/config.toml",
        ".config/opencode/opencode.json",
        ".gemini/antigravity-cli/settings.json",
    ]
    .into_iter()
    .map(|relative| {
        let path = home.join(relative);
        let bytes = std::fs::read(&path).unwrap_or_else(|_| panic!("fixture source"));
        (path, bytes)
    })
    .collect();
    let (handle, _) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| {
                Shell::new(
                    Services::new(
                        owner.handle(),
                        ConfigSource::Fixture {
                            profiles: root.path().join("profiles.toml"),
                            registry: root.path().join("registry.toml"),
                            delay: Duration::ZERO,
                        },
                    ),
                    window,
                    cx,
                )
            })
        })
        .unwrap_or_else(|e| panic!("window: {e}"))
    });
    wait_for_environment(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-claude-code", cx);
        window.click("tool-profiles", cx);
    })
    .unwrap_or_else(|e| panic!("claude catalog: {e}"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window
            .try_find("configuration-status")
            .and_then(|node| node.label().map(|label| label.contains("not found")))
            .unwrap_or(false)
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("page-claude-code").visible());
        assert!(!page_labels(window).contains("model: sonnet"));
        window.click("tool-settings", cx);
    })
    .unwrap_or_else(|e| panic!("claude accounts: {e}"));
    loaded(cx, handle).await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window
                .try_find("platform-setting-model")
                .and_then(|node| node.value().map(str::to_owned)),
            Some("sonnet".into()),
            "{}",
            safe_state(window)
        );
        assert!(window.try_find("platform-common-form").is_some());
        assert!(window.try_find("platform-field-model").is_none());
        // 设置 tab 陈述运行设置分组；账户分组只属于账户 tab。
        assert_eq!(
            window.find("platform-group-runtime").label(),
            Some("Runtime settings")
        );
        assert!(window.try_find("platform-group-provider-catalog").is_none());
        assert!(window.try_find("platform-accounts-saved").is_none());
        assert!(window.try_find("platform-show-layers").is_some());
        // 设置 tab 只显示设置那部分：没有凭据观测和已保存账户。
        assert!(window.try_find("platform-auth-status").is_none());
        let text = page_labels(window);
        assert!(!text.contains("No runtime credential was detected."));
        assert!(!text.contains("No saved accounts."));
        private_projection(window, secret, &["gpt-5", "grok-3", "opencode-model"]);
        window.click("tool-auth", cx);
    })
    .unwrap_or_else(|e| panic!("claude settings: {e}"));
    loaded(cx, handle).await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        // 账户 tab 只显示账户那部分：不渲染设置文件状态和运行设置字段。
        assert_eq!(
            window
                .try_find("platform-auth-status")
                .and_then(|node| node.label().map(str::to_owned)),
            Some("No runtime credential was detected.".into()),
            "{}",
            safe_state(window)
        );
        assert!(window.try_find("platform-field-model").is_none());
        assert!(window.try_find("platform-file-status").is_none());
        let text = page_labels(window);
        assert!(!text.contains("model: sonnet"));
        assert!(!text.contains("settings.json was found"));
        assert!(text.contains("No runtime credential was detected."));
        assert!(text.contains("No saved accounts."));
        assert!(!text.contains(secret));
        assert!(!text.contains("TOKEN"));
        assert!(!text.contains(" / "));
        assert!(!text.contains("Home insights"));
        assert!(!text.contains("Apply / refresh"));
        // 账户 tab：当前登录与已保存账户分组，不显示设置的配置来源开关或设置分组。
        assert!(window.try_find("platform-accounts-current").is_some());
        assert!(window.try_find("platform-accounts-saved").is_some());
        assert!(window.try_find("platform-show-layers").is_none());
        assert!(window.try_find("platform-group-runtime").is_none());
        assert!(window.try_find("platform-account-switch").is_none());
        assert_eq!(window.find("platform-account-save").focused(), None);
        private_projection(window, secret, &["gpt-5", "grok-3", "opencode-model"]);
        window.click("nav-codex", cx);
        window.click("tool-profiles", cx);
        window.click("tool-settings", cx);
    })
    .unwrap_or_else(|e| panic!("codex accounts: {e}"));
    loaded(cx, handle).await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window
                .try_find("platform-setting-model")
                .and_then(|node| node.value().map(str::to_owned)),
            Some("gpt-5".into()),
            "{}",
            safe_state(window)
        );
        assert!(window.try_find("platform-common-form").is_some());
        assert!(window.try_find("platform-auth-status").is_none());
        private_projection(window, secret, &["sonnet", "grok-3", "opencode-model"]);
        window.click("tool-auth", cx);
    })
    .unwrap_or_else(|e| panic!("codex settings: {e}"));
    loaded(cx, handle).await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("platform-auth-status").is_some(),
            "{}",
            safe_state(window)
        );
        assert!(window.try_find("platform-field-model").is_none());
        assert!(window.try_find("platform-file-status").is_none());
        let text = page_labels(window);
        assert!(!text.contains("model: gpt-5"));
        assert!(window.find("page-codex").visible());
        assert!(text.contains("No runtime credential was detected."));
        assert!(text.contains("No saved accounts."));
        assert!(!text.contains(secret));
        private_projection(window, secret, &["sonnet", "grok-3", "opencode-model"]);
        window.click("nav-grok", cx);
        window.click("tool-profiles", cx);
        window.click("tool-settings", cx);
    })
    .unwrap_or_else(|e| panic!("grok accounts: {e}"));
    loaded(cx, handle).await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window
                .try_find("platform-setting-default_model")
                .and_then(|node| node.value().map(str::to_owned)),
            Some("grok-3".into()),
            "{}",
            safe_state(window)
        );
        assert!(window.try_find("platform-common-form").is_some());
        assert!(window.try_find("platform-auth-status").is_none());
        assert!(
            window
                .try_find("platform-account-grok-fixture-only")
                .is_none()
        );
        private_projection(window, secret, &["sonnet", "gpt-5", "opencode-model"]);
        window.click("tool-auth", cx);
    })
    .unwrap_or_else(|e| panic!("grok settings: {e}"));
    loaded(cx, handle).await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("platform-auth-status").is_some(),
            "{}",
            safe_state(window)
        );
        assert!(window.try_find("platform-field-default_model").is_none());
        assert!(window.try_find("platform-file-status").is_none());
        let text = page_labels(window);
        assert!(!text.contains("default_model: grok-3"));
        assert!(window.find("page-grok").visible());
        assert!(text.contains("No runtime credential was detected."));
        assert_eq!(
            window.find("platform-account-grok-fixture-only").label(),
            Some("grok-fixture-only")
        );
        assert!(!text.contains("No saved accounts."));
        assert!(!text.contains("logged in"));
        assert!(!text.contains(secret));
        // Grok 已保存账户可选；选中后切换与删除才可用，不执行切换以保持夹具字节不变。
        assert_eq!(
            window.find("platform-account-grok-fixture-only").selected(),
            Some(false)
        );
        assert!(window.try_find("platform-account-switch").is_none());
        assert!(window.try_find("platform-account-delete").is_none());
        assert!(window.try_find("platform-account-rename").is_none());
        window.click("platform-account-grok-fixture-only", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("platform-account-grok-fixture-only").selected(),
            Some(true)
        );
        assert_eq!(
            window.find("platform-account-switch").focused(),
            Some(false)
        );
        assert_eq!(
            window.find("platform-account-delete").focused(),
            Some(false)
        );
        private_projection(window, secret, &["sonnet", "gpt-5", "opencode-model"]);
        window.click("nav-opencode", cx);
        window.click("tool-settings", cx);
    })
    .unwrap_or_else(|e| panic!("opencode: {e}"));
    loaded(cx, handle).await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let text = page_labels(window);
        assert!(window.find("page-opencode").visible());
        assert_eq!(
            window
                .try_find("platform-setting-model")
                .and_then(|node| node.value().map(str::to_owned)),
            Some("opencode-model".into()),
            "{}",
            safe_state(window)
        );
        assert!(
            window
                .find("platform-provider-status")
                .label()
                .is_some_and(|label| label.contains("fixture-provider"))
        );
        assert!(window.try_find("platform-common-form").is_some());
        assert!(window.try_find("tool-auth").is_none());
        // opencode.json 里的供应商条目单列为供应商目录，与运行设置分组并存。
        assert!(window.try_find("platform-group-runtime").is_some());
        assert_eq!(
            window.find("platform-group-provider-catalog").label(),
            Some("Provider catalog")
        );
        assert!(window.try_find("platform-show-layers").is_none());
        // 没有账户 tab 的平台，设置 tab 不为不支持的账户占位。
        assert!(window.try_find("platform-auth-status").is_none());
        assert!(!text.contains("Accounts are not supported. Login state is not reported."));
        assert!(!text.contains(secret));
        assert!(!text.contains("apiKey"));
        private_projection(window, secret, &["sonnet", "gpt-5", "grok-3"]);
        window.click("nav-antigravity", cx);
        window.click("tool-settings", cx);
    })
    .unwrap_or_else(|e| panic!("antigravity: {e}"));
    loaded(cx, handle).await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let text = page_labels(window);
        assert!(window.find("page-antigravity").visible());
        assert!(
            window
                .find("platform-file-status")
                .label()
                .is_some_and(|label| label.contains("Typed settings are not supported")),
            "{}",
            safe_state(window)
        );
        assert!(window.try_find("platform-auth-status").is_none());
        assert!(!text.contains("Accounts are not supported. Login state is not reported."));
        // Gemini 兼容文件只陈述路径，不冒称 Antigravity 客户端已读取。
        assert!(
            window
                .find("platform-group-runtime-scope")
                .label()
                .is_some_and(|label| label.contains("unverified"))
        );
        assert!(window.try_find("platform-group-provider-catalog").is_none());
        assert!(window.try_find("platform-save").is_none());
        assert!(window.try_find("platform-common-form").is_none());
        assert!(window.try_find("platform-setting-model").is_none());
        assert!(window.try_find("tool-auth").is_none());
        assert!(!text.contains(secret));
        assert!(!text.contains("theme"));
        assert!(!text.contains("dark"));
        assert!(!text.contains("Home insights"));
        assert!(!text.contains("Apply / refresh"));
        assert!(window.try_find("nav-settings").is_some());
        private_projection(
            window,
            secret,
            &["sonnet", "gpt-5", "grok-3", "opencode-model"],
        );
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("status: {e}"));
    owner.shutdown();
    for (path, original) in original_sources {
        assert!(
            std::fs::read(path).unwrap_or_else(|_| panic!("fixture source remains readable"))
                == original,
            "read-only platform navigation changed source bytes"
        );
    }
    assert!(
        !grok_auth.exists(),
        "observing a saved account must not create runtime credentials"
    );
}

#[gpui_kit::test]
async fn selected_profile_is_independent_from_running_profile_and_dirty_navigation(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    let source = ConfigSource::Fixture {
        profiles: root.path().join("profiles.toml"),
        registry: root.path().join("registry.toml"),
        delay: Duration::ZERO,
    };
    seed_catalog(&source, ccr_config::Platform::Claude, "A", true);
    let context =
        context(&source, ccr_config::Platform::Claude).unwrap_or_else(|_| panic!("context"));
    context
        .run(|| {
            let mut config = context.manager().load()?;
            let row = config.sections["A"].clone();
            config.sections.insert("B".into(), row.clone());
            let mut c = row;
            c.model = Some("fixture-model-c".into());
            c.enabled = Some(false);
            config.sections.insert("C".into(), c);
            context.manager().save(&config)
        })
        .unwrap_or_else(|_| panic!("catalog"));
    let revision = context
        .manager()
        .snapshot()
        .unwrap_or_else(|_| panic!("revision"))
        .version;
    let (handle, _) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds::new(
                    gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(0.)),
                    gpui_kit::size(gpui_kit::px(1440.), gpui_kit::px(1000.)),
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| cx.new(|cx| Shell::new(Services::new(owner.handle(), source), window, cx)),
        )
        .unwrap_or_else(|e| panic!("window: {e}"))
    });
    wait_for_environment(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-claude-code", cx);
        window.click("tool-profiles", cx);
    })
    .unwrap_or_else(|_| panic!("profiles"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("configuration:B").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| window.click("configuration:B", cx))
        .unwrap_or_else(|_| panic!("select"));
    assert_eq!(
        context
            .instance()
            .get_current_profile()
            .unwrap_or_else(|_| panic!("current"))
            .as_deref(),
        Some("A")
    );
    assert_eq!(
        context
            .manager()
            .snapshot()
            .unwrap_or_else(|_| panic!("revision"))
            .version,
        revision
    );
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window
            .try_find("profile-off")
            .is_some_and(|node| node.disabled() != Some(true))
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(
            window.find("configuration-apply:C").label(),
            Some("Enable and apply C")
        );
        window.click("configuration-apply:C", cx);
    })
    .unwrap_or_else(|_| panic!("apply C while previewing B"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window
            .try_find("configuration:C")
            .is_some_and(|node| node.label() == Some("C, Runtime config matches"))
            && context
                .instance()
                .get_current_profile()
                .ok()
                .flatten()
                .as_deref()
                == Some("C")
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(
            window.find("profile-result").label(),
            Some("C · Profile applied")
        );
        assert!(window.find("configuration:B").selected().unwrap_or(false));
        window.click("profile-off", cx);
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        assert_eq!(window.find("profile-confirm-cancel").focused(), Some(true));
        window.click("profile-confirm", cx);
    })
    .unwrap_or_else(|_| panic!("detach"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window
            .try_find("configuration-runtime-summary")
            .is_some_and(|node| {
                node.label()
                    .is_some_and(|s| s.contains("No current marker"))
            })
            && window
                .try_find("configuration-apply:B")
                .is_some_and(|n| n.disabled() != Some(true))
            && owner.handle().active_tasks() == 0
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        assert!(
            context
                .instance()
                .get_current_profile()
                .ok()
                .flatten()
                .is_none()
        );
        window.click("configuration-back", cx);
        assert_eq!(window.find("configuration:B").focused(), Some(true));
        window.press("tab", cx);
        assert_eq!(window.find("configuration-apply:B").focused(), Some(true));
        window.press("enter", cx);
    })
    .unwrap_or_else(|_| panic!("keyboard apply B"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window
            .try_find("configuration:B")
            .is_some_and(|row| row.label() == Some("B, Runtime config matches"))
    })
    .await;
    cx.update_window(handle, |_, window, cx| window.click("configuration:B", cx))
        .unwrap_or_else(|_| panic!("open B"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window
            .try_find("profile-edit")
            .is_some_and(|node| node.disabled() != Some(true))
            && owner.handle().active_tasks() == 0
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.click("profile-edit", cx);
    })
    .unwrap_or_else(|_| panic!("edit"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("profile-description").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.click("profile-description", cx);
        window.press("ctrl-a", cx);
        window.input("Unsaved isolated draft", cx);
        for _ in 0..64 {
            if window.find("tool-files").focused() == Some(true) {
                break;
            }
            window.press("shift-tab", cx);
        }
        assert_eq!(window.find("tool-files").focused(), Some(true));
        window.press("enter", cx);
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("profile-navigation-cancel").focused(),
            Some(true)
        );
        window.press("tab", cx);
        assert_eq!(
            window.find("profile-navigation-discard").focused(),
            Some(true)
        );
        window.press("shift-tab", cx);
        assert_eq!(
            window.find("profile-navigation-cancel").focused(),
            Some(true)
        );
        window.press("escape", cx);
        assert_eq!(window.find("tool-files").focused(), Some(true));
        assert_eq!(
            window.find("profile-description").value(),
            Some("Unsaved isolated draft")
        );
        window.click("environment-switcher", cx);
        window.click("environment-manage", cx);
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        window.click("profile-navigation-discard", cx);
        assert!(window.try_find("profile-description").is_none());
        assert!(window.try_find("settings-page-environment").is_some());
        window.remove_window();
    })
    .unwrap_or_else(|_| panic!("draft navigation"));
    owner.shutdown();
}

/// PRD 8.3「导航」：宽窗（>1600）tab 嵌入标题行、常规窗放到标题下一行；跨断点改布局时
/// 键盘焦点仍在同一个 tab 上，焦点所有者不因换行位置而重建。
#[gpui_kit::test]
fn platform_tab_focus_survives_crossing_the_wide_layout_breakpoint(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    let source = ConfigSource::Fixture {
        profiles: root.path().join("missing.toml"),
        registry: root.path().join("registry.toml"),
        delay: Duration::ZERO,
    };
    let size = |width: f32, height: f32| gpui_kit::size(gpui_kit::px(width), gpui_kit::px(height));
    let (handle, _) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds::new(
                    gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(0.)),
                    size(2000., 1080.),
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| cx.new(|cx| Shell::new(Services::new(owner.handle(), source), window, cx)),
        )
        .unwrap_or_else(|e| panic!("window: {e}"))
    });
    wait_for_environment(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-claude-code", cx);
        for _ in 0..128 {
            if window.find("tool-home").focused() == Some(true) {
                break;
            }
            window.press("tab", cx);
        }
        // 键盘切到“设置”，焦点随激活留在 tab 上。
        for _ in 0..3 {
            window.press("right", cx);
            window.simulate_next_frame(cx);
            window.render_frame(cx);
        }
        assert_eq!(window.find("tool-settings").focused(), Some(true));
        assert_eq!(
            window.find("platform-tab-heading").label(),
            Some("Settings")
        );
        same_row(window, "platform-tab-heading", "tool-settings");
    })
    .unwrap_or_else(|e| panic!("wide: {e}"));
    for (width, height, wide) in [
        (1280., 800., false),
        (2000., 1080., true),
        (960., 640., false),
    ] {
        cx.simulate_window_resize(handle, size(width, height));
        cx.update_window(handle, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.render_frame(cx);
            let heading = window.find("platform-tab-heading").bounds();
            let tab = window.find("tool-settings").bounds();
            if wide {
                same_row(window, "platform-tab-heading", "tool-settings");
            } else {
                assert!(
                    tab.top() >= heading.bottom(),
                    "{width}: tabs move below the heading: {heading:?} {tab:?}"
                );
            }
            assert_eq!(
                window.find("tool-settings").focused(),
                Some(true),
                "{width}: focus stays on the same tab across the layout change"
            );
            assert_eq!(window.find("tool-settings").checked(), Some(true));
            assert_eq!(
                window.find("platform-tab-heading").label(),
                Some("Settings")
            );
        })
        .unwrap_or_else(|e| panic!("resize {width}: {e}"));
    }
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap_or_else(|e| panic!("close: {e}"));
    owner.shutdown();
}

#[gpui_kit::test]
async fn usage_rankings_heatmap_and_records_share_scope_in_both_entries(cx: &mut TestAppContext) {
    use ccr_gpui::runtime::insights::InsightsPaths;
    use ccr_usage::fixtures::{
        SeedBucket, SeedEvent, create_projection_db, seed_bucket, seed_event, seed_run_log,
    };
    use chrono::{Days, Local};

    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|error| panic!("runtime: {error}"));
    let root = tempfile::tempdir().unwrap_or_else(|error| panic!("fixture: {error}"));
    let paths = create_projection_db(&root.path().join("llmusage"));
    let today = Local::now().date_naive();
    let first_heatmap_day = today - Days::new(365);
    let month_ago = today - Days::new(45);
    let conn = rusqlite::Connection::open(&paths.db_path)
        .unwrap_or_else(|error| panic!("fixture database: {error}"));
    for (key, source, date, count) in [
        ("a", "gemini", today, 11),
        ("b", "antigravity_ide", today, 2),
        ("c", "antigravity_app", today, 3),
        ("old", "gemini", month_ago, 9),
        ("other", "Unknown agent (retired)", today, 7),
    ] {
        seed_bucket(
            &conn,
            &SeedBucket {
                source: source.into(),
                hour_start: local_noon_bucket(date),
                model: if key == "other" {
                    "other-model"
                } else {
                    "scoped-model"
                }
                .into(),
                event_count: count,
                ..Default::default()
            },
        );
    }
    for index in 0..101 {
        seed_event(
            &conn,
            &SeedEvent {
                event_key: format!("alias-event-{index:03}"),
                source: ["gemini", "antigravity_ide", "antigravity_app"][index % 3].into(),
                model: "scoped-model".into(),
                event_at: local_noon_bucket(today),
                pricing_source: Some("fixture-prices".into()),
                ..Default::default()
            },
        );
    }
    seed_event(
        &conn,
        &SeedEvent {
            event_key: "unmapped-record".into(),
            source: "Unknown agent (retired)".into(),
            event_at: local_noon_bucket(today),
            ..Default::default()
        },
    );
    seed_run_log(&conn, "codex", "recent", "2026-11-01T20:00:00Z");
    drop(conn);

    let services = Services::new(
        owner.handle(),
        ConfigSource::Fixture {
            profiles: root.path().join("profiles.toml"),
            registry: root.path().join("config.toml"),
            delay: Duration::ZERO,
        },
    )
    .with_insights_paths(InsightsPaths {
        usage_root: paths.root_dir.clone(),
        archive_db: root.path().join("archive.db"),
        provider_home: root.path().join("home"),
    });
    let (handle, _) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds::new(
                    gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(0.)),
                    gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(800.)),
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| cx.new(|cx| Shell::new(services, window, cx)),
        )
        .unwrap_or_else(|error| panic!("window: {error}"))
    });
    wait_for_environment(cx, handle);
    cx.update_window(handle, |_, window, cx| window.click("nav-usage", cx))
        .unwrap_or_else(|error| panic!("open Usage: {error}"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("usage-rank:antigravity").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        assert!(
            window
                .find("usage-rank:antigravity")
                .value()
                .is_some_and(|value| value.contains("16"))
        );
        assert!(
            window
                .find("usage-rank:Unknown agent (retired)")
                .value()
                .is_some_and(|value| value.contains("7"))
        );
        window.click("usage-view-details", cx);
        window.render_frame(cx);

        let panel = window.find("usage-ranking-panel").bounds();
        let header = window.find("usage-table-header").bounds();
        let grid_range = window.find("usage-heat-range").bounds();
        assert!(
            header.size.height <= gpui_kit::px(48.),
            "column headers must fit within one row, got {:?}",
            header.size.height,
        );
        for id in [
            "insights-row:antigravity",
            "insights-row:Unknown agent (retired)",
        ] {
            let row = window.find(id);
            assert!(row.visible());
            assert!(row.bounds().top() >= header.bottom());
            assert!(
                row.bounds().bottom() <= panel.bottom(),
                "ranking row {id} paints outside its reading panel",
            );
        }
        let first_row_top = window.find("insights-row:antigravity").bounds().top();
        assert!(first_row_top - header.bottom() <= gpui_kit::px(12.));
        assert!(panel.bottom() < grid_range.top());
        window.click("usage-view-overview", cx);
        window.click("usage-source", cx);
        window.click("usage-source-antigravity", cx);
    })
    .unwrap_or_else(|error| panic!("choose source: {error}"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("usage-rank:scoped-model").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.click("usage-view-details", cx);
        window.render_frame(cx);
        assert_eq!(window.find("insights-section-Models").checked(), Some(true));
        let date = format!("usage-heat-{month_ago}");
        assert_eq!(
            window.find(date).value(),
            Some(format!("{month_ago} · 9 requests").as_str())
        );
        assert_eq!(
            window.find("usage-heat-legend").value(),
            Some("0 – 16 requests per day"),
        );
        window.click(format!("usage-heat-{first_heatmap_day}"), cx);
        window.press("end", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("usage-heat-selected").value(),
            Some(format!("{today} · 16 requests").as_str())
        );
        window.click("usage-view-records", cx);
    })
    .unwrap_or_else(|error| panic!("open details and records: {error}"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("insights-row:alias-event-100").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.click("insights-row:alias-event-100", cx);
        window.render_frame(cx);
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        assert_eq!(window.find("usage-return-to-table").focused(), Some(true));
        let detail = window.find("insights-exact-detail");
        assert_eq!(detail.role(), Some(gpui_kit::Role::Label));
        assert!(detail.value().is_some_and(|value| {
            value.contains("fixture-prices") && value.contains("Project · /repo/p1")
        }));
        assert_eq!(detail.label(), detail.value());
        window.press("escape", cx);
        window.render_frame(cx);
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        assert_eq!(window.find("insights-list-focus").focused(), Some(true));
        window.press("enter", cx);
        window.render_frame(cx);
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        assert!(window.find("insights-exact-detail").visible());
        window.click("usage-return-to-table", cx);
        window.click("insights-next", cx);
    })
    .unwrap_or_else(|error| panic!("inspect and page records: {error}"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("insights-row:alias-event-000").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        assert!(window.try_find("insights-next").is_none());
        window.click("usage-source", cx);
        window.click("usage-source-all", cx);
    })
    .unwrap_or_else(|error| panic!("clear source: {error}"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("insights-row:unmapped-record").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.click("usage-range-menu", cx);
        window.click("usage-range-all", cx);
    })
    .unwrap_or_else(|error| panic!("show all records: {error}"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("insights-row:unmapped-record").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        let expected_range = format!("All history · {month_ago} – {today} · Local");
        assert_eq!(
            window.find("usage-date-range").value(),
            Some(expected_range.as_str())
        );
        assert!(window.find("usage-last-sync").value().is_some_and(|value| {
            value.starts_with("Last successful sync (any source) · 2026-11-01")
        }));
        window.click("insights-refresh", cx);
    })
    .unwrap_or_else(|error| panic!("refresh records: {error}"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("insights-row:unmapped-record").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        assert!(window.try_find("usage-last-sync").is_some());
        window.click("nav-antigravity", cx);
        window.click("tool-platform-usage", cx);
    })
    .unwrap_or_else(|error| panic!("open Antigravity Usage: {error}"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("usage-rank:scoped-model").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        assert!(window.try_find("usage-source").is_none());
        assert!(window.try_find("usage-rank:other-model").is_none());
        window.click("usage-view-records", cx);
    })
    .unwrap_or_else(|error| panic!("open Antigravity records: {error}"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("insights-row:alias-event-100").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        assert!(window.try_find("insights-row:unmapped-record").is_none());
        window.click("usage-view-details", cx);
        window.click("insights-section-Providers", cx);
        assert!(window.try_find("usage-provider-unsupported").is_none());
        window.click("usage-filters", cx);
        window.click("insights-filter-2", cx);
        window.input("missing-provider", cx);
        window.click("usage-apply-filters", cx);
    })
    .unwrap_or_else(|error| panic!("apply nonmatching provider: {error}"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("usage-ranking-empty").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        assert!(window.try_find("usage-provider-unsupported").is_none());
        assert!(window.try_find("usage-heat-empty").is_some());
        window.click("usage-clear-filters", cx);
    })
    .unwrap_or_else(|error| panic!("provider supported but empty: {error}"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("insights-row:openai").is_some()
    })
    .await;
    let conn = rusqlite::Connection::open(&paths.db_path)
        .unwrap_or_else(|error| panic!("old schema fixture: {error}"));
    conn.execute(
        "UPDATE meta SET value = '13' WHERE key = 'schema_version'",
        [],
    )
    .unwrap_or_else(|error| panic!("select schema 13: {error}"));
    drop(conn);
    cx.update_window(handle, |_, window, cx| window.click("insights-refresh", cx))
        .unwrap_or_else(|error| panic!("refresh downgraded fixture: {error}"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("usage-provider-unsupported").is_some()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        assert!(window.try_find("usage-ranking-empty").is_none());
        window.click("usage-filters", cx);
        window.click("insights-filter-2", cx);
        window.input("missing-provider", cx);
        window.click("usage-apply-filters", cx);
        window.render_frame(cx);
        assert!(window.find("usage-provider-error").visible());
        window.remove_window();
    })
    .unwrap_or_else(|error| panic!("close: {error}"));
    owner.shutdown();
}

/// Ticket #263: scrolling Overview must re-render the page view without
/// re-rendering the cached sidebar sibling view; scrolling a
/// platform page must also keep the toolbar-mounted cached LensBar clean.
#[gpui_kit::test]
fn scrolling_overview_keeps_cached_chrome_views_from_rerendering(cx: &mut TestAppContext) {
    use ccr_gpui::runtime::insights::InsightsPaths;
    use ccr_usage::fixtures::{SeedBucket, create_projection_db, seed_bucket};
    use chrono::Datelike;
    use gpui_kit::{InputEvent, MouseMoveEvent, ScrollDelta, ScrollEvent, point, px};

    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    let paths = create_projection_db(&root.path().join("llmusage"));
    let today = chrono::Local::now().date_naive();
    let monday = today - chrono::Duration::days(i64::from(today.weekday().num_days_from_monday()));
    let oldest = monday - chrono::Duration::weeks(52);
    let conn = rusqlite::Connection::open(&paths.db_path).unwrap_or_else(|e| panic!("db: {e}"));
    // 填充多天与多来源记录，保证概览包含 KPI、平台对比、热力图与洞察行，高度超出 800px 视口。
    for offset in 0..14 {
        let day = today - chrono::Duration::days(offset);
        for (source, model, events) in [
            ("claude", "claude-sonnet-4-5", 12 + offset),
            ("codex", "gpt-5-codex", 8 + offset),
        ] {
            seed_bucket(
                &conn,
                &SeedBucket {
                    source: source.into(),
                    model: model.into(),
                    hour_start: local_noon_bucket(day),
                    event_count: events,
                    total_tokens: events * 1000,
                    cost_with_cache_usd: 0.25 * events as f64,
                    ..Default::default()
                },
            );
        }
    }
    seed_bucket(
        &conn,
        &SeedBucket {
            source: "claude".into(),
            model: "claude-sonnet-4-5".into(),
            hour_start: local_noon_bucket(oldest),
            ..Default::default()
        },
    );
    drop(conn);

    let services = Services::new(
        owner.handle(),
        ConfigSource::Fixture {
            profiles: root.path().join("profiles.toml"),
            registry: root.path().join("config.toml"),
            delay: Duration::ZERO,
        },
    )
    .with_insights_paths(InsightsPaths {
        usage_root: root.path().join("llmusage"),
        archive_db: root.path().join("missing-archive"),
        provider_home: root.path().join("home"),
    });
    let (handle, shell) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds::new(
                    point(px(0.), px(0.)),
                    gpui_kit::size(px(1280.), px(800.)),
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| cx.new(|cx| Shell::new(services, window, cx)),
        )
        .unwrap_or_else(|e| panic!("window: {e}"))
    });
    wait_for_environment(cx, handle);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        cx.run_until_parked();
        let ready = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.try_find("overview-heat-grid").is_some()
                    && window.try_find("overview-insights-row").is_some()
            })
            .unwrap_or_else(|e| panic!("overview ready: {e}"));
        if ready {
            break;
        }
        assert!(Instant::now() < deadline, "overview report timed out");
        cx.executor().advance_clock(Duration::from_millis(10));
        std::thread::yield_now();
    }

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let overview_center = window.find("overview-root").bounds().center();
        let heading_top_before = window.find("overview-heading").bounds().top();
        // 先把指针落到内容区并完成一次非强制刷新的常规 draw，建立稳定的 cached view 状态。
        window.dispatch_event(
            MouseMoveEvent {
                position: overview_center,
                pressed_button: None,
                modifiers: Default::default(),
            }
            .to_platform_input(),
            cx,
        );
        window.draw(cx).clear(cx);
        window.draw(cx).clear(cx);

        let before = shell.read(cx).chrome_render_counts(cx);
        assert!(before.sidebar > 0 && before.overview > 0);

        for _ in 0..5 {
            window.dispatch_event(
                ScrollEvent {
                    position: overview_center,
                    delta: ScrollDelta::Pixels(point(px(0.), px(-120.))),
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            // 模拟真实运行帧绘制（不调用 window.refresh()），验证缓存命中。
            window.draw(cx).clear(cx);
        }

        let after = shell.read(cx).chrome_render_counts(cx);
        assert!(
            after.overview > before.overview,
            "overview page did not re-render on scroll: before={before:?} after={after:?}"
        );
        assert_eq!(
            after.sidebar, before.sidebar,
            "cached sidebar re-rendered during overview scroll: before={before:?} after={after:?}"
        );

        // 确认滚轮事件确实推动了概览视口偏移，而非空滚。
        window.render_frame(cx);
        let heading_top_after = window.find("overview-heading").bounds().top();
        assert!(
            heading_top_after < heading_top_before,
            "overview heading did not scroll upward: before={heading_top_before:?} after={heading_top_after:?}"
        );

        // 进一步验证工具栏挂载的平台 LensBar 在页面滚动时同样命中 cached view。
        window.click("nav-claude-code", cx);
        window.click("tool-platform-usage", cx);
    })
    .unwrap_or_else(|e| panic!("overview scroll isolation: {e}"));

    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        cx.run_until_parked();
        let ready = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.try_find("platform-context-navigation").is_some()
                    && window.try_find("usage-toolbar").is_some()
                    && window.try_find("usage-rank:claude-sonnet-4-5").is_some()
            })
            .unwrap_or_else(|e| panic!("platform usage ready: {e}"));
        if ready {
            break;
        }
        assert!(Instant::now() < deadline, "platform usage timed out");
        cx.executor().advance_clock(Duration::from_millis(10));
        std::thread::yield_now();
    }

    cx.update_window(handle, |_, window, cx| {
        // 先完成测量与缓存预热（两帧常规 draw：第 1 帧写缓存，第 2 帧确认稳定）。
        window.render_frame(cx);
        let toolbar_bounds = window.find("usage-toolbar").bounds();
        let toolbar_top_before = toolbar_bounds.top();
        let scroll_point = point(
            toolbar_bounds.center().x,
            toolbar_bounds.bottom() + px(120.),
        );
        window.dispatch_event(
            MouseMoveEvent {
                position: scroll_point,
                pressed_button: None,
                modifiers: Default::default(),
            }
            .to_platform_input(),
            cx,
        );
        window.draw(cx).clear(cx);
        window.draw(cx).clear(cx);

        let before = shell.read(cx).chrome_render_counts(cx);
        for _ in 0..3 {
            window.dispatch_event(
                ScrollEvent {
                    position: scroll_point,
                    delta: ScrollDelta::Pixels(point(px(0.), px(-120.))),
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            window.draw(cx).clear(cx);
        }
        let after = shell.read(cx).chrome_render_counts(cx);
        assert_eq!(
            after.sidebar, before.sidebar,
            "sidebar re-rendered on platform page scroll: before={before:?} after={after:?}"
        );
        assert_eq!(
            after.lens_bar, before.lens_bar,
            "cached toolbar LensBar re-rendered on platform page scroll: before={before:?} after={after:?}"
        );
        window.render_frame(cx);
        let toolbar_top_after = window.find("usage-toolbar").bounds().top();
        assert!(
            toolbar_top_after < toolbar_top_before,
            "platform usage page did not scroll upward: before={toolbar_top_before:?} after={toolbar_top_after:?}"
        );
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("platform toolbar scroll isolation: {e}"));
    owner.shutdown();
}

/// Ticket #263: destination, lens, environment/status, language, and theme
/// changes must invalidate and immediately synchronize the cached chrome views.
#[gpui_kit::test]
fn chrome_views_sync_after_destination_lens_environment_language_and_theme_changes(
    cx: &mut TestAppContext,
) {
    use gpui_kit::{point, px};

    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    let (handle, shell) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds::new(
                    point(px(0.), px(0.)),
                    gpui_kit::size(px(1280.), px(800.)),
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| {
                cx.new(|cx| {
                    Shell::new(
                        Services::new(
                            owner.handle(),
                            ConfigSource::Fixture {
                                profiles: root.path().join("profiles.toml"),
                                registry: root.path().join("config.toml"),
                                delay: Duration::ZERO,
                            },
                        ),
                        window,
                        cx,
                    )
                })
            },
        )
        .unwrap_or_else(|e| panic!("window: {e}"))
    });

    // 启动初期环境尚未加载完成时侧栏底部应呈现加载文案，加载完成后重渲染并同步为 Local · Ready。
    let initial_count = cx
        .update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            shell.read(cx).chrome_render_counts(cx).sidebar
        })
        .unwrap_or_else(|e| panic!("initial status: {e}"));
    wait_for_environment(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        use gpui_kit::{
            InputEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ScrollDelta,
            ScrollEvent,
        };

        // 不调用 window.refresh() 的真实指针点击：只有外壳显式 notify_chrome 时，cached chrome 视图计数才会增长。
        let click_no_refresh =
            |window: &mut gpui_kit::Window, id: &'static str, cx: &mut gpui_kit::App| {
                let center = window.find(id).bounds().center();
                window.dispatch_event(
                    MouseMoveEvent {
                        position: center,
                        pressed_button: None,
                        modifiers: Default::default(),
                    }
                    .to_platform_input(),
                    cx,
                );
                window.dispatch_event(
                    MouseDownEvent {
                        button: MouseButton::Left,
                        position: center,
                        modifiers: Default::default(),
                        click_count: 1,
                        first_mouse: false,
                    }
                    .to_platform_input(),
                    cx,
                );
                window.dispatch_event(
                    MouseUpEvent {
                        button: MouseButton::Left,
                        position: center,
                        modifiers: Default::default(),
                        click_count: 1,
                    }
                    .to_platform_input(),
                    cx,
                );
                window.draw(cx).clear(cx);
                window.draw(cx).clear(cx);
            };

        let after_env = shell.read(cx).chrome_render_counts(cx);
        assert!(after_env.sidebar > initial_count);
        assert_eq!(
            window.find("environment-current-name").label(),
            Some("Local")
        );
        assert_eq!(
            window.find("environment-current-state").label(),
            Some("Ready")
        );
        assert!(
            window
                .find("shell-status")
                .label()
                .is_some_and(|label| label.contains("Local · Ready"))
        );

        // 先做一次常规无刷新绘制，确保所有 chrome cached view 都处于命中状态。
        window.draw(cx).clear(cx);
        window.draw(cx).clear(cx);

        // 1) 切换目的地：无 window.refresh() 下侧栏主动失效并同步选中态。
        let before_dest = shell.read(cx).chrome_render_counts(cx);
        click_no_refresh(window, "nav-mcp-manager", cx);
        let after_dest = shell.read(cx).chrome_render_counts(cx);
        assert!(
            after_dest.sidebar > before_dest.sidebar,
            "sidebar cache must invalidate on destination switch without window.refresh()"
        );
        assert_eq!(window.find("nav-mcp-manager").checked(), Some(true));
        assert_eq!(window.find("nav-dashboard").checked(), Some(false));

        // 2) 切换 lens（嵌入式 + 平台工具栏）：无 window.refresh() 下 LensBar 主动失效并同步。
        let before_lens = shell.read(cx).chrome_render_counts(cx);
        click_no_refresh(window, "tool-converter", cx);
        assert_eq!(window.find("tool-converter").checked(), Some(true));
        assert_eq!(window.find("tool-mcp").checked(), Some(false));
        click_no_refresh(window, "nav-claude-code", cx);
        let before_platform_lens = shell.read(cx).chrome_render_counts(cx);
        click_no_refresh(window, "tool-profiles", cx);
        let after_lens = shell.read(cx).chrome_render_counts(cx);
        assert!(
            after_lens.lens_bar > before_platform_lens.lens_bar
                && after_lens.lens_bar > before_lens.lens_bar,
            "cached LensBar must invalidate on lens switch without window.refresh()"
        );
        assert_eq!(window.find("nav-claude-code").checked(), Some(true));
        assert_eq!(window.find("tool-profiles").checked(), Some(true));
        assert_eq!(
            window.find("platform-tab-heading").label(),
            Some("Profiles")
        );

        // 3) 切换执行环境菜单：无 window.refresh() 下打开与关闭菜单都刷新侧栏缓存。
        let before_menu = shell.read(cx).chrome_render_counts(cx);
        click_no_refresh(window, "environment-switcher", cx);
        let after_menu_open = shell.read(cx).chrome_render_counts(cx);
        assert!(
            after_menu_open.sidebar > before_menu.sidebar,
            "sidebar cache must invalidate when opening environment menu without window.refresh()"
        );
        assert!(window.try_find("environment-menu").is_some());
        click_no_refresh(window, "environment-local", cx);
        let after_menu = shell.read(cx).chrome_render_counts(cx);
        assert!(
            after_menu.sidebar > after_menu_open.sidebar,
            "sidebar cache must invalidate when closing environment menu without window.refresh()"
        );
        assert!(window.try_find("environment-menu").is_none());

        // 4) 切换主题与语言：无 window.refresh() 下侧栏缓存主动失效并同步全部文案。
        click_no_refresh(window, "nav-settings", cx);
        assert_eq!(window.find("nav-settings").checked(), Some(true));
        assert_eq!(
            window.find("nav-settings-summary").label(),
            Some("Light · English")
        );

        click_no_refresh(window, "settings-theme-select", cx);
        let before_theme = shell.read(cx).chrome_render_counts(cx);
        click_no_refresh(window, "theme-dark", cx);
        let after_theme = shell.read(cx).chrome_render_counts(cx);
        assert!(
            after_theme.sidebar > before_theme.sidebar,
            "sidebar cache must invalidate on theme switch without window.refresh()"
        );
        assert_eq!(
            window.find("nav-settings-summary").label(),
            Some("Dark · English")
        );

        let settings_center = window.find("settings-body").bounds().center();
        window.dispatch_event(
            ScrollEvent {
                position: settings_center,
                delta: ScrollDelta::Pixels(point(px(0.), px(-10000.))),
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
        window.draw(cx).clear(cx);
        click_no_refresh(window, "settings-language-select", cx);
        let before_lang = shell.read(cx).chrome_render_counts(cx);
        click_no_refresh(window, "language-zh", cx);
        let after_lang = shell.read(cx).chrome_render_counts(cx);
        assert!(
            after_lang.sidebar > before_lang.sidebar,
            "sidebar cache must invalidate on language switch without window.refresh()"
        );
        assert_eq!(
            window.find("nav-settings-summary").label(),
            Some("深色 · 中文")
        );
        assert_eq!(window.find("nav-dashboard").label(), Some("运行概览"));
        assert_eq!(
            window.find("environment-current-name").label(),
            Some("本地")
        );
        assert_eq!(
            window.find("environment-current-state").label(),
            Some("就绪")
        );
        assert!(
            window
                .find("shell-status")
                .label()
                .is_some_and(|label| label.contains("本地 · 就绪"))
        );

        click_no_refresh(window, "settings-language-select", cx);
        click_no_refresh(window, "language-en", cx);
        let settings_center = window.find("settings-body").bounds().center();
        window.dispatch_event(
            ScrollEvent {
                position: settings_center,
                delta: ScrollDelta::Pixels(point(px(0.), px(10000.))),
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
        window.draw(cx).clear(cx);
        click_no_refresh(window, "settings-theme-select", cx);
        click_no_refresh(window, "theme-light", cx);
        assert_eq!(
            window.find("nav-settings-summary").label(),
            Some("Light · English")
        );
        assert_eq!(window.find("nav-dashboard").label(), Some("Overview"));
        assert_eq!(
            window.find("environment-current-name").label(),
            Some("Local")
        );
        assert_eq!(
            window.find("environment-current-state").label(),
            Some("Ready")
        );
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("chrome state sync: {e}"));
    owner.shutdown();
}

#[gpui_kit::test]
fn sidebar_group_headings_align_with_icon_column_and_space_groups_without_hairline(
    cx: &mut TestAppContext,
) {
    use gpui_kit::{Bounds, ScrollDelta, point, px, size};

    // 标题 id、英文、中文、上一组末行、本组首行。
    const GROUPS: [(&str, &str, &str, &str, &str); 3] = [
        (
            "nav-group-activity",
            "Activity",
            "活动",
            "nav-dashboard",
            "nav-usage",
        ),
        (
            "nav-group-platforms",
            "Platforms",
            "平台",
            "nav-agent-sessions",
            "nav-claude-code",
        ),
        (
            "nav-group-management",
            "Management",
            "管理",
            "nav-opencode",
            "nav-mcp-manager",
        ),
    ];
    const HIERARCHY: [&str; 15] = [
        "nav-dashboard",
        "nav-group-activity",
        "nav-usage",
        "nav-agent-sessions",
        "nav-group-platforms",
        "nav-claude-code",
        "nav-codex",
        "nav-grok",
        "nav-antigravity",
        "nav-opencode",
        "nav-group-management",
        "nav-mcp-manager",
        "nav-commands",
        "nav-checkin",
        "nav-sync",
    ];

    fn assert_group_layout(
        window: &gpui_kit::Window,
        cx: &gpui_kit::App,
        viewport_tag: &str,
        mode: ThemeMode,
    ) {
        let scale = window.scale_factor();
        let nav_bounds = window.find("shell-navigation").bounds().scale(scale);
        let quads = window.painted_quads();

        // 所有分组与路由严格保持既有层次顺序。
        let positions: Vec<_> = HIERARCHY
            .iter()
            .map(|id| (*id, window.find(*id).bounds()))
            .collect();
        for pair in positions.windows(2) {
            let (prev_id, prev_bounds) = pair[0];
            let (next_id, next_bounds) = pair[1];
            assert!(
                prev_bounds.bottom() < next_bounds.top(),
                "{viewport_tag} {mode:?}: hierarchy broken between {prev_id} ({prev_bounds:?}) and {next_id} ({next_bounds:?})"
            );
            // 组内相邻目的地行距 4px，行高 32px。
            if !prev_id.starts_with("nav-group-") && !next_id.starts_with("nav-group-") {
                let gap = f32::from(next_bounds.top()) - f32::from(prev_bounds.bottom());
                assert!(
                    (gap - 4.0).abs() <= 0.5,
                    "{viewport_tag} {mode:?}: row gap {prev_id} -> {next_id} expected 4px, got {gap:.2}px"
                );
            }
        }
        for (id, bounds) in &positions {
            if !id.starts_with("nav-group-") {
                assert_eq!(
                    bounds.size.height,
                    px(32.),
                    "{viewport_tag} {mode:?}: {id} row height"
                );
            }
        }

        // 每个分组标题：无右侧 hairline、与导航图标列左对齐、组前 24px、标题到首行 4px。
        for (heading_id, english, chinese, prev_id, first_id) in GROUPS {
            let label = match cx.global::<ccr_gpui::locales::Language>() {
                ccr_gpui::locales::Language::English => english,
                ccr_gpui::locales::Language::Chinese => chinese,
            };
            let heading_node = window.find(heading_id);
            assert_eq!(
                heading_node.label(),
                Some(label),
                "{viewport_tag} {mode:?}: {heading_id} label changed"
            );
            let heading = heading_node.bounds();
            let prev_row = window.find(prev_id).bounds();
            let first_row = window.find(first_id).bounds();
            let prev_icon = window.find(format!("{prev_id}-content")).bounds();
            let first_icon = window.find(format!("{first_id}-content")).bounds();

            let icon_inset = f32::from(first_icon.left()) - f32::from(first_row.left());
            assert!(
                (icon_inset - 10.0).abs() <= 0.5,
                "{viewport_tag} {mode:?}: {first_id} icon column inset expected 10px, got {icon_inset:.2}px"
            );
            let left_delta = (f32::from(heading.left()) - f32::from(first_icon.left())).abs();
            assert!(
                left_delta <= 0.5,
                "{viewport_tag} {mode:?}: {heading_id} left {:.2} misaligned with {first_id} icon column {:.2} (delta {left_delta:.2}px)",
                f32::from(heading.left()),
                f32::from(first_icon.left())
            );
            let prev_left_delta = (f32::from(heading.left()) - f32::from(prev_icon.left())).abs();
            assert!(
                prev_left_delta <= 0.5,
                "{viewport_tag} {mode:?}: {heading_id} left {:.2} misaligned with {prev_id} icon column {:.2}",
                f32::from(heading.left()),
                f32::from(prev_icon.left())
            );

            let top_gap = f32::from(heading.top()) - f32::from(prev_row.bottom());
            assert!(
                (top_gap - 24.0).abs() <= 0.5,
                "{viewport_tag} {mode:?}: {heading_id} top gap expected 24px, got {top_gap:.2}px (prev bottom {:.2}, heading top {:.2})",
                f32::from(prev_row.bottom()),
                f32::from(heading.top())
            );
            let bottom_gap = f32::from(first_row.top()) - f32::from(heading.bottom());
            assert!(
                (bottom_gap - 4.0).abs() <= 0.5,
                "{viewport_tag} {mode:?}: {heading_id} bottom gap expected 4px, got {bottom_gap:.2}px (heading bottom {:.2}, first top {:.2})",
                f32::from(heading.bottom()),
                f32::from(first_row.top())
            );

            // 分组标题带内不得出现装饰性水平 hairline quad。
            let band_top = f32::from(prev_row.bottom()) * scale;
            let band_bottom = f32::from(first_row.top()) * scale;
            let has_hairline = quads.iter().any(|quad| {
                let b = quad.bounds;
                let h = b.size.height.as_f32();
                let w = b.size.width.as_f32();
                b.left() >= nav_bounds.left()
                    && b.right() <= nav_bounds.right()
                    && w > 4. * scale
                    && h > 0.
                    && h <= 2.5 * scale
                    && b.bottom().as_f32() > band_top
                    && b.top().as_f32() < band_bottom
            });
            assert!(
                !has_hairline,
                "{viewport_tag} {mode:?}: {heading_id} still paints a decorative hairline quad"
            );
        }

        // Settings 上方保留分隔 hairline；版本号与品牌名称同一行，不再占用侧栏底部。
        let routes = window.find("shell-nav-routes").bounds();
        let dock = window.find("shell-settings-dock").bounds();
        let settings = window.find("nav-settings").bounds();
        let version = window.find("shell-version").bounds();
        let environment = window.find("shell-environment").bounds();
        let sidebar = window.find("shell-sidebar").bounds();

        assert!(
            routes.bottom() <= dock.top() + px(0.5),
            "{viewport_tag} {mode:?}: routes overlap settings dock: {routes:?} {dock:?}"
        );
        let brand = window.find("shell-brand-name").bounds();
        let context = window.find("shell-brand-context");
        assert!(
            version.left() >= brand.right()
                && version.right() <= sidebar.right()
                && version.top() < brand.bottom()
                && version.bottom() > brand.top(),
            "{viewport_tag} {mode:?}: version is not beside the brand name: {version:?} {brand:?}"
        );
        assert!(
            version.bottom() <= context.bounds().top() + px(0.5)
                && context.bounds().bottom() <= routes.top(),
            "{viewport_tag} {mode:?}: brand block overlaps: {version:?} {context:?} {routes:?}"
        );
        assert_eq!(
            context.label(),
            Some(match cx.global::<ccr_gpui::locales::Language>() {
                ccr_gpui::locales::Language::English => "Demo data",
                ccr_gpui::locales::Language::Chinese => "演示数据",
            }),
            "{viewport_tag} {mode:?}: demo data marker lost"
        );
        // 执行环境贴住侧栏底部内边距，设置紧挨在它上方。
        let below = f32::from(sidebar.bottom()) - f32::from(environment.bottom());
        assert!(
            (below - 12.0).abs() <= 0.5,
            "{viewport_tag} {mode:?}: environment is not pinned to the bottom: {below:.2}px"
        );
        let between = f32::from(environment.top()) - f32::from(settings.bottom());
        assert!(
            (between - 4.0).abs() <= 0.5,
            "{viewport_tag} {mode:?}: settings and environment gap: {between:.2}px"
        );
        assert_eq!(
            window.find("shell-version").label(),
            Some(concat!("CCR ", env!("CARGO_PKG_VERSION"))),
            "{viewport_tag} {mode:?}: version lost its accessible name"
        );
        let dock_scaled = dock.scale(scale);
        let border = Theme::global(cx).sidebar_border;
        let has_settings_hairline = quads.iter().any(|quad| {
            quad.bounds == dock_scaled
                && ((quad.border_widths.top.as_f32() >= 0.5 * scale && quad.border_color == border)
                    // gpui-pre 0.3.15 把实色直角边框拆成以边框色填充、按边带遮罩的整框 quad。
                    || (quad.background == gpui_kit::Background::from(border)
                        && quad.content_mask.bounds.top() == dock_scaled.top()
                        && quad.content_mask.bounds.size.height.as_f32() >= 0.5 * scale
                        && quad.content_mask.bounds.size.height.as_f32() <= 2.5 * scale))
        });
        assert!(
            has_settings_hairline,
            "{viewport_tag} {mode:?}: Settings dock lost its top hairline"
        );
    }

    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));

    for (viewport_tag, width, height) in [("1280x800", 1280., 800.), ("960x640", 960., 640.)] {
        let (handle, _) = cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(gpui_kit::WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(width), px(height)),
                    ))),
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    cx.new(|cx| {
                        Shell::new(
                            Services::new(
                                owner.handle(),
                                ConfigSource::Fixture {
                                    profiles: root.path().join("profiles.toml"),
                                    registry: root.path().join("config.toml"),
                                    delay: Duration::ZERO,
                                },
                            ),
                            window,
                            cx,
                        )
                    })
                },
            )
            .unwrap_or_else(|e| panic!("window {viewport_tag}: {e}"))
        });
        wait_for_environment(cx, handle);
        cx.update_window(handle, |_, window, cx| {
            for preference in [
                ccr_gpui::theme::Preference::Light,
                ccr_gpui::theme::Preference::Dark,
            ] {
                ccr_gpui::theme::apply(preference, window, cx);
                window.render_frame(cx);
                let mode = Theme::global(cx).mode;
                assert_group_layout(window, cx, viewport_tag, mode);
            }
            cx.set_global(ccr_gpui::locales::Language::Chinese);
            cx.refresh_windows();
            window.render_frame(cx);
            assert_group_layout(window, cx, viewport_tag, Theme::global(cx).mode);
            cx.set_global(ccr_gpui::locales::Language::English);
            cx.refresh_windows();
            window.render_frame(cx);

            if viewport_tag == "960x640" {
                ccr_gpui::theme::apply(ccr_gpui::theme::Preference::Light, window, cx);
                window.render_frame(cx);
                let routes = window.find("shell-nav-routes").bounds();
                let settings_before = window.find("nav-settings").bounds();
                let version_before = window.find("shell-version").bounds();
                let sync_before = window.find("nav-sync").bounds();

                window.scroll(
                    "nav-dashboard",
                    ScrollDelta::Pixels(point(px(0.), px(-400.))),
                    cx,
                );
                window.simulate_next_frame(cx);
                window.render_frame(cx);

                let sync_after = window.find("nav-sync").bounds();
                let management_after = window.find("nav-group-management").bounds();
                assert!(
                    sync_after.top() < sync_before.top(),
                    "960x640 sidebar routes did not scroll vertically: before={sync_before:?} after={sync_after:?}"
                );
                assert!(
                    management_after.top() >= routes.top() - px(0.5)
                        && sync_after.bottom() <= routes.bottom() + px(0.5),
                    "960x640 scrolled Management group outside routes viewport: routes={routes:?} management={management_after:?} sync={sync_after:?}"
                );
                assert_eq!(
                    window.find("nav-settings").bounds(),
                    settings_before,
                    "960x640 scrolling routes moved pinned Settings dock"
                );
                assert_eq!(
                    window.find("shell-version").bounds(),
                    version_before,
                    "960x640 scrolling routes moved pinned version line"
                );
                assert_group_layout(window, cx, "960x640-scrolled", Theme::global(cx).mode);
            }

            window.remove_window();
        })
        .unwrap_or_else(|e| panic!("sidebar group headings {viewport_tag}: {e}"));
    }
    owner.shutdown();
}

/// 侧栏显示顺序，也是上下键的移动顺序；设置固定在底部。
const SIDEBAR_ORDER: [&str; 13] = [
    "nav-dashboard",
    "nav-usage",
    "nav-agent-sessions",
    "nav-claude-code",
    "nav-codex",
    "nav-grok",
    "nav-antigravity",
    "nav-opencode",
    "nav-mcp-manager",
    "nav-commands",
    "nav-checkin",
    "nav-sync",
    "nav-settings",
];

/// 控件是否完整落在自己的可视区内：设置入口对照侧栏，其余对照中间滚动区。
fn fully_shown(window: &gpui_kit::Window, id: &'static str) -> bool {
    let viewport = window
        .find(if id == "nav-settings" {
            "shell-navigation"
        } else {
            "shell-nav-routes"
        })
        .bounds();
    let row = window.find(id).bounds();
    let slack = gpui_kit::px(0.5);
    row.top() >= viewport.top() - slack && row.bottom() <= viewport.bottom() + slack
}

#[gpui_kit::test]
fn sidebar_keeps_settings_visible_and_reveals_keyboard_focus_at_every_size(
    cx: &mut TestAppContext,
) {
    use gpui_kit::{Bounds, ScrollDelta, point, px, size};

    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    cx.update(gpui_kit::init);
    // 宽、高、界面字号、中间区域是否需要滚动。
    for (width, height, ui_size, scrolls) in [
        (1280., 800., 14, false),
        (960., 640., 14, true),
        (1280., 800., 20, true),
        (960., 640., 20, true),
    ] {
        let tag = format!("{width}x{height}@{ui_size}");
        let (handle, _) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(gpui_kit::WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(width), px(height)),
                    ))),
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    cx.new(|cx| {
                        Shell::new(
                            Services::new(
                                owner.handle(),
                                ConfigSource::Fixture {
                                    profiles: root.path().join("profiles.toml"),
                                    registry: root.path().join("config.toml"),
                                    delay: Duration::ZERO,
                                },
                            ),
                            window,
                            cx,
                        )
                    })
                },
            )
            .unwrap_or_else(|e| panic!("window {tag}: {e}"))
        });
        wait_for_environment(cx, handle);
        cx.update_window(handle, |_, window, cx| {
            ccr_gpui::theme::apply_typography(
                &ccr_gpui::runtime::preferences::TypographyPreferences {
                    ui_size,
                    ..Default::default()
                },
                cx,
            );
            cx.refresh_windows();
            window.render_frame(cx);

            let hidden = SIDEBAR_ORDER
                .into_iter()
                .filter(|id| !fully_shown(window, id))
                .collect::<Vec<_>>();
            assert_eq!(!hidden.is_empty(), scrolls, "{tag}: hidden {hidden:?}");

            // 设置入口始终完整可见，摘要在两行高度内不裁切。
            let settings = window.find("nav-settings").bounds();
            let summary = window.find("nav-settings-summary").bounds();
            assert!(fully_shown(window, "nav-settings"), "{tag}: {settings:?}");
            assert!(settings.bottom() <= px(height), "{tag}: {settings:?}");
            assert!(
                summary.top() >= settings.top()
                    && summary.bottom() <= settings.bottom()
                    && summary.right() <= settings.right(),
                "{tag}: summary clipped {summary:?} in {settings:?}"
            );
            // 系统无障碍接口给纯文字取名时读 value：带产品名，不只是一串数字。
            assert_eq!(
                window.find("shell-version").value(),
                Some(concat!("CCR ", env!("CARGO_PKG_VERSION")))
            );
            // 品牌区随字号放大后，版本号仍在侧栏内，也不压住滚动区。
            let version = window.find("shell-version").bounds();
            let context = window.find("shell-brand-context").bounds();
            assert!(
                version.right() <= window.find("shell-sidebar").bounds().right()
                    && context.bottom() <= window.find("shell-nav-routes").bounds().top(),
                "{tag}: brand block {version:?} {context:?}"
            );

            // 从首行开始，沿显示顺序往下再往上，每一站都完整可见。
            window.click("nav-dashboard", cx);
            window.render_frame(cx);
            for (step, id) in SIDEBAR_ORDER.into_iter().enumerate() {
                if step > 0 {
                    window.press("down", cx);
                    window.render_frame(cx);
                }
                assert_eq!(window.find(id).focused(), Some(true), "{tag}: down to {id}");
                assert!(fully_shown(window, id), "{tag}: {id} hidden after down");
            }
            for id in SIDEBAR_ORDER.into_iter().rev().skip(1) {
                window.press("up", cx);
                window.render_frame(cx);
                assert_eq!(window.find(id).focused(), Some(true), "{tag}: up to {id}");
                assert!(fully_shown(window, id), "{tag}: {id} hidden after up");
            }
            assert_eq!(
                window.find("nav-settings").bounds(),
                settings,
                "{tag}: scrolling moved the settings entry"
            );

            if scrolls {
                // 滚轮仍可自由滚动：焦点没变时不会被拉回去；再按键才滚回焦点处。
                window.scroll(
                    "shell-nav-routes",
                    ScrollDelta::Pixels(point(px(0.), px(-2000.))),
                    cx,
                );
                window.render_frame(cx);
                cx.refresh_windows();
                window.render_frame(cx);
                assert!(!fully_shown(window, "nav-dashboard"), "{tag}: wheel pinned");
                assert!(
                    fully_shown(window, "nav-sync"),
                    "{tag}: wheel did not reach the end"
                );
                window.press("tab", cx);
                window.render_frame(cx);
                assert_eq!(window.find("nav-usage").focused(), Some(true), "{tag}: tab");
                assert!(
                    fully_shown(window, "nav-usage"),
                    "{tag}: tab left focus hidden"
                );

                // F6 绕一圈回到侧栏首行时，同样滚回可见。
                window.scroll(
                    "shell-nav-routes",
                    ScrollDelta::Pixels(point(px(0.), px(-2000.))),
                    cx,
                );
                for _ in 0..3 {
                    window.press("f6", cx);
                    window.render_frame(cx);
                }
                assert_eq!(
                    window.find("nav-dashboard").focused(),
                    Some(true),
                    "{tag}: f6"
                );
                assert!(
                    fully_shown(window, "nav-dashboard"),
                    "{tag}: f6 left focus hidden"
                );

                // 鼠标点击半露的行只激活它，不在按下时把行从指针下移走。
                window.scroll(
                    "shell-nav-routes",
                    ScrollDelta::Pixels(point(px(0.), px(-16.))),
                    cx,
                );
                window.render_frame(cx);
                window.click("nav-usage", cx);
                window.render_frame(cx);
                let before = window.find("nav-dashboard").bounds();
                assert!(!fully_shown(window, "nav-dashboard"), "{tag}: not clipped");
                window.click("nav-dashboard", cx);
                window.render_frame(cx);
                assert_eq!(window.find("nav-dashboard").checked(), Some(true), "{tag}");
                assert_eq!(
                    window.find("nav-dashboard").bounds(),
                    before,
                    "{tag}: click scrolled"
                );
            }
            window.remove_window();
        })
        .unwrap_or_else(|e| panic!("sidebar geometry {tag}: {e}"));
    }
    owner.shutdown();
}

#[gpui_kit::test]
fn rtl_system_locale_does_not_mirror_the_shell(cx: &mut TestAppContext) {
    use gpui_kit::base::LayoutDirection;
    cx.executor().allow_parking();
    // kit 0.10 起 init 按系统首选语言推导方向；阿拉伯语环境会得到 RTL。
    assert_eq!(LayoutDirection::from_locale("ar-EG"), LayoutDirection::Rtl);
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    let (handle, _) = cx.update(|cx| {
        // 模拟 RTL 系统语言下 Base 已推导出的全局方向，再走应用自己的初始化。
        LayoutDirection::Rtl.set_global(cx);
        ccr_gpui::init_ui(cx);
        assert_eq!(LayoutDirection::global(cx), LayoutDirection::Ltr);
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| {
                Shell::new(
                    Services::new(
                        owner.handle(),
                        ConfigSource::Fixture {
                            profiles: root.path().join("profiles.toml"),
                            registry: root.path().join("config.toml"),
                            delay: Duration::ZERO,
                        },
                    ),
                    window,
                    cx,
                )
            })
        })
        .unwrap_or_else(|e| panic!("window: {e}"))
    });
    wait_for_environment(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(LayoutDirection::global(cx), LayoutDirection::Ltr);
        let navigation = window.find("shell-navigation").bounds();
        let main = window.find("overview-root").bounds();
        assert!(
            navigation.right() <= main.left(),
            "sidebar stays on the left: navigation {navigation:?}, main {main:?}"
        );
    })
    .unwrap_or_else(|e| panic!("layout: {e}"));
}

/// gpui-pre 0.3.15 把圆角 quad 拆成去圆角的遮罩内部与四条保留原圆角的边带；
/// 取匹配片段中圆角最大的一块，代表元素实际绘制的形状。
fn shaped_quad(
    quads: &[gpui_kit::Quad],
    matches: impl Fn(&gpui_kit::Quad) -> bool,
) -> Option<&gpui_kit::Quad> {
    let radius = |quad: &gpui_kit::Quad| {
        let corners = &quad.corner_radii;
        corners.top_left.as_f32()
            + corners.top_right.as_f32()
            + corners.bottom_left.as_f32()
            + corners.bottom_right.as_f32()
    };
    quads
        .iter()
        .filter(|quad| matches(quad))
        .max_by(|a, b| radius(a).total_cmp(&radius(b)))
}

#[gpui_kit::test]
fn material_plan_drives_the_root_fill_and_keeps_kit_tokens_in_sync(cx: &mut TestAppContext) {
    use ccr_gpui::material::{MaterialPlan, MaterialRequest, PlatformKind, SystemConditions};
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    cx.update(ccr_gpui::init_ui);
    // 外壳载入偏好时会按当前系统条件重新解析，因此固定系统条件而不是直接安装决定。
    for (plan, transparency_effects) in [(MaterialPlan::Opaque, false), (MaterialPlan::Mica, true)]
    {
        let (handle, _) = cx.update(|cx| {
            ccr_gpui::material::use_fixed_system(
                SystemConditions {
                    platform: PlatformKind::Windows,
                    os_build: Some(26100),
                    high_contrast: Some(false),
                    direct_composition_disabled: false,
                    transparency_effects: Some(transparency_effects),
                    reduce_transparency: Some(!transparency_effects),
                    reduce_motion: Some(false),
                },
                cx,
            );
            ccr_gpui::material::prepare(MaterialRequest::default(), cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds::new(
                        gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(0.)),
                        gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(800.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    cx.new(|cx| {
                        Shell::new(
                            Services::new(
                                owner.handle(),
                                ConfigSource::Fixture {
                                    profiles: root.path().join("profiles.toml"),
                                    registry: root.path().join("config.toml"),
                                    delay: Duration::ZERO,
                                },
                            ),
                            window,
                            cx,
                        )
                    })
                },
            )
            .unwrap_or_else(|e| panic!("window: {e}"))
        });
        wait_for_environment(cx, handle);
        wait_for_preferences(cx, handle);
        cx.update_window(handle, |_, window, cx| {
            for (preference, mode, window_bg) in [
                (
                    ccr_gpui::theme::Preference::Light,
                    ThemeMode::Light,
                    0xf3f3f3,
                ),
                (ccr_gpui::theme::Preference::Dark, ThemeMode::Dark, 0x202020),
            ] {
                ccr_gpui::theme::apply(preference, window, cx);
                window.render_frame(cx);
                assert_eq!(Theme::global(cx).mode, mode);
                let scale = window.scale_factor();
                let viewport = window.viewport_size();
                let quads = window.painted_quads();
                // 覆盖整个窗口的根节点底色：不透明计划铺实色 window-bg，Mica 计划不画。
                let full_window: Vec<_> = quads
                    .iter()
                    .filter(|quad| {
                        quad.bounds.origin.x.as_f32() <= 0.
                            && quad.bounds.origin.y.as_f32() <= 0.
                            && quad.bounds.size.width.as_f32() >= f32::from(viewport.width) * scale
                            && quad.bounds.size.height.as_f32()
                                >= f32::from(viewport.height) * scale
                    })
                    .collect();
                let solid =
                    gpui_kit::Background::from(gpui_kit::Hsla::from(gpui_kit::rgb(window_bg)));
                if plan.uses_transparent_root() {
                    assert!(
                        full_window.is_empty(),
                        "{mode:?}: translucent root must stay clear, found {full_window:?}"
                    );
                } else {
                    assert!(
                        full_window.iter().any(|quad| quad.background == solid),
                        "{mode:?}: opaque root must paint #{window_bg:06x}"
                    );
                }
                // Kit 单一 Theme 与 Base tokens 同步；中性层随链切换，阅读面与弹层始终不透明。
                let theme = Theme::global(cx);
                assert_eq!(
                    gpui_kit::base::Theme::global(cx).tokens.colors,
                    theme.semantic_tokens().colors
                );
                assert_eq!(theme.muted.a < 1., plan.is_mica(), "{mode:?} muted");
                assert_eq!(theme.secondary.a < 1., plan.is_mica(), "{mode:?} secondary");
                assert_eq!(theme.background.a, 1., "{mode:?} background");
                assert_eq!(theme.popover.a, 1., "{mode:?} popover");
                // 模态遮罩在两条链上都不透明（#324 §6）。
                assert_eq!(theme.overlay.a, 1., "{mode:?} overlay");
                let sheet = ccr_gpui::theme::layers(cx).sheet.color();
                assert_eq!(sheet.a < 1., plan.is_mica(), "{mode:?} sheet");
                assert!(
                    quads
                        .iter()
                        .any(|quad| quad.background == gpui_kit::Background::from(sheet)),
                    "{mode:?}: sheet not painted"
                );
            }
            window.remove_window();
        })
        .unwrap_or_else(|e| panic!("material {plan:?}: {e}"));
    }
    owner.shutdown();
}

/// 覆盖整个窗口的 quad 背景：不透明计划下根节点铺实色 window-bg，Mica 计划下没有。
fn full_window_fills(window: &gpui_kit::Window) -> Vec<gpui_kit::Background> {
    let scale = window.scale_factor();
    let viewport = window.viewport_size();
    window
        .painted_quads()
        .iter()
        .filter(|quad| {
            quad.bounds.origin.x.as_f32() <= 0.
                && quad.bounds.origin.y.as_f32() <= 0.
                && quad.bounds.size.width.as_f32() >= f32::from(viewport.width) * scale
                && quad.bounds.size.height.as_f32() >= f32::from(viewport.height) * scale
        })
        .map(|quad| quad.background)
        .collect()
}

/// 把设置页内的控件滚动到可见区域后再点击（外观页末尾的控件在 800px 高窗口里需要滚动）。
fn click_setting(window: &mut gpui_kit::Window, id: &'static str, cx: &mut gpui_kit::App) {
    for _ in 0..12 {
        window.render_frame(cx);
        let bounds = window.find(id).bounds();
        let viewport = window.find("settings-body").bounds();
        if bounds.top() >= viewport.top() && bounds.bottom() <= viewport.bottom() {
            window.click(id, cx);
            return;
        }
        let delta = if bounds.top() < viewport.top() {
            240.
        } else {
            -240.
        };
        window.scroll(
            "settings-body",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(delta))),
            cx,
        );
    }
    panic!("setting is outside the page viewport: {id}");
}

/// 模拟用户切到别的窗口（例如 Windows 设置）再回到 CCR。
fn reactivate(cx: &mut TestAppContext, handle: gpui_kit::AnyWindowHandle) {
    gpui_kit::VisualTestContext::from_window(handle, cx).deactivate_window();
    cx.update_window(handle, |_, window, _| window.activate_window())
        .unwrap_or_else(|e| panic!("reactivate: {e}"));
    cx.run_until_parked();
}

#[gpui_kit::test]
async fn transparency_choice_swaps_root_fill_and_token_chain_in_the_open_window(
    cx: &mut TestAppContext,
) {
    use ccr_gpui::material::{
        self, MaterialPlan, MaterialReason, PlatformKind, SystemConditions, TransparencyPreference,
    };
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    // 固定一台满足 Mica 门槛的 Windows 11；各步只改动被测的系统条件，结果与宿主无关。
    let host = |transparency_effects, high_contrast| SystemConditions {
        platform: PlatformKind::Windows,
        os_build: Some(26100),
        high_contrast: Some(high_contrast),
        direct_composition_disabled: false,
        transparency_effects: Some(transparency_effects),
        reduce_transparency: Some(!transparency_effects),
        reduce_motion: Some(false),
    };
    let (handle, _) = cx.update(|cx| {
        ccr_gpui::init_ui(cx);
        material::use_fixed_system(host(false, false), cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds::new(
                    gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(0.)),
                    gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(800.)),
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| {
                cx.new(|cx| {
                    Shell::new(
                        Services::new(
                            owner.handle(),
                            ConfigSource::Fixture {
                                profiles: root.path().join("profiles.toml"),
                                registry: root.path().join("config.toml"),
                                delay: Duration::ZERO,
                            },
                        ),
                        window,
                        cx,
                    )
                })
            },
        )
        .unwrap_or_else(|e| panic!("window: {e}"))
    });
    wait_for_environment(cx, handle);
    wait_for_preferences(cx, handle);
    let solid = gpui_kit::Background::from(gpui_kit::Hsla::from(gpui_kit::rgb(0xf3f3f3)));
    // 同一窗口内断言：材质决定、根填充、token 链与 Kit/Base 同步、选项状态一起变化。
    let expect = |window: &mut gpui_kit::Window,
                  cx: &mut gpui_kit::App,
                  selected: &str,
                  expected: (MaterialPlan, MaterialReason),
                  status: &str| {
        window.render_frame(cx);
        let actual = material::state(cx).map(|state| state.decision);
        assert_eq!(actual.map(|d| (d.plan, d.reason)), Some(expected));
        for id in ["transparency-system", "transparency-on", "transparency-off"] {
            assert_eq!(window.find(id).checked(), Some(id == selected), "{id}");
        }
        let fills = full_window_fills(window);
        let theme = Theme::global(cx);
        assert_eq!(
            gpui_kit::base::Theme::global(cx).tokens.colors,
            theme.semantic_tokens().colors
        );
        if expected.0.uses_translucent_tokens() {
            assert!(
                fills.is_empty(),
                "translucent root must stay clear: {fills:?}"
            );
            assert!(theme.muted.a < 1. && theme.secondary.a < 1.);
        } else {
            assert!(fills.contains(&solid), "opaque root must paint window-bg");
            assert_eq!((theme.muted.a, theme.secondary.a), (1., 1.));
        }
        // 切换材质会重装 token 链，但不能冲掉已选字号。
        assert_eq!(theme.font_size, gpui_kit::px(15.));
        let label = window
            .find("settings-transparency-status")
            .label()
            .unwrap_or_default()
            .to_owned();
        assert!(label.contains(status), "{label:?} lacks {status:?}");
    };
    cx.update_window(handle, |_, window, cx| {
        window.click("settings-nav-appearance", cx);
        click_setting(window, "settings-ui-larger", cx);
        click_setting(window, "settings-card-backdrop-header", cx);
        expect(
            window,
            cx,
            "transparency-system",
            (MaterialPlan::Opaque, MaterialReason::SystemTransparencyOff),
            "Windows transparency effects are off",
        );
        click_setting(window, "transparency-on", cx);
        expect(
            window,
            cx,
            "transparency-on",
            (MaterialPlan::Mica, MaterialReason::AppOn),
            "Mica",
        );
        click_setting(window, "transparency-off", cx);
        expect(
            window,
            cx,
            "transparency-off",
            (MaterialPlan::Opaque, MaterialReason::AppOff),
            "solid background",
        );
        click_setting(window, "transparency-system", cx);
        expect(
            window,
            cx,
            "transparency-system",
            (MaterialPlan::Opaque, MaterialReason::SystemTransparencyOff),
            "Windows transparency effects are off",
        );
        // 系统透明效果在外部被打开：下一次窗口激活时重新查询并切到 Mica。
        material::use_fixed_system(host(true, false), cx);
    })
    .unwrap_or_else(|e| panic!("toggle: {e}"));
    reactivate(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        expect(
            window,
            cx,
            "transparency-system",
            (MaterialPlan::Mica, MaterialReason::SystemTransparencyOn),
            "Mica",
        );
        material::use_fixed_system(host(true, true), cx);
    })
    .unwrap_or_else(|e| panic!("activation: {e}"));
    // 高对比度在窗口失焦期间开启：回到窗口时强制实色，并说明原因而不假装选择生效。
    reactivate(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        expect(
            window,
            cx,
            "transparency-system",
            (MaterialPlan::Opaque, MaterialReason::HighContrast),
            "high contrast is on",
        );
        click_setting(window, "transparency-on", cx);
        expect(
            window,
            cx,
            "transparency-on",
            (MaterialPlan::Opaque, MaterialReason::HighContrast),
            "high contrast is on",
        );
        // 主题切换不重置透明效果偏好。
        click_setting(window, "settings-theme-select", cx);
        window.render_frame(cx);
        window.click("theme-dark", cx);
        window.render_frame(cx);
        assert_eq!(material::preference(cx), TransparencyPreference::On);
        assert_eq!(window.find("transparency-on").checked(), Some(true));
    })
    .unwrap_or_else(|e| panic!("high contrast: {e}"));
    let path = root.path().join("desktop-gpui/preferences.json");
    cx.wait_for(handle, Duration::from_secs(10), |_, _| {
        std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .is_some_and(|v| v["transparency"] == "on" && v["theme"] == "dark")
    })
    .await;
    // 保存失败沿用现有提示：本会话生效但未保存，已有文件保持原样。
    std::fs::write(&path, b"{broken").unwrap_or_else(|e| panic!("fixture: {e}"));
    cx.update_window(handle, |_, window, cx| {
        click_setting(window, "transparency-off", cx)
    })
    .unwrap_or_else(|e| panic!("failed save: {e}"));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("preferences-status").is_some_and(|node| {
            node.label()
                .is_some_and(|label| label.contains("could not be saved"))
        })
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(material::preference(cx), TransparencyPreference::Off);
        assert_eq!(window.find("transparency-off").checked(), Some(true));
        assert_eq!(std::fs::read(&path).unwrap_or_default(), b"{broken");
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("close: {e}"));
    owner.shutdown();
}
