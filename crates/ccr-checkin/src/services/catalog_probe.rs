//! Read-only, zero-credential catalog liveness probing.
//!
//! Probes only run when explicitly invoked by the user. Requests always use
//! `GET`, never attach Cookies / Authorization / API keys, do not follow
//! redirects, bound concurrency, and cooperate with cancellation tokens.

use crate::builtin_providers::CatalogProviderEntry;
use crate::services::catalog_sync::{is_loopback_host, validate_catalog_source_url};
use chrono::Utc;
use futures::StreamExt;
use futures::stream::FuturesUnordered;
use reqwest::{Client, StatusCode, header::HeaderMap};
use serde::{Deserialize, Serialize};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, Semaphore};

const PROBE_USER_AGENT: &str = "ccr-catalog-probe/1.0";

/// Default maximum number of concurrent liveness probes.
pub const DEFAULT_PROBE_CONCURRENCY: usize = 4;

/// Hard upper bound for concurrent liveness probes.
pub const MAX_PROBE_CONCURRENCY: usize = 16;

/// Default per-site probe timeout.
pub const DEFAULT_PROBE_TIMEOUT: Duration = Duration::from_secs(8);

/// Maximum response body bytes inspected for WAF/Cloudflare challenge markers.
pub const MAX_PROBE_BODY_BYTES: usize = 16 * 1024;

/// Cooperative cancellation handle for batch and single catalog probes.
#[derive(Clone, Default)]
pub struct ProbeCancelToken {
    cancelled: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl ProbeCancelToken {
    /// Creates an active, uncancelled token.
    pub fn new() -> Self {
        Self::default()
    }

    /// Signals cancellation and wakes any waiting tasks.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    /// Returns whether cancellation has been requested.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// Completes once cancellation has been requested.
    pub async fn cancelled(&self) {
        let notified = self.notify.notified();
        if self.is_cancelled() {
            return;
        }
        notified.await;
    }
}

/// Honest four-state outcome of a read-only catalog liveness probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogProbeStatus {
    Online,
    NeedsManualVerification,
    Unreachable,
    Unchecked,
}

/// Target descriptor for a single catalog liveness probe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogProbeTarget {
    pub id: String,
    pub base_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_path: Option<String>,
}

impl CatalogProbeTarget {
    /// Derives a probe target from a catalog entry without reading local credentials.
    pub fn from_catalog_entry(entry: &CatalogProviderEntry) -> Option<Self> {
        if let Some(checkin) = &entry.checkin {
            return Some(Self {
                id: entry.id.clone(),
                base_url: checkin.base_url.clone(),
                status_path: checkin.status_path.clone(),
            });
        }
        entry.website_url.as_ref().map(|url| Self {
            id: entry.id.clone(),
            base_url: url.clone(),
            status_path: None,
        })
    }
}

/// Result recorded for a single probed catalog site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogProbeResult {
    pub id: String,
    pub status: CatalogProbeStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u64>,
    pub reason: String,
}

impl CatalogProbeResult {
    /// Constructs an honest `Unchecked` placeholder result.
    pub fn unchecked(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            status: CatalogProbeStatus::Unchecked,
            probed_at: None,
            http_status: None,
            latency_ms: None,
            reason: "未检测".to_owned(),
        }
    }
}

/// Aggregated report returned by a batch liveness probe run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogProbeBatchReport {
    pub results: Vec<CatalogProbeResult>,
    pub cancelled: bool,
    pub completed_count: usize,
    pub skipped_count: usize,
}

/// Tuning options for read-only catalog liveness probes.
#[derive(Debug, Clone)]
pub struct CatalogProbeOptions {
    pub max_concurrency: usize,
    pub timeout: Duration,
    pub allow_loopback: bool,
}

impl Default for CatalogProbeOptions {
    fn default() -> Self {
        Self {
            max_concurrency: DEFAULT_PROBE_CONCURRENCY,
            timeout: DEFAULT_PROBE_TIMEOUT,
            allow_loopback: false,
        }
    }
}

fn cancelled_result(id: &str) -> CatalogProbeResult {
    let mut result = CatalogProbeResult::unchecked(id);
    result.reason = "已取消，未检测".to_owned();
    result
}

