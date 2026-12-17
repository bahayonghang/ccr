//! Isolated inputs for the opt-in Windows tray and sign-in acceptance binary.

use super::{ConfigSource, Services};
use ccr_app::runtime::RuntimeHandle;
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    time::Duration,
};

const MARKER: &[u8] = b"CCR_LIFECYCLE_FIXTURE_V1";

pub(crate) struct LifecycleFixture(PathBuf);

impl LifecycleFixture {
    pub(crate) fn prepare(exe: &Path, args: &[OsString]) -> Option<Self> {
        if !(args.is_empty() || matches!(args, [flag] if flag == "--autostart"))
            || exe.file_name()? != "ccr-gpui-lifecycle.exe"
        {
            return None;
        }
        let root = exe.parent()?;
        let suffix = root.file_name()?.to_str()?.strip_prefix("ccr-lifecycle-")?;
        if suffix.is_empty()
            || root.parent()?.canonicalize().ok()? != std::env::temp_dir().canonicalize().ok()?
        {
            return None;
        }
        let marker = root.join(".ccr-lifecycle-fixture");
        for path in [
            exe,
            &marker,
            &root.join("profiles.toml"),
            &root.join("config.toml"),
        ] {
            super::preferences::reject_redirected_path(path).ok()?;
            if !path.is_file() {
                return None;
            }
        }
        if marker.metadata().ok()?.len() != MARKER.len() as u64
            || std::fs::read(marker).ok()? != MARKER
        {
            return None;
        }
        Some(Self(root.to_owned()))
    }

    pub(crate) fn services(self, executor: RuntimeHandle) -> Services {
        let mut services = Services::new(
            executor,
            ConfigSource::Fixture {
                profiles: self.0.join("profiles.toml"),
                registry: self.0.join("config.toml"),
                delay: Duration::ZERO,
            },
        );
        services.native_lifecycle_fixture = true;
        services
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::preferences::PreferencesRequests;
    use super::*;
    use ccr_app::runtime::RuntimeOwner;
    use std::fs;

    fn inputs(root: &Path) -> PathBuf {
        let exe = root.join("ccr-gpui-lifecycle.exe");
        fs::write(&exe, b"fixture").unwrap();
        fs::write(root.join("profiles.toml"), b"").unwrap();
        fs::write(root.join("config.toml"), b"").unwrap();
        exe
    }

    #[test]
    fn rejects_missing_or_wrong_marker_other_modes_and_unscoped_roots() {
        let root = tempfile::Builder::new()
            .prefix("ccr-lifecycle-")
            .tempdir()
            .unwrap();
        let exe = inputs(root.path());
        let marker = root.path().join(".ccr-lifecycle-fixture");
        assert!(LifecycleFixture::prepare(&exe, &[]).is_none());
        fs::write(&marker, b"wrong").unwrap();
        assert!(LifecycleFixture::prepare(&exe, &["--autostart".into()]).is_none());
        fs::write(&marker, MARKER).unwrap();
        for args in [
            vec!["--probe".into()],
            vec!["--native-command-fixture".into()],
            vec!["--autostart".into(), "--probe".into()],
        ] {
            assert!(LifecycleFixture::prepare(&exe, &args).is_none());
        }
        let nested = root.path().join("ccr-lifecycle-nested");
        fs::create_dir(&nested).unwrap();
        fs::write(nested.join(".ccr-lifecycle-fixture"), MARKER).unwrap();
        assert!(LifecycleFixture::prepare(&inputs(&nested), &[]).is_none());
    }

    #[test]
    fn manual_and_login_keep_fixture_storage_and_only_enable_native_lifecycle() {
        let root = tempfile::Builder::new()
            .prefix("ccr-lifecycle-")
            .tempdir()
            .unwrap();
        let exe = inputs(root.path());
        fs::write(root.path().join(".ccr-lifecycle-fixture"), MARKER).unwrap();
        let owner = RuntimeOwner::new().unwrap();
        for args in [vec![], vec!["--autostart".into()]] {
            let services = LifecycleFixture::prepare(&exe, &args)
                .unwrap()
                .services(owner.handle());
            assert!(services.is_fixture());
            assert!(services.allow_fixture_settings(true));
            assert!(services.insights_paths().is_none());
            assert_eq!(
                PreferencesRequests::new(&services).path(),
                Some(root.path().join("desktop-gpui/preferences.json").as_path())
            );
            let plain = Services::new(owner.handle(), services.source.clone());
            assert!(!plain.native_lifecycle_enabled());
            assert!(services.native_lifecycle_enabled());
        }
        owner.shutdown();
    }
}
