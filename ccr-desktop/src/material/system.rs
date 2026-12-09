//! Platform adapter for the material resolver: documented system queries only.
//!
//! - Windows reads `RtlGetVersion`, `SystemParametersInfoW(SPI_GETHIGHCONTRAST /
//!   SPI_GETCLIENTAREAANIMATION)`, `UISettings.AdvancedEffectsEnabled` and
//!   `GPUI_DISABLE_DIRECT_COMPOSITION`. No registry key is read.
//! - macOS reads `NSWorkspace.sharedWorkspace` accessibility display properties
//!   (`accessibilityDisplayShouldIncreaseContrast`,
//!   `accessibilityDisplayShouldReduceTransparency`,
//!   `accessibilityDisplayShouldReduceMotion`).
//! - Linux and other hosts resolve to opaque without OS backdrop queries.

use super::{PlatformKind, SystemConditions};

/// Query the current system conditions. Cheap enough to repeat on every window
/// activation and settings change.
pub fn query() -> SystemConditions {
    #[cfg(target_os = "windows")]
    {
        let override_value = std::env::var_os(super::DEBUG_OS_BUILD_ENV);
        let transparency_effects = windows_queries::transparency_effects();
        SystemConditions {
            platform: PlatformKind::Windows,
            os_build: super::effective_os_build(
                windows_queries::os_build(),
                override_value.as_deref(),
                cfg!(debug_assertions),
            ),
            high_contrast: windows_queries::high_contrast(),
            direct_composition_disabled: super::direct_composition_disabled(
                std::env::var_os(super::DISABLE_DIRECT_COMPOSITION_ENV).as_deref(),
            ),
            transparency_effects,
            reduce_transparency: transparency_effects.map(|enabled| !enabled),
            reduce_motion: windows_queries::reduce_motion(),
        }
    }
    #[cfg(target_os = "macos")]
    {
        let reduce_transparency = macos_queries::reduce_transparency();
        SystemConditions {
            platform: PlatformKind::MacOs,
            os_build: None,
            high_contrast: macos_queries::increase_contrast(),
            direct_composition_disabled: false,
            transparency_effects: reduce_transparency.map(|reduced| !reduced),
            reduce_transparency,
            reduce_motion: macos_queries::reduce_motion(),
        }
    }
    #[cfg(target_os = "linux")]
    {
        SystemConditions::linux()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        SystemConditions::other_platform()
    }
}

#[cfg(target_os = "windows")]
mod windows_queries {
    use windows::UI::ViewManagement::UISettings;
    use windows::Wdk::System::SystemServices::RtlGetVersion;
    use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
    use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
        SystemParametersInfoW,
    };
    use windows::core::BOOL;

    /// `RtlGetVersion` 不受清单兼容性“版本谎报”影响。
    pub(super) fn os_build() -> Option<u32> {
        let mut info = OSVERSIONINFOW {
            dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
            ..Default::default()
        };
        // SAFETY: `info` 是已初始化、大小字段正确的 OSVERSIONINFOW，调用期间独占借用。
        let status = unsafe { RtlGetVersion(&mut info) };
        status.is_ok().then_some(info.dwBuildNumber)
    }

    pub(super) fn high_contrast() -> Option<bool> {
        let mut contrast = HIGHCONTRASTW {
            cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32,
            ..Default::default()
        };
        // SAFETY: 传入的缓冲区就是 cbSize 声明大小的 HIGHCONTRASTW；只读查询，不写系统设置。
        let result = unsafe {
            SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                contrast.cbSize,
                Some((&raw mut contrast).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        };
        result
            .ok()
            .map(|()| contrast.dwFlags.contains(HCF_HIGHCONTRASTON))
    }

    pub(super) fn transparency_effects() -> Option<bool> {
        UISettings::new()
            .and_then(|settings| settings.AdvancedEffectsEnabled())
            .ok()
    }

    /// `SPI_GETCLIENTAREAANIMATION` 返回 `TRUE` 表示客户端区域动画开启；取反即减弱动态效果。
    pub(super) fn reduce_motion() -> Option<bool> {
        let mut animations_enabled = BOOL::from(true);
        // SAFETY: `animations_enabled` 是栈上有效 `BOOL`，`SystemParametersInfoW` 只向该指针写入 1 个 `BOOL`。
        let result = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                Some((&raw mut animations_enabled).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        };
        result.ok().map(|()| !animations_enabled.as_bool())
    }
}

#[cfg(target_os = "macos")]
mod macos_queries {
    use objc2_app_kit::NSWorkspace;

    pub(super) fn increase_contrast() -> Option<bool> {
        Some(NSWorkspace::sharedWorkspace().accessibilityDisplayShouldIncreaseContrast())
    }

    pub(super) fn reduce_transparency() -> Option<bool> {
        Some(NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceTransparency())
    }

    pub(super) fn reduce_motion() -> Option<bool> {
        Some(NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion())
    }
}

#[cfg(test)]
mod tests {
    use super::query;
    use crate::material::PlatformKind;

    #[test]
    fn query_reports_the_running_platform() {
        let conditions = query();
        #[cfg(target_os = "windows")]
        {
            assert_eq!(conditions.platform, PlatformKind::Windows);
            // 任何受支持的 Windows 都能读到构建号；高对比度、透明效果与动画查询也不应失败。
            assert!(conditions.os_build.is_some_and(|build| build >= 10240));
            assert!(conditions.high_contrast.is_some());
            assert!(conditions.transparency_effects.is_some());
            assert!(conditions.reduce_motion.is_some());
        }
        #[cfg(target_os = "macos")]
        {
            assert_eq!(conditions.platform, PlatformKind::MacOs);
            assert!(conditions.high_contrast.is_some());
            assert!(conditions.reduce_transparency.is_some());
            assert!(conditions.reduce_motion.is_some());
        }
        #[cfg(target_os = "linux")]
        {
            assert_eq!(conditions.platform, PlatformKind::Linux);
        }
    }
}
