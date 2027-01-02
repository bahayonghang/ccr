//! Codex session trash and restore service.
//!
//! This service owns destructive session moves. It keeps a CCR-owned trash
//! manifest so deleted conversations can be restored without overwriting active
//! rollout files or `session_index.jsonl` entries.

use crate::managers::CodexConfigManager;
use ccr_core::core::error::{CcrError, Result};
use ccr_core::core::fileio::{
    set_file_mtime, system_time_to_unix_parts, unix_parts_to_system_time,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value as JsonValue, json};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;
use walkdir::WalkDir;

const SESSION_INDEX_FILE: &str = "session_index.jsonl";
const SESSION_TRASH_ROOT_DIR: &str = "session-trash";
const MANIFEST_FILE_NAME: &str = "manifest.json";
const ROLLOUT_FILE_NAME: &str = "rollout.jsonl";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CodexTrashedSessionRecord {
    pub session_id: String,
    pub title: String,
    pub cwd: Option<String>,
    pub deleted_at: DateTime<Utc>,
    pub original_relative_path: String,
    pub original_codex_home: PathBuf,
    pub trash_dir: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CodexSessionTrashSummary {
    pub requested_session_count: usize,
    pub trashed_session_count: usize,
    pub trash_root: PathBuf,
    pub trashed_sessions: Vec<CodexTrashedSessionRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CodexSessionRestoreSummary {
    pub requested_session_count: usize,
    pub restored_session_count: usize,
    pub restored_sessions: Vec<CodexTrashedSessionRecord>,
}

pub struct CodexSessionTrashService {
    codex_home: PathBuf,
}

/// A reviewed trash identity. Tokens stay opaque so callers cannot substitute a
/// different home, manifest or transcript after displaying the confirmation.
#[derive(Debug, Clone)]
pub struct CodexSessionRestorePlan {
    pub record: CodexTrashedSessionRecord,
    codex_home: PathBuf,
    manifest_version: String,
    rollout_version: String,
}

/// Metadata-only list authority; the rollout is opened only on explicit review.
#[derive(Debug, Clone)]
pub struct CodexSessionRestoreCandidate {
    record: CodexTrashedSessionRecord,
    codex_home: PathBuf,
    manifest_version: String,
}
impl CodexSessionRestoreCandidate {
    pub fn record(&self) -> &CodexTrashedSessionRecord {
        &self.record
    }
}

#[derive(Debug, Clone)]
struct ActiveSessionSnapshot {
    session_id: String,
    title: String,
    cwd: Option<String>,
    rollout_path: PathBuf,
    relative_path: PathBuf,
    session_index_entry: Option<JsonValue>,
    modified_unix_secs: i64,
    modified_nanos: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TrashedSessionManifest {
    version: u32,
    session_id: String,
    title: String,
    cwd: Option<String>,
    deleted_at: DateTime<Utc>,
    original_rollout_path: PathBuf,
    original_relative_path: String,
    original_codex_home: PathBuf,
    session_index_entry: Option<JsonValue>,
    rollout_modified_unix_secs: i64,
    rollout_modified_nanos: u32,
}

#[derive(Debug, Clone)]
struct TrashEntry {
    dir: PathBuf,
    rollout_path: PathBuf,
    manifest: TrashedSessionManifest,
    manifest_version: String,
}

#[derive(Debug, Clone)]
struct SessionIndexSnapshot {
    path: PathBuf,
    existed: bool,
    content: Option<String>,
}

impl CodexSessionTrashService {
    pub fn new() -> Result<Self> {
        let config_manager = CodexConfigManager::with_default()?;
        let codex_home = config_manager
            .config_path()
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| CcrError::ConfigError("无法解析 Codex 目录".into()))?;
        Ok(Self { codex_home })
    }

    pub fn with_codex_home<P>(codex_home: P) -> Self
    where
        P: Into<PathBuf>,
    {
        Self {
            codex_home: codex_home.into(),
        }
    }

    pub fn trash_root(&self) -> PathBuf {
        self.codex_home
            .join("backups_state")
            .join(SESSION_TRASH_ROOT_DIR)
    }

    pub fn list_trashed_sessions(&self) -> Result<Vec<CodexTrashedSessionRecord>> {
        let mut records = self
            .load_trash_entries()?
            .into_iter()
            .map(|entry| trash_entry_record(&entry))
            .collect::<Vec<_>>();
        records.sort_by(|left, right| {
            right
                .deleted_at
                .cmp(&left.deleted_at)
                .then_with(|| left.session_id.cmp(&right.session_id))
        });
        Ok(records)
    }

    pub fn trash_sessions<I, S>(&self, session_ids: I) -> Result<CodexSessionTrashSummary>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let requested_ids = normalize_session_ids(session_ids)?;
        let snapshots_by_id = self.load_active_session_snapshots()?;
        let trash_root = self.trash_root();
        fs::create_dir_all(&trash_root)?;

        let mut trashed_sessions = Vec::new();
        for session_id in &requested_ids {
            let snapshot = snapshots_by_id.get(session_id).ok_or_else(|| {
                CcrError::ResourceNotFound(format!("Codex session not found: {session_id}"))
            })?;
            let entry = self.write_snapshot_to_trash(snapshot)?;
            let index_snapshot = self.remove_session_index_entry(&snapshot.session_id)?;
            let remove_result = fs::remove_file(&snapshot.rollout_path).map_err(CcrError::IoError);
            if let Err(err) = remove_result {
                self.restore_session_index_snapshot(&index_snapshot)?;
                let _ = fs::remove_dir_all(&entry.dir);
                return Err(err);
            }
            trashed_sessions.push(trash_entry_record(&entry));
        }

        Ok(CodexSessionTrashSummary {
            requested_session_count: requested_ids.len(),
            trashed_session_count: trashed_sessions.len(),
            trash_root,
            trashed_sessions,
        })
    }

    /// Move the exact confirmed rollout to recoverable trash. A changed source
    /// returns `None` and remains active; callers must prepare a new confirmation.
    pub fn trash_session_versioned(
        &self,
        file_path: &Path,
        expected: &str,
    ) -> Result<Option<CodexSessionTrashSummary>> {
        use ccr_core::core::guarded_write::{
            VersionedWriteOutcome, content_version_token, delete_guarded_versioned,
        };
        for path in [
            file_path,
            &self.trash_root(),
            &self.codex_home.join(SESSION_INDEX_FILE),
        ] {
            reject_linked_path(path)?;
        }
        let manager = ccr_core::core::LockManager::with_default_path()?;
        let resource = format!(
            "codex_session_trash_{}",
            content_version_token(self.codex_home.to_string_lossy().as_bytes())
        );
        let _guard = manager.lock_resource(&resource, std::time::Duration::from_secs(10))?;
        let candidate = file_path.canonicalize()?;
        let root = self.codex_home.join("sessions").canonicalize()?;
        if !candidate.starts_with(&root) {
            return Err(CcrError::ValidationError(
                "Invalid Codex session source".into(),
            ));
        }
        if super::codex_session_service::CodexSessionService::new(self.codex_home.clone())
            .source_version(file_path)?
            != expected
        {
            return Ok(None);
        }
        let snapshots = self.load_active_session_snapshots()?;
        let snapshot = snapshots
            .values()
            .find(|snapshot| snapshot.rollout_path.canonicalize().ok().as_ref() == Some(&candidate))
            .ok_or_else(|| CcrError::ValidationError("Codex session identity changed".into()))?;
        let entry = self.write_snapshot_to_trash(snapshot)?;
        if content_version_token(&fs::read(&entry.rollout_path)?) != expected {
            fs::remove_dir_all(&entry.dir)?;
            return Ok(None);
        }
        let index_snapshot = self.remove_session_index_entry(&snapshot.session_id)?;
        let removed = delete_guarded_versioned(&candidate, expected);
        if !matches!(&removed, Ok(VersionedWriteOutcome::Written)) {
            self.restore_session_index_snapshot(&index_snapshot)?;
            fs::remove_dir_all(&entry.dir)?;
            return match removed {
                Ok(_) => Ok(None),
                Err(error) => Err(error),
            };
        }
        Ok(Some(CodexSessionTrashSummary {
            requested_session_count: 1,
            trashed_session_count: 1,
            trash_root: self.trash_root(),
            trashed_sessions: vec![trash_entry_record(&entry)],
        }))
    }

    pub fn prepare_restores(&self) -> Result<Vec<CodexSessionRestorePlan>> {
        let mut plans = Vec::new();
        reject_linked_path(&self.trash_root())?;
        for entry in self.load_trash_entries_impl(true)? {
            reject_linked_path(&entry.manifest.original_codex_home)?;
            let same_home = entry.manifest.original_codex_home == self.codex_home
                || entry.manifest.original_codex_home.canonicalize()?
                    == self.codex_home.canonicalize()?;
            if entry.manifest.version != 1 || !same_home {
                return Err(CcrError::ValidationError(
                    "Trash home or format changed".into(),
                ));
            }
            plans.push(CodexSessionRestorePlan {
                record: trash_entry_record(&entry),
                codex_home: self.codex_home.clone(),
                manifest_version: entry.manifest_version.clone(),
                rollout_version: trash_file_version(&entry.rollout_path)?,
            });
        }
        plans.sort_by_key(|plan| std::cmp::Reverse(plan.record.deleted_at));
        Ok(plans)
    }

    /// None means cooperative cancellation; no rollout bodies are opened.
    pub fn list_restore_candidates(
        &self,
        cancelled: impl Fn() -> bool,
    ) -> Result<Option<Vec<CodexSessionRestoreCandidate>>> {
        if cancelled() {
            return Ok(None);
        }
        let root = self.trash_root();
        reject_linked_path(&root)?;
        if !root.exists() {
            return Ok(Some(Vec::new()));
        }
        let mut candidates = Vec::new();
        for entry in fs::read_dir(&root)? {
            if cancelled() {
                return Ok(None);
            }
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let Some(entry) = self.load_native_trash_entry(&entry.path(), &cancelled)? else {
                if cancelled() {
                    return Ok(None);
                }
                continue;
            };
            if cancelled() {
                return Ok(None);
            }
            reject_linked_path(&entry.manifest.original_codex_home)?;
            let same_home = entry.manifest.original_codex_home == self.codex_home
                || entry.manifest.original_codex_home.canonicalize()?
                    == self.codex_home.canonicalize()?;
            if entry.manifest.version != 1 || !same_home {
                return Err(CcrError::ValidationError(
                    "Trash home or format changed".into(),
                ));
            }
            candidates.push(CodexSessionRestoreCandidate {
                record: trash_entry_record(&entry),
                codex_home: self.codex_home.clone(),
                manifest_version: entry.manifest_version,
            });
        }
        if cancelled() {
            return Ok(None);
        }
        candidates.sort_by_key(|candidate| std::cmp::Reverse(candidate.record.deleted_at));
        if cancelled() {
            return Ok(None);
        }
        Ok(Some(candidates))
    }

    /// A newer manifest never acquires the old candidate's review authority.
    pub fn prepare_restore(
        &self,
        candidate: &CodexSessionRestoreCandidate,
        cancelled: impl Fn() -> bool,
    ) -> Result<Option<CodexSessionRestorePlan>> {
        if cancelled() || candidate.codex_home != self.codex_home {
            return Ok(None);
        }
        let Some(entry) = self.load_native_trash_entry(&candidate.record.trash_dir, &cancelled)?
        else {
            return Ok(None);
        };
        if trash_entry_record(&entry) != candidate.record
            || entry.manifest_version != candidate.manifest_version
        {
            return Ok(None);
        }
        let Some(bytes) = read_trash_file_cancelled(&entry.rollout_path, &cancelled)? else {
            return Ok(None);
        };
        let Some(current) = self.load_native_trash_entry(&entry.dir, &cancelled)? else {
            return Ok(None);
        };
        if current.manifest_version != candidate.manifest_version
            || trash_entry_record(&current) != candidate.record
        {
            return Ok(None);
        }
        Ok(Some(CodexSessionRestorePlan {
            record: candidate.record.clone(),
            codex_home: self.codex_home.clone(),
            manifest_version: candidate.manifest_version.clone(),
            rollout_version: ccr_core::core::guarded_write::content_version_token(&bytes),
        }))
    }

    fn load_native_trash_entry(
        &self,
        dir: &Path,
        cancelled: &impl Fn() -> bool,
    ) -> Result<Option<TrashEntry>> {
        if cancelled() {
            return Ok(None);
        }
        if dir.parent() != Some(self.trash_root().as_path()) {
            return Err(CcrError::ValidationError("Invalid trash identity".into()));
        }
        let path = dir.join(MANIFEST_FILE_NAME);
        reject_linked_path(&path)?;
        if !path.exists() {
            return Ok(None);
        }
        let Some(content) = read_trash_file_cancelled(&path, cancelled)? else {
            return Ok(None);
        };
        let manifest = serde_json::from_slice(&content)
            .map_err(|_| CcrError::ConfigError("Invalid trash manifest".into()))?;
        Ok(Some(TrashEntry {
            dir: dir.to_path_buf(),
            rollout_path: dir.join(ROLLOUT_FILE_NAME),
            manifest,
            manifest_version: ccr_core::core::guarded_write::content_version_token(&content),
        }))
    }

    /// Restore only the exact manifest and payload reviewed by the caller.
    /// A stale decision returns false without changing either active or trash data.
    pub fn restore_versioned(&self, plan: &CodexSessionRestorePlan) -> Result<bool> {
        use ccr_core::core::{LockManager, guarded_write::content_version_token};
        if plan.codex_home != self.codex_home {
            return Ok(false);
        }
        reject_linked_path(&self.trash_root())?;
        let manager = LockManager::with_default_path()?;
        let resource = format!(
            "codex_session_trash_{}",
            content_version_token(self.codex_home.to_string_lossy().as_bytes())
        );
        let _guard = manager.lock_resource(&resource, std::time::Duration::from_secs(10))?;
        let Some(entry) = self.load_native_trash_entry(&plan.record.trash_dir, &|| false)? else {
            return Ok(false);
        };
        if trash_entry_record(&entry) != plan.record
            || entry.manifest_version != plan.manifest_version
        {
            return Ok(false);
        }
        reject_linked_path(&self.resolve_restore_target(&entry.manifest)?)?;
        reject_linked_path(&self.codex_home.join(SESSION_INDEX_FILE))?;
        if !self.restore_trash_entry_versioned(&entry, Some(&plan.rollout_version))? {
            return Ok(false);
        }
        super::codex_session_service::CodexSessionService::new(self.codex_home.clone())
            .invalidate_inventory_cache()?;
        Ok(true)
    }

    pub fn restore_sessions<I, S>(&self, session_ids: I) -> Result<CodexSessionRestoreSummary>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let requested_ids = normalize_session_ids(session_ids)?;
        let entries = self.load_trash_entries()?;
        let mut entries_by_id = BTreeMap::new();
        for entry in entries {
            entries_by_id
                .entry(entry.manifest.session_id.clone())
                .or_insert(entry);
        }

        let mut restored_sessions = Vec::new();
        for session_id in &requested_ids {
            let entry = entries_by_id.get(session_id).ok_or_else(|| {
                CcrError::ResourceNotFound(format!("Trashed Codex session not found: {session_id}"))
            })?;
            self.restore_trash_entry(entry)?;
            restored_sessions.push(trash_entry_record(entry));
        }

        Ok(CodexSessionRestoreSummary {
            requested_session_count: requested_ids.len(),
            restored_session_count: restored_sessions.len(),
            restored_sessions,
        })
    }

    fn load_active_session_snapshots(&self) -> Result<BTreeMap<String, ActiveSessionSnapshot>> {
        let session_index = self.read_session_index_map()?;
        let mut snapshots = BTreeMap::new();

        for root_name in ["sessions", "archived_sessions"] {
            let root = self.codex_home.join(root_name);
            if !root.exists() {
                continue;
            }
            for rollout_path in collect_rollout_files(&root) {
                let Some(meta) = read_rollout_session_meta(&rollout_path)? else {
                    continue;
                };
                let Some(session_id) = session_meta_id(&meta) else {
                    continue;
                };
                let relative_path = rollout_path
                    .strip_prefix(&self.codex_home)
                    .unwrap_or(rollout_path.as_path())
                    .to_path_buf();
                let metadata = fs::metadata(&rollout_path)?;
                let (modified_unix_secs, modified_nanos) =
                    system_time_to_unix_parts(metadata.modified()?);
                let title = session_index
                    .get(&session_id)
                    .and_then(session_index_title)
                    .or_else(|| read_first_user_message(&rollout_path).ok().flatten())
                    .unwrap_or_else(|| session_id.clone());
                let cwd = session_meta_cwd(&meta);

                snapshots
                    .entry(session_id.clone())
                    .or_insert(ActiveSessionSnapshot {
                        session_id: session_id.clone(),
                        title,
                        cwd,
                        rollout_path,
                        relative_path,
                        session_index_entry: session_index.get(&session_id).cloned(),
                        modified_unix_secs,
                        modified_nanos,
                    });
            }
        }

        Ok(snapshots)
    }

    fn write_snapshot_to_trash(&self, snapshot: &ActiveSessionSnapshot) -> Result<TrashEntry> {
        let entry_dir = self.trash_root().join(format!(
            "{}-{}",
            Utc::now().format("%Y%m%dT%H%M%S%3fZ"),
            sanitize_path_part(&snapshot.session_id)
        ));
        fs::create_dir_all(&entry_dir)?;
        let rollout_target = entry_dir.join(ROLLOUT_FILE_NAME);
        fs::copy(&snapshot.rollout_path, &rollout_target)?;

        let manifest = TrashedSessionManifest {
            version: 1,
            session_id: snapshot.session_id.clone(),
            title: snapshot.title.clone(),
            cwd: snapshot.cwd.clone(),
            deleted_at: Utc::now(),
            original_rollout_path: snapshot.rollout_path.clone(),
            original_relative_path: snapshot.relative_path.to_string_lossy().replace('\\', "/"),
            original_codex_home: self.codex_home.clone(),
            session_index_entry: Some(
                snapshot
                    .session_index_entry
                    .clone()
                    .unwrap_or_else(|| build_session_index_entry(snapshot)),
            ),
            rollout_modified_unix_secs: snapshot.modified_unix_secs,
            rollout_modified_nanos: snapshot.modified_nanos,
        };

        let manifest_text = serde_json::to_string_pretty(&manifest)
            .map_err(|err| CcrError::ConfigError(format!("序列化会话废纸篓清单失败: {err}")))?;
        write_text_atomic(
            &entry_dir.join(MANIFEST_FILE_NAME),
            &format!("{manifest_text}\n"),
        )?;

        Ok(TrashEntry {
            dir: entry_dir,
            rollout_path: rollout_target,
            manifest,
            manifest_version: ccr_core::core::guarded_write::content_version_token(
                manifest_text.as_bytes(),
            ),
        })
    }

    fn remove_session_index_entry(&self, session_id: &str) -> Result<SessionIndexSnapshot> {
        let snapshot = self.read_session_index_snapshot()?;
        let Some(content) = snapshot.content.as_deref() else {
            return Ok(snapshot);
        };

        let retained = content
            .lines()
            .filter(|line| {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    return false;
                }
                serde_json::from_str::<JsonValue>(trimmed)
                    .ok()
                    .and_then(|value| {
                        value
                            .get("id")
                            .and_then(JsonValue::as_str)
                            .map(str::to_string)
                    })
                    .map(|id| id != session_id)
                    .unwrap_or(true)
            })
            .map(str::to_string)
            .collect::<Vec<_>>();
        let next = if retained.is_empty() {
            String::new()
        } else {
            format!("{}\n", retained.join("\n"))
        };
        write_text_atomic(&snapshot.path, &next)?;
        Ok(snapshot)
    }

    fn restore_trash_entry(&self, entry: &TrashEntry) -> Result<()> {
        self.restore_trash_entry_versioned(entry, None).map(|_| ())
    }

    fn restore_trash_entry_versioned(
        &self,
        entry: &TrashEntry,
        expected: Option<&str>,
    ) -> Result<bool> {
        if !entry.rollout_path.exists() {
            return Err(CcrError::ResourceNotFound(format!(
                "Trashed rollout file not found: {}",
                entry.rollout_path.display()
            )));
        }

        let target_path = self.resolve_restore_target(&entry.manifest)?;
        if target_path.exists() {
            return Err(CcrError::ValidationError(format!(
                "目标 rollout 已存在，无法恢复: {}",
                target_path.display()
            )));
        }

        let index_snapshot = self.read_session_index_snapshot()?;
        if session_index_contains_id(
            index_snapshot.content.as_deref(),
            &entry.manifest.session_id,
        )? {
            return Err(CcrError::ValidationError(format!(
                "session_index.jsonl 已存在会话，无法恢复: {}",
                entry.manifest.session_id
            )));
        }

        if let Some(parent) = target_path.parent() {
            fs::create_dir_all(parent)?;
        }
        use ccr_core::core::guarded_write::{
            VersionedWriteOutcome, WriteOptions, write_guarded_versioned,
        };
        if let Some(expected) = expected {
            reject_linked_path(&entry.rollout_path)?;
            reject_linked_path(&target_path)?;
            let bytes = read_trash_file(&entry.rollout_path)?;
            if ccr_core::core::guarded_write::content_version_token(&bytes) != expected {
                return Ok(false);
            }
            if write_guarded_versioned(
                &target_path,
                &bytes,
                "",
                &WriteOptions {
                    secret: true,
                    ..Default::default()
                },
            )? != VersionedWriteOutcome::Written
            {
                return Err(CcrError::ValidationError(
                    "Restore target already exists".into(),
                ));
            }
        } else {
            fs::copy(&entry.rollout_path, &target_path)?;
        }
        let mtime = unix_parts_to_system_time(
            entry.manifest.rollout_modified_unix_secs,
            entry.manifest.rollout_modified_nanos,
        );
        set_file_mtime(&target_path, mtime)
            .map_err(|err| CcrError::FileIoError(format!("恢复 rollout 修改时间失败: {err}")))?;

        let restore_result = self.append_session_index_entry(
            index_snapshot.content.as_deref(),
            entry.manifest.session_index_entry.as_ref(),
            expected.is_some(),
        );
        if let Err(err) = restore_result {
            if let Some(expected) = expected {
                // A concurrent external index edit is preserved. Remove only
                // our exact rollout, never another writer's replacement.
                use ccr_core::core::guarded_write::delete_guarded_versioned;
                let _ = delete_guarded_versioned(&target_path, expected)?;
            } else {
                let _ = fs::remove_file(&target_path);
                self.restore_session_index_snapshot(&index_snapshot)?;
            }
            return Err(err);
        }

        if let Err(err) = fs::remove_dir_all(&entry.dir) {
            return Err(CcrError::FileIoError(format!(
                "会话已恢复，但清理废纸篓条目失败 ({}): {}",
                entry.dir.display(),
                err
            )));
        }
        Ok(true)
    }

    fn resolve_restore_target(&self, manifest: &TrashedSessionManifest) -> Result<PathBuf> {
        let relative = normalize_manifest_relative_path(&manifest.original_relative_path)?;
        Ok(self.codex_home.join(relative))
    }

    fn append_session_index_entry(
        &self,
        original_content: Option<&str>,
        entry: Option<&JsonValue>,
        versioned: bool,
    ) -> Result<()> {
        let entry = entry
            .ok_or_else(|| CcrError::ConfigError("废纸篓清单缺少 session_index 条目".into()))?;
        let serialized = serde_json::to_string(entry).map_err(|err| {
            CcrError::ConfigError(format!("序列化 session_index 条目失败: {err}"))
        })?;
        let mut lines = original_content
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>();
        lines.push(serialized);
        let path = self.codex_home.join(SESSION_INDEX_FILE);
        let content = format!("{}\n", lines.join("\n"));
        if versioned {
            use ccr_core::core::guarded_write::{
                VersionedWriteOutcome, WriteOptions, content_version_token, write_guarded_versioned,
            };
            let expected = original_content
                .map(|text| content_version_token(text.as_bytes()))
                .unwrap_or_default();
            if write_guarded_versioned(
                &path,
                content.as_bytes(),
                &expected,
                &WriteOptions {
                    secret: true,
                    ..Default::default()
                },
            )? != VersionedWriteOutcome::Written
            {
                return Err(CcrError::ValidationError(
                    "Session index changed during restore".into(),
                ));
            }
            Ok(())
        } else {
            write_text_atomic(&path, &content)
        }
    }

    fn read_session_index_snapshot(&self) -> Result<SessionIndexSnapshot> {
        let path = self.codex_home.join(SESSION_INDEX_FILE);
        let content = if path.exists() {
            Some(fs::read_to_string(&path)?)
        } else {
            None
        };
        Ok(SessionIndexSnapshot {
            path,
            existed: content.is_some(),
            content,
        })
    }

    fn restore_session_index_snapshot(&self, snapshot: &SessionIndexSnapshot) -> Result<()> {
        if snapshot.existed {
            write_text_atomic(
                &snapshot.path,
                snapshot.content.as_deref().unwrap_or_default(),
            )?;
        } else if snapshot.path.exists() {
            fs::remove_file(&snapshot.path)?;
        }
        Ok(())
    }

    fn read_session_index_map(&self) -> Result<BTreeMap<String, JsonValue>> {
        let snapshot = self.read_session_index_snapshot()?;
        let mut entries = BTreeMap::new();
        let Some(content) = snapshot.content else {
            return Ok(entries);
        };

        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(value) = serde_json::from_str::<JsonValue>(trimmed) else {
                continue;
            };
            let Some(id) = value.get("id").and_then(JsonValue::as_str) else {
                continue;
            };
            entries.insert(id.to_string(), value);
        }
        Ok(entries)
    }

    fn load_trash_entries(&self) -> Result<Vec<TrashEntry>> {
        self.load_trash_entries_impl(false)
    }

    fn load_trash_entries_impl(&self, bounded: bool) -> Result<Vec<TrashEntry>> {
        let root = self.trash_root();
        if !root.exists() {
            return Ok(Vec::new());
        }

        let mut entries = Vec::new();
        for entry in fs::read_dir(&root)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let dir = entry.path();
            let manifest_path = dir.join(MANIFEST_FILE_NAME);
            if !manifest_path.exists() {
                continue;
            }
            let content = if bounded {
                read_trash_file(&manifest_path)?
            } else {
                fs::read(&manifest_path)?
            };
            let manifest: TrashedSessionManifest =
                serde_json::from_slice(&content).map_err(|err| {
                    CcrError::ConfigError(format!(
                        "解析会话废纸篓清单失败 ({}): {}",
                        manifest_path.display(),
                        err
                    ))
                })?;
            entries.push(TrashEntry {
                dir,
                rollout_path: entry.path().join(ROLLOUT_FILE_NAME),
                manifest,
                manifest_version: ccr_core::core::guarded_write::content_version_token(&content),
            });
        }
        Ok(entries)
    }
}

