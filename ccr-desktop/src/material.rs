//! Cross-platform window material resolution (DESIGN.md Elevation & Depth).
//!
//! [`resolve`] is a pure function: system conditions plus a [`MaterialRequest`]
//! decide one [`MaterialDecision`], which owns the window background, root fill,
//! translucent-vs-opaque token chain, and Windows DWM transition actions.
//!
//! This module is the only owner of `WindowBackgroundAppearance` and DWM
//! backdrop/corner calls. [`init`] installs the process material once;
//! [`refresh`] is the re-resolve entry point for preference or system changes.

pub mod dwm;
mod root;
pub mod system;

use gpui_kit::{App, Global, WindowBackgroundAppearance};

/// First Windows build whose DWM supports `DWMWA_SYSTEMBACKDROP_TYPE`
/// (Windows 11 22H2).
pub const MICA_MIN_BUILD: u32 = 22621;

/// First Windows 10 build supporting opt-in Acrylic (`1809`).
pub const WIN10_ACRYLIC_MIN_BUILD: u32 = 17763;

/// Host operating system family observed by the platform adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlatformKind {
    Windows,
    MacOs,
    Linux,
    Other,
}

/// Capability tier derived strictly from [`SystemConditions`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OsTier {
    /// Windows 11 22H2+ (`build >= 22621`): Mica, Mica Alt, Acrylic, Solid.
    Windows11,
    /// Windows 10 1809+ (`17763..22621`): Solid (default), opt-in Acrylic.
    Windows10,
    /// Windows build unknown or below `17763`: Solid only.
    WindowsLegacy,
    /// macOS: Vibrancy (NSVisualEffectView via GPUI `Blurred`) or Solid.
    MacOs,
    /// Linux: Solid only.
    Linux,
    /// Any other host: Solid only.
    Other,
}

/// User-selected window backdrop preference (persisted as `"backdrop"`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackdropPreference {
    Mica,
    MicaAlt,
    Acrylic,
    Vibrancy,
    Solid,
}

impl BackdropPreference {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Mica => "mica",
            Self::MicaAlt => "mica_alt",
            Self::Acrylic => "acrylic",
            Self::Vibrancy => "vibrancy",
            Self::Solid => "solid",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "mica" => Some(Self::Mica),
            "mica_alt" => Some(Self::MicaAlt),
            "acrylic" => Some(Self::Acrylic),
            "vibrancy" => Some(Self::Vibrancy),
            "solid" => Some(Self::Solid),
            _ => None,
        }
    }
}

/// In-app "window transparency" preference (retained for legacy migration &
/// system-transparency override semantics).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TransparencyPreference {
    /// Follow the system transparency-effects switch.
    #[default]
    FollowSystem,
    /// Allow native translucency whenever the host supports it.
    On,
    /// Always paint a solid window.
    Off,
}

/// Full preference inputs consumed by [`resolve`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MaterialRequest {
    /// Explicit backdrop choice; `None` selects the host tier default.
    pub backdrop: Option<BackdropPreference>,
    /// Legacy/policy transparency switch (`FollowSystem`, `On`, `Off`).
    pub transparency: TransparencyPreference,
    /// When `Solid` is active on Windows 11, request an opaque swap chain for
    /// ClearType subpixel text instead of the zero-flicker instant-Mica cover.
    pub solid_cleartype: bool,
    /// Active OLED pure-black theme (`theme = "black"`): forces opaque `#000000`.
    pub oled_pure_black: bool,
}

/// System facts read by the platform adapter. `None` means the query failed
/// or is unavailable; unknown security/accessibility flags resolve to opaque.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemConditions {
    pub platform: PlatformKind,
    /// Windows OS build number from `RtlGetVersion`.
    pub os_build: Option<u32>,
    /// Windows `SPI_GETHIGHCONTRAST` or macOS `accessibilityDisplayShouldIncreaseContrast`.
    pub high_contrast: Option<bool>,
    /// `GPUI_DISABLE_DIRECT_COMPOSITION` is set to `1` or `true` (Windows only).
    pub direct_composition_disabled: bool,
    /// Windows `UISettings.AdvancedEffectsEnabled` (or inverse of macOS reduce-transparency).
    pub transparency_effects: Option<bool>,
    /// macOS `accessibilityDisplayShouldReduceTransparency` (or inverse of Windows transparency).
    pub reduce_transparency: Option<bool>,
    /// Windows `!SPI_GETCLIENTAREAANIMATION` or macOS `accessibilityDisplayShouldReduceMotion`.
    pub reduce_motion: Option<bool>,
}

impl SystemConditions {
    /// Conditions of a non-Windows/macOS/Linux host; always resolves to opaque.
    pub const fn other_platform() -> Self {
        Self {
            platform: PlatformKind::Other,
            os_build: None,
            high_contrast: None,
            direct_composition_disabled: false,
            transparency_effects: None,
            reduce_transparency: None,
            reduce_motion: None,
        }
    }

    /// Conditions of a Linux desktop host; always resolves to opaque.
    pub const fn linux() -> Self {
        Self {
            platform: PlatformKind::Linux,
            ..Self::other_platform()
        }
    }

    /// Conditions of a macOS host with explicit accessibility flags.
    pub const fn macos(
        high_contrast: Option<bool>,
        reduce_transparency: Option<bool>,
        reduce_motion: Option<bool>,
    ) -> Self {
        let transparency_effects = match reduce_transparency {
            Some(reduced) => Some(!reduced),
            None => None,
        };
        Self {
            platform: PlatformKind::MacOs,
            os_build: None,
            high_contrast,
            direct_composition_disabled: false,
            transparency_effects,
            reduce_transparency,
            reduce_motion,
        }
    }

