//! Platform adapter for the material resolver: documented system queries only.
//!
//! Windows reads `RtlGetVersion`, `SystemParametersInfoW(SPI_GETHIGHCONTRAST)`,
//! `UISettings.AdvancedEffectsEnabled` and the `GPUI_DISABLE_DIRECT_COMPOSITION`
//! environment variable. No registry key is read. A failed query yields `None`,
//! which the resolver treats as opaque.

use super::SystemConditions;

/// Query the current system conditions. Cheap enough to repeat on every window
/// activation and settings change.
pub fn query() -> SystemConditions {
    #[cfg(target_os = "windows")]
    {
        let override_value = std::env::var_os(super::DEBUG_OS_BUILD_ENV);
        SystemConditions {
            windows: true,
            os_build: super::effective_os_build(
                windows_queries::os_build(),
                override_value.as_deref(),
                cfg!(debug_assertions),
            ),
            high_contrast: windows_queries::high_contrast(),
            direct_composition_disabled: super::direct_composition_disabled(
                std::env::var_os(super::DISABLE_DIRECT_COMPOSITION_ENV).as_deref(),
            ),
            transparency_effects: windows_queries::transparency_effects(),
        }
    }
    #[cfg(not(target_os = "windows"))]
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
        SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };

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
}

#[cfg(test)]
mod tests {
    use super::query;

    #[test]
    fn query_reports_the_running_platform() {
        let conditions = query();
        assert_eq!(conditions.windows, cfg!(target_os = "windows"));
        #[cfg(target_os = "windows")]
        {
            // 任何受支持的 Windows 都能读到构建号；高对比度与透明效果查询也不应失败。
            assert!(conditions.os_build.is_some_and(|build| build >= 10240));
            assert!(conditions.high_contrast.is_some());
            assert!(conditions.transparency_effects.is_some());
        }
    }
}