fn read_trash_file(path: &Path) -> Result<Vec<u8>> {
    read_trash_file_cancelled(path, &|| false)?
        .ok_or_else(|| CcrError::ValidationError("Trash read cancelled".into()))
}

fn read_trash_file_cancelled(
    path: &Path,
    cancelled: &impl Fn() -> bool,
) -> Result<Option<Vec<u8>>> {
    use std::io::Read;
    if cancelled() {
        return Ok(None);
    }
    reject_linked_path(path)?;
    if !fs::metadata(path)?.is_file() {
        return Err(CcrError::ValidationError(
            "Trash input must be a regular file".into(),
        ));
    }
    const LIMIT: u64 = super::codex_session_service::NATIVE_SESSION_LIMIT;
    let mut bytes = Vec::new();
    let mut file = File::open(path)?.take(LIMIT + 1);
    let mut chunk = [0u8; 64 * 1024];
    loop {
        if cancelled() {
            return Ok(None);
        }
        let count = file.read(&mut chunk)?;
        if count == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..count]);
    }
    if bytes.len() as u64 > LIMIT {
        return Err(CcrError::ValidationError(
            "Trash file exceeds restore limit".into(),
        ));
    }
    Ok(Some(bytes))
}

fn trash_file_version(path: &Path) -> Result<String> {
    Ok(ccr_core::core::guarded_write::content_version_token(
        &read_trash_file(path)?,
    ))
}

