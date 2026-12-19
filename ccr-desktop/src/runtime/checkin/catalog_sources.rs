//! Thread-safe runtime controller for community provider catalog sources and
//! read-only liveness probes.
//!
//! Constructing this controller, reading snapshots, refreshing local cache
//! metadata, or merging catalogs performs zero network requests and spawns no
//! background tasks.

use ccr_checkin::CheckinProvider;
use ccr_checkin::catalog_probe::{
    CatalogProbeBatchReport, CatalogProbeOptions, CatalogProbeResult, CatalogProbeStatus,
    CatalogProbeTarget, ProbeCancelToken, probe_target, probe_targets,
};
use ccr_checkin::catalog_sync::{
    CachedCatalogMeta, CatalogSource, CatalogSourceStore, CatalogSyncError, CatalogSyncReport,
    LayeredCatalogEntry, SyncSourceResult,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// Serializable-free UI snapshot of catalog sources and liveness probe results.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogSourcesState {
    pub sources: Vec<CatalogSource>,
    pub caches: Vec<CachedCatalogMeta>,
    pub probe_results: HashMap<String, CatalogProbeResult>,
    pub syncing: bool,
    pub probing: bool,
    pub last_sync_report: Option<CatalogSyncReport>,
    pub last_error: Option<String>,
    pub last_probe_cancelled: bool,
}

impl Default for CatalogSourcesState {
    fn default() -> Self {
        Self {
            sources: vec![CatalogSource::official()],
            caches: Vec::new(),
            probe_results: HashMap::new(),
            syncing: false,
            probing: false,
            last_sync_report: None,
            last_error: None,
            last_probe_cancelled: false,
        }
    }
}

struct ActiveProbe {
    run_id: u64,
    token: ProbeCancelToken,
}

struct Inner {
    store: CatalogSourceStore,
    probe_options: CatalogProbeOptions,
    state: Mutex<CatalogSourcesState>,
    next_probe_id: AtomicU64,
    active_cancel: Mutex<Option<ActiveProbe>>,
}

struct SyncFlagGuard<'a>(&'a Inner);

impl Drop for SyncFlagGuard<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.syncing = false;
    }
}

struct ProbeRunGuard<'a> {
    inner: &'a Inner,
    run_id: u64,
}

impl Drop for ProbeRunGuard<'_> {
    fn drop(&mut self) {
        let mut active = self
            .inner
            .active_cancel
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let is_current = active
            .as_ref()
            .is_some_and(|entry| entry.run_id == self.run_id);
        if is_current {
            *active = None;
        }
        drop(active);
        if is_current {
            let mut state = self
                .inner
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            state.probing = false;
        }
    }
}

/// Thin async controller wrapping `ccr_checkin::catalog_sync` and `catalog_probe`
/// for the GPUI catalog toolbar and site detail drawer.
#[derive(Clone)]
pub struct CatalogSourcesController {
    inner: Arc<Inner>,
}

impl CatalogSourcesController {
    /// Returns the default local directory for persisted catalog sources and caches.
    /// Does not create any directory or touch the network.
    pub fn default_root_dir() -> Option<PathBuf> {
        ccr_checkin::CheckinService::default_checkin_dir()
            .ok()
            .map(|dir| dir.join("catalog-sources"))
    }

    /// Creates a controller rooted at `root_dir` with zero disk writes and zero network access.
    pub fn new(root_dir: PathBuf) -> Self {
        Self {
            inner: Arc::new(Inner {
                store: CatalogSourceStore::new(root_dir),
                probe_options: CatalogProbeOptions::default(),
                state: Mutex::new(CatalogSourcesState::default()),
                next_probe_id: AtomicU64::new(1),
                active_cancel: Mutex::new(None),
            }),
        }
    }

    /// Enables loopback HTTP URLs for isolated tests and local fixtures.
    #[must_use]
    pub fn with_loopback(mut self, allow: bool) -> Self {
        let inner = self.inner_mut_or_clone();
        inner.store = inner.store.clone().with_loopback(allow);
        inner.probe_options.allow_loopback = allow;
        self
    }

