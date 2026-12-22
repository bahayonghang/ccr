//! Read-only local Agent session providers used by the desktop session browser.
//!
//! This registry deliberately does not reuse `ccr_config::Platform`: session
//! sources have different identities and lifecycles than configurable CLIs.

use std::collections::{HashSet, VecDeque};
mod antigravity;
mod codex;
#[cfg(test)]
mod jsonl_read_tests;
mod owned;
mod trajectory;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use ccr_core::core::error::{CcrError, Result};
use chrono::{DateTime, Datelike, TimeZone, Utc};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

// 枚举和缺失清算必须覆盖同样的目录深度；起点是各自真正遍历的子目录。
const MAX_DISCOVERY_DEPTH: usize = 8;
const GROK_DEPTH: usize = 4;
const OPENCODE_SESSION_DEPTH: usize = 4;
const ANTIGRAVITY_DEPTH: usize = 2;
#[cfg(test)]
const DEFAULT_MESSAGE_LIMIT: usize = 100;
const MAX_MESSAGE_LIMIT: usize = 200;
const MAX_MESSAGE_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentSessionAgentId {
    Grok,
    Claude,
    Codex,
    OpenCode,
    Pi,
    Omp,
    Antigravity,
    Kimi,
}

impl AgentSessionAgentId {
    pub const ALL: [Self; 8] = [
        Self::Grok,
        Self::Claude,
        Self::Codex,
        Self::OpenCode,
        Self::Pi,
        Self::Omp,
        Self::Antigravity,
        Self::Kimi,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Grok => "grok",
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::OpenCode => "opencode",
            Self::Pi => "pi",
            Self::Omp => "omp",
            Self::Antigravity => "antigravity",
            Self::Kimi => "kimi",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|agent| agent.as_str() == value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentSessionSourceKind {
    File,
    Bundle,
    SqliteMember,
}

impl AgentSessionSourceKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Bundle => "bundle",
            Self::SqliteMember => "sqlite_member",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "file" => Some(Self::File),
            "bundle" => Some(Self::Bundle),
            "sqlite_member" => Some(Self::SqliteMember),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentSessionFidelity {
    Full,
    Partial,
    Locked,
}

impl AgentSessionFidelity {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Partial => "partial",
            Self::Locked => "locked",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderAvailability {
    NotInstalled,
    NoData,
    Available,
    Error,
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentSessionProviderDefinition {
    pub agent: AgentSessionAgentId,
    pub label: &'static str,
    pub variants: &'static [&'static str],
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentSessionSourceRef {
    pub agent: AgentSessionAgentId,
    pub variant: String,
    pub root: PathBuf,
    pub physical_path: PathBuf,
    pub kind: AgentSessionSourceKind,
    pub member_id: Option<String>,
    pub project_hint: Option<String>,
}

impl AgentSessionSourceRef {
    fn check_archive_path(&self) -> Result<()> {
        if self.root.to_str().is_none() || self.physical_path.to_str().is_none() {
            return Err(owned::invalid());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSessionSummary {
    pub native_session_id: String,
    pub agent: AgentSessionAgentId,
    pub variant: String,
    pub title: Option<String>,
    pub cwd: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub message_count: u32,
    pub user_message_count: u32,
    pub assistant_message_count: u32,
    /// Tool-related messages, not calls. This overlaps the role counts.
    pub tool_use_count: u32,
    /// Whether the summary covers the displayable message stream without known gaps.
    #[serde(skip)]
    pub counts_verified: bool,
    /// Plaintext was recoverable but the primary database must be retried.
    #[serde(skip)]
    pub database_failed: bool,
    pub fidelity: AgentSessionFidelity,
    pub source: AgentSessionSourceRef,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSessionMessage {
    pub key: String,
    pub ordinal: u32,
    pub role: String,
    pub timestamp: Option<DateTime<Utc>>,
    pub content: String,
    pub tool_name: Option<String>,
    /// Explicit error flag on this result, never inferred from text or another event.
    #[serde(skip)]
    pub tool_error: Option<bool>,
    /// Embedded output byte ranges in source order. An empty list denotes a bodyless result.
    #[serde(skip)]
    pub output_ranges: Option<Vec<std::ops::Range<usize>>>,
    /// Short title derived only from user prose, never from other speakers or tool output.
    #[serde(skip)]
    pub request_title: Option<String>,
    pub clipped: bool,
}

impl AgentSessionMessage {
    /// Counts a tool role, a visible tool name or an embedded result only once.
    pub fn is_tool_related(&self) -> bool {
        self.role == "tool"
            || self
                .tool_name
                .as_deref()
                .is_some_and(|name| !name.trim().is_empty())
            || self.output_ranges.is_some()
    }

    /// Return runs of prose and output, with one newline between adjacent runs.
    pub fn segments(&self) -> Vec<(&str, bool)> {
        let mut runs = Vec::new();
        let mut cursor = 0;
        for range in self.output_ranges.as_deref().unwrap_or_default() {
            if range.start > cursor {
                runs.push((&self.content[cursor..range.start - 1], false));
            }
            runs.push((&self.content[range.clone()], true));
            cursor = range.end + 1;
        }
        // 最后一段输出后仍有一个分隔符时，末尾存在一个空正文块。
        if cursor <= self.content.len() {
            runs.push((&self.content[cursor..], self.role == "tool"));
        }
        runs
    }
}

// 超出正文预算后仅保留计数、活动时间范围与首个有效请求的短标题。
struct SummaryMessages {
    retained: Vec<AgentSessionMessage>,
    overflow: SummaryCounts,
    title: Option<String>,
    cwd: Option<String>,
}

impl SummaryMessages {
    fn iter(&self) -> std::slice::Iter<'_, AgentSessionMessage> {
        self.retained.iter()
    }
}

#[derive(Default)]
struct SummaryCounts {
    messages: u32,
    users: u32,
    assistants: u32,
    tool_related: u32,
    first_request: Option<String>,
    earliest: Option<DateTime<Utc>>,
    latest: Option<DateTime<Utc>>,
    degraded: bool,
    database_failed: bool,
}

impl SummaryCounts {
    fn record(&mut self, message: &AgentSessionMessage) {
        let role = message.role.as_str();
        if self.first_request.is_none() {
            self.first_request.clone_from(&message.request_title);
        }
        if let Some(time) = message.timestamp {
            self.earliest = Some(self.earliest.map_or(time, |old| old.min(time)));
            self.latest = Some(self.latest.map_or(time, |old| old.max(time)));
        }
        // 工具相关消息与角色分类有交集，系统等其他角色也各占一个序号。
        self.degraded |= self.messages == u32::MAX;
        self.messages = self.messages.saturating_add(1);
        self.users = self.users.saturating_add(u32::from(role == "user"));
        self.assistants = self
            .assistants
            .saturating_add(u32::from(role == "assistant"));
        self.tool_related = self
            .tool_related
            .saturating_add(u32::from(message.is_tool_related()));
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSessionMessagePage {
    pub messages: Vec<AgentSessionMessage>,
    pub next_before: Option<u32>,
    pub has_older: bool,
    pub fidelity: AgentSessionFidelity,
}

struct BoundedProviderPage {
    messages: Vec<AgentSessionMessage>,
    next_before: Option<u32>,
    had_source_messages: bool,
    degraded: bool,
    fidelity: AgentSessionFidelity,
}

impl BoundedProviderPage {
    fn into_dto(self) -> AgentSessionMessagePage {
        AgentSessionMessagePage {
            has_older: self.next_before.is_some(),
            messages: self.messages,
            next_before: self.next_before,
            fidelity: self.fidelity,
        }
    }
}

#[derive(Clone)]
struct BoundedMessageWindow {
    source_key: String,
    before: Option<u32>,
    limit: usize,
    next_ordinal: u32,
    messages: VecDeque<AgentSessionMessage>,
    had_source_messages: bool,
    degraded: bool,
}

impl BoundedMessageWindow {
    fn new(source: &AgentSessionSourceRef, before: Option<u32>, limit: usize) -> Self {
        Self {
            source_key: native_source_key(source),
            before,
            limit,
            next_ordinal: 0,
            messages: VecDeque::with_capacity(limit.min(200)),
            had_source_messages: false,
            degraded: false,
        }
    }

    fn wants_more(&self) -> bool {
        self.before.is_none_or(|end| self.next_ordinal < end)
    }

    fn push(&mut self, mut message: AgentSessionMessage) -> bool {
        self.had_source_messages = true;
        if !self.wants_more() {
            return false;
        }
        message.ordinal = self.next_ordinal;
        message.key = format!("{}:{}", self.source_key, self.next_ordinal);
        self.next_ordinal = self.next_ordinal.saturating_add(1);
        self.messages.push_back(message);
        if self.messages.len() > self.limit {
            self.messages.pop_front();
        }
        self.wants_more()
    }

    fn finish(self) -> BoundedProviderPage {
        let messages = self.messages.into_iter().collect::<Vec<_>>();
        let next_before = messages
            .first()
            .and_then(|message| (message.ordinal > 0).then_some(message.ordinal));
        BoundedProviderPage {
            messages,
            next_before,
            had_source_messages: self.had_source_messages,
            degraded: self.degraded,
            fidelity: AgentSessionFidelity::Full,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSessionProviderStatus {
    pub agent: AgentSessionAgentId,
    pub availability: ProviderAvailability,
    pub variants: Vec<String>,
    pub source_count: usize,
    pub fidelity: Option<AgentSessionFidelity>,
    pub error_category: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AgentSessionProviderRegistry {
    home: PathBuf,
    use_environment_overrides: bool,
    codex_names: Option<std::sync::Arc<codex::Names>>,
}

impl AgentSessionProviderRegistry {
    /// Fixed HOME-relative inputs for a read-only remote snapshot. Parsing,
    /// source validation and SQLite schema gates still belong to this registry.
    pub fn snapshot_roots() -> Vec<String> {
        let home = PathBuf::from("snapshot-home");
        let registry = Self::new(home.clone()).without_environment_overrides();
        let mut roots = AgentSessionAgentId::ALL
            .into_iter()
            .flat_map(|agent| registry.roots(agent))
            .filter_map(|(_, root)| {
                root.strip_prefix(&home)
                    .ok()
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
            })
            .collect::<Vec<_>>();
        roots.sort();
        roots.dedup();
        roots
    }

    /// Only session payloads and their provider-owned companion files may cross
    /// the snapshot boundary; settings/auth files are never snapshot inputs.
    pub fn snapshot_input(relative: &str) -> bool {
        if relative.split('/').any(|p| matches!(p, "" | "." | "..")) {
            return false;
        }
        let name = relative.rsplit('/').next().unwrap_or_default();
        for root in Self::snapshot_roots() {
            let Some(child) = relative.strip_prefix(&(root.clone() + "/")) else {
                continue;
            };
            return match root.as_str() {
                ".grok/sessions" => matches!(name, "summary.json" | "chat_history.jsonl"),
                ".local/share/opencode" => {
                    child == "opencode.db"
                        || (["storage/session/", "storage/message/", "storage/part/"]
                            .iter()
                            .any(|root| child.starts_with(root))
                            && name.ends_with(".json"))
                }
                ".gemini/antigravity" | ".gemini/antigravity-cli" => {
                    (child.starts_with("conversations/") || child.starts_with("implicit/"))
                        && (name.ends_with(".db")
                            || name.ends_with(".pb")
                            || name.ends_with(".trajectory.json"))
                        || name == "history.jsonl"
                        || child.starts_with("brain/")
                            && (name.ends_with(".md")
                                || name.ends_with(".txt")
                                || name.ends_with(".json"))
                }
                ".kimi/sessions" | ".kimi-code/sessions" => name == "wire.jsonl",
                _ => name.ends_with(".jsonl"),
            };
        }
        false
    }

    pub fn new(home: PathBuf) -> Self {
        Self {
            home,
            use_environment_overrides: true,
            codex_names: None,
        }
    }

    /// Restrict provider discovery to roots derived from the configured home.
    ///
    /// Production discovery honors agent-specific environment overrides by
    /// default. Tests and other explicitly isolated callers can disable those
    /// process-wide overrides without mutating the process environment.
    #[must_use]
    pub fn without_environment_overrides(mut self) -> Self {
        self.use_environment_overrides = false;
        self
    }

    pub fn from_default_home() -> Result<Self> {
        dirs::home_dir().map(Self::new).ok_or(CcrError::ConfigError(
            "home directory is unavailable".into(),
        ))
    }

    pub const fn definitions() -> [AgentSessionProviderDefinition; 8] {
        [
            AgentSessionProviderDefinition {
                agent: AgentSessionAgentId::Grok,
                label: "Grok",
                variants: &["grok-bundle"],
            },
            AgentSessionProviderDefinition {
                agent: AgentSessionAgentId::Claude,
                label: "Claude",
                variants: &["claude-jsonl"],
            },
            AgentSessionProviderDefinition {
                agent: AgentSessionAgentId::Codex,
                label: "Codex",
                variants: &["codex-live", "codex-archived"],
            },
            AgentSessionProviderDefinition {
                agent: AgentSessionAgentId::OpenCode,
                label: "OpenCode",
                variants: &["opencode-storage", "opencode-sqlite"],
            },
            AgentSessionProviderDefinition {
                agent: AgentSessionAgentId::Pi,
                label: "Pi",
                variants: &["pi-jsonl"],
            },
            AgentSessionProviderDefinition {
                agent: AgentSessionAgentId::Omp,
                label: "OMP",
                variants: &["omp-jsonl"],
            },
            AgentSessionProviderDefinition {
                agent: AgentSessionAgentId::Antigravity,
                label: "Antigravity",
                variants: &["antigravity-ide", "antigravity-cli"],
            },
            AgentSessionProviderDefinition {
                agent: AgentSessionAgentId::Kimi,
                label: "Kimi",
                variants: &["kimi-legacy", "kimi-code"],
            },
        ]
    }

    /// Check configured root presence without walking directories or opening session files.
    pub fn has_provider_root(&self, agent: AgentSessionAgentId) -> Result<bool> {
        for (_, root) in self.roots(agent) {
            if provider_root_present(&root)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn provider_statuses(&self) -> Vec<AgentSessionProviderStatus> {
        Self::definitions()
            .into_iter()
            .map(|definition| {
                let roots = self.roots(definition.agent);
                let installed = roots.iter().any(|(_, root)| root.exists());
                match self.discover(definition.agent) {
                    Ok(sources) => AgentSessionProviderStatus {
                        agent: definition.agent,
                        availability: if !installed {
                            ProviderAvailability::NotInstalled
                        } else if sources.is_empty() {
                            ProviderAvailability::NoData
                        } else {
                            ProviderAvailability::Available
                        },
                        variants: definition
                            .variants
                            .iter()
                            .map(ToString::to_string)
                            .collect(),
                        source_count: sources.len(),
                        fidelity: sources
                            .iter()
                            .filter_map(|source| self.source_fidelity(source).ok())
                            .min_by_key(|value| match value {
                                AgentSessionFidelity::Locked => 0,
                                AgentSessionFidelity::Partial => 1,
                                AgentSessionFidelity::Full => 2,
                            }),
                        error_category: None,
                    },
                    Err(_) => AgentSessionProviderStatus {
                        agent: definition.agent,
                        availability: ProviderAvailability::Error,
                        variants: definition
                            .variants
                            .iter()
                            .map(ToString::to_string)
                            .collect(),
                        source_count: 0,
                        fidelity: None,
                        error_category: Some("discovery_failed".into()),
                    },
                }
            })
            .collect()
    }

    pub fn discover_all(&self) -> Vec<(AgentSessionAgentId, Result<Vec<AgentSessionSourceRef>>)> {
        AgentSessionAgentId::ALL
            .into_iter()
            .map(|agent| (agent, self.discover(agent)))
            .collect()
    }

    pub fn discover(&self, agent: AgentSessionAgentId) -> Result<Vec<AgentSessionSourceRef>> {
        self.discover_for_refresh(agent, &HashSet::new())
    }

    /// Discover sources while honoring container gates already proven unchanged.
    ///
    /// Refresh orchestration uses this to avoid opening an unchanged shared
    /// OpenCode database merely to enumerate the same member ids again.
    pub fn discover_for_refresh(
        &self,
        agent: AgentSessionAgentId,
        skipped_containers: &HashSet<PathBuf>,
    ) -> Result<Vec<AgentSessionSourceRef>> {
        let mut gaps = Vec::new();
        let found = Self::discover_roots(agent, skipped_containers, self.roots(agent), &mut gaps)?;
        if !gaps.is_empty() {
            return Err(owned::invalid());
        }
        Ok(found)
    }

    /// Scan provider-owned variants independently so a failed root cannot hide healthy siblings.
    pub fn discover_variants_for_refresh<'a>(
        &self,
        agent: AgentSessionAgentId,
        skipped_containers: &'a HashSet<PathBuf>,
    ) -> impl Iterator<Item = (String, Result<Vec<AgentSessionSourceRef>>)> + 'a {
        self.scan_roots(agent, skipped_containers)
            .map(|(variant, _, result)| (variant, result))
    }

    /// Pair each discovery result with the exact root captured for that scan.
    pub fn scan_roots<'a>(
        &self,
        agent: AgentSessionAgentId,
        skipped_containers: &'a HashSet<PathBuf>,
    ) -> impl Iterator<Item = (String, PathBuf, Result<Vec<AgentSessionSourceRef>>)> + 'a {
        self.scan_roots_with_gaps(agent, skipped_containers)
            .map(|(variant, root, result, gaps)| {
                let result = if gaps.is_empty() {
                    result
                } else {
                    Err(owned::invalid())
                };
                (variant, root, result)
            })
    }

    /// Return readable siblings and the paths excluded from missing-source reconciliation.
    pub fn scan_roots_with_gaps<'a>(
        &self,
        agent: AgentSessionAgentId,
        skipped_containers: &'a HashSet<PathBuf>,
    ) -> impl Iterator<
        Item = (
            String,
            PathBuf,
            Result<Vec<AgentSessionSourceRef>>,
            Vec<PathBuf>,
        ),
    > + 'a {
        self.roots(agent).into_iter().map(move |(variant, root)| {
            let mut gaps = Vec::new();
            let result = Self::discover_roots(
                agent,
                skipped_containers,
                [(variant.clone(), root.clone())],
                &mut gaps,
            );
            (variant, root, result, gaps)
        })
    }

    fn discover_roots(
        agent: AgentSessionAgentId,
        skipped_containers: &HashSet<PathBuf>,
        roots: impl IntoIterator<Item = (String, PathBuf)>,
        gaps: &mut Vec<PathBuf>,
    ) -> Result<Vec<AgentSessionSourceRef>> {
        let mut sources = Vec::new();
        for (variant, root) in roots {
            if agent == AgentSessionAgentId::Codex {
                let home = root.parent().ok_or_else(owned::invalid)?;
                if !owned::checked(home, &root, true)? {
                    // 自定义主目录本身也可能位于悬空链接下。
                    provider_root_present(home)?;
                    continue;
                }
            } else if !provider_root_present(&root)? {
                continue;
            }
            if root.to_str().is_none() {
                return Err(owned::invalid());
            }
            match agent {
                AgentSessionAgentId::Claude
                | AgentSessionAgentId::Pi
                | AgentSessionAgentId::Omp
                | AgentSessionAgentId::Codex
                | AgentSessionAgentId::Kimi => {
                    for path in walk_regular_files(&root, MAX_DISCOVERY_DEPTH, None, |_| true, gaps)
                    {
                        let item =
                            source(agent, &variant, &root, path, AgentSessionSourceKind::File);
                        if scan_covers_source(&item) {
                            sources.push(item);
                        }
                    }
                }
                AgentSessionAgentId::Grok => {
                    for path in walk_regular_files(
                        &root,
                        GROK_DEPTH,
                        Some(&root),
                        |p| p.file_name().is_some_and(|name| name == "summary.json"),
                        gaps,
                    ) {
                        let item =
                            source(agent, &variant, &root, path, AgentSessionSourceKind::Bundle);
                        if scan_covers_source(&item) {
                            sources.push(item);
                        }
                    }
                }
                AgentSessionAgentId::OpenCode => {
                    if variant == "opencode-storage" {
                        let storage_root = root.join("storage").join("session");
                        for path in walk_regular_files(
                            &storage_root,
                            OPENCODE_SESSION_DEPTH,
                            Some(&root),
                            |p| p.extension().is_some_and(|ext| ext == "json"),
                            gaps,
                        ) {
                            sources.push(source(
                                agent,
                                &variant,
                                &root,
                                path,
                                AgentSessionSourceKind::Bundle,
                            ));
                        }
                    } else {
                        let db = root.join("opencode.db");
                        if !skipped_containers.contains(&db)
                            && owned::sqlite(&root, &db, &mut String::new())?
                        {
                            for member in sqlite_session_ids(&db)? {
                                let mut item = source(
                                    agent,
                                    &variant,
                                    &root,
                                    db.clone(),
                                    AgentSessionSourceKind::SqliteMember,
                                );
                                item.member_id = Some(member);
                                sources.push(item);
                            }
                        }
                    }
                }
                AgentSessionAgentId::Antigravity => {
                    for source_dir in [root.join("conversations"), root.join("implicit")] {
                        for path in walk_regular_files(
                            &source_dir,
                            ANTIGRAVITY_DEPTH,
                            Some(&root),
                            |p| antigravity_kind(p).is_some(),
                            gaps,
                        ) {
                            let kind = antigravity_kind(&path).ok_or_else(owned::invalid)?;
                            sources.push(source(agent, &variant, &root, path, kind));
                        }
                    }
                }
            }
        }
        // 归档以文本保存物理路径；替换非法字符会与同一提供方的合法文件共用身份。
        sources.retain(|source| {
            if source.check_archive_path().is_ok() {
                return true;
            }
            gaps.push(source.physical_path.clone());
            false
        });
        sources.sort_by(|left, right| {
            left.physical_path
                .cmp(&right.physical_path)
                .then(left.member_id.cmp(&right.member_id))
        });
        sources.dedup_by(|left, right| {
            left.physical_path == right.physical_path && left.member_id == right.member_id
        });
        Ok(sources)
    }

    /// Return shared SQLite containers without opening them or enumerating members.
    pub fn shared_sqlite_containers(
        &self,
        agent: AgentSessionAgentId,
    ) -> Vec<AgentSessionSourceRef> {
        if agent != AgentSessionAgentId::OpenCode {
            return Vec::new();
        }
        self.roots(agent)
            .into_iter()
            .filter(|(variant, root)| variant == "opencode-sqlite" && root.to_str().is_some())
            .filter_map(|(variant, root)| {
                let db = root.join("opencode.db");
                owned::checked(&root, &db, false).unwrap_or(false).then(|| {
                    source(
                        agent,
                        variant,
                        &root,
                        db,
                        AgentSessionSourceKind::SqliteMember,
                    )
                })
            })
            .collect()
    }

    /// Capture local Codex names once per refresh, never during snapshot discovery or rendering.
    pub fn with_local_codex_names(&self, source: &AgentSessionSourceRef) -> Result<Self> {
        if source.agent != AgentSessionAgentId::Codex
            || !self
                .roots(source.agent)
                .iter()
                .any(|(variant, root)| variant == &source.variant && root == &source.root)
        {
            return Err(owned::invalid());
        }
        let home = source
            .root
            .parent()
            .filter(|home| home.is_absolute())
            .ok_or_else(owned::invalid)?;
        if !owned::checked(home, &source.root, true)? {
            return Err(owned::invalid());
        }
        let mut registry = self.clone();
        registry.codex_names = codex::Names::read(home)?.map(std::sync::Arc::new);
        Ok(registry)
    }

    /// Whether the optional local index cannot confirm a name for this rollout.
    pub fn codex_name_pending(&self, source: &AgentSessionSourceRef) -> bool {
        self.codex_title(source).is_err()
    }

    fn codex_title(&self, source: &AgentSessionSourceRef) -> Result<Option<&str>> {
        match (&self.codex_names, source.agent) {
            (Some(names), AgentSessionAgentId::Codex) => names.title(source),
            _ => Ok(None),
        }
    }

    pub fn quick_fingerprint(&self, source: &AgentSessionSourceRef) -> Result<String> {
        self.member_fingerprint(source, None)
    }

    /// Return the member fingerprint and the exact companion files it covers for snapshot verification.
    pub fn snapshot_companions(
        &self,
        source: &AgentSessionSourceRef,
    ) -> Result<(String, Vec<PathBuf>)> {
        let mut files = Vec::new();
        let hash = self.member_fingerprint(source, Some(&mut files))?;
        Ok((hash, files))
    }

    fn member_fingerprint(
        &self,
        source: &AgentSessionSourceRef,
        files: Option<&mut Vec<PathBuf>>,
    ) -> Result<String> {
        self.validate_stored_source(source)?;
        let mut state = self.container_state(source, files)?;
        if let Some(name) = self.codex_title(source)? {
            state.push_str(name);
        }
        if let Some(member) = &source.member_id {
            state.push_str(member);
            if source.agent == AgentSessionAgentId::OpenCode {
                state.push_str(&sqlite_session_watermark(&source.physical_path, member)?);
            }
        }
        Ok(blake3::hash(state.as_bytes()).to_hex().to_string())
    }

    /// Fast container-level state used before any shared SQLite member query.
    pub fn container_fingerprint(&self, source: &AgentSessionSourceRef) -> Result<String> {
        let mut state = self.container_state(source, None)?;
        if source.agent == AgentSessionAgentId::Codex
            && let Some(names) = &self.codex_names
        {
            state.push_str(&names.revision);
        }
        Ok(blake3::hash(state.as_bytes()).to_hex().to_string())
    }

    fn container_state(
        &self,
        source: &AgentSessionSourceRef,
        mut files: Option<&mut Vec<PathBuf>>,
    ) -> Result<String> {
        source.check_archive_path()?;
        let mut state = String::new();
        if source.agent == AgentSessionAgentId::OpenCode
            && source.kind == AgentSessionSourceKind::SqliteMember
            && !owned::sqlite(&source.root, &source.physical_path, &mut state)?
        {
            return Err(owned::invalid());
        }
        if source.agent == AgentSessionAgentId::OpenCode
            && source.kind == AgentSessionSourceKind::Bundle
        {
            self.validate_stored_source(source)?;
            state.push_str("bundle-v3;");
            owned::bundle(source, |message, parts| {
                if let Some(files) = files.as_deref_mut() {
                    files.push(message.to_owned());
                    files.extend_from_slice(parts);
                }
                append_stat(&mut state, message)?;
                for part in parts {
                    append_stat(&mut state, part)?;
                }
                Ok(true)
            })?;
        }
        if matches!(
            source.agent,
            AgentSessionAgentId::Grok | AgentSessionAgentId::Antigravity
        ) {
            self.validate_with_companions(source, Some(&mut state), files)?;
        }
        append_stat(&mut state, &source.physical_path)?;
        Ok(state)
    }

    /// Rebuild a provider-owned source reference from the private archive row.
    /// The renderer never supplies any of these fields.
    pub fn restore_source(
        &self,
        agent: AgentSessionAgentId,
        variant: &str,
        physical_path: PathBuf,
        kind: AgentSessionSourceKind,
        member_id: Option<String>,
    ) -> Result<AgentSessionSourceRef> {
        let root = self
            .roots(agent)
            .into_iter()
            .find_map(|(candidate, root)| (candidate == variant).then_some(root))
            .ok_or_else(|| CcrError::ConfigError("unknown session source variant".into()))?;
        let source = AgentSessionSourceRef {
            agent,
            variant: variant.to_string(),
            root,
            physical_path,
            kind,
            member_id,
            project_hint: None,
        };
        self.validate_stored_source(&source)?;
        Ok(source)
    }

    pub fn parse_summary(&self, source: &AgentSessionSourceRef) -> Result<AgentSessionSummary> {
        let (messages, fidelity) = self.read_all_messages(source)?;
        let id = native_session_id(source);
        let mut times = messages
            .iter()
            .filter_map(|message| message.timestamp)
            .chain(messages.overflow.earliest)
            .chain(messages.overflow.latest);
        let (created_at, updated_at) = if let Some(first) = times.next() {
            times.fold((first, first), |(start, end), time| {
                (start.min(time), end.max(time))
            })
        } else {
            // 不用刷新时刻伪造活动时间；无法取得回退值时保留原归档。
            let modified = source
                .physical_path
                .metadata()
                .and_then(|metadata| metadata.modified())
                .map(DateTime::<Utc>::from)
                .map_err(CcrError::IoError)?;
            (modified, modified)
        };
        let user_message_count = u32::try_from(
            messages
                .iter()
                .filter(|message| message.role == "user")
                .count(),
        )
        .unwrap_or(u32::MAX);
        let assistant_message_count = u32::try_from(
            messages
                .iter()
                .filter(|message| message.role == "assistant")
                .count(),
        )
        .unwrap_or(u32::MAX);
        let tool_use_count = u32::try_from(
            messages
                .iter()
                .filter(|message| message.is_tool_related())
                .count(),
        )
        .unwrap_or(u32::MAX);
        let title = self
            .codex_title(source)?
            .map(str::to_owned)
            .or(messages.title);
        let overflow = messages.overflow;
        let total = u32::try_from(messages.retained.len())
            .ok()
            .and_then(|n| n.checked_add(overflow.messages));
        Ok(AgentSessionSummary {
            native_session_id: id,
            agent: source.agent,
            variant: source.variant.clone(),
            title: title.or(overflow.first_request),
            cwd: messages
                .cwd
                .or_else(|| source.project_hint.clone())
                .unwrap_or_default(),
            created_at,
            updated_at,
            message_count: total.unwrap_or(u32::MAX),
            user_message_count: user_message_count.saturating_add(overflow.users),
            assistant_message_count: assistant_message_count.saturating_add(overflow.assistants),
            tool_use_count: tool_use_count.saturating_add(overflow.tool_related),
            database_failed: overflow.database_failed,
            counts_verified: total.is_some()
                && !overflow.degraded
                && fidelity == AgentSessionFidelity::Full,
            fidelity,
            source: source.clone(),
        })
    }

    pub fn read_message_page(
        &self,
        source: &AgentSessionSourceRef,
        before: Option<u32>,
        limit: usize,
    ) -> Result<AgentSessionMessagePage> {
        self.validate_stored_source(source)?;
        let requested = limit.clamp(1, MAX_MESSAGE_LIMIT);
        let jsonl_path = match source.agent {
            AgentSessionAgentId::Grok => {
                Some(source.physical_path.with_file_name("chat_history.jsonl"))
            }
            AgentSessionAgentId::Claude
            | AgentSessionAgentId::Codex
            | AgentSessionAgentId::Pi
            | AgentSessionAgentId::Omp
            | AgentSessionAgentId::Kimi => Some(source.physical_path.clone()),
            AgentSessionAgentId::OpenCode | AgentSessionAgentId::Antigravity => None,
        };
        if let Some(path) = jsonl_path {
            if !path.is_file() {
                return Ok(AgentSessionMessagePage {
                    messages: Vec::new(),
                    next_before: None,
                    has_older: false,
                    fidelity: AgentSessionFidelity::Partial,
                });
            }
            let mut page = read_jsonl_message_page(source, &path, before, requested)?;
            page.fidelity = if page.degraded {
                AgentSessionFidelity::Partial
            } else {
                self.source_fidelity(source)?
            };
            return Ok(page.into_dto());
        }
        let mut page = match source.agent {
            AgentSessionAgentId::OpenCode => read_opencode_message_page(source, before, requested)?,
            AgentSessionAgentId::Antigravity => {
                read_antigravity_message_page(source, before, requested, None)?
            }
            _ => unreachable!("JSONL-backed providers returned above"),
        };
        self.validate_stored_source(source)?;
        page.fidelity = self.source_fidelity_with_messages(source, page.had_source_messages);
        if page.degraded && page.fidelity == AgentSessionFidelity::Full {
            page.fidelity = AgentSessionFidelity::Partial;
        }
        Ok(page.into_dto())
    }

    fn read_all_messages(
        &self,
        source: &AgentSessionSourceRef,
    ) -> Result<(SummaryMessages, AgentSessionFidelity)> {
        self.validate_stored_source(source)?;
        let mut overflow = SummaryCounts::default();
        let mut records = Vec::new();
        let mut messages = match source.agent {
            AgentSessionAgentId::OpenCode => {
                let page = read_opencode_message_page(source, None, usize::MAX)?;
                overflow.degraded = page.degraded;
                page.messages
            }
            AgentSessionAgentId::Antigravity => {
                let page =
                    read_antigravity_message_page(source, None, usize::MAX, Some(&mut overflow))?;
                overflow.degraded = page.degraded;
                page.messages
            }
            _ => {
                // 正文、完整度与搜索字段必须来自同一遍读取，不能复读后把 I/O 故障当成坏行。
                records = read_jsonl_values(source, &mut overflow.degraded)?;
                jsonl_messages(&records, source.agent)
            }
        };
        let (title, cwd) = summary_metadata(source, &messages, &records)?;
        let mut fidelity = self
            .source_fidelity_with_messages(source, !messages.is_empty() || overflow.messages > 0);
        if overflow.degraded && fidelity == AgentSessionFidelity::Full {
            fidelity = AgentSessionFidelity::Partial;
        }
        for (ordinal, message) in messages.iter_mut().enumerate() {
            message.ordinal = ordinal as u32;
            message.key = format!("{}:{}", native_source_key(source), ordinal);
        }
        Ok((
            SummaryMessages {
                retained: messages,
                overflow,
                title,
                cwd,
            },
            fidelity,
        ))
    }

    pub fn validate_stored_source(&self, source: &AgentSessionSourceRef) -> Result<()> {
        self.validate_with_companions(source, None, None)
    }

    fn validate_with_companions(
        &self,
        source: &AgentSessionSourceRef,
        state: Option<&mut String>,
        files: Option<&mut Vec<PathBuf>>,
    ) -> Result<()> {
        source.check_archive_path()?;
        if !self
            .roots(source.agent)
            .iter()
            .any(|(variant, root)| variant == &source.variant && root == &source.root)
        {
            return Err(CcrError::ConfigError(
                "session source root is not provider-owned".into(),
            ));
        }
        if source.agent == AgentSessionAgentId::Codex
            && !owned::checked(
                source.root.parent().ok_or_else(owned::invalid)?,
                &source.physical_path,
                false,
            )?
        {
            return Err(CcrError::ConfigError("session source is missing".into()));
        }
        if matches!(
            source.agent,
            AgentSessionAgentId::Grok | AgentSessionAgentId::Antigravity
        ) {
            if !owned::checked(&source.root, &source.physical_path, false)? {
                return Err(CcrError::ConfigError("session source is missing".into()));
            }
            self.check_companions(source, state, files)?;
        }
        let canonical_root = source
            .root
            .canonicalize()
            .map_err(|_| CcrError::ConfigError("session source root is unavailable".into()))?;
        let canonical_path = source
            .physical_path
            .canonicalize()
            .map_err(|_| CcrError::ConfigError("session source is missing".into()))?;
        if !path_is_within_root(&canonical_root, &canonical_path) || !canonical_path.is_file() {
            return Err(CcrError::ConfigError(
                "session source escaped its canonical root".into(),
            ));
        }
        if !valid_source_shape(source, &canonical_root, &canonical_path) {
            return Err(CcrError::ConfigError(
                "session source shape does not match its provider".into(),
            ));
        }
        match source.kind {
            AgentSessionSourceKind::Bundle if source.agent == AgentSessionAgentId::OpenCode => {
                owned::check_bundle_source(&source.root, &source.physical_path)?;
            }
            AgentSessionSourceKind::SqliteMember => {
                let member = source
                    .member_id
                    .as_deref()
                    .filter(|value| valid_member_id(value))
                    .ok_or_else(|| CcrError::ConfigError("invalid session member".into()))?;
                if source.agent != AgentSessionAgentId::OpenCode
                    || !owned::sqlite(&source.root, &source.physical_path, &mut String::new())?
                    || !sqlite_member_exists(&canonical_path, member)?
                {
                    return Err(CcrError::ConfigError("session member is missing".into()));
                }
            }
            _ if source.member_id.is_some() => {
                return Err(CcrError::ConfigError("unexpected session member".into()));
            }
            _ => {}
        }
        Ok(())
    }

    fn source_fidelity(&self, source: &AgentSessionSourceRef) -> Result<AgentSessionFidelity> {
        self.validate_stored_source(source)?;
        // 发现阶段不读正文，单凭伴随文件不能确认加密来源有可读片段。
        if encrypted_antigravity(source) {
            return Ok(AgentSessionFidelity::Locked);
        }
        if source.agent == AgentSessionAgentId::Grok
            && !source
                .physical_path
                .with_file_name("chat_history.jsonl")
                .is_file()
        {
            return Ok(AgentSessionFidelity::Partial);
        }
        Ok(AgentSessionFidelity::Full)
    }

    fn source_fidelity_with_messages(
        &self,
        source: &AgentSessionSourceRef,
        has_messages: bool,
    ) -> AgentSessionFidelity {
        if encrypted_antigravity(source) {
            return if has_messages {
                AgentSessionFidelity::Partial
            } else {
                AgentSessionFidelity::Locked
            };
        }
        if source.agent == AgentSessionAgentId::Antigravity && !has_messages {
            return AgentSessionFidelity::Partial;
        }
        AgentSessionFidelity::Full
    }

    fn check_companions(
        &self,
        source: &AgentSessionSourceRef,
        mut state: Option<&mut String>,
        mut files: Option<&mut Vec<PathBuf>>,
    ) -> Result<()> {
        let paths = match source.agent {
            AgentSessionAgentId::Grok => [
                "chat_history.jsonl",
                "signals.json",
                "updates.jsonl",
                "prompt_context.json",
            ]
            .into_iter()
            .map(|name| source.physical_path.with_file_name(name))
            .collect(),
            AgentSessionAgentId::Antigravity => {
                if source
                    .physical_path
                    .extension()
                    .is_some_and(|ext| ext == "db")
                {
                    owned::sqlite_sidecars(
                        &source.root,
                        &source.physical_path,
                        state.as_deref_mut().unwrap_or(&mut String::new()),
                    )?;
                }
                antigravity_companions(source)?
            }
            _ => Vec::new(),
        };
        for path in paths {
            if owned::checked(&source.root, &path, false)?
                && let Some(out) = state.as_deref_mut()
            {
                append_stat(out, &path)?;
                if let Some(files) = files.as_deref_mut() {
                    files.push(path);
                }
            }
        }
        Ok(())
    }

    fn roots(&self, agent: AgentSessionAgentId) -> Vec<(String, PathBuf)> {
        match agent {
            AgentSessionAgentId::Claude => {
                let root = if self.use_environment_overrides {
                    claude_root(&self.home)
                } else {
                    self.home.join(".claude").join("projects")
                };
                vec![("claude-jsonl".into(), root)]
            }
            AgentSessionAgentId::Codex => {
                let root = self
                    .use_environment_overrides
                    .then(|| env_path("CODEX_HOME"))
                    .flatten()
                    .unwrap_or_else(|| self.home.join(".codex"));
                vec![
                    ("codex-live".into(), root.join("sessions")),
                    ("codex-archived".into(), root.join("archived_sessions")),
                ]
            }
            AgentSessionAgentId::Grok => vec![(
                "grok-bundle".into(),
                self.home.join(".grok").join("sessions"),
            )],
            AgentSessionAgentId::OpenCode => {
                let root = if self.use_environment_overrides {
                    opencode_root(&self.home)
                } else {
                    self.home.join(".local").join("share").join("opencode")
                };
                vec![
                    ("opencode-storage".into(), root.clone()),
                    ("opencode-sqlite".into(), root),
                ]
            }
            AgentSessionAgentId::Pi => vec![(
                "pi-jsonl".into(),
                self.home.join(".pi").join("agent").join("sessions"),
            )],
            AgentSessionAgentId::Omp => vec![(
                "omp-jsonl".into(),
                self.home.join(".omp").join("agent").join("sessions"),
            )],
            AgentSessionAgentId::Antigravity => vec![
                (
                    "antigravity-ide".into(),
                    self.home.join(".gemini").join("antigravity"),
                ),
                (
                    "antigravity-cli".into(),
                    self.home.join(".gemini").join("antigravity-cli"),
                ),
            ],
            AgentSessionAgentId::Kimi => vec![
                (
                    "kimi-legacy".into(),
                    self.home.join(".kimi").join("sessions"),
                ),
                (
                    "kimi-code".into(),
                    self.home.join(".kimi-code").join("sessions"),
                ),
            ],
        }
    }
}

// NotFound 也可能来自任一悬空父链接。回溯至首个可解析目录，才可将缺失视为正常空来源。
fn provider_root_present(root: &Path) -> Result<bool> {
    for path in root.ancestors() {
        match path.metadata() {
            Ok(metadata) if metadata.is_dir() => return Ok(path == root),
            Ok(_) => return Err(CcrError::ConfigError("invalid session root".into())),
            Err(error)
                if error.kind() == std::io::ErrorKind::NotFound
                    && path
                        .symlink_metadata()
                        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) => {}
            Err(error) => return Err(CcrError::IoError(error)),
        }
    }
    // 连一个可解析的目录都没有，无法证明来源已消失。
    Err(CcrError::ConfigError("unresolved session root".into()))
}

fn source(
    agent: AgentSessionAgentId,
    variant: impl Into<String>,
    root: &Path,
    physical_path: PathBuf,
    kind: AgentSessionSourceKind,
) -> AgentSessionSourceRef {
    AgentSessionSourceRef {
        agent,
        variant: variant.into(),
        root: root.to_path_buf(),
        physical_path,
        kind,
        member_id: None,
        project_hint: None,
    }
}

fn claude_root(home: &Path) -> PathBuf {
    env_path("CLAUDE_PROJECTS_DIR")
        .or_else(|| env_path("CLAUDE_CONFIG_DIR").map(|root| root.join("projects")))
        .unwrap_or_else(|| home.join(".claude").join("projects"))
}

fn opencode_root(home: &Path) -> PathBuf {
    env_path("OPENCODE_DATA_DIR")
        .or_else(|| env_path("XDG_DATA_HOME").map(|root| root.join("opencode")))
        .unwrap_or_else(|| home.join(".local").join("share").join("opencode"))
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

// 仅发现阶段允许局部失败；伴随文件的严格枚举仍必须整体成功。
fn walk_regular_files(
    dir: &Path,
    depth: usize,
    owner: Option<&Path>,
    include: fn(&Path) -> bool,
    gaps: &mut Vec<PathBuf>,
) -> Vec<PathBuf> {
    let mut files = Vec::new();
    if let Some(root) = owner {
        match owned::checked(root, dir, true) {
            Ok(true) => {}
            Ok(false) => return files,
            Err(_) => {
                gaps.push(dir.to_owned());
                return files;
            }
        }
    }
    let mut stack = vec![(dir.to_owned(), depth)];
    while let Some((parent, remaining)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&parent) else {
            gaps.push(parent);
            continue;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                gaps.push(parent.clone());
                continue;
            };
            let path = entry.path();
            let Ok(ty) = entry.file_type() else {
                gaps.push(path);
                continue;
            };
            // 伴随文件由所属来源的指纹检查负责，不能再按另一个项目重复报错。
            if owner.is_some()
                && !ty.is_dir()
                && !include(&path)
                && (path
                    .file_name()
                    .is_some_and(|name| name == "chat_history.jsonl")
                    || matches!(
                        path.extension().and_then(|ext| ext.to_str()),
                        Some("db-journal" | "db-wal" | "db-shm")
                    ))
            {
                continue;
            }
            #[cfg(windows)]
            let redirected = {
                use std::os::windows::fs::MetadataExt;
                !entry
                    .metadata()
                    .is_ok_and(|meta| meta.file_attributes() & 0x400 == 0)
            };
            #[cfg(not(windows))]
            let redirected = false;
            if redirected || ty.is_symlink() {
                gaps.push(path);
                continue;
            }
            if !ty.is_dir() && !include(&path) {
                continue;
            }
            if owner
                .is_some_and(|root| !matches!(owned::checked(root, &path, ty.is_dir()), Ok(true)))
            {
                gaps.push(path);
            } else if ty.is_dir() && remaining > 0 {
                stack.push((path, remaining - 1));
            } else if ty.is_file() {
                files.push(path);
            }
        }
    }
    files
}

fn visit_regular_files_sorted<F>(root: &Path, max_depth: usize, visitor: &mut F) -> Result<()>
where
    F: FnMut(&Path) -> Result<bool>,
{
    fn visit<F>(path: &Path, depth: usize, max_depth: usize, visitor: &mut F) -> Result<bool>
    where
        F: FnMut(&Path) -> Result<bool>,
    {
        if depth > max_depth {
            return Ok(true);
        }
        let mut entries = fs::read_dir(path)
            .map_err(CcrError::IoError)?
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(CcrError::IoError)?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let ty = entry.file_type().map_err(CcrError::IoError)?;
            if ty.is_symlink() {
                continue;
            }
            if ty.is_dir() {
                if !visit(&entry.path(), depth + 1, max_depth, visitor)? {
                    return Ok(false);
                }
            } else if ty.is_file() && !visitor(&entry.path())? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    if root.is_dir() {
        visit(root, 0, max_depth, visitor)?;
    }
    Ok(())
}

fn valid_member_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

/// 去掉 Windows canonicalize 产生的 `\\?\` / `\\?\UNC\` 前缀，便于组件比较。
fn strip_windows_verbatim_prefix(path: &Path) -> PathBuf {
    let Some(value) = path.to_str() else {
        return path.to_owned();
    };
    if let Some(rest) = value.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = value.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

/// 判断 path 是否以路径组件方式位于 root 之下（含相等）。禁止字符串 starts_with。
fn path_is_within_root(root: &Path, path: &Path) -> bool {
    relative_under_root(root, path).is_some()
}

fn relative_under_root(root: &Path, path: &Path) -> Option<PathBuf> {
    let root = strip_windows_verbatim_prefix(root);
    let path = strip_windows_verbatim_prefix(path);
    let root_components: Vec<_> = root.components().collect();
    let path_components: Vec<_> = path.components().collect();
    if root_components.is_empty() || !path_components.starts_with(&root_components) {
        return None;
    }
    let relative: PathBuf = path_components[root_components.len()..].iter().collect();
    // canonicalize 之后不应再出现 `..`；仍拒绝 ParentDir，防止未规范化夹具或混用前缀绕过包含判断。
    if relative
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return None;
    }
    Some(relative)
}

fn antigravity_kind(path: &Path) -> Option<AgentSessionSourceKind> {
    match path.extension()?.to_str()? {
        "db" => Some(AgentSessionSourceKind::Bundle),
        "pb" => Some(AgentSessionSourceKind::File),
        _ => None,
    }
}

/// Check whether discovery covers this stored identity, including when its file is gone.
pub fn scan_covers_source(source: &AgentSessionSourceRef) -> bool {
    let Ok(relative) = source.physical_path.strip_prefix(&source.root) else {
        return false;
    };
    let max_components = match source.agent {
        AgentSessionAgentId::OpenCode if source.kind == AgentSessionSourceKind::SqliteMember => 1,
        AgentSessionAgentId::OpenCode => 2 + OPENCODE_SESSION_DEPTH + 1,
        AgentSessionAgentId::Antigravity => 1 + ANTIGRAVITY_DEPTH + 1,
        AgentSessionAgentId::Grok => GROK_DEPTH + 1,
        _ => MAX_DISCOVERY_DEPTH + 1,
    };
    relative.components().count() <= max_components
        && relative
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
        && valid_source_shape(source, &source.root, &source.physical_path)
}

fn valid_source_shape(
    source: &AgentSessionSourceRef,
    canonical_root: &Path,
    canonical_path: &Path,
) -> bool {
    let Some(relative) = relative_under_root(canonical_root, canonical_path) else {
        return false;
    };
    let extension = canonical_path.extension().and_then(|value| value.to_str());
    let file_name = canonical_path.file_name().and_then(|value| value.to_str());
    match (source.agent, source.variant.as_str()) {
        (AgentSessionAgentId::Claude, "claude-jsonl")
        | (AgentSessionAgentId::Codex, "codex-live" | "codex-archived")
        | (AgentSessionAgentId::Pi, "pi-jsonl")
        | (AgentSessionAgentId::Omp, "omp-jsonl") => {
            source.kind == AgentSessionSourceKind::File
                && source.member_id.is_none()
                && extension == Some("jsonl")
        }
        (AgentSessionAgentId::Kimi, "kimi-legacy" | "kimi-code") => {
            source.kind == AgentSessionSourceKind::File
                && source.member_id.is_none()
                && file_name == Some("wire.jsonl")
        }
        (AgentSessionAgentId::Grok, "grok-bundle") => {
            source.kind == AgentSessionSourceKind::Bundle
                && source.member_id.is_none()
                && file_name == Some("summary.json")
                && canonical_path
                    .parent()
                    .and_then(Path::file_name)
                    .and_then(|value| value.to_str())
                    .is_some_and(valid_member_id)
        }
        (AgentSessionAgentId::OpenCode, "opencode-storage") => {
            source.kind == AgentSessionSourceKind::Bundle
                && source.member_id.is_none()
                && relative.starts_with(Path::new("storage").join("session"))
                && extension == Some("json")
        }
        (AgentSessionAgentId::OpenCode, "opencode-sqlite") => {
            source.kind == AgentSessionSourceKind::SqliteMember
                && source.member_id.as_deref().is_some_and(valid_member_id)
                && file_name == Some("opencode.db")
                && relative == Path::new("opencode.db")
        }
        (AgentSessionAgentId::Antigravity, "antigravity-ide" | "antigravity-cli") => {
            antigravity_kind(canonical_path) == Some(source.kind)
                && source.member_id.is_none()
                && (relative.starts_with("conversations") || relative.starts_with("implicit"))
        }
        _ => false,
    }
}

fn open_sqlite_read_only(path: &Path) -> Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let open_error = || CcrError::DatabaseError("read-only session database open failed".into());
    // 普通只读连接也会在已关闭的 WAL 库旁创建日志和共享内存。仅当两者都不存在时
    // 以不可变方式读已检查点化的主文件；活跃 WAL 必须由 SQLite 合并读取。
    let mut header = [0; 20];
    if File::open(path)
        .and_then(|mut file| file.read_exact(&mut header))
        .is_ok()
        && &header[..16] == b"SQLite format 3\0"
        && header[18] == 2
    {
        let sidecar = |suffix: &str| {
            let mut name = path.as_os_str().to_owned();
            name.push(suffix);
            PathBuf::from(name).try_exists().map_err(|_| open_error())
        };
        match (sidecar("-wal")?, sidecar("-shm")?) {
            (false, false) if !sidecar("-journal")? => {
                let file = strip_windows_verbatim_prefix(path);
                let file = file
                    .to_str()
                    .ok_or_else(open_error)?
                    .replace('%', "%25")
                    .replace('?', "%3F")
                    .replace('#', "%23");
                return Connection::open_with_flags(
                    format!("file:{file}?mode=ro&immutable=1"),
                    flags | OpenFlags::SQLITE_OPEN_URI,
                )
                .map_err(|_| open_error());
            }
            (true, true) => {}
            _ => return Err(open_error()),
        }
    }
    Connection::open_with_flags(path, flags).map_err(|_| open_error())
}

fn sqlite_session_ids(path: &Path) -> Result<Vec<String>> {
    let conn = open_sqlite_read_only(path)?;
    let mut stmt = conn
        .prepare("SELECT id FROM session ORDER BY id")
        .map_err(|_| CcrError::DatabaseError("session member listing failed".into()))?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|_| CcrError::DatabaseError("session member listing failed".into()))?;
    rows.map(|row| {
        row.ok()
            .filter(|id| valid_member_id(id))
            .ok_or_else(|| CcrError::DatabaseError("invalid session member listing".into()))
    })
    .collect()
}

fn sqlite_member_exists(path: &Path, member: &str) -> Result<bool> {
    let conn = open_sqlite_read_only(path)?;
    conn.query_row(
        "SELECT 1 FROM session WHERE id = ?1 LIMIT 1",
        [member],
        |_| Ok(()),
    )
    .optional()
    .map(|value| value.is_some())
    .map_err(|_| CcrError::DatabaseError("session member validation failed".into()))
}

fn sqlite_session_watermark(path: &Path, member: &str) -> Result<String> {
    let conn = open_sqlite_read_only(path)?;
    let value = conn
        .query_row(
            "SELECT COALESCE(time_updated, 0) FROM session WHERE id = ?1",
            [member],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .map_err(|_| CcrError::DatabaseError("session member watermark failed".into()))?
        .unwrap_or_default();
    Ok(value.to_string())
}

fn append_stat(output: &mut String, path: &Path) -> Result<()> {
    let metadata = path.metadata().map_err(CcrError::IoError)?;
    let modified = metadata
        .modified()
        .ok()
        .and_then(|value| value.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |value| value.as_nanos());
    output.push_str(&format!(
        "{}:{}:{modified};",
        path.file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("source"),
        metadata.len()
    ));
    Ok(())
}

fn native_session_id(source: &AgentSessionSourceRef) -> String {
    source
        .member_id
        .clone()
        .or_else(|| {
            source
                .physical_path
                .file_stem()
                .and_then(|value| value.to_str())
                .map(ToString::to_string)
        })
        .unwrap_or_else(|| native_source_key(source))
}

fn native_source_key(source: &AgentSessionSourceRef) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(source.agent.as_str().as_bytes());
    hasher.update(source.variant.as_bytes());
    hasher.update(source.physical_path.as_os_str().as_encoded_bytes());
    if let Some(member) = &source.member_id {
        hasher.update(member.as_bytes());
    }
    hasher.finalize().to_hex()[..20].to_string()
}

// split 和 JSON 读取会重试 Interrupted。把中断作为本次快照失败交还调用方，不在这里轮询。
struct SessionInput<R>(R);

impl<R: Read> Read for SessionInput<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self.0.read(buf) {
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => Err(std::io::Error::other(e)),
            result => result,
        }
    }
}

// 先消费物理行，再解码 UTF-8。只有已消费的坏行可跳过，底层读错必须结束本次读取。
fn jsonl_records(input: impl Read) -> impl Iterator<Item = Result<Option<Value>>> {
    #[cfg(test)]
    let input = jsonl_read_tests::Input(input);
    BufReader::new(SessionInput(input))
        .split(b'\n')
        .filter_map(|line| {
            let bytes = match line {
                Ok(bytes) => bytes,
                Err(error) => return Some(Err(CcrError::IoError(error))),
            };
            let text = std::str::from_utf8(&bytes).ok();
            if text.is_some_and(|line| line.trim().is_empty()) {
                return None;
            }
            Some(Ok(text.and_then(|line| serde_json::from_str(line).ok())))
        })
}

fn read_jsonl_values(source: &AgentSessionSourceRef, degraded: &mut bool) -> Result<Vec<Value>> {
    let file = if source.agent == AgentSessionAgentId::Grok {
        // Grok 可以只有摘要。只允许伴随文件确实缺失，其他打开失败必须交给刷新重试。
        match File::open(source.physical_path.with_file_name("chat_history.jsonl")) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                *degraded = true;
                return Ok(Vec::new());
            }
            Err(e) => return Err(CcrError::IoError(e)),
        }
    } else {
        File::open(&source.physical_path).map_err(CcrError::IoError)?
    };
    let mut values = Vec::new();
    let mut malformed = false;
    for record in jsonl_records(file) {
        match record? {
            Some(value) => values.push(value),
            None => malformed = true,
        }
    }
    // 可恢复的坏行仍走部分记录；完全损坏不能以文件修改时间覆盖上次活动。
    if malformed && values.is_empty() {
        return Err(CcrError::ConfigError("invalid session JSONL".into()));
    }
    *degraded |= malformed;
    Ok(values)
}

fn jsonl_messages(values: &[Value], agent: AgentSessionAgentId) -> Vec<AgentSessionMessage> {
    let events = agent == AgentSessionAgentId::Codex && !values.iter().any(codex::transcript);
    values
        .iter()
        .filter_map(|value| {
            normalize_message(value, agent)
                .or_else(|| if events { codex::event(value) } else { None })
        })
        .collect()
}

fn read_jsonl_message_page(
    source: &AgentSessionSourceRef,
    path: &Path,
    before: Option<u32>,
    limit: usize,
) -> Result<BoundedProviderPage> {
    let file = File::open(path).map_err(CcrError::IoError)?;
    let length = file.metadata().map_err(CcrError::IoError)?.len();
    let mut snapshot = file.take(length);
    let mut ordinary = BoundedMessageWindow::new(source, before, limit);
    let mut allow_events = source.agent == AgentSessionAgentId::Codex;
    let mut fallback = None;
    let mut malformed = false;
    for record in jsonl_records(&mut snapshot) {
        let Some(value) = record? else {
            malformed = true;
            continue;
        };
        // 只在首个可见事件处分叉。两页共用同一次读取，追加的正式消息留到下一次打开。
        if allow_events && value["type"] == "event_msg" {
            if let Some(event) = codex::event(&value) {
                fallback.get_or_insert_with(|| ordinary.clone()).push(event);
            }
            continue;
        }
        let parsed = normalize_message(&value, source.agent);
        let Some(message) = parsed else { continue };
        if allow_events && matches!(message.role.as_str(), "user" | "assistant") {
            allow_events = false;
            fallback = None;
        }
        if let Some(events) = &mut fallback
            && events.wants_more()
        {
            events.push(message.clone());
        }
        // 即使两页均已到游标，后续正式发言仍可能使前面的事件全部变成镜像。
        if !ordinary.push(message) && fallback.is_none() {
            ordinary.degraded = malformed;
            return Ok(ordinary.finish());
        }
    }
    if snapshot.limit() != 0 {
        return Err(CcrError::IoError(std::io::ErrorKind::UnexpectedEof.into()));
    }
    let mut selected = fallback.unwrap_or(ordinary);
    selected.degraded = malformed;
    Ok(selected.finish())
}

fn visible_role(role: &str) -> bool {
    !role.trim().is_empty() && !private_label(role)
}

fn private_label(label: &str) -> bool {
    matches!(
        label.trim().to_ascii_lowercase().as_str(),
        "analysis"
            | "thinking"
            | "think"
            | "reasoning"
            | "context"
            | "metadata"
            | "developer"
            | "credentials"
            | "auth"
            | "session_meta"
            | "turn_context"
            | "redacted_thinking"
    )
}

fn private_marker(field: &Value) -> bool {
    field.as_str().is_some_and(private_label)
}

fn private_event(value: &Value) -> bool {
    private_marker(&value["type"]) || private_marker(&value["role"])
}

// 正文和可搜索元数据只检查实际选中的信封链，不能由同层弃选的载荷决定可见性。
fn message_layers(value: &Value) -> impl Iterator<Item = &Value> {
    std::iter::successors(Some(value), |layer| message_child(layer))
}

fn private_message(value: &Value) -> bool {
    message_layers(value).any(private_event)
}

fn call_label(label: &str) -> bool {
    matches!(
        label.trim(),
        "tool_call"
            | "tool_use"
            | "toolCall"
            | "ToolCall"
            | "tool.call"
            | "function_call"
            | "custom_tool_call"
    )
}

fn is_call(value: &Value) -> bool {
    ["type", "role"]
        .into_iter()
        .any(|key| value[key].as_str().is_some_and(call_label))
}

// type:tool 可由 state 提供返回，但与调用一样不能为发言或会话元数据背书。
fn call_or_tool(value: &Value) -> bool {
    is_call(value) || value["type"] == "tool"
}

// 展示角色可以来自外层，旧标题的资格只能来自实际选中的用户发言。
struct SelectedMessage {
    message: AgentSessionMessage,
    user_speech: bool,
}

impl SelectedMessage {
    fn single(message: AgentSessionMessage) -> Self {
        Self {
            user_speech: message.role == "user",
            message,
        }
    }
}

fn normalize_message(value: &Value, agent: AgentSessionAgentId) -> Option<AgentSessionMessage> {
    Some(selected_message(value, agent)?.message)
}

fn selected_message(value: &Value, agent: AgentSessionAgentId) -> Option<SelectedMessage> {
    if agent == AgentSessionAgentId::Kimi
        && let Some(event) = kimi_event(value)
    {
        return event.project(value);
    }
    if private_message(value) {
        return None;
    }
    // Codex 的结果没有 role；即使调用或事件镜像带有角色，也不能重复计入。
    if agent == AgentSessionAgentId::Codex {
        if value["type"] == "event_msg" || is_call(value) {
            return None;
        }
        if value["type"] == "response_item"
            && let Some(payload) = message_child(value)
        {
            match payload["type"].as_str() {
                Some("function_call_output" | "custom_tool_call_output") if !is_call(payload) => {
                    return codex_tool_output(value, payload).map(SelectedMessage::single);
                }
                Some("message") | None => {}
                _ => return None,
            }
        }
    }
    project_message(value, agent, None)
}

fn project_message(
    value: &Value,
    agent: AgentSessionAgentId,
    prompt_role: Option<&str>,
) -> Option<SelectedMessage> {
    let mut kind = match prompt_role {
        Some(role) => MessageKind::Speaker(role),
        None => message_kind(value)?,
    };
    let require_body = prompt_role.is_some() || agent == AgentSessionAgentId::Codex;
    let mut item = value;
    let mut role = None;
    let mut implied = None;
    let mut timestamp = None;
    let mut body = MessageParts::default();
    let fallback = || json_timestamp(&value["time"]["created"]);
    let speaker = loop {
        // 各层显式角色优先于类型推导；只沿同一条可见信封路径取时间和正文。
        timestamp = timestamp.or_else(|| json_timestamp(&item["timestamp"]));
        let child = message_child(item);
        if matches!(kind, MessageKind::Speaker(_) | MessageKind::Wrapper) {
            if let MessageKind::Speaker(speaker) = kind {
                role = explicit_role(item).or(role);
                implied = Some(speaker);
            } else if item["type"] == "text" {
                // 独立文本事件可推导助手；嵌在消息或结果中的文本块本身没有发言人。
                implied = implied.or(Some("assistant"));
            }
            body.call_name = explicit_tool_name(item).or(body.call_name);
            if let Some(next) = child {
                kind = message_kind(next)?;
                item = next;
                continue;
            }
            let default = role.or(implied)?;
            let content = message_content(value, item, default);
            break body.visit_speech(content, role, default, agent);
        }
        // 只有整条路径都没有普通发言人时，信封的显式工具名才可传给独立结果。
        if role.or(implied).is_some() {
            body.call_name = None;
        }
        if matches!(kind, MessageKind::Call) {
            if require_body {
                return None;
            }
            let clock = timestamp.or_else(|| call_timestamp(item)).or_else(fallback);
            return call_message(item, None, clock).map(SelectedMessage::single);
        }
        if matches!(kind, MessageKind::Tool) {
            let role = role
                .or_else(|| explicit_role(item))
                .or(implied)
                .unwrap_or("tool");
            body.append_result(item, ContentKind::ToolMessage(item));
            break role.to_owned();
        }
        // 工具角色可包装独立调用；明确的返回则不取调用的名字、参数或时间。
        let nested = match child.and_then(|v| Some((v, message_kind(v)?))) {
            Some((_, MessageKind::Call)) if item["type"] == "tool_result" => item,
            Some((next, next_kind @ (MessageKind::Call | MessageKind::Tool))) => {
                item = next;
                kind = next_kind;
                continue;
            }
            Some((next, MessageKind::Wrapper | MessageKind::Result | MessageKind::Speaker(_))) => {
                next
            }
            None => item,
        };
        return body
            .finish_result_envelope(item, nested, timestamp, value)
            .map(SelectedMessage::single);
    };
    // 提示和 Codex 消息仅有调用或信封工具名时不构成发言。
    if require_body && !body.has_speech_or_result() {
        return None;
    }
    body.finish_speech(speaker, item, timestamp.or_else(fallback))
}

fn message_child(value: &Value) -> Option<&Value> {
    value.get("message").filter(|m| m.is_object()).or_else(|| {
        // 普通消息只沿非空对象继续；独立结果的载荷还可以直接是文本或块列表。
        value.get("payload").filter(|child| match child {
            Value::Object(fields) => !fields.is_empty(),
            Value::String(_) | Value::Array(_) => result_marker(value),
            _ => false,
        })
    })
}

fn codex_tool_output(value: &Value, payload: &Value) -> Option<AgentSessionMessage> {
    // Codex 只信任载荷自身的状态，块必须显式声明文本类型。
    let output = &payload["output"];
    let blocks = output
        .as_array()
        .map_or(std::slice::from_ref(output), Vec::as_slice);
    let mut text = String::new();
    let mut clipped = false;
    for block in blocks {
        if (output.is_string() || !block["type"].is_null())
            && matches!(
                message_kind(block),
                Some(MessageKind::Wrapper | MessageKind::Result)
            )
            && let Some(value) = text_part(block)
        {
            append_bounded_text(&mut text, value, &mut clipped);
        }
    }
    // 每个有效文本块都会追加分隔符；全被过滤的非空数组不等于显式空数组。
    let supplied = text.pop().is_some() || blocks.is_empty();
    let mut message = tool_result_message(
        supplied.then_some(&text),
        string_at(payload, &["name"]),
        error_flag(payload),
        message_timestamp(value, payload),
    )?;
    message.clipped |= clipped;
    Some(message)
}

// 保留事件时间优先级；缺失或无效时再读 Pi/OMP 消息和 Codex 载荷。
fn message_timestamp(value: &Value, nested: &Value) -> Option<DateTime<Utc>> {
    json_timestamp(&value["timestamp"])
        .or_else(|| json_timestamp(&nested["timestamp"]))
        .or_else(|| json_timestamp(&value["time"]["created"]))
}

fn json_timestamp(time: &Value) -> Option<DateTime<Utc>> {
    match time {
        Value::String(text) => ClockUnit::Auto.text(text),
        Value::Number(n) if n.is_f64() => ClockUnit::Auto.fractional(n.as_f64()?),
        _ => ClockUnit::Auto.integer(time.as_i64()?),
    }
}

fn tool_role(role: &str) -> bool {
    matches!(role, "tool" | "tool_result" | "toolResult")
}

fn nonblank(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
}

fn explicit_tool_name(value: &Value) -> Option<String> {
    ["tool_name", "toolName", "tool"]
        .into_iter()
        .find_map(|key| nonblank(&value[key]))
}

// 仅在调用或结果身份已核实后读取 name，普通发言人的名字不是工具名。
fn tool_block_name(value: &Value) -> Option<String> {
    explicit_tool_name(value)
        .or_else(|| nonblank(&value["name"]))
        .or_else(|| {
            let function = value.get("function")?;
            if private_event(function)
                || explicit_role(function).is_some()
                || (!function["type"].is_null() && function["type"] != "function")
            {
                return None;
            }
            nonblank(&function["name"])
        })
}

// 调用只沿选中的对象向下找证据；不能在名字缺失时重新打开同层 payload。
fn call_layers(call: &Value) -> impl Iterator<Item = &Value> {
    std::iter::successors(Some(call), |layer| {
        message_child(layer).filter(|child| match message_kind(child) {
            Some(MessageKind::Call) => true,
            Some(MessageKind::Wrapper) => child["type"].is_null() || child["type"] == "message",
            _ => false,
        })
    })
}

fn call_name(call: &Value) -> Option<String> {
    call_layers(call).find_map(tool_block_name)
}

// 独立调用统一为工具身份；随正文出现的调用由正文消息保留原发言人。
fn call_message(
    call: &Value,
    part_name: Option<String>,
    timestamp: Option<DateTime<Utc>>,
) -> Option<AgentSessionMessage> {
    display_message(
        "tool",
        String::new(),
        call_name(call).or(part_name),
        timestamp,
    )
}

fn call_timestamp(call: &Value) -> Option<DateTime<Utc>> {
    call_layers(call).find_map(|layer| json_timestamp(&layer["timestamp"]))
}

fn error_flag(item: &Value) -> Option<bool> {
    ["isError", "is_error"]
        .into_iter()
        .filter_map(|key| item.get(key)?.as_bool())
        .max()
}

enum MessageKind<'a> {
    Speaker(&'a str),
    Wrapper,
    Call,
    Tool,
    Result,
}

enum TypeField<'a> {
    Untyped,
    Named(&'a str),
    Invalid,
}

// 缺失或 null 的 type 才按无类型旧块处理；非字符串与纯空白 type 视为损坏并统一拒绝。
fn type_field(item: &Value) -> TypeField<'_> {
    match &item["type"] {
        Value::Null => TypeField::Untyped,
        Value::String(label) if !label.trim().is_empty() => TypeField::Named(label),
        _ => TypeField::Invalid,
    }
}

fn explicit_role(item: &Value) -> Option<&str> {
    item["role"].as_str().filter(|role| visible_role(role))
}

fn result_marker(item: &Value) -> bool {
    item["type"] == "tool_result" || item["role"].as_str().is_some_and(tool_role)
}

// 内外信封与混排块共用类型边界；显式未知角色可见，但角色不能授权图片或私有类型。
fn message_kind(item: &Value) -> Option<MessageKind<'_>> {
    if private_event(item) {
        return None;
    }
    let speaker = match type_field(item) {
        TypeField::Named("system") => Some("system"),
        TypeField::Named("user" | "human" | "turn.prompt") => Some("user"),
        TypeField::Named("assistant" | "agent_message") => Some("assistant"),
        TypeField::Named("message" | "response_item" | "tool" | "tool_result" | "text")
        | TypeField::Untyped => None,
        TypeField::Named(label) if call_label(label) => None,
        TypeField::Named(_) if text_part(item).is_some() => None,
        TypeField::Named(_) | TypeField::Invalid => return None,
    };
    Some(if is_call(item) {
        MessageKind::Call
    } else if item["type"] == "tool" {
        MessageKind::Tool
    } else if result_marker(item) {
        MessageKind::Result
    } else {
        explicit_role(item)
            .or(speaker)
            .map_or(MessageKind::Wrapper, MessageKind::Speaker)
    })
}

