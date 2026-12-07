//! Window material resolution (DESIGN.md Elevation & Depth, R1 table).
//!
//! [`resolve`] is a pure function: system conditions plus the in-app
//! transparency preference decide one [`MaterialPlan`], which in turn decides
//! the window background, the root fill and the token chain together.

pub mod system;

/// First Windows build whose DWM supports `DWMWA_SYSTEMBACKDROP_TYPE`
/// (Windows 11 22H2).
pub const MICA_MIN_BUILD: u32 = 22621;

/// In-app "window transparency" preference.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TransparencyPreference {
    /// Follow the system transparency-effects switch.
    #[default]
    FollowSystem,
    /// Allow Mica whenever the system can render it.
    On,
    /// Always paint an opaque window.
    Off,
}

/// System facts read by the platform adapter. `None` means the query failed
/// or the value could not be read; every unknown resolves to an opaque window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemConditions {
    /// Whether the process runs on Windows (Mica exists nowhere else).
    pub windows: bool,
    /// OS build number from `RtlGetVersion`.
    pub os_build: Option<u32>,
    /// `SPI_GETHIGHCONTRAST` `HCF_HIGHCONTRASTON`.
    pub high_contrast: Option<bool>,
    /// `GPUI_DISABLE_DIRECT_COMPOSITION` is set to `1` or `true`.
    pub direct_composition_disabled: bool,
    /// `UISettings.AdvancedEffectsEnabled`.
    pub transparency_effects: Option<bool>,
}

impl SystemConditions {
    /// Conditions of a non-Windows platform; always resolves to opaque.
    pub const fn other_platform() -> Self {
        Self {
            windows: false,
            os_build: None,
            high_contrast: None,
            direct_composition_disabled: false,
            transparency_effects: None,
        }
    }
}

/// GPUI's switch that renders through a window swap chain instead of DirectComposition.
pub const DISABLE_DIRECT_COMPOSITION_ENV: &str = "GPUI_DISABLE_DIRECT_COMPOSITION";

/// Debug-only override of the OS build number, used to exercise the opaque fallback.
pub const DEBUG_OS_BUILD_ENV: &str = "CCR_GPUI_DEBUG_OS_BUILD";

/// Whether [`DISABLE_DIRECT_COMPOSITION_ENV`] disables DirectComposition, with
/// GPUI's own reading (`1` or `true`).
pub fn direct_composition_disabled(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|value| value == "1" || value == "true")
}

/// The build number the resolver sees. [`DEBUG_OS_BUILD_ENV`] only applies when
/// `debug_build` is true (`cfg!(debug_assertions)`); release builds ignore it.
pub fn effective_os_build(
    queried: Option<u32>,
    override_value: Option<&std::ffi::OsStr>,
    debug_build: bool,
) -> Option<u32> {
    let forced = override_value
        .filter(|_| debug_build)
        .and_then(|value| value.to_str())
        .and_then(|value| value.trim().parse::<u32>().ok());
    forced.or(queried)
}

/// The window material the application paints.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MaterialPlan {
    /// Solid `window-bg` root and the `opaque()` token chain.
    #[default]
    Opaque,
    /// `MicaBackdrop`, a transparent root and the translucent token chain.
    Mica,
}

impl MaterialPlan {
    pub fn is_mica(self) -> bool {
        self == Self::Mica
    }
}

/// Which R1 row decided the plan; lets a settings page explain an opaque window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaterialReason {
    NotWindows,
    BuildUnknown,
    BuildBelowMica,
    HighContrastUnknown,
    HighContrast,
    DirectCompositionDisabled,
    AppOff,
    AppOn,
    SystemTransparencyOff,
    SystemTransparencyOn,
    SystemTransparencyUnknown,
}

/// A resolved plan and the rule that produced it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaterialDecision {
    pub plan: MaterialPlan,
    pub reason: MaterialReason,
}

/// Resolve the window material with the R1 table; the first matching row wins.
pub fn resolve(system: SystemConditions, preference: TransparencyPreference) -> MaterialDecision {
    use MaterialPlan::Opaque;
    use MaterialReason as Why;
    let (plan, reason) = if !system.windows {
        (Opaque, Why::NotWindows)
    } else if let Some(build) = system.os_build {
        if build < MICA_MIN_BUILD {
            (Opaque, Why::BuildBelowMica)
        } else {
            resolve_capable_windows(system, preference)
        }
    } else {
        (Opaque, Why::BuildUnknown)
    };
    MaterialDecision { plan, reason }
}

