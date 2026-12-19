//! Local provider discovery, manual catalog sync, source management, and read-only probing.
use super::catalog_drawer::{
    account_count, dialect_key, dialect_label, format_catalog_timestamp, local_status,
    matches_search, origin_meta, probe_status_meta, verification_badge,
};
use super::operations::EditorKind;
use super::*;
use crate::{
    runtime::{
        checkin::{
            Operation, Outcome, catalog_sources::CatalogSourcesController,
            catalog_sources::CatalogSourcesState,
        },
        preferences::{CheckinCatalogView, normalize_checkin_favorites},
    },
    shell::{badge, flat_tooltip, page_header},
    theme::{self, Tone},
};
use ccr_checkin::builtin_providers::{
    BuiltinProvider, CatalogProviderEntry, get_catalog_entry_by_id, get_providers_catalog,
};
use ccr_checkin::catalog_probe::{
    CatalogProbeBatchReport, CatalogProbeResult, CatalogProbeStatus, CatalogProbeTarget,
};
use ccr_checkin::catalog_sync::{CatalogEntryOrigin, CatalogSource, CatalogSyncReport};
use ccr_checkin::services::checkin_service::redact_provider_feedback;
use gpui_kit::component::{ActiveTheme, IconName, Sizable, input::Input};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::relative;
use std::path::PathBuf;
use std::sync::LazyLock;

/// Effective catalog item merged from bundled catalog and validated remote caches.
#[derive(Clone, Debug)]
pub(super) struct MergedCatalogItem {
    pub(super) provider: BuiltinProvider,
    pub(super) entry: CatalogProviderEntry,
    pub(super) origin: CatalogEntryOrigin,
    pub(super) source_name: Option<String>,
    pub(super) updated_at: Option<String>,
}

static BUILTIN_ITEMS: LazyLock<Vec<MergedCatalogItem>> = LazyLock::new(|| {
    let catalog = get_providers_catalog();
    catalog
        .providers
        .iter()
        .filter_map(|entry| {
            let provider = entry.to_builtin_provider()?;
            Some(MergedCatalogItem {
                provider,
                entry: entry.clone(),
                origin: CatalogEntryOrigin::Builtin,
                source_name: None,
                updated_at: entry
                    .catalog_updated_at
                    .clone()
                    .or_else(|| catalog.catalog_updated_at.clone()),
            })
        })
        .collect()
});

fn build_merged_items(controller: &CatalogSourcesController) -> Vec<MergedCatalogItem> {
    controller
        .merged_catalog(&[])
        .into_iter()
        .filter_map(|layered| {
            let entry = layered.entry?;
            let provider = entry.to_builtin_provider()?;
            let source_name = if layered.origin == CatalogEntryOrigin::Builtin {
                None
            } else {
                layered.source_name
            };
            Some(MergedCatalogItem {
                provider,
                entry,
                origin: layered.origin,
                source_name,
                updated_at: layered.updated_at,
            })
        })
        .collect()
}

fn spawn_catalog_thread<T: Send + 'static>(
    name: &'static str,
    job: impl FnOnce() -> T + Send + 'static,
) -> Option<tokio::sync::oneshot::Receiver<T>> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            let result = job();
            let _ = tx.send(result);
        })
        .ok()?;
    Some(rx)
}

fn run_sync_blocking(controller: CatalogSourcesController) -> Result<CatalogSyncReport, String> {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return Err("Unable to initialize sync runtime / 无法初始化同步运行时".to_owned());
    };
    rt.block_on(controller.sync_all())
        .map_err(|err| redact_provider_feedback(&err.to_string()))
}

fn run_probe_one_blocking(
    controller: CatalogSourcesController,
    target: CatalogProbeTarget,
) -> CatalogProbeResult {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return CatalogProbeResult {
            id: target.id,
            status: CatalogProbeStatus::Unreachable,
            probed_at: Some(chrono::Utc::now().to_rfc3339()),
            http_status: None,
            latency_ms: Some(0),
            reason: "Unable to initialize probe runtime / 无法初始化探活运行时".to_owned(),
        };
    };
    rt.block_on(controller.probe_one(target))
}

fn run_probe_batch_blocking(
    controller: CatalogSourcesController,
    targets: Vec<CatalogProbeTarget>,
) -> CatalogProbeBatchReport {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        let now = chrono::Utc::now().to_rfc3339();
        let results: Vec<_> = targets
            .into_iter()
            .map(|t| CatalogProbeResult {
                id: t.id,
                status: CatalogProbeStatus::Unreachable,
                probed_at: Some(now.clone()),
                http_status: None,
                latency_ms: Some(0),
                reason: "Unable to initialize probe runtime / 无法初始化探活运行时".to_owned(),
            })
            .collect();
        let completed_count = results.len();
        return CatalogProbeBatchReport {
            results,
            cancelled: false,
            completed_count,
            skipped_count: 0,
        };
    };
    rt.block_on(controller.probe_batch(targets))
}

/// Emitted when the user updates catalog favorites or layout view so `Shell` persists them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogPreferencesChanged {
    pub favorites: Vec<String>,
    pub view: CheckinCatalogView,
}

impl gpui_kit::EventEmitter<CatalogPreferencesChanged> for CheckinView {}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Capability {
    All,
    Checkin,
    Balance,
    Identity,
    Verification,
    Cdk,
}

impl Capability {
    fn matches(self, p: &BuiltinProvider) -> bool {
        match self {
            Self::All => true,
            Self::Checkin => p.supports_checkin,
            Self::Balance => !p.balance_path.trim().is_empty(),
            Self::Identity => !p.user_info_path.trim().is_empty(),
            Self::Verification => p.requires_waf_bypass || p.requires_cf_clearance,
            Self::Cdk => p.cdk_config.is_some(),
        }
    }
}

const FILTERS: [(Capability, &str, &str, &str); 6] = [
    (Capability::All, "all", "All", "全部"),
    (Capability::Checkin, "checkin", "Check-in", "签到"),
    (Capability::Balance, "balance", "Balance", "余额"),
    (
        Capability::Identity,
        "identity",
        "Identity test",
        "身份测试",
    ),
    (
        Capability::Verification,
        "verification",
        "Needs verification",
        "需人工验证",
    ),
    (Capability::Cdk, "cdk", "CDK", "CDK"),
];

pub(super) fn placeholder(cx: &App) -> &'static str {
    text(
        cx,
        "Search name, domain, alias or tag",
        "搜索名称、域名、别名或标签",
    )
}

fn source_name_placeholder(cx: &App) -> &'static str {
    text(cx, "Source name", "源名称")
}

fn source_url_placeholder(cx: &App) -> &'static str {
    text(
        cx,
        "https://example.org/providers-catalog.json",
        "https://example.org/providers-catalog.json",
    )
}

fn short_origin_label(origin: CatalogEntryOrigin, cx: &App) -> Option<&'static str> {
    match origin {
        CatalogEntryOrigin::CustomCache => Some(text(cx, "Custom cache", "自定义缓存")),
        CatalogEntryOrigin::OfficialCache => Some(text(cx, "Official cache", "官方缓存")),
        CatalogEntryOrigin::Local | CatalogEntryOrigin::Builtin => None,
    }
}

fn display_source_name(source: &CatalogSource, cx: &App) -> String {
    if source.is_official {
        text(cx, "CCR official community catalog", "CCR 官方社区目录").to_owned()
    } else {
        redact_provider_feedback(&source.name)
    }
}

pub(super) fn probe_tooltip_text(result: &CatalogProbeResult, cx: &App) -> String {
    probe_tooltip(result, cx)
}

fn probe_tooltip(result: &CatalogProbeResult, cx: &App) -> String {
    let (label, _, _) = probe_status_meta(result.status, cx);
    let mut parts = vec![label.to_owned()];
    if let Some(code) = result.http_status {
        parts.push(format!("HTTP {code}"));
    }
    if let Some(ms) = result.latency_ms {
        parts.push(format!("{ms} ms"));
    }
    if let Some(ts) = result.probed_at.as_deref() {
        parts.push(format_catalog_timestamp(ts));
    }
    let reason = redact_provider_feedback(&result.reason);
    if !reason.trim().is_empty() {
        parts.push(reason);
    }
    parts.join(" · ")
}

pub(super) struct Directory {
    search: Entity<InputState>,
    source_name: Entity<InputState>,
    source_url: Entity<InputState>,
    filter: Capability,
    dialect: String,
    only_configured: bool,
    only_favorites: bool,
    pub(super) favorites: Vec<String>,
    pub(super) view: CheckinCatalogView,
    pub(super) drawer_id: Option<String>,
    drawer_origin: Option<String>,
    drawer_scroll: Option<Point<Pixels>>,
    pub(super) drawer_focus: FocusHandle,
    pub(super) drawer_close_focus: FocusHandle,
    pub(super) pending: Option<String>,
    pub(super) highlighted_catalog_id: Option<String>,
    pub(super) highlighted_provider_id: Option<String>,
    sources_root: Option<PathBuf>,
    sources_controller: Option<CatalogSourcesController>,
    sources_state: CatalogSourcesState,
    merged_items: Vec<MergedCatalogItem>,
    sources_open: bool,
    source_error: Option<String>,
    last_probe_report: Option<CatalogProbeBatchReport>,
    sync_generation: u64,
    probe_generation: u64,
    sync_task: Option<Task<()>>,
    probe_task: Option<Task<()>>,
    _changes: Subscription,
    _source_url_submit: Subscription,
}

