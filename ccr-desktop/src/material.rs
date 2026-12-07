//! Window material resolution (DESIGN.md Elevation & Depth, R1 table).
//!
//! [`resolve`] is a pure function: system conditions plus the in-app
//! transparency preference decide one [`MaterialPlan`], which in turn decides
//! the window background, the root fill and the token chain together.
//!
//! This module is the only owner of `WindowBackgroundAppearance`. [`init`]
//! installs the process material once; [`refresh`] is the re-resolve entry
//! point for later preference or system changes.

mod root;
pub mod system;

use gpui_kit::{App, Global, WindowBackgroundAppearance};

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
    /// The frame-diagnostics `material` switch forced the opaque chain.
    DiagnosticsSkipMaterial,
}

impl MaterialReason {
    /// Whether a system condition (R1 rows 1–4) or the diagnostics switch
    /// forces an opaque window whatever the in-app preference says.
    pub fn overrides_preference(self) -> bool {
        matches!(
            self,
            Self::NotWindows
                | Self::BuildUnknown
                | Self::BuildBelowMica
                | Self::HighContrastUnknown
                | Self::HighContrast
                | Self::DirectCompositionDisabled
                | Self::DiagnosticsSkipMaterial
        )
    }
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

/// Apply the frame-diagnostics `material` switch after resolution: a Mica
/// decision becomes opaque; an opaque one keeps its real reason.
pub fn with_diagnostics(decision: MaterialDecision, skip_material: bool) -> MaterialDecision {
    if skip_material && decision.plan.is_mica() {
        MaterialDecision {
            plan: MaterialPlan::Opaque,
            reason: MaterialReason::DiagnosticsSkipMaterial,
        }
    } else {
        decision
    }
}

/// The window background GPUI paints behind the root for `plan`.
pub fn window_background(plan: MaterialPlan) -> WindowBackgroundAppearance {
    match plan {
        MaterialPlan::Mica => WindowBackgroundAppearance::MicaBackdrop,
        MaterialPlan::Opaque => WindowBackgroundAppearance::Opaque,
    }
}

/// The material installed in this process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaterialState {
    pub preference: TransparencyPreference,
    pub decision: MaterialDecision,
}

impl Global for MaterialState {}

/// The installed material, if [`init`] or [`install`] has run.
pub fn state(cx: &App) -> Option<MaterialState> {
    cx.try_global::<MaterialState>().copied()
}

/// The installed transparency preference; follows the system until one is installed.
pub fn preference(cx: &App) -> TransparencyPreference {
    state(cx).map(|state| state.preference).unwrap_or_default()
}

/// The installed plan; opaque until a material is installed.
pub fn plan(cx: &App) -> MaterialPlan {
    state(cx).map_or(MaterialPlan::Opaque, |state| state.decision.plan)
}

/// Fixed system conditions that replace the platform query.
#[derive(Clone, Copy)]
struct FixedSystem(SystemConditions);

impl Global for FixedSystem {}

/// Test seam: make every later [`decide`] read `conditions` instead of
/// querying the platform, so headless tests drive the R1 table independently
/// of the host. Not for production use.
#[doc(hidden)]
pub fn use_fixed_system(conditions: SystemConditions, cx: &mut App) {
    cx.set_global(FixedSystem(conditions));
}

/// Query the system, resolve `preference` and apply the diagnostics switch.
pub fn decide(preference: TransparencyPreference, cx: &App) -> MaterialDecision {
    let system = cx
        .try_global::<FixedSystem>()
        .map_or_else(system::query, |fixed| fixed.0);
    with_diagnostics(
        resolve(system, preference),
        crate::frame_diagnostics::skip_material(),
    )
}

/// Resolve `preference` and install the result before a window opens, so the
/// first frame already has the right background, root fill and tokens.
pub fn prepare(preference: TransparencyPreference, cx: &mut App) {
    install(decide(preference, cx), preference, cx);
}

/// Register the root fill and install the process material. Call once after
/// the Kit and the application theme are initialized, before opening windows.
pub fn init(cx: &mut App) {
    gpui_kit::base::Root::register_plugin(cx, root::MaterialRoot::new);
    prepare(TransparencyPreference::default(), cx);
}

/// Install `decision` as the process material and its token chain. Open
/// windows keep their background until [`refresh`] runs for them.
pub fn install(decision: MaterialDecision, preference: TransparencyPreference, cx: &mut App) {
    let changed = state(cx).is_none_or(|current| current.decision.plan != decision.plan);
    cx.set_global(MaterialState {
        preference,
        decision,
    });
    if changed {
        crate::theme::install_chain(cx);
    }
}

/// Re-query the system and re-resolve `preference` for an open window. The
/// window background, root fill and tokens change together, and only when the
/// plan changes.
pub fn refresh(
    preference: TransparencyPreference,
    window: &mut gpui_kit::Window,
    cx: &mut App,
) -> MaterialDecision {
    let previous = plan(cx);
    let decision = decide(preference, cx);
    install(decision, preference, cx);
    if decision.plan != previous {
        // Opaque 分支不会回写 DWM 背板类型；不透明时根节点铺实色 window-bg 覆盖。
        window.set_background_appearance(window_background(decision.plan));
        window.refresh();
    }
    decision
}

#[cfg(test)]
mod tests {
    use super::{
        MaterialDecision, MaterialPlan, MaterialReason, SystemConditions, TransparencyPreference,
        direct_composition_disabled, effective_os_build, resolve, window_background,
        with_diagnostics,
    };
    use gpui_kit::WindowBackgroundAppearance;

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

    #[test]
    fn diagnostics_material_switch_forces_the_opaque_plan_after_resolution() {
        let mica = resolve(capable(), TransparencyPreference::FollowSystem);
        assert_eq!(mica.plan, MaterialPlan::Mica);
        // 未开启开关时原样保留解析结果（包括原因）。
        assert_eq!(with_diagnostics(mica, false), mica);
        assert_eq!(
            with_diagnostics(mica, true),
            MaterialDecision {
                plan: MaterialPlan::Opaque,
                reason: MaterialReason::DiagnosticsSkipMaterial,
            }
        );
        // 已是不透明时保留真实原因，便于诊断输出解释窗口为何不透明。
        let opaque = resolve(capable(), TransparencyPreference::Off);
        assert_eq!(with_diagnostics(opaque, true), opaque);
    }

    #[test]
    fn only_system_rows_and_diagnostics_override_the_preference() {
        let overriding = [
            MaterialReason::NotWindows,
            MaterialReason::BuildUnknown,
            MaterialReason::BuildBelowMica,
            MaterialReason::HighContrastUnknown,
            MaterialReason::HighContrast,
            MaterialReason::DirectCompositionDisabled,
            MaterialReason::DiagnosticsSkipMaterial,
        ];
        for reason in overriding {
            assert!(reason.overrides_preference(), "{reason:?}");
        }
        // 第 5–9 行由用户的选择（或其跟随的系统开关）决定，不算“强制”。
        for reason in [
            MaterialReason::AppOff,
            MaterialReason::AppOn,
            MaterialReason::SystemTransparencyOff,
            MaterialReason::SystemTransparencyOn,
            MaterialReason::SystemTransparencyUnknown,
        ] {
            assert!(!reason.overrides_preference(), "{reason:?}");
        }
    }

    #[test]
    fn window_background_follows_the_plan() {
        assert_eq!(
            window_background(MaterialPlan::Mica),
            WindowBackgroundAppearance::MicaBackdrop
        );
        assert_eq!(
            window_background(MaterialPlan::Opaque),
            WindowBackgroundAppearance::Opaque
        );
    }
}