/// R1 第 3 行起：构建号已满足 Mica 门槛。
fn resolve_capable_windows(
    system: SystemConditions,
    preference: TransparencyPreference,
) -> (MaterialPlan, MaterialReason) {
    use MaterialPlan::{Mica, Opaque};
    use MaterialReason as Why;
    match (system.high_contrast, system.direct_composition_disabled) {
        (None, _) => (Opaque, Why::HighContrastUnknown),
        (Some(true), _) => (Opaque, Why::HighContrast),
        // DirectComposition 关闭时透明区域显示为黑色，任何偏好都不能请求 Mica。
        (Some(false), true) => (Opaque, Why::DirectCompositionDisabled),
        (Some(false), false) => match (preference, system.transparency_effects) {
            (TransparencyPreference::Off, _) => (Opaque, Why::AppOff),
            (TransparencyPreference::On, _) => (Mica, Why::AppOn),
            (TransparencyPreference::FollowSystem, Some(false)) => {
                (Opaque, Why::SystemTransparencyOff)
            }
            (TransparencyPreference::FollowSystem, Some(true)) => (Mica, Why::SystemTransparencyOn),
            (TransparencyPreference::FollowSystem, None) => {
                (Opaque, Why::SystemTransparencyUnknown)
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MaterialDecision, MaterialPlan, MaterialReason, SystemConditions, TransparencyPreference,
        direct_composition_disabled, effective_os_build, resolve,
    };

    /// 一台满足全部条件的 Windows 11 主机；各用例只改动被测的那一项。
    fn capable() -> SystemConditions {
        SystemConditions {
            windows: true,
            os_build: Some(26100),
            high_contrast: Some(false),
            direct_composition_disabled: false,
            transparency_effects: Some(true),
        }
    }

    fn decided(plan: MaterialPlan, reason: MaterialReason) -> MaterialDecision {
        MaterialDecision { plan, reason }
    }

    const ALL_PREFERENCES: [TransparencyPreference; 3] = [
        TransparencyPreference::FollowSystem,
        TransparencyPreference::On,
        TransparencyPreference::Off,
    ];

    #[test]
    fn direct_composition_switch_matches_gpui_values() {
        use std::ffi::OsStr;
        for (value, disabled) in [
            (None, false),
            (Some("1"), true),
            (Some("true"), true),
            (Some("0"), false),
            (Some("false"), false),
            (Some("TRUE"), false),
            (Some(""), false),
        ] {
            assert_eq!(
                direct_composition_disabled(value.map(OsStr::new)),
                disabled,
                "{value:?}"
            );
        }
    }

    #[test]
    fn os_build_override_applies_only_to_debug_builds() {
        use std::ffi::OsStr;
        let fallback = Some(OsStr::new("19045"));
        assert_eq!(effective_os_build(Some(26100), fallback, true), Some(19045));
        assert_eq!(
            effective_os_build(Some(26100), fallback, false),
            Some(26100)
        );
        assert_eq!(effective_os_build(None, fallback, false), None);
        // 读不到或格式不对的覆盖值不改变真实查询结果。
        assert_eq!(
            effective_os_build(Some(26100), Some(OsStr::new("abc")), true),
            Some(26100)
        );
        assert_eq!(effective_os_build(Some(26100), None, true), Some(26100));
        // 覆盖值可以模拟“查询失败”以外的任何构建号，包括门槛本身。
        assert_eq!(
            effective_os_build(None, Some(OsStr::new(" 22621 ")), true),
            Some(22621)
        );
    }

    #[test]
    fn row_1_non_windows_is_always_opaque() {
        for preference in ALL_PREFERENCES {
            assert_eq!(
                resolve(SystemConditions::other_platform(), preference),
                decided(MaterialPlan::Opaque, MaterialReason::NotWindows)
            );
            // 其他平台即使报告了“看起来可用”的数值也不开 Mica。
            let pretend = SystemConditions {
                windows: false,
                ..capable()
            };
            assert_eq!(
                resolve(pretend, preference).plan,
                MaterialPlan::Opaque,
                "{preference:?}"
            );
        }
    }

    #[test]
    fn row_2_build_below_22621_or_unknown_is_opaque() {
        for preference in ALL_PREFERENCES {
            for build in [19045, 22000, 22620] {
                let system = SystemConditions {
                    os_build: Some(build),
                    ..capable()
                };
                assert_eq!(
                    resolve(system, preference),
                    decided(MaterialPlan::Opaque, MaterialReason::BuildBelowMica),
                    "build {build} {preference:?}"
                );
            }
            let unknown = SystemConditions {
                os_build: None,
                ..capable()
            };
            assert_eq!(
                resolve(unknown, preference),
                decided(MaterialPlan::Opaque, MaterialReason::BuildUnknown)
            );
        }
        // 22621 正好是门槛，可以开启。
        let threshold = SystemConditions {
            os_build: Some(22621),
            ..capable()
        };
        assert_eq!(
            resolve(threshold, TransparencyPreference::FollowSystem).plan,
            MaterialPlan::Mica
        );
    }

    #[test]
    fn row_3_high_contrast_on_or_unreadable_is_opaque() {
        for preference in ALL_PREFERENCES {
            let on = SystemConditions {
                high_contrast: Some(true),
                ..capable()
            };
            assert_eq!(
                resolve(on, preference),
                decided(MaterialPlan::Opaque, MaterialReason::HighContrast)
            );
            let unknown = SystemConditions {
                high_contrast: None,
                ..capable()
            };
            assert_eq!(
                resolve(unknown, preference),
                decided(MaterialPlan::Opaque, MaterialReason::HighContrastUnknown)
            );
        }
    }

    #[test]
    fn row_4_disabled_direct_composition_is_opaque_even_when_the_app_allows_it() {
        for preference in ALL_PREFERENCES {
            let system = SystemConditions {
                direct_composition_disabled: true,
                ..capable()
            };
            assert_eq!(
                resolve(system, preference),
                decided(
                    MaterialPlan::Opaque,
                    MaterialReason::DirectCompositionDisabled
                )
            );
        }
    }

    #[test]
    fn row_5_app_off_is_opaque_whatever_the_system_allows() {
        for transparency_effects in [Some(true), Some(false), None] {
            let system = SystemConditions {
                transparency_effects,
                ..capable()
            };
            assert_eq!(
                resolve(system, TransparencyPreference::Off),
                decided(MaterialPlan::Opaque, MaterialReason::AppOff)
            );
        }
    }

    #[test]
    fn row_6_app_on_is_mica_whatever_the_system_switch_says() {
        for transparency_effects in [Some(true), Some(false), None] {
            let system = SystemConditions {
                transparency_effects,
                ..capable()
            };
            assert_eq!(
                resolve(system, TransparencyPreference::On),
                decided(MaterialPlan::Mica, MaterialReason::AppOn)
            );
        }
    }

    #[test]
    fn rows_7_to_9_follow_the_system_transparency_switch() {
        for (transparency_effects, expected) in [
            (
                Some(false),
                decided(MaterialPlan::Opaque, MaterialReason::SystemTransparencyOff),
            ),
            (
                Some(true),
                decided(MaterialPlan::Mica, MaterialReason::SystemTransparencyOn),
            ),
            (
                None,
                decided(
                    MaterialPlan::Opaque,
                    MaterialReason::SystemTransparencyUnknown,
                ),
            ),
        ] {
            let system = SystemConditions {
                transparency_effects,
                ..capable()
            };
            assert_eq!(
                resolve(system, TransparencyPreference::FollowSystem),
                expected
            );
        }
    }

    #[test]
    fn earlier_rows_win_over_later_ones() {
        // 构建号过低优先于高对比度与 DirectComposition。
        let everything_wrong = SystemConditions {
            windows: true,
            os_build: Some(22000),
            high_contrast: Some(true),
            direct_composition_disabled: true,
            transparency_effects: Some(false),
        };
        assert_eq!(
            resolve(everything_wrong, TransparencyPreference::On).reason,
            MaterialReason::BuildBelowMica
        );
        // 高对比度优先于 DirectComposition 与应用偏好。
        let contrast_and_dcomp = SystemConditions {
            high_contrast: Some(true),
            direct_composition_disabled: true,
            ..capable()
        };
        assert_eq!(
            resolve(contrast_and_dcomp, TransparencyPreference::On).reason,
            MaterialReason::HighContrast
        );
        assert_eq!(MaterialPlan::default(), MaterialPlan::Opaque);
        assert_eq!(
            TransparencyPreference::default(),
            TransparencyPreference::FollowSystem
        );
    }
}