impl Directory {
    pub(super) fn new(
        sources_root: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<CheckinView>,
    ) -> Self {
        let prompt = placeholder(cx);
        let name_prompt = source_name_placeholder(cx);
        let url_prompt = source_url_placeholder(cx);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(prompt));
        let source_name = cx.new(|cx| InputState::new(window, cx).placeholder(name_prompt));
        let source_url = cx.new(|cx| InputState::new(window, cx).placeholder(url_prompt));
        let changes = cx.subscribe(&search, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let source_url_submit =
            cx.subscribe_in(&source_url, window, |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.add_custom_catalog_source(window, cx);
                }
            });

        // 仅当持久化目录已存在时做本地只读加载；首次运行不建目录、不联网。
        let (sources_controller, sources_state, merged_items) =
            match sources_root.as_ref().filter(|dir| dir.exists()) {
                Some(dir) => {
                    let controller = CatalogSourcesController::new(dir.clone());
                    let state = controller
                        .refresh_local_state()
                        .unwrap_or_else(|_| controller.snapshot());
                    let items = build_merged_items(&controller);
                    (Some(controller), state, items)
                }
                None => (None, CatalogSourcesState::default(), Vec::new()),
            };

        Self {
            search,
            source_name,
            source_url,
            filter: Capability::All,
            dialect: "all".to_owned(),
            only_configured: false,
            only_favorites: false,
            favorites: Vec::new(),
            view: CheckinCatalogView::Grid,
            drawer_id: None,
            drawer_origin: None,
            drawer_scroll: None,
            drawer_focus: cx.focus_handle().tab_stop(false),
            drawer_close_focus: cx.focus_handle().tab_stop(false),
            pending: None,
            highlighted_catalog_id: None,
            highlighted_provider_id: None,
            sources_root,
            sources_controller,
            sources_state,
            merged_items,
            sources_open: false,
            source_error: None,
            last_probe_report: None,
            sync_generation: 0,
            probe_generation: 0,
            sync_task: None,
            probe_task: None,
            _changes: changes,
            _source_url_submit: source_url_submit,
        }
    }

    pub(super) fn update_language(&self, window: &mut Window, cx: &mut Context<CheckinView>) {
        let prompt = placeholder(cx);
        let name_prompt = source_name_placeholder(cx);
        let url_prompt = source_url_placeholder(cx);
        self.search
            .update(cx, |input, cx| input.set_placeholder(prompt, window, cx));
        self.source_name.update(cx, |input, cx| {
            input.set_placeholder(name_prompt, window, cx)
        });
        self.source_url.update(cx, |input, cx| {
            input.set_placeholder(url_prompt, window, cx)
        });
    }

    #[cfg(test)]
    pub(super) fn set_sources_controller(&mut self, controller: CatalogSourcesController) {
        self.sync_generation += 1;
        self.probe_generation += 1;
        self.sync_task = None;
        self.probe_task = None;
        self.source_error = None;
        self.last_probe_report = None;
        let state = controller
            .refresh_local_state()
            .unwrap_or_else(|_| controller.snapshot());
        let items = build_merged_items(&controller);
        self.sources_controller = Some(controller);
        self.sources_state = state;
        self.merged_items = items;
    }

    pub(super) fn suspend(&mut self) {
        self.pending = None;
        self.clear_drawer();
        self.clear_highlights();
        self.sources_open = false;
        self.source_error = None;
        self.sync_generation += 1;
        self.probe_generation += 1;
        self.sync_task = None;
        self.probe_task = None;
        if let Some(controller) = &self.sources_controller {
            controller.cancel_probe();
            self.sources_state = controller.snapshot();
        }
        self.sources_state.probing = false;
        self.sources_state.syncing = false;
    }

    fn ensure_sources_controller(&mut self) -> Option<CatalogSourcesController> {
        if let Some(controller) = &self.sources_controller {
            return Some(controller.clone());
        }
        let root = self.sources_root.clone()?;
        let controller = CatalogSourcesController::new(root);
        let state = controller
            .refresh_local_state()
            .unwrap_or_else(|_| controller.snapshot());
        let items = build_merged_items(&controller);
        self.sources_state = state;
        self.merged_items = items;
        self.sources_controller = Some(controller.clone());
        Some(controller)
    }

    fn refresh_sources_snapshot(&mut self) {
        if let Some(controller) = &self.sources_controller {
            self.sources_state = controller.snapshot();
            self.merged_items = build_merged_items(controller);
        }
    }

    pub(super) fn catalog_items(&self) -> &[MergedCatalogItem] {
        if self.sources_controller.is_some() {
            &self.merged_items
        } else {
            BUILTIN_ITEMS.as_slice()
        }
    }

    pub(super) fn is_favorite(&self, id: &str) -> bool {
        self.favorites.iter().any(|fav| fav == id)
    }

    pub(super) fn clear_drawer(&mut self) {
        self.drawer_id = None;
        self.drawer_origin = None;
        self.drawer_scroll = None;
    }

    pub(super) fn clear_highlights(&mut self) {
        self.highlighted_catalog_id = None;
        self.highlighted_provider_id = None;
    }

    pub(super) fn probe_result(&self, id: &str) -> CatalogProbeResult {
        self.sources_state
            .probe_results
            .get(id)
            .cloned()
            .unwrap_or_else(|| CatalogProbeResult::unchecked(id))
    }

    fn has_active_filters(&self, query: &str) -> bool {
        !query.is_empty()
            || self.filter != Capability::All
            || self.dialect != "all"
            || self.only_configured
            || self.only_favorites
    }
}

