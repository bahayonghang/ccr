//! 提供方伴随文件：逐级检查，不能经由链接或目录别名跨出当前来源。
use super::*;

pub(super) fn invalid() -> CcrError {
    CcrError::ConfigError("invalid session companion".into())
}

pub(super) fn checked(root: &Path, path: &Path, directory: bool) -> Result<bool> {
    let relative = path.strip_prefix(root).map_err(|_| invalid())?;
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
    fn visit(root: &Path, dir: &Path, depth: usize, files: &mut Vec<PathBuf>) -> Result<()> {
        for entry in fs::read_dir(dir).map_err(CcrError::IoError)? {
            let entry = entry.map_err(CcrError::IoError)?;
            let path = entry.path();
            let directory = entry.file_type().map_err(CcrError::IoError)?.is_dir();
            if !checked(root, &path, directory)? {
                return Err(invalid());
            }
            if directory {
                if depth > 0 {
                    visit(root, &path, depth - 1, files)?;
                }
            } else if path.extension().is_some_and(|ext| ext == "json") {
                files.push(path);
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    if checked(root, dir, true)? {
        visit(root, dir, depth, &mut files)?;
    }
    files.sort();
    Ok(files)
}

pub(super) fn sqlite(root: &Path, db: &Path, state: &mut String) -> Result<bool> {
    if db != root.join("opencode.db") || !checked(root, db, false)? {
        return Ok(false);
    }
    let wal = root.join("opencode.db-wal");
    let shm = root.join("opencode.db-shm");
    checked(root, &root.join("opencode.db-journal"), false)?;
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
    Ok(true)
}

fn identifier(value: &Value, path: &Path) -> Result<String> {
    let id = match value.get("id") {
        Some(value) => value.as_str(),
        None => path.file_stem().and_then(|stem| stem.to_str()),
    }
    .ok_or_else(invalid)?;
    let name = id
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    if !valid_member_id(id)
        || path.file_stem().and_then(|stem| stem.to_str()) != Some(id)
        || id.ends_with('.')
        || name.is_empty()
        || matches!(name.as_str(), "AUX" | "CON" | "NUL" | "PRN")
        || (matches!(name.get(..3), Some("COM" | "LPT"))
            && name.len() == 4
            && name.as_bytes()[3].is_ascii_digit())
    {
        return Err(invalid());
    }
    Ok(id.to_owned())
}

// 老格式可省略归属；显式归属必须对应已核验的会话或消息文件。
pub(super) fn verify_owner(value: &Value, field: &str, path: &Path) -> Result<()> {
    if let Some(owner) = value.get(field)
        && owner.as_str() != path.file_stem().and_then(|stem| stem.to_str())
    {
        return Err(invalid());
    }
    Ok(())
}

// 指纹只读消息头和伴随文件属性；摘要与详情沿用同一份成员选择规则。
pub(super) fn bundle(
    source: &AgentSessionSourceRef,
    mut visit: impl FnMut(&Path, Option<&Value>, &[PathBuf]) -> Result<bool>,
) -> Result<()> {
    let root = &source.root;
    let path = &source.physical_path;
    if !checked(root, path, false)? || !path.starts_with(root.join("storage/session")) {
        return Err(invalid());
    }
    let session: Value = serde_json::from_reader(File::open(path).map_err(CcrError::IoError)?)
        .map_err(|_| invalid())?;
    let id = identifier(&session, path)?;
    for message in files(root, &root.join("storage/message").join(&id), 2)? {
        let data =
            serde_json::from_reader::<_, Value>(File::open(&message).map_err(CcrError::IoError)?)
                .ok();
        let parts = match &data {
            Some(value) => {
                verify_owner(value, "sessionID", path)?;
                let mid = identifier(value, &message)?;
                files(root, &root.join("storage/part").join(mid), 2)?
            }
            None => Vec::new(),
        };
        if !visit(&message, data.as_ref(), &parts)? {
            break;
        }
    }
    Ok(())
}