// prompt 只从顶层回退；旧标题也要区分没有正文和正文被拒绝。
fn message_content<'a>(value: &'a Value, item: &'a Value, role: &str) -> Option<&'a Value> {
    speech_content(item).or_else(|| match role {
        "user" | "assistant" => value.get("prompt"),
        _ => None,
    })
}

fn speech_content(item: &Value) -> Option<&Value> {
    item.get("content").or_else(|| item.get("text"))
}

fn text_block(item: &Value) -> bool {
    matches!(
        item["type"].as_str(),
        Some("text" | "input_text" | "output_text")
    )
}

fn text_part(item: &Value) -> Option<&str> {
    if !matches!(type_field(item), TypeField::Untyped) && !text_block(item) {
        return None;
    }
    item.as_str().or_else(|| item.get("text")?.as_str())
}

// 只有 Kimi 使用这些专属入口；未命中时仍沿通用 message / payload 链读取。
enum KimiEvent<'a> {
    TopLevelTurn,
    Prompt(&'a Value),
    Turn(&'a Value),
    Part(&'a Value, &'a Value),
    Call(&'a Value),
    Result(&'a Value),
    Ignored,
}

fn kimi_event(value: &Value) -> Option<KimiEvent<'_>> {
    // 顶层提示先确定正文入口，不能把它的 message 再分派成独立 wire 事件。
    match value["type"].as_str() {
        Some("TurnBegin") => return Some(KimiEvent::TopLevelTurn),
        Some("turn.prompt" | "turn.steer") => return Some(KimiEvent::Prompt(&value["input"])),
        _ => {}
    }
    let loop_event = value["type"] == "context.append_loop_event";
    let event = &value[if loop_event { "event" } else { "message" }];
    Some(match (loop_event, event["type"].as_str()) {
        (false, Some("ToolCall")) | (true, Some("tool.call")) => KimiEvent::Call(event),
        (false, Some("ToolResult")) | (true, Some("tool.result")) => KimiEvent::Result(event),
        (false, Some("TurnBegin")) => KimiEvent::Turn(event),
        (false, Some("ContentPart")) => KimiEvent::Part(event, &event["payload"]),
        (true, Some("content.part")) => KimiEvent::Part(event, &event["part"]),
        (true, _) => KimiEvent::Ignored,
        _ => return None,
    })
}

impl KimiEvent<'_> {
    fn project(self, value: &Value) -> Option<SelectedMessage> {
        if private_event(value) {
            return None;
        }
        match self {
            Self::TopLevelTurn if speech_layer(value) && !private_message(value) => {
                project_message(value, AgentSessionAgentId::Kimi, Some("user"))
            }
            Self::Call(event) if !private_message(event) => {
                let clock = message_timestamp(value, event)
                    .or_else(|| call_timestamp(event))
                    .or_else(|| json_timestamp(&event["time"]["created"]));
                call_message(event, None, clock).map(SelectedMessage::single)
            }
            // 多个候选返回由 KimiBranch 各自核实可见性，不用旁支否决正文。
            Self::Result(event) if !is_call(value) => {
                kimi_result(event, message_timestamp(value, event)).map(SelectedMessage::single)
            }
            Self::Prompt(input) if speech_layer(value) => kimi_prompt(
                value,
                input,
                explicit_role(value),
                message_timestamp(value, input),
            ),
            Self::Turn(event) => {
                let part = &event["payload"];
                let (role, clock) = kimi_speech(value, event, part)?;
                kimi_prompt(value, part.get("user_input")?, role, clock)
            }
            Self::Part(event, part) if part["type"] == "text" => {
                let (role, clock) = kimi_speech(value, event, part)?;
                display_message(
                    role.unwrap_or("assistant"),
                    string_at(part, &["text"])?,
                    None,
                    clock,
                )
                .map(SelectedMessage::single)
            }
            _ => None,
        }
    }
}

fn speech_layer(layer: &Value) -> bool {
    !private_event(layer) && !call_or_tool(layer) && !result_marker(layer)
}

// 循环事件的 part 不借用旁边的 payload；输入本身还可以包含独立返回。
fn kimi_speech<'a>(
    value: &'a Value,
    event: &'a Value,
    part: &'a Value,
) -> Option<(Option<&'a str>, Option<DateTime<Utc>>)> {
    if ![value, event, part].into_iter().all(speech_layer) {
        return None;
    }
    let role = [part, event, value].into_iter().find_map(explicit_role);
    let clock = message_timestamp(value, event).or_else(|| message_timestamp(event, part));
    Some((role, clock))
}

