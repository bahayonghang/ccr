//! Shared incremental archive refresh; provider parsing and persistence retain domain ownership.
use ccr_db::database::{
    DbPool,
    repositories::usage_repo::{
        self, AgentSessionArchiveSource, AgentSessionSourceState, SessionSummaryVersion,
        UsageSessionArchiveEntry, UsageSourceState,
    },
};
use ccr_store::sessions::{
    AgentSessionAgentId, AgentSessionFidelity, AgentSessionProviderRegistry,
    AgentSessionSourceKind, AgentSessionSourceRef,
    providers::{archive_title, scan_covers_source, session_title_line},
};
use chrono::{DateTime, Utc};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::PathBuf,
    time::UNIX_EPOCH,
};

// 持有读快照中的完整版本和可空旧值。只有原件未变且摘要仍可复用时才单独写标题。
#[derive(PartialEq)]
struct LegacyTitle {
    stored: String,
    previous: Option<String>,
}

impl LegacyTitle {
    fn collect(archives: &[(AgentSessionArchiveSource, Option<String>)]) -> HashMap<String, Self> {
        let mut titles = HashMap::new();
        for (row, previous) in archives {
            if row.source_state != UsageSourceState::Live
                || previous.as_deref().and_then(session_title_line).is_some()
            {
                continue;
            }
            if let Some(stored) = &row.source_stat_hash {
                titles.insert(
                    row.archive_id.clone(),
                    Self {
                        stored: stored.clone(),
                        previous: previous.clone(),
                    },
                );
            }
        }
        titles
    }

    fn upgrade(
        &self,
        tx: &rusqlite::Transaction<'_>,
        id: &str,
        title: &str,
    ) -> Result<usize, String> {
        usage_repo::upgrade_agent_session_title(
            tx,
            id,
            &self.stored,
            self.previous.as_deref(),
            title,
        )
        .map_err(|_| "agent_session_title_upgrade_failed".to_string())
    }
}

#[derive(Debug, Clone, Default)]
pub struct RefreshCounters {
    pub discovered: u64,
    pub unchanged: u64,
    pub fingerprinted: u64,
    pub parsed: u64,
    pub upserted: u64,
    pub partial: u64,
    pub locked: u64,
    pub errors: u64,
}
/// Safe failure stage without any source path, provider error or transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RefreshIssue {
    Discovery,
    Fingerprint,
    Parse,
}

#[derive(Debug, Clone)]
pub struct ProviderRefresh {
    pub agent: AgentSessionAgentId,
    pub counters: RefreshCounters,
    /// Distinct stages affected in this provider's scan.
    pub issues: Vec<RefreshIssue>,
    // 仅部分失败的 Codex 扫描需要正向确认；不携带原路径或标题。
    verified_codex: HashSet<String>,
}

impl RefreshReport {
    /// A partial Codex scan can vouch only for individually successful live rollouts.
    pub fn codex_verified(&self, id: &str) -> bool {
        self.providers
            .iter()
            .find(|p| p.agent == AgentSessionAgentId::Codex)
            .is_some_and(|p| p.counters.errors == 0 || p.verified_codex.contains(id))
    }
}
#[derive(Debug, Clone)]
pub struct RefreshReport {
    pub total: RefreshCounters,
    pub providers: Vec<ProviderRefresh>,
    /// Live identities marked missing in this transaction, not counted as upserts.
    pub missing: usize,
    /// Title-only updates that matched the stored version and previous title.
    pub titles_updated: usize,
    /// Finish time saved with a complete local index. `None` after any source error,
    /// and always for private SSH snapshots.
    pub completed_at: Option<DateTime<Utc>>,
}