fn validate_status_path(path: &str) -> bool {
    path.starts_with('/')
        && !path.starts_with("//")
        && !path.contains(['\\', '?', '#', '%'])
        && !path.chars().any(|c| c.is_whitespace() || c.is_control())
        && !path.split('/').any(|seg| matches!(seg, "." | ".."))
}

fn resolve_probe_url(
    target: &CatalogProbeTarget,
    allow_loopback: bool,
) -> Result<(reqwest::Url, bool), String> {
    let base =
        validate_catalog_source_url(&target.base_url, allow_loopback).map_err(|e| e.to_string())?;
    let base_parsed = reqwest::Url::parse(&base).map_err(|_| "目标站点 URL 无法解析".to_owned())?;
    let full = match target.status_path.as_deref().filter(|p| !p.is_empty()) {
        Some(path) => {
            if !validate_status_path(path) {
                return Err("状态探测路径格式非法".to_owned());
            }
            let trimmed_base = base.trim_end_matches('/');
            let joined = reqwest::Url::parse(&format!("{trimmed_base}{path}"))
                .map_err(|_| "状态探测地址无法解析".to_owned())?;
            if joined.origin() != base_parsed.origin() {
                return Err("状态探测路径不允许跨源".to_owned());
            }
            joined
        }
        None => base_parsed,
    };
    let loopback = full.host_str().is_some_and(is_loopback_host);
    Ok((full, loopback))
}

fn build_probe_client(timeout: Duration, no_proxy: bool) -> Result<Client, String> {
    let mut builder = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .cookie_store(false)
        .timeout(timeout)
        .user_agent(PROBE_USER_AGENT);
    if no_proxy {
        builder = builder.no_proxy();
    }
    builder.build().map_err(|_| "构建探活客户端失败".to_owned())
}

fn is_esa_server(headers: &HeaderMap) -> bool {
    headers
        .get_all(reqwest::header::SERVER)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(|ch: char| !ch.is_ascii_alphanumeric()))
        .any(|tok| tok.eq_ignore_ascii_case("esa") || tok.eq_ignore_ascii_case("aliyunesa"))
}

fn is_html_content(headers: &HeaderMap, body: &str) -> bool {
    headers
        .get_all(reqwest::header::CONTENT_TYPE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .any(|v| v.to_ascii_lowercase().contains("text/html"))
        || body
            .trim_start()
            .to_ascii_lowercase()
            .starts_with("<!doctype")
        || body.trim_start().to_ascii_lowercase().starts_with("<html")
}

fn has_waf_challenge(status: StatusCode, headers: &HeaderMap, body: &str) -> bool {
    let body_marker = body.contains("acw_sc__v2")
        || body.contains("<script>var arg1=")
        || body.contains("anti_spider")
        || body.contains("acw_tc");
    if body_marker {
        return true;
    }
    let is_json = serde_json::from_str::<serde_json::Value>(body.trim()).is_ok();
    !is_json
        && (headers.contains_key("x-tengine-error")
            || (is_esa_server(headers) && (is_html_content(headers, body) || !status.is_success())))
}

fn has_cloudflare_challenge(status: StatusCode, headers: &HeaderMap, body: &str) -> bool {
    if headers
        .get("cf-mitigated")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("challenge"))
    {
        return true;
    }
    let lower = body.to_ascii_lowercase();
    let code = status.as_u16();
    if code == 403
        && (lower.contains("just a moment")
            || (lower.contains("<!doctype") && lower.contains("cloudflare")))
    {
        return true;
    }
    if code == 503
        && lower.contains("cloudflare")
        && (lower.contains("challenge") || lower.contains("checking your browser"))
    {
        return true;
    }
    let is_json = serde_json::from_str::<serde_json::Value>(body.trim()).is_ok();
    if !is_json
        && lower.contains("<!doctype")
        && (lower.contains("just a moment")
            || lower.contains("challenge-platform")
            || lower.contains("cf-challenge"))
    {
        return true;
    }
    let has_markers = body.contains("Just a moment")
        || body.contains("cf-browser-verification")
        || body.contains("_cf_chl")
        || body.contains("cf-challenge-running")
        || body.contains("cf_clearance");
    !status.is_success() && has_markers
}

