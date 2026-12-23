//! 平台色的可区分性（#408 E7、#412）：检查图表真正画出的颜色，即 `chart_series` 降低饱和度之后的值。
//!
//! 色差采用 OKLab 欧氏距离 × 100（与 #408 E7 的读数同一公式）；色觉障碍模拟采用 Machado、
//! Oliveira、Fernandes 2009 公布的强度 1.0 矩阵，作用于线性 sRGB。矩阵与 OKLab 系数都是公开原值。
use super::{
    AccentPreset, ColorScheme, PLATFORM_ORDER, accent, chart_series, palette_for, platform_color,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::{Hsla, Rgba, rgb};

type Triple = [f64; 3];
type Matrix = [Triple; 3];

/// 正常视觉与色觉障碍模拟下的最低色差（#412 验收标准）。
const MIN_NORMAL: f64 = 15.;
const MIN_CVD: f64 = 8.;
const MIN_GRAPHIC_CONTRAST: f64 = 3.;

/// Machado et al. 2009, severity 1.0.
const PROTANOPIA: Matrix = [
    [0.152286, 1.052583, -0.204868],
    [0.114503, 0.786281, 0.099216],
    [-0.003882, -0.048116, 1.051998],
];
const DEUTERANOPIA: Matrix = [
    [0.367322, 0.860646, -0.227968],
    [0.280085, 0.672501, 0.047413],
    [-0.011820, 0.042940, 0.968881],
];

/// Björn Ottosson, OKLab: linear sRGB → LMS, then cube-rooted LMS → Lab.
const LINEAR_TO_LMS: Matrix = [
    [0.4122214708, 0.5363325363, 0.0514459929],
    [0.2119034982, 0.6806995451, 0.1073969566],
    [0.0883024619, 0.2817188376, 0.6299787005],
];
const LMS_TO_LAB: Matrix = [
    [0.2104542553, 0.7936177850, -0.0040720468],
    [1.9779984951, -2.4285922050, 0.4505937099],
    [0.0259040371, 0.7827717662, -0.8086757660],
];

fn apply(matrix: &Matrix, value: Triple) -> Triple {
    matrix.map(|row| row.iter().zip(value).map(|(a, b)| a * b).sum())
}

fn linear(color: Hsla) -> Triple {
    let color = Rgba::from(color);
    [color.r, color.g, color.b].map(|channel| {
        let channel = f64::from(channel);
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    })
}

fn oklab(linear: Triple) -> Triple {
    apply(&LMS_TO_LAB, apply(&LINEAR_TO_LMS, linear).map(f64::cbrt))
}

fn distance(a: Triple, b: Triple) -> f64 {
    let squares: f64 = oklab(a)
        .iter()
        .zip(oklab(b))
        .map(|(a, b)| (a - b).powi(2))
        .sum();
    squares.sqrt() * 100.
}

/// `(正常视觉色差, 两种色觉障碍模拟中较小的色差)`。
fn difference(a: Hsla, b: Hsla) -> (f64, f64) {
    let (a, b) = (linear(a), linear(b));
    let simulated = |matrix: &Matrix| {
        let see = |color| apply(matrix, color).map(|channel| channel.clamp(0., 1.));
        distance(see(a), see(b))
    };
    (
        distance(a, b),
        simulated(&PROTANOPIA).min(simulated(&DEUTERANOPIA)),
    )
}

fn contrast(a: Hsla, b: Hsla) -> f64 {
    let luminance = |color| {
        let [r, g, b] = linear(color);
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn color_math_reproduces_published_references() {
    // CSS Color 4 / OKLab 公布的 sRGB 原色坐标。
    for (color, expected) in [
        (0xffffff, [1., 0., 0.]),
        (0xff0000, [0.62796, 0.22486, 0.12585]),
        (0x00ff00, [0.86644, -0.23389, 0.17950]),
        (0x0000ff, [0.45201, -0.03246, -0.31153]),
    ] {
        let actual = oklab(linear(rgb(color).into()));
        for (actual, expected) in actual.iter().zip(expected) {
            assert!(
                (actual - expected).abs() < 1e-4,
                "{color:06x}: {actual} vs {expected}"
            );
        }
    }
    // 模拟矩阵每行之和为 1：中性灰对任何人都不变。
    for matrix in [PROTANOPIA, DEUTERANOPIA] {
        for channel in apply(&matrix, [0.5; 3]) {
            assert!((channel - 0.5).abs() < 1e-5);
        }
    }
    // #408 E7：Claude 与 Codex 的颜色不变，另一套校验脚本读得浅色 9.8、深色 10.7，模拟最低 2.5。
    let pair = |mode| difference(chart_series("claude", mode), chart_series("codex", mode));
    let (light, light_cvd) = pair(ThemeMode::Light);
    let (dark, dark_cvd) = pair(ThemeMode::Dark);
    assert!((light - 9.8).abs() < 0.05, "{light}");
    assert!((dark - 10.7).abs() < 0.05, "{dark}");
    let lowest = light_cvd.min(dark_cvd);
    assert!((lowest - 2.5).abs() < 0.05, "{lowest}");
}

#[test]
fn neighbours_in_the_stack_stay_apart_for_every_viewer() {
    let mut pairs: Vec<_> = PLATFORM_ORDER
        .windows(2)
        .map(|pair| (pair[0], pair[1]))
        .collect();
    pairs.push(("grok", "antigravity"));
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        for (a, b) in &pairs {
            let (normal, simulated) = difference(chart_series(a, mode), chart_series(b, mode));
            assert!(
                normal >= MIN_NORMAL,
                "{mode:?} {a} vs {b}: {normal:.2} < {MIN_NORMAL}"
            );
            assert!(
                simulated >= MIN_CVD,
                "{mode:?} {a} vs {b}, simulated: {simulated:.2} < {MIN_CVD}"
            );
        }
    }
}

#[test]
fn every_series_keeps_graphic_contrast_on_the_plot_area() {
    for scheme in [ColorScheme::Light, ColorScheme::Dark, ColorScheme::Oled] {
        let accent = accent::preset_palette(AccentPreset::Default, scheme.is_dark());
        let plot = rgb(palette_for(scheme, accent).surface).into();
        for id in PLATFORM_ORDER.into_iter().chain(["other"]) {
            let ratio = contrast(chart_series(id, scheme.theme_mode()), plot);
            assert!(
                ratio >= MIN_GRAPHIC_CONTRAST,
                "{scheme:?} {id}: {ratio:.2}:1"
            );
        }
    }
}

#[test]
fn stack_order_is_fixed_and_confirmed_colors_stay() {
    assert_eq!(
        PLATFORM_ORDER,
        [
            "claude",
            "grok",
            "codex",
            "antigravity",
            "opencode",
            "kimi_code",
            "pi"
        ]
    );
    for (id, light, dark) in [
        ("claude", 0xa15840, 0xe3987b),
        ("codex", 0x547458, 0x89bd91),
        ("opencode", 0x735f52, 0xc9b6a8),
    ] {
        assert_eq!(platform_color(id, ThemeMode::Light), rgb(light).into());
        assert_eq!(platform_color(id, ThemeMode::Dark), rgb(dark).into());
    }
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        // 没有平台色的来源与“其他”是同一种中性灰，不会被读成某个平台。
        let other = chart_series("other", mode);
        assert_eq!(other.s, 0.);
        assert_eq!(chart_series("zcode", mode), other);
    }
}
