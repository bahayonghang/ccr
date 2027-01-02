// 📁 统一文件 I/O 模块
// 🎯 提供通用的配置文件读写功能，消除重复代码
//
// 设计原则：
// - 🔒 自动创建父目录
// - ⚠️ 统一错误处理
// - 🧹 代码复用 - 单一数据源
// - 📝 支持 TOML 和 JSON 格式

use crate::core::error::{CcrError, Result};
use crate::core::guarded_write::{self, WriteOptions};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::fs as async_fs;

/// 📖 读取 TOML 文件并反序列化为指定类型
///
/// # 参数
/// - `path`: 文件路径
///
/// # 返回
/// - `Ok(T)`: 成功读取并反序列化的数据
/// - `Err(CcrError)`: 文件读取或解析错误
///
/// # 示例
/// ```no_run
/// use std::path::Path;
/// use serde::Deserialize;
///
/// #[derive(Deserialize)]
/// struct Config {
///     name: String,
///     value: i32,
/// }
///
/// // 读取配置文件
/// let config: Config = ccr_core::core::fileio::read_toml(Path::new("config.toml"))?;
/// # Ok::<(), ccr_core::core::error::CcrError>(())
/// ```
pub fn read_toml<T>(path: &Path) -> Result<T>
where
    T: for<'de> Deserialize<'de>,
{
    // 读取文件内容
    let content = fs::read_to_string(path).map_err(|e| {
        CcrError::FileIoError(format!("读取配置文件 {} 失败: {}", path.display(), e))
    })?;

    // 解析 TOML
    let data: T = toml::from_str(&content).map_err(|e| {
        CcrError::FileIoError(format!("解析 TOML 文件 {} 失败: {}", path.display(), e))
    })?;

    tracing::trace!("✅ 成功读取 TOML 文件: {}", path.display());
    Ok(data)
}

/// 💾 将数据序列化为 TOML 并写入文件
///
/// # 参数
/// - `path`: 目标文件路径
/// - `value`: 要序列化的数据
///
/// # 特性
/// - 自动创建父目录（如果不存在）
/// - 使用漂亮的格式化输出
/// - guarded write（文件锁 + temp → fsync → 原子替换）
///
/// # 返回
/// - `Ok(())`: 成功写入
/// - `Err(CcrError)`: 写入或序列化错误
///
/// # 示例
/// ```no_run
/// use std::path::Path;
/// use serde::Serialize;
///
/// #[derive(Serialize)]
/// struct Config {
///     name: String,
///     value: i32,
/// }
///
/// let config = Config {
///     name: "example".to_string(),
///     value: 42,
/// };
///
/// // 写入配置文件
/// ccr_core::core::fileio::write_toml(Path::new("config.toml"), &config)?;
/// # Ok::<(), ccr_core::core::error::CcrError>(())
/// ```
pub fn write_toml<T>(path: &Path, value: &T) -> Result<()>
where
    T: Serialize,
{
    write_toml_opts(path, value, &WriteOptions::default())
}

/// Serializes `value` as pretty TOML and writes it through the guarded write
/// pipeline with explicit [`WriteOptions`] (backup policy, secret
/// permissions, lock timeout).
pub fn write_toml_opts<T>(path: &Path, value: &T, opts: &WriteOptions) -> Result<()>
where
    T: Serialize,
{
    // 序列化为 TOML（使用漂亮格式）
    let content = toml::to_string_pretty(value)
        .map_err(|e| CcrError::FileIoError(format!("序列化 TOML 数据失败: {}", e)))?;

    // 委托 guarded write：锁 + 备份 + 原子写（含 fsync 与父目录创建）
    guarded_write::write_guarded(path, content.as_bytes(), opts)?;

    tracing::trace!("✅ 成功写入 TOML 文件: {}", path.display());
    Ok(())
}