fn classify_response(
    status: StatusCode,
    headers: &HeaderMap,
    body: &str,
) -> (CatalogProbeStatus, String) {
    let code = status.as_u16();
    if has_waf_challenge(status, headers, body) {
        return (
            CatalogProbeStatus::NeedsManualVerification,
            format!("HTTP {code}，检测到 WAF 验证挑战"),
        );
    }
    if has_cloudflare_challenge(status, headers, body) {
        return (
            CatalogProbeStatus::NeedsManualVerification,
            format!("HTTP {code}，检测到 Cloudflare 验证挑战"),
        );
    }
    if status.is_redirection() {
        let challenge_redirect = headers
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|loc| {
                let lower = loc.to_ascii_lowercase();
                lower.contains("cdn-cgi") || lower.contains("challenge")
            });
        if challenge_redirect {
            return (
                CatalogProbeStatus::NeedsManualVerification,
                format!("HTTP {code}，重定向至验证页面（未跟随）"),
            );
        }
        return (
            CatalogProbeStatus::Online,
            format!("HTTP {code}，站点可达（未跟随重定向）"),
        );
    }
    match code {
        403 => (
            CatalogProbeStatus::NeedsManualVerification,
            "HTTP 403，可能需要人工验证或访问受限".to_owned(),
        ),
        503 => (
            CatalogProbeStatus::NeedsManualVerification,
            "HTTP 503，站点处于维护或验证挑战".to_owned(),
        ),
        429 => (
            CatalogProbeStatus::NeedsManualVerification,
            "HTTP 429，请求频率受限".to_owned(),
        ),
        500..=599 => (
            CatalogProbeStatus::Unreachable,
            format!("HTTP {code}，站点服务端异常"),
        ),
        200..=299 => (
            CatalogProbeStatus::Online,
            format!("HTTP {code}，公开接口可达"),
        ),
        _ => (
            CatalogProbeStatus::Online,
            format!("HTTP {code}，站点可达但公开状态端点未开放"),
        ),
    }
}