pub(super) fn reject_linked_path(path: &Path) -> Result<()> {
    if !path.is_absolute() {
        return Err(CcrError::ValidationError(
            "Session paths must be absolute".into(),
        ));
    }
    for ancestor in path.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(metadata) => {
                let linked = metadata.file_type().is_symlink();
                #[cfg(windows)]
                let linked = {
                    use std::os::windows::fs::MetadataExt;
                    linked || metadata.file_attributes() & 0x400 != 0
                };
                if linked {
                    return Err(CcrError::ValidationError(
                        "Linked session paths are unsupported".into(),
                    ));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn normalize_session_ids<I, S>(session_ids: I) -> Result<Vec<String>>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    for session_id in session_ids {
        let trimmed = session_id.as_ref().trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen.insert(trimmed.to_string()) {
            result.push(trimmed.to_string());
        }
    }
    if result.is_empty() {
        return Err(CcrError::ValidationError(
            "请至少提供一个 Codex session id".into(),
        ));
    }
    Ok(result)
}

fn collect_rollout_files(root: &Path) -> Vec<PathBuf> {
    WalkDir::new(root)
        .max_open(10)
        .into_iter()
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_type().is_file())
        .filter_map(|entry| {
            let path = entry.into_path();
            let file_name = path.file_name().and_then(OsStr::to_str)?;
            (file_name.starts_with("rollout-") && file_name.ends_with(".jsonl")).then_some(path)
        })
        .collect()
}

fn read_rollout_session_meta(path: &Path) -> Result<Option<JsonValue>> {
    let file = File::open(path)?;
    let reader = BufReader::new(file);
    for line in reader.lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let value: JsonValue = serde_json::from_str(trimmed)
            .map_err(|err| CcrError::ConfigError(format!("解析 rollout 首行失败: {err}")))?;
        if value.get("type").and_then(JsonValue::as_str) == Some("session_meta") {
            return Ok(Some(value));
        }
        return Ok(None);
    }
    Ok(None)
}

