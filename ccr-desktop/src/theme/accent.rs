//! Curated accent presets, public OS accent queries and full-surface WCAG AA guard.
//!
//! Six curated presets (`default` = CCR blue, plus `terracotta`, `emerald`,
//! `violet`, `rose`, `graphite`) are verified against all six color chains.
//! Optional "Follow OS accent" reads public OS APIs (`UISettings::GetColorValue`
//! on Windows, `NSColor.controlAccentColor` on macOS) and falls back cleanly to
//! the active curated preset whenever any surface fails WCAG AA contrast.

use super::{AccentPreset, ColorScheme, Layers, Tint};
use gpui_kit::{App, Global};

/// Resolved accent roles installed into the theme palette and Kit slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccentPalette {
    pub primary: u32,
    pub primary_hover: u32,
    pub primary_active: u32,
    /// Accent ink used for links, selected text and accent readouts.
    pub text: u32,
    /// Foreground text painted on top of `primary` / `hover` / `active`.
    pub on_primary: u32,
}

/// Structured status explaining how the active accent was chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccentGuardStatus {
    /// Using the selected curated preset directly (follow-OS is off).
    ActivePreset(AccentPreset),
    /// Following the host OS accent after passing all contrast checks.
    ActiveOsAccent { rgb: u32 },
    /// Follow-OS was enabled, but the OS did not expose a readable accent color.
    FallbackUnavailable { preset: AccentPreset },
    /// Follow-OS was enabled, but the OS accent failed contrast on at least one surface.
    FallbackContrastRejected {
        preset: AccentPreset,
        os_rgb: u32,
        /// Minimum observed ratio × 100 (e.g. `312` = `3.12:1`).
        min_ratio_hundredths: u32,
    },
}

impl AccentGuardStatus {
    pub const fn is_fallback(self) -> bool {
        matches!(
            self,
            Self::FallbackUnavailable { .. } | Self::FallbackContrastRejected { .. }
        )
    }

    pub fn min_ratio(self) -> Option<f64> {
        match self {
            Self::FallbackContrastRejected {
                min_ratio_hundredths,
                ..
            } => Some(f64::from(min_ratio_hundredths) / 100.),
            _ => None,
        }
    }
}

/// Resolved accent palette together with its guard decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccentResolution {
    pub palette: AccentPalette,
    pub status: AccentGuardStatus,
}

/// Curated preset palette for Light or Dark/OLED modes.
pub const fn preset_palette(preset: AccentPreset, dark: bool) -> AccentPalette {
    match (preset, dark) {
        (AccentPreset::Default, false) => AccentPalette {
            primary: 0x1f6cb0,
            primary_hover: 0x1c64a4,
            primary_active: 0x175893,
            text: 0x1f6cb0,
            on_primary: 0xffffff,
        },
        (AccentPreset::Default, true) => AccentPalette {
            primary: 0x82c0ff,
            primary_hover: 0x9dceff,
            primary_active: 0x6ab0f5,
            text: 0x82c0ff,
            on_primary: 0x0b1524,
        },
        (AccentPreset::Terracotta, false) => AccentPalette {
            primary: 0x9e3e14,
            primary_hover: 0x8c3510,
            primary_active: 0x782c0c,
            text: 0x8c3510,
            on_primary: 0xffffff,
        },
        (AccentPreset::Terracotta, true) => AccentPalette {
            primary: 0xf2a072,
            primary_hover: 0xf6b48e,
            primary_active: 0xeb9768,
            text: 0xf6b089,
            on_primary: 0x101418,
        },
        (AccentPreset::Emerald, false) => AccentPalette {
            primary: 0x0e6b47,
            primary_hover: 0x0b5c3c,
            primary_active: 0x084d31,
            text: 0x0b5c3c,
            on_primary: 0xffffff,
        },
        (AccentPreset::Emerald, true) => AccentPalette {
            primary: 0x62d9a6,
            primary_hover: 0x7ae2b5,
            primary_active: 0x54c997,
            text: 0x78e1b4,
            on_primary: 0x101418,
        },
        (AccentPreset::Violet, false) => AccentPalette {
            primary: 0x6b3fa0,
            primary_hover: 0x5e3590,
            primary_active: 0x4f2b7b,
            text: 0x5e3590,
            on_primary: 0xffffff,
        },
        (AccentPreset::Violet, true) => AccentPalette {
            primary: 0xc6a1ff,
            primary_hover: 0xd4b7ff,
            primary_active: 0xbe96fc,
            text: 0xd2b4ff,
            on_primary: 0x101418,
        },
        (AccentPreset::Rose, false) => AccentPalette {
            primary: 0xa62c4b,
            primary_hover: 0x922440,
            primary_active: 0x7d1d35,
            text: 0x922440,
            on_primary: 0xffffff,
        },
        (AccentPreset::Rose, true) => AccentPalette {
            primary: 0xff94ad,
            primary_hover: 0xffa9be,
            primary_active: 0xfa8aa5,
            text: 0xffa6bc,
            on_primary: 0x101418,
        },
        (AccentPreset::Graphite, false) => AccentPalette {
            primary: 0x3b4d61,
            primary_hover: 0x314152,
            primary_active: 0x273442,
            text: 0x314152,
            on_primary: 0xffffff,
        },
        (AccentPreset::Graphite, true) => AccentPalette {
            primary: 0xa8bcd2,
            primary_hover: 0xbcd0e6,
            primary_active: 0x98aec6,
            text: 0xb9cbe0,
            on_primary: 0x101418,
        },
    }
}

