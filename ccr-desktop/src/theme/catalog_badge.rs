//! Deterministic Fluent soft-hue initial badges for the check-in provider catalog.
//!
//! 仅在本地根据提供商 ID 或名称做确定性哈希，从 6 组柔和色调中选色，
//! 不发起任何网络请求，并将底色与边框预合成到 `sheet-solid`，保证不叠玻璃。
use super::{ColorScheme, accent, over, palette_for};
use gpui_kit::{App, Hsla, rgb};

/// Number of curated soft-hue badge slots.
pub const SLOT_COUNT: usize = 6;

/// Opaque colors for one provider initial badge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CatalogBadgeColors {
    pub bg: Hsla,
    pub edge: Hsla,
    pub ink: Hsla,
    pub bg_rgb: u32,
    pub edge_rgb: u32,
    pub ink_rgb: u32,
}

/// Extract a single display initial for a provider name without network calls.
pub fn badge_initials(name: &str) -> String {
    let trimmed = name.trim();
    match trimmed.chars().next() {
        Some(ch) if ch.is_ascii_alphabetic() => ch.to_ascii_uppercase().to_string(),
        Some(ch) => ch.to_string(),
        None => "?".to_owned(),
    }
}

/// Stable FNV-1a slot selection keyed on provider ID (or name when ID is blank).
pub fn slot_for(id: &str, name: &str) -> usize {
    let seed = if id.trim().is_empty() {
        name.trim()
    } else {
        id.trim()
    };
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in seed.bytes().map(|b| b.to_ascii_lowercase()) {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    (hash as usize) % SLOT_COUNT
}

/// Compute opaque badge colors for one slot under `scheme` (Light, Dark, or OLED).
pub fn colors_for_slot(slot: usize, scheme: ColorScheme) -> CatalogBadgeColors {
    // 6 组对齐 Fluent Native Glass 的柔和色调：(tint, light_ink, dark_ink)。
    const SLOTS: [(u32, u32, u32); SLOT_COUNT] = [
        (0x3b82f6, 0x17488a, 0x9ecaff), // Fluent 柔蓝
        (0x14b8a6, 0x0f5752, 0x7ce6d8), // 青玉绿
        (0x8b5cf6, 0x4c288f, 0xc9b5ff), // 柔和紫罗兰
        (0xd97706, 0x7c3a04, 0xfcd08a), // 暖琥珀
        (0xe11d48, 0x8f1838, 0xffa8bd), // 柔和玫瑰
        (0x64748b, 0x334155, 0xc6d1df), // 石板灰蓝
    ];
    let (tint, light_ink, dark_ink) = SLOTS[slot % SLOT_COUNT];
    compose_slot(tint, light_ink, dark_ink, scheme)
}

/// Compute deterministic badge colors for a catalog provider under `scheme`.
pub fn colors_for(id: &str, name: &str, scheme: ColorScheme) -> CatalogBadgeColors {
    colors_for_slot(slot_for(id, name), scheme)
}

/// Compute deterministic badge colors for the active window theme scheme.
pub fn catalog_badge(id: &str, name: &str, cx: &App) -> CatalogBadgeColors {
    colors_for(id, name, super::color_scheme(cx))
}

fn compose_slot(
    tint: u32,
    light_ink: u32,
    dark_ink: u32,
    scheme: ColorScheme,
) -> CatalogBadgeColors {
    let surface = palette_for(
        scheme,
        accent::preset_palette(super::AccentPreset::Default, scheme.is_dark()),
    )
    .surface;
    let (fill_alpha, edge_alpha, ink_rgb) = match scheme {
        ColorScheme::Light => (0.14, 0.28, light_ink),
        ColorScheme::Dark => (0.20, 0.34, dark_ink),
        ColorScheme::Oled => (0.22, 0.38, dark_ink),
    };
    let bg_rgb = over(surface, tint, fill_alpha);
    let edge_rgb = over(surface, tint, edge_alpha);
    CatalogBadgeColors {
        bg: rgb(bg_rgb).into(),
        edge: rgb(edge_rgb).into(),
        ink: rgb(ink_rgb).into(),
        bg_rgb,
        edge_rgb,
        ink_rgb,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_selection_is_deterministic_case_insensitive_and_uses_all_six_slots() {
        assert_eq!(
            slot_for("builtin-anyrouter", "AnyRouter"),
            slot_for("BUILTIN-ANYROUTER", "Renamed")
        );
        assert_eq!(slot_for("   ", "Demo Site"), slot_for("", "demo site"));
        let covered: std::collections::BTreeSet<usize> = (0..64)
            .map(|i| slot_for(&format!("builtin-site-{i}"), "Site"))
            .collect();
        assert_eq!(covered.len(), SLOT_COUNT);
    }

    #[test]
    fn badge_initials_uppercases_ascii_and_preserves_cjk_or_fallback() {
        assert_eq!(badge_initials("anyrouter"), "A");
        assert_eq!(badge_initials("  星辰中转"), "星");
        assert_eq!(badge_initials("   "), "?");
    }

    #[test]
    fn all_six_slots_meet_wcag_aa_on_light_dark_and_oled() {
        for scheme in [ColorScheme::Light, ColorScheme::Dark, ColorScheme::Oled] {
            let surface = palette_for(
                scheme,
                accent::preset_palette(super::super::AccentPreset::Default, scheme.is_dark()),
            )
            .surface;
            for slot in 0..SLOT_COUNT {
                let c = colors_for_slot(slot, scheme);
                let ratio =
                    accent::contrast(accent::channels(c.ink_rgb), accent::channels(c.bg_rgb));
                assert!(
                    ratio >= 4.5,
                    "slot {slot} on {scheme:?}: contrast {ratio:.2}:1 < 4.5:1 (ink=#{:06x}, bg=#{:06x})",
                    c.ink_rgb,
                    c.bg_rgb
                );
                assert_ne!(
                    c.bg_rgb, surface,
                    "slot {slot} on {scheme:?} must tint away from reading surface"
                );
                assert!(
                    (c.bg.a - 1.0).abs() < f32::EPSILON
                        && (c.edge.a - 1.0).abs() < f32::EPSILON
                        && (c.ink.a - 1.0).abs() < f32::EPSILON,
                    "slot {slot} on {scheme:?} must remain opaque"
                );
            }
        }
    }
}
