//! GPUI-only preferences. File access stays on the bounded runtime worker.
use std::{
    io::Read,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
};

use ccr_app::runtime::{
    AdmissionError, Completion, EnvironmentId, Platform, RequestKey, TaskSubscription,
};
use ccr_core::core::{AtomicWriter, FileLock};

use super::{ConfigSource, Services};
use crate::{
    locales::Language,
    material::{BackdropPreference, MaterialRequest, TransparencyPreference},
    theme::{AccentPreset, Preference},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowPlacement {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
}

impl WindowPlacement {
    fn valid(self) -> bool {
        [
            self.x,
            self.y,
            self.width,
            self.height,
            self.x + self.width,
            self.y + self.height,
        ]
        .into_iter()
        .all(f32::is_finite)
            && self.width > 0.
            && self.height > 0.
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TypographyPreferences {
    pub ui_font: Option<String>,
    pub mono_font: Option<String>,
    pub ui_size: u8,
    pub mono_size: u8,
}

impl Default for TypographyPreferences {
    fn default() -> Self {
        Self {
            ui_font: None,
            mono_font: None,
            ui_size: 14,
            mono_size: 12,
        }
    }
}

impl TypographyPreferences {
    fn read(value: &serde_json::Value) -> Self {
        let family = |key| {
            value
                .get(key)
                .and_then(|v| v.as_str())
                .filter(|name| {
                    !name.trim().is_empty()
                        && name.len() <= 256
                        && !name.chars().any(char::is_control)
                })
                .map(str::to_owned)
        };
        let size = |key, min, max, default| {
            value
                .get(key)
                .and_then(|v| v.as_u64())
                .filter(|n| (min..=max).contains(n))
                .map(|n| n as u8)
                .unwrap_or(default)
        };
        Self {
            ui_font: family("ui_font"),
            mono_font: family("mono_font"),
            ui_size: size("ui_font_size", 12, 20, 14),
            mono_size: size("mono_font_size", 11, 20, 12),
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct DesktopPreferences {
    pub settings_tab: SettingsTab,
    pub environment: EnvironmentId,
    pub theme: Preference,
    /// In-app window transparency; missing or unknown values follow the system.
    pub transparency: TransparencyPreference,
    /// Explicit cross-platform backdrop choice (`None` uses the host tier default).
    pub backdrop: Option<BackdropPreference>,
    /// Use an opaque swap chain on Windows 11 when Solid is active (ClearType mode).
    pub solid_cleartype: bool,
    /// Curated accent preset (`"default"` by default).
    pub accent_preset: AccentPreset,
    /// Whether to follow the OS accent color when it passes contrast guards.
    pub accent_follow_os: bool,
    /// Pinned/favorite built-in catalog provider IDs stored locally.
    pub checkin_favorites: Vec<String>,
    /// Preferred layout mode for the check-in provider catalog.
    pub checkin_catalog_view: CheckinCatalogView,
    pub language: Language,
    pub confirm_quit: bool,
    pub close_to_tray: bool,
    pub window: Option<WindowPlacement>,
    pub typography: TypographyPreferences,
}

impl DesktopPreferences {
    /// Material resolver request derived from the saved preferences.
    pub fn material_request(&self) -> MaterialRequest {
        MaterialRequest {
            backdrop: self.backdrop,
            transparency: self.transparency,
            solid_cleartype: self.solid_cleartype,
            oled_pure_black: self.theme == Preference::Black,
        }
    }
}

impl Default for DesktopPreferences {
    fn default() -> Self {
        Self {
            settings_tab: SettingsTab::Appearance,
            environment: EnvironmentId::Local("local".into()),
            theme: Preference::Light,
            transparency: TransparencyPreference::FollowSystem,
            backdrop: None,
            solid_cleartype: false,
            accent_preset: AccentPreset::Default,
            accent_follow_os: false,
            checkin_favorites: Vec::new(),
            checkin_catalog_view: CheckinCatalogView::Grid,
            language: Language::English,
            confirm_quit: true,
            close_to_tray: false,
            window: None,
            typography: TypographyPreferences::default(),
        }
    }
}

/// Layout mode persisted for the check-in provider catalog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CheckinCatalogView {
    #[default]
    Grid,
    Table,
}

impl CheckinCatalogView {
    /// Stable JSON representation for preferences storage.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Grid => "grid",
            Self::Table => "table",
        }
    }

    /// Parse a stored layout key, returning `None` for unknown future values.
    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "grid" => Some(Self::Grid),
            "table" => Some(Self::Table),
            _ => None,
        }
    }
}

/// Normalize catalog favorite IDs: trim, drop invalid/blank entries, dedup, and cap count.
pub fn normalize_checkin_favorites(raw: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for item in raw {
        let trimmed = item.trim();
        if trimmed.is_empty() || trimmed.len() > 128 || trimmed.chars().any(char::is_control) {
            continue;
        }
        if seen.insert(trimmed.to_owned()) {
            out.push(trimmed.to_owned());
            if out.len() >= 256 {
                break;
            }
        }
    }
    out
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsTab {
    #[default]
    Appearance,
    Workbench,
    Environment,
    Diagnostics,
}

impl SettingsTab {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Appearance => "appearance",
            Self::Workbench => "workbench",
            Self::Environment => "environment",
            Self::Diagnostics => "diagnostics",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreferencesError {
    Storage,
    Invalid,
}

fn valid_ssh_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[derive(Clone, Default)]
struct CloseChoice(Option<Arc<OnceLock<bool>>>);

impl CloseChoice {
    fn pending(&self) -> bool {
        self.0
            .as_ref()
            .is_some_and(|attempt| attempt.get().is_none())
    }

    fn failed(&self) -> bool {
        self.0
            .as_ref()
            .is_some_and(|attempt| attempt.get() == Some(&false))
    }

    fn finish(&self, saved: bool) {
        if let Some(attempt) = &self.0 {
            let _ = attempt.set(saved);
        }
    }
}

pub(crate) enum CloseChange {
    Tray,
    ConfirmQuit,
    Retry,
}

#[derive(Clone)]
pub struct PreferencesRequests {
    services: Services,
    path: Option<PathBuf>,
    tray: CloseChoice,
    confirm: CloseChoice,
    written: Arc<Mutex<u64>>,
}

impl PreferencesRequests {
    pub fn new(services: &Services) -> Self {
        let root = match &services.source {
            ConfigSource::Benchmark(layout) => Some(layout.path("preferences")),
            ConfigSource::Local => dirs::config_dir().map(|root| root.join("ccr")),
            ConfigSource::Fixture { registry, .. } if registry.is_absolute() => {
                registry.parent().map(ToOwned::to_owned)
            }
            ConfigSource::Fixture { .. } => None,
        };
        Self {
            services: services.clone(),
            path: root.map(|root| root.join("desktop-gpui/preferences.json")),
            tray: CloseChoice::default(),
            confirm: CloseChoice::default(),
            written: Default::default(),
        }
    }

    pub fn path(&self) -> Option<&std::path::Path> {
        self.path.as_deref()
    }

    pub fn load(
        &self,
    ) -> Result<TaskSubscription<DesktopPreferences, PreferencesError>, AdmissionError> {
        self.load_with(std::convert::identity)
    }

    pub(crate) fn load_with<T: Send + Sync + 'static>(
        &self,
        prepare: impl FnOnce(DesktopPreferences) -> T + Send + 'static,
    ) -> Result<TaskSubscription<T, PreferencesError>, AdmissionError> {
        let path = self.path.clone();
        self.services
            .executor
            .read(key(0), move |_, _| read(path.as_deref()).map(prepare))
    }

    pub(crate) fn close_choice_failed(&self) -> bool {
        self.tray.failed() || self.confirm.failed()
    }

    pub(crate) fn save_close_change(
        &mut self,
        preferences: DesktopPreferences,
        generation: u64,
        change: CloseChange,
    ) -> Result<TaskSubscription<DesktopPreferences, PreferencesError>, AdmissionError> {
        // 每次显式选择只允许写一次，重试也只针对上次失败的字段。
        let attempt = CloseChoice(Some(Arc::new(OnceLock::new())));
        match change {
            CloseChange::Tray => self.tray = attempt.clone(),
            CloseChange::ConfirmQuit => self.confirm = attempt.clone(),
            CloseChange::Retry => {
                if self.tray.failed() {
                    self.tray = attempt.clone();
                }
                if self.confirm.failed() {
                    self.confirm = attempt.clone();
                }
            }
        }
        self.save(preferences, generation)
            .inspect_err(|_| attempt.finish(false))
    }

    pub fn save(
        &self,
        preferences: DesktopPreferences,
        generation: u64,
    ) -> Result<TaskSubscription<DesktopPreferences, PreferencesError>, AdmissionError> {
        let path = self.path.clone();
        let written = self.written.clone();
        let tray = self.tray.clone();
        let confirm = self.confirm.clone();
        self.services
            .executor
            .job(key(generation), move |cancel, _| {
                let Ok(mut latest) = written.lock() else {
                    return Completion::Failed(PreferencesError::Storage);
                };
                if generation < *latest {
                    return Completion::Success(preferences);
                }
                *latest = generation;
                if cancel.is_cancelled() {
                    tray.finish(false);
                    confirm.finish(false);
                    return Completion::Cancelled;
                }
                // 后发的窗口快照可能先执行。共用同一次选择的结果，失败也不自动重放。
                let saved = save_snapshot(
                    path.as_deref(),
                    preferences,
                    tray.pending(),
                    confirm.pending(),
                );
                tray.finish(saved.is_ok());
                confirm.finish(saved.is_ok());
                match saved {
                    Ok(value) => Completion::Success(value),
                    Err(error) => Completion::Failed(error),
                }
            })
    }
}

fn key(generation: u64) -> RequestKey {
    RequestKey {
        environment: EnvironmentId::Local("desktop-gpui-preferences".into()),
        platform: Platform::Claude,
        generation,
        request_id: generation,
    }
}

fn read(path: Option<&std::path::Path>) -> Result<DesktopPreferences, PreferencesError> {
    let path = path.ok_or(PreferencesError::Storage)?;
    reject_redirected_path(path)?;
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(DesktopPreferences::default());
        }
        Err(_) => return Err(PreferencesError::Storage),
    };
    let mut bytes = Vec::new();
    file.take(16_385)
        .read_to_end(&mut bytes)
        .map_err(|_| PreferencesError::Storage)?;
    if bytes.len() > 16_384 {
        return Err(PreferencesError::Invalid);
    }
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| PreferencesError::Invalid)?;
    if value.get("version").and_then(|v| v.as_u64()) != Some(1) {
        return Err(PreferencesError::Invalid);
    }
    Ok(DesktopPreferences {
        settings_tab: match value.get("settings_tab").and_then(|v| v.as_str()) {
            Some("workbench") => SettingsTab::Workbench,
            Some("environment") => SettingsTab::Environment,
            Some("diagnostics") => SettingsTab::Diagnostics,
            _ => SettingsTab::Appearance,
        },
        environment: match value.get("environment") {
            None => EnvironmentId::Local("local".into()),
            Some(serde_json::Value::String(id)) if id == "local" => {
                EnvironmentId::Local("local".into())
            }
            Some(serde_json::Value::String(id))
                if id.strip_prefix("ssh:").is_some_and(valid_ssh_id) =>
            {
                EnvironmentId::Ssh(id[4..].to_owned())
            }
            _ => return Err(PreferencesError::Invalid),
        },
        typography: TypographyPreferences::read(&value),
        theme: match value.get("theme").and_then(|v| v.as_str()) {
            Some("system") => Preference::System,
            Some("light") => Preference::Light,
            Some("dark") => Preference::Dark,
            Some("black") => Preference::Black,
            _ => return Err(PreferencesError::Invalid),
        },
        // 旧文件没有该字段、或写入了更新版本的取值时，都回退为跟随系统，不判整个文件无效。
        transparency: {
            value
                .get("transparency")
                .and_then(|v| v.as_str())
                .and_then(transparency_from_key)
                .unwrap_or_default()
        },
        // 旧文件缺失 backdrop 时按旧版 transparency == "off" 平滑迁移至 Solid；未知新值安全降级为 None。
        backdrop: match value.get("backdrop") {
            Some(raw) => raw.as_str().and_then(BackdropPreference::from_key),
            None => {
                let legacy_transparency = value
                    .get("transparency")
                    .and_then(|v| v.as_str())
                    .and_then(transparency_from_key)
                    .unwrap_or_default();
                if legacy_transparency == TransparencyPreference::Off {
                    Some(BackdropPreference::Solid)
                } else {
                    None
                }
            }
        },
        solid_cleartype: value
            .get("solid_cleartype")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        accent_preset: value
            .get("accent_preset")
            .and_then(|v| v.as_str())
            .and_then(AccentPreset::from_key)
            .unwrap_or_default(),
        accent_follow_os: value
            .get("accent_follow_os")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        checkin_favorites: value
            .get("checkin_favorites")
            .and_then(|v| v.as_array())
            .map(|items| {
                normalize_checkin_favorites(
                    items
                        .iter()
                        .filter_map(|item| item.as_str().map(str::to_owned)),
                )
            })
            .unwrap_or_default(),
        checkin_catalog_view: value
            .get("checkin_catalog_view")
            .and_then(|v| v.as_str())
            .and_then(CheckinCatalogView::from_key)
            .unwrap_or_default(),
        language: match value.get("language").and_then(|v| v.as_str()) {
            Some("en") => Language::English,
            Some("zh") => Language::Chinese,
            _ => return Err(PreferencesError::Invalid),
        },
        confirm_quit: value
            .get("confirm_quit")
            .and_then(|v| v.as_bool())
            .ok_or(PreferencesError::Invalid)?,
        close_to_tray: match value.get("close_to_tray") {
            None => false,
            Some(value) => value.as_bool().ok_or(PreferencesError::Invalid)?,
        },
        window: match value.get("window") {
            None | Some(serde_json::Value::Null) => None,
            Some(window) => {
                let number = |field| {
                    window
                        .get(field)
                        .and_then(serde_json::Value::as_f64)
                        .map(|value| value as f32)
                        .ok_or(PreferencesError::Invalid)
                };
                let placement = WindowPlacement {
                    x: number("x")?,
                    y: number("y")?,
                    width: number("width")?,
                    height: number("height")?,
                    maximized: window
                        .get("maximized")
                        .and_then(serde_json::Value::as_bool)
                        .ok_or(PreferencesError::Invalid)?,
                };
                if !placement.valid() {
                    return Err(PreferencesError::Invalid);
                }
                Some(placement)
            }
        },
    })
}