    /// Derive the host OS capability tier.
    pub const fn os_tier(self) -> OsTier {
        match self.platform {
            PlatformKind::Windows => match self.os_build {
                Some(build) if build >= MICA_MIN_BUILD => OsTier::Windows11,
                Some(build) if build >= WIN10_ACRYLIC_MIN_BUILD => OsTier::Windows10,
                _ => OsTier::WindowsLegacy,
            },
            PlatformKind::MacOs => OsTier::MacOs,
            PlatformKind::Linux => OsTier::Linux,
            PlatformKind::Other => OsTier::Other,
        }
    }
}

/// GPUI's switch that renders through a window swap chain instead of DirectComposition.
pub const DISABLE_DIRECT_COMPOSITION_ENV: &str = "GPUI_DISABLE_DIRECT_COMPOSITION";

/// Debug-only override of the OS build number, used to exercise fallback tiers.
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

/// Backdrops that the UI may present for `tier` (in display order).
pub const fn available_backdrops(tier: OsTier) -> &'static [BackdropPreference] {
    match tier {
        OsTier::Windows11 => &[
            BackdropPreference::Mica,
            BackdropPreference::MicaAlt,
            BackdropPreference::Acrylic,
            BackdropPreference::Solid,
        ],
        OsTier::Windows10 => &[BackdropPreference::Solid, BackdropPreference::Acrylic],
        OsTier::WindowsLegacy | OsTier::Linux | OsTier::Other => &[BackdropPreference::Solid],
        OsTier::MacOs => &[BackdropPreference::Vibrancy, BackdropPreference::Solid],
    }
}

/// Default backdrop when the user has not persisted a host-compatible choice.
pub const fn default_backdrop(tier: OsTier) -> BackdropPreference {
    match tier {
        OsTier::Windows11 => BackdropPreference::Mica,
        OsTier::Windows10 | OsTier::WindowsLegacy | OsTier::Linux | OsTier::Other => {
            BackdropPreference::Solid
        }
        OsTier::MacOs => BackdropPreference::Vibrancy,
    }
}

/// The window material plan the application executes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MaterialPlan {
    /// Opaque window (`WindowBackgroundAppearance::Opaque`), solid `window-bg`
    /// root, and the pre-composited `opaque()` token chain.
    #[default]
    Opaque,
    /// Windows 11 instant-toggle Solid: retains `MicaBackdrop` behind a solid
    /// `window-bg` root and `opaque()` token chain so toggling back to Mica
    /// avoids a swap-chain flash (disabled when `solid_cleartype` is enabled).
    SolidInstantMica,
    /// Windows 11 `MicaBackdrop`, transparent root, translucent token chain.
    Mica,
    /// Windows 11 `MicaAltBackdrop`, transparent root, translucent token chain.
    MicaAlt,
    /// Windows 10/11 `Blurred` (Acrylic), transparent root, translucent tokens.
    Acrylic,
    /// macOS `Blurred` (NSVisualEffectView Vibrancy), transparent root, translucent tokens.
    Vibrancy,
}

impl MaterialPlan {
    /// Whether this plan paints any translucent window backdrop (`Mica`,
    /// `MicaAlt`, `Acrylic`, or `Vibrancy`).
    pub const fn uses_transparent_root(self) -> bool {
        matches!(
            self,
            Self::Mica | Self::MicaAlt | Self::Acrylic | Self::Vibrancy
        )
    }

    /// Whether the translucent layer token chain should be installed.
    pub const fn uses_translucent_tokens(self) -> bool {
        self.uses_transparent_root()
    }

    /// Whether the ground under translucent layers has a luminance fixed by the
    /// system (Mica) or by the app (opaque), so ink can be chosen for it.
    ///
    /// `Blurred` gives no such guarantee. Windows Acrylic is requested with a
    /// 1/255 tint, and the macOS engine strips the tint layer from its
    /// `NSVisualEffectView`; both show whatever is behind the window.
    pub const fn has_fixed_luminance(self) -> bool {
        !matches!(self, Self::Acrylic | Self::Vibrancy)
    }

    /// Whether the active plan is a Mica family backdrop (`Mica` or `MicaAlt`).
    pub const fn is_mica(self) -> bool {
        matches!(self, Self::Mica | Self::MicaAlt)
    }

    /// Stable English diagnostic label for this plan.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Opaque => "Opaque",
            Self::SolidInstantMica => "Solid (Instant Mica)",
            Self::Mica => "Mica",
            Self::MicaAlt => "Mica Alt",
            Self::Acrylic => "Acrylic",
            Self::Vibrancy => "Vibrancy",
        }
    }
}

/// Structured rule explaining why [`resolve`] produced a [`MaterialPlan`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaterialReason {
    HighContrast,
    HighContrastUnknown,
    OledPureBlack,
    DirectCompositionDisabled,
    ReduceTransparency,
    SystemTransparencyOff,
    SystemTransparencyUnknown,
    NotSupportedOs,
    BuildUnknown,
    BuildBelowBackdrop,
    AppOff,
    AppSolid,
    AppSolidClearType,
    AppOn,
    AppMica,
    AppMicaAlt,
    AppAcrylic,
    AppVibrancy,
    SystemTransparencyOn,
    IncompatibleBackdropFallback,
    /// The frame-diagnostics `material` switch forced the opaque chain.
    DiagnosticsSkipMaterial,
}

impl MaterialReason {
    /// Whether an unconditional system/theme condition or diagnostics flag
    /// overrides the user's backdrop preference.
    pub const fn overrides_preference(self) -> bool {
        matches!(
            self,
            Self::HighContrast
                | Self::HighContrastUnknown
                | Self::OledPureBlack
                | Self::DirectCompositionDisabled
                | Self::ReduceTransparency
                | Self::NotSupportedOs
                | Self::BuildUnknown
                | Self::BuildBelowBackdrop
                | Self::DiagnosticsSkipMaterial
        )
    }
}