// 工具返回可能是最后一条活动。Kimi 和 Antigravity 的回退路径也会归一化 JSON，
// OpenCode 则独立读取。统计是否可证实不影响解析版本，部分记录也只补算一次。
fn required_revisions(agent: AgentSessionAgentId) -> &'static [SessionSummaryVersion] {
    match agent {
        AgentSessionAgentId::OpenCode => &[SessionSummaryVersion::TRANSCRIPT],
        AgentSessionAgentId::Codex
        | AgentSessionAgentId::Claude
        | AgentSessionAgentId::Pi
        | AgentSessionAgentId::Omp
        | AgentSessionAgentId::Grok
        | AgentSessionAgentId::Kimi
        | AgentSessionAgentId::Antigravity => &[
            SessionSummaryVersion::ACTIVITY_V2,
            SessionSummaryVersion::TOOL_RESULTS_V1,
            SessionSummaryVersion::TRANSCRIPT,
        ],
    }
}

fn reusable_summary(row: &AgentSessionArchiveSource) -> bool {
    let hash = row.source_stat_hash.as_deref().unwrap_or_default();
    row.source_state == UsageSourceState::Live
        && AgentSessionAgentId::parse(&row.platform).is_none_or(|agent| {
            required_revisions(agent)
                .iter()
                .all(|revision| revision.is_present(hash))
        })
}

// 成员身份和容器状态的第三项语义不同，不能混用。
#[derive(Clone, PartialEq, Eq, Hash)]
struct MemberKey(String, String, String);

impl From<&AgentSessionSourceRef> for MemberKey {
    fn from(source: &AgentSessionSourceRef) -> Self {
        Self(
            source.agent.as_str().into(),
            source.physical_path.to_string_lossy().into_owned(),
            source.member_id.clone().unwrap_or_default(),
        )
    }
}

#[derive(PartialEq, Eq, Hash)]
struct ContainerKey(String, String, String);

impl From<&AgentSessionSourceRef> for ContainerKey {
    fn from(source: &AgentSessionSourceRef) -> Self {
        Self(
            source.agent.as_str().into(),
            source.physical_path.to_string_lossy().into_owned(),
            source.kind.as_str().into(),
        )
    }
}