fn kimi_prompt(
    value: &Value,
    input: &Value,
    role: Option<&str>,
    clock: Option<DateTime<Utc>>,
) -> Option<SelectedMessage> {
    if private_event(input) || is_call(input) {
        return None;
    }
    let mut body = MessageParts::default();
    let speaker = body.visit_speech(Some(input), role, "user", AgentSessionAgentId::Kimi);
    // 提示中的调用可附在正文上，但提示本身不是独立调用事件。
    if !body.has_speech_or_result() {
        return None;
    }
    body.finish_speech(speaker, value, clock)
}

fn kimi_result(record: &Value, timestamp: Option<DateTime<Utc>>) -> Option<AgentSessionMessage> {
    // 每层包装最多出现一次。沿用原有的正文优先级：return_value > result > payload，
    // 同类返回优先更完整的包装路径。名称和时钟只沿选中的路径继承。
    const WRAPPERS: &[&str] = &["payload", "result", "return_value"];
    let selected = KimiBranch::read(record, WRAPPERS, None)?;
    selected
        .body
        .finish("tool".into(), record, timestamp.or(selected.timestamp))
}

// 按字段声明顺序比较：先看是否含 return_value，再看 result，最后看 payload。
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
struct KimiPath {
    return_value: bool,
    result: bool,
    payload: bool,
}

