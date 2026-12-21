//! 提供方伴随文件：逐级检查，不能经由链接或目录别名跨出当前来源。
use super::*;

pub(super) fn invalid() -> CcrError {
    CcrError::ConfigError("invalid session companion".into())
}

pub(super) fn checked(root: &Path, path: &Path, directory: bool) -> Result<bool> {
    // Windows 归档路径可能带规范化前缀。只统一前缀，不先解析链接或跳过逐级检查。
    #[cfg(windows)]
    let normalized;
    let relative = match path.strip_prefix(root) {
        Ok(relative) => relative,
        #[cfg(windows)]
        Err(_) if root.to_str().is_some() && path.to_str().is_some() => {
            normalized = relative_under_root(root, path).ok_or_else(invalid)?;
            normalized.as_path()
        }
        Err(_) => return Err(invalid()),
    };
    let mut current = root.to_owned();
    let mut components = relative.components();
    loop {
        let metadata = match fs::symlink_metadata(&current) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(CcrError::IoError(error)),
        };
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x400 != 0 {
                return Err(invalid());
            }
        }
        if metadata.is_symlink() {
            return Err(invalid());
        }
        match components.next() {
            Some(Component::Normal(name)) if metadata.is_dir() => current.push(name),
            None if (directory && metadata.is_dir()) || (!directory && metadata.is_file()) => break,
            _ => return Err(invalid()),
        }
    }
    let base = root.canonicalize().map_err(CcrError::IoError)?;
    let target = path.canonicalize().map_err(CcrError::IoError)?;
    if relative_under_root(&base, &target).as_deref() != Some(relative) {
        return Err(invalid());
    }
    Ok(true)
}

pub(super) fn files(root: &Path, dir: &Path, depth: usize) -> Result<Vec<PathBuf>> {
    let mut files = regular_files(root, dir, depth)?;
    files.retain(|path| path.extension().is_some_and(|ext| ext == "json"));
    Ok(files)
}

pub(super) fn regular_files(root: &Path, dir: &Path, depth: usize) -> Result<Vec<PathBuf>> {
    matching_files(root, dir, depth, |_| true)
}

pub(super) fn matching_files(
    root: &Path,
    dir: &Path,
    depth: usize,
    include: fn(&Path) -> bool,
) -> Result<Vec<PathBuf>> {
    fn visit(
        root: &Path,
        dir: &Path,
        depth: usize,
        files: &mut Vec<PathBuf>,
        include: fn(&Path) -> bool,
    ) -> Result<()> {
        for entry in fs::read_dir(dir).map_err(CcrError::IoError)? {
            let entry = entry.map_err(CcrError::IoError)?;
            let path = entry.path();
            let directory = entry.file_type().map_err(CcrError::IoError)?.is_dir();
            if !directory && !include(&path) {
                continue;
            }
            if !checked(root, &path, directory)? {
                return Err(invalid());
            }
            if directory {
                if depth > 0 {
                    visit(root, &path, depth - 1, files, include)?;
                }
            } else {
                files.push(path);
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    if checked(root, dir, true)? {
        visit(root, dir, depth, &mut files, include)?;
    }
    files.sort();
    Ok(files)
}

// 只在恢复 OpenCode 原件时兼容同盘的普通与规范前缀；保留原路径供逐级核验和身份计算。
fn opencode_relative<'a>(root: &Path, path: &'a Path) -> Option<&'a Path> {
    if let Ok(relative) = path.strip_prefix(root) {
        return Some(relative);
    }
    #[cfg(windows)]
    {
        use std::path::Prefix::{Disk, VerbatimDisk};
        let mut base = root.components();
        let mut target = path.components();
        if let (Some(Component::Prefix(a)), Some(Component::Prefix(b))) =
            (base.next(), target.next())
            && matches!((a.kind(), b.kind()), (Disk(x), VerbatimDisk(y)) | (VerbatimDisk(x), Disk(y)) if x == y)
            && root.is_absolute()
            && path.is_absolute()
            && base.all(|part| part != Component::ParentDir && Some(part) == target.next())
            && target
                .clone()
                .all(|part| matches!(part, Component::Normal(_)))
        {
            return Some(target.as_path());
        }
    }
    None
}

pub(super) fn sqlite(root: &Path, db: &Path, state: &mut String) -> Result<bool> {
    if opencode_relative(root, db) != Some(Path::new("opencode.db")) || !checked(root, db, false)? {
        return Ok(false);
    }
    sqlite_sidecars(root, db, state)?;
    Ok(true)
}

pub(super) fn sqlite_sidecars(root: &Path, db: &Path, state: &mut String) -> Result<()> {
    let wal = db.with_extension("db-wal");
    let shm = db.with_extension("db-shm");
    checked(root, &db.with_extension("db-journal"), false)?;
    let has_shm = checked(root, &shm, false)?;
    if checked(root, &wal, false)? {
        append_stat(state, &wal)?;
        // Windows 打开的文件时间可能滞后，复用 WAL 又不一定改变长度。只取两份索引头，不取锁区。
        if has_shm {
            let mut header = Vec::new();
            File::open(shm)
                .map_err(CcrError::IoError)?
                .take(96)
                .read_to_end(&mut header)
                .map_err(CcrError::IoError)?;
            state.push_str(blake3::hash(&header).to_hex().as_str());
        }
    }
    Ok(())
}

pub(super) fn identifier(path: &Path) -> Result<&str> {
    let id = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(invalid)?;
    let name = id
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    if !valid_member_id(id)
        || id.ends_with('.')
        || name.is_empty()
        || matches!(name.as_str(), "AUX" | "CON" | "NUL" | "PRN")
        || (matches!(name.get(..3), Some("COM" | "LPT"))
            && name.len() == 4
            && name.as_bytes()[3].is_ascii_digit())
    {
        return Err(invalid());
    }
    Ok(id)
}

// 老格式可省略归属；显式归属必须对应已核验的会话或消息文件。
pub(super) fn verify_owner(value: &Value, field: &str, path: &Path) -> Result<()> {
    verify_id(value, field, identifier(path)?)
}

pub(super) fn verify_id(value: &Value, field: &str, expected: &str) -> Result<()> {
    if let Some(owner) = value.get(field)
        && owner.as_str() != Some(expected)
    {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn check_bundle_source(root: &Path, path: &Path) -> Result<()> {
    let relative = opencode_relative(root, path).ok_or_else(invalid)?;
    if !relative.starts_with("storage/session")
        || relative.components().count() > 2 + OPENCODE_SESSION_DEPTH + 1
        || !checked(root, path, false)?
    {
        return Err(invalid());
    }
    Ok(())
}

// 仅从已核验的文件名派生路径。正文中的标识只用于解码时核对，不决定读取范围。
pub(super) fn bundle(
    source: &AgentSessionSourceRef,
    mut visit: impl FnMut(&Path, &[PathBuf]) -> Result<bool>,
) -> Result<()> {
    let root = &source.root;
    check_bundle_source(root, &source.physical_path)?;
    let id = identifier(&source.physical_path)?;
    for message in files(root, &root.join("storage/message").join(id), 2)? {
        let mid = identifier(&message)?;
        let parts = files(root, &root.join("storage/part").join(mid), 2)?;
        if !visit(&message, &parts)? {
            break;
        }
    }
    Ok(())
}