// 把成功枚举的成员集合绑定到同一主库和 WAL 版本。空表沿用原来的独立指纹域。
fn sqlite_listing_fingerprint<'a>(hash: &str, ids: impl IntoIterator<Item = &'a str>) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write;
    let mut ids = ids.into_iter().collect::<Vec<_>>();
    ids.sort_unstable();
    let mut digest = Sha256::new();
    if ids.is_empty() {
        digest.update(b"empty-sqlite:");
    } else {
        digest.update(b"members-sqlite:");
    }
    digest.update(hash);
    for id in ids {
        // 合法成员 ID 不含 NUL。
        digest.update([0]);
        digest.update(id);
    }
    let mut out = String::with_capacity(64);
    for byte in digest.finalize() {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[derive(Default)]
struct Coverage {
    roots: HashMap<(String, String), PathBuf>,
    seen: HashSet<MemberKey>,
    gaps: HashSet<PathBuf>,
}

impl Coverage {
    fn reconcile(
        &self,
        tx: &rusqlite::Transaction<'_>,
        archives: &HashMap<MemberKey, AgentSessionArchiveSource>,
    ) -> Result<usize, String> {
        let mut changed = 0;
        for (identity, row) in archives {
            if row.source_state != UsageSourceState::Live || self.seen.contains(identity) {
                continue;
            }
            // 只能清算读快照里、本轮已成功枚举的根；共享库中的其它环境不参与。
            let Some(root) = self
                .roots
                .get(&(row.platform.clone(), row.source_variant.clone()))
            else {
                continue;
            };
            let (Some(agent), Some(kind)) = (
                AgentSessionAgentId::parse(&row.platform),
                AgentSessionSourceKind::parse(&row.source_kind),
            ) else {
                continue;
            };
            if std::path::Path::new(&row.file_path)
                .ancestors()
                .any(|path| self.gaps.contains(path))
            {
                continue;
            }
            if !scan_covers_source(&AgentSessionSourceRef {
                agent,
                kind,
                root: root.clone(),
                variant: row.source_variant.clone(),
                physical_path: row.file_path.clone().into(),
                member_id: (!row.source_member_id.is_empty()).then(|| row.source_member_id.clone()),
                project_hint: None,
            }) {
                continue;
            }
            changed += usage_repo::mark_scanned_session_missing(tx, row)
                .map_err(|_| "agent_session_reconcile_failed".to_owned())?;
        }
        Ok(changed)
    }
}

#[derive(PartialEq)]
struct Baseline {
    summaries: usage_repo::SessionSummaryBaseline,
    state_map: HashMap<ContainerKey, AgentSessionSourceState>,
    archive_map: HashMap<MemberKey, AgentSessionArchiveSource>,
    titles: HashMap<String, Option<String>>,
    legacy_titles: HashMap<String, LegacyTitle>,
}

impl Baseline {
    fn current(&self, row: &AgentSessionArchiveSource) -> bool {
        reusable_summary(row) && !self.legacy_titles.contains_key(&row.archive_id)
    }

    fn read(conn: &rusqlite::Connection) -> Result<Self, String> {
        let source_states = usage_repo::get_agent_session_source_states(conn)
            .map_err(|_| "agent_session_state_lookup_failed".to_owned())?;
        let snapshot = usage_repo::get_agent_session_refresh_snapshot(conn)
            .map_err(|_| "agent_session_archive_lookup_failed".to_owned())?;
        let archives = snapshot.rows;
        let legacy_titles = LegacyTitle::collect(&archives);
        let state_map = source_states
            .into_iter()
            .map(|state| {
                (
                    ContainerKey(
                        state.platform.clone(),
                        state.source_path.clone(),
                        state.source_kind.clone(),
                    ),
                    state,
                )
            })
            .collect();
        let mut titles = HashMap::new();
        let archive_map = archives
            .into_iter()
            .map(|(row, title)| {
                titles.insert(row.archive_id.clone(), title);
                (
                    MemberKey(
                        row.platform.clone(),
                        row.file_path.clone(),
                        row.source_member_id.clone(),
                    ),
                    row,
                )
            })
            .collect();
        Ok(Self {
            summaries: snapshot.summaries,
            state_map,
            archive_map,
            titles,
            legacy_titles,
        })
    }
}

fn data_version(conn: &rusqlite::Connection) -> Result<i64, String> {
    conn.query_row("PRAGMA main.data_version", [], |row| row.get(0))
        .map_err(|_| "agent_session_version_failed".to_owned())
}

pub fn refresh_archive_with_registry(
    pool: &DbPool,
    registry: &AgentSessionProviderRegistry,
) -> Result<RefreshReport, String> {
    refresh_in_scope(pool, registry, None)
}

pub(super) struct SnapshotScope<'a> {
    pub root: &'a std::path::Path,
    pub namespace: String,
}

impl SnapshotScope<'_> {
    fn archive_id(&self, source: &AgentSessionSourceRef) -> Result<String, String> {
        let relative = source
            .physical_path
            .strip_prefix(self.root)
            .ok()
            .and_then(|path| path.to_str())
            .ok_or("agent_session_invalid_snapshot")?;
        Ok(usage_repo::agent_session_archive_id(
            &format!("snapshot:{}:{}", source.agent.as_str(), self.namespace),
            &relative.replace('\\', "/"),
            source.member_id.as_deref().unwrap_or_default(),
        ))
    }
}