#[derive(Default)]
struct KimiBranch {
    body: MessageParts,
    timestamp: Option<DateTime<Utc>>,
    path: KimiPath,
}

impl KimiBranch {
    fn read(layer: &Value, wrappers: &[&str], ancestor: Option<&str>) -> Option<Self> {
        if private_event(layer) || is_call(layer) {
            return None;
        }
        let kind = message_kind(layer);
        let envelope = match layer["type"].as_str() {
            Some("ToolResult" | "tool.result" | "tool_result") => true,
            None if layer.is_object() => {
                matches!(kind, Some(MessageKind::Wrapper | MessageKind::Result))
            }
            _ => false,
        };
        let mut selected = Self::default();
        if envelope {
            selected.read_envelope(layer, wrappers, ancestor);
        } else {
            let evidence = selected
                .body
                .visit_outputs([layer], ContentKind::Output(None));
            // 空数组可穿过透明包装，空串必须直接给出；两者都不能替独立结果补名。
            if !selected.body.result.present()
                && evidence.text != OutputText::Body
                && (evidence.empty_array || layer.as_str().is_some_and(str::is_empty))
            {
                selected.body.result.inherit(ancestor);
            }
        }
        if !selected.body.has_output() && !selected.body.result.present() {
            return None;
        }
        if !matches!(kind, Some(MessageKind::Speaker(_))) {
            selected.timestamp = json_timestamp(&layer["timestamp"])
                .or_else(|| json_timestamp(&layer["time"]["created"]))
                .or(selected.timestamp);
        }
        Some(selected)
    }

