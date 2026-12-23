//! 侧栏平台图标（DESIGN.md「平台图标」，#420）：五个平台目的地都能从应用注册的资源源读到 SVG，
//! 并在默认、悬停和选中状态下保持图形对比度。
//!
//! 图标颜色取自侧栏实际使用的 `nav_icon_colors`，底色取自真实窗口已绘制的色块，所以平台色、
//! 侧栏底色或选区改动后，同一测试会按新值重新计算，不需要改这里。
use super::{Destination, Shell, sidebar::nav_icon_colors};
use crate::assets::AppAssets;
use crate::material::{self, MaterialPlan, MaterialRequest, PlatformKind, SystemConditions};
use crate::runtime::{ConfigSource, Services};
use crate::theme;
use ccr_app::runtime::RuntimeOwner;
use gpui_kit::assets::IconNamed;
use gpui_kit::component::ActiveTheme;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    App, AppContext, AssetSource, Hsla, Rgba, TestAppContext, Window, WindowOptions, px, size,
};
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

/// Windows 11 主机；高对比度开启时材质解析器强制实色。
fn host(high_contrast: bool) -> SystemConditions {
    SystemConditions {
        platform: PlatformKind::Windows,
        os_build: Some(26100),
        high_contrast: Some(high_contrast),
        direct_composition_disabled: false,
        transparency_effects: Some(true),
        reduce_transparency: Some(false),
        reduce_motion: Some(false),
    }
}

/// 不透明底色上叠一层颜色（sRGB 空间，与窗口合成一致）。
fn over(base: [f32; 3], layer: Hsla) -> [f32; 3] {
    let ink = Rgba::from(layer);
    let ink_channels = [ink.r, ink.g, ink.b];
    [0, 1, 2].map(|i| base[i] * (1. - ink.a) + ink_channels[i] * ink.a)
}

fn contrast(a: [f32; 3], b: [f32; 3]) -> f32 {
    let luminance = |color: [f32; 3]| {
        let [r, g, b] = color.map(|c| {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// 图标中心处的合成底色：从窗口材质参照色开始，按绘制顺序叠加当前帧覆盖该点的全部色块。
fn painted_backdrop(window: &Window, id: &'static str, cx: &App) -> [f32; 3] {
    let row = window.find(id).bounds();
    let scale = window.scale_factor();
    // 图标列：行左缘 + 2px 焦点边框 + 8px 内边距，再加半个图标。
    let x = f32::from(row.left()) + 2. + theme::CONTROL_GAP + theme::NAV_ICON_SIZE / 2.;
    let (x, y) = (x * scale, f32::from(row.center().y) * scale);
    let mut quads: Vec<_> = window
        .painted_quads()
        .into_iter()
        // 圆角色块会拆成多个只在各自裁剪区内可见的片段，只计入真正画到该点的那一片。
        .filter(|quad| {
            [quad.bounds, quad.content_mask.bounds].iter().all(|area| {
                area.left().as_f32() <= x
                    && x < area.right().as_f32()
                    && area.top().as_f32() <= y
                    && y < area.bottom().as_f32()
            })
        })
        .collect();
    quads.sort_by_key(|quad| quad.order);
    let reference = over([0.; 3], theme::layers(cx).window_bg.color());
    quads.into_iter().fold(reference, |base, quad| {
        let fill = quad
            .background
            .as_solid()
            .unwrap_or_else(|| panic!("{id}: sidebar layers must be solid fills"));
        over(base, fill)
    })
}

fn assert_contrast(label: &str, ink: Hsla, backdrop: [f32; 3]) {
    let ratio = contrast(over(backdrop, ink), backdrop);
    assert!(
        ratio >= MIN_GRAPHIC_CONTRAST,
        "{label}: icon {ink:?} on {backdrop:?} = {ratio:.2}:1"
    );
}

#[gpui_kit::test]
fn platform_icons_keep_graphic_contrast_in_every_state_and_scheme(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    let (handle, _) = cx.update(|cx| {
        crate::init_ui(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| {
                Shell::new_with_preferences(
                    Services::new(
                        owner.handle(),
                        ConfigSource::Fixture {
                            profiles: root.path().join("missing.toml"),
                            registry: root.path().join("registry.toml"),
                            delay: std::time::Duration::ZERO,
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
        window.resize(size(px(theme::WINDOW_WIDTH), px(theme::WINDOW_HEIGHT)));
        for (scheme, preference) in [
            ("light", theme::Preference::Light),
            ("dark", theme::Preference::Dark),
            ("oled", theme::Preference::Black),
        ] {
            for high_contrast in [false, true] {
                let oled = preference == theme::Preference::Black;
                material::use_fixed_system(host(high_contrast), cx);
                theme::apply(preference, window, cx);
                let request = MaterialRequest {
                    oled_pure_black: oled,
                    ..Default::default()
                };
                let decision = material::refresh(request, window, cx);
                assert_eq!(
                    decision.plan == MaterialPlan::Opaque,
                    high_contrast || oled,
                    "{scheme}: high contrast and OLED are the opaque cases"
                );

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
                    let rest = painted_backdrop(window, id, cx);
                    assert_contrast(&format!("{label} default"), ink, rest);

                    window.hover(id, cx);
                    window.render_frame(cx);
                    let hovered = painted_backdrop(window, id, cx);
                    assert_ne!(hovered, rest, "{label}: hover fill must be painted");
                    assert_contrast(&format!("{label} hover"), hover_ink, hovered);

                    window.click(id, cx);
                    window.render_frame(cx);
                    let selected_hover = painted_backdrop(window, id, cx);
                    assert_contrast(
                        &format!("{label} selected hover"),
                        selected_hover_ink,
                        selected_hover,
                    );
                    window.hover("brand-mark", cx);
                    window.render_frame(cx);
                    let selected = painted_backdrop(window, id, cx);
                    assert_ne!(selected, rest, "{label}: selection fill must be painted");
                    assert_contrast(&format!("{label} selected"), selected_ink, selected);
                }
            }
        }
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("platform icon contrast: {e}"));
    owner.shutdown();
}