pub(super) fn refresh_in_scope(
    pool: &DbPool,
    registry: &AgentSessionProviderRegistry,
    scope: Option<SnapshotScope<'_>>,
) -> Result<RefreshReport, String> {
    let mut conn = pool
        .get()
        .map_err(|_| "agent_session_db_unavailable".to_owned())?;
    // 比较同一连接的版本；读提供方时不占用 SQLite 事务，避免与其它写入互等。
    let version = data_version(&conn)?;
    let baseline = Baseline::read(&conn)?;
    // 原字节恢复和旧摘要都不能只凭容器指纹跳过。
    let stale_containers = baseline
        .archive_map
        .values()
        // 标题修复只撤销跳过资格，不过滤并发校验所需的原始状态。
        .filter(|row| !baseline.current(row))
        .map(|row| (row.platform.clone(), row.file_path.clone()))
        .collect::<HashSet<_>>();
    let mut report = RefreshReport {
        total: RefreshCounters::default(),
        providers: Vec::new(),
        missing: 0,
        titles_updated: 0,
        completed_at: None,
    };
    let mut scan = Scan {
        baseline: &baseline,
        scope,
        stale_containers,
        entries: Vec::new(),
        titles: Vec::new(),
        states: Vec::new(),
        coverage: Coverage::default(),
        sqlite_versions: HashMap::new(),
    };
    for agent in AgentSessionAgentId::ALL {
        let provider = scan.provider(agent, registry)?;
        accumulate(&mut report.total, &provider.counters);
        report.providers.push(provider);
    }

    #[cfg(test)]
    super::tests::scan_race::before_commit();
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| "agent_session_transaction_failed".to_owned())?;
    // 只有库发生并发提交时才复核归档；无关写入不应中止扫描。
    if version != data_version(&tx)? && baseline != Baseline::read(&tx)? {
        return Err("agent_session_stale_scan".into());
    }
    // 远程快照是私有临时库，不保存本机的完整索引时间。
    let local = scan.scope.is_none();
    if local {
        // 必须先于来源状态写入：首次运行要固定旧归档当时的推断值。
        usage_repo::ensure_session_index_record(&tx)
            .map_err(|_| "agent_session_index_record_failed".to_owned())?;
    }
    for (id, legacy, title) in scan.titles {
        report.titles_updated += legacy.upgrade(&tx, id, &title)?;
    }
    for entry in &scan.entries {
        usage_repo::upsert_session_archive_entry(&tx, entry)
            .map_err(|_| "agent_session_upsert_failed".to_owned())?;
    }
    for state in &scan.states {
        usage_repo::upsert_agent_session_source_state(&tx, state)
            .map_err(|_| "agent_session_state_upsert_failed".to_owned())?;
    }
    report.missing = scan.coverage.reconcile(&tx, &baseline.archive_map)?;
    if local && report.total.errors == 0 {
        let completed = Utc::now();
        usage_repo::save_session_index_completion(&tx, completed)
            .map_err(|_| "agent_session_index_record_failed".to_owned())?;
        report.completed_at = Some(completed);
    }
    tx.commit()
        .map_err(|_| "agent_session_transaction_failed".to_owned())?;
    Ok(report)
}

// 发现和解析只依赖初始快照；全部写入等到重新验证基线后再发布。
struct Scan<'a> {
    baseline: &'a Baseline,
    scope: Option<SnapshotScope<'a>>,
    stale_containers: HashSet<(String, String)>,
    coverage: Coverage,
    sqlite_versions: HashMap<PathBuf, String>,
    entries: Vec<UsageSessionArchiveEntry>,
    titles: Vec<(&'a str, &'a LegacyTitle, String)>,
    states: Vec<AgentSessionSourceState>,
}