    fn read_envelope(&mut self, layer: &Value, wrappers: &[&str], ancestor: Option<&str>) {
        let supplied = self.body.visit_result_fields(layer);
        // 在选支前沿普通包装层传递名称；独立结果不能把匿名报错归到相邻工具。
        let independent = result_marker(layer);
        let name = tool_block_name(layer);
        let owner = name
            .as_deref()
            .or(if independent { None } else { ancestor });
        if supplied && !self.body.result.present() {
            self.body.result.inherit(owner);
        }
        for (i, &key) in wrappers.iter().enumerate() {
            if let Some(mut child) = layer
                .get(key)
                .and_then(|v| Self::read(v, &wrappers[i + 1..], owner))
            {
                match key {
                    "return_value" => child.path.return_value = true,
                    "result" => child.path.result = true,
                    _ => child.path.payload = true,
                }
                self.choose(child);
            }
        }
        let error = error_flag(layer);
        if self.body.has_output() || self.body.result.present() || error == Some(true) {
            // 普通字段的错误可沿包装路径继承；已有独立身份的结果只在经过具名层时补名。
            let inherited = if self.body.result.present() {
                name.as_deref()
            } else {
                owner
            };
            self.body.result.finish_wrapper(inherited, error);
        }
    }

    fn choose(&mut self, mut other: Self) {
        // 正文胜过空返回，未选中的分支只保留明确的报错及其归属。
        let rank = |branch: &Self| {
            let output = branch.body.has_output();
            (
                output,
                !output && branch.body.result.error == Some(true),
                branch.path,
            )
        };
        if rank(&other) > rank(self) {
            std::mem::swap(self, &mut other);
        }
        other.body.result.discard_output();
        self.body.result.merge(other.body.result);
    }
}

fn tool_result_message(
    output: Option<&str>,
    tool_name: Option<String>,
    tool_error: Option<bool>,
    timestamp: Option<DateTime<Utc>>,
) -> Option<AgentSessionMessage> {
    if output.is_none() && tool_error != Some(true) {
        return None;
    }
    let (content, clipped) = clip_utf8(output.unwrap_or_default(), MAX_MESSAGE_BYTES);
    Some(AgentSessionMessage {
        key: String::new(),
        ordinal: 0,
        role: "tool".into(),
        timestamp,
        content,
        tool_name: tool_name.filter(|name| !name.trim().is_empty()),
        tool_error,
        output_ranges: None,
        request_title: None,
        clipped,
    })
}