pub(super) fn reject_redirected_path(path: &std::path::Path) -> Result<(), PreferencesError> {
    if !path.is_absolute() {
        return Err(PreferencesError::Storage);
    }
    for ancestor in path.ancestors() {
        match std::fs::symlink_metadata(ancestor) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    return Err(PreferencesError::Storage);
                }
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    if metadata.file_attributes() & 0x400 != 0 {
                        return Err(PreferencesError::Storage);
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(PreferencesError::Storage),
        }
    }
    Ok(())
}

#[cfg(test)]
fn write(
    path: Option<&std::path::Path>,
    preferences: &DesktopPreferences,
) -> Result<(), PreferencesError> {
    save_snapshot(path, preferences.clone(), true, true).map(|_| ())
}

fn save_snapshot(
    path: Option<&std::path::Path>,
    mut preferences: DesktopPreferences,
    tray_changed: bool,
    confirm_changed: bool,
) -> Result<DesktopPreferences, PreferencesError> {
    let path = path.ok_or(PreferencesError::Storage)?;
    // 锁固定的同目录文件，避免原子替换后不同实例持有不同文件的锁。
    let lock_path = path.with_extension("json.lock");
    reject_redirected_path(&lock_path)?;
    let _lock = FileLock::new(lock_path, std::time::Duration::from_secs(2))
        .map_err(|_| PreferencesError::Storage)?;
    let current = read(Some(path))?;
    if !tray_changed {
        preferences.close_to_tray = current.close_to_tray;
    }
    if !confirm_changed {
        preferences.confirm_quit = current.confirm_quit;
    }
    if preferences
        .window
        .is_some_and(|placement| !placement.valid())
    {
        return Err(PreferencesError::Invalid);
    }
    if !(12..=20).contains(&preferences.typography.ui_size)
        || !(11..=20).contains(&preferences.typography.mono_size)
        || [
            &preferences.typography.ui_font,
            &preferences.typography.mono_font,
        ]
        .into_iter()
        .flatten()
        .any(|name| {
            name.trim().is_empty() || name.len() > 256 || name.chars().any(char::is_control)
        })
    {
        return Err(PreferencesError::Invalid);
    }
    preferences.checkin_favorites =
        normalize_checkin_favorites(std::mem::take(&mut preferences.checkin_favorites));
    let value = serde_json::json!({
        "settings_tab": preferences.settings_tab.as_str(),
        "environment": match &preferences.environment {
            EnvironmentId::Local(_) => "local".to_owned(),
            EnvironmentId::Ssh(id) if valid_ssh_id(id) => format!("ssh:{id}"),
            EnvironmentId::Ssh(_) | EnvironmentId::Wsl(_) => return Err(PreferencesError::Invalid),
        },
        "version": 1,
        "theme": match preferences.theme {
            Preference::System => "system",
            Preference::Light => "light",
            Preference::Dark => "dark",
            Preference::Black => "black",
        },
        "transparency": transparency_key(preferences.transparency),
        "backdrop": preferences.backdrop.map(BackdropPreference::key),
        "solid_cleartype": preferences.solid_cleartype,
        "accent_preset": preferences.accent_preset.key(),
        "accent_follow_os": preferences.accent_follow_os,
        "checkin_favorites": preferences.checkin_favorites,
        "checkin_catalog_view": preferences.checkin_catalog_view.key(),
        "language": match preferences.language { Language::English => "en", Language::Chinese => "zh" },
        "confirm_quit": preferences.confirm_quit,
        "close_to_tray": preferences.close_to_tray,
        "ui_font": preferences.typography.ui_font,
        "mono_font": preferences.typography.mono_font,
        "ui_font_size": preferences.typography.ui_size,
        "mono_font_size": preferences.typography.mono_size,
        "window": preferences.window.map(|placement| serde_json::json!({
            "x": placement.x, "y": placement.y,
            "width": placement.width, "height": placement.height,
            "maximized": placement.maximized,
        })),
    });
    AtomicWriter::new(path)
        .write_string(&value.to_string())
        .map_err(|_| PreferencesError::Storage)?;
    Ok(preferences)
}