/// A resolved material plan plus transition flags and host diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaterialDecision {
    pub tier: OsTier,
    pub plan: MaterialPlan,
    pub reason: MaterialReason,
    pub requested: BackdropPreference,
    pub uses_transparent_root: bool,
    pub uses_translucent_tokens: bool,
    pub restore_default_corners: bool,
    pub clear_dwm_backdrop: bool,
}

impl MaterialDecision {
    fn new(
        tier: OsTier,
        plan: MaterialPlan,
        reason: MaterialReason,
        requested: BackdropPreference,
    ) -> Self {
        Self {
            tier,
            plan,
            reason,
            requested,
            uses_transparent_root: plan.uses_transparent_root(),
            uses_translucent_tokens: plan.uses_translucent_tokens(),
            restore_default_corners: false,
            clear_dwm_backdrop: false,
        }
    }
}

/// Compute Windows DWM cleanup flags when transitioning between two plans.
///
/// Returns `(clear_dwm_backdrop, restore_default_corners)`.
pub const fn plan_transition(previous: MaterialPlan, next: MaterialPlan) -> (bool, bool) {
    let leaving_mica_family = matches!(
        previous,
        MaterialPlan::Mica | MaterialPlan::MicaAlt | MaterialPlan::SolidInstantMica
    );
    let clear_dwm_backdrop = (leaving_mica_family
        && matches!(next, MaterialPlan::Acrylic | MaterialPlan::Opaque))
        || (matches!(previous, MaterialPlan::Acrylic) && matches!(next, MaterialPlan::Opaque));
    let restore_default_corners =
        matches!(previous, MaterialPlan::Acrylic) && !matches!(next, MaterialPlan::Acrylic);
    (clear_dwm_backdrop, restore_default_corners)
}

/// Resolve the window material following strict precedence:
/// `HighContrast > OledPureBlack > DirectCompositionDisabled (Win) >
/// ReduceTransparency / AppOff > OsCapability > UserChoice`.
pub fn resolve(system: SystemConditions, request: MaterialRequest) -> MaterialDecision {
    use MaterialPlan::{Acrylic, Mica, MicaAlt, Opaque, SolidInstantMica, Vibrancy};
    use MaterialReason as Why;

    let tier = system.os_tier();
    let requested = request.backdrop.unwrap_or_else(|| default_backdrop(tier));

    // 1. 高对比度（无条件覆盖，Windows / macOS 读取失败同样保守退回实色）。
    if system.high_contrast == Some(true) {
        return MaterialDecision::new(tier, Opaque, Why::HighContrast, requested);
    }
    if matches!(system.platform, PlatformKind::Windows | PlatformKind::MacOs)
        && system.high_contrast.is_none()
    {
        return MaterialDecision::new(tier, Opaque, Why::HighContrastUnknown, requested);
    }

    // 2. OLED 纯黑主题强制不透明 #000000，不叠加半透明背板。
    if request.oled_pure_black {
        return MaterialDecision::new(tier, Opaque, Why::OledPureBlack, requested);
    }

    // 3. DirectComposition 关闭时透明区域会渲染为黑底（仅 Windows）。
    if system.platform == PlatformKind::Windows && system.direct_composition_disabled {
        return MaterialDecision::new(tier, Opaque, Why::DirectCompositionDisabled, requested);
    }

    // 4. 系统/应用内减弱透明度。
    if system.platform == PlatformKind::MacOs {
        match system.reduce_transparency {
            Some(true) => {
                return MaterialDecision::new(tier, Opaque, Why::ReduceTransparency, requested);
            }
            None => {
                return MaterialDecision::new(
                    tier,
                    Opaque,
                    Why::SystemTransparencyUnknown,
                    requested,
                );
            }
            Some(false) => {}
        }
    }
    if request.transparency == TransparencyPreference::Off {
        let can_keep_mica = tier == OsTier::Windows11
            && system.transparency_effects == Some(true)
            && !request.solid_cleartype;
        let (plan, reason) = if can_keep_mica {
            (SolidInstantMica, Why::AppOff)
        } else if tier == OsTier::Windows11 && request.solid_cleartype {
            (Opaque, Why::AppSolidClearType)
        } else {
            (Opaque, Why::AppOff)
        };
        return MaterialDecision::new(tier, plan, reason, requested);
    }
    if system.platform == PlatformKind::Windows
        && request.transparency == TransparencyPreference::FollowSystem
    {
        match system.transparency_effects {
            Some(false) => {
                return MaterialDecision::new(tier, Opaque, Why::SystemTransparencyOff, requested);
            }
            None => {
                return MaterialDecision::new(
                    tier,
                    Opaque,
                    Why::SystemTransparencyUnknown,
                    requested,
                );
            }
            Some(true) => {}
        }
    }

    // 5. OS 能力上限。
    match system.platform {
        PlatformKind::Linux | PlatformKind::Other => {
            return MaterialDecision::new(tier, Opaque, Why::NotSupportedOs, requested);
        }
        PlatformKind::Windows => match system.os_build {
            None => return MaterialDecision::new(tier, Opaque, Why::BuildUnknown, requested),
            Some(build) if build < WIN10_ACRYLIC_MIN_BUILD => {
                return MaterialDecision::new(tier, Opaque, Why::BuildBelowBackdrop, requested);
            }
            Some(_) => {}
        },
        PlatformKind::MacOs => {}
    }

    // 6. 用户材质偏好（跨 OS 不兼容取值降级为当前宿主默认材质，但不覆盖持久化原值）。
    let available = available_backdrops(tier);
    let (effective, fell_back) = match request.backdrop {
        Some(choice) if available.contains(&choice) => (choice, false),
        Some(_) => (default_backdrop(tier), true),
        None => (default_backdrop(tier), false),
    };

    let (plan, reason) = match effective {
        BackdropPreference::Solid => {
            if tier == OsTier::Windows11 {
                if request.solid_cleartype {
                    (Opaque, Why::AppSolidClearType)
                } else if system.transparency_effects == Some(true) {
                    (
                        SolidInstantMica,
                        if fell_back {
                            Why::IncompatibleBackdropFallback
                        } else {
                            Why::AppSolid
                        },
                    )
                } else {
                    (
                        Opaque,
                        if fell_back {
                            Why::IncompatibleBackdropFallback
                        } else {
                            Why::AppSolid
                        },
                    )
                }
            } else {
                (
                    Opaque,
                    if fell_back {
                        Why::IncompatibleBackdropFallback
                    } else {
                        Why::AppSolid
                    },
                )
            }
        }
        BackdropPreference::Mica => {
            let reason = if fell_back {
                Why::IncompatibleBackdropFallback
            } else if request.transparency == TransparencyPreference::On
                && request.backdrop.is_none()
            {
                Why::AppOn
            } else if request.backdrop == Some(BackdropPreference::Mica) {
                Why::AppMica
            } else {
                Why::SystemTransparencyOn
            };
            (Mica, reason)
        }
        BackdropPreference::MicaAlt => (MicaAlt, Why::AppMicaAlt),
        BackdropPreference::Acrylic => (Acrylic, Why::AppAcrylic),
        BackdropPreference::Vibrancy => (
            Vibrancy,
            if fell_back {
                Why::IncompatibleBackdropFallback
            } else {
                Why::AppVibrancy
            },
        ),
    };

    MaterialDecision::new(tier, plan, reason, requested)
}