fn display_message(
    role: &str,
    content: String,
    tool_name: Option<String>,
    timestamp: Option<DateTime<Utc>>,
) -> Option<AgentSessionMessage> {
    // 显式调用即使缺少工具名也有独立身份，但没有可披露的输出。
    let tool_name = tool_name.filter(|name| !name.trim().is_empty());
    if role != "tool" && content.trim().is_empty() && tool_name.is_none() {
        return None;
    }
    let request_title = if role == "user" {
        titles::request(&content)
    } else {
        None
    };
    let (content, clipped) = clip_utf8(&content, MAX_MESSAGE_BYTES);
    Some(AgentSessionMessage {
        key: String::new(),
        ordinal: 0,
        role: role.into(),
        timestamp,
        request_title,
        content,
        tool_name,
        tool_error: None,
        output_ranges: None,
        clipped,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ContentKind<'a> {
    Prose(&'a str, AgentSessionAgentId),
    ResultsOnly,
    ToolMessage(&'a Value),
    Output(Option<&'a Value>),
}

impl ContentKind<'_> {
    fn is_message(self) -> bool {
        matches!(
            self,
            Self::Prose(..) | Self::ResultsOnly | Self::ToolMessage(_)
        )
    }

    fn accepts_output(self) -> bool {
        matches!(self, Self::Output(_) | Self::ToolMessage(_))
    }

    fn output_kind(self) -> Self {
        match self {
            Self::ToolMessage(header) | Self::Output(Some(header)) => Self::Output(Some(header)),
            _ => Self::Output(None),
        }
    }

    fn accepts_call(self) -> bool {
        match self {
            Self::Prose(_, agent) => agent != AgentSessionAgentId::Codex,
            Self::ToolMessage(_) => true,
            _ => false,
        }
    }
}

// 只控制是否写入输出缓冲区，不改变独立返回的认定、字段优先级或发言人边界。
#[derive(Default, PartialEq, Eq)]
enum OutputMode {
    #[default]
    Retain,
    ErrorOnly,
}

// 输出缓冲区可能已经截满；可见性和字段优先级只取决于实际读到的块。
#[derive(Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum OutputText {
    #[default]
    Missing,
    Empty,
    Body,
}

// 空数组证明返回但不占行；同一字段里的空文本块还要保留分隔符。
#[derive(Default, Clone, Copy)]
struct OutputEvidence {
    text: OutputText,
    empty_array: bool,
}

impl OutputEvidence {
    fn proves_result(self, error: Option<bool>) -> bool {
        self.empty_array || self.text != OutputText::Missing || error == Some(true)
    }
}

// 未选中字段只保留报错归属，等选中正文补齐信封名后再比较。
#[derive(Clone, Default, PartialEq, Eq)]
enum Owner {
    #[default]
    Absent,
    Single(Option<String>),
    Mixed,
}

impl Owner {
    fn merge(&mut self, other: Self) {
        if *self == Self::Absent {
            *self = other;
        } else if other != Self::Absent && (*self != other || *self == Self::Single(None)) {
            // 只有相同的具名结果能共用归属；两个匿名块不能合成一个可补名的结果。
            *self = Self::Mixed;
        }
    }
}

#[derive(Default)]
struct ResultFacts {
    owner: Owner,
    error: Option<bool>,
    // 字段或数组被舍弃时，只有明确报错的块能参与归属比较。
    error_owner: Owner,
    fallback_error: Owner,
}

impl ResultFacts {
    fn present(&self) -> bool {
        self.owner != Owner::Absent
    }

    fn inherit(&mut self, name: Option<&str>) {
        // 仅本支的唯一匿名结果和它自己的报错一起补名；旁支报错不得继承共用信封。
        if self.owner == Owner::Single(None) && self.error_owner == Owner::Single(None) {
            self.error_owner = Owner::Single(name.map(str::to_owned));
        }
        if matches!(self.owner, Owner::Absent | Owner::Single(None)) {
            self.owner = Owner::Single(name.map(str::to_owned));
        }
    }

    fn finish_wrapper(&mut self, name: Option<&str>, error: Option<bool>) {
        self.inherit(name);
        if error == Some(true) {
            // 匿名包装首次或重复报错都归于本支已核实的结果；多结果不能靠共用包装消歧。
            let owner = match (&self.owner, name) {
                (Owner::Single(_), Some(name)) => Owner::Single(Some(name.to_owned())),
                _ => self.owner.clone(),
            };
            if self.error_owner != owner {
                self.error_owner.merge(owner);
            }
        }
        self.error = self.error.max(error);
    }

    fn merge(&mut self, other: Self) {
        self.owner.merge(other.owner);
        self.error = self.error.max(other.error);
        self.error_owner.merge(other.error_owner);
        self.fallback_error.merge(other.fallback_error);
        // 同层字段与包装分支遵守同一归属规则。独立匿名结果遇到别处的报错后，
        // 共同信封不能再替它们建立关联；普通文本尚无独立身份，仍可沿本支继承。
        if self.owner == Owner::Single(None) && self.fallback_error != Owner::Absent {
            self.owner = Owner::Mixed;
        }
    }

    fn discard_output(&mut self) {
        self.owner = Owner::Absent;
        if self.error == Some(true) {
            self.fallback_error
                .merge(std::mem::take(&mut self.error_owner));
        } else {
            self.error = None;
        }
    }

    fn name(mut self) -> Option<String> {
        if self.present() {
            self.owner.merge(self.fallback_error);
        }
        match self.owner {
            Owner::Single(name) => name,
            _ => None,
        }
    }
}

// 在写入正文的叶子上判定发言人，透明包装、私有块和空白不改变归属。
#[derive(Default)]
enum Speakers {
    #[default]
    None,
    One(String),
    Several,
}

// JSON 消息和两种 OpenCode 存储共用正文、调用、结果投影，标题与统计均从可展示消息派生。
#[derive(Default)]
struct MessageParts {
    text: String,
    speakers: Speakers,
    // 用户片段单独限长；展示缓冲区可能早已被其他发言人占满。
    user_prose: titles::UserProse,
    output: String,
    output_mode: OutputMode,
    // OpenCode 的具名中性消息块在结果内也沿 content 透传；其他提供方仍只透传无类型包装。
    opencode_parts: bool,
    evidence: OutputEvidence,
    // 每组相邻输出对应的正文插入点及输出缓冲区末尾；截断时仍优先保留请求。
    insertions: Vec<(usize, usize)>,
    result: ResultFacts,
    clipped: bool,
    call_name: Option<String>,
}

impl MessageParts {
    fn append_opencode_part(&mut self, header: &Value, mut part: Value, degraded: &mut bool) {
        if !part.is_object() {
            *degraded = true;
            return;
        }
        // 私密头仍核对每个文件的归属，但不展开正文。
        if private_event(header) {
            return;
        }
        check_opencode_block(&mut part, degraded);
        // 调用头下所有片段都要核验，但只有调用片段能补名。
        if is_call(header) {
            if self.call_name.is_none() && is_call(&part) && !private_event(&part) {
                self.call_name = call_name(&part);
            }
            return;
        }
        let kind = if header["role"].as_str().is_some_and(tool_role) {
            ContentKind::ToolMessage(header)
        } else {
            ContentKind::Prose(
                explicit_role(header).unwrap_or("unknown"),
                AgentSessionAgentId::OpenCode,
            )
        };
        self.opencode_parts = true;
        self.visit(&part, kind);
        // 头部缺失或不可读时仍保留独立核验的正文，但不能由片段自行确认作者。
        if explicit_role(header).is_none() {
            self.user_prose = titles::UserProse::Empty;
        }
    }

    fn has_speech_or_result(&self) -> bool {
        self.result.present() || !matches!(self.speakers, Speakers::None)
    }

    fn visit_speech(
        &mut self,
        content: Option<&Value>,
        explicit: Option<&str>,
        inferred: &str,
        agent: AgentSessionAgentId,
    ) -> String {
        let default = explicit.unwrap_or(inferred);
        if let Some(content) = content {
            self.visit(content, ContentKind::Prose(default, agent));
        }
        match (explicit, &self.speakers) {
            (None, Speakers::One(role)) => role.clone(),
            _ => default.to_owned(),
        }
    }

    fn finish_speech(
        self,
        role: String,
        header: &Value,
        timestamp: Option<DateTime<Utc>>,
    ) -> Option<SelectedMessage> {
        let user_speech =
            role == "user" && matches!(&self.speakers, Speakers::One(speaker) if speaker == "user");
        Some(SelectedMessage {
            message: self.finish(role, header, timestamp)?,
            user_speech,
        })
    }

    // 只沿可展示字段下降；包装层透传上下文，不把普通文本块的标志当成结果状态。
    fn visit(&mut self, part: &Value, kind: ContentKind) {
        if let Some(items) = part.as_array() {
            if items.is_empty() && kind.accepts_output() {
                self.evidence.empty_array = true;
            }
            for item in items {
                self.visit(item, kind);
            }
            return;
        }
        match message_kind(part) {
            None => {}
            Some(MessageKind::Call) => {
                if kind.accepts_call() && self.call_name.is_none() {
                    self.call_name = call_name(part);
                }
            }
            Some(MessageKind::Tool | MessageKind::Result) => self.append_result(part, kind),
            Some(MessageKind::Speaker(speaker)) => {
                if let ContentKind::Prose(_, agent) = kind {
                    self.visit_ordinary(part, ContentKind::Prose(speaker, agent));
                } else if let Some(content) = part.get("content") {
                    // 工具信封中的发言人不能提供输出，只读取明确的嵌套结果。
                    self.visit(content, ContentKind::ResultsOnly);
                }
            }
            Some(MessageKind::Wrapper) => self.visit_ordinary(part, kind),
        }
    }

    fn visit_ordinary(&mut self, part: &Value, kind: ContentKind) {
        if kind.accepts_output()
            && matches!(type_field(part), TypeField::Untyped)
            && (part.get("output").is_some() || part.get("content").is_some())
        {
            let evidence = self.visit_output_fields(part, kind.output_kind());
            self.evidence.empty_array |= evidence.empty_array;
            if evidence.text == OutputText::Empty {
                // 叶子的归属已在 visit_output_fields 中按实际文本块记录；此处只补回空行分隔符。
                self.append_text(&Value::Null, "", ContentKind::Output(None));
            }
        } else if let Some(text) = text_part(part) {
            self.append_text(part, text, kind);
        } else if kind.is_message() || self.opencode_parts {
            // 包装不改变外层展示权限；只有普通发言可回退到 text。
            let content = if matches!(kind, ContentKind::Prose(..)) {
                speech_content(part)
            } else {
                part.get("content")
            };
            if let Some(content) = content {
                self.visit(content, kind);
            }
            // 仅非 Codex 普通发言上下文中的无类型旧块允许由显式工具名兜底调用身份；
            // 具名中性包装（如 type:message）与 ToolMessage 非调用包装不得泄露 toolName。
            if matches!(kind, ContentKind::Prose(_, agent) if agent != AgentSessionAgentId::Codex)
                && matches!(type_field(part), TypeField::Untyped)
                && self.call_name.is_none()
            {
                self.call_name = explicit_tool_name(part);
            }
        }
    }

    fn append_prose(&mut self, role: &str, text: &str) {
        if !text.trim().is_empty() {
            match &self.speakers {
                Speakers::None => self.speakers = Speakers::One(role.to_owned()),
                Speakers::One(first) if first != role => self.speakers = Speakers::Several,
                _ => {}
            }
        }
        if role == "user" {
            self.user_prose.push(text);
        }
        append_bounded_text(&mut self.text, text, &mut self.clipped);
    }

    fn record_tool_text_owner(&mut self, part: &Value, header: &Value) {
        // 普通片段与工具头是同一返回；在合并前补名，不给独立结果或调用补名。
        let owner = match (explicit_tool_name(part), tool_block_name(header)) {
            (Some(part), Some(head)) if part != head => Owner::Mixed,
            (part, head) => Owner::Single(part.or(head)),
        };
        self.result.owner.merge(owner);
    }

    fn append_text(&mut self, part: &Value, text: &str, kind: ContentKind) {
        match kind {
            ContentKind::Prose(role, _) => {
                if self.call_name.is_none() {
                    self.call_name = explicit_tool_name(part);
                }
                return self.append_prose(role, text);
            }
            ContentKind::ToolMessage(header) => {
                self.record_tool_text_owner(part, header);
            }
            ContentKind::Output(header) => {
                if let Some(header) = header
                    && self.output_mode == OutputMode::Retain
                {
                    self.record_tool_text_owner(part, header);
                }
                self.evidence.text = if text.is_empty() && self.evidence.text == OutputText::Missing
                {
                    OutputText::Empty
                } else {
                    OutputText::Body
                };
            }
            ContentKind::ResultsOnly => return,
        }
        if self.output_mode == OutputMode::Retain {
            append_bounded_text(&mut self.output, text, &mut self.clipped);
        }
    }

    fn append_result(&mut self, part: &Value, kind: ContentKind) {
        // 先在本支补全唯一结果，再与兄弟块合并；包装角色本身不是第二个结果。
        let mut siblings = std::mem::take(&mut self.result);
        let before = self.output.len();
        let tool = part["type"] == "tool";
        let (supplied, error) = if tool {
            let state = &part["state"];
            match message_kind(state) {
                Some(MessageKind::Wrapper | MessageKind::Result) => {
                    let error = error_flag(state);
                    let evidence =
                        self.visit_outputs([&state["output"]], ContentKind::Output(None));
                    (evidence.proves_result(error), error)
                }
                Some(MessageKind::Speaker(_)) => {
                    // 普通发言人只能承载独立返回，自身的文字、名称和标志不属于结果。
                    self.visit(&state["output"], ContentKind::ResultsOnly);
                    (false, None)
                }
                _ => (false, None),
            }
        } else {
            (self.visit_result_fields(part), error_flag(part))
        };
        if supplied || self.result.present() {
            let name = tool_block_name(part);
            self.result.finish_wrapper(name.as_deref(), error);
        } else if tool && kind.accepts_call() && self.call_name.is_none() {
            self.call_name = tool_block_name(part);
        }
        siblings.merge(std::mem::take(&mut self.result));
        self.result = siblings;
        // 在最外层混排块记录插入点，涵盖状态中独立返回的输出。
        if matches!(kind, ContentKind::Prose(..)) && self.output.len() > before {
            match self.insertions.last_mut() {
                Some((at, end)) if *at == self.text.len() => *end = self.output.len(),
                _ => self.insertions.push((self.text.len(), self.output.len())),
            }
        }
    }

    fn finish_result_envelope(
        mut self,
        outer: &Value,
        result: &Value,
        timestamp: Option<DateTime<Utc>>,
        event: &Value,
    ) -> Option<AgentSessionMessage> {
        let speaker = matches!(message_kind(result), Some(MessageKind::Speaker(_)));
        let supplied = if speaker {
            self.visit(result, ContentKind::ResultsOnly);
            self.result.present()
        } else {
            self.result.error = self.result.error.max(error_flag(result));
            self.visit_result_fields(result) || self.result.present()
        };
        let clock = if supplied && !speaker {
            self.result.inherit(tool_block_name(result).as_deref());
            result
        } else {
            outer
        };
        let timestamp = timestamp.or_else(|| message_timestamp(event, clock));
        self.result.error = self.result.error.max(error_flag(outer));
        if !supplied && outer["type"] != "tool_result" && self.result.error != Some(true) {
            return None;
        }
        // 只有独立结果信封能以自己的错误证明返回；无证据的内层不能在收尾时补名。
        self.result.inherit(tool_block_name(outer).as_deref());
        self.result.inherit(self.call_name.as_deref());
        self.finish("tool".into(), outer, timestamp)
    }

    // 只判断当前层提供的证据，不借用同条消息中其他结果的正文、名称或错误。
    // 显式结果块有独立身份；仅有工具角色时，全被过滤的数组不等于空数组。
    fn visit_result_fields(&mut self, result: &Value) -> bool {
        let evidence = self.visit_output_fields(result, ContentKind::Output(None));
        result["type"] == "tool_result" || evidence.proves_result(error_flag(result))
    }

    fn visit_output_fields(&mut self, result: &Value, kind: ContentKind) -> OutputEvidence {
        let fields = [
            result.get("output"),
            result.get("content"),
            result.get("text").filter(|text| text.is_string()),
            (result.is_array() || result.is_string()).then_some(result),
        ];
        self.visit_outputs(fields.into_iter().flatten(), kind)
    }

    fn visit_outputs<'a>(
        &mut self,
        fields: impl IntoIterator<Item = &'a Value>,
        kind: ContentKind,
    ) -> OutputEvidence {
        // 正文只选首个非空字段；其余字段中显式结果的布尔错误仍有效。
        let before = self.output.len();
        let was_clipped = self.clipped;
        let outer = std::mem::take(&mut self.evidence);
        let mut evidence = OutputEvidence::default();
        let mut parent = std::mem::take(&mut self.result);
        let mut selected = ResultFacts::default();
        for value in fields {
            if evidence.text == OutputText::Body {
                // 弃选字段完整核实本支归属，但不复制正文，也不消耗已选字段的截断预算。
                let mode = std::mem::replace(&mut self.output_mode, OutputMode::ErrorOnly);
                self.visit(value, ContentKind::Output(None));
                self.output_mode = mode;
                self.evidence = OutputEvidence::default();
                self.result.discard_output();
            } else {
                self.visit(value, kind);
                let field = std::mem::take(&mut self.evidence);
                evidence.empty_array |= field.empty_array;
                evidence.text = evidence.text.max(field.text);
                if field.text == OutputText::Body {
                    selected.discard_output();
                } else {
                    // 整个字段没有输出时，试写的块尾分隔符及其截断标记都不生效。
                    // 真正输出数组中的空行仍属于 Body，保留其分隔符和裁剪状态。
                    self.output.truncate(before);
                    self.clipped = was_clipped;
                }
            }
            selected.merge(std::mem::take(&mut self.result));
        }
        parent.merge(selected);
        self.result = parent;
        self.evidence = if evidence.text == OutputText::Body {
            evidence
        } else {
            outer
        };
        evidence
    }

    fn has_output(&self) -> bool {
        // 单独一个块尾分隔符不是输出；输出自身的空白则必须保留。
        self.output.len() > 1
    }

    fn interleave(&mut self, tool_only: bool) -> Vec<std::ops::Range<usize>> {
        let mut ranges = Vec::new();
        if !self.has_output() {
            if tool_only {
                self.text.clear();
            }
            return ranges;
        }
        if tool_only {
            // 空白正文只占输出剩下的空间；两个缓冲区合并后会移除最后一个分隔符。
            let room = MAX_MESSAGE_BYTES + 1 - self.output.len();
            if self.text.len() > room {
                self.clipped = true;
                self.text
                    .truncate(self.text.floor_char_boundary(room.saturating_sub(1)));
                if room > 0 {
                    self.text.push('\n');
                }
            }
        }
        if self.text.is_empty() {
            self.text = std::mem::take(&mut self.output);
            return ranges;
        }
        let budget = MAX_MESSAGE_BYTES.saturating_sub(self.text.len());
        let limit = self.output.floor_char_boundary(budget);
        self.clipped |= limit < self.output.len() - 1;
        let prose = std::mem::take(&mut self.text);
        let (mut start, mut out) = (0, 0);
        for &(at, end) in &self.insertions {
            let stop = (end - 1).min(limit);
            if out >= stop {
                break;
            }
            let at = at.min(prose.len());
            self.text.push_str(&prose[start..at]);
            let offset = self.text.len();
            self.text.push_str(&self.output[out..stop]);
            ranges.push(offset..self.text.len());
            self.text.push('\n');
            start = at;
            out = end;
        }
        self.text.push_str(&prose[start..]);
        ranges
    }

    fn finish(
        mut self,
        mut role: String,
        header: &Value,
        timestamp: Option<DateTime<Utc>>,
    ) -> Option<AgentSessionMessage> {
        if private_event(header) || !visible_role(&role) {
            return None;
        }
        if is_call(header) {
            return call_message(header, self.call_name, timestamp);
        }
        if tool_role(&role) {
            if header["type"] == "tool_result" {
                self.result.inherit(tool_block_name(header).as_deref());
            }
            role = "tool".into();
        }
        if role == "tool" {
            if header["type"] != "tool" {
                self.result.error = self.result.error.max(error_flag(header));
            }
            if self.result.present() || self.evidence.empty_array || self.result.error == Some(true)
            {
                self.result.inherit(tool_block_name(header).as_deref());
            }
        }
        let has_result = self.result.present() || self.result.error == Some(true);
        let has_speech = !matches!(self.speakers, Speakers::None);
        if role != "tool" && has_result && !has_speech {
            role = "tool".into();
        }
        // 混排时消息角色不代表所有正文的归属；首问只取已经核实的用户片段。
        let ranges = self.interleave(role == "tool");
        let request_title = self.user_prose.title();
        // 每个块都带一个尾部分隔符，合并完成后只移除最后一个。
        self.text.pop();
        // 结果（包括匿名工具正文）绝不从同条调用补名。
        let tool_error = self.result.error;
        let tool_name = if has_result {
            self.result.name()
        } else {
            self.call_name
        };
        let output_ranges = (role != "tool" && has_result).then_some(ranges);
        if !has_speech && tool_name.is_none() && !has_result {
            return None;
        }
        Some(AgentSessionMessage {
            key: String::new(),
            ordinal: 0,
            role,
            timestamp,
            content: self.text,
            tool_name,
            tool_error,
            output_ranges,
            request_title,
            clipped: self.clipped,
        })
    }
}

// 两种存储核对归属后，在已解码的片段上单独核验一次。每个子字段只走一条分支，
// 不依赖正文的选取、裁剪或调用名是否已知，也不把坏块改成能证明返回的空数组。
fn check_opencode_block(part: &mut Value, degraded: &mut bool) {
    match part {
        Value::String(_) => return,
        Value::Array(items) => {
            for item in items {
                check_opencode_block(item, degraded);
            }
            return;
        }
        Value::Object(_) => {}
        _ => {
            *degraded = true;
            return;
        }
    }
    if private_event(part) {
        return;
    }
    if text_block(part) && !part["text"].is_string() {
        // 损坏的文本块整体跳过，不能改读其 content。
        *degraded = true;
        *part = Value::Null;
        return;
    }
    check_opencode_fields(part, degraded);
}

// 只按块自身的格式核验字段，不用外层是否允许展示正文来判断完整度。
fn check_opencode_fields(part: &mut Value, degraded: &mut bool) {
    let kind = type_field(part);
    if matches!(kind, TypeField::Invalid) {
        *degraded = true;
        *part = Value::Null;
        return;
    }
    let class = message_kind(part);
    let legacy = matches!(kind, TypeField::Untyped);
    if legacy || matches!(class, Some(MessageKind::Result)) {
        if legacy {
            let tool = matches!(class, Some(MessageKind::Result | MessageKind::Call));
            check_opencode_legacy(part, tool, degraded);
        }
        check_opencode_text(part, degraded);
        for key in ["content", "output"] {
            if let Some(field) = part.get_mut(key) {
                check_opencode_block(field, degraded);
            }
        }
        return;
    }
    match class {
        Some(MessageKind::Tool) => check_opencode_state(part, degraded),
        Some(MessageKind::Wrapper) if text_block(part) => {}
        Some(MessageKind::Speaker(_) | MessageKind::Wrapper) => {
            if let Some(content) = part.get_mut("content") {
                check_opencode_block(content, degraded);
            } else {
                check_opencode_text(part, degraded);
            }
        }
        _ => {}
    }
}

// 旧格式的身份和字段完整度分开核实，调用名不能替损坏的字段背书。
fn check_opencode_legacy(part: &Value, tool: bool, degraded: &mut bool) {
    let supplied = ["text", "content", "output"]
        .iter()
        .any(|key| part.get(key).is_some());
    *degraded |= !tool && !supplied && explicit_tool_name(part).is_none();
}

// 具名工具只认状态里的输出；调用、步骤和私有状态不授权展开其他字段。
fn check_opencode_state(part: &mut Value, degraded: &mut bool) {
    let Some(state) = part.get_mut("state") else {
        return;
    };
    if state.is_object() && !private_event(state) && matches!(type_field(state), TypeField::Invalid)
    {
        // 损坏的 state 清空后再投影，确保不提供输出或结果错误标志，同时保留外层 type:tool 调用名。
        *degraded = true;
        *state = Value::Null;
        return;
    }
    if matches!(
        message_kind(state),
        Some(MessageKind::Wrapper | MessageKind::Result | MessageKind::Speaker(_))
    ) && let Some(output) = state.get_mut("output").filter(|v| !v.is_null())
    {
        check_opencode_block(output, degraded);
    }
}

fn check_opencode_text(part: &mut Value, degraded: &mut bool) {
    if let Some(text) = part.get_mut("text")
        && !text.is_string()
    {
        // 只有 content 可嵌套；坏的 text 回退不能成为可搜索的请求。
        *degraded = true;
        *text = Value::Null;
    }
}

fn opencode_role(header: &Value, degraded: &mut bool) -> String {
    *degraded |= !header.is_object();
    match string_at(header, &["role"]) {
        Some(role) if role.trim().is_empty() => {
            *degraded = true;
            "unknown".into()
        }
        role => role.unwrap_or_else(|| "unknown".into()),
    }
}

// 只有已读到的坏 JSON 可以局部降级；底层读错必须让本次快照失败并保留重试机会。
fn read_opencode_companion(path: &Path) -> Result<Option<Value>> {
    let file = File::open(path).map_err(CcrError::IoError)?;
    match serde_json::from_reader(BufReader::new(SessionInput(file))) {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.is_io() => Err(CcrError::IoError(error.into())),
        Err(_) => Ok(None),
    }
}

fn read_opencode_message_page(
    source: &AgentSessionSourceRef,
    before: Option<u32>,
    limit: usize,
) -> Result<BoundedProviderPage> {
    let mut window = BoundedMessageWindow::new(source, before, limit);
    if source.kind == AgentSessionSourceKind::SqliteMember {
        read_opencode_sqlite_message_window(
            &source.physical_path,
            source.member_id.as_deref().unwrap_or_default(),
            &mut window,
        )?;
        return Ok(window.finish());
    }

    if !owned::checked(&source.root, &source.physical_path, false)? {
        return Err(owned::invalid());
    }
    let session: Value =
        serde_json::from_reader(File::open(&source.physical_path).map_err(CcrError::IoError)?)
            .map_err(|_| owned::invalid())?;
    owned::verify_owner(&session, "id", &source.physical_path)?;
    owned::bundle(source, |message, parts| {
        let value = read_opencode_companion(message)?.unwrap_or(Value::Null);
        owned::verify_owner(&value, "id", message)?;
        owned::verify_owner(&value, "sessionID", &source.physical_path)?;
        let role = opencode_role(&value, &mut window.degraded);
        let timestamp = json_timestamp(&value["time"]["created"]);
        let mut body = MessageParts::default();
        for part_path in parts {
            let Some(part) = read_opencode_companion(part_path)? else {
                window.degraded = true;
                continue;
            };
            owned::verify_owner(&part, "id", part_path)?;
            owned::verify_owner(&part, "sessionID", &source.physical_path)?;
            owned::verify_owner(&part, "messageID", message)?;
            body.append_opencode_part(&value, part, &mut window.degraded);
        }
        Ok(body
            .finish(role, &value, timestamp)
            .is_none_or(|message| window.push(message)))
    })?;
    Ok(window.finish())
}

fn read_opencode_sqlite_message_window(
    path: &Path,
    member: &str,
    window: &mut BoundedMessageWindow,
) -> Result<()> {
    let conn = open_sqlite_read_only(path)?;
    let message_error = || CcrError::DatabaseError("opencode message query failed".into());
    let part_error = || CcrError::DatabaseError("opencode part query failed".into());
    let mut message_stmt = conn
        .prepare(
            "SELECT id, data, time_created FROM message WHERE session_id = ?1 \
             ORDER BY time_created, id",
        )
        .map_err(|_| message_error())?;
    let mut rows = message_stmt.query([member]).map_err(|_| message_error())?;
    let mut part_stmt = conn
        .prepare(
            "SELECT id, data FROM part WHERE session_id = ?1 AND message_id = ?2 \
             ORDER BY time_created, id",
        )
        .map_err(|_| part_error())?;
    // 区分 SQLite 语句执行/行迭代故障与合法取行后的列值解码失败；前者必须上抛保留旧摘要。
    while let Some(row) = rows.next().map_err(|_| message_error())? {
        if !window.wants_more() {
            break;
        }
        let Ok(message_id) = row.get::<_, String>(0) else {
            window.degraded = true;
            continue;
        };
        // 头损坏时仍按主键验证独立 part；可解码的 BLOB 也须检查归属与私有类型。
        let value = row
            .get_ref(1)
            .map_err(|_| message_error())?
            .as_bytes()
            .ok()
            .and_then(|bytes| serde_json::from_slice(bytes).ok())
            .unwrap_or(Value::Null);
        let created = ClockUnit::Auto.sqlite(row.get_ref(2).map_err(|_| message_error())?);
        owned::verify_id(&value, "sessionID", member)?;
        owned::verify_id(&value, "id", &message_id)?;
        let role = opencode_role(&value, &mut window.degraded);
        let mut body = MessageParts::default();
        let mut part_rows = part_stmt
            .query(params![member, message_id])
            .map_err(|_| part_error())?;
        while let Some(part_row) = part_rows.next().map_err(|_| part_error())? {
            let (Ok(part_id), Ok(part)) =
                (part_row.get::<_, String>(0), part_row.get::<_, String>(1))
            else {
                window.degraded = true;
                continue;
            };
            let part: Value = serde_json::from_str(&part).unwrap_or_else(|_| {
                window.degraded = true;
                Value::Null
            });
            owned::verify_id(&part, "id", &part_id)?;
            owned::verify_id(&part, "sessionID", member)?;
            owned::verify_id(&part, "messageID", &message_id)?;
            body.append_opencode_part(&value, part, &mut window.degraded);
        }
        if let Some(message) = body.finish(role, &value, created)
            && !window.push(message)
        {
            break;
        }
    }
    Ok(())
}

fn read_antigravity_message_page(
    source: &AgentSessionSourceRef,
    before: Option<u32>,
    limit: usize,
    mut overflow: Option<&mut SummaryCounts>,
) -> Result<BoundedProviderPage> {
    let database = source
        .physical_path
        .extension()
        .is_some_and(|ext| ext == "db");
    let id = source
        .physical_path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    let mut failure = None;
    if database {
        let mut window = BoundedMessageWindow::new(source, before, limit);
        let read = visit_message_table(&source.physical_path, |index, message| {
            // 正文预算按源行号计算；后续消息仍参与计数和活动范围。
            if index >= 10_000
                && let Some(counts) = overflow.as_deref_mut()
            {
                counts.record(&message);
                window.had_source_messages = true;
                return true;
            }
            window.push(message)
        });
        match read {
            Ok(degraded) if window.had_source_messages => {
                window.degraded = degraded;
                return Ok(window.finish());
            }
            Ok(true) => {
                failure = Some(CcrError::DatabaseError(
                    "antigravity message decoding failed".into(),
                ))
            }
            Ok(false) => {}
            Err(error) => failure = Some(error),
        }
        if failure.is_some()
            && let Some(counts) = overflow.as_deref_mut()
        {
            *counts = SummaryCounts {
                database_failed: true,
                ..Default::default()
            };
        }
    }
    let trajectory = source.physical_path.with_extension("trajectory.json");
    if owned::checked(&source.root, &trajectory, false)? {
        let file = File::open(trajectory).map_err(CcrError::IoError)?;
        let mut window = BoundedMessageWindow::new(source, before, limit);
        trajectory::read(file, &mut window, overflow.as_deref_mut())?;
        if window.had_source_messages {
            window.degraded = database;
            return Ok(window.finish());
        }
    }

    let mut window = BoundedMessageWindow::new(source, before, limit);
    // 数据库未能提供完整消息，明文回退只能证明看到了哪些片段。
    let history = source.root.join("history.jsonl");
    if owned::checked(&source.root, &history, false)? {
        let file = File::open(&history).map_err(CcrError::IoError)?;
        let mut decoded = false;
        for record in jsonl_records(file) {
            if !window.wants_more() {
                break;
            }
            let Some(value) = record? else {
                window.degraded = true;
                continue;
            };
            decoded = true;
            if string_at(&value, &["conversationId"])
                .or_else(|| string_at(&value, &["conversation_id"]))
                .as_deref()
                != Some(id)
            {
                continue;
            }
            if let Some(message) = normalize_message(&value, AgentSessionAgentId::Antigravity)
                && !window.push(message)
            {
                break;
            }
        }
        // 详情仍可读笔记，但整份历史解码失败时不能据此重建活动摘要。
        if overflow.is_some() && window.degraded && !decoded {
            return Err(CcrError::ConfigError(
                "antigravity history decoding failed".into(),
            ));
        }
    }
    if window.wants_more() {
        let brain = source.root.join("brain").join(id);
        if owned::checked(&source.root, &brain, true)? {
            visit_regular_files_sorted(&brain, 3, &mut |path| {
                if !owned::checked(&source.root, path, false)? {
                    return Err(owned::invalid());
                }
                if !window.wants_more() {
                    return Ok(false);
                }
                if !matches!(
                    path.extension().and_then(|value| value.to_str()),
                    Some("md" | "txt")
                ) {
                    return Ok(true);
                }
                let (content, clipped) = match read_bounded_text_file(path) {
                    Ok(value) => value,
                    Err(_) => {
                        window.degraded = true;
                        return Ok(true);
                    }
                };
                if content.trim().is_empty() {
                    return Ok(true);
                }
                Ok(window.push(AgentSessionMessage {
                    key: String::new(),
                    ordinal: 0,
                    role: "assistant".into(),
                    // 笔记文件时间不是消息时钟。全无消息时间时由摘要统一回退到来源时间。
                    timestamp: None,
                    content,
                    tool_name: None,
                    tool_error: None,
                    output_ranges: None,
                    request_title: None,
                    clipped,
                }))
            })?;
        }
    }
    if !window.had_source_messages
        && let Some(error) = failure
    {
        return Err(error);
    }
    if !window.had_source_messages && window.degraded {
        return Err(CcrError::ConfigError(
            "antigravity plaintext decoding failed".into(),
        ));
    }
    window.degraded |= database;
    Ok(window.finish())
}

fn visit_message_table(
    path: &Path,
    mut visit: impl FnMut(usize, AgentSessionMessage) -> bool,
) -> Result<bool> {
    let conn = open_sqlite_read_only(path)?;
    let mut table = None;
    for name in ["message", "messages", "steps"] {
        if conn
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1",
                [name],
                |_| Ok(()),
            )
            .optional()
            .map_err(|_| CcrError::DatabaseError("antigravity message table lookup failed".into()))?
            .is_some()
        {
            table = Some(name);
            break;
        }
    }
    let table = table.ok_or_else(|| {
        CcrError::DatabaseError("antigravity message table is unavailable".into())
    })?;
    let columns = table_columns(&conn, table)?;
    let (projection, unit) = antigravity::projection(&columns);
    let sql = format!("SELECT {projection} FROM {table} ORDER BY rowid");
    let query_error = |_| CcrError::DatabaseError("antigravity message query failed".into());
    let mut stmt = conn.prepare(&sql).map_err(query_error)?;
    let mut rows = stmt.query([]).map_err(query_error)?;
    let mut degraded = false;
    let mut index = 0;
    while let Some(row) = rows.next().map_err(query_error)? {
        match antigravity::decode(row, unit) {
            Ok(Some(message)) => {
                if !visit(index, message) {
                    break;
                }
            }
            Ok(None) => {}
            Err(_) => degraded = true,
        }
        index += 1;
    }
    Ok(degraded)
}

fn table_columns(conn: &Connection, table: &str) -> Result<Vec<String>> {
    let schema_error =
        |_| CcrError::DatabaseError("antigravity message column lookup failed".into());
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .map_err(schema_error)?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(schema_error)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(schema_error)
}

mod titles;
pub use titles::{archive_title, session_title_line};

fn summary_metadata(
    source: &AgentSessionSourceRef,
    messages: &[AgentSessionMessage],
    records: &[Value],
) -> Result<(Option<String>, Option<String>)> {
    let first_user = || {
        messages
            .iter()
            .find_map(|message| message.request_title.clone())
    };
    match source.agent {
        AgentSessionAgentId::Grok | AgentSessionAgentId::OpenCode
            if source.kind != AgentSessionSourceKind::SqliteMember =>
        {
            let file = File::open(&source.physical_path).map_err(CcrError::IoError)?;
            let value: Value = match serde_json::from_reader(BufReader::new(SessionInput(file))) {
                Ok(value) => value,
                Err(error) if error.is_io() => return Err(CcrError::IoError(error.into())),
                Err(_) => Value::Null,
            };
            if !titles::visible(&value) {
                return Ok((first_user(), None));
            }
            Ok((
                titles::metadata(&value).or_else(first_user),
                nonblank(&value["cwd"]).or_else(|| nonblank(&value["directory"])),
            ))
        }
        AgentSessionAgentId::OpenCode => {
            let conn = open_sqlite_read_only(&source.physical_path)?;
            let member = source.member_id.as_deref().unwrap_or_default();
            let value = conn
                .query_row(
                    "SELECT COALESCE(title,''), COALESCE(directory,'') FROM session WHERE id=?1",
                    [member],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                )
                .or_else(|_| {
                    conn.query_row(
                        "SELECT COALESCE(title,''), '' FROM session WHERE id=?1",
                        [member],
                        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                    )
                })
                .map_err(|_| {
                    CcrError::DatabaseError("opencode session metadata query failed".into())
                })?;
            Ok((
                titles::explicit(&value.0).or_else(first_user),
                (!value.1.trim().is_empty()).then_some(value.1),
            ))
        }
        _ => {
            let (name, cwd) = titles::jsonl(records, source.agent);
            let title = name.or_else(|| {
                if source.agent == AgentSessionAgentId::Codex {
                    records.iter().find_map(titles::codex_request)
                } else {
                    first_user()
                }
            });
            Ok((title, cwd))
        }
    }
}

fn string_at(value: &Value, path: &[&str]) -> Option<String> {
    let mut current = value;
    for segment in path {
        current = current.get(*segment)?;
    }
    current.as_str().map(ToString::to_string)
}

// chrono 可表示扩展年份，但归档及游标的 RFC 3339 只接受四位 UTC 年份。
fn archive_clock(time: &DateTime<Utc>) -> bool {
    (0..=9999).contains(&time.year())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ClockUnit {
    Auto,
    Milliseconds,
}

impl ClockUnit {
    fn sqlite(self, value: rusqlite::types::ValueRef<'_>) -> Option<DateTime<Utc>> {
        use rusqlite::types::ValueRef;
        match value {
            ValueRef::Integer(n) => self.integer(n),
            ValueRef::Real(n) => self.fractional(n),
            ValueRef::Text(text) => std::str::from_utf8(text).ok().and_then(|s| self.text(s)),
            _ => None,
        }
    }

    fn text(self, value: &str) -> Option<DateTime<Utc>> {
        DateTime::parse_from_rfc3339(value)
            .ok()
            .map(|value| value.with_timezone(&Utc))
            .filter(archive_clock)
            .or_else(|| self.integer(value.parse::<i64>().ok()?))
    }

    fn fractional(self, value: f64) -> Option<DateTime<Utc>> {
        if !value.is_finite() {
            return None;
        }
        if value.fract() == 0.0 {
            return self.integer(value as i64);
        }
        let (base, digits) = if self == Self::Milliseconds || value.abs() > 10_000_000_000.0 {
            (DateTime::from_timestamp_millis(value as i64)?, 6)
        } else {
            (DateTime::from_timestamp(value as i64, 0)?, 9)
        };
        // JSON 和 SQLite REAL 已解码为 f64。按最短可往返十进制取小数，避免把
        // 纪元秒 .1 的二进制尾差写成 99_999_905ns。多取一位舍入，进位交给日期运算。
        let decimal = value.to_string();
        let (_, fraction) = decimal.split_once('.')?;
        let tenths = fraction
            .bytes()
            .chain(std::iter::repeat(b'0'))
            .take(digits + 1)
            .fold(0_i64, |n, digit| n * 10 + i64::from(digit - b'0'));
        let nanos = (tenths + 5) / 10;
        let nanos = if value.is_sign_negative() {
            -nanos
        } else {
            nanos
        };
        base.checked_add_signed(chrono::TimeDelta::nanoseconds(nanos))
            .filter(archive_clock)
    }

    fn integer(self, value: i64) -> Option<DateTime<Utc>> {
        if self == Self::Milliseconds || value.unsigned_abs() > 10_000_000_000 {
            Utc.timestamp_millis_opt(value).single()
        } else {
            Utc.timestamp_opt(value, 0).single()
        }
        .filter(archive_clock)
    }
}

fn clip_utf8(value: &str, max_bytes: usize) -> (String, bool) {
    if value.len() <= max_bytes {
        return (value.to_string(), false);
    }
    let mut end = max_bytes;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    (value[..end].to_string(), true)
}

fn append_bounded_text(output: &mut String, value: &str, clipped: &mut bool) {
    // 分隔符放在块尾：首个空块与尚未读到块的状态不同，插入点也不重叠。
    let Some(remaining) = MAX_MESSAGE_BYTES.checked_sub(output.len()) else {
        *clipped = true;
        return;
    };
    let end = value.floor_char_boundary(remaining);
    output.push_str(&value[..end]);
    output.push('\n');
    *clipped |= end < value.len();
}

fn read_bounded_text_file(path: &Path) -> Result<(String, bool)> {
    let file = File::open(path).map_err(CcrError::IoError)?;
    let mut bytes = Vec::with_capacity(MAX_MESSAGE_BYTES.saturating_add(1));
    file.take((MAX_MESSAGE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(CcrError::IoError)?;
    let exceeded = bytes.len() > MAX_MESSAGE_BYTES;
    bytes.truncate(MAX_MESSAGE_BYTES);
    let text = String::from_utf8_lossy(&bytes);
    let (text, utf8_clipped) = clip_utf8(&text, MAX_MESSAGE_BYTES);
    Ok((text, exceeded || utf8_clipped))
}

fn antigravity_companions(source: &AgentSessionSourceRef) -> Result<Vec<PathBuf>> {
    let id = owned::identifier(&source.physical_path)?;
    let mut paths = vec![
        source.physical_path.with_extension("trajectory.json"),
        source.root.join("history.jsonl"),
    ];
    paths.extend(owned::regular_files(
        &source.root,
        &source.root.join("brain").join(id),
        3,
    )?);
    Ok(paths)
}

fn encrypted_antigravity(source: &AgentSessionSourceRef) -> bool {
    source.agent == AgentSessionAgentId::Antigravity
        && source
            .physical_path
            .extension()
            .is_some_and(|ext| ext == "pb")
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn write(path: &Path, content: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    #[test]
    fn definitions_keep_eight_independent_agent_ids() {
        let definitions = AgentSessionProviderRegistry::definitions();
        assert_eq!(definitions.len(), 8);
        assert_eq!(definitions[5].agent, AgentSessionAgentId::Omp);
        assert_eq!(definitions[5].label, "OMP");
    }

    #[test]
    fn isolated_registry_derives_environment_overridable_roots_from_home() {
        let temp = TempDir::new().unwrap();
        let registry = AgentSessionProviderRegistry::new(temp.path().to_path_buf())
            .without_environment_overrides();

        assert_eq!(
            registry.roots(AgentSessionAgentId::Claude),
            vec![("claude-jsonl".into(), temp.path().join(".claude/projects"))]
        );
        assert_eq!(
            registry.roots(AgentSessionAgentId::Codex),
            vec![
                ("codex-live".into(), temp.path().join(".codex/sessions")),
                (
                    "codex-archived".into(),
                    temp.path().join(".codex/archived_sessions")
                ),
            ]
        );
        let opencode_root = temp.path().join(".local/share/opencode");
        assert_eq!(
            registry.roots(AgentSessionAgentId::OpenCode),
            vec![
                ("opencode-storage".into(), opencode_root.clone()),
                ("opencode-sqlite".into(), opencode_root),
            ]
        );
    }

    #[test]
    fn stored_source_validation_rejects_provider_shape_tampering() {
        let temp = TempDir::new().unwrap();
        let root = temp.path().join(".kimi-code/sessions");
        let valid = root.join("project/session/agents/main/wire.jsonl");
        let unrelated = root.join("project/session/agents/main/private.jsonl");
        write(&valid, "{\"type\":\"turn.prompt\",\"input\":\"hello\"}\n");
        write(&unrelated, "{\"role\":\"user\",\"content\":\"private\"}\n");
        let registry = AgentSessionProviderRegistry::new(temp.path().to_path_buf())
            .without_environment_overrides();
        assert!(
            registry
                .restore_source(
                    AgentSessionAgentId::Kimi,
                    "kimi-code",
                    valid,
                    AgentSessionSourceKind::File,
                    None,
                )
                .is_ok()
        );
        assert!(
            registry
                .restore_source(
                    AgentSessionAgentId::Kimi,
                    "kimi-code",
                    unrelated,
                    AgentSessionSourceKind::File,
                    None,
                )
                .is_err()
        );
    }

    #[test]
    fn restores_codex_live_jsonl_under_tempfile_with_windows_path_shapes() {
        let temp = TempDir::new().unwrap();
        let path = temp
            .path()
            .join(".codex")
            .join("sessions")
            .join("2026")
            .join("09")
            .join("02")
            .join("rollout-2026-09-02T00-00-00-demo.jsonl");
        write(
            &path,
            "{\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"hello\"}]}}\n",
        );
        let registry = AgentSessionProviderRegistry::new(temp.path().to_path_buf())
            .without_environment_overrides();
        assert!(
            registry
                .restore_source(
                    AgentSessionAgentId::Codex,
                    "codex-live",
                    path.clone(),
                    AgentSessionSourceKind::File,
                    None,
                )
                .is_ok()
        );

        let canonical = path.canonicalize().unwrap();
        assert!(
            registry
                .restore_source(
                    AgentSessionAgentId::Codex,
                    "codex-live",
                    canonical.clone(),
                    AgentSessionSourceKind::File,
                    None,
                )
                .is_ok(),
            "canonical path {canonical:?} must restore"
        );

        let backslash = PathBuf::from(path.to_string_lossy().replace('/', "\\"));
        #[cfg(unix)]
        assert!(!backslash.exists());
        let restored = registry.restore_source(
            AgentSessionAgentId::Codex,
            "codex-live",
            backslash,
            AgentSessionSourceKind::File,
            None,
        );
        #[cfg(windows)]
        assert!(restored.is_ok());
        #[cfg(unix)]
        assert!(restored.is_err());
    }

    #[cfg(windows)]
    #[test]
    fn windows_verbatim_prefix_does_not_break_root_containment() {
        let root = PathBuf::from(r"C:\Users\lyh\.codex\sessions");
        let nested = PathBuf::from(r"\\?\C:\Users\lyh\.codex\sessions\2026\09\02\rollout.jsonl");
        assert!(path_is_within_root(&root, &nested));
        let escaped = PathBuf::from(r"\\?\C:\Users\lyh\.codex-evil\sessions\rollout.jsonl");
        assert!(!path_is_within_root(&root, &escaped));
        let sibling_prefix = PathBuf::from(r"\\?\C:\Users\lyh\.codex\sessions-extra\rollout.jsonl");
        assert!(!path_is_within_root(&root, &sibling_prefix));
        let traversal =
            PathBuf::from(r"\\?\C:\Users\lyh\.codex\sessions\2026\..\..\Windows\win.ini");
        assert!(!path_is_within_root(&root, &traversal));
    }

    #[test]
    fn parent_dir_components_cannot_bypass_root_containment() {
        let root = PathBuf::from("root-sessions");
        let nested = root.join("2026").join("09").join("rollout.jsonl");
        assert!(path_is_within_root(&root, &nested));
        let escaped = root.join("2026").join("..").join("..").join("evil.jsonl");
        assert!(!path_is_within_root(&root, &escaped));
        assert!(!path_is_within_root(
            &root,
            &PathBuf::from("root-sessions/2026/../evil.jsonl")
        ));
    }

    #[test]
    fn restore_rejects_parent_dir_escape_to_existing_file() {
        let temp = TempDir::new().unwrap();
        let live_dir = temp.path().join(".codex").join("sessions");
        fs::create_dir_all(&live_dir).unwrap();
        let outside = temp.path().join(".codex").join("secret.jsonl");
        write(&outside, "{\"role\":\"user\"}\n");
        let escaped = live_dir.join("..").join("secret.jsonl");
        let registry = AgentSessionProviderRegistry::new(temp.path().to_path_buf())
            .without_environment_overrides();
        assert!(
            registry
                .restore_source(
                    AgentSessionAgentId::Codex,
                    "codex-live",
                    escaped,
                    AgentSessionSourceKind::File,
                    None,
                )
                .is_err()
        );
    }

    #[test]
    fn discovers_and_pages_file_bundle_and_kimi_sources() {
        let temp = TempDir::new().unwrap();
        write(
            &temp.path().join(".claude/projects/demo/session.jsonl"),
            "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"hello\"},\"timestamp\":\"2026-01-01T00:00:00Z\",\"session_id\":\"c1\",\"cwd\":\"/work\"}\n{\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"content\":\"world\"}}\n",
        );
        write(
            &temp.path().join(".codex/sessions/2026/01/session.jsonl"),
            "{\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"codex question\"}]}}\n{\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"codex answer\"}]}}\n",
        );
        write(
            &temp.path().join(".grok/sessions/demo/g1/summary.json"),
            "{\"title\":\"Grok demo\",\"cwd\":\"/work\"}",
        );
        write(
            &temp
                .path()
                .join(".grok/sessions/demo/g1/chat_history.jsonl"),
            "{\"role\":\"user\",\"content\":\"ask\"}\n{\"role\":\"assistant\",\"content\":\"answer\"}\n",
        );
        write(
            &temp
                .path()
                .join(".kimi-code/sessions/wd_demo_deadbeef1234/session_k1/agents/main/wire.jsonl"),
            "{\"type\":\"turn.prompt\",\"input\":[{\"type\":\"text\",\"text\":\"kimi question\"}]}\n{\"type\":\"context.append_loop_event\",\"event\":{\"type\":\"content.part\",\"part\":{\"type\":\"text\",\"text\":\"kimi answer\"}}}\n{\"type\":\"context.append_loop_event\",\"event\":{\"type\":\"tool.call\",\"name\":\"read_file\",\"args\":{\"path\":\"private\"}}}\n",
        );
        let registry = AgentSessionProviderRegistry::new(temp.path().to_path_buf())
            .without_environment_overrides();
        for agent in [
            AgentSessionAgentId::Claude,
            AgentSessionAgentId::Codex,
            AgentSessionAgentId::Grok,
            AgentSessionAgentId::Kimi,
        ] {
            let sources = registry.discover(agent).unwrap();
            assert_eq!(sources.len(), 1, "{agent:?}");
            let summary = registry.parse_summary(&sources[0]).unwrap();
            assert_eq!(summary.agent, agent);
            assert!(summary.message_count >= 2);
            let page = registry.read_message_page(&sources[0], None, 1).unwrap();
            assert_eq!(page.messages.len(), 1);
            assert!(page.has_older);
        }
        let kimi_source = registry
            .discover(AgentSessionAgentId::Kimi)
            .unwrap()
            .remove(0);
        assert_eq!(
            registry.parse_summary(&kimi_source).unwrap().tool_use_count,
            1
        );
    }

    #[test]
    fn pi_and_omp_share_format_but_keep_identity() {
        let temp = TempDir::new().unwrap();
        let transcript = "{\"type\":\"session\",\"id\":\"s1\",\"cwd\":\"/work\"}\n{\"type\":\"message\",\"message\":{\"role\":\"user\",\"content\":\"hello\"}}\n";
        write(
            &temp.path().join(".pi/agent/sessions/p/s1.jsonl"),
            transcript,
        );
        write(
            &temp.path().join(".omp/agent/sessions/p/s1.jsonl"),
            transcript,
        );
        let registry = AgentSessionProviderRegistry::new(temp.path().to_path_buf())
            .without_environment_overrides();
        let pi = registry
            .parse_summary(&registry.discover(AgentSessionAgentId::Pi).unwrap()[0])
            .unwrap();
        let omp = registry
            .parse_summary(&registry.discover(AgentSessionAgentId::Omp).unwrap()[0])
            .unwrap();
        assert_eq!(pi.agent, AgentSessionAgentId::Pi);
        assert_eq!(omp.agent, AgentSessionAgentId::Omp);
    }

    #[test]
    fn opencode_sqlite_members_are_independent_and_read_only() {
        let temp = TempDir::new().unwrap();
        let root = temp.path().join(".local/share/opencode");
        fs::create_dir_all(&root).unwrap();
        let db = root.join("opencode.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch("CREATE TABLE session(id TEXT PRIMARY KEY, title TEXT, directory TEXT, time_created INTEGER, time_updated INTEGER); CREATE TABLE message(id TEXT PRIMARY KEY, session_id TEXT, data TEXT, time_created INTEGER); CREATE TABLE part(id TEXT PRIMARY KEY, session_id TEXT, message_id TEXT, data TEXT, time_created INTEGER);").unwrap();
        for id in ["s1", "s2"] {
            conn.execute(
                "INSERT INTO session VALUES(?1, ?2, '/work', 1000, 2000)",
                params![id, format!("Session {id}")],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO message VALUES(?1, ?2, '{\"role\":\"user\"}', 1000)",
                params![format!("m-{id}"), id],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO part VALUES(?1, ?2, ?3, '{\"text\":\"hello\"}', 1000)",
                params![format!("p-{id}"), id, format!("m-{id}")],
            )
            .unwrap();
        }
        drop(conn);
        let registry = AgentSessionProviderRegistry::new(temp.path().to_path_buf())
            .without_environment_overrides();
        let sources = registry.discover(AgentSessionAgentId::OpenCode).unwrap();
        assert_eq!(sources.len(), 2);
        assert_ne!(sources[0].member_id, sources[1].member_id);
        assert_eq!(
            registry.parse_summary(&sources[0]).unwrap().message_count,
            1
        );
    }

    #[test]
    fn opencode_storage_bundle_reads_session_message_and_part_files() {
        let temp = TempDir::new().unwrap();
        let root = temp.path().join(".local/share/opencode/storage");
        write(
            &root.join("session/project/s1.json"),
            "{\"id\":\"s1\",\"title\":\"Storage session\",\"directory\":\"/work\"}",
        );
        write(
            &root.join("message/s1/m1.json"),
            "{\"id\":\"m1\",\"role\":\"user\",\"time\":{\"created\":1000}}",
        );
        write(
            &root.join("part/m1/p1.json"),
            "{\"id\":\"p1\",\"text\":\"hello from storage\"}",
        );
        let registry = AgentSessionProviderRegistry::new(temp.path().to_path_buf())
            .without_environment_overrides();
        let source = registry
            .discover(AgentSessionAgentId::OpenCode)
            .unwrap()
            .remove(0);
        assert_eq!(source.variant, "opencode-storage");
        let summary = registry.parse_summary(&source).unwrap();
        assert_eq!(summary.title.as_deref(), Some("Storage session"));
        assert_eq!(summary.message_count, 1);
        let page = registry.read_message_page(&source, None, 1).unwrap();
        assert_eq!(page.messages[0].content, "hello from storage");
    }

    #[test]
    fn unchanged_opencode_container_gate_skips_member_enumeration() {
        let temp = TempDir::new().unwrap();
        let db = temp.path().join(".local/share/opencode/opencode.db");
        write(&db, "not a sqlite database");
        let registry = AgentSessionProviderRegistry::new(temp.path().to_path_buf())
            .without_environment_overrides();
        assert!(registry.discover(AgentSessionAgentId::OpenCode).is_err());

        let container = registry
            .shared_sqlite_containers(AgentSessionAgentId::OpenCode)
            .remove(0);
        let skipped = HashSet::from([container.physical_path]);
        assert!(
            registry
                .discover_for_refresh(AgentSessionAgentId::OpenCode, &skipped)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn antigravity_encrypted_source_reports_locked_or_partial_without_key() {
        let temp = TempDir::new().unwrap();
        let pb = temp
            .path()
            .join(".gemini/antigravity-cli/conversations/a1.pb");
        write(&pb, "encrypted");
        let registry = AgentSessionProviderRegistry::new(temp.path().to_path_buf())
            .without_environment_overrides();
        let source = registry
            .discover(AgentSessionAgentId::Antigravity)
            .unwrap()
            .remove(0);
        let page = registry
            .read_message_page(&source, None, DEFAULT_MESSAGE_LIMIT)
            .unwrap();
        assert_eq!(page.fidelity, AgentSessionFidelity::Locked);
        write(
            &temp.path().join(".gemini/antigravity-cli/brain/a1/plan.md"),
            "fallback plan",
        );
        let page = registry
            .read_message_page(&source, None, DEFAULT_MESSAGE_LIMIT)
            .unwrap();
        assert_eq!(page.fidelity, AgentSessionFidelity::Partial);
    }

    #[test]
    fn antigravity_sqlite_source_reads_plaintext_messages() {
        let temp = TempDir::new().unwrap();
        let root = temp.path().join(".gemini/antigravity/conversations");
        fs::create_dir_all(&root).unwrap();
        let db = root.join("a1.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch("CREATE TABLE messages(role TEXT, content TEXT); INSERT INTO messages VALUES('user', 'question'); INSERT INTO messages VALUES('assistant', 'answer');").unwrap();
        drop(conn);
        let registry = AgentSessionProviderRegistry::new(temp.path().to_path_buf())
            .without_environment_overrides();
        let source = registry
            .discover(AgentSessionAgentId::Antigravity)
            .unwrap()
            .remove(0);
        let summary = registry.parse_summary(&source).unwrap();
        assert_eq!(summary.message_count, 2);
        assert_eq!(summary.fidelity, AgentSessionFidelity::Full);
        let status = registry
            .provider_statuses()
            .into_iter()
            .find(|status| status.agent == AgentSessionAgentId::Antigravity)
            .unwrap();
        assert_eq!(status.fidelity, Some(AgentSessionFidelity::Full));
    }

    #[test]
    fn summary_counts_all_messages_beyond_detail_page_limit() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join(".pi/agent/sessions/project/large.jsonl");
        let mut transcript = String::new();
        for index in 0..250 {
            transcript.push_str(&format!("{{\"type\":\"message\",\"message\":{{\"role\":\"user\",\"content\":\"message {index}\"}}}}\n"));
        }
        write(&path, &transcript);
        let registry = AgentSessionProviderRegistry::new(temp.path().to_path_buf())
            .without_environment_overrides();
        let source = registry
            .discover(AgentSessionAgentId::Pi)
            .unwrap()
            .remove(0);
        let summary = registry.parse_summary(&source).unwrap();
        let page = registry
            .read_message_page(&source, None, MAX_MESSAGE_LIMIT)
            .unwrap();
        assert_eq!(summary.message_count, 250);
        assert_eq!(page.messages.len(), MAX_MESSAGE_LIMIT);
        assert!(page.has_older);
        assert_eq!(
            page.messages.first().map(|message| message.ordinal),
            Some(50)
        );
        assert_eq!(page.next_before, Some(50));
        let older = registry
            .read_message_page(&source, page.next_before, MAX_MESSAGE_LIMIT)
            .unwrap();
        assert_eq!(older.messages.len(), 50);
        assert_eq!(
            older.messages.first().map(|message| message.ordinal),
            Some(0)
        );
        assert!(!older.has_older);
        assert!(
            page.messages
                .iter()
                .all(|message| older.messages.iter().all(|item| item.key != message.key))
        );
    }

    #[test]
    fn opencode_sqlite_detail_uses_bounded_stable_pages_for_long_sessions() {
        let temp = TempDir::new().unwrap();
        let root = temp.path().join(".local/share/opencode");
        fs::create_dir_all(&root).unwrap();
        let db = root.join("opencode.db");
        let mut conn = Connection::open(&db).unwrap();
        conn.execute_batch("CREATE TABLE session(id TEXT PRIMARY KEY, title TEXT, directory TEXT, time_created INTEGER, time_updated INTEGER); CREATE TABLE message(id TEXT PRIMARY KEY, session_id TEXT, data TEXT, time_created INTEGER); CREATE TABLE part(id TEXT PRIMARY KEY, session_id TEXT, message_id TEXT, data TEXT, time_created INTEGER);").unwrap();
        let tx = conn.transaction().unwrap();
        tx.execute(
            "INSERT INTO session VALUES('long', 'Long session', '/work', 0, 449)",
            [],
        )
        .unwrap();
        for index in 0..450 {
            let message_id = format!("m-{index:04}");
            tx.execute(
                "INSERT INTO message VALUES(?1, 'long', '{\"role\":\"assistant\"}', ?2)",
                params![message_id, index],
            )
            .unwrap();
            let content = if index == 449 {
                "x".repeat(MAX_MESSAGE_BYTES + 100)
            } else {
                format!("message {index}")
            };
            tx.execute(
                "INSERT INTO part VALUES(?1, 'long', ?2, ?3, ?4)",
                params![
                    format!("p-{index:04}"),
                    message_id,
                    serde_json::json!({ "text": content }).to_string(),
                    index
                ],
            )
            .unwrap();
        }
        tx.commit().unwrap();
        drop(conn);

        let registry = AgentSessionProviderRegistry::new(temp.path().to_path_buf())
            .without_environment_overrides();
        let source = registry
            .discover(AgentSessionAgentId::OpenCode)
            .unwrap()
            .remove(0);
        let latest = registry
            .read_message_page(&source, None, MAX_MESSAGE_LIMIT)
            .unwrap();
        assert_eq!(latest.messages.len(), MAX_MESSAGE_LIMIT);
        assert_eq!(latest.messages.first().unwrap().ordinal, 250);
        assert_eq!(latest.messages.last().unwrap().ordinal, 449);
        assert_eq!(latest.next_before, Some(250));
        assert!(latest.messages.last().unwrap().clipped);
        assert_eq!(
            latest.messages.last().unwrap().content.len(),
            MAX_MESSAGE_BYTES
        );

        let older = registry
            .read_message_page(&source, latest.next_before, MAX_MESSAGE_LIMIT)
            .unwrap();
        assert_eq!(older.messages.first().unwrap().ordinal, 50);
        assert_eq!(older.messages.last().unwrap().ordinal, 249);
        assert_eq!(older.next_before, Some(50));
        assert!(
            latest
                .messages
                .iter()
                .all(|message| older.messages.iter().all(|item| item.key != message.key))
        );
    }

    #[test]
    fn antigravity_sqlite_detail_uses_bounded_stable_pages_for_long_sessions() {
        let temp = TempDir::new().unwrap();
        let root = temp.path().join(".gemini/antigravity/conversations");
        fs::create_dir_all(&root).unwrap();
        let db = root.join("long.db");
        let mut conn = Connection::open(&db).unwrap();
        conn.execute_batch("CREATE TABLE messages(role TEXT, content TEXT);")
            .unwrap();
        let tx = conn.transaction().unwrap();
        for index in 0..450 {
            let content = if index == 449 {
                "测".repeat(MAX_MESSAGE_BYTES)
            } else {
                format!("message {index}")
            };
            tx.execute("INSERT INTO messages VALUES('assistant', ?1)", [content])
                .unwrap();
        }
        tx.commit().unwrap();
        drop(conn);

        let registry = AgentSessionProviderRegistry::new(temp.path().to_path_buf())
            .without_environment_overrides();
        let source = registry
            .discover(AgentSessionAgentId::Antigravity)
            .unwrap()
            .remove(0);
        let latest = registry
            .read_message_page(&source, None, MAX_MESSAGE_LIMIT)
            .unwrap();
        assert_eq!(latest.messages.len(), MAX_MESSAGE_LIMIT);
        assert_eq!(latest.messages.first().unwrap().ordinal, 250);
        assert_eq!(latest.messages.last().unwrap().ordinal, 449);
        assert_eq!(latest.next_before, Some(250));
        assert!(latest.messages.last().unwrap().clipped);
        assert!(latest.messages.last().unwrap().content.len() <= MAX_MESSAGE_BYTES);

        let older = registry
            .read_message_page(&source, latest.next_before, MAX_MESSAGE_LIMIT)
            .unwrap();
        assert_eq!(older.messages.first().unwrap().ordinal, 50);
        assert_eq!(older.messages.last().unwrap().ordinal, 249);
        assert_eq!(older.next_before, Some(50));
        assert!(
            latest
                .messages
                .iter()
                .all(|message| older.messages.iter().all(|item| item.key != message.key))
        );
    }

    #[test]
    fn message_clipping_preserves_utf8_boundary() {
        let value = "测".repeat(MAX_MESSAGE_BYTES);
        let (clipped, was_clipped) = clip_utf8(&value, MAX_MESSAGE_BYTES);
        assert!(was_clipped);
        assert!(clipped.is_char_boundary(clipped.len()));
    }

    #[test]
    fn malformed_jsonl_is_partial_and_tool_blocks_are_structured() {
        let temp = TempDir::new().unwrap();
        write(
            &temp.path().join(".claude/projects/demo/session.jsonl"),
            "{\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"tool_use\",\"name\":\"Read\",\"input\":{\"path\":\"secret\"}}]}}\n{truncated\n",
        );
        let registry = AgentSessionProviderRegistry::new(temp.path().to_path_buf())
            .without_environment_overrides();
        let source = registry
            .discover(AgentSessionAgentId::Claude)
            .unwrap()
            .remove(0);
        let summary = registry.parse_summary(&source).unwrap();
        let page = registry
            .read_message_page(&source, None, DEFAULT_MESSAGE_LIMIT)
            .unwrap();
        assert_eq!(summary.tool_use_count, 1);
        assert_eq!(summary.fidelity, AgentSessionFidelity::Partial);
        assert_eq!(page.messages[0].tool_name.as_deref(), Some("Read"));
        assert!(!page.messages[0].content.contains("secret"));
    }
}
