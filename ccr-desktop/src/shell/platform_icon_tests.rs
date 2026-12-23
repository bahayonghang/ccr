//! 侧栏平台图标（DESIGN.md「平台图标」，#420）：五个平台目的地都能从应用注册的资源源读到 SVG，
//! 并在默认、悬停和选中状态下保持图形对比度。
//!
//! 图标颜色取自侧栏实际使用的 `nav_icon_colors`，底色取自真实窗口已绘制的色块，叠在窗口底色或
//! 系统材质合成样本（DESIGN.md「系统材质样本」，#409）上，所以平台色、
//! 侧栏底色或选区改动后，同一测试会按新值重新计算，不需要改这里。
use super::material_tests::{contrast, fills_at, install, open_shell, over};
use super::{Destination, sidebar::nav_icon_colors};
use crate::assets::AppAssets;
use crate::material::MaterialPlan;
use crate::theme;
use ccr_app::runtime::RuntimeOwner;
use gpui_kit::assets::IconNamed;
use gpui_kit::component::ActiveTheme;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{App, AppContext, AssetSource, Hsla, Rgba, TestAppContext, Window, point, px, size};
use std::collections::BTreeSet;

/// WCAG 2.x 非文字图形的最低对比度。
const MIN_GRAPHIC_CONTRAST: f32 = 3.;

/// 五个平台目的地：控件 id、目的地、平台色 id、可见名称。
const PLATFORMS: [(&str, Destination, &str, &str); 5] = [
    (
        "nav-claude-code",
        Destination::ClaudeCode,
        "claude",
        "Claude Code",
    ),
    ("nav-codex", Destination::Codex, "codex", "Codex"),
    ("nav-grok", Destination::Grok, "grok", "Grok"),
    (
        "nav-antigravity",
        Destination::Antigravity,
        "antigravity",
        "Antigravity",
    ),
    (
        "nav-opencode",
        Destination::OpenCode,
        "opencode",
        "OpenCode",
    ),
];