impl Scan<'_> {
    fn cached_sqlite_members(
        &self,
        container: &AgentSessionSourceRef,
        hash: &str,
    ) -> Option<Vec<MemberKey>> {
        let key = ContainerKey::from(container);
        let state = self.baseline.state_map.get(&key)?;
        if state.last_error_code.is_some() || state.last_success_at.is_none() {
            return None;
        }
        let mut live = self.baseline.archive_map.iter().filter(|(_, row)| {
            row.platform == key.0
                && row.file_path == key.1
                && row.source_state == UsageSourceState::Live
        });
        if state.source_stat_hash == sqlite_listing_fingerprint(hash, []) {
            return live.next().is_none().then(Vec::new);
        }
        let mut members = Vec::new();
        for (id, row) in live {
            if row.source_variant == container.variant
                && row.source_kind == key.2
                && scan_covers_source(&AgentSessionSourceRef {
                    member_id: Some(row.source_member_id.clone()),
                    ..container.clone()
                })
            {
                if !self.baseline.current(row) {
                    return None;
                }
                members.push(id.clone());
            }
        }
        if members.is_empty() {
            return None;
        }
        // 旧指纹只能沿用全员现存的快路径。否则必须有本版本完整枚举的正向证据。
        let verified = if state.source_stat_hash == hash {
            !self.stale_containers.contains(&(key.0, key.1))
        } else {
            state.source_stat_hash
                == sqlite_listing_fingerprint(hash, members.iter().map(|id| id.2.as_str()))
        };
        verified.then_some(members)
    }

    fn discover(
        &mut self,
        agent: AgentSessionAgentId,
        registry: &AgentSessionProviderRegistry,
        counters: &mut RefreshCounters,
        issues: &mut BTreeSet<RefreshIssue>,
    ) -> Vec<AgentSessionSourceRef> {
        let mut skipped_containers = HashSet::<PathBuf>::new();
        let mut skipped_members = Vec::new();
        for container in registry.shared_sqlite_containers(agent) {
            let Ok(container_hash) = registry.container_fingerprint(&container) else {
                continue;
            };
            if let Some(members) = self.cached_sqlite_members(&container, &container_hash) {
                skipped_members.extend(members);
                skipped_containers.insert(container.physical_path.clone());
            }
            self.sqlite_versions
                .insert(container.physical_path, container_hash);
        }
        let mut sources = Vec::new();
        for (variant, root, result, gaps) in
            registry.scan_roots_with_gaps(agent, &skipped_containers)
        {
            if !gaps.is_empty() {
                counters.errors += 1;
                issues.insert(RefreshIssue::Discovery);
                // 旧版可能以替换字符存过这个路径。仅用旧拼写保护历史，不据此认领来源。
                self.coverage.gaps.extend(
                    gaps.into_iter()
                        .map(|path| PathBuf::from(path.to_string_lossy().as_ref())),
                );
            }
            #[cfg(test)]
            if variant == "opencode-sqlite" {
                super::tests::scan_race::after_listing();
            }
            // 成员表（包括空表）和跳过决定必须属于枚举前的版本，不能给旧表盖上新 WAL 的指纹。
            if variant == "opencode-sqlite" && result.is_ok() {
                let current = registry.shared_sqlite_containers(agent);
                if current.len() != self.sqlite_versions.len()
                    || current.iter().any(|db| {
                        self.sqlite_versions
                            .get(&db.physical_path)
                            .is_none_or(|before| {
                                registry.container_fingerprint(db).as_ref().ok() != Some(before)
                            })
                    })
                {
                    skipped_members.clear();
                    issues.insert(RefreshIssue::Discovery);
                    counters.errors += 1;
                    issues.insert(RefreshIssue::Fingerprint);
                    continue;
                }
                if result.as_ref().is_ok_and(Vec::is_empty) {
                    for db in current {
                        if !skipped_containers.contains(&db.physical_path) {
                            let hash = sqlite_listing_fingerprint(
                                &self.sqlite_versions[&db.physical_path],
                                [],
                            );
                            self.states.push(container_state(&db, hash, false));
                        }
                    }
                }
            }
            match result {
                Ok(found) => {
                    self.coverage
                        .roots
                        .insert((agent.as_str().into(), variant), root);
                    sources.extend(found);
                }
                Err(_) => {
                    counters.errors += 1;
                    issues.insert(RefreshIssue::Discovery);
                }
            }
        }
        counters.discovered = (sources.len() + skipped_members.len()) as u64;
        counters.unchanged = skipped_members.len() as u64;
        self.coverage.seen.extend(skipped_members);
        sources
    }

    fn provider(
        &mut self,
        agent: AgentSessionAgentId,
        registry: &AgentSessionProviderRegistry,
    ) -> Result<ProviderRefresh, String> {
        let mut counters = RefreshCounters::default();
        let mut issues = BTreeSet::new();
        let sources = self.discover(agent, registry, &mut counters, &mut issues);
        // 只在本地、已有受控来源时读取一次命名索引。远程快照不增加任何输入。
        let named = sources
            .first()
            .filter(|_| self.scope.is_none() && agent == AgentSessionAgentId::Codex)
            .map(|first| registry.with_local_codex_names(first))
            .transpose();
        let plain = registry;
        let registry = named
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
            .unwrap_or(plain);
        let mut name_issue = false;
        let mut verified_codex = HashSet::new();
        let mut groups =
            HashMap::<(PathBuf, AgentSessionSourceKind), Vec<AgentSessionSourceRef>>::new();
        for source in sources {
            self.coverage.seen.insert(MemberKey::from(&source));
            groups
                .entry((source.physical_path.clone(), source.kind))
                .or_default()
                .push(source);
        }
        for ((path, kind), members) in groups {
            let first = &members[0];
            let version = if kind == AgentSessionSourceKind::SqliteMember {
                self.sqlite_versions.remove(&path)
            } else {
                registry.container_fingerprint(first).ok()
            };
            let Some(container_hash) = version else {
                counters.errors += 1;
                issues.insert(RefreshIssue::Fingerprint);
                continue;
            };
            let state_key = ContainerKey::from(first);
            if kind != AgentSessionSourceKind::SqliteMember
                && named.is_ok()
                && !self.stale_containers.contains(&(
                    agent.as_str().to_string(),
                    path.to_string_lossy().to_string(),
                ))
                && members.iter().all(|source| {
                    self.baseline
                        .archive_map
                        .get(&MemberKey::from(source))
                        .is_some_and(reusable_summary)
                })
                && self
                    .baseline
                    .state_map
                    .get(&state_key)
                    .is_some_and(|state| {
                        state.source_stat_hash == container_hash && state.last_error_code.is_none()
                    })
            {
                counters.unchanged += members.len() as u64;
                self.record_verified_codex(first, None, &mut verified_codex);
                continue;
            }
            let pending = named.is_err() || registry.codex_name_pending(first);
            name_issue |= pending;
            let registry = if pending { plain } else { registry };
            let before = counters.clone();
            let entries = self.entries.len();
            let titles = self.titles.len();
            for source in &members {
                self.member(source, registry, pending, &mut counters, &mut issues)?;
                #[cfg(test)]
                if kind == AgentSessionSourceKind::SqliteMember {
                    super::tests::scan_race::after_member();
                }
            }
            // 解析跨多个只读连接。发生续写时仅丢弃该容器暂存的结果，也不清算旧成员。
            if kind == AgentSessionSourceKind::SqliteMember
                && registry.container_fingerprint(first).ok().as_ref() != Some(&container_hash)
            {
                self.entries.truncate(entries);
                self.titles.truncate(titles);
                self.coverage
                    .roots
                    .remove(&(agent.as_str().into(), first.variant.clone()));
                counters = before;
                counters.discovered -= members.len() as u64;
                issues.insert(RefreshIssue::Discovery);
                counters.errors += 1;
                issues.insert(RefreshIssue::Fingerprint);
                continue;
            }
            let group_error = counters.errors > before.errors;
            if !group_error {
                self.record_verified_codex(first, self.entries.get(entries), &mut verified_codex);
            }
            let hash = if kind == AgentSessionSourceKind::SqliteMember && !group_error {
                sqlite_listing_fingerprint(
                    &container_hash,
                    members
                        .iter()
                        .filter_map(|source| source.member_id.as_deref()),
                )
            } else {
                container_hash
            };
            let mut state = container_state(first, hash, group_error || pending);
            if pending && !group_error {
                state.last_error_code = Some("codex_name_pending".into());
            }
            self.states.push(state);
        }
        if name_issue {
            counters.errors += 1;
            issues.insert(RefreshIssue::Fingerprint);
        }
        if counters.errors == 0 {
            verified_codex = HashSet::new();
        }
        Ok(ProviderRefresh {
            verified_codex,
            agent,
            counters,
            issues: issues.into_iter().collect(),
        })
    }

    fn record_verified_codex(
        &self,
        source: &AgentSessionSourceRef,
        replacement: Option<&UsageSessionArchiveEntry>,
        verified: &mut HashSet<String>,
    ) {
        if source.variant != "codex-live" {
            return;
        }
        let (id, fidelity) = if let Some(entry) = replacement {
            (&entry.archive_id, &entry.source_fidelity)
        } else if let Some(row) = self.baseline.archive_map.get(&MemberKey::from(source)) {
            (&row.archive_id, &row.source_fidelity)
        } else {
            return;
        };
        if fidelity == "full" {
            verified.insert(id.clone());
        }
    }

    fn member(
        &mut self,
        source: &AgentSessionSourceRef,
        registry: &AgentSessionProviderRegistry,
        pending: bool,
        counters: &mut RefreshCounters,
        issues: &mut BTreeSet<RefreshIssue>,
    ) -> Result<(), String> {
        counters.fingerprinted += 1;
        let Ok(fingerprint) = registry.quick_fingerprint(source) else {
            counters.errors += 1;
            issues.insert(RefreshIssue::Fingerprint);
            return Ok(());
        };
        let existing = self.baseline.archive_map.get(&MemberKey::from(source));
        let retry_database = source.agent == AgentSessionAgentId::Antigravity
            && source.kind == AgentSessionSourceKind::Bundle
            && self
                .baseline
                .state_map
                .get(&ContainerKey::from(source))
                .is_some_and(|state| state.last_error_code.is_some());
        let resolved_name = source.agent == AgentSessionAgentId::Codex
            && !pending
            && self
                .baseline
                .state_map
                .get(&ContainerKey::from(source))
                .is_some_and(|s| s.last_error_code.as_deref() == Some("codex_name_pending"));
        let title_only = if existing
            .filter(|row| !retry_database && !resolved_name && reusable_summary(row))
            .and_then(|row| row.source_stat_hash.as_deref())
            .map(usage_repo::raw_session_fingerprint)
            == Some(fingerprint.as_str())
        {
            let Some(legacy) =
                existing.and_then(|row| self.baseline.legacy_titles.get_key_value(&row.archive_id))
            else {
                counters.unchanged += 1;
                return Ok(());
            };
            Some(legacy)
        } else {
            None
        };
        counters.parsed += 1;
        let Ok(mut summary) = registry.parse_summary(source) else {
            counters.errors += 1;
            issues.insert(RefreshIssue::Parse);
            return Ok(());
        };
        // 首次发现可显示明文片段，但数据库故障不能覆盖已有摘要或清除重试标记。
        if summary.database_failed {
            counters.errors += 1;
            issues.insert(RefreshIssue::Parse);
            if existing.is_some() {
                return Ok(());
            }
        }
        // 命名索引待重试时，只沿用经过当前隐私检查的历史标题。
        if pending
            && let Some(title) = existing
                .filter(|row| {
                    SessionSummaryVersion::TRANSCRIPT
                        .is_present(row.source_stat_hash.as_deref().unwrap_or_default())
                })
                .and_then(|row| {
                    // 只排除这条归档自己的占位标题，不能按短哈希外形丢弃真实命名。
                    self.baseline
                        .titles
                        .get(&row.archive_id)?
                        .as_deref()
                        .and_then(session_title_line)
                        .filter(|title| *title != archive_title(&row.archive_id, None))
                })
        {
            summary.title = Some(title.to_owned());
        }
        if let Some((id, legacy)) = title_only {
            let title = archive_title(id, summary.title.as_deref());
            self.titles.push((id, legacy, title));
            return Ok(());
        }
        match summary.fidelity {
            AgentSessionFidelity::Partial => counters.partial += 1,
            AgentSessionFidelity::Locked => counters.locked += 1,
            AgentSessionFidelity::Full => {}
        }
        self.entries.push(summary_to_archive(
            summary,
            fingerprint,
            existing,
            self.scope.as_ref(),
        )?);
        counters.upserted += 1;
        Ok(())
    }
}