/// 📖 读取 JSON 文件并反序列化为指定类型
#[allow(dead_code)]
pub fn read_json<T>(path: &Path) -> Result<T>
where
    T: for<'de> Deserialize<'de>,
{
    let content = fs::read_to_string(path).map_err(|e| {
        CcrError::FileIoError(format!("读取 JSON 文件 {} 失败: {}", path.display(), e))
    })?;

    let data: T = serde_json::from_str(&content).map_err(|e| {
        CcrError::FileIoError(format!("解析 JSON 文件 {} 失败: {}", path.display(), e))
    })?;

    tracing::trace!("✅ 成功读取 JSON 文件: {}", path.display());
    Ok(data)
}

/// 💾 将数据序列化为 JSON 并写入文件
#[allow(dead_code)]
pub fn write_json<T>(path: &Path, value: &T) -> Result<()>
where
    T: Serialize,
{
    write_json_opts(path, value, &WriteOptions::default())
}

/// Serializes `value` as pretty JSON and writes it through the guarded write
/// pipeline with explicit [`WriteOptions`].
#[allow(dead_code)]
pub fn write_json_opts<T>(path: &Path, value: &T, opts: &WriteOptions) -> Result<()>
where
    T: Serialize,
{
    let content = serde_json::to_string_pretty(value)
        .map_err(|e| CcrError::FileIoError(format!("序列化 JSON 数据失败: {}", e)))?;

    // 委托 guarded write：锁 + 备份 + 原子写（含 fsync 与父目录创建）
    guarded_write::write_guarded(path, content.as_bytes(), opts)?;

    tracing::trace!("✅ 成功写入 JSON 文件: {}", path.display());
    Ok(())
}

/// 📖 异步读取 TOML 文件并反序列化为指定类型
#[allow(dead_code)]
pub async fn read_toml_async<T>(path: &Path) -> Result<T>
where
    T: for<'de> Deserialize<'de>,
{
    let content = async_fs::read_to_string(path).await.map_err(|e| {
        CcrError::FileIoError(format!("读取配置文件 {} 失败: {}", path.display(), e))
    })?;

    let data: T = toml::from_str(&content).map_err(|e| {
        CcrError::FileIoError(format!("解析 TOML 文件 {} 失败: {}", path.display(), e))
    })?;

    tracing::trace!("✅ 成功读取 TOML 文件: {}", path.display());
    Ok(data)
}

/// 💾 异步将数据序列化为 TOML 并写入文件
#[allow(dead_code)]
pub async fn write_toml_async<T>(path: &Path, value: &T) -> Result<()>
where
    T: Serialize,
{
    write_toml_opts_async(path, value, WriteOptions::default()).await
}

/// Async variant of [`write_toml_opts`]; the guarded write runs on the tokio
/// blocking thread pool.
#[allow(dead_code)]
pub async fn write_toml_opts_async<T>(path: &Path, value: &T, opts: WriteOptions) -> Result<()>
where
    T: Serialize,
{
    let content = toml::to_string_pretty(value)
        .map_err(|e| CcrError::FileIoError(format!("序列化 TOML 数据失败: {}", e)))?;

    // 委托 guarded write：锁 + 备份 + 原子写（含 fsync 与父目录创建）
    guarded_write::write_guarded_async(path, content.into_bytes(), opts).await?;

    tracing::trace!("✅ 成功写入 TOML 文件: {}", path.display());
    Ok(())
}

/// 📖 异步读取 JSON 文件并反序列化为指定类型
#[allow(dead_code)]
pub async fn read_json_async<T>(path: &Path) -> Result<T>
where
    T: for<'de> Deserialize<'de>,
{
    let content = async_fs::read_to_string(path).await.map_err(|e| {
        CcrError::FileIoError(format!("读取 JSON 文件 {} 失败: {}", path.display(), e))
    })?;

    let data: T = serde_json::from_str(&content).map_err(|e| {
        CcrError::FileIoError(format!("解析 JSON 文件 {} 失败: {}", path.display(), e))
    })?;

    tracing::trace!("✅ 成功读取 JSON 文件: {}", path.display());
    Ok(data)
}

/// 💾 异步将数据序列化为 JSON 并写入文件
#[allow(dead_code)]
pub async fn write_json_async<T>(path: &Path, value: &T) -> Result<()>
where
    T: Serialize,
{
    write_json_opts_async(path, value, WriteOptions::default()).await
}