/// Apply the frame-diagnostics `material` switch after resolution: any
/// translucent or instant-Mica plan becomes opaque; already opaque plans keep
/// their real reason.
pub fn with_diagnostics(decision: MaterialDecision, skip_material: bool) -> MaterialDecision {
    if skip_material && decision.plan != MaterialPlan::Opaque {
        MaterialDecision {
            plan: MaterialPlan::Opaque,
            reason: MaterialReason::DiagnosticsSkipMaterial,
            uses_transparent_root: false,
            uses_translucent_tokens: false,
            ..decision
        }
    } else {
        decision
    }
}

/// The window background GPUI paints behind the root for `plan`.
///
/// Windows-only Mica variants are strictly guarded so macOS never requests
/// `MicaBackdrop` or `MicaAltBackdrop`.
pub fn window_background(plan: MaterialPlan) -> WindowBackgroundAppearance {
    window_background_for_platform(plan, current_platform())
}

const fn current_platform() -> PlatformKind {
    #[cfg(target_os = "windows")]
    {
        PlatformKind::Windows
    }
    #[cfg(target_os = "macos")]
    {
        PlatformKind::MacOs
    }
    #[cfg(target_os = "linux")]
    {
        PlatformKind::Linux
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        PlatformKind::Other
    }
}

/// Pure platform-parameterized mapping used by [`window_background`] and unit tests.
pub const fn window_background_for_platform(
    plan: MaterialPlan,
    platform: PlatformKind,
) -> WindowBackgroundAppearance {
    match (platform, plan) {
        (PlatformKind::Windows, MaterialPlan::Mica | MaterialPlan::SolidInstantMica) => {
            WindowBackgroundAppearance::MicaBackdrop
        }
        (PlatformKind::Windows, MaterialPlan::MicaAlt) => {
            WindowBackgroundAppearance::MicaAltBackdrop
        }
        (PlatformKind::Windows, MaterialPlan::Acrylic) => WindowBackgroundAppearance::Blurred,
        (PlatformKind::MacOs, MaterialPlan::Vibrancy) => WindowBackgroundAppearance::Blurred,
        _ => WindowBackgroundAppearance::Opaque,
    }
}

/// The material installed in this process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaterialState {
    pub request: MaterialRequest,
    pub system: SystemConditions,
    pub decision: MaterialDecision,
}

impl Global for MaterialState {}

/// The installed material, if [`init`] or [`install`] has run.
pub fn state(cx: &App) -> Option<MaterialState> {
    cx.try_global::<MaterialState>().copied()
}

/// The installed request; defaults if not yet initialized.
pub fn request(cx: &App) -> MaterialRequest {
    state(cx).map(|state| state.request).unwrap_or_default()
}

/// The installed transparency preference; follows the system until installed.
pub fn preference(cx: &App) -> TransparencyPreference {
    request(cx).transparency
}

/// The installed plan; opaque until a material is installed.
pub fn plan(cx: &App) -> MaterialPlan {
    state(cx).map_or(MaterialPlan::Opaque, |state| state.decision.plan)
}

/// Whether the host currently requests reduced motion (Windows / macOS).
pub fn reduce_motion(cx: &App) -> bool {
    state(cx).is_some_and(|state| state.system.reduce_motion == Some(true))
}

/// Fixed system conditions that replace the platform query.
#[derive(Clone, Copy)]
struct FixedSystem(SystemConditions);

impl Global for FixedSystem {}

/// Test seam: make every later [`decide`] read `conditions` instead of
/// querying the platform, so headless tests drive the resolver independently
/// of the host. Not for production use.
#[doc(hidden)]
pub fn use_fixed_system(conditions: SystemConditions, cx: &mut App) {
    cx.set_global(FixedSystem(conditions));
}

fn current_system(cx: &App) -> SystemConditions {
    cx.try_global::<FixedSystem>()
        .map_or_else(system::query, |fixed| fixed.0)
}

/// Query the system, resolve `request` and apply the diagnostics switch.
pub fn decide(request: MaterialRequest, cx: &App) -> MaterialDecision {
    let system = current_system(cx);
    with_diagnostics(
        resolve(system, request),
        crate::frame_diagnostics::skip_material(),
    )
}

