//! Isolated inputs for the opt-in Windows tray and sign-in acceptance binary.

use super::{ConfigSource, Services};
use ccr_app::runtime::RuntimeHandle;
use std::{
    ffi::OsString,
    fs,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    time::Duration,
};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_READ_ATTRIBUTES, GetFileInformationByHandle,
    },
};

const MARKER: &[u8] = b"CCR_LIFECYCLE_FIXTURE_V1";

pub(crate) struct LifecycleFixture(PathBuf);

fn source(root: &Path) -> ConfigSource {
    ConfigSource::Fixture {
        profiles: root.join("profiles.toml"),
        registry: root.join("config.toml"),
        delay: Duration::ZERO,
    }
}

// 夹具还会访问 SQLite 辅助文件、迁移目录和偏好。打开任何数据库前检查整棵目录树。
fn check_tree(root: &Path) -> Option<()> {
    super::preferences::reject_redirected_path(root).ok()?;
    let mut directories = vec![root.to_owned()];
    while let Some(directory) = directories.pop() {
        for entry in fs::read_dir(directory).ok()? {
            let path = entry.ok()?.path();
            let metadata = fs::symlink_metadata(&path).ok()?;
            if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
                return None;
            }
            if metadata.is_dir() {
                directories.push(path);
                continue;
            }
            if !metadata.is_file() {
                return None;
            }
            // 硬链接不会改变规范路径。仅打开属性句柄，拒绝任何共享文件身份的条目。
            let file = fs::OpenOptions::new()
                .access_mode(FILE_READ_ATTRIBUTES.0)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
                .open(path)
                .ok()?;
            let mut info = BY_HANDLE_FILE_INFORMATION::default();
            // SAFETY: file 在调用期间持有有效句柄，info 为独占的可写输出。
            unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }.ok()?;
            if info.nNumberOfLinks != 1
                || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
            {
                return None;
            }
        }
    }
    Some(())
}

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
        check_tree(root)?;
        let marker = root.join(".ccr-lifecycle-fixture");
        for path in [
            exe,
            &marker,
            &root.join("profiles.toml"),
            &root.join("profiles.db"),
            &root.join("config.toml"),
        ] {
            if !path.is_file() {
                return None;
            }
        }
        if marker.metadata().ok()?.len() != MARKER.len() as u64
            || std::fs::read(marker).ok()? != MARKER
        {
            return None;
        }
        let catalog = super::profiles::context(&source(root), ccr_config::Platform::Claude).ok()?;
        catalog.run(|| catalog.manager().load()).ok()?;
        Some(Self(root.to_owned()))
    }

    pub(crate) fn services(self, executor: RuntimeHandle) -> Services {
        let mut services = Services::new(executor, source(&self.0));
        services.native_lifecycle_fixture = true;
        services
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::preferences::{PreferencesRequests, fixture_junction};
    use super::*;
    use ccr_app::runtime::RuntimeOwner;

    fn seed_catalog(root: &Path) {
        let catalog =
            super::super::profiles::context(&source(root), ccr_config::Platform::Claude).unwrap();
        catalog
            .run(|| {
                catalog.manager().ensure_initialized()?;
                catalog.manager().load()
            })
            .unwrap();
        assert!(
            fs::read_dir(root.join("desktop-profile-fixture/locks"))
                .unwrap()
                .next()
                .is_some()
        );
        fs::write(root.join("profiles.toml"), b"").unwrap();
        fs::write(root.join("config.toml"), b"").unwrap();
    }

    fn inputs(root: &Path) -> PathBuf {
        seed_catalog(root);
        let exe = root.join("ccr-gpui-lifecycle.exe");
        fs::write(&exe, b"fixture").unwrap();
        exe
    }

    fn marked_root() -> tempfile::TempDir {
        let root = tempfile::Builder::new()
            .prefix("ccr-lifecycle-")
            .tempdir()
            .unwrap();
        check_tree(root.path()).unwrap();
        fs::write(root.path().join(".ccr-lifecycle-fixture"), MARKER).unwrap();
        root
    }

    #[test]
    #[ignore = "explicit isolated Windows lifecycle preparation"]
    fn prepare_native_lifecycle_fixture() {
        let root = marked_root();
        seed_catalog(root.path());
        check_tree(root.path()).unwrap();
        println!(
            "CCR_LIFECYCLE_FIXTURE={}",
            root.keep().file_name().unwrap().to_string_lossy()
        );
    }

    #[test]
    fn rejects_absent_or_invalid_catalog_even_with_both_toml_files() {
        let root = marked_root();
        let exe = root.path().join("ccr-gpui-lifecycle.exe");
        for file in [
            &exe,
            &root.path().join("profiles.toml"),
            &root.path().join("config.toml"),
        ] {
            fs::write(file, b"").unwrap();
        }
        assert!(LifecycleFixture::prepare(&exe, &[]).is_none());
        fs::write(root.path().join("profiles.db"), b"invalid").unwrap();
        assert!(LifecycleFixture::prepare(&exe, &[]).is_none());
    }

    #[test]
    fn rejects_hard_links_to_catalog_ui_state_and_nested_sidecars() {
        let outside = tempfile::tempdir().unwrap();
        for name in [
            "profiles.db",
            "ui-state.db",
            "desktop-profile-fixture/history.db-wal",
        ] {
            let root = marked_root();
            let exe = inputs(root.path());
            let path = root.path().join(name);
            let target = outside.path().join(path.file_name().unwrap());
            if name == "profiles.db" {
                fs::hard_link(&path, &target).unwrap();
            } else {
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&target, b"outside").unwrap();
                fs::hard_link(&target, &path).unwrap();
            }
            let original = fs::read(&target).unwrap();
            assert!(
                LifecycleFixture::prepare(&exe, &["--autostart".into()]).is_none(),
                "{name}"
            );
            assert_eq!(fs::read(&target).unwrap(), original);
        }
    }

    #[test]
    fn rejects_junctions_before_entering_an_external_migration_home() {
        let root = marked_root();
        let exe = inputs(root.path());
        let outside = tempfile::tempdir().unwrap();
        fixture_junction(&root.path().join("ui-state-migration-home"), outside.path());
        assert!(LifecycleFixture::prepare(&exe, &[]).is_none());
        assert!(fs::read_dir(outside.path()).unwrap().next().is_none());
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
        let root = marked_root();
        let exe = inputs(root.path());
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