fn container_state(
    source: &AgentSessionSourceRef,
    hash: String,
    failed: bool,
) -> AgentSessionSourceState {
    let metadata = source.physical_path.metadata().ok();
    let ContainerKey(platform, source_path, source_kind) = ContainerKey::from(source);
    AgentSessionSourceState {
        platform,
        source_path,
        source_kind,
        source_size: metadata
            .as_ref()
            .and_then(|value| i64::try_from(value.len()).ok()),
        source_mtime_ns: metadata
            .and_then(|value| value.modified().ok())
            .and_then(|value| value.duration_since(UNIX_EPOCH).ok())
            .and_then(|value| i64::try_from(value.as_nanos()).ok()),
        source_stat_hash: hash,
        last_success_at: (!failed).then(Utc::now),
        last_error_code: failed.then(|| "provider_parse_failed".to_string()),
    }
}

fn summary_to_archive(
    summary: ccr_store::sessions::AgentSessionSummary,
    fingerprint: String,
    existing: Option<&AgentSessionArchiveSource>,
    scope: Option<&SnapshotScope<'_>>,
) -> Result<UsageSessionArchiveEntry, String> {
    let file_path = summary
        .source
        .physical_path
        .to_str()
        .ok_or("agent_session_source_validation_failed")?;
    let archive_id = match (existing, scope) {
        (Some(row), _) => row.archive_id.clone(),
        (None, Some(scope)) => scope.archive_id(&summary.source)?,
        (None, None) => usage_repo::agent_session_archive_id(
            summary.agent.as_str(),
            file_path,
            summary.source.member_id.as_deref().unwrap_or_default(),
        ),
    };
    let metadata = summary.source.physical_path.metadata().ok();
    let mut stat_hash = fingerprint.clone();
    for revision in required_revisions(summary.agent) {
        revision.append_to(&mut stat_hash);
    }
    if summary.counts_verified {
        SessionSummaryVersion::DISPLAY_V1.append_to(&mut stat_hash);
    }
    Ok(UsageSessionArchiveEntry {
        title: Some(archive_title(&archive_id, summary.title.as_deref())),
        archive_id,
        session_id: summary.native_session_id,
        platform: summary.agent.as_str().to_string(),
        cwd: summary.cwd,
        file_path: file_path.to_owned(),
        file_hash: Some(fingerprint),
        source_variant: summary.variant,
        source_kind: summary.source.kind.as_str().to_string(),
        source_member_id: summary.source.member_id.unwrap_or_default(),
        source_size: metadata
            .as_ref()
            .and_then(|value| i64::try_from(value.len()).ok()),
        source_mtime_ns: metadata
            .and_then(|value| value.modified().ok())
            .and_then(|value| value.duration_since(UNIX_EPOCH).ok())
            .and_then(|value| i64::try_from(value.as_nanos()).ok()),
        source_stat_hash: Some(stat_hash),
        message_count: i64::from(summary.message_count),
        user_message_count: i64::from(summary.user_message_count),
        assistant_message_count: i64::from(summary.assistant_message_count),
        tool_use_count: i64::from(summary.tool_use_count),
        source_fidelity: summary.fidelity.as_str().to_string(),
        created_at: summary.created_at,
        updated_at: summary.updated_at,
        source_state: UsageSourceState::Live,
        last_seen_at: Some(Utc::now()),
        raw_deleted_at: None,
        archived_at: Utc::now(),
    })
}

fn accumulate(total: &mut RefreshCounters, item: &RefreshCounters) {
    total.discovered += item.discovered;
    total.unchanged += item.unchanged;
    total.fingerprinted += item.fingerprinted;
    total.parsed += item.parsed;
    total.upserted += item.upserted;
    total.partial += item.partial;
    total.locked += item.locked;
    total.errors += item.errors;
}