/// Async variant of [`write_json_opts`]; the guarded write runs on the tokio
/// blocking thread pool.
#[allow(dead_code)]
pub async fn write_json_opts_async<T>(path: &Path, value: &T, opts: WriteOptions) -> Result<()>
where
    T: Serialize,
{
    let content = serde_json::to_string_pretty(value)
        .map_err(|e| CcrError::FileIoError(format!("序列化 JSON 数据失败: {}", e)))?;

    // 委托 guarded write：锁 + 备份 + 原子写（含 fsync 与父目录创建）
    guarded_write::write_guarded_async(path, content.into_bytes(), opts).await?;

    tracing::trace!("✅ 成功写入 JSON 文件: {}", path.display());
    Ok(())
}

/// Updates the modification timestamp (`mtime`) of `path` using `std::fs::File::set_modified`
/// (stable since Rust 1.75, preserving workspace MSRV `1.95` compatibility).
///
/// On Windows, opens the handle with `FILE_FLAG_BACKUP_SEMANTICS` so directories are also supported.
/// On Unix, attempts a read-only open first and falls back to write-only so owned read-only files work.
pub fn set_file_mtime(path: &Path, modified: SystemTime) -> io::Result<()> {
    #[cfg(windows)]
    let file = {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        fs::OpenOptions::new()
            .write(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)?
    };
    #[cfg(not(windows))]
    let file = fs::File::open(path).or_else(|_| fs::OpenOptions::new().write(true).open(path))?;

    file.set_modified(modified)
}

/// Converts a [`SystemTime`] to `(unix_seconds, subsec_nanos)` where `subsec_nanos`
/// is always in `0..1_000_000_000` (compatible with historical `filetime::FileTime` manifests).
pub fn system_time_to_unix_parts(time: SystemTime) -> (i64, u32) {
    match time.duration_since(UNIX_EPOCH) {
        Ok(dur) => (
            i64::try_from(dur.as_secs()).unwrap_or(i64::MAX),
            dur.subsec_nanos(),
        ),
        Err(err) => {
            let dur = err.duration();
            let secs = i64::try_from(dur.as_secs()).unwrap_or(i64::MAX);
            let nanos = dur.subsec_nanos();
            if nanos == 0 {
                (-secs, 0)
            } else {
                (-(secs.saturating_add(1)), 1_000_000_000 - nanos)
            }
        }
    }
}

