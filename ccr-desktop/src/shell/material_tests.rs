//! 外壳材质合同（DESIGN.md「Elevation & Depth」，#409）：侧栏直接露出窗口材质，内容区只铺一层
//! 面层；不透明条件下露出实色 `window-bg`。底色都取自真实窗口已绘制的色块。
use super::Shell;
use crate::material::{self, MaterialPlan, MaterialRequest, PlatformKind, SystemConditions};
use crate::runtime::{ConfigSource, Services};
use crate::theme;
use ccr_app::runtime::RuntimeOwner;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, App, AppContext, Hsla, Pixels, Point, Rgba, TestAppContext, Window,
    WindowOptions, point, px, size,
};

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
pub(super) fn over(base: [f32; 3], layer: Hsla) -> [f32; 3] {
    let ink = Rgba::from(layer);
    let ink_channels = [ink.r, ink.g, ink.b];
    [0, 1, 2].map(|i| base[i] * (1. - ink.a) + ink_channels[i] * ink.a)
}

pub(super) fn contrast(a: [f32; 3], b: [f32; 3]) -> f32 {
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

/// 当前帧覆盖该点的全部可见填充，按绘制顺序排列。
pub(crate) fn fills_at(window: &Window, at: Point<Pixels>) -> Vec<Hsla> {
    let scale = window.scale_factor();
    let (x, y) = (f32::from(at.x) * scale, f32::from(at.y) * scale);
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
    quads
        .into_iter()
        .map(|quad| {
            quad.background
                .as_solid()
                .unwrap_or_else(|| panic!("surface layers must be solid fills"))
        })
        .filter(|fill| fill.a > 0.)
        .collect()
}

/// 打开一个使用隔离目录的外壳窗口。
pub(super) fn open_shell(
    cx: &mut TestAppContext,
    owner: &RuntimeOwner,
    root: &std::path::Path,
) -> AnyWindowHandle {
    cx.executor().allow_parking();
    cx.update(|cx| {
        crate::init_ui(cx);
        let (handle, _) = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| {
                Shell::new_with_preferences(
                    Services::new(
                        owner.handle(),
                        ConfigSource::Fixture {
                            profiles: root.join("missing.toml"),
                            registry: root.join("registry.toml"),
                            delay: std::time::Duration::ZERO,
                        },
                    ),
                    Ok(Default::default()),
                    window,
                    cx,
                )
            })
        })
        .unwrap_or_else(|e| panic!("window: {e}"));
        handle
    })
}

/// 应用主题与系统条件，返回解析出的材质。
pub(crate) fn install(
    preference: theme::Preference,
    high_contrast: bool,
    window: &mut Window,
    cx: &mut App,
) -> MaterialPlan {
    material::use_fixed_system(host(high_contrast), cx);
    theme::apply(preference, window, cx);
    let request = MaterialRequest {
        oled_pure_black: preference == theme::Preference::Black,
        ..Default::default()
    };
    material::refresh(request, window, cx).plan
}

#[gpui_kit::test]
fn sidebar_shows_the_window_material_and_the_workspace_keeps_one_sheet(cx: &mut TestAppContext) {
    let owner = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("fixture: {e}"));
    let handle = open_shell(cx, &owner, root.path());
    cx.update_window(handle, |_, window, cx| {
        window.resize(size(px(theme::WINDOW_WIDTH), px(theme::WINDOW_HEIGHT)));
        for (preference, high_contrast) in [
            (theme::Preference::Light, false),
            (theme::Preference::Dark, false),
            (theme::Preference::Light, true),
            (theme::Preference::Dark, true),
            (theme::Preference::Black, false),
        ] {
            let plan = install(preference, high_contrast, window, cx);
            window.render_frame(cx);
            let label = format!("{preference:?} high_contrast={high_contrast}");
            let layers = theme::layers(cx);
            // 侧栏内边距里的空白点，以及内容区内边距里的空白点。
            let sidebar = window.find("shell-navigation").bounds();
            let blank = point(sidebar.left() + px(4.), sidebar.center().y);
            let main = window.find("overview-root").bounds();
            let content = point(main.left() + px(8.), main.center().y);
            let solid = preference == theme::Preference::Black || high_contrast;
            assert_eq!(plan == MaterialPlan::Opaque, solid, "{label}");
            if solid {
                let ground = layers.window_bg.color();
                assert_eq!(fills_at(window, blank), [ground], "{label}: sidebar");
                assert_eq!(
                    fills_at(window, content),
                    [ground, layers.sheet.color()],
                    "{label}: workspace"
                );
                assert!(
                    fills_at(window, content).iter().all(|fill| fill.a == 1.),
                    "{label}: opaque fallback"
                );
            } else {
                assert_eq!(
                    fills_at(window, blank),
                    Vec::<Hsla>::new(),
                    "{label}: sidebar"
                );
                assert_eq!(
                    fills_at(window, content),
                    [layers.sheet.color()],
                    "{label}: workspace"
                );
            }
        }
        // 实色链的选区预合成到侧栏真正的父层 window-bg 上（手算：黑 0.042 / 白 0.075）。
        for (preference, selected) in [
            (theme::Preference::Light, 0xe9e9e9),
            (theme::Preference::Dark, 0x313131),
            (theme::Preference::Black, 0x1f1f1f),
        ] {
            install(preference, true, window, cx);
            window.render_frame(cx);
            let row = window.find("nav-dashboard").bounds();
            let fills = fills_at(window, point(row.right() - px(12.), row.center().y));
            assert_eq!(
                fills.last(),
                Some(&Hsla::from(gpui_kit::rgb(selected))),
                "{preference:?}: selected sidebar row"
            );
        }
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("shell material: {e}"));
    owner.shutdown();
}