#[test]
fn every_platform_destination_loads_a_distinct_svg_from_the_registered_assets() {
    let mut paths = BTreeSet::new();
    for (id, destination, ..) in PLATFORMS {
        let path = destination.icon().path();
        let bytes = AppAssets
            .load(&path)
            .unwrap_or_else(|e| panic!("{id}: {path}: {e}"))
            .unwrap_or_else(|| panic!("{id}: {path} is not embedded"));
        let svg = std::str::from_utf8(&bytes).unwrap_or_else(|e| panic!("{id}: {path}: {e}"));
        assert!(svg.contains("<svg"), "{id}: {path} is not an SVG");
        // 同一画布尺寸，才能在 16px 图标列里保持一致的视觉大小。
        assert!(
            svg.contains(r#"viewBox="0 0 24 24""#),
            "{id}: {path} canvas"
        );
        assert!(paths.insert(path.clone()), "{id}: {path} is reused");
    }
}

/// 侧栏可能落在的窗口底色：半透明材质取合成样本，不透明时只有 `window-bg`。
fn grounds(plan: MaterialPlan, cx: &App) -> Vec<[f32; 3]> {
    let mut colors = vec![theme::layers(cx).window_bg.color()];
    if plan.uses_translucent_tokens() {
        colors.extend(
            theme::material_samples(cx.theme().mode)
                .iter()
                .map(|(_, sample)| Hsla::from(gpui_kit::rgb(*sample))),
        );
    }
    colors
        .into_iter()
        .map(|color| {
            let rgba = Rgba::from(color);
            [rgba.r, rgba.g, rgba.b]
        })
        .collect()
}

/// 图标中心处在每种窗口底色上的合成底色：按绘制顺序叠加当前帧覆盖该点的全部色块。
fn painted_backdrops(window: &Window, id: &'static str, grounds: &[[f32; 3]]) -> Vec<[f32; 3]> {
    let row = window.find(id).bounds();
    // 图标列：行左缘 + 2px 焦点边框 + 8px 内边距，再加半个图标。
    let icon = 2. + theme::CONTROL_GAP + theme::NAV_ICON_SIZE / 2.;
    let fills = fills_at(window, point(row.left() + px(icon), row.center().y));
    grounds
        .iter()
        .map(|ground| fills.iter().fold(*ground, |base, fill| over(base, *fill)))
        .collect()
}

fn assert_contrast(label: &str, ink: Hsla, backdrops: &[[f32; 3]], minimum: f32) {
    for backdrop in backdrops {
        let ratio = contrast(over(*backdrop, ink), *backdrop);
        assert!(
            ratio >= minimum,
            "{label}: {ink:?} on {backdrop:?} = {ratio:.2}:1 < {minimum}"
        );
    }
}

/// 同一行底色上的其余侧栏墨水：名称与次要文字 ≥ 4.5:1，焦点环与强调竖条 ≥ 3:1。
fn assert_row_inks(label: &str, backdrops: &[[f32; 3]], cx: &App) {
    for (role, ink) in [
        ("name", cx.theme().sidebar_foreground),
        ("secondary text", theme::sidebar_muted(cx)),
    ] {
        assert_contrast(&format!("{label} {role}"), ink, backdrops, 4.5);
    }
    for (role, ink) in [
        ("focus ring", cx.theme().ring),
        ("accent pill", cx.theme().primary),
    ] {
        assert_contrast(
            &format!("{label} {role}"),
            ink,
            backdrops,
            MIN_GRAPHIC_CONTRAST,
        );
    }
}

#[gpui_kit::test]
fn platform_icons_keep_graphic_contrast_in_every_state_and_scheme(cx: &mut TestAppContext) {
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    let handle = open_shell(cx, &owner, root.path());
    cx.update_window(handle, |_, window, cx| {
        window.resize(size(px(theme::WINDOW_WIDTH), px(theme::WINDOW_HEIGHT)));
        for (scheme, preference) in [
            ("light", theme::Preference::Light),
            ("dark", theme::Preference::Dark),
            ("oled", theme::Preference::Black),
        ] {
            for high_contrast in [false, true] {
                let oled = preference == theme::Preference::Black;
                let plan = install(preference, high_contrast, window, cx);
                assert_eq!(
                    plan == MaterialPlan::Opaque,
                    high_contrast || oled,
                    "{scheme}: high contrast and OLED are the opaque cases"
                );
                let grounds = grounds(plan, cx);

                for (id, destination, platform, name) in PLATFORMS {
                    let label = format!("{scheme} high_contrast={high_contrast} {id}");
                    let identity = theme::platform_color(platform, cx.theme().mode);
                    let (ink, hover_ink) = nav_icon_colors(destination, false, cx);
                    let (selected_ink, selected_hover_ink) = nav_icon_colors(destination, true, cx);
                    assert_eq!(ink, cx.theme().muted_foreground, "{label}: neutral");
                    assert_eq!(
                        [hover_ink, selected_ink, selected_hover_ink],
                        [identity; 3],
                        "{label}: identity color"
                    );

                    window.click("nav-dashboard", cx);
                    window.hover("brand-mark", cx);
                    window.render_frame(cx);
                    // 图标不单独承担含义，平台名称始终在。
                    assert_eq!(window.find(id).label(), Some(name), "{label}");
                    let rest = painted_backdrops(window, id, &grounds);
                    assert_contrast(
                        &format!("{label} default"),
                        ink,
                        &rest,
                        MIN_GRAPHIC_CONTRAST,
                    );
                    assert_row_inks(&format!("{label} default"), &rest, cx);

                    window.hover(id, cx);
                    window.render_frame(cx);
                    let hovered = painted_backdrops(window, id, &grounds);
                    assert_ne!(hovered, rest, "{label}: hover fill must be painted");
                    assert_contrast(
                        &format!("{label} hover"),
                        hover_ink,
                        &hovered,
                        MIN_GRAPHIC_CONTRAST,
                    );
                    assert_row_inks(&format!("{label} hover"), &hovered, cx);

                    window.click(id, cx);
                    window.render_frame(cx);
                    let selected_hover = painted_backdrops(window, id, &grounds);
                    assert_contrast(
                        &format!("{label} selected hover"),
                        selected_hover_ink,
                        &selected_hover,
                        MIN_GRAPHIC_CONTRAST,
                    );
                    window.hover("brand-mark", cx);
                    window.render_frame(cx);
                    let selected = painted_backdrops(window, id, &grounds);
                    assert_ne!(selected, rest, "{label}: selection fill must be painted");
                    assert_contrast(
                        &format!("{label} selected"),
                        selected_ink,
                        &selected,
                        MIN_GRAPHIC_CONTRAST,
                    );
                    assert_row_inks(&format!("{label} selected"), &selected, cx);
                }
            }
        }
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("platform icon contrast: {e}"));
    owner.shutdown();
}