/// 透明效果偏好在偏好文件里的唯一取值映射（读写共用）。
fn transparency_key(preference: TransparencyPreference) -> &'static str {
    match preference {
        TransparencyPreference::FollowSystem => "system",
        TransparencyPreference::On => "on",
        TransparencyPreference::Off => "off",
    }
}

/// [`transparency_key`] 的逆映射；未知取值返回 `None`。
fn transparency_from_key(key: &str) -> Option<TransparencyPreference> {
    [
        TransparencyPreference::FollowSystem,
        TransparencyPreference::On,
        TransparencyPreference::Off,
    ]
    .into_iter()
    .find(|preference| transparency_key(*preference) == key)
}

#[cfg(all(test, windows))]
pub(super) fn fixture_junction(link: &std::path::Path, target: &std::path::Path) {
    use std::os::windows::process::CommandExt;
    let result = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", "$ErrorActionPreference = 'Stop'; New-Item -ItemType Junction -Path $env:CCR_FIXTURE_LINK -Value $env:CCR_FIXTURE_TARGET | Out-Null"])
        .env("CCR_FIXTURE_LINK", link)
        .env("CCR_FIXTURE_TARGET", target)
        .creation_flags(0x08000000)
        .output();
    assert!(
        result.is_ok_and(|output| output.status.success()),
        "fixture junction creation failed"
    );
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn contended_preferences_lock_preserves_the_existing_file() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("preferences.json");
        let saved = DesktopPreferences {
            close_to_tray: true,
            ..Default::default()
        };
        write(Some(&path), &saved).unwrap();
        let existing = std::fs::read(&path).unwrap();
        let lock = FileLock::new(
            root.path().join("preferences.json.lock"),
            std::time::Duration::ZERO,
        )
        .unwrap();
        assert_eq!(
            write(Some(&path), &DesktopPreferences::default()),
            Err(PreferencesError::Storage)
        );
        assert_eq!(std::fs::read(&path).unwrap(), existing);
        drop(lock);
        write(Some(&path), &DesktopPreferences::default()).unwrap();
        assert!(!read(Some(&path)).unwrap().close_to_tray);
    }

    #[test]
    fn missing_tray_setting_is_legacy_but_invalid_values_block_overwrite() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("preferences.json");
        let mut value =
            serde_json::json!({"version":1,"theme":"light","language":"en","confirm_quit":true});
        std::fs::write(&path, value.to_string()).unwrap();
        assert!(!read(Some(&path)).unwrap().close_to_tray);
        for damaged in [
            serde_json::json!("true"),
            serde_json::json!(1),
            serde_json::Value::Null,
        ] {
            value["close_to_tray"] = damaged;
            let bytes = value.to_string();
            std::fs::write(&path, &bytes).unwrap();
            assert!(matches!(read(Some(&path)), Err(PreferencesError::Invalid)));
            assert_eq!(
                write(Some(&path), &DesktopPreferences::default()),
                Err(PreferencesError::Invalid)
            );
            assert_eq!(std::fs::read_to_string(&path).unwrap(), bytes);
        }
    }

    #[test]
    fn invalid_environment_never_defaults_to_local_or_replaces_the_file() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("preferences.json");
        for environment in [
            serde_json::json!({"id":"saved-ssh"}),
            serde_json::json!(null),
            serde_json::json!("ssh:"),
        ] {
            let bytes = serde_json::json!({"version":1,"theme":"light","language":"en","confirm_quit":true,"environment":environment}).to_string();
            std::fs::write(&path, &bytes).unwrap();
            assert!(matches!(read(Some(&path)), Err(PreferencesError::Invalid)));
            assert_eq!(
                write(Some(&path), &DesktopPreferences::default()),
                Err(PreferencesError::Invalid)
            );
            assert_eq!(std::fs::read_to_string(&path).unwrap(), bytes);
        }
    }

    #[test]
    fn preferences_round_trip_isolated_and_invalid_file_is_preserved() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("desktop-gpui/preferences.json");
        assert!(read(Some(&path)).unwrap() == DesktopPreferences::default());
        let selected = DesktopPreferences {
            settings_tab: SettingsTab::Environment,
            environment: EnvironmentId::Ssh("fixture-host".into()),
            theme: Preference::Dark,
            transparency: TransparencyPreference::Off,
            backdrop: Some(BackdropPreference::Solid),
            solid_cleartype: true,
            accent_preset: AccentPreset::Emerald,
            accent_follow_os: true,
            checkin_favorites: vec!["builtin-anyrouter".into()],
            checkin_catalog_view: CheckinCatalogView::Table,
            language: Language::Chinese,
            confirm_quit: false,
            close_to_tray: true,
            window: Some(WindowPlacement {
                x: 50.,
                y: 75.,
                width: 1280.,
                height: 800.,
                maximized: true,
            }),
            typography: TypographyPreferences {
                ui_font: Some("Example UI".into()),
                mono_font: Some("Example Mono".into()),
                ui_size: 18,
                mono_size: 16,
            },
        };
        write(Some(&path), &selected).unwrap();
        let before = std::fs::read(&path).unwrap();
        let mut invalid = selected.clone();
        invalid.environment = EnvironmentId::Ssh("../escape".into());
        assert_eq!(write(Some(&path), &invalid), Err(PreferencesError::Invalid));
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert!(read(Some(&path)).unwrap() == selected);
        std::fs::write(&path, b"{broken").unwrap();
        assert_eq!(
            write(Some(&path), &DesktopPreferences::default()),
            Err(PreferencesError::Invalid)
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"{broken");
    }

    #[test]
    fn version_one_without_geometry_loads_and_invalid_geometry_is_not_overwritten() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("preferences.json");
        let mut value = serde_json::json!({
            "version":1, "theme":"dark", "language":"zh", "confirm_quit":false,
        });
        std::fs::write(&path, value.to_string()).unwrap();
        let preferences = read(Some(&path)).unwrap();
        assert_eq!(preferences.typography, TypographyPreferences::default());
        assert!(preferences.window.is_none());
        assert!(preferences.theme == Preference::Dark);
        value["window"] = serde_json::json!({
            "x":0, "y":0, "width":-1, "height":800, "maximized":false,
        });
        let bytes = value.to_string();
        std::fs::write(&path, &bytes).unwrap();
        assert!(matches!(read(Some(&path)), Err(PreferencesError::Invalid)));
        assert_eq!(
            write(Some(&path), &preferences),
            Err(PreferencesError::Invalid)
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), bytes);
    }

    #[test]
    fn typography_fields_recover_independently_without_discarding_other_preferences() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("preferences.json");
        std::fs::write(
            &path,
            serde_json::json!({
                "version": 1, "theme": "dark", "language": "zh", "confirm_quit": false,
                "ui_font": "Removed font", "mono_font": "bad\nname", "ui_font_size": 99,
                "mono_font_size": 17
            })
            .to_string(),
        )
        .unwrap();
        let value = read(Some(&path)).unwrap();
        assert!(value.theme == Preference::Dark);
        assert!(value.language == Language::Chinese);
        assert!(!value.confirm_quit);
        assert_eq!(
            value.typography,
            TypographyPreferences {
                ui_font: Some("Removed font".into()),
                mono_font: None,
                ui_size: 14,
                mono_size: 17
            }
        );
        write(Some(&path), &value).unwrap();
        assert!(read(Some(&path)).unwrap() == value);
    }

    #[test]
    fn transparency_missing_or_unknown_follows_the_system_and_three_states_round_trip() {
        use crate::material::TransparencyPreference;
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("preferences.json");
        // 旧文件没有该字段：按跟随系统读取，其余偏好照常保留。
        std::fs::write(
            &path,
            r#"{"version":1,"theme":"dark","language":"zh","confirm_quit":false}"#,
        )
        .unwrap();
        let legacy = read(Some(&path)).unwrap();
        assert_eq!(legacy.transparency, TransparencyPreference::FollowSystem);
        assert!(legacy.theme == Preference::Dark);
        // 未知值或类型不对：回退为跟随系统，不把整个文件判为无效。
        for unknown in [
            serde_json::json!("glass"),
            serde_json::json!(1),
            serde_json::json!(null),
        ] {
            std::fs::write(
                &path,
                serde_json::json!({
                    "version": 1, "theme": "light", "language": "en", "confirm_quit": true,
                    "transparency": unknown,
                })
                .to_string(),
            )
            .unwrap();
            let value = read(Some(&path)).unwrap();
            assert_eq!(
                value.transparency,
                TransparencyPreference::FollowSystem,
                "{unknown}"
            );
            assert!(value.language == Language::English);
        }
        for (transparency, stored) in [
            (TransparencyPreference::FollowSystem, "system"),
            (TransparencyPreference::On, "on"),
            (TransparencyPreference::Off, "off"),
        ] {
            let selected = DesktopPreferences {
                transparency,
                theme: Preference::Dark,
                ..DesktopPreferences::default()
            };
            write(Some(&path), &selected).unwrap();
            let raw: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            assert_eq!(raw["transparency"], stored);
            assert!(read(Some(&path)).unwrap() == selected, "{stored}");
        }
    }

    #[test]
    fn oled_backdrop_migration_and_unknown_future_enums_degrade_safely() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("preferences.json");

        // Legacy file with transparency="off" and no backdrop migrates to Some(Solid).
        std::fs::write(
            &path,
            r#"{"version":1,"theme":"dark","transparency":"off","language":"zh","confirm_quit":false}"#,
        )
        .unwrap();
        let migrated = read(Some(&path)).unwrap();
        assert_eq!(migrated.transparency, TransparencyPreference::Off);
        assert_eq!(migrated.backdrop, Some(BackdropPreference::Solid));
        assert!(!migrated.solid_cleartype);
        assert_eq!(migrated.accent_preset, AccentPreset::Default);
        assert!(!migrated.accent_follow_os);

        // Legacy file with transparency="on" or "system" leaves backdrop=None (host default).
        for legacy_t in ["on", "system"] {
            std::fs::write(
                &path,
                serde_json::json!({
                    "version": 1, "theme": "light", "transparency": legacy_t,
                    "language": "en", "confirm_quit": true,
                })
                .to_string(),
            )
            .unwrap();
            let loaded = read(Some(&path)).unwrap();
            assert_eq!(loaded.backdrop, None, "legacy transparency={legacy_t}");
        }

        // Future unknown enum values degrade safely without failing the whole file.
        std::fs::write(
            &path,
            serde_json::json!({
                "version": 1,
                "theme": "black",
                "transparency": "system",
                "backdrop": "hyperglass_v2",
                "solid_cleartype": "yes",
                "accent_preset": "ultraviolet",
                "accent_follow_os": 1,
                "language": "zh",
                "confirm_quit": true,
            })
            .to_string(),
        )
        .unwrap();
        let future = read(Some(&path)).unwrap();
        assert_eq!(future.theme, Preference::Black);
        assert_eq!(future.backdrop, None);
        assert!(!future.solid_cleartype);
        assert_eq!(future.accent_preset, AccentPreset::Default);
        assert!(!future.accent_follow_os);
        assert!(future.material_request().oled_pure_black);

        // Cross-OS backdrop value (e.g. "vibrancy") is preserved across read/write.
        let cross_os = DesktopPreferences {
            theme: Preference::Black,
            backdrop: Some(BackdropPreference::Vibrancy),
            solid_cleartype: true,
            accent_preset: AccentPreset::Violet,
            accent_follow_os: true,
            ..DesktopPreferences::default()
        };
        write(Some(&path), &cross_os).unwrap();
        let raw: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(raw["theme"], "black");
        assert_eq!(raw["backdrop"], "vibrancy");
        assert_eq!(raw["solid_cleartype"], true);
        assert_eq!(raw["accent_preset"], "violet");
        assert_eq!(raw["accent_follow_os"], true);
        assert!(read(Some(&path)).unwrap() == cross_os);
    }

    #[test]
    fn checkin_catalog_preferences_tolerate_legacy_files_and_round_trip() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("preferences.json");

        // 旧配置缺少新字段时，默认为空收藏与卡片网格且不判文件无效。
        std::fs::write(
            &path,
            r#"{"version":1,"theme":"dark","language":"zh","confirm_quit":false}"#,
        )
        .unwrap();
        let legacy = read(Some(&path)).unwrap();
        assert!(legacy.checkin_favorites.is_empty());
        assert_eq!(legacy.checkin_catalog_view, CheckinCatalogView::Grid);
        assert_eq!(legacy.theme, Preference::Dark);

        // 畸形收藏数组与未知视图值应独立降级，不影响其他偏好。
        std::fs::write(
            &path,
            serde_json::json!({
                "version": 1,
                "theme": "light",
                "language": "en",
                "confirm_quit": true,
                "checkin_favorites": [" builtin-anyrouter ", "", 42, "bad\nid", "builtin-anyrouter", "builtin-x666"],
                "checkin_catalog_view": "kanban_v9"
            })
            .to_string(),
        )
        .unwrap();
        let degraded = read(Some(&path)).unwrap();
        assert_eq!(
            degraded.checkin_favorites,
            vec!["builtin-anyrouter".to_owned(), "builtin-x666".to_owned()]
        );
        assert_eq!(degraded.checkin_catalog_view, CheckinCatalogView::Grid);

        // 非数组类型收藏安全回退为空列表。
        std::fs::write(
            &path,
            serde_json::json!({
                "version": 1,
                "theme": "light",
                "language": "en",
                "confirm_quit": true,
                "checkin_favorites": "not-an-array"
            })
            .to_string(),
        )
        .unwrap();
        assert!(read(Some(&path)).unwrap().checkin_favorites.is_empty());

        // 正常保存并往返读取。
        let selected = DesktopPreferences {
            checkin_favorites: vec![
                " builtin-anyrouter ".into(),
                "builtin-anyrouter".into(),
                "builtin-sub2api".into(),
            ],
            checkin_catalog_view: CheckinCatalogView::Table,
            ..DesktopPreferences::default()
        };
        write(Some(&path), &selected).unwrap();
        let raw: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            raw["checkin_favorites"],
            serde_json::json!(["builtin-anyrouter", "builtin-sub2api"])
        );
        assert_eq!(raw["checkin_catalog_view"], "table");
        let loaded = read(Some(&path)).unwrap();
        assert_eq!(
            loaded.checkin_favorites,
            vec!["builtin-anyrouter".to_owned(), "builtin-sub2api".to_owned()]
        );
        assert_eq!(loaded.checkin_catalog_view, CheckinCatalogView::Table);
    }

    #[test]
    fn relative_fixture_preferences_have_no_storage_target() {
        let owner = ccr_app::runtime::RuntimeOwner::new().unwrap();
        let services = Services::new(
            owner.handle(),
            ConfigSource::Fixture {
                profiles: PathBuf::from("profiles.toml"),
                registry: PathBuf::from("config.toml"),
                delay: std::time::Duration::ZERO,
            },
        );
        let requests = PreferencesRequests::new(&services);
        assert!(requests.path().is_none());
        assert!(matches!(
            read(requests.path()),
            Err(PreferencesError::Storage)
        ));
        assert_eq!(
            write(requests.path(), &DesktopPreferences::default()),
            Err(PreferencesError::Storage)
        );
        owner.shutdown();
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn linked_fixture_preferences_refuse_read_and_automatic_write() {
        let root = tempfile::tempdir().unwrap();
        let fixture = root.path().join("fixture");
        let outside = root.path().join("outside");
        std::fs::create_dir_all(&fixture).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let target = outside.join("preferences.json");
        write(Some(&target), &DesktopPreferences::default()).unwrap();
        let original = std::fs::read(&target).unwrap();
        let redirected = fixture.join("desktop-gpui");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, &redirected).unwrap();
        #[cfg(windows)]
        fixture_junction(&redirected, &outside);
        let path = redirected.join("preferences.json");
        assert!(matches!(read(Some(&path)), Err(PreferencesError::Storage)));
        assert_eq!(
            write(
                Some(&path),
                &DesktopPreferences {
                    confirm_quit: false,
                    ..DesktopPreferences::default()
                }
            ),
            Err(PreferencesError::Storage),
        );
        assert_eq!(std::fs::read(&target).unwrap(), original);
    }
}