/// Resolve `request` and install the result before a window opens, so the
/// first frame already has the right background, root fill and tokens.
pub fn prepare(request: MaterialRequest, cx: &mut App) {
    let system = current_system(cx);
    let decision = with_diagnostics(
        resolve(system, request),
        crate::frame_diagnostics::skip_material(),
    );
    install_with_system(decision, request, system, cx);
}

/// Register the root fill and install the process material. Call once after
/// the Kit and the application theme are initialized, before opening windows.
pub fn init(cx: &mut App) {
    init_with_request(MaterialRequest::default(), cx);
}

pub(crate) fn init_with_request(request: MaterialRequest, cx: &mut App) {
    gpui_kit::base::Root::register_plugin(cx, root::MaterialRoot::new);
    prepare(request, cx);
}

/// Install `decision` as the process material and its token chain. Open
/// windows keep their background until [`refresh`] runs for them.
pub fn install(decision: MaterialDecision, request: MaterialRequest, cx: &mut App) {
    let system = current_system(cx);
    install_with_system(decision, request, system, cx);
}

fn install_with_system(
    decision: MaterialDecision,
    request: MaterialRequest,
    system: SystemConditions,
    cx: &mut App,
) {
    let changed = state(cx).is_none_or(|current| {
        current.decision.uses_translucent_tokens != decision.uses_translucent_tokens
            || current.decision.plan != decision.plan
    });
    cx.set_global(MaterialState {
        request,
        system,
        decision,
    });
    if changed {
        crate::theme::install_chain(cx);
    }
}

/// Re-query the system and re-resolve `request` for an open window. Applies
/// Windows DWM backdrop clearing and corner restoration strictly in order when
/// the plan transitions, and skips `set_background_appearance` on instant
/// `Mica <-> SolidInstantMica` swaps.
pub fn refresh(
    request: MaterialRequest,
    window: &mut gpui_kit::Window,
    cx: &mut App,
) -> MaterialDecision {
    let previous = plan(cx);
    let system = current_system(cx);
    let mut decision = with_diagnostics(
        resolve(system, request),
        crate::frame_diagnostics::skip_material(),
    );
    let (clear_dwm_backdrop, restore_default_corners) = plan_transition(previous, decision.plan);
    decision.clear_dwm_backdrop = clear_dwm_backdrop;
    decision.restore_default_corners = restore_default_corners;
    install_with_system(decision, request, system, cx);
    if decision.plan != previous {
        if decision.clear_dwm_backdrop {
            dwm::apply_op(dwm::DwmOp::ClearSystemBackdrop, window, cx);
        }
        let next_bg = window_background(decision.plan);
        if next_bg != window_background(previous) {
            // Leaving Acrylic (`Blurred`) on Windows leaves `ACCENT_ENABLE_ACRYLICBLURBEHIND`
            // active unless GPUI's `Opaque` branch runs `ACCENT_DISABLED` before DWM Mica/MicaAlt.
            if leaving_acrylic_needs_opaque_reset(previous, next_bg) {
                window.set_background_appearance(WindowBackgroundAppearance::Opaque);
            }
            window.set_background_appearance(next_bg);
        }
        if decision.restore_default_corners {
            dwm::apply_op(dwm::DwmOp::RestoreDefaultCorners, window, cx);
        }
        window.refresh();
    }
    decision
}

/// Whether leaving `previous` for `next_bg` must first clear Windows's
/// `ACCENT_ENABLE_ACRYLICBLURBEHIND` via GPUI's `Opaque` (`ACCENT_DISABLED`) branch
/// so DWM `MicaBackdrop` / `MicaAltBackdrop` is not masked by stale black acrylic.
pub(crate) const fn leaving_acrylic_needs_opaque_reset(
    previous: MaterialPlan,
    next_bg: WindowBackgroundAppearance,
) -> bool {
    matches!(previous, MaterialPlan::Acrylic)
        && !matches!(next_bg, WindowBackgroundAppearance::Opaque)
}

#[cfg(test)]
mod tests {
    use super::{
        BackdropPreference, MaterialPlan, MaterialReason, MaterialRequest, OsTier, PlatformKind,
        SystemConditions, TransparencyPreference, available_backdrops, direct_composition_disabled,
        dwm::{self, DwmOp},
        effective_os_build, plan_transition, resolve, window_background_for_platform,
        with_diagnostics,
    };
    use gpui_kit::{AppContext, TestAppContext, WindowBackgroundAppearance, WindowOptions};
    use std::{cell::RefCell, rc::Rc};

    fn win11() -> SystemConditions {
        SystemConditions {
            platform: PlatformKind::Windows,
            os_build: Some(26100),
            high_contrast: Some(false),
            direct_composition_disabled: false,
            transparency_effects: Some(true),
            reduce_transparency: Some(false),
            reduce_motion: Some(false),
        }
    }

    fn win10() -> SystemConditions {
        SystemConditions {
            os_build: Some(19045),
            ..win11()
        }
    }