fn read_first_user_message(path: &Path) -> Result<Option<String>> {
    let file = File::open(path)?;
    let reader = BufReader::new(file);
    for line in reader.lines() {
        let line = line?;
        let Ok(value) = serde_json::from_str::<JsonValue>(line.trim()) else {
            continue;
        };
        if let Some(message) = value
            .get("payload")
            .filter(|_| value.get("type").and_then(JsonValue::as_str) == Some("event_msg"))
            .filter(|payload| {
                payload.get("type").and_then(JsonValue::as_str) == Some("user_message")
            })
            .and_then(|payload| payload.get("message"))
            .and_then(JsonValue::as_str)
        {
            return Ok(Some(message.to_string()));
        }
    }
    Ok(None)
}

fn session_meta_id(meta: &JsonValue) -> Option<String> {
    meta.get("payload")
        .and_then(|payload| payload.get("id").or_else(|| payload.get("session_id")))
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| {
            meta.get("id")
                .or_else(|| meta.get("session_id"))
                .and_then(JsonValue::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        })
}

fn session_meta_cwd(meta: &JsonValue) -> Option<String> {
    meta.get("payload")
        .and_then(|payload| payload.get("cwd"))
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn session_index_title(entry: &JsonValue) -> Option<String> {
    ["thread_name", "threadName", "title", "name"]
        .iter()
        .filter_map(|key| entry.get(*key))
        .find_map(JsonValue::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn session_index_contains_id(content: Option<&str>, session_id: &str) -> Result<bool> {
    let Some(content) = content else {
        return Ok(false);
    };
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let value: JsonValue = serde_json::from_str(trimmed).map_err(|err| {
            CcrError::ConfigError(format!("解析 session_index.jsonl 条目失败: {err}"))
        })?;
        if value.get("id").and_then(JsonValue::as_str) == Some(session_id) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn build_session_index_entry(snapshot: &ActiveSessionSnapshot) -> JsonValue {
    json!({
        "id": snapshot.session_id,
        "thread_name": if snapshot.title.trim().is_empty() {
            "Untitled"
        } else {
            snapshot.title.as_str()
        },
        "updated_at": DateTime::<Utc>::from_timestamp(snapshot.modified_unix_secs, 0)
            .unwrap_or_else(Utc::now)
            .to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
    })
}

fn trash_entry_record(entry: &TrashEntry) -> CodexTrashedSessionRecord {
    CodexTrashedSessionRecord {
        session_id: entry.manifest.session_id.clone(),
        title: entry.manifest.title.clone(),
        cwd: entry.manifest.cwd.clone(),
        deleted_at: entry.manifest.deleted_at,
        original_relative_path: entry.manifest.original_relative_path.clone(),
        original_codex_home: entry.manifest.original_codex_home.clone(),
        trash_dir: entry.dir.clone(),
    }
}

fn normalize_manifest_relative_path(relative_path: &str) -> Result<PathBuf> {
    let path = PathBuf::from(relative_path);
    if path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err(CcrError::ValidationError(
            "废纸篓清单中的相对路径不安全".into(),
        ));
    }
    let first = path
        .components()
        .next()
        .ok_or_else(|| CcrError::ValidationError("废纸篓清单缺少原始 rollout 相对路径".into()))?;
    let first_text = first.as_os_str().to_string_lossy();
    if first_text != "sessions" && first_text != "archived_sessions" {
        return Err(CcrError::ValidationError(
            "废纸篓清单的原始路径必须位于 sessions 或 archived_sessions".into(),
        ));
    }
    Ok(path)
}

fn sanitize_path_part(value: &str) -> String {
    value
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

fn write_text_atomic(path: &Path, content: &str) -> Result<()> {
    let temp_file = if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
        NamedTempFile::new_in(parent)
    } else {
        NamedTempFile::new()
    }
    .map_err(|err| CcrError::FileIoError(format!("创建临时文件失败: {err}")))?;
    {
        let mut file = File::create(temp_file.path())?;
        file.write_all(content.as_bytes())?;
        file.flush()?;
    }
    temp_file
        .persist(path)
        .map_err(|err| CcrError::FileIoError(format!("原子替换文件失败: {err}")))?;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn create_service() -> (CodexSessionTrashService, tempfile::TempDir) {
        let dir = tempdir().unwrap();
        let codex_home = dir.path().join(".codex");
        fs::create_dir_all(codex_home.join("sessions/2026/04/09")).unwrap();
        fs::create_dir_all(codex_home.join("archived_sessions/2026/04/08")).unwrap();
        (CodexSessionTrashService::with_codex_home(codex_home), dir)
    }

    fn write_rollout(path: &Path, id: &str, cwd: &str) {
        let content = format!(
            "{{\"timestamp\":\"2026-04-09T00:00:00.000Z\",\"type\":\"session_meta\",\"payload\":{{\"id\":\"{}\",\"cwd\":\"{}\",\"model_provider\":\"openai\"}}}}\n{{\"timestamp\":\"2026-04-09T00:00:01.000Z\",\"type\":\"event_msg\",\"payload\":{{\"type\":\"user_message\",\"message\":\"hello {}\"}}}}\n",
            id,
            cwd.replace('\\', "\\\\"),
            id
        );
        fs::write(path, content).unwrap();
    }

    fn write_session_index(codex_home: &Path, content: &str) {
        fs::write(codex_home.join(SESSION_INDEX_FILE), content).unwrap();
    }

    #[test]
    fn list_trashed_sessions_is_empty_when_trash_root_missing() {
        let (service, _dir) = create_service();

        let records = service.list_trashed_sessions().unwrap();

        assert!(records.is_empty());
    }

    #[test]
    fn confirmed_source_version_conflict_keeps_rollout_and_success_is_recoverable() {
        let (service, root) = create_service();
        let rollout = service
            .codex_home
            .join("sessions/2026/04/09/rollout-versioned.jsonl");
        write_rollout(&rollout, "thread-versioned", "/fixture");
        let original = fs::read(&rollout).unwrap();
        let reader = super::super::codex_session_service::CodexSessionService::new(
            service.codex_home.clone(),
        );
        let token = reader.source_version(&rollout).unwrap();
        let mut changed = original.clone();
        changed.push(b'\n');
        fs::write(&rollout, &changed).unwrap();
        let apply = |version: &str| {
            ccr_core::core::LockManager::with_scoped_directory(&root.path().join("locks"), || {
                service.trash_session_versioned(&rollout, version)
            })
            .unwrap()
        };
        assert!(apply(&token).is_none());
        assert_eq!(fs::read(&rollout).unwrap(), changed);
        assert!(!service.trash_root().exists());
        let current = reader.source_version(&rollout).unwrap();
        assert_eq!(apply(&current).unwrap().trashed_session_count, 1);
        assert!(!rollout.exists());
        ccr_core::core::LockManager::with_scoped_directory(&root.path().join("locks"), || {
            service.restore_sessions(["thread-versioned"])
        })
        .unwrap();
        assert_eq!(fs::read(&rollout).unwrap(), changed);
    }

    #[test]
    fn trash_moves_rollout_and_removes_session_index_entry() {
        let (service, _dir) = create_service();
        let rollout = service
            .codex_home
            .join("sessions/2026/04/09/rollout-trash-one.jsonl");
        write_rollout(&rollout, "thread-trash-one", r"E:\Repo");
        write_session_index(
            &service.codex_home,
            "{\"id\":\"thread-trash-one\",\"thread_name\":\"Trash One\",\"updated_at\":\"2026-04-09T00:00:00.000000Z\"}\n",
        );

        let summary = service.trash_sessions(["thread-trash-one"]).unwrap();

        assert_eq!(summary.trashed_session_count, 1);
        assert!(!rollout.exists());
        let index = fs::read_to_string(service.codex_home.join(SESSION_INDEX_FILE)).unwrap();
        assert!(!index.contains("thread-trash-one"));
        let listed = service.list_trashed_sessions().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].session_id, "thread-trash-one");
    }

    #[test]
    fn trash_handles_multiple_sessions() {
        let (service, _dir) = create_service();
        let first = service
            .codex_home
            .join("sessions/2026/04/09/rollout-trash-a.jsonl");
        let second = service
            .codex_home
            .join("archived_sessions/2026/04/08/rollout-trash-b.jsonl");
        write_rollout(&first, "thread-trash-a", r"E:\RepoA");
        write_rollout(&second, "thread-trash-b", r"E:\RepoB");

        let summary = service
            .trash_sessions(["thread-trash-a", "thread-trash-b"])
            .unwrap();

        assert_eq!(summary.trashed_session_count, 2);
        assert!(!first.exists());
        assert!(!second.exists());
        assert_eq!(service.list_trashed_sessions().unwrap().len(), 2);
    }

    #[test]
    fn restore_recreates_rollout_appends_index_and_removes_trash_entry() {
        let (service, _dir) = create_service();
        let rollout = service
            .codex_home
            .join("sessions/2026/04/09/rollout-restore-one.jsonl");
        write_rollout(&rollout, "thread-restore-one", r"E:\Repo");
        let mtime = unix_parts_to_system_time(1_775_000_000, 100);
        set_file_mtime(&rollout, mtime).unwrap();

        service.trash_sessions(["thread-restore-one"]).unwrap();
        assert!(!rollout.exists());

        let summary =
            ccr_core::core::LockManager::with_scoped_directory(&_dir.path().join("locks"), || {
                service.restore_sessions(["thread-restore-one"])
            })
            .unwrap();

        assert_eq!(summary.restored_session_count, 1);
        assert!(rollout.exists());
        let index = fs::read_to_string(service.codex_home.join(SESSION_INDEX_FILE)).unwrap();
        assert!(index.contains(r#""id":"thread-restore-one""#));
        let actual_mtime = fs::metadata(&rollout).unwrap().modified().unwrap();
        assert_eq!(actual_mtime, mtime);
        assert!(service.list_trashed_sessions().unwrap().is_empty());
    }

    #[test]
    fn restore_refuses_existing_rollout_and_keeps_trash_entry() {
        let (service, _dir) = create_service();
        let rollout = service
            .codex_home
            .join("sessions/2026/04/09/rollout-conflict.jsonl");
        write_rollout(&rollout, "thread-conflict", r"E:\Repo");

        service.trash_sessions(["thread-conflict"]).unwrap();
        write_rollout(&rollout, "thread-other", r"E:\Repo");

        let err = service.restore_sessions(["thread-conflict"]).unwrap_err();

        assert!(err.to_string().contains("rollout"));
        assert_eq!(service.list_trashed_sessions().unwrap().len(), 1);
    }

    #[test]
    fn legacy_restore_accepts_an_explicit_relative_codex_home() {
        let working = std::env::current_dir().unwrap();
        let root = tempfile::tempdir_in(&working).unwrap();
        let relative = root.path().strip_prefix(&working).unwrap().join("codex");
        let service = CodexSessionTrashService::with_codex_home(&relative);
        let rollout = relative.join("sessions/2026/11/06/rollout-relative.jsonl");
        fs::create_dir_all(rollout.parent().unwrap()).unwrap();
        write_rollout(&rollout, "thread-relative", "/fixture");
        let original = fs::read(&rollout).unwrap();
        ccr_core::core::LockManager::with_scoped_directory(&root.path().join("locks"), || {
            service.trash_sessions(["thread-relative"])?;
            assert!(!rollout.exists());
            service.restore_sessions(["thread-relative"])
        })
        .unwrap();
        assert_eq!(fs::read(&rollout).unwrap(), original);
        assert!(service.list_trashed_sessions().unwrap().is_empty());
        assert!(
            service.prepare_restores().is_err(),
            "native home remains absolute-only"
        );
    }

    #[test]
    fn candidate_listing_never_opens_payload_and_review_keeps_manifest_authority() {
        let (service, _dir) = create_service();
        let selected = service
            .codex_home
            .join("sessions/2026/04/09/rollout-selected.jsonl");
        let unavailable = service
            .codex_home
            .join("sessions/2026/04/09/rollout-unavailable.jsonl");
        write_rollout(&selected, "selected", "/fixture");
        write_rollout(&unavailable, "unavailable", "/fixture");
        service.trash_sessions(["selected", "unavailable"]).unwrap();
        let records = service.list_trashed_sessions().unwrap();
        let unavailable = records
            .iter()
            .find(|row| row.session_id == "unavailable")
            .unwrap()
            .trash_dir
            .join(ROLLOUT_FILE_NAME);
        fs::remove_file(&unavailable).unwrap();
        fs::create_dir(&unavailable).unwrap(); // Opening/reading this as a payload fails.
        let candidates = service.list_restore_candidates(|| false).unwrap().unwrap();
        assert_eq!(candidates.len(), 2);
        let candidate = candidates
            .iter()
            .find(|item| item.record().session_id == "selected")
            .unwrap();
        assert!(
            service
                .prepare_restore(candidate, || false)
                .unwrap()
                .is_some()
        );
        let other = candidates
            .iter()
            .find(|item| item.record().session_id == "unavailable")
            .unwrap();
        assert!(service.prepare_restore(other, || false).is_err());
        let manifest = candidate.record().trash_dir.join(MANIFEST_FILE_NAME);
        let original = fs::read(&manifest).unwrap();
        let mut changed = original.clone();
        changed.push(b' ');
        fs::write(&manifest, changed).unwrap(); // Same parsed metadata, different reviewed bytes.
        assert!(
            service
                .prepare_restore(candidate, || false)
                .unwrap()
                .is_none()
        );
        fs::write(&manifest, original).unwrap();
        let payload = candidate.record().trash_dir.join(ROLLOUT_FILE_NAME);
        File::options()
            .write(true)
            .open(payload)
            .unwrap()
            .set_len(super::super::codex_session_service::NATIVE_SESSION_LIMIT + 1)
            .unwrap();
        assert_eq!(
            service
                .list_restore_candidates(|| false)
                .unwrap()
                .unwrap()
                .len(),
            2
        );
        assert!(service.prepare_restore(candidate, || false).is_err());
        let checks = std::cell::Cell::new(0);
        assert!(
            service
                .prepare_restore(candidate, || {
                    let n = checks.get();
                    checks.set(n + 1);
                    n >= 20
                })
                .unwrap()
                .is_none()
        );
        assert!(
            checks.get() <= 21,
            "cancelled bounded read must stop before scanning the oversized body"
        );
        assert!(!selected.exists());
    }

    #[test]
    fn cancelled_candidate_enumeration_stops_before_opening_invalid_manifests() {
        let (service, _dir) = create_service();
        for index in 0..100 {
            let dir = service.trash_root().join(index.to_string());
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join(MANIFEST_FILE_NAME),
                b"invalid manifest must not be read after cancellation",
            )
            .unwrap();
        }
        let checks = std::cell::Cell::new(0);
        let listed = service
            .list_restore_candidates(|| {
                let n = checks.get();
                checks.set(n + 1);
                n > 0
            })
            .unwrap();
        assert!(listed.is_none());
        assert_eq!(checks.get(), 2);
        assert_eq!(fs::read_dir(service.trash_root()).unwrap().count(), 100);
    }

    #[test]
    fn legacy_restore_keeps_streaming_large_rollouts_while_native_review_is_bounded() {
        let (service, _dir) = create_service();
        let rollout = service
            .codex_home
            .join("sessions/2026/04/09/rollout-large.jsonl");
        write_rollout(&rollout, "thread-large", "/fixture");
        let length = super::super::codex_session_service::NATIVE_SESSION_LIMIT + 1;
        File::options()
            .write(true)
            .open(&rollout)
            .unwrap()
            .set_len(length)
            .unwrap();
        service.trash_sessions(["thread-large"]).unwrap();
        assert!(service.prepare_restores().is_err());
        assert!(!rollout.exists());
        service.restore_sessions(["thread-large"]).unwrap();
        assert_eq!(fs::metadata(rollout).unwrap().len(), length);
        assert!(service.list_trashed_sessions().unwrap().is_empty());
    }

    #[test]
    fn restore_refuses_existing_session_index_id_and_keeps_trash_entry() {
        let (service, _dir) = create_service();
        let rollout = service
            .codex_home
            .join("sessions/2026/04/09/rollout-index-conflict.jsonl");
        write_rollout(&rollout, "thread-index-conflict", r"E:\Repo");

        service.trash_sessions(["thread-index-conflict"]).unwrap();
        write_session_index(
            &service.codex_home,
            "{\"id\":\"thread-index-conflict\",\"thread_name\":\"Conflict\",\"updated_at\":\"2026-04-09T00:00:00.000000Z\"}\n",
        );

        let err = service
            .restore_sessions(["thread-index-conflict"])
            .unwrap_err();

        assert!(err.to_string().contains("session_index"));
        assert_eq!(service.list_trashed_sessions().unwrap().len(), 1);
    }
}