/// Swatch preview RGB for a preset in the given dark/light polarity.
pub const fn swatch_rgb(preset: AccentPreset, dark: bool) -> u32 {
    preset_palette(preset, dark).primary
}

#[derive(Clone, Copy)]
struct FixedOsAccent(Option<u32>);

impl Global for FixedOsAccent {}

/// Test seam: override the host OS accent color so headless tests cover accept,
/// unavailable and contrast-rejection fallbacks deterministically.
#[doc(hidden)]
pub fn use_fixed_os_accent(color: Option<u32>, cx: &mut App) {
    cx.set_global(FixedOsAccent(color));
}

/// Read the OS accent color (or the test-seam override if installed).
pub fn current_os_accent(dark: bool, cx: &App) -> Option<u32> {
    if let Some(fixed) = cx.try_global::<FixedOsAccent>() {
        return fixed.0;
    }
    platform_os_accent(dark)
}

#[cfg(target_os = "windows")]
fn platform_os_accent(dark: bool) -> Option<u32> {
    use windows::UI::ViewManagement::{UIColorType, UISettings};
    let settings = UISettings::new().ok()?;
    let color_type = if dark {
        UIColorType::AccentLight2
    } else {
        UIColorType::AccentDark1
    };
    let c = settings.GetColorValue(color_type).ok()?;
    Some((u32::from(c.R) << 16) | (u32::from(c.G) << 8) | u32::from(c.B))
}