    fn macos() -> SystemConditions {
        SystemConditions::macos(Some(false), Some(false), Some(false))
    }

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
        assert_eq!(
            effective_os_build(Some(26100), Some(OsStr::new("abc")), true),
            Some(26100)
        );
        assert_eq!(
            effective_os_build(None, Some(OsStr::new(" 22621 ")), true),
            Some(22621)
        );
    }

    #[test]
    fn available_backdrops_stratify_by_os_tier() {
        assert_eq!(
            available_backdrops(OsTier::Windows11),
            &[
                BackdropPreference::Mica,
                BackdropPreference::MicaAlt,
                BackdropPreference::Acrylic,
                BackdropPreference::Solid,
            ]
        );
        assert_eq!(
            available_backdrops(OsTier::Windows10),
            &[BackdropPreference::Solid, BackdropPreference::Acrylic]
        );
        assert_eq!(
            available_backdrops(OsTier::WindowsLegacy),
            &[BackdropPreference::Solid]
        );
        assert_eq!(
            available_backdrops(OsTier::MacOs),
            &[BackdropPreference::Vibrancy, BackdropPreference::Solid]
        );
        assert_eq!(
            available_backdrops(OsTier::Linux),
            &[BackdropPreference::Solid]
        );
        assert_eq!(
            available_backdrops(OsTier::Other),
            &[BackdropPreference::Solid]
        );
    }

    #[test]
    fn precedence_order_high_contrast_gt_oled_gt_dcomp_gt_reduce_transparency_gt_os_gt_user() {
        let req_all = MaterialRequest {
            backdrop: Some(BackdropPreference::MicaAlt),
            transparency: TransparencyPreference::On,
            solid_cleartype: false,
            oled_pure_black: true,
        };
        // HighContrast beats OLED, DComp, ReduceTransparency, Build, User.
        let hc = SystemConditions {
            high_contrast: Some(true),
            direct_composition_disabled: true,
            os_build: Some(15063),
            ..win11()
        };
        let d = resolve(hc, req_all);
        assert_eq!(
            (d.plan, d.reason),
            (MaterialPlan::Opaque, MaterialReason::HighContrast)
        );

        // HighContrast unknown on Windows/macOS beats OLED.
        let hc_unknown = SystemConditions {
            high_contrast: None,
            ..win11()
        };
        assert_eq!(
            resolve(hc_unknown, req_all).reason,
            MaterialReason::HighContrastUnknown
        );
        assert_eq!(
            resolve(
                SystemConditions::macos(None, Some(false), Some(false)),
                req_all
            )
            .reason,
            MaterialReason::HighContrastUnknown
        );

        // OLED beats DComp, ReduceTransparency, Build, User.
        let dcomp = SystemConditions {
            direct_composition_disabled: true,
            transparency_effects: Some(false),
            os_build: Some(15063),
            ..win11()
        };
        let d = resolve(dcomp, req_all);
        assert_eq!(
            (d.plan, d.reason),
            (MaterialPlan::Opaque, MaterialReason::OledPureBlack)
        );
        assert!(!d.uses_transparent_root && !d.uses_translucent_tokens);

        // DComp beats SystemTransparencyOff, Build, User.
        let req_no_oled = MaterialRequest {
            oled_pure_black: false,
            ..req_all
        };
        let d = resolve(dcomp, req_no_oled);
        assert_eq!(
            (d.plan, d.reason),
            (
                MaterialPlan::Opaque,
                MaterialReason::DirectCompositionDisabled
            )
        );

        // macOS ReduceTransparency beats Vibrancy choice.
        let mac_rt = SystemConditions::macos(Some(false), Some(true), Some(false));
        let d = resolve(
            mac_rt,
            MaterialRequest {
                backdrop: Some(BackdropPreference::Vibrancy),
                ..Default::default()
            },
        );
        assert_eq!(
            (d.plan, d.reason),
            (MaterialPlan::Opaque, MaterialReason::ReduceTransparency)
        );
        // macOS unknown ReduceTransparency falls back to Opaque.
        let mac_rt_unknown = SystemConditions::macos(Some(false), None, Some(false));
        assert_eq!(
            resolve(mac_rt_unknown, MaterialRequest::default()).plan,
            MaterialPlan::Opaque
        );
    }

    #[test]
    fn windows_11_backdrops_and_solid_cleartype_toggle() {
        // Default on Win11 -> Mica.
        let d = resolve(win11(), MaterialRequest::default());
        assert_eq!(d.tier, OsTier::Windows11);
        assert_eq!(d.plan, MaterialPlan::Mica);
        assert_eq!(d.reason, MaterialReason::SystemTransparencyOn);
        assert!(d.uses_transparent_root && d.uses_translucent_tokens);

        // MicaAlt & Acrylic.
        let d_alt = resolve(
            win11(),
            MaterialRequest {
                backdrop: Some(BackdropPreference::MicaAlt),
                ..Default::default()
            },
        );
        assert_eq!(
            (d_alt.plan, d_alt.reason),
            (MaterialPlan::MicaAlt, MaterialReason::AppMicaAlt)
        );

        let d_acrylic = resolve(
            win11(),
            MaterialRequest {
                backdrop: Some(BackdropPreference::Acrylic),
                ..Default::default()
            },
        );
        assert_eq!(
            (d_acrylic.plan, d_acrylic.reason),
            (MaterialPlan::Acrylic, MaterialReason::AppAcrylic)
        );

        // Solid without ClearType -> SolidInstantMica (opaque root & tokens, Mica backdrop kept).
        let d_solid = resolve(
            win11(),
            MaterialRequest {
                backdrop: Some(BackdropPreference::Solid),
                solid_cleartype: false,
                ..Default::default()
            },
        );
        assert_eq!(d_solid.plan, MaterialPlan::SolidInstantMica);
        assert_eq!(d_solid.reason, MaterialReason::AppSolid);
        assert!(!d_solid.uses_transparent_root && !d_solid.uses_translucent_tokens);

        // Solid with ClearType -> Opaque swap chain.
        let d_ct = resolve(
            win11(),
            MaterialRequest {
                backdrop: Some(BackdropPreference::Solid),
                solid_cleartype: true,
                ..Default::default()
            },
        );
        assert_eq!(d_ct.plan, MaterialPlan::Opaque);
        assert_eq!(d_ct.reason, MaterialReason::AppSolidClearType);

        // Build threshold 22621 is Win11; 22620 is Win10.
        assert_eq!(
            SystemConditions {
                os_build: Some(22621),
                ..win11()
            }
            .os_tier(),
            OsTier::Windows11
        );
        assert_eq!(
            SystemConditions {
                os_build: Some(22620),
                ..win11()
            }
            .os_tier(),
            OsTier::Windows10
        );
    }

    #[test]
    fn windows_10_legacy_macos_and_linux_resolution_and_cross_os_fallback() {
        // Win10 default -> Solid (Opaque); opt-in Acrylic -> Acrylic; Mica falls back to Solid.
        let d10 = resolve(win10(), MaterialRequest::default());
        assert_eq!(d10.tier, OsTier::Windows10);
        assert_eq!(
            (d10.plan, d10.reason),
            (MaterialPlan::Opaque, MaterialReason::AppSolid)
        );

        let d10_acrylic = resolve(
            win10(),
            MaterialRequest {
                backdrop: Some(BackdropPreference::Acrylic),
                ..Default::default()
            },
        );
        assert_eq!(d10_acrylic.plan, MaterialPlan::Acrylic);

        let d10_mica = resolve(
            win10(),
            MaterialRequest {
                backdrop: Some(BackdropPreference::Mica),
                ..Default::default()
            },
        );
        assert_eq!(
            (d10_mica.plan, d10_mica.reason, d10_mica.requested),
            (
                MaterialPlan::Opaque,
                MaterialReason::IncompatibleBackdropFallback,
                BackdropPreference::Mica
            )
        );

        // Win build < 17763 -> BuildBelowBackdrop; None -> BuildUnknown.
        let legacy = SystemConditions {
            os_build: Some(17762),
            ..win11()
        };
        assert_eq!(
            resolve(legacy, MaterialRequest::default()).reason,
            MaterialReason::BuildBelowBackdrop
        );
        let unknown = SystemConditions {
            os_build: None,
            ..win11()
        };
        assert_eq!(
            resolve(unknown, MaterialRequest::default()).reason,
            MaterialReason::BuildUnknown
        );

        // macOS default -> Vibrancy; Mica falls back to Vibrancy; Solid -> Opaque.
        let dm = resolve(macos(), MaterialRequest::default());
        assert_eq!(
            (dm.plan, dm.reason),
            (MaterialPlan::Vibrancy, MaterialReason::AppVibrancy)
        );
        let dm_mica = resolve(
            macos(),
            MaterialRequest {
                backdrop: Some(BackdropPreference::Mica),
                ..Default::default()
            },
        );
        assert_eq!(
            (dm_mica.plan, dm_mica.reason),
            (
                MaterialPlan::Vibrancy,
                MaterialReason::IncompatibleBackdropFallback
            )
        );
        let dm_solid = resolve(
            macos(),
            MaterialRequest {
                backdrop: Some(BackdropPreference::Solid),
                ..Default::default()
            },
        );
        assert_eq!(dm_solid.plan, MaterialPlan::Opaque);

        // Linux & Other -> always Opaque (NotSupportedOs).
        for sys in [
            SystemConditions::linux(),
            SystemConditions::other_platform(),
        ] {
            let d = resolve(
                sys,
                MaterialRequest {
                    backdrop: Some(BackdropPreference::Mica),
                    transparency: TransparencyPreference::On,
                    ..Default::default()
                },
            );
            assert_eq!(
                (d.plan, d.reason),
                (MaterialPlan::Opaque, MaterialReason::NotSupportedOs)
            );
        }
    }

    #[test]
    fn window_background_never_requests_mica_on_macos() {
        for plan in [
            MaterialPlan::Opaque,
            MaterialPlan::SolidInstantMica,
            MaterialPlan::Mica,
            MaterialPlan::MicaAlt,
            MaterialPlan::Acrylic,
            MaterialPlan::Vibrancy,
        ] {
            let mac_bg = window_background_for_platform(plan, PlatformKind::MacOs);
            assert_ne!(mac_bg, WindowBackgroundAppearance::MicaBackdrop);
            assert_ne!(mac_bg, WindowBackgroundAppearance::MicaAltBackdrop);
        }
        assert_eq!(
            window_background_for_platform(MaterialPlan::Vibrancy, PlatformKind::MacOs),
            WindowBackgroundAppearance::Blurred
        );
        assert_eq!(
            window_background_for_platform(MaterialPlan::Mica, PlatformKind::Windows),
            WindowBackgroundAppearance::MicaBackdrop
        );
        assert_eq!(
            window_background_for_platform(MaterialPlan::SolidInstantMica, PlatformKind::Windows),
            WindowBackgroundAppearance::MicaBackdrop
        );
        assert_eq!(
            window_background_for_platform(MaterialPlan::MicaAlt, PlatformKind::Windows),
            WindowBackgroundAppearance::MicaAltBackdrop
        );
        assert_eq!(
            window_background_for_platform(MaterialPlan::Acrylic, PlatformKind::Windows),
            WindowBackgroundAppearance::Blurred
        );
        assert_eq!(
            window_background_for_platform(MaterialPlan::Opaque, PlatformKind::Windows),
            WindowBackgroundAppearance::Opaque
        );
    }

    #[test]
    fn plan_transition_flags_dwm_clear_and_corner_recovery() {
        assert_eq!(
            plan_transition(MaterialPlan::Mica, MaterialPlan::Acrylic),
            (true, false)
        );
        assert_eq!(
            plan_transition(MaterialPlan::MicaAlt, MaterialPlan::Acrylic),
            (true, false)
        );
        assert_eq!(
            plan_transition(MaterialPlan::Mica, MaterialPlan::Opaque),
            (true, false)
        );
        assert_eq!(
            plan_transition(MaterialPlan::SolidInstantMica, MaterialPlan::Opaque),
            (true, false)
        );
        assert_eq!(
            plan_transition(MaterialPlan::Mica, MaterialPlan::SolidInstantMica),
            (false, false)
        );
        assert_eq!(
            plan_transition(MaterialPlan::Acrylic, MaterialPlan::Mica),
            (false, true)
        );
        assert_eq!(
            plan_transition(MaterialPlan::Acrylic, MaterialPlan::Opaque),
            (true, true)
        );
    }

    #[test]
    fn diagnostics_material_switch_forces_opaque_after_resolution() {
        let mica = resolve(win11(), MaterialRequest::default());
        assert_eq!(mica.plan, MaterialPlan::Mica);
        assert_eq!(with_diagnostics(mica, false), mica);
        let skipped = with_diagnostics(mica, true);
        assert_eq!(skipped.plan, MaterialPlan::Opaque);
        assert_eq!(skipped.reason, MaterialReason::DiagnosticsSkipMaterial);
        assert!(!skipped.uses_transparent_root && !skipped.uses_translucent_tokens);
        // Already Opaque preserves real reason.
        let opaque = resolve(
            win11(),
            MaterialRequest {
                backdrop: Some(BackdropPreference::Solid),
                solid_cleartype: true,
                ..Default::default()
            },
        );
        assert_eq!(with_diagnostics(opaque, true), opaque);
    }

    #[gpui_kit::test]
    fn refresh_executes_dwm_clear_and_corner_restore_on_transitions(cx: &mut TestAppContext) {
        let ops: Rc<RefCell<Vec<DwmOp>>> = Rc::default();
        let sink = ops.clone();
        let handle = cx.update(|cx| {
            crate::init_ui(cx);
            super::use_fixed_system(win11(), cx);
            dwm::install_dwm_sink(
                move |_, op| {
                    sink.borrow_mut().push(op);
                    Ok(())
                },
                cx,
            );
            super::prepare(
                MaterialRequest {
                    backdrop: Some(BackdropPreference::Mica),
                    ..Default::default()
                },
                cx,
            );
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| gpui_kit::Empty)
            })
            .unwrap_or_else(|e| panic!("window: {e}"))
            .0
        });
        cx.update_window(handle, |_, window, cx| {
            // Mica -> SolidInstantMica: no DWM clear needed.
            let d = super::refresh(
                MaterialRequest {
                    backdrop: Some(BackdropPreference::Solid),
                    solid_cleartype: false,
                    ..Default::default()
                },
                window,
                cx,
            );
            assert_eq!(d.plan, MaterialPlan::SolidInstantMica);
            assert!(ops.borrow().is_empty());

            // SolidInstantMica -> Solid ClearType (Opaque): clears DWM backdrop.
            let d = super::refresh(
                MaterialRequest {
                    backdrop: Some(BackdropPreference::Solid),
                    solid_cleartype: true,
                    ..Default::default()
                },
                window,
                cx,
            );
            assert_eq!(d.plan, MaterialPlan::Opaque);
            assert_eq!(*ops.borrow(), vec![DwmOp::ClearSystemBackdrop]);
            ops.borrow_mut().clear();

            // Opaque -> Mica -> Acrylic: Mica -> Acrylic clears DWM backdrop.
            super::refresh(
                MaterialRequest {
                    backdrop: Some(BackdropPreference::Mica),
                    ..Default::default()
                },
                window,
                cx,
            );
            ops.borrow_mut().clear();
            let d = super::refresh(
                MaterialRequest {
                    backdrop: Some(BackdropPreference::Acrylic),
                    ..Default::default()
                },
                window,
                cx,
            );
            assert_eq!(d.plan, MaterialPlan::Acrylic);
            assert_eq!(*ops.borrow(), vec![DwmOp::ClearSystemBackdrop]);
            ops.borrow_mut().clear();

            // Acrylic -> MicaAlt: restores default corners.
            let d = super::refresh(
                MaterialRequest {
                    backdrop: Some(BackdropPreference::MicaAlt),
                    ..Default::default()
                },
                window,
                cx,
            );
            assert_eq!(d.plan, MaterialPlan::MicaAlt);
            assert_eq!(*ops.borrow(), vec![DwmOp::RestoreDefaultCorners]);
            window.remove_window();
        })
        .unwrap_or_else(|e| panic!("transition: {e}"));
    }

    #[test]
    fn leaving_acrylic_to_mica_family_resets_accent_via_opaque_first() {
        assert!(super::leaving_acrylic_needs_opaque_reset(
            MaterialPlan::Acrylic,
            WindowBackgroundAppearance::MicaBackdrop
        ));
        assert!(super::leaving_acrylic_needs_opaque_reset(
            MaterialPlan::Acrylic,
            WindowBackgroundAppearance::MicaAltBackdrop
        ));
        assert!(!super::leaving_acrylic_needs_opaque_reset(
            MaterialPlan::Acrylic,
            WindowBackgroundAppearance::Opaque
        ));
        assert!(!super::leaving_acrylic_needs_opaque_reset(
            MaterialPlan::Mica,
            WindowBackgroundAppearance::MicaAltBackdrop
        ));
    }

    #[test]
    fn win11_solid_when_system_transparency_disabled_uses_opaque() {
        let disabled_effects = SystemConditions {
            transparency_effects: Some(false),
            ..win11()
        };
        let off = resolve(
            disabled_effects,
            MaterialRequest {
                transparency: TransparencyPreference::Off,
                solid_cleartype: false,
                ..Default::default()
            },
        );
        assert_eq!(off.plan, MaterialPlan::Opaque);
        assert_eq!(
            window_background_for_platform(off.plan, PlatformKind::Windows),
            WindowBackgroundAppearance::Opaque
        );

        let solid_on = resolve(
            disabled_effects,
            MaterialRequest {
                backdrop: Some(BackdropPreference::Solid),
                transparency: TransparencyPreference::On,
                solid_cleartype: false,
                ..Default::default()
            },
        );
        assert_eq!(solid_on.plan, MaterialPlan::Opaque);
    }
}