    /// Overrides the per-source catalog sync timeout.
    #[must_use]
    pub fn with_sync_timeout(mut self, timeout: Duration) -> Self {
        let inner = self.inner_mut_or_clone();
        inner.store = inner.store.clone().with_timeout(timeout);
        self
    }

    /// Overrides the per-source maximum catalog payload size in bytes.
    #[must_use]
    pub fn with_sync_max_bytes(mut self, max_bytes: usize) -> Self {
        let inner = self.inner_mut_or_clone();
        inner.store = inner.store.clone().with_max_bytes(max_bytes);
        self
    }

    /// Overrides options used for read-only catalog liveness probes.
    #[must_use]
    pub fn with_probe_options(mut self, options: CatalogProbeOptions) -> Self {
        let inner = self.inner_mut_or_clone();
        inner.probe_options = options;
        self
    }

    fn inner_mut_or_clone(&mut self) -> &mut Inner {
        if Arc::get_mut(&mut self.inner).is_none() {
            let snapshot = self.snapshot();
            let store = self.inner.store.clone();
            let probe_options = self.inner.probe_options.clone();
            self.inner = Arc::new(Inner {
                store,
                probe_options,
                state: Mutex::new(snapshot),
                next_probe_id: AtomicU64::new(1),
                active_cancel: Mutex::new(None),
            });
        }
        // 分支确保 refcount == 1，使用 unreachable 替代 unwrap/expect 遵守 crate lint
        match Arc::get_mut(&mut self.inner) {
            Some(inner) => inner,
            None => unreachable!("freshly cloned Arc always has unique ownership"),
        }
    }