pub(super) enum Site<'a> {
    New,
    Configured(&'a str),
    Review { id: &'a str, duplicate: bool },
}

fn available_dialects(items: &[MergedCatalogItem]) -> Vec<(&'static str, usize)> {
    const ORDER: [&str; 8] = [
        "newapi_v1",
        "newapi_legacy",
        "veloera",
        "wong",
        "sub2api",
        "self_auto",
        "cdk",
        "unspecified",
    ];
    let mut counts = std::collections::HashMap::<&'static str, usize>::new();
    for item in items {
        *counts.entry(dialect_key(&item.provider)).or_default() += 1;
    }
    ORDER
        .into_iter()
        .filter_map(|key| {
            counts
                .get(key)
                .copied()
                .filter(|n| *n > 0)
                .map(|n| (key, n))
        })
        .collect()
}

impl CheckinView {
    /// Apply persisted favorite IDs and layout mode loaded from desktop preferences.
    pub fn apply_catalog_preferences(
        &mut self,
        favorites: Vec<String>,
        view: CheckinCatalogView,
        cx: &mut Context<Self>,
    ) {
        let normalized = normalize_checkin_favorites(favorites);
        if self.directory.favorites != normalized || self.directory.view != view {
            self.directory.favorites = normalized;
            self.directory.view = view;
            cx.notify();
        }
    }

    pub(super) fn emit_catalog_preferences(&self, cx: &mut Context<Self>) {
        cx.emit(CatalogPreferencesChanged {
            favorites: self.directory.favorites.clone(),
            view: self.directory.view,
        });
    }

    pub(super) fn toggle_favorite(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(pos) = self.directory.favorites.iter().position(|item| item == id) {
            self.directory.favorites.remove(pos);
        } else {
            self.directory.favorites.push(id.to_owned());
            self.directory.favorites =
                normalize_checkin_favorites(std::mem::take(&mut self.directory.favorites));
        }
        self.emit_catalog_preferences(cx);
        cx.notify();
    }

    pub(super) fn set_catalog_view(&mut self, view: CheckinCatalogView, cx: &mut Context<Self>) {
        if self.directory.view != view {
            self.directory.view = view;
            self.emit_catalog_preferences(cx);
            cx.notify();
        }
    }

    pub(super) fn catalog_probe_result(&self, id: &str) -> CatalogProbeResult {
        self.directory.probe_result(id)
    }

    pub(super) fn locate_in_catalog(
        &mut self,
        builtin_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(domain) = self
            .directory
            .catalog_items()
            .iter()
            .find(|item| item.provider.id == builtin_id)
            .map(|item| item.provider.domain.clone())
        else {
            return;
        };
        self.directory.filter = Capability::All;
        self.directory.dialect = "all".to_owned();
        self.directory.only_configured = false;
        self.directory.only_favorites = false;
        self.directory.highlighted_catalog_id = Some(builtin_id.to_owned());
        self.directory.highlighted_provider_id = None;
        self.directory
            .search
            .update(cx, |state, cx| state.set_value(domain, window, cx));
        self.focus_control(&format!("catalog-detail-{builtin_id}"));
        cx.notify();
    }

    pub(super) fn locate_configured_provider(&mut self, provider_id: &str, cx: &mut Context<Self>) {
        self.directory.highlighted_provider_id = Some(provider_id.to_owned());
        self.directory.highlighted_catalog_id = None;
        self.scroll.set_offset(Default::default());
        self.focus_control(&format!("provider-{provider_id}"));
        cx.notify();
    }

    pub(super) fn catalog_is_probing(&self) -> bool {
        self.directory.sources_state.probing
    }

    fn toggle_catalog_sources_panel(&mut self, cx: &mut Context<Self>) {
        self.directory.sources_open = !self.directory.sources_open;
        if self.directory.sources_open {
            if let Some(controller) = self.directory.ensure_sources_controller() {
                if let Ok(state) = controller.refresh_local_state() {
                    self.directory.sources_state = state;
                }
                self.directory.merged_items = build_merged_items(&controller);
            }
        } else {
            self.directory.source_error = None;
        }
        cx.notify();
    }

    fn add_custom_catalog_source(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.directory.source_name.read(cx).value().to_string();
        let url = self.directory.source_url.read(cx).value().to_string();
        let Some(controller) = self.directory.ensure_sources_controller() else {
            self.directory.source_error = Some(
                text(
                    cx,
                    "Catalog source storage directory is unavailable.",
                    "目录源存储路径不可用。",
                )
                .to_owned(),
            );
            cx.notify();
            return;
        };
        match controller.add_custom_source(&name, &url) {
            Ok(_) => {
                self.directory.source_error = None;
                self.directory
                    .source_name
                    .update(cx, |input, cx| input.set_value("", window, cx));
                self.directory
                    .source_url
                    .update(cx, |input, cx| input.set_value("", window, cx));
                self.directory.refresh_sources_snapshot();
            }
            Err(err) => {
                self.directory.source_error = Some(redact_provider_feedback(&err.to_string()));
            }
        }
        cx.notify();
    }

    fn toggle_catalog_source_enabled(&mut self, id: &str, enabled: bool, cx: &mut Context<Self>) {
        let Some(controller) = self.directory.ensure_sources_controller() else {
            return;
        };
        match controller.set_source_enabled(id, enabled) {
            Ok(_) => {
                self.directory.source_error = None;
                self.directory.refresh_sources_snapshot();
            }
            Err(err) => {
                self.directory.source_error = Some(redact_provider_feedback(&err.to_string()));
            }
        }
        cx.notify();
    }

    fn remove_custom_catalog_source(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(controller) = self.directory.ensure_sources_controller() else {
            return;
        };
        match controller.remove_custom_source(id) {
            Ok(()) => {
                self.directory.source_error = None;
                self.directory.refresh_sources_snapshot();
            }
            Err(err) => {
                self.directory.source_error = Some(redact_provider_feedback(&err.to_string()));
            }
        }
        cx.notify();
    }

    fn trigger_catalog_sync(&mut self, cx: &mut Context<Self>) {
        if self.directory.sources_state.syncing {
            return;
        }
        let Some(controller) = self.directory.ensure_sources_controller() else {
            self.directory.sources_state.last_error = Some(
                text(
                    cx,
                    "Catalog source storage directory is unavailable.",
                    "目录源存储路径不可用。",
                )
                .to_owned(),
            );
            cx.notify();
            return;
        };
        self.directory.sync_generation += 1;
        let generation = self.directory.sync_generation;
        self.directory.sources_state.syncing = true;
        self.directory.sources_state.last_error = None;
        let bg_controller = controller.clone();
        let Some(rx) =
            spawn_catalog_thread("ccr-catalog-sync", move || run_sync_blocking(bg_controller))
        else {
            self.directory.sources_state.syncing = false;
            self.directory.sources_state.last_error = Some(
                text(
                    cx,
                    "Unable to spawn catalog sync worker.",
                    "无法启动目录同步线程。",
                )
                .to_owned(),
            );
            cx.notify();
            return;
        };
        self.directory.sync_task = Some(cx.spawn(async move |weak, cx| {
            let Ok(outcome) = rx.await else {
                let _ = weak.update(cx, |this, cx| {
                    if this.directory.sync_generation == generation {
                        this.directory.sync_task = None;
                        this.directory.sources_state.syncing = false;
                        cx.notify();
                    }
                });
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                if this.directory.sync_generation != generation {
                    return;
                }
                this.directory.sync_task = None;
                this.directory.sources_state = controller.snapshot();
                this.directory.sources_state.syncing = false;
                if let Err(err) = outcome {
                    this.directory.sources_state.last_error = Some(err);
                }
                this.directory.merged_items = build_merged_items(&controller);
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn probe_catalog_one(&mut self, target: CatalogProbeTarget, cx: &mut Context<Self>) {
        if self.directory.sources_state.probing {
            return;
        }
        let Some(controller) = self.directory.ensure_sources_controller() else {
            return;
        };
        self.directory.probe_generation += 1;
        let generation = self.directory.probe_generation;
        self.directory.sources_state.probing = true;
        self.directory.sources_state.last_probe_cancelled = false;
        let bg_controller = controller.clone();
        let Some(rx) = spawn_catalog_thread("ccr-catalog-probe", move || {
            run_probe_one_blocking(bg_controller, target)
        }) else {
            self.directory.sources_state.probing = false;
            cx.notify();
            return;
        };
        self.directory.probe_task = Some(cx.spawn(async move |weak, cx| {
            let _result = rx.await;
            let _ = weak.update(cx, |this, cx| {
                if this.directory.probe_generation != generation {
                    return;
                }
                this.directory.probe_task = None;
                this.directory.sources_state = controller.snapshot();
                this.directory.sources_state.probing = false;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn probe_catalog_filtered(&mut self, targets: Vec<CatalogProbeTarget>, cx: &mut Context<Self>) {
        if self.directory.sources_state.probing || targets.is_empty() {
            return;
        }
        let Some(controller) = self.directory.ensure_sources_controller() else {
            return;
        };
        self.directory.probe_generation += 1;
        let generation = self.directory.probe_generation;
        self.directory.sources_state.probing = true;
        self.directory.sources_state.last_probe_cancelled = false;
        let bg_controller = controller.clone();
        let Some(rx) = spawn_catalog_thread("ccr-catalog-probe-batch", move || {
            run_probe_batch_blocking(bg_controller, targets)
        }) else {
            self.directory.sources_state.probing = false;
            cx.notify();
            return;
        };
        self.directory.probe_task = Some(cx.spawn(async move |weak, cx| {
            let Ok(report) = rx.await else {
                let _ = weak.update(cx, |this, cx| {
                    if this.directory.probe_generation == generation {
                        this.directory.probe_task = None;
                        this.directory.sources_state.probing = false;
                        cx.notify();
                    }
                });
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                if this.directory.probe_generation != generation {
                    return;
                }
                this.directory.probe_task = None;
                this.directory.sources_state = controller.snapshot();
                this.directory.sources_state.probing = false;
                this.directory.last_probe_report = Some(report);
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn cancel_catalog_probe(&mut self, cx: &mut Context<Self>) {
        if let Some(controller) = &self.directory.sources_controller {
            controller.cancel_probe();
        }
        cx.notify();
    }

    pub(super) fn open_catalog_drawer(
        &mut self,
        id: &str,
        origin: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.directory.drawer_scroll = Some(self.scroll.offset());
        self.directory.drawer_origin = Some(origin);
        self.directory.drawer_id = Some(id.to_owned());
        let anchor = self.directory.drawer_close_focus.clone();
        window.focus(&anchor, cx);
        window.on_next_frame(move |window, cx| {
            if anchor.is_focused(window) {
                window.focus_next(cx);
            }
        });
        cx.notify();
    }

    pub(super) fn close_catalog_drawer(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let origin = self.directory.drawer_origin.take();
        let saved_scroll = self.directory.drawer_scroll.take();
        self.directory.drawer_id = None;
        if let Some(offset) = saved_scroll {
            self.scroll.set_offset(offset);
        }
        if let Some(key) = origin {
            self.focus_control(&key);
        }
        cx.notify();
    }

    pub(super) fn drawer_choose_site(
        &mut self,
        builtin: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.directory.clear_drawer();
        self.choose_site(builtin, window, cx);
    }

    pub(super) fn active_drawer_provider(&self) -> Option<MergedCatalogItem> {
        let id = self.directory.drawer_id.as_deref()?;
        self.directory
            .catalog_items()
            .iter()
            .find(|item| item.provider.id == id)
            .cloned()
    }

    pub(super) fn catalog_site(&self, builtin: &str) -> Site<'_> {
        let Some(data) = self.data() else {
            return Site::New;
        };
        let mut matches = data
            .providers
            .iter()
            .filter(|row| row.target.catalog.claims(builtin));
        match matches.next() {
            None => Site::New,
            Some(row) if matches.next().is_some() => Site::Review {
                id: &row.id,
                duplicate: true,
            },
            Some(row) if row.target.available() => Site::Configured(&row.id),
            Some(row) => Site::Review {
                id: &row.id,
                duplicate: false,
            },
        }
    }

    fn choose_site(&mut self, builtin: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.operation.busy || self.snapshot.is_none() {
            return;
        }
        match self.catalog_site(builtin) {
            Site::Configured(id) => {
                let provider = id.to_owned();
                self.remember_editor_source(&format!("catalog-action-{builtin}"));
                self.open_catalog_account(provider, window, cx);
            }
            Site::New => {
                if get_catalog_entry_by_id(builtin).is_none() {
                    return;
                }
                if self.start(Operation::AddBuiltin(builtin.to_owned()), cx) {
                    self.remember_editor_source(&format!("catalog-action-{builtin}"));
                    self.directory.pending = Some(builtin.to_owned());
                }
            }
            Site::Review { id, .. } => {
                let id = id.to_owned();
                self.switch_tab(CheckinTab::Providers, window, cx);
                self.directory.highlighted_provider_id = Some(id.clone());
                self.directory.highlighted_catalog_id = None;
                self.scroll.set_offset(Default::default());
                self.focus_control(&format!("provider-{id}"));
                self.provider_detail = Some(id);
            }
        }
    }

    fn open_catalog_account(
        &mut self,
        provider: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(row) = self
            .data()
            .and_then(|s| s.providers.iter().find(|p| p.id == provider))
        {
            self.edit(
                EditorKind::AddAccount(row.target.clone(), enrollment::Step::Method),
                window,
                cx,
            );
        }
    }

    pub(super) fn finish_catalog_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.operation.busy {
            return;
        }
        let Some(builtin) = self.directory.pending.take() else {
            return;
        };
        // 写入完成后必须等本机重读；不使用列表首项或名称猜测写入对象。
        if matches!(self.operation.result, Some(Ok(Outcome::Saved)))
            && let Site::Configured(id) = self.catalog_site(&builtin)
            && id == builtin
        {
            self.open_catalog_account(builtin, window, cx);
        } else {
            self.close_editor();
        }
    }

    fn clear_catalog_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::Focusable;
        self.directory.filter = Capability::All;
        self.directory.dialect = "all".to_owned();
        self.directory.only_configured = false;
        self.directory.only_favorites = false;
        self.directory
            .search
            .update(cx, |state, cx| state.set_value("", window, cx));
        window.focus(&self.directory.search.read(cx).focus_handle(cx), cx);
        cx.notify();
    }

    #[inline(never)]
    fn catalog_actions_bar(
        &self,
        probe_targets: Vec<CatalogProbeTarget>,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let state = &self.directory.sources_state;
        let source_count = state.sources.len();
        let sources_label = if source_count > 1 {
            if is_chinese(cx) {
                format!("目录源 ({source_count})")
            } else {
                format!("Sources ({source_count})")
            }
        } else {
            text(cx, "Sources", "目录源").to_owned()
        };
        let sources_btn = div()
            .id("catalog-sources-tip")
            .tooltip(flat_tooltip::flat(text(
                cx,
                "Manage read-only catalog sources",
                "管理只读目录源（默认仅内置目录，绝不后台联网）",
            )))
            .child(
                surface::outlined_button(
                    Button::new("catalog-sources-toggle")
                        .icon(IconName::Settings2)
                        .label(sources_label)
                        .accessibility_label(text(cx, "Manage catalog sources", "管理目录源"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_catalog_sources_panel(cx);
                        })),
                    false,
                    false,
                    cx,
                )
                .xsmall(),
            );

        let sync_label = if state.syncing {
            text(cx, "Checking…", "同步中…")
        } else {
            text(cx, "Check updates", "检查目录更新")
        };
        let sync_btn = surface::outlined_button(
            Button::new("catalog-sync-btn")
                .icon(IconName::RefreshCw)
                .label(sync_label)
                .accessibility_label(sync_label)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.trigger_catalog_sync(cx);
                })),
            state.syncing,
            state.syncing,
            cx,
        )
        .xsmall();

        let probe_btn = if state.probing {
            surface::outlined_button(
                Button::new("catalog-probe-cancel")
                    .icon(IconName::Close)
                    .label(text(cx, "Cancel probe", "取消探活"))
                    .accessibility_label(text(cx, "Cancel active probe", "取消当前探活"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.cancel_catalog_probe(cx);
                    })),
                false,
                false,
                cx,
            )
            .xsmall()
            .into_any_element()
        } else {
            let disabled = probe_targets.is_empty() || state.syncing;
            surface::outlined_button(
                Button::new("catalog-probe-filtered")
                    .icon(IconName::Globe)
                    .label(text(cx, "Probe filtered", "探活当前筛选"))
                    .accessibility_label(text(
                        cx,
                        "Probe currently filtered sites (read-only, no credentials)",
                        "只读探活当前筛选结果（不携带凭据）",
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.probe_catalog_filtered(probe_targets.clone(), cx);
                    })),
                disabled,
                false,
                cx,
            )
            .xsmall()
            .into_any_element()
        };

        div()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .child(sources_btn)
            .child(sync_btn)
            .child(probe_btn)
    }

    #[inline(never)]
    fn catalog_status_strip(
        &self,
        total_items: usize,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        let state = &self.directory.sources_state;
        let layers = theme::layers(cx);
        let mut items: Vec<gpui_kit::AnyElement> = Vec::new();

        if state.syncing {
            let msg = text(cx, "Syncing catalog sources…", "正在检查目录更新…");
            items.push(
                div()
                    .id("catalog-sync-status")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(msg)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(badge::icon_tag(
                        "catalog-sync-badge",
                        IconName::RefreshCw,
                        text(cx, "Syncing", "同步中"),
                        Tone::Info,
                        cx,
                    ))
                    .child(
                        div()
                            .text_size(theme::text_size(theme::META_SIZE))
                            .text_color(cx.theme().muted_foreground)
                            .child(msg),
                    )
                    .into_any_element(),
            );
        } else if let Some(report) = &state.last_sync_report {
            let ok_count = report.results.iter().filter(|r| r.error.is_none()).count();
            let fail_count = report.results.len().saturating_sub(ok_count);
            let total_sources = report.results.len();
            let kept_any = report.results.iter().any(|r| r.kept_previous_cache);
            let (tone, icon, tag_label, message) = if total_sources == 0 {
                (
                    Tone::Neutral,
                    IconName::Info,
                    text(cx, "No sources", "无启用源"),
                    text(
                        cx,
                        "All catalog sources are disabled. Showing built-in catalog.",
                        "所有目录源均已停用，当前仅展示内置目录。",
                    )
                    .to_owned(),
                )
            } else if fail_count == 0 {
                let msg = if is_chinese(cx) {
                    format!(
                        "已同步 {ok_count}/{total_sources} 个源 · 当前合并目录 {total_items} 家"
                    )
                } else {
                    format!(
                        "Synced {ok_count}/{total_sources} source{} · {total_items} catalog entries",
                        if total_sources == 1 { "" } else { "s" }
                    )
                };
                (
                    Tone::Success,
                    IconName::Check,
                    text(cx, "Synced", "已同步"),
                    msg,
                )
            } else {
                let first_err = report
                    .results
                    .iter()
                    .find_map(|r| {
                        r.error.as_deref().map(|err| {
                            format!(
                                "{}: {}",
                                redact_provider_feedback(&r.source_name),
                                redact_provider_feedback(err)
                            )
                        })
                    })
                    .unwrap_or_default();
                let fallback = if kept_any {
                    text(
                        cx,
                        "Kept previous cache and built-in catalog",
                        "已保留上次有效缓存与内置目录",
                    )
                } else {
                    text(cx, "Kept built-in catalog", "已保留内置目录")
                };
                let msg = if is_chinese(cx) {
                    format!(
                        "同步异常 {ok_count}/{total_sources}（{fail_count} 失败）：{first_err} · {fallback}"
                    )
                } else {
                    format!(
                        "Sync issue {ok_count}/{total_sources} ({fail_count} failed): {first_err} · {fallback}"
                    )
                };
                (
                    if ok_count > 0 {
                        Tone::Warning
                    } else {
                        Tone::Danger
                    },
                    if ok_count > 0 {
                        IconName::TriangleAlert
                    } else {
                        IconName::CircleAlert
                    },
                    text(cx, "Sync issue", "同步异常"),
                    msg,
                )
            };
            items.push(
                div()
                    .id("catalog-sync-status")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(message.clone())
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(badge::icon_tag(
                        "catalog-sync-badge",
                        icon,
                        tag_label,
                        tone,
                        cx,
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .text_size(theme::text_size(theme::META_SIZE))
                            .text_color(cx.theme().muted_foreground)
                            .child(message),
                    )
                    .into_any_element(),
            );
        } else if let Some(err) = &state.last_error {
            let safe = redact_provider_feedback(err);
            let msg = format!(
                "{safe} · {}",
                text(
                    cx,
                    "Kept previous cache and built-in catalog",
                    "已保留上次有效缓存与内置目录",
                )
            );
            items.push(
                div()
                    .id("catalog-sync-status")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(msg.clone())
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(badge::icon_tag(
                        "catalog-sync-badge",
                        IconName::CircleAlert,
                        text(cx, "Sync failed", "同步失败"),
                        Tone::Danger,
                        cx,
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .text_size(theme::text_size(theme::META_SIZE))
                            .text_color(cx.theme().muted_foreground)
                            .child(msg),
                    )
                    .into_any_element(),
            );
        }

        if state.probing {
            let msg = text(
                cx,
                "Probing currently filtered sites (read-only GET, no credentials)…",
                "正在只读探活当前筛选站点（仅 GET，不携带凭据）…",
            );
            items.push(
                div()
                    .id("catalog-probe-summary")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(msg)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(badge::icon_tag(
                        "catalog-probe-summary-badge",
                        IconName::Globe,
                        text(cx, "Probing", "探活中"),
                        Tone::Info,
                        cx,
                    ))
                    .child(
                        div()
                            .text_size(theme::text_size(theme::META_SIZE))
                            .text_color(cx.theme().muted_foreground)
                            .child(msg),
                    )
                    .into_any_element(),
            );
        } else if let Some(report) = &self.directory.last_probe_report {
            let online = report
                .results
                .iter()
                .filter(|r| r.status == CatalogProbeStatus::Online)
                .count();
            let needs_verify = report
                .results
                .iter()
                .filter(|r| r.status == CatalogProbeStatus::NeedsManualVerification)
                .count();
            let unreachable = report
                .results
                .iter()
                .filter(|r| r.status == CatalogProbeStatus::Unreachable)
                .count();
            let skipped = report.skipped_count;
            let prefix = if report.cancelled {
                text(cx, "Cancelled · ", "已取消 · ")
            } else {
                ""
            };
            let msg = if is_chinese(cx) {
                format!(
                    "{prefix}在线 {online} · 需人工验证 {needs_verify} · 不可达 {unreachable} · 已跳过 {skipped}"
                )
            } else {
                format!(
                    "{prefix}Online {online} · Needs verification {needs_verify} · Unreachable {unreachable} · Skipped {skipped}"
                )
            };
            let (tone, icon, badge_text) = if report.cancelled {
                (
                    Tone::Warning,
                    IconName::TriangleAlert,
                    text(cx, "Probe cancelled", "已取消探活"),
                )
            } else if unreachable > 0 || needs_verify > 0 {
                (
                    Tone::Warning,
                    IconName::TriangleAlert,
                    text(cx, "Probe complete", "探活完成"),
                )
            } else {
                (
                    Tone::Success,
                    IconName::Check,
                    text(cx, "Probe complete", "探活完成"),
                )
            };
            items.push(
                div()
                    .id("catalog-probe-summary")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(msg.clone())
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(badge::icon_tag(
                        "catalog-probe-summary-badge",
                        icon,
                        badge_text,
                        tone,
                        cx,
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .font_features(theme::tabular_figures())
                            .text_size(theme::text_size(theme::META_SIZE))
                            .text_color(cx.theme().muted_foreground)
                            .child(msg),
                    )
                    .into_any_element(),
            );
        }

        if items.is_empty() {
            return None;
        }
        let mut bar = div()
            .w_full()
            .min_w_0()
            .px(px(12.))
            .py(px(8.))
            .rounded(px(theme::INPUT_RADIUS))
            .bg(layers.well.color())
            .border_1()
            .border_color(layers.divider.color())
            .flex()
            .flex_col()
            .gap(px(6.));
        for el in items {
            bar = bar.child(el);
        }
        Some(bar.into_any_element())
    }

    #[inline(never)]
    fn catalog_sources_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let layers = theme::layers(cx);
        let state = &self.directory.sources_state;
        let syncing = state.syncing;

        let header = div()
            .flex()
            .flex_wrap()
            .items_start()
            .justify_between()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(theme::text_size(theme::BODY_SIZE))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(text(cx, "Catalog sources", "目录源管理")),
                    )
                    .child(
                        div()
                            .text_size(theme::text_size(theme::META_SIZE))
                            .text_color(cx.theme().muted_foreground)
                            .child(text(
                                cx,
                                "Read-only HTTPS JSON · Manual sync only · Local providers and credentials are never modified.",
                                "仅只读 HTTPS JSON · 仅手动同步 · 同步或移除源绝不影响本地已保存提供商与凭据。",
                            )),
                    ),
            )
            .child(semantics::ghost_button(
                Button::new("catalog-sources-close")
                    .icon(IconName::Close)
                    .accessibility_label(text(cx, "Close sources panel", "关闭目录源面板"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.directory.sources_open = false;
                        this.directory.source_error = None;
                        cx.notify();
                    })),
                false,
                false,
                cx,
            ));

        let mut list = div().flex().flex_col().gap(px(6.)).w_full().min_w_0();
        for source in &state.sources {
            let source_id = source.id.clone();
            let toggle_id = source_id.clone();
            let remove_id = source_id.clone();
            let next_enabled = !source.enabled;
            let cache_meta = state.caches.iter().find(|c| c.source_id == source.id);
            let sync_err = state
                .last_sync_report
                .as_ref()
                .and_then(|rep| rep.results.iter().find(|r| r.source_id == source.id))
                .and_then(|res| {
                    res.error
                        .as_deref()
                        .map(|err| (err, res.kept_previous_cache))
                });
            let name_display = display_source_name(source, cx);
            let url_display = redact_provider_feedback(&source.url);

            let mut meta_line = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_size(theme::text_size(theme::META_SIZE + 1.))
                        .child(name_display),
                )
                .child(badge::tag(
                    format!("catalog-source-kind-{source_id}"),
                    if source.is_official {
                        text(cx, "Official", "官方")
                    } else {
                        text(cx, "Custom", "自定义")
                    },
                    if source.is_official {
                        Tone::Info
                    } else {
                        Tone::Neutral
                    },
                    cx,
                ));
            if let Some(meta) = cache_meta {
                let cache_text = if is_chinese(cx) {
                    format!(
                        "缓存 {} 家 · {}",
                        meta.provider_count,
                        format_catalog_timestamp(&meta.updated_at)
                    )
                } else {
                    format!(
                        "{} cached · {}",
                        meta.provider_count,
                        format_catalog_timestamp(&meta.updated_at)
                    )
                };
                meta_line = meta_line.child(
                    div()
                        .font_features(theme::tabular_figures())
                        .text_size(theme::text_size(theme::META_SIZE))
                        .text_color(cx.theme().muted_foreground)
                        .child(cache_text),
                );
            }

            let mut left = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(meta_line)
                .child(
                    div()
                        .id(format!("catalog-source-url-{source_id}"))
                        .min_w_0()
                        .truncate()
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_size(theme::text_size(theme::META_SIZE))
                        .text_color(cx.theme().muted_foreground)
                        .tooltip(flat_tooltip::flat(url_display.clone()))
                        .child(url_display),
                );
            if let Some((err, kept)) = sync_err {
                let note = if kept {
                    text(cx, "kept previous cache", "已保留上次缓存")
                } else {
                    text(cx, "no cache saved", "未写入缓存")
                };
                left = left.child(
                    div()
                        .text_size(theme::text_size(theme::META_SIZE))
                        .text_color(theme::tone_colors(Tone::Danger, cx.theme().mode).ink)
                        .child(format!("{} · {note}", redact_provider_feedback(err))),
                );
            }

            let mut actions = div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(badge::filter_chip(
                    Button::new(format!("catalog-source-toggle-{source_id}"))
                        .label(if source.enabled {
                            text(cx, "Enabled", "已启用")
                        } else {
                            text(cx, "Disabled", "已停用")
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_catalog_source_enabled(&toggle_id, next_enabled, cx);
                        })),
                    source.enabled,
                    syncing,
                    cx,
                ));
            if !source.is_official {
                actions = actions.child(semantics::ghost_button(
                    Button::new(format!("catalog-source-remove-{source_id}"))
                        .icon(IconName::Close)
                        .label(text(cx, "Remove", "移除"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.remove_custom_catalog_source(&remove_id, cx);
                        })),
                    syncing,
                    false,
                    cx,
                ));
            }

            list = list.child(
                div()
                    .id(format!("catalog-source-row-{source_id}"))
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(theme::INPUT_RADIUS))
                    .bg(layers.well.color())
                    .border_1()
                    .border_color(layers.divider.color())
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(left)
                    .child(actions),
            );
        }

        let mut form = div()
            .pt(px(8.))
            .border_t_1()
            .border_color(layers.divider.color())
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .text_size(theme::text_size(theme::META_SIZE))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(text(
                        cx,
                        "Add custom HTTPS source",
                        "添加自定义 HTTPS 目录源",
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .w_full()
                    .min_w_0()
                    .child(
                        div().w(px(180.)).max_w_full().flex_shrink_0().child(
                            Input::new(&self.directory.source_name)
                                .id("catalog-source-name-input")
                                .disabled(syncing)
                                .aria_label(source_name_placeholder(cx)),
                        ),
                    )
                    .child(
                        div().flex_1().min_w(px(220.)).max_w_full().child(
                            Input::new(&self.directory.source_url)
                                .id("catalog-source-url-input")
                                .disabled(syncing)
                                .aria_label(source_url_placeholder(cx)),
                        ),
                    )
                    .child(surface::outlined_button(
                        Button::new("catalog-source-add-btn")
                            .icon(IconName::Plus)
                            .label(text(cx, "Add source", "添加源"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_custom_catalog_source(window, cx);
                            })),
                        syncing,
                        false,
                        cx,
                    )),
            );
        if let Some(err) = &self.directory.source_error {
            let safe = redact_provider_feedback(err);
            form = form.child(
                div()
                    .id("catalog-source-error")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(safe.clone())
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(badge::icon_tag(
                        "catalog-source-error-badge",
                        IconName::CircleAlert,
                        text(cx, "Invalid source", "源校验未通过"),
                        Tone::Danger,
                        cx,
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .text_size(theme::text_size(theme::META_SIZE))
                            .text_color(theme::tone_colors(Tone::Danger, cx.theme().mode).ink)
                            .child(safe),
                    ),
            );
        }

        div()
            .id("catalog-sources-panel")
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(text(cx, "Catalog sources management", "目录源管理"))
            .w_full()
            .min_w_0()
            .p(px(12.))
            .rounded(px(theme::PANEL_RADIUS))
            .bg(layers.sheet_solid.color())
            .border_1()
            .border_color(layers.divider.color())
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(header)
            .child(list)
            .child(form)
    }

    #[inline(never)]
    fn catalog_toolbar(
        &self,
        items: &[MergedCatalogItem],
        configured_count: usize,
        favorites_count: usize,
        show_clear: bool,
        pending: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let cfg_label = if is_chinese(cx) {
            format!("已配置 {configured_count}")
        } else {
            format!("Configured {configured_count}")
        };
        let fav_label = if is_chinese(cx) {
            format!("收藏 {favorites_count}")
        } else {
            format!("Favorites {favorites_count}")
        };
        // 第 1 行：高频「已配置 / 收藏」紧跟「全部方言」置前常显，各方言芯片可在同一单行内横滚。
        let mut dialects = div()
            .id("catalog-dialect-strip")
            .flex_1()
            .min_w_0()
            .overflow_x_scroll()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(badge::filter_chip(
                Button::new("catalog-dialect-all")
                    .label(text(cx, "All dialects", "全部方言"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.directory.dialect = "all".to_owned();
                        cx.notify();
                    })),
                self.directory.dialect == "all",
                pending,
                cx,
            ))
            .child(badge::filter_chip(
                Button::new("catalog-filter-configured")
                    .label(cfg_label)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.directory.only_configured = !this.directory.only_configured;
                        cx.notify();
                    })),
                self.directory.only_configured,
                pending,
                cx,
            ))
            .child(badge::filter_chip(
                Button::new("catalog-filter-favorites")
                    .icon(if self.directory.only_favorites {
                        IconName::StarFill
                    } else {
                        IconName::Star
                    })
                    .label(fav_label)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.directory.only_favorites = !this.directory.only_favorites;
                        cx.notify();
                    })),
                self.directory.only_favorites,
                pending,
                cx,
            ));
        for (key, count) in available_dialects(items) {
            let label = format!("{} {count}", dialect_label(key, cx));
            let key_owned = key.to_owned();
            dialects = dialects.child(badge::filter_chip(
                Button::new(format!("catalog-dialect-{key}"))
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.directory.dialect = key_owned.clone();
                        cx.notify();
                    })),
                self.directory.dialect == key,
                pending,
                cx,
            ));
        }
        let view_toggle = div().flex_shrink_0().child(
            page_header::capsule(cx)
                .child(semantics::tab(
                    Button::new("catalog-view-grid")
                        .ghost()
                        .icon(gpui_kit::assets::IconName::LayoutGrid)
                        .label(text(cx, "Cards", "卡片"))
                        .accessibility_label(text(cx, "Card grid view", "卡片网格视图"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.set_catalog_view(CheckinCatalogView::Grid, cx);
                        })),
                    self.directory.view == CheckinCatalogView::Grid,
                    pending,
                    cx,
                ))
                .child(semantics::tab(
                    Button::new("catalog-view-table")
                        .ghost()
                        .icon(gpui_kit::assets::IconName::Table)
                        .label(text(cx, "Table", "表格"))
                        .accessibility_label(text(cx, "Compact table view", "紧凑表格视图"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.set_catalog_view(CheckinCatalogView::Table, cx);
                        })),
                    self.directory.view == CheckinCatalogView::Table,
                    pending,
                    cx,
                )),
        );
        let dialect_row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .w_full()
            .min_w_0()
            .child(dialects)
            .child(view_toggle);

        // 第 2 行：能力筛选、清除筛选及搜索输入框（搜索框置末以保证按 Tab 直达首条操作）。
        let mut filter_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .w_full()
            .min_w_0();
        for (capability, id, en, zh) in FILTERS {
            filter_row = filter_row.child(badge::filter_chip(
                Button::new(format!("catalog-filter-{id}"))
                    .label(text(cx, en, zh))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.directory.filter = capability;
                        cx.notify();
                    })),
                self.directory.filter == capability,
                pending,
                cx,
            ));
        }
        if show_clear {
            filter_row = filter_row.child(semantics::ghost_button(
                Button::new("catalog-clear")
                    .label(text(cx, "Clear filters", "清除筛选"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.clear_catalog_filters(window, cx);
                    })),
                pending,
                false,
                cx,
            ));
        }
        filter_row = filter_row.child(badge::search_field(
            Input::new(&self.directory.search)
                .id("catalog-search")
                .disabled(pending)
                .aria_label(placeholder(cx)),
            cx,
        ));
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .w_full()
            .min_w_0()
            .child(dialect_row)
            .child(filter_row)
    }

    #[inline(never)]
    pub(super) fn builtin_catalog(
        &self,
        viewport_width: Pixels,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let items = self.directory.catalog_items();
        let total = items.len();
        let declared = items.iter().filter(|i| i.provider.supports_checkin).count();
        let issues = items
            .iter()
            .filter(|i| i.provider.supports_checkin && i.provider.checkin_bugged)
            .count();
        let configured_count = items
            .iter()
            .filter(|i| !matches!(self.catalog_site(&i.provider.id), Site::New))
            .count();
        let favorites_count = items
            .iter()
            .filter(|i| self.directory.is_favorite(&i.provider.id))
            .count();
        let query = self.directory.search.read(cx).value().trim().to_lowercase();
        let active_filters = self.directory.has_active_filters(&query);
        let pending = self.directory.pending.is_some();

        let mut matched: Vec<(&MergedCatalogItem, bool, bool)> = items
            .iter()
            .filter_map(|item| {
                let p = &item.provider;
                let site = self.catalog_site(&p.id);
                let is_configured = !matches!(site, Site::New);
                let is_fav = self.directory.is_favorite(&p.id);
                let dialect_ok =
                    self.directory.dialect == "all" || dialect_key(p) == self.directory.dialect;
                let ok = self.directory.filter.matches(p)
                    && dialect_ok
                    && (!self.directory.only_configured || is_configured)
                    && (!self.directory.only_favorites || is_fav)
                    && matches_search(p, &query);
                ok.then_some((item, is_configured, is_fav))
            })
            .collect();
        // 已配置与收藏站点自动置顶，同层保持目录原始顺序。
        matched.sort_by_key(|(_, is_configured, is_fav)| (!*is_configured, !*is_fav));
        let shown = matched.len();
        let probe_targets: Vec<CatalogProbeTarget> = matched
            .iter()
            .filter_map(|(item, _, _)| CatalogProbeTarget::from_catalog_entry(&item.entry))
            .collect();

        let summary = if is_chinese(cx) {
            if active_filters {
                format!(
                    "内置提供商 {total} 家（当前显示 {shown} 家），{declared} 家声明支持签到，{issues} 家有已知异常。目录声明未经实测。"
                )
            } else {
                format!(
                    "内置提供商 {total} 家，{declared} 家声明支持签到，其中 {issues} 家有已知异常。目录声明未经实测。"
                )
            }
        } else if active_filters {
            format!(
                "{shown} of {total} providers shown · {declared} declare check-in · {issues} known issue{} · Catalog claims, not verified",
                if issues == 1 { "" } else { "s" }
            )
        } else {
            format!(
                "{total} providers · {declared} declare check-in · {issues} known issue{} · Catalog claims, not verified",
                if issues == 1 { "" } else { "s" }
            )
        };

        let avail = (f32::from(viewport_width)
            - theme::sidebar_width(viewport_width)
            - 2. * theme::content_padding(viewport_width)
            - theme::SHEET_EDGE)
            .max(0.);
        let scale = f32::from(cx.theme().font_size) / theme::BODY_SIZE;
        let min_card = 300. * scale;
        let cols = (((avail + 12.) / (min_card + 12.)).floor() as usize).clamp(1, 4) as u16;
        let listing = if matched.is_empty() {
            let clear = semantics::ghost_button(
                Button::new("catalog-clear")
                    .label(text(cx, "Clear filters", "清除筛选"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.clear_catalog_filters(window, cx);
                    })),
                pending,
                false,
                cx,
            );
            div()
                .w_full()
                .child(
                    badge::empty_panel(
                        "catalog-empty",
                        IconName::Search,
                        text(cx, "No providers match.", "没有匹配的提供商。"),
                        text(
                            cx,
                            "Try another name, alias, tag, dialect or capability filter.",
                            "试试其他名称、别名、标签、协议方言或能力筛选。",
                        ),
                        Some(clear.into_any_element()),
                        cx,
                    )
                    .test_support(),
                )
                .into_any_element()
        } else if self.directory.view == CheckinCatalogView::Table {
            let wide = viewport_width >= theme::data_row_height(1180., cx);
            self.catalog_table(matched, wide, cx).into_any_element()
        } else {
            let mut grid = div().grid().grid_cols(cols).gap(px(12.)).w_full();
            for (item, _, _) in matched {
                grid = grid.child(self.catalog_card(item, cx));
            }
            grid.into_any_element()
        };

        let status_strip = self.catalog_status_strip(total, cx);
        let sources_panel = self
            .directory
            .sources_open
            .then(|| self.catalog_sources_panel(cx));

        let layers = theme::layers(cx);
        let controls = surface::surface_card(cx)
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(14.))
            .py(px(10.))
            .w_full()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .w_full()
                    .min_w_0()
                    .child(
                        div()
                            .id("catalog-summary")
                            .test_support()
                            .flex_1()
                            .min_w(px(160.))
                            .truncate()
                            .role(gpui_kit::Role::Label)
                            .aria_label(summary.clone())
                            .tooltip(flat_tooltip::flat(summary.clone()))
                            .text_size(theme::text_size(theme::META_SIZE))
                            .text_color(cx.theme().muted_foreground)
                            .child(summary),
                    )
                    .child(self.catalog_actions_bar(probe_targets, cx)),
            )
            .children(status_strip)
            .children(sources_panel)
            .child(
                div()
                    .pt(px(8.))
                    .border_t_1()
                    .border_color(layers.divider.color())
                    .w_full()
                    .min_w_0()
                    .child(self.catalog_toolbar(
                        items,
                        configured_count,
                        favorites_count,
                        active_filters && shown > 0,
                        pending,
                        cx,
                    )),
            );

        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .flex_shrink_0()
            .min_w_0()
            .child(controls)
            .child(listing)
    }

    fn site_action_control(
        &self,
        p: &BuiltinProvider,
        site: &Site<'_>,
        status_label: &str,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let id = p.id.clone();
        let review = matches!(site, Site::Review { .. });
        let remote_only = matches!(site, Site::New) && get_catalog_entry_by_id(&p.id).is_none();
        if remote_only {
            div()
                .id(format!("catalog-action-tip-{}", p.id))
                .tooltip(flat_tooltip::flat(text(
                    cx,
                    "Remote catalog preview only. Add this site manually as a custom provider.",
                    "远端目录预览条目，请通过添加自定义提供商接入。",
                )))
                .child(surface::outlined_button(
                    Button::new(format!("catalog-action-{}", p.id))
                        .label(text(cx, "Preview only", "仅预览"))
                        .accessibility_label(format!(
                            "{} · {status_label} · {} · {}",
                            text(cx, "Preview only", "仅预览"),
                            p.name,
                            p.domain
                        )),
                    true,
                    false,
                    cx,
                ))
                .into_any_element()
        } else if review {
            surface::outlined_button(
                Button::new(format!("catalog-review-{}", p.id))
                    .label(text(cx, "View providers", "查看提供商"))
                    .accessibility_label(format!("{status_label} · {}", p.name))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.choose_site(&id, window, cx)),
                    ),
                self.operation.busy,
                false,
                cx,
            )
            .into_any_element()
        } else {
            let key = format!("catalog-action-{}", p.id);
            self.origin_control(
                &key,
                surface::outlined_button(
                    Button::new(key.clone())
                        .label(text(cx, "Add account", "添加账户"))
                        .accessibility_label(format!("{status_label} · {} · {}", p.name, p.domain))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.choose_site(&id, window, cx)
                        })),
                    self.operation.busy,
                    false,
                    cx,
                ),
            )
            .into_any_element()
        }
    }

    fn favorite_button(
        &self,
        p: &BuiltinProvider,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = p.id.clone();
        let fav = self.directory.is_favorite(&p.id);
        let label = if fav {
            text(cx, "Remove from favorites", "取消收藏")
        } else {
            text(cx, "Add to favorites", "收藏站点")
        };
        div()
            .id(format!("catalog-fav-tip-{}", p.id))
            .tooltip(flat_tooltip::flat(label))
            .child(semantics::ghost_button(
                Button::new(format!("catalog-fav-{}", p.id))
                    .icon(if fav {
                        IconName::StarFill
                    } else {
                        IconName::Star
                    })
                    .accessibility_label(format!("{label} · {}", p.name))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_favorite(&id, cx);
                    })),
                self.operation.busy,
                false,
                cx,
            ))
    }

    fn detail_button(
        &self,
        p: &BuiltinProvider,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = p.id.clone();
        let key = format!("catalog-detail-{}", p.id);
        let origin = key.clone();
        self.origin_control(
            &key,
            semantics::ghost_button(
                Button::new(key.clone())
                    .icon(IconName::ChevronRight)
                    .label(text(cx, "Details", "详情"))
                    .accessibility_label(format!("{} · {}", text(cx, "Details", "详情"), p.name))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_catalog_drawer(&id, origin.clone(), window, cx);
                    })),
                false,
                false,
                cx,
            ),
        )
    }

    #[inline(never)]
    fn catalog_card(
        &self,
        item: &MergedCatalogItem,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = &item.provider;
        let open_id = p.id.clone();
        let site = self.catalog_site(&p.id);
        let effective_origin = if matches!(site, Site::New) {
            item.origin
        } else {
            CatalogEntryOrigin::Local
        };
        let accounts = match &site {
            Site::Configured(id) => account_count(self.data(), id),
            _ => 0,
        };
        let (status_text, status_tone, status_icon) = local_status(&site, accounts, cx);
        let probe = self.catalog_probe_result(&p.id);
        let layers = theme::layers(cx);
        let hover_border = layers.stroke_strong.color();
        let badge_colors = theme::catalog_badge::catalog_badge(&p.id, &p.name, cx);
        let d_key = dialect_key(p);
        let d_label = dialect_label(d_key, cx);
        let fav = self.directory.is_favorite(&p.id);

        let action_control = self.site_action_control(p, &site, &status_text, cx);
        let fav_btn = self.favorite_button(p, cx);
        let detail_btn = self.detail_button(p, cx);
        let detail_origin = format!("catalog-detail-{}", p.id);

        let header = div()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(8.))
            .child(
                div()
                    .id(format!("catalog-open-{}", p.id))
                    .tab_stop(false)
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_catalog_drawer(&open_id, detail_origin.clone(), window, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .size(theme::text_size(36.))
                            .rounded(px(8.))
                            .bg(badge_colors.bg)
                            .border_1()
                            .border_color(badge_colors.edge)
                            .text_color(badge_colors.ink)
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(theme::catalog_badge::badge_initials(&p.name)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .id(format!("catalog-name-{}", p.id))
                                    .min_w_0()
                                    .truncate()
                                    .text_size(theme::text_size(theme::BODY_SIZE + 1.))
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .tooltip(flat_tooltip::flat(p.name.clone()))
                                    .child(p.name.clone()),
                            )
                            .child(
                                div()
                                    .id(format!("catalog-domain-{}", p.id))
                                    .min_w_0()
                                    .truncate()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_size(theme::text_size(theme::META_SIZE))
                                    .text_color(cx.theme().muted_foreground)
                                    .tooltip(flat_tooltip::flat(p.domain.clone()))
                                    .child(p.domain.clone()),
                            ),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(action_control)
                    .child(fav_btn),
            );

        // 中部标签仅渲染单次能力与方言声明，底栏只展示本机配置状态与账户数，杜绝重复文案。
        let mut tags = div().flex().flex_wrap().items_center().gap(px(4.));
        if p.checkin_bugged {
            tags = tags.child(badge::icon_tag(
                format!("catalog-cap-checkin-{}", p.id),
                IconName::TriangleAlert,
                text(cx, "Known issue", "签到异常"),
                Tone::Warning,
                cx,
            ));
        } else if !p.supports_checkin {
            tags = tags.child(badge::icon_tag(
                format!("catalog-cap-checkin-{}", p.id),
                IconName::Ban,
                text(cx, "Balance only", "仅余额"),
                Tone::Neutral,
                cx,
            ));
        } else {
            tags = tags.child(badge::icon_tag(
                format!("catalog-cap-checkin-{}", p.id),
                IconName::Check,
                text(cx, "Check-in", "支持签到"),
                Tone::Success,
                cx,
            ));
        }
        if d_key != "unspecified" {
            tags = tags.child(badge::tag(
                format!("catalog-dialect-tag-{}", p.id),
                d_label,
                Tone::Neutral,
                cx,
            ));
        }
        if p.cdk_config.is_some() && d_key != "cdk" {
            tags = tags.child(badge::tag(
                format!("catalog-cap-cdk-{}", p.id),
                "CDK",
                Tone::Info,
                cx,
            ));
        }
        if let Some((short_label, reason)) = verification_badge(p, cx) {
            tags = tags.child(
                badge::icon_tag(
                    format!("catalog-cap-verify-{}", p.id),
                    IconName::TriangleAlert,
                    short_label,
                    Tone::Warning,
                    cx,
                )
                .tooltip(flat_tooltip::flat(reason)),
            );
        }
        if let Some(origin_short) = short_origin_label(effective_origin, cx) {
            let (origin_full, origin_tone, origin_icon) = origin_meta(effective_origin, cx);
            tags = tags.child(
                badge::icon_tag(
                    format!("catalog-origin-{}", p.id),
                    origin_icon,
                    origin_short,
                    origin_tone,
                    cx,
                )
                .tooltip(flat_tooltip::flat(origin_full)),
            );
        }
        if probe.status != CatalogProbeStatus::Unchecked {
            let (probe_label, probe_tone, probe_icon) = probe_status_meta(probe.status, cx);
            tags = tags.child(
                badge::icon_tag(
                    format!("catalog-probe-{}", p.id),
                    probe_icon,
                    probe_label,
                    probe_tone,
                    cx,
                )
                .test_support()
                .tooltip(flat_tooltip::flat(probe_tooltip(&probe, cx))),
            );
        }

        let body = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(tags)
            .when(!p.description.is_empty(), |col| {
                col.child(
                    div()
                        .id(format!("catalog-desc-{}", p.id))
                        .min_w_0()
                        .w_full()
                        .line_height(relative(1.45))
                        .text_size(theme::text_size(theme::META_SIZE))
                        .text_color(cx.theme().muted_foreground)
                        .tooltip(flat_tooltip::flat(p.description.clone()))
                        .child(p.description.clone()),
                )
            });

        let footer_locate = match (&site, self.tab) {
            (Site::Configured(provider_id), CheckinTab::Providers) => {
                let target = (*provider_id).to_owned();
                Some(
                    semantics::ghost_button(
                        Button::new(format!("catalog-locate-provider-{}", p.id))
                            .icon(IconName::ArrowUp)
                            .label(text(cx, "Locate", "定位已配"))
                            .accessibility_label(format!(
                                "{} · {}",
                                text(cx, "Locate configured provider", "定位到上方已配站点"),
                                p.name
                            ))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.locate_configured_provider(&target, cx);
                            })),
                        false,
                        false,
                        cx,
                    )
                    .into_any_element(),
                )
            }
            _ => None,
        };
        let footer = div()
            .pt(px(8.))
            .border_t_1()
            .border_color(layers.divider.color())
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(6.))
            .child(badge::icon_tag(
                format!("catalog-state-{}", p.id),
                status_icon,
                status_text.clone(),
                status_tone,
                cx,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .children(footer_locate)
                    .child(detail_btn),
            );

        let mut aria_parts = vec![p.name.clone(), p.domain.clone()];
        if p.checkin_bugged {
            aria_parts.push(text(cx, "Known issue", "签到异常").to_owned());
        } else if p.supports_checkin {
            aria_parts.push(text(cx, "Check-in", "支持签到").to_owned());
        } else {
            aria_parts.push(text(cx, "Balance only", "仅余额").to_owned());
        }
        if d_key != "unspecified" {
            aria_parts.push(d_label.to_owned());
        }
        if p.cdk_config.is_some() {
            aria_parts.push("CDK".to_owned());
        }
        if let Some((short_label, _)) = verification_badge(p, cx) {
            aria_parts.push(short_label.to_owned());
        }
        if let Some(origin_short) = short_origin_label(effective_origin, cx) {
            aria_parts.push(origin_short.to_owned());
        }
        if probe.status != CatalogProbeStatus::Unchecked {
            aria_parts.push(probe_status_meta(probe.status, cx).0.to_owned());
        }
        if fav {
            aria_parts.push(text(cx, "Favorite", "已收藏").to_owned());
        }
        let highlighted = self.directory.highlighted_catalog_id.as_deref() == Some(&p.id);
        if highlighted {
            aria_parts.push(text(cx, "Highlighted", "已定位高亮").to_owned());
        }
        aria_parts.push(status_text);

        div()
            .id(format!("catalog-{}", p.id))
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(aria_parts.join(" · "))
            .relative()
            .w_full()
            .h_full()
            .min_w_0()
            .flex()
            .flex_col()
            .justify_between()
            .gap(px(8.))
            .px(px(14.))
            .py(px(12.))
            .rounded(px(theme::PANEL_RADIUS))
            .bg(layers.sheet_solid.color())
            .border_1()
            .border_color(if highlighted {
                cx.theme().primary
            } else {
                layers.divider.color()
            })
            .when(!highlighted, |card| {
                card.hover(move |style| style.border_color(hover_border))
            })
            .when(highlighted, |card| {
                card.child(
                    div()
                        .id(format!("catalog-highlight-bar-{}", p.id))
                        .test_support()
                        .absolute()
                        .left(px(0.))
                        .top(px(10.))
                        .bottom(px(10.))
                        .w(px(3.))
                        .rounded(px(1.5))
                        .bg(cx.theme().primary),
                )
            })
            .child(header)
            .child(body)
            .child(footer)
    }

    #[inline(never)]
    fn catalog_table(
        &self,
        rows: Vec<(&MergedCatalogItem, bool, bool)>,
        wide: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let layers = theme::layers(cx);
        let mut table = div()
            .id("catalog-table")
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(text(cx, "Provider catalog table", "提供商目录表格"))
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .rounded(px(theme::PANEL_RADIUS))
            .bg(layers.sheet_solid.color())
            .border_1()
            .border_color(layers.divider.color())
            .flex()
            .flex_col();

        let header = div()
            .w_full()
            .px(px(12.))
            .py(px(8.))
            .border_b_1()
            .border_color(layers.divider.color())
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(theme::text_size(theme::META_SIZE))
            .text_color(cx.theme().muted_foreground)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(text(cx, "Provider", "提供商")),
            )
            .when(wide, |row| {
                row.child(
                    div()
                        .w(px(120.))
                        .flex_shrink_0()
                        .child(text(cx, "Dialect", "方言")),
                )
                .child(
                    div()
                        .w(px(160.))
                        .flex_shrink_0()
                        .child(text(cx, "Capabilities", "能力")),
                )
            })
            .child(
                div()
                    .w(px(140.))
                    .flex_shrink_0()
                    .child(text(cx, "Status", "状态")),
            )
            .child(
                div()
                    .w(px(if wide { 196. } else { 148. }))
                    .flex_shrink_0()
                    .child(text(cx, "Actions", "操作")),
            );
        table = table.child(header);

        for (index, (item, _, _)) in rows.into_iter().enumerate() {
            let p = &item.provider;
            let open_id = p.id.clone();
            let site = self.catalog_site(&p.id);
            let effective_origin = if matches!(site, Site::New) {
                item.origin
            } else {
                CatalogEntryOrigin::Local
            };
            let accounts = match &site {
                Site::Configured(id) => account_count(self.data(), id),
                _ => 0,
            };
            let (status_text, status_tone, status_icon) = local_status(&site, accounts, cx);
            let probe = self.catalog_probe_result(&p.id);
            let badge_colors = theme::catalog_badge::catalog_badge(&p.id, &p.name, cx);
            let d_key = dialect_key(p);
            let d_label = dialect_label(d_key, cx);
            let cap_label = if p.checkin_bugged {
                (
                    IconName::TriangleAlert,
                    text(cx, "Known issue", "签到异常"),
                    Tone::Warning,
                )
            } else if !p.supports_checkin {
                (
                    IconName::Ban,
                    text(cx, "Balance only", "仅余额"),
                    Tone::Neutral,
                )
            } else {
                (
                    IconName::Check,
                    text(cx, "Check-in", "支持签到"),
                    Tone::Success,
                )
            };
            let detail_origin = format!("catalog-detail-{}", p.id);
            let row_highlighted = self.directory.highlighted_catalog_id.as_deref() == Some(&p.id);
            let mut row = div()
                .id(format!("catalog-row-{}", p.id))
                .test_support()
                .relative()
                .w_full()
                .min_w_0()
                .px(px(12.))
                .py(px(8.))
                .flex()
                .items_center()
                .gap(px(8.))
                .when(row_highlighted, |r| {
                    r.bg(theme::tab_colors(cx).hover).child(
                        div()
                            .id(format!("catalog-row-highlight-bar-{}", p.id))
                            .test_support()
                            .absolute()
                            .left(px(0.))
                            .top(px(6.))
                            .bottom(px(6.))
                            .w(px(3.))
                            .rounded(px(1.5))
                            .bg(cx.theme().primary),
                    )
                });
            if index > 0 {
                row = row.border_t_1().border_color(layers.divider.color());
            }
            let identity = div()
                .id(format!("catalog-row-open-{}", p.id))
                .tab_stop(false)
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(8.))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_catalog_drawer(&open_id, detail_origin.clone(), window, cx);
                }))
                .child(
                    div()
                        .flex_shrink_0()
                        .size(theme::text_size(28.))
                        .rounded(px(6.))
                        .bg(badge_colors.bg)
                        .border_1()
                        .border_color(badge_colors.edge)
                        .text_color(badge_colors.ink)
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(theme::catalog_badge::badge_initials(&p.name)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .child(p.name.clone()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_size(theme::text_size(theme::META_SIZE))
                                .text_color(cx.theme().muted_foreground)
                                .child(if wide {
                                    p.domain.clone()
                                } else {
                                    format!("{} · {d_label}", p.domain)
                                }),
                        ),
                );
            let mut status_cell = div()
                .w(px(140.))
                .flex_shrink_0()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(4.))
                .child(badge::icon_tag(
                    format!("catalog-row-state-{}", p.id),
                    status_icon,
                    status_text.clone(),
                    status_tone,
                    cx,
                ));
            if let Some(origin_short) = short_origin_label(effective_origin, cx) {
                let (origin_full, origin_tone, origin_icon) = origin_meta(effective_origin, cx);
                status_cell = status_cell.child(
                    badge::icon_tag(
                        format!("catalog-row-origin-{}", p.id),
                        origin_icon,
                        origin_short,
                        origin_tone,
                        cx,
                    )
                    .tooltip(flat_tooltip::flat(origin_full)),
                );
            }
            if probe.status != CatalogProbeStatus::Unchecked {
                let (probe_label, probe_tone, probe_icon) = probe_status_meta(probe.status, cx);
                status_cell = status_cell.child(
                    badge::icon_tag(
                        format!("catalog-row-probe-{}", p.id),
                        probe_icon,
                        probe_label,
                        probe_tone,
                        cx,
                    )
                    .test_support()
                    .tooltip(flat_tooltip::flat(probe_tooltip(&probe, cx))),
                );
            }
            if let (Site::Configured(provider_id), CheckinTab::Providers) = (&site, self.tab) {
                let target = (*provider_id).to_owned();
                status_cell = status_cell.child(semantics::ghost_button(
                    Button::new(format!("catalog-locate-provider-{}", p.id))
                        .icon(IconName::ArrowUp)
                        .label(text(cx, "Locate", "定位已配"))
                        .accessibility_label(format!(
                            "{} · {}",
                            text(cx, "Locate configured provider", "定位到上方已配站点"),
                            p.name
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.locate_configured_provider(&target, cx);
                        })),
                    false,
                    false,
                    cx,
                ));
            }
            row = row
                .child(identity)
                .when(wide, |r| {
                    r.child(
                        div()
                            .w(px(120.))
                            .flex_shrink_0()
                            .text_size(theme::text_size(theme::META_SIZE))
                            .text_color(cx.theme().muted_foreground)
                            .truncate()
                            .child(d_label),
                    )
                    .child(
                        div()
                            .w(px(160.))
                            .flex_shrink_0()
                            .flex()
                            .flex_wrap()
                            .gap(px(4.))
                            .child(badge::icon_tag(
                                format!("catalog-row-cap-{}", p.id),
                                cap_label.0,
                                cap_label.1,
                                cap_label.2,
                                cx,
                            )),
                    )
                })
                .child(status_cell)
                .child(
                    div()
                        .w(px(if wide { 196. } else { 148. }))
                        .flex_shrink_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(4.))
                        .child(self.site_action_control(p, &site, &status_text, cx))
                        .child(self.favorite_button(p, cx))
                        .child(self.detail_button(p, cx)),
                );
            table = table.child(row);
        }
        table
    }
}