async fn read_body_prefix(response: &mut reqwest::Response) -> String {
    let mut bytes = Vec::new();
    while bytes.len() < MAX_PROBE_BODY_BYTES {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                let remaining = MAX_PROBE_BODY_BYTES - bytes.len();
                let take = chunk.len().min(remaining);
                bytes.extend_from_slice(&chunk[..take]);
            }
            Ok(None) | Err(_) => break,
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

async fn probe_single_with_clients(
    target: &CatalogProbeTarget,
    options: &CatalogProbeOptions,
    default_client: &Client,
    loopback_client: &Client,
) -> CatalogProbeResult {
    let started = Instant::now();
    let (url, is_loopback) = match resolve_probe_url(target, options.allow_loopback) {
        Ok(pair) => pair,
        Err(reason) => {
            return CatalogProbeResult {
                id: target.id.clone(),
                status: CatalogProbeStatus::Unreachable,
                probed_at: Some(Utc::now().to_rfc3339()),
                http_status: None,
                latency_ms: Some(started.elapsed().as_millis() as u64),
                reason,
            };
        }
    };
    let client = if is_loopback {
        loopback_client
    } else {
        default_client
    };
    let mut response = match client.get(url).send().await {
        Ok(resp) => resp,
        Err(err) => {
            let reason = if err.is_timeout() {
                "请求超时"
            } else if err.is_connect() {
                "连接失败"
            } else {
                "网络不可达"
            };
            return CatalogProbeResult {
                id: target.id.clone(),
                status: CatalogProbeStatus::Unreachable,
                probed_at: Some(Utc::now().to_rfc3339()),
                http_status: None,
                latency_ms: Some(started.elapsed().as_millis() as u64),
                reason: reason.to_owned(),
            };
        }
    };
    let http_status = response.status();
    let headers = response.headers().clone();
    let body = read_body_prefix(&mut response).await;
    let (status, reason) = classify_response(http_status, &headers, &body);
    CatalogProbeResult {
        id: target.id.clone(),
        status,
        probed_at: Some(Utc::now().to_rfc3339()),
        http_status: Some(http_status.as_u16()),
        latency_ms: Some(started.elapsed().as_millis() as u64),
        reason,
    }
}

/// Probes a single catalog target using a zero-credential read-only GET request.
pub async fn probe_target(
    target: &CatalogProbeTarget,
    options: &CatalogProbeOptions,
    cancel: &ProbeCancelToken,
) -> CatalogProbeResult {
    if cancel.is_cancelled() {
        return cancelled_result(&target.id);
    }
    let default_client = match build_probe_client(options.timeout, false) {
        Ok(client) => client,
        Err(reason) => {
            return CatalogProbeResult {
                id: target.id.clone(),
                status: CatalogProbeStatus::Unreachable,
                probed_at: Some(Utc::now().to_rfc3339()),
                http_status: None,
                latency_ms: Some(0),
                reason,
            };
        }
    };
    let loopback_client = match build_probe_client(options.timeout, true) {
        Ok(client) => client,
        Err(reason) => {
            return CatalogProbeResult {
                id: target.id.clone(),
                status: CatalogProbeStatus::Unreachable,
                probed_at: Some(Utc::now().to_rfc3339()),
                http_status: None,
                latency_ms: Some(0),
                reason,
            };
        }
    };
    tokio::select! {
        biased;
        () = cancel.cancelled() => cancelled_result(&target.id),
        result = probe_single_with_clients(target, options, &default_client, &loopback_client) => result,
    }
}

/// Probes multiple catalog targets with bounded concurrency and cancellation.
pub async fn probe_targets(
    targets: &[CatalogProbeTarget],
    options: &CatalogProbeOptions,
    cancel: &ProbeCancelToken,
) -> CatalogProbeBatchReport {
    if targets.is_empty() {
        return CatalogProbeBatchReport {
            results: Vec::new(),
            cancelled: cancel.is_cancelled(),
            completed_count: 0,
            skipped_count: 0,
        };
    }

    let default_client = match build_probe_client(options.timeout, false) {
        Ok(client) => client,
        Err(reason) => {
            let now = Utc::now().to_rfc3339();
            let results: Vec<_> = targets
                .iter()
                .map(|t| CatalogProbeResult {
                    id: t.id.clone(),
                    status: CatalogProbeStatus::Unreachable,
                    probed_at: Some(now.clone()),
                    http_status: None,
                    latency_ms: Some(0),
                    reason: reason.clone(),
                })
                .collect();
            let count = results.len();
            return CatalogProbeBatchReport {
                results,
                cancelled: false,
                completed_count: count,
                skipped_count: 0,
            };
        }
    };
    let loopback_client = match build_probe_client(options.timeout, true) {
        Ok(client) => client,
        Err(reason) => {
            let now = Utc::now().to_rfc3339();
            let results: Vec<_> = targets
                .iter()
                .map(|t| CatalogProbeResult {
                    id: t.id.clone(),
                    status: CatalogProbeStatus::Unreachable,
                    probed_at: Some(now.clone()),
                    http_status: None,
                    latency_ms: Some(0),
                    reason: reason.clone(),
                })
                .collect();
            let count = results.len();
            return CatalogProbeBatchReport {
                results,
                cancelled: false,
                completed_count: count,
                skipped_count: 0,
            };
        }
    };

    let concurrency = options.max_concurrency.clamp(1, MAX_PROBE_CONCURRENCY);
    let semaphore = Arc::new(Semaphore::new(concurrency));
    let mut results: Vec<Option<CatalogProbeResult>> = vec![None; targets.len()];
    let mut tasks = FuturesUnordered::new();

    for (idx, target) in targets.iter().enumerate() {
        let sem = Arc::clone(&semaphore);
        let cancel_tok = cancel.clone();
        let default_cli = default_client.clone();
        let loopback_cli = loopback_client.clone();
        tasks.push(async move {
            if cancel_tok.is_cancelled() {
                return (idx, cancelled_result(&target.id));
            }
            let _permit = tokio::select! {
                biased;
                () = cancel_tok.cancelled() => return (idx, cancelled_result(&target.id)),
                permit = sem.acquire() => match permit {
                    Ok(permit) => permit,
                    Err(_) => return (idx, cancelled_result(&target.id)),
                }
            };
            if cancel_tok.is_cancelled() {
                return (idx, cancelled_result(&target.id));
            }
            let result = tokio::select! {
                biased;
                () = cancel_tok.cancelled() => cancelled_result(&target.id),
                res = probe_single_with_clients(target, options, &default_cli, &loopback_cli) => res,
            };
            (idx, result)
        });
    }

    while let Some((idx, result)) = tasks.next().await {
        results[idx] = Some(result);
    }

    let ordered: Vec<CatalogProbeResult> = targets
        .iter()
        .enumerate()
        .map(|(idx, target)| {
            results[idx]
                .take()
                .unwrap_or_else(|| cancelled_result(&target.id))
        })
        .collect();
    let completed_count = ordered
        .iter()
        .filter(|r| r.status != CatalogProbeStatus::Unchecked)
        .count();
    let skipped_count = ordered.len().saturating_sub(completed_count);

    CatalogProbeBatchReport {
        results: ordered,
        cancelled: cancel.is_cancelled(),
        completed_count,
        skipped_count,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::atomic::AtomicUsize;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    struct CapturedProbeRequest {
        method: String,
        path: String,
        headers: HashMap<String, String>,
    }

    struct ProbeStubReply {
        status: u16,
        content_type: &'static str,
        body: &'static str,
        extra_headers: Vec<(&'static str, &'static str)>,
        delay: Duration,
    }

    async fn spawn_probe_server<F>(
        handler: F,
    ) -> (
        String,
        Arc<AtomicUsize>,
        Arc<AtomicUsize>,
        Arc<tokio::sync::Mutex<Vec<CapturedProbeRequest>>>,
    )
    where
        F: Fn(&str) -> ProbeStubReply + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let active = Arc::new(AtomicUsize::new(0));
        let max_active = Arc::new(AtomicUsize::new(0));
        let captured = Arc::new(tokio::sync::Mutex::new(Vec::new()));
        let active_bg = Arc::clone(&active);
        let max_active_bg = Arc::clone(&max_active);
        let captured_bg = Arc::clone(&captured);
        let handler = Arc::new(handler);

        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let active = Arc::clone(&active_bg);
                let max_active = Arc::clone(&max_active_bg);
                let captured = Arc::clone(&captured_bg);
                let handler = Arc::clone(&handler);
                tokio::spawn(async move {
                    let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                    max_active.fetch_max(current, Ordering::SeqCst);
                    let mut buf = vec![0u8; 4096];
                    if let Ok(n) = socket.read(&mut buf).await
                        && n > 0
                    {
                        let raw = String::from_utf8_lossy(&buf[..n]);
                        let mut lines = raw.split("\r\n");
                        let req_line = lines.next().unwrap_or_default();
                        let mut parts = req_line.split_whitespace();
                        let method = parts.next().unwrap_or_default().to_owned();
                        let path = parts.next().unwrap_or_default().to_owned();
                        let mut headers = HashMap::new();
                        for line in lines {
                            if line.is_empty() {
                                break;
                            }
                            if let Some((k, v)) = line.split_once(':') {
                                headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
                            }
                        }
                        captured.lock().await.push(CapturedProbeRequest {
                            method,
                            path: path.clone(),
                            headers,
                        });
                        let reply = handler(&path);
                        if !reply.delay.is_zero() {
                            tokio::time::sleep(reply.delay).await;
                        }
                        let mut head = format!(
                            "HTTP/1.1 {} Status\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n",
                            reply.status,
                            reply.content_type,
                            reply.body.len()
                        );
                        for (k, v) in reply.extra_headers {
                            head.push_str(&format!("{k}: {v}\r\n"));
                        }
                        head.push_str("\r\n");
                        let _ = socket.write_all(head.as_bytes()).await;
                        let _ = socket.write_all(reply.body.as_bytes()).await;
                    }
                    active.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });

        (format!("http://{addr}"), active, max_active, captured)
    }

    #[tokio::test]
    async fn probe_classifies_all_four_states_with_zero_credentials_get_only() {
        let (base, _active, _max, captured) = spawn_probe_server(|path| match path {
            "/ok" => ProbeStubReply {
                status: 200,
                content_type: "application/json",
                body: r#"{"success":true}"#,
                extra_headers: Vec::new(),
                delay: Duration::ZERO,
            },
            "/cf" => ProbeStubReply {
                status: 403,
                content_type: "text/html",
                body: "<!DOCTYPE html><html><title>Just a moment...</title>cloudflare</html>",
                extra_headers: Vec::new(),
                delay: Duration::ZERO,
            },
            "/waf" => ProbeStubReply {
                status: 200,
                content_type: "text/html",
                body: "<script>var arg1='abc';</script>acw_sc__v2",
                extra_headers: Vec::new(),
                delay: Duration::ZERO,
            },
            "/maint" => ProbeStubReply {
                status: 503,
                content_type: "text/plain",
                body: "maintenance",
                extra_headers: Vec::new(),
                delay: Duration::ZERO,
            },
            "/err" => ProbeStubReply {
                status: 502,
                content_type: "text/plain",
                body: "bad gateway",
                extra_headers: Vec::new(),
                delay: Duration::ZERO,
            },
            _ => ProbeStubReply {
                status: 302,
                content_type: "text/plain",
                body: "",
                extra_headers: vec![("Location", "https://cross-origin.invalid/login")],
                delay: Duration::ZERO,
            },
        })
        .await;

        let options = CatalogProbeOptions {
            max_concurrency: 2,
            timeout: Duration::from_secs(2),
            allow_loopback: true,
        };
        let cancel = ProbeCancelToken::new();

        let unchecked = CatalogProbeResult::unchecked("builtin-none");
        assert_eq!(unchecked.status, CatalogProbeStatus::Unchecked);
        assert!(unchecked.probed_at.is_none());

        let online = probe_target(
            &CatalogProbeTarget {
                id: "ok".into(),
                base_url: base.clone(),
                status_path: Some("/ok".into()),
            },
            &options,
            &cancel,
        )
        .await;
        assert_eq!(online.status, CatalogProbeStatus::Online);
        assert_eq!(online.http_status, Some(200));
        assert!(online.probed_at.is_some());

        for path in ["/cf", "/waf", "/maint"] {
            let res = probe_target(
                &CatalogProbeTarget {
                    id: path.into(),
                    base_url: base.clone(),
                    status_path: Some(path.into()),
                },
                &options,
                &cancel,
            )
            .await;
            assert_eq!(
                res.status,
                CatalogProbeStatus::NeedsManualVerification,
                "path {path} should require manual verification: {res:?}"
            );
        }

        let unreachable = probe_target(
            &CatalogProbeTarget {
                id: "err".into(),
                base_url: base.clone(),
                status_path: Some("/err".into()),
            },
            &options,
            &cancel,
        )
        .await;
        assert_eq!(unreachable.status, CatalogProbeStatus::Unreachable);
        assert_eq!(unreachable.http_status, Some(502));

        let redirect = probe_target(
            &CatalogProbeTarget {
                id: "redir".into(),
                base_url: base.clone(),
                status_path: Some("/redir".into()),
            },
            &options,
            &cancel,
        )
        .await;
        assert_eq!(redirect.status, CatalogProbeStatus::Online);
        assert_eq!(redirect.http_status, Some(302));

        let reqs = captured.lock().await;
        assert!(!reqs.is_empty());
        // 验证无凭据、仅 GET、且未出现双斜杠路径拼接错误
        assert!(reqs.iter().any(|r| r.path == "/ok"));
        assert!(reqs.iter().any(|r| r.path == "/cf"));
        assert!(reqs.iter().any(|r| r.path == "/waf"));
        for req in reqs.iter() {
            assert_eq!(req.method, "GET");
            assert!(req.path.starts_with('/') && !req.path.starts_with("//"));
            assert!(!req.headers.contains_key("cookie"));
            assert!(!req.headers.contains_key("authorization"));
            assert!(!req.headers.contains_key("new-api-user"));
            assert!(!req.headers.contains_key("x-api-key"));
        }
    }

    #[tokio::test]
    async fn probe_batch_bounds_concurrency_and_supports_mid_flight_cancel() {
        let (base, _active, max_active, _captured) = spawn_probe_server(|path| {
            let delay = if path.starts_with("/fast") {
                Duration::from_millis(20)
            } else {
                Duration::from_millis(120)
            };
            ProbeStubReply {
                status: 200,
                content_type: "application/json",
                body: r#"{"ok":true}"#,
                extra_headers: Vec::new(),
                delay,
            }
        })
        .await;

        let targets: Vec<_> = (0..6)
            .map(|i| CatalogProbeTarget {
                id: format!("site-{i}"),
                base_url: base.clone(),
                status_path: Some(format!("/slow-{i}")),
            })
            .collect();
        let options = CatalogProbeOptions {
            max_concurrency: 2,
            timeout: Duration::from_secs(2),
            allow_loopback: true,
        };
        let cancel = ProbeCancelToken::new();
        let report = probe_targets(&targets, &options, &cancel).await;
        assert!(!report.cancelled);
        assert_eq!(report.completed_count, 6);
        assert_eq!(report.skipped_count, 0);
        assert!(
            max_active.load(Ordering::SeqCst) <= 2,
            "observed concurrency exceeded limit: {}",
            max_active.load(Ordering::SeqCst)
        );

        let first_done = Arc::new(Notify::new());
        let first_done_srv = Arc::clone(&first_done);
        let served = Arc::new(AtomicUsize::new(0));
        let served_srv = Arc::clone(&served);
        let (cancel_base, _active2, _max2, _captured2) = spawn_probe_server(move |_path| {
            let index = served_srv.fetch_add(1, Ordering::SeqCst);
            if index == 0 {
                first_done_srv.notify_waiters();
                ProbeStubReply {
                    status: 200,
                    content_type: "application/json",
                    body: r#"{"ok":true}"#,
                    extra_headers: Vec::new(),
                    delay: Duration::ZERO,
                }
            } else {
                ProbeStubReply {
                    status: 200,
                    content_type: "application/json",
                    body: r#"{"ok":true}"#,
                    extra_headers: Vec::new(),
                    delay: Duration::from_millis(400),
                }
            }
        })
        .await;

        let mix_targets: Vec<_> = (0..5)
            .map(|i| CatalogProbeTarget {
                id: format!("mix-{i}"),
                base_url: cancel_base.clone(),
                status_path: Some(format!("/item-{i}")),
            })
            .collect();
        let cancel2 = ProbeCancelToken::new();
        let cancel_trigger = cancel2.clone();
        let canceller = tokio::spawn(async move {
            first_done.notified().await;
            // 给首个快速响应留出返回落盘窗口，确保至少 1 项已完成且其余仍在执行或排队
            tokio::time::sleep(Duration::from_millis(30)).await;
            cancel_trigger.cancel();
        });
        let cancelled_report = probe_targets(
            &mix_targets,
            &CatalogProbeOptions {
                max_concurrency: 1,
                timeout: Duration::from_secs(2),
                allow_loopback: true,
            },
            &cancel2,
        )
        .await;
        canceller.await.unwrap();
        assert!(cancelled_report.cancelled);
        assert!(cancelled_report.completed_count >= 1);
        assert!(cancelled_report.skipped_count >= 1);
        assert_eq!(
            cancelled_report.completed_count + cancelled_report.skipped_count,
            mix_targets.len()
        );
        assert!(
            cancelled_report
                .results
                .iter()
                .any(|r| r.status == CatalogProbeStatus::Unchecked)
        );
    }

    #[tokio::test]
    async fn probe_rejects_invalid_targets_and_marks_timeout_unreachable() {
        let (base, _active, _max, _captured) = spawn_probe_server(|_| ProbeStubReply {
            status: 200,
            content_type: "application/json",
            body: r#"{"ok":true}"#,
            extra_headers: Vec::new(),
            delay: Duration::from_millis(300),
        })
        .await;
        let cancel = ProbeCancelToken::new();

        // 默认禁止回环 HTTP
        let blocked = probe_target(
            &CatalogProbeTarget {
                id: "loopback-denied".into(),
                base_url: base.clone(),
                status_path: Some("/ok".into()),
            },
            &CatalogProbeOptions::default(),
            &cancel,
        )
        .await;
        assert_eq!(blocked.status, CatalogProbeStatus::Unreachable);
        assert!(blocked.http_status.is_none());

        // 非法路径（含 .. 与 query）
        let bad_path = probe_target(
            &CatalogProbeTarget {
                id: "bad-path".into(),
                base_url: base.clone(),
                status_path: Some("/../secret?token=x".into()),
            },
            &CatalogProbeOptions {
                max_concurrency: 1,
                timeout: Duration::from_secs(1),
                allow_loopback: true,
            },
            &cancel,
        )
        .await;
        assert_eq!(bad_path.status, CatalogProbeStatus::Unreachable);
        assert!(bad_path.http_status.is_none());

        // 超时诚实归类为 Unreachable
        let timed_out = probe_target(
            &CatalogProbeTarget {
                id: "slow-timeout".into(),
                base_url: base,
                status_path: Some("/slow".into()),
            },
            &CatalogProbeOptions {
                max_concurrency: 1,
                timeout: Duration::from_millis(80),
                allow_loopback: true,
            },
            &cancel,
        )
        .await;
        assert_eq!(timed_out.status, CatalogProbeStatus::Unreachable);
        assert_eq!(timed_out.reason, "请求超时");
    }
}