    /// Returns the latest in-memory state snapshot without touching disk or network.
    pub fn snapshot(&self) -> CatalogSourcesState {
        self.inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Reloads source configuration and valid cache metadata from disk (zero network).
    pub fn refresh_local_state(&self) -> Result<CatalogSourcesState, CatalogSyncError> {
        let disk = self.inner.store.load_snapshot()?;
        let mut state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        state.sources = disk.sources;
        state.caches = disk.caches;
        Ok(state.clone())
    }

    /// Computes the layered catalog (`Local > CustomCache > OfficialCache > Builtin`).
    pub fn merged_catalog(&self, local_providers: &[CheckinProvider]) -> Vec<LayeredCatalogEntry> {
        self.inner.store.merged_catalog(local_providers)
    }

    /// Adds a validated HTTPS custom catalog source and refreshes local snapshot state.
    pub fn add_custom_source(
        &self,
        name: &str,
        url: &str,
    ) -> Result<CatalogSource, CatalogSyncError> {
        let created = self.inner.store.add_custom_source(name, url)?;
        let _ = self.refresh_local_state()?;
        Ok(created)
    }

    /// Enables or disables either the official source or a custom source.
    pub fn set_source_enabled(
        &self,
        id: &str,
        enabled: bool,
    ) -> Result<CatalogSource, CatalogSyncError> {
        let updated = self.inner.store.set_source_enabled(id, enabled)?;
        let _ = self.refresh_local_state()?;
        Ok(updated)
    }

    /// Removes a custom source and its cache without touching local providers or accounts.
    pub fn remove_custom_source(&self, id: &str) -> Result<(), CatalogSyncError> {
        self.inner.store.remove_custom_source(id)?;
        let _ = self.refresh_local_state()?;
        Ok(())
    }

    /// Manually syncs all enabled catalog sources and refreshes cached metadata.
    pub async fn sync_all(&self) -> Result<CatalogSyncReport, CatalogSyncError> {
        {
            let mut state = self
                .inner
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if state.syncing {
                return Err(CatalogSyncError::InvalidInput(
                    "目录同步正在进行中".to_owned(),
                ));
            }
            state.syncing = true;
            state.last_error = None;
        }
        let _guard = SyncFlagGuard(&self.inner);

        let result = self.inner.store.sync_enabled_sources().await;
        let disk = self.inner.store.load_snapshot().ok();
        let mut state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(disk) = disk {
            state.sources = disk.sources;
            state.caches = disk.caches;
        }
        match &result {
            Ok(report) => {
                state.last_error = report.results.iter().find_map(|item| item.error.clone());
                state.last_sync_report = Some(report.clone());
            }
            Err(err) => {
                state.last_error = Some(err.to_string());
            }
        }
        result
    }

    /// Manually syncs a single configured catalog source by ID.
    pub async fn sync_source(&self, id: &str) -> Result<SyncSourceResult, CatalogSyncError> {
        {
            let mut state = self
                .inner
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if state.syncing {
                return Err(CatalogSyncError::InvalidInput(
                    "目录同步正在进行中".to_owned(),
                ));
            }
            state.syncing = true;
            state.last_error = None;
        }
        let _guard = SyncFlagGuard(&self.inner);

        let result = self.inner.store.sync_source(id).await;
        let disk = self.inner.store.load_snapshot().ok();
        let mut state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(disk) = disk {
            state.sources = disk.sources;
            state.caches = disk.caches;
        }
        match &result {
            Ok(item) => state.last_error = item.error.clone(),
            Err(err) => state.last_error = Some(err.to_string()),
        }
        result
    }

    /// Returns the last recorded liveness probe result, or honest `Unchecked`.
    pub fn probe_status(&self, provider_id: &str) -> CatalogProbeResult {
        self.inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .probe_results
            .get(provider_id)
            .cloned()
            .unwrap_or_else(|| CatalogProbeResult::unchecked(provider_id))
    }

    /// Returns a clone of the active cancellation handle if a probe run is in flight.
    pub fn active_cancel_token(&self) -> Option<ProbeCancelToken> {
        self.inner
            .active_cancel
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(|entry| entry.token.clone())
    }

    /// Requests cancellation of the currently active probe run, if any.
    pub fn cancel_probe(&self) {
        if let Some(token) = self.active_cancel_token() {
            token.cancel();
        }
    }

    fn begin_probe(&self) -> (ProbeCancelToken, ProbeRunGuard<'_>) {
        let run_id = self
            .inner
            .next_probe_id
            .fetch_add(1, AtomicOrdering::Relaxed);
        let token = ProbeCancelToken::new();
        {
            let mut active = self
                .inner
                .active_cancel
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(previous) = active.replace(ActiveProbe {
                run_id,
                token: token.clone(),
            }) {
                previous.token.cancel();
            }
        }
        {
            let mut state = self
                .inner
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            state.probing = true;
            state.last_probe_cancelled = false;
        }
        (
            token,
            ProbeRunGuard {
                inner: &self.inner,
                run_id,
            },
        )
    }

    fn record_probe_cancelled(&self, run_id: u64, cancelled: bool) {
        let active = self
            .inner
            .active_cancel
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let is_current = active.as_ref().is_some_and(|entry| entry.run_id == run_id);
        if is_current {
            let mut state = self
                .inner
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            state.last_probe_cancelled = cancelled;
        }
    }

    /// Probes one catalog target with zero credentials and stores the result.
    pub async fn probe_one(&self, target: CatalogProbeTarget) -> CatalogProbeResult {
        let (token, guard) = self.begin_probe();
        let run_id = guard.run_id;
        let result = probe_target(&target, &self.inner.probe_options, &token).await;
        if result.status != CatalogProbeStatus::Unchecked {
            let mut state = self
                .inner
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            state
                .probe_results
                .insert(result.id.clone(), result.clone());
        } else if token.is_cancelled() {
            self.record_probe_cancelled(run_id, true);
        }
        result
    }

    /// Probes a filtered batch of catalog targets with bounded concurrency and cancellation.
    pub async fn probe_batch(&self, targets: Vec<CatalogProbeTarget>) -> CatalogProbeBatchReport {
        let (token, guard) = self.begin_probe();
        let run_id = guard.run_id;
        let report = probe_targets(&targets, &self.inner.probe_options, &token).await;
        self.record_probe_cancelled(run_id, report.cancelled);
        // 取消时保留既有的已检测结果，不以 Unchecked 覆盖历史状态
        let mut state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for item in &report.results {
            if item.status != CatalogProbeStatus::Unchecked {
                state.probe_results.insert(item.id.clone(), item.clone());
            }
        }
        report
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use tempfile::TempDir;

    struct LoopbackServer {
        base_url: String,
        hits: Arc<AtomicUsize>,
        stop: Arc<AtomicBool>,
        handle: Option<std::thread::JoinHandle<()>>,
    }

    impl Drop for LoopbackServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            let _ = std::net::TcpStream::connect(self.base_url.trim_start_matches("http://"));
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn spawn_std_server<F>(handler: F) -> LoopbackServer
    where
        F: Fn(&str) -> (u16, &'static str, String, Duration) + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let hits_bg = Arc::clone(&hits);
        let stop_bg = Arc::clone(&stop);
        let handler = Arc::new(handler);

        let handle = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stop_bg.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut socket) = stream else {
                    continue;
                };
                let hits = Arc::clone(&hits_bg);
                let handler = Arc::clone(&handler);
                std::thread::spawn(move || {
                    let mut buf = [0u8; 4096];
                    let Ok(n) = socket.read(&mut buf) else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    hits.fetch_add(1, Ordering::SeqCst);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|line| line.split_whitespace().nth(1))
                        .unwrap_or("/");
                    let (status, content_type, body, delay) = handler(path);
                    if !delay.is_zero() {
                        std::thread::sleep(delay);
                    }
                    let head = format!(
                        "HTTP/1.1 {status} Status\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = socket.write_all(head.as_bytes());
                    let _ = socket.write_all(body.as_bytes());
                });
            }
        });

        LoopbackServer {
            base_url: format!("http://{addr}"),
            hits,
            stop,
            handle: Some(handle),
        }
    }

    fn catalog_fixture() -> String {
        serde_json::json!({
            "schemaVersion": 1,
            "catalogUpdatedAt": "2026-12-19",
            "catalogSource": "fixture",
            "providers": [{
                "id": "builtin-runtime-site",
                "name": "Runtime Site",
                "description": "fixture entry",
                "domain": "runtime.invalid",
                "icon": "🌐",
                "bizCategory": "community",
                "checkin": {
                    "baseUrl": "https://runtime.invalid",
                    "checkinPath": "/api/user/checkin",
                    "dialect": "newapi_v1",
                    "statusPath": "/api/status",
                    "balancePath": "/api/user/self",
                    "userInfoPath": "/api/user/self",
                    "authHeader": "Authorization",
                    "authPrefix": "Bearer",
                    "supportsCheckin": true,
                    "requiresWafBypass": false,
                    "requiresCfClearance": false,
                    "checkinBugged": false
                }
            }]
        })
        .to_string()
    }

    #[test]
    fn controller_starts_with_zero_network_and_syncs_only_on_explicit_call() {
        let server = spawn_std_server(|path| match path {
            "/catalog.json" => (200, "application/json", catalog_fixture(), Duration::ZERO),
            "/ok" => (
                200,
                "application/json",
                r#"{"ok":true}"#.to_owned(),
                Duration::ZERO,
            ),
            "/waf" => (
                403,
                "text/html",
                "<!DOCTYPE html><html>Just a moment cloudflare</html>".to_owned(),
                Duration::ZERO,
            ),
            _ => (
                200,
                "application/json",
                r#"{"ok":true}"#.to_owned(),
                Duration::from_millis(250),
            ),
        });

        let tmp = TempDir::new().unwrap();
        let controller = CatalogSourcesController::new(tmp.path().to_path_buf())
            .with_loopback(true)
            .with_sync_timeout(Duration::from_secs(2))
            .with_probe_options(CatalogProbeOptions {
                max_concurrency: 1,
                timeout: Duration::from_secs(2),
                allow_loopback: true,
            });

        // 构造、快照、读取本地状态与合并目录均零请求
        let _ = controller.snapshot();
        let _ = controller.refresh_local_state().unwrap();
        let _ = controller.merged_catalog(&[]);
        assert_eq!(server.hits.load(Ordering::SeqCst), 0);
        assert_eq!(
            controller.probe_status("builtin-runtime-site").status,
            CatalogProbeStatus::Unchecked
        );

        controller
            .set_source_enabled(ccr_checkin::catalog_sync::DEFAULT_OFFICIAL_SOURCE_ID, false)
            .unwrap();
        let custom = controller
            .add_custom_source(
                "Loopback Source",
                &format!("{}/catalog.json", server.base_url),
            )
            .unwrap();
        assert_eq!(server.hits.load(Ordering::SeqCst), 0);

        let rt = tokio::runtime::Runtime::new().unwrap();
        let report = rt.block_on(controller.sync_all()).unwrap();
        assert_eq!(report.results.len(), 1);
        assert!(report.results[0].error.is_none());
        assert_eq!(server.hits.load(Ordering::SeqCst), 1);

        let state = controller.snapshot();
        assert!(!state.syncing);
        assert_eq!(state.caches.len(), 1);
        let merged = controller.merged_catalog(&[]);
        assert!(merged.iter().any(|e| e.id == "builtin-runtime-site"));

        // 探活并验证状态持久化到内存快照
        let ok = rt.block_on(controller.probe_one(CatalogProbeTarget {
            id: "site-ok".into(),
            base_url: server.base_url.clone(),
            status_path: Some("/ok".into()),
        }));
        assert_eq!(ok.status, CatalogProbeStatus::Online);
        assert_eq!(
            controller.probe_status("site-ok").status,
            CatalogProbeStatus::Online
        );

        let waf = rt.block_on(controller.probe_one(CatalogProbeTarget {
            id: "site-waf".into(),
            base_url: server.base_url.clone(),
            status_path: Some("/waf".into()),
        }));
        assert_eq!(waf.status, CatalogProbeStatus::NeedsManualVerification);

        // 取消批量探活后既有已检测结果不被覆盖
        let batch_controller = controller.clone();
        let cancel_handle = std::thread::spawn(move || {
            for _ in 0..100 {
                if batch_controller.active_cancel_token().is_some() {
                    batch_controller.cancel_probe();
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let batch = rt.block_on(controller.probe_batch(vec![
            CatalogProbeTarget {
                id: "site-ok".into(),
                base_url: server.base_url.clone(),
                status_path: Some("/slow-1".into()),
            },
            CatalogProbeTarget {
                id: "site-slow".into(),
                base_url: server.base_url.clone(),
                status_path: Some("/slow-2".into()),
            },
        ]));
        cancel_handle.join().unwrap();
        assert!(batch.cancelled);
        assert!(!controller.snapshot().probing);
        assert_eq!(
            controller.probe_status("site-ok").status,
            CatalogProbeStatus::Online
        );

        // 移除自定义源不影响本地已保存提供商列表
        let mut local = CheckinProvider::new("Saved Local".into(), "https://local.invalid".into());
        local.id = "local-1".into();
        controller.remove_custom_source(&custom.id).unwrap();
        let after_remove = controller.merged_catalog(&[local]);
        assert!(after_remove.iter().any(|e| e.id == "local-1"));
        assert!(after_remove.iter().all(|e| e.id != "builtin-runtime-site"));
    }

    #[test]
    fn stale_cancelled_probe_run_does_not_overwrite_newer_run_status() {
        let dir = TempDir::new().unwrap();
        let controller = CatalogSourcesController::new(dir.path().to_path_buf());
        let (old_token, old_guard) = controller.begin_probe();
        let old_id = old_guard.run_id;
        let (_new_token, _new_guard) = controller.begin_probe();
        assert!(old_token.is_cancelled());

        controller.record_probe_cancelled(old_id, true);
        assert!(
            !controller.snapshot().last_probe_cancelled,
            "stale cancelled run must not clobber newer run state"
        );
        drop(old_guard);
        assert!(
            controller.snapshot().probing,
            "dropping stale guard must leave newer run active"
        );
    }
}