#[cfg(target_os = "macos")]
fn platform_os_accent(_dark: bool) -> Option<u32> {
    use objc2_app_kit::{NSColor, NSColorSpace};
    let color = NSColor::controlAccentColor();
    let srgb = color.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
    let r = (srgb.redComponent().clamp(0.0, 1.0) * 255.0).round() as u32;
    let g = (srgb.greenComponent().clamp(0.0, 1.0) * 255.0).round() as u32;
    let b = (srgb.blueComponent().clamp(0.0, 1.0) * 255.0).round() as u32;
    Some((r << 16) | (g << 8) | b)
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn platform_os_accent(_dark: bool) -> Option<u32> {
    None
}

type Rgb = [f64; 3];

pub(super) fn channels(color: u32) -> Rgb {
    [16, 8, 0].map(|shift| ((color >> shift) & 255) as f64)
}

pub(super) fn luminance(color: Rgb) -> f64 {
    color
        .into_iter()
        .zip([0.2126, 0.7152, 0.0722])
        .map(|(channel, weight)| {
            let channel = channel / 255.;
            weight
                * if channel <= 0.04045 {
                    channel / 12.92
                } else {
                    ((channel + 0.055) / 1.055).powf(2.4)
                }
        })
        .sum()
}

pub(super) fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn composite(background: Rgb, tint: Tint) -> Rgb {
    let alpha = f64::from(tint.alpha.clamp(0., 1.));
    let fg = channels(tint.rgb);
    [0, 1, 2].map(|i| background[i] * (1. - alpha) + fg[i] * alpha)
}

fn shift_rgb(color: u32, factor: f64) -> u32 {
    let [r, g, b] = channels(color).map(|c| {
        let adjusted = if factor >= 0. {
            c + (255. - c) * factor
        } else {
            c * (1. + factor)
        };
        adjusted.round().clamp(0., 255.) as u32
    });
    (r << 16) | (g << 8) | b
}

/// Evaluate `preset`, `follow_os` and `os_rgb` against every reading and
/// interactive surface in `layers`. Rejects any OS accent failing WCAG AA.
pub fn resolve_accent(
    preset: AccentPreset,
    follow_os: bool,
    os_rgb: Option<u32>,
    scheme: ColorScheme,
    layers: &Layers,
) -> AccentResolution {
    let fallback = preset_palette(preset, scheme.is_dark());
    if !follow_os {
        return AccentResolution {
            palette: fallback,
            status: AccentGuardStatus::ActivePreset(preset),
        };
    }
    let Some(raw) = os_rgb else {
        return AccentResolution {
            palette: fallback,
            status: AccentGuardStatus::FallbackUnavailable { preset },
        };
    };

    // 根据主色亮度选择白字或深色字，使 on-accent 达到最高对比度。
    let on_light = contrast(channels(0xffffff), channels(raw));
    let on_dark = contrast(channels(0x0b1524), channels(raw));
    let on_primary = if on_light >= on_dark {
        0xffffff
    } else {
        0x0b1524
    };
    let (hover, active) = if scheme.is_dark() {
        (shift_rgb(raw, 0.12), shift_rgb(raw, -0.06))
    } else {
        (shift_rgb(raw, -0.08), shift_rgb(raw, -0.16))
    };
    let candidate = AccentPalette {
        primary: raw,
        primary_hover: hover,
        primary_active: active,
        text: raw,
        on_primary,
    };

    let window_bg = composite([0.; 3], layers.window_bg);
    let sheet = composite(window_bg, layers.sheet);
    let solid = composite(sheet, layers.sheet_solid);
    let surfaces = [
        window_bg,
        sheet,
        composite(sheet, layers.card_bg),
        composite(sheet, layers.card_hover),
        composite(sheet, layers.hover),
        composite(sheet, layers.press),
        composite(sheet, layers.nav_selection),
        composite(window_bg, layers.nav_selection),
        solid,
        composite(solid, layers.hover),
        composite(solid, layers.press),
        composite(sheet, layers.flyout),
    ];

    let mut min_text_ratio = f64::INFINITY;
    for action in [
        candidate.primary,
        candidate.primary_hover,
        candidate.primary_active,
    ] {
        min_text_ratio =
            min_text_ratio.min(contrast(channels(candidate.on_primary), channels(action)));
        for surface in surfaces {
            min_text_ratio = min_text_ratio.min(contrast(channels(action), surface));
        }
    }
    let indicator_surfaces = [
        window_bg,
        sheet,
        composite(window_bg, layers.nav_selection),
        composite(sheet, layers.nav_selection),
        composite(sheet, layers.card_bg),
    ];
    let mut min_indicator_ratio = f64::INFINITY;
    for surface in indicator_surfaces {
        min_indicator_ratio =
            min_indicator_ratio.min(contrast(channels(candidate.primary), surface));
    }

    if min_text_ratio >= 4.5 && min_indicator_ratio >= 3.0 {
        AccentResolution {
            palette: candidate,
            status: AccentGuardStatus::ActiveOsAccent { rgb: raw },
        }
    } else {
        let worst = min_text_ratio.min(min_indicator_ratio);
        AccentResolution {
            palette: fallback,
            status: AccentGuardStatus::FallbackContrastRejected {
                preset,
                os_rgb: raw,
                min_ratio_hundredths: (worst * 100.).floor().max(0.) as u32,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::component::ThemeMode;

    #[test]
    fn os_accent_accepts_accessible_color_and_rejects_low_contrast_color() {
        let light = Layers::mica(ThemeMode::Light);
        let dark = Layers::mica(ThemeMode::Dark);
        let oled = Layers::oled();

        // Accessible blue on Light passes.
        let ok_light = resolve_accent(
            AccentPreset::Default,
            true,
            Some(0x1f6cb0),
            ColorScheme::Light,
            &light,
        );
        assert_eq!(
            ok_light.status,
            AccentGuardStatus::ActiveOsAccent { rgb: 0x1f6cb0 }
        );
        assert_eq!(ok_light.palette.primary, 0x1f6cb0);

        // Pale yellow on Light fails contrast -> falls back to curated preset.
        let bad_light = resolve_accent(
            AccentPreset::Emerald,
            true,
            Some(0xffe066),
            ColorScheme::Light,
            &light,
        );
        assert!(matches!(
            bad_light.status,
            AccentGuardStatus::FallbackContrastRejected {
                preset: AccentPreset::Emerald,
                os_rgb: 0xffe066,
                ..
            }
        ));
        assert_eq!(
            bad_light.palette,
            preset_palette(AccentPreset::Emerald, false)
        );

        // Dark navy on Dark & OLED fails contrast -> falls back to curated preset.
        for (scheme, layers) in [(ColorScheme::Dark, &dark), (ColorScheme::Oled, &oled)] {
            let bad_dark =
                resolve_accent(AccentPreset::Violet, true, Some(0x1b2a4a), scheme, layers);
            assert!(matches!(
                bad_dark.status,
                AccentGuardStatus::FallbackContrastRejected {
                    preset: AccentPreset::Violet,
                    os_rgb: 0x1b2a4a,
                    ..
                }
            ));
            assert_eq!(bad_dark.palette, preset_palette(AccentPreset::Violet, true));
        }

        // Unavailable OS accent falls back cleanly with FallbackUnavailable.
        let missing = resolve_accent(AccentPreset::Rose, true, None, ColorScheme::Dark, &dark);
        assert_eq!(
            missing.status,
            AccentGuardStatus::FallbackUnavailable {
                preset: AccentPreset::Rose
            }
        );
        assert_eq!(missing.palette, preset_palette(AccentPreset::Rose, true));
    }
}