/// Reconstructs a [`SystemTime`] from `(unix_seconds, subsec_nanos)` where
/// `subsec_nanos < 1_000_000_000`.
pub fn unix_parts_to_system_time(unix_secs: i64, nanos: u32) -> SystemTime {
    let nanos = nanos.min(999_999_999);
    if unix_secs >= 0 {
        UNIX_EPOCH
            .checked_add(Duration::new(unix_secs as u64, nanos))
            .unwrap_or(UNIX_EPOCH)
    } else if nanos == 0 {
        UNIX_EPOCH
            .checked_sub(Duration::new(unix_secs.unsigned_abs(), 0))
            .unwrap_or(UNIX_EPOCH)
    } else {
        let back_secs = unix_secs.unsigned_abs().saturating_sub(1);
        let back_nanos = 1_000_000_000 - nanos;
        UNIX_EPOCH
            .checked_sub(Duration::new(back_secs, back_nanos))
            .unwrap_or(UNIX_EPOCH)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::test_support::TestLockDirEnv;
    use serde::{Deserialize, Serialize};
    use tempfile::tempdir;

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct TestConfig {
        name: String,
        value: i32,
        enabled: bool,
    }

    #[test]
    fn test_read_write_toml() {
        let temp_dir = tempdir().unwrap();
        let _lock_dir = TestLockDirEnv::new(temp_dir.path().join("locks").as_path());
        let config_path = temp_dir.path().join("test_config.toml");

        let original = TestConfig {
            name: "test".to_string(),
            value: 42,
            enabled: true,
        };

        // 写入
        write_toml(&config_path, &original).unwrap();

        // 读取
        let loaded: TestConfig = read_toml(&config_path).unwrap();

        // 验证
        assert_eq!(loaded, original);
    }

    #[test]
    fn test_auto_create_parent_directory() {
        let temp_dir = tempdir().unwrap();
        let _lock_dir = TestLockDirEnv::new(temp_dir.path().join("locks").as_path());
        let nested_path = temp_dir.path().join("nested/dir/config.toml");

        let config = TestConfig {
            name: "test".to_string(),
            value: 42,
            enabled: true,
        };

        // 应该自动创建 nested/dir/ 目录
        write_toml(&nested_path, &config).unwrap();

        assert!(nested_path.exists());
        assert!(nested_path.parent().unwrap().exists());
    }

    #[test]
    fn test_read_nonexistent_file() {
        let result: Result<TestConfig> = read_toml(Path::new("/nonexistent/path.toml"));
        assert!(result.is_err());
    }

    #[test]
    fn test_read_invalid_toml() {
        let temp_dir = tempdir().unwrap();
        let invalid_path = temp_dir.path().join("invalid.toml");

        // 写入无效的 TOML
        fs::write(&invalid_path, "invalid toml content {{{").unwrap();

        let result: Result<TestConfig> = read_toml(&invalid_path);
        assert!(result.is_err());
    }

    #[test]
    fn test_read_write_json() {
        let temp_dir = tempdir().unwrap();
        let _lock_dir = TestLockDirEnv::new(temp_dir.path().join("locks").as_path());
        let config_path = temp_dir.path().join("test_config.json");

        let original = TestConfig {
            name: "test".to_string(),
            value: 42,
            enabled: true,
        };

        write_json(&config_path, &original).unwrap();
        let loaded: TestConfig = read_json(&config_path).unwrap();
        assert_eq!(loaded, original);
    }

    #[tokio::test]
    async fn test_read_write_toml_async() {
        let temp_dir = tempdir().unwrap();
        let _lock_dir = TestLockDirEnv::new(temp_dir.path().join("locks").as_path());
        let config_path = temp_dir.path().join("test_config_async.toml");

        let original = TestConfig {
            name: "test".to_string(),
            value: 42,
            enabled: true,
        };

        write_toml_async(&config_path, &original).await.unwrap();
        let loaded: TestConfig = read_toml_async(&config_path).await.unwrap();
        assert_eq!(loaded, original);
    }

    #[tokio::test]
    async fn test_read_write_json_async() {
        let temp_dir = tempdir().unwrap();
        let _lock_dir = TestLockDirEnv::new(temp_dir.path().join("locks").as_path());
        let config_path = temp_dir.path().join("test_config_async.json");

        let original = TestConfig {
            name: "test".to_string(),
            value: 42,
            enabled: true,
        };

        write_json_async(&config_path, &original).await.unwrap();
        let loaded: TestConfig = read_json_async(&config_path).await.unwrap();
        assert_eq!(loaded, original);
    }

    #[test]
    fn test_set_file_mtime_and_unix_parts_round_trip() {
        let temp_dir = tempdir().unwrap();
        let file_path = temp_dir.path().join("sample.txt");
        fs::write(&file_path, b"hello").unwrap();

        let target = unix_parts_to_system_time(1_700_000_000, 123_456_700);
        set_file_mtime(&file_path, target).unwrap();
        let observed = fs::metadata(&file_path).unwrap().modified().unwrap();
        assert_eq!(system_time_to_unix_parts(observed).0, 1_700_000_000);

        // 目录 mtime 同样可用（Windows 需要 FILE_FLAG_BACKUP_SEMANTICS）。
        let dir_target = unix_parts_to_system_time(1_650_000_000, 0);
        set_file_mtime(temp_dir.path(), dir_target).unwrap();
        let dir_observed = fs::metadata(temp_dir.path()).unwrap().modified().unwrap();
        assert_eq!(system_time_to_unix_parts(dir_observed).0, 1_650_000_000);

        // 覆盖正负时间戳转换的精确往返。
        for (secs, nanos) in [
            (0_i64, 0_u32),
            (1_775_000_000, 100),
            (-1, 750_000_000),
            (-5, 0),
        ] {
            let st = unix_parts_to_system_time(secs, nanos);
            assert_eq!(system_time_to_unix_parts(st), (secs, nanos));
        }
    }
}
