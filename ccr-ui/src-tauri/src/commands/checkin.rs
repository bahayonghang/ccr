//! CheckIn 命令模块，涵盖 Provider/Account/签到/Balance/Export/CDK/WAF Cookie 等功能。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio::time::timeout;
use uuid::Uuid;

use ccr_checkin::access::{contains_token, display_label};
use ccr_checkin::managers::checkin::{
    AccountManager, BalanceManager, ExportManager, ProviderManager, RecordManager,
    WafCookieManager, get_checkin_dir,
};
use ccr_checkin::models::checkin::{
    BalanceSnapshot, CheckinAccountDashboardResponse, CheckinProvider, CheckinRecordsResponse,
    CheckinStatus, CreateAccountRequest, CreateProviderRequest, ExportOptions,
    UpdateAccountRequest, UpdateProviderRequest,
};
use ccr_checkin::services::checkin_service::{CheckinExecutionResult, CheckinService};

use chrono::Datelike;

use crate::checkin_jobs::{
    CheckinJobDelta, CheckinJobLogEntry, CheckinJobSnapshot, CheckinJobStatus,
};
use crate::monitoring::{checkin_job_entry, record_monitoring_entry, should_persist};
use crate::state::AppState;

/// Provider 信息
#[derive(Debug, Clone, Serialize, Deserialize)]
#[allow(dead_code)]
pub struct ProviderInfo {
    pub id: i64,
    pub name: String,
    pub display_name: String,
    pub enabled: bool,
}

/// Account 信息
#[derive(Debug, Clone, Serialize, Deserialize)]
#[allow(dead_code)]
pub struct AccountInfo {
    pub id: i64,
    pub provider_id: i64,
    pub provider_name: String,
    pub username: String,
    pub enabled: bool,
    pub last_checkin: Option<String>,
}

// —— 通用辅助方法 ——

fn checkin_dir_str() -> Result<std::path::PathBuf, String> {
    get_checkin_dir().map_err(|e| format!("Failed to get checkin dir: {}", e))
}

async fn run_blocking<T, F>(task: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tokio::task::spawn_blocking(task)
        .await
        .map_err(|e| format!("Blocking task failed: {e}"))?
        .map_err(|error| display_label(&error))
}

// 标识仍是查询或操作的目标。不能把令牌形态的标识改成另一个可操作的键。
fn check_display_id(id: &str) -> Result<(), String> {
    if contains_token(id) {
        return Err("Invalid check-in ID".into());
    }
    Ok(())
}

fn mask_fields<'a>(fields: impl IntoIterator<Item = &'a mut Option<String>>) {
    for field in fields.into_iter().flatten() {
        if contains_token(field) {
            *field = "****".into();
        }
    }
}

fn result_for_display(mut result: CheckinExecutionResult) -> CheckinExecutionResult {
    result.account_name = display_label(&result.account_name);
    result.provider_name = display_label(&result.provider_name);
    mask_fields([
        &mut result.message,
        &mut result.error_code,
        &mut result.skip_reason,
        &mut result.reward,
    ]);
    result
}

#[derive(Debug, Clone, Serialize)]
pub struct StartCheckinJobResponse {
    pub job_id: String,
    pub snapshot: CheckinJobSnapshot,
}

#[derive(Debug, Clone)]
struct CheckinJobAccountMeta {
    account_id: String,
    account_name: String,
    provider_name: String,
}

fn build_failed_checkin_result_with_code(
    meta: &CheckinJobAccountMeta,
    message: impl Into<String>,
    error_code: &str,
) -> CheckinExecutionResult {
    CheckinExecutionResult {
        account_id: meta.account_id.clone(),
        account_name: meta.account_name.clone(),
        provider_name: meta.provider_name.clone(),
        status: CheckinStatus::Failed,
        message: Some(message.into()),
        error_code: Some(error_code.to_string()),
        skip_reason: None,
        reward: None,
        balance: None,
    }
}

fn provider_display_names(providers: Vec<CheckinProvider>) -> HashMap<String, String> {
    providers
        .into_iter()
        .filter(|provider| !contains_token(&provider.id))
        .map(|provider| (provider.id, display_label(&provider.name)))
        .collect()
}

async fn load_checkin_job_accounts(
    account_ids: Vec<String>,
) -> Result<Vec<CheckinJobAccountMeta>, String> {
    let checkin_dir = checkin_dir_str()?;
    run_blocking(move || {
        let account_manager = AccountManager::new(&checkin_dir);
        let provider_manager = ProviderManager::new();

        let mut deduped_ids = Vec::new();
        let mut seen = HashSet::new();
        for account_id in account_ids {
            check_display_id(&account_id)?;
            if seen.insert(account_id.clone()) {
                deduped_ids.push(account_id);
            }
        }

        let accounts = account_manager
            .load_all()
            .map_err(|e| format!("Failed to load accounts: {}", e))?;
        let account_map: HashMap<String, _> = accounts
            .into_iter()
            .map(|account| (account.id.clone(), account))
            .collect();

        let providers = provider_manager
            .load_all()
            .map_err(|e| format!("Failed to load providers: {}", e))?;
        let provider_map = provider_display_names(providers);

        let mut metas = Vec::with_capacity(deduped_ids.len());
        let mut missing = Vec::new();

        for account_id in deduped_ids {
            if let Some(account) = account_map.get(&account_id) {
                let provider_name = provider_map
                    .get(&account.provider_id)
                    .cloned()
                    .unwrap_or_else(|| display_label(&account.provider_id));
                metas.push(CheckinJobAccountMeta {
                    account_id: account.id.clone(),
                    account_name: display_label(&account.name),
                    provider_name,
                });
            } else {
                missing.push(account_id);
            }
        }

        if !missing.is_empty() {
            return Err(format!("Accounts not found: {}", missing.join(", ")));
        }

        Ok(metas)
    })
    .await
}

async fn emit_checkin_job_snapshot(
    app_handle: &AppHandle,
    event: &str,
    snapshot: &CheckinJobSnapshot,
) {
    if let Err(error) = app_handle.emit(event, snapshot.clone()) {
        tracing::warn!(event, ?error, job_id = %snapshot.job_id, "Failed to emit checkin job event");
    }

    let entry = checkin_job_entry(event, snapshot);
    let persist = should_persist(entry.level, &entry.event_type);
    record_monitoring_entry(app_handle, entry, persist).await;
}

/// Progress 事件专用：推送 delta 载荷 + 同步用 snapshot 构造 monitoring 条目。
/// 事件通道 `checkin:job-delta`，前端 applyDelta 合并到本地完整快照。
async fn emit_checkin_job_delta(
    app_handle: &AppHandle,
    snapshot: &CheckinJobSnapshot,
    delta: &CheckinJobDelta,
) {
    const EVENT: &str = "checkin:job-delta";
    if let Err(error) = app_handle.emit(EVENT, delta.clone()) {
        tracing::warn!(event = EVENT, ?error, job_id = %delta.job_id, "Failed to emit checkin job delta");
    }

    let entry = checkin_job_entry("checkin:job-progress", snapshot);
    let persist = should_persist(entry.level, &entry.event_type);
    record_monitoring_entry(app_handle, entry, persist).await;
}
async fn execute_checkin_job_accounts(
    app_handle: AppHandle,
    job_id: String,
    account_metas: Vec<CheckinJobAccountMeta>,
    checkin_dir: PathBuf,
    http_client: reqwest::Client,
) -> Result<(), String> {
    let semaphore = Arc::new(Semaphore::new(5));
    let mut join_set = JoinSet::new();

    for meta in account_metas {
        let app_handle = app_handle.clone();
        let job_id = job_id.clone();
        let checkin_dir = checkin_dir.clone();
        let http_client = http_client.clone();
        let semaphore = semaphore.clone();

        join_set.spawn(async move {
            let _permit = semaphore
                .acquire_owned()
                .await
                .map_err(|e| format!("Failed to acquire checkin permit: {}", e))?;

            let state = app_handle.state::<AppState>();
            if let Some((snapshot, delta)) = state
                .update_checkin_job_and_delta(&job_id, |job| job.mark_processing(&meta.account_id))
                .await
            {
                emit_checkin_job_delta(&app_handle, &snapshot, &delta).await;
            }

            let service = CheckinService::with_client(checkin_dir, http_client);
            let result =
                match timeout(Duration::from_secs(90), service.checkin(&meta.account_id)).await {
                    Ok(Ok(result)) => result,
                    // 透传服务层错误分类（waf_blocked/cookie_expired/crypto_error/...），
                    // task_error 仅保留给 spawn/JoinSet 等基础设施失败
                    Ok(Err(error)) => build_failed_checkin_result_with_code(
                        &meta,
                        format!("Checkin failed: {}", error),
                        error.error_code(),
                    ),
                    Err(_) => build_failed_checkin_result_with_code(&meta, "签到超时", "timeout"),
                };

            let state = app_handle.state::<AppState>();
            if let Some((snapshot, delta)) = state
                .update_checkin_job_and_delta(&job_id, |job| {
                    job.apply_result(result_for_display(result))
                })
                .await
            {
                emit_checkin_job_delta(&app_handle, &snapshot, &delta).await;
            }

            Ok::<(), String>(())
        });
    }

    let mut task_failed = false;
    while let Some(joined) = join_set.join_next().await {
        match joined {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                task_failed = true;
                tracing::warn!(job_id = %job_id, ?error, "Checkin account task failed");
            }
            Err(error) => {
                task_failed = true;
                tracing::warn!(job_id = %job_id, ?error, "Checkin account task join failed");
            }
        }
    }

    if task_failed {
        let state = app_handle.state::<AppState>();
        if let Some((snapshot, delta)) = state
            .update_checkin_job_and_delta(&job_id, |job| {
                job.mark_pending_failed("签到任务异常终止");
                if !matches!(
                    job.status,
                    CheckinJobStatus::Finished | CheckinJobStatus::TimedOut
                ) {
                    job.mark_finished(CheckinJobStatus::Finished);
                }
            })
            .await
        {
            emit_checkin_job_delta(&app_handle, &snapshot, &delta).await;
        }
    }

    Ok(())
}

async fn run_checkin_job(
    app_handle: AppHandle,
    job_id: String,
    account_metas: Vec<CheckinJobAccountMeta>,
    checkin_dir: PathBuf,
    http_client: reqwest::Client,
) {
    let execution = execute_checkin_job_accounts(
        app_handle.clone(),
        job_id.clone(),
        account_metas,
        checkin_dir,
        http_client,
    );

    match timeout(Duration::from_secs(600), execution).await {
        Ok(Ok(())) => {
            if let Some(snapshot) = app_handle
                .state::<AppState>()
                .get_checkin_job(&job_id)
                .await
            {
                emit_checkin_job_snapshot(&app_handle, "checkin:job-finished", &snapshot).await;
            }
        }
        Ok(Err(error)) => {
            tracing::error!(job_id = %job_id, ?error, "Checkin job failed");
            if let Some(snapshot) = app_handle
                .state::<AppState>()
                .update_checkin_job(&job_id, |job| {
                    job.mark_pending_failed(&format!("签到任务失败: {}", error));
                    if !matches!(
                        job.status,
                        CheckinJobStatus::Finished | CheckinJobStatus::TimedOut
                    ) {
                        job.mark_finished(CheckinJobStatus::Finished);
                    }
                })
                .await
            {
                emit_checkin_job_snapshot(&app_handle, "checkin:job-finished", &snapshot).await;
            }
        }
        Err(_) => {
            tracing::warn!(job_id = %job_id, "Checkin job timed out");
            if let Some(snapshot) = app_handle
                .state::<AppState>()
                .update_checkin_job(&job_id, |job| job.mark_timed_out())
                .await
            {
                emit_checkin_job_snapshot(&app_handle, "checkin:job-timeout", &snapshot).await;
            }
        }
    }
}

// —— Provider 管理 ——

#[ccr_tauri_command_macros::command]
pub async fn list_providers(_state: State<'_, AppState>) -> Result<Value, String> {
    run_blocking(|| {
        let manager = ProviderManager::new();
        // 旧数据兼容：按 name/base_url 回填缺失的 builtin_id（幂等，仅影响 NULL 行）
        if let Err(e) = manager.backfill_builtin_ids() {
            tracing::warn!("Failed to backfill provider builtin_id: {}", e);
        }
        let response = manager
            .list()
            .map_err(|e| format!("Failed to list providers: {}", e))?;
        serde_json::to_value(response).map_err(|e| format!("Serialization error: {}", e))
    })
    .await
}

#[ccr_tauri_command_macros::command]
pub async fn add_provider(_state: State<'_, AppState>, data: Value) -> Result<Value, String> {
    let req: CreateProviderRequest =
        serde_json::from_value(data).map_err(|e| format!("Invalid request data: {}", e))?;
    run_blocking(move || {
        let manager = ProviderManager::new();
        let provider = manager
            .create(req)
            .map_err(|e| format!("Failed to create provider: {}", e))?;
        serde_json::to_value(provider).map_err(|e| format!("Serialization error: {}", e))
    })
    .await
}

#[ccr_tauri_command_macros::command]
pub async fn update_provider(
    _state: State<'_, AppState>,
    id: String,
    data: Value,
) -> Result<Value, String> {
    let req: UpdateProviderRequest =
        serde_json::from_value(data).map_err(|e| format!("Invalid request data: {}", e))?;
    run_blocking(move || {
        let manager = ProviderManager::new();
        let provider = manager
            .update(&id, req)
            .map_err(|e| format!("Failed to update provider: {}", e))?;
        serde_json::to_value(provider).map_err(|e| format!("Serialization error: {}", e))
    })
    .await
}

#[ccr_tauri_command_macros::command]
pub async fn delete_provider(_state: State<'_, AppState>, id: String) -> Result<String, String> {
    let checkin_dir = checkin_dir_str()?;
    run_blocking(move || {
        let provider_manager = ProviderManager::new();
        let account_manager = AccountManager::new(&checkin_dir);

        let has_accounts = account_manager
            .has_accounts_for_provider(&id)
            .map_err(|e| format!("Failed to check accounts: {}", e))?;

        provider_manager
            .delete(&id, has_accounts)
            .map_err(|e| format!("Failed to delete provider: {}", e))?;

        Ok(format!("Provider {} deleted", display_label(&id)))
    })
    .await
}

#[ccr_tauri_command_macros::command]
pub async fn test_provider_connection(
    _state: State<'_, AppState>,
    id: String,
) -> Result<Value, String> {
    run_blocking(move || {
        // Validate the provider exists and return its configuration as a test result
        check_display_id(&id)?;
        let provider_manager = ProviderManager::new();
        let provider = provider_manager
            .get(&id)
            .map_err(|e| format!("Provider not found: {}", e))?;

        Ok(serde_json::json!({
            "success": true,
            "provider_id": provider.id,
            "provider_name": display_label(&provider.name),
            "base_url": display_label(&provider.base_url),
            "message": "Provider configuration is valid"
        }))
    })
    .await
}

// —— Account 管理 ——

#[ccr_tauri_command_macros::command]
pub async fn list_accounts(
    _state: State<'_, AppState>,
    provider_id: Option<String>,
) -> Result<Value, String> {
    let checkin_dir = checkin_dir_str()?;
    run_blocking(move || {
        let account_manager = AccountManager::new(&checkin_dir);
        let provider_manager = ProviderManager::new();
        let balance_manager = BalanceManager::new();

        // Get accounts
        let mut accounts = if let Some(pid) = provider_id.as_deref() {
            account_manager
                .list_by_provider(pid)
                .map_err(|e| format!("Failed to list accounts: {}", e))?
        } else {
            account_manager
                .list()
                .map_err(|e| format!("Failed to list accounts: {}", e))?
                .accounts
        };

        // Enrich with provider names and balance data
        let providers = provider_manager.load_all().unwrap_or_default();
        let provider_map = provider_display_names(providers);

        let balance_map = balance_manager.get_latest_map().unwrap_or_default();

        for account in &mut accounts {
            if let Some(name) = provider_map.get(&account.provider_id) {
                account.provider_name = Some(name.clone());
            }
            if let Some(balance) = balance_map.get(&account.id) {
                account.latest_balance = Some(balance.remaining_quota);
                account.balance_currency = Some(display_label(&balance.currency));
                account.total_quota = Some(balance.total_quota);
                account.total_consumed = Some(balance.used_quota);
            }
        }

        let total = accounts.len();
        Ok(serde_json::json!({ "accounts": accounts, "total": total }))
    })
    .await
}

#[ccr_tauri_command_macros::command]
pub async fn add_account(_state: State<'_, AppState>, data: Value) -> Result<Value, String> {
    let checkin_dir = checkin_dir_str()?;
    let req: CreateAccountRequest =
        serde_json::from_value(data).map_err(|e| format!("Invalid request data: {}", e))?;
    run_blocking(move || {
        let account_manager = AccountManager::new(&checkin_dir);
        let account = account_manager
            .create(req)
            .map_err(|e| format!("Failed to create account: {}", e))?;
        let info = account_manager.saved_info(&account);
        serde_json::to_value(info).map_err(|e| format!("Serialization error: {}", e))
    })
    .await
}

#[ccr_tauri_command_macros::command]
pub async fn update_account(
    _state: State<'_, AppState>,
    id: String,
    data: Value,
) -> Result<Value, String> {
    let checkin_dir = checkin_dir_str()?;
    let req: UpdateAccountRequest =
        serde_json::from_value(data).map_err(|e| format!("Invalid request data: {}", e))?;
    run_blocking(move || {
        let account_manager = AccountManager::new(&checkin_dir);
        let account = account_manager
            .update(&id, req)
            .map_err(|e| format!("Failed to update account: {}", e))?;
        let info = account_manager.saved_info(&account);
        serde_json::to_value(info).map_err(|e| format!("Serialization error: {}", e))
    })
    .await
}

#[ccr_tauri_command_macros::command]
pub async fn delete_account(_state: State<'_, AppState>, id: String) -> Result<String, String> {
    let checkin_dir = checkin_dir_str()?;
    run_blocking(move || {
        let account_manager = AccountManager::new(&checkin_dir);

        account_manager
            .delete(&id)
            .map_err(|e| format!("Failed to delete account: {}", e))?;

        Ok(format!("Account {} deleted", display_label(&id)))
    })
    .await
}

#[ccr_tauri_command_macros::command]
pub async fn batch_delete_accounts(
    _state: State<'_, AppState>,
    ids: Vec<String>,
) -> Result<String, String> {
    let checkin_dir = checkin_dir_str()?;
    run_blocking(move || {
        let account_manager = AccountManager::new(&checkin_dir);

        let mut deleted = 0usize;
        let mut errors: Vec<String> = Vec::new();

        for id in &ids {
            match account_manager.delete(id) {
                Ok(()) => {
                    deleted += 1;
                }
                Err(e) => errors.push(format!("{}: {}", id, e)),
            }
        }

        if errors.is_empty() {
            Ok(format!("Deleted {} accounts", deleted))
        } else {
            Err(format!(
                "Deleted {} accounts, errors: {}",
                deleted,
                errors.join("; ")
            ))
        }
    })
    .await
}

// —— 签到执行 ——

#[ccr_tauri_command_macros::command]
pub async fn execute_checkin(
    state: State<'_, AppState>,
    account_id: String,
) -> Result<Value, String> {
    check_display_id(&account_id)?;
    let checkin_dir = checkin_dir_str()?;
    let service = CheckinService::with_client(checkin_dir, state.http_client.clone());

    let result = service
        .checkin(&account_id)
        .await
        .map_err(|e| display_label(&format!("Checkin failed: {}", e)))?;

    serde_json::to_value(result_for_display(result))
        .map_err(|e| format!("Serialization error: {}", e))
}

#[ccr_tauri_command_macros::command]
pub async fn batch_checkin(
    state: State<'_, AppState>,
    account_ids: Vec<String>,
) -> Result<Value, String> {
    for id in &account_ids {
        check_display_id(id)?;
    }
    let checkin_dir = checkin_dir_str()?;
    let service = CheckinService::with_client(checkin_dir, state.http_client.clone());

    let results: Vec<_> = service
        .batch_checkin(&account_ids)
        .await
        .into_iter()
        .map(result_for_display)
        .collect();

    let mut success = 0usize;
    let mut already_checked_in = 0usize;
    let mut failed = 0usize;
    let mut skipped = 0usize;

    for result in &results {
        match result.status {
            ccr_checkin::models::checkin::CheckinStatus::Success => success += 1,
            ccr_checkin::models::checkin::CheckinStatus::AlreadyCheckedIn => {
                already_checked_in += 1
            }
            ccr_checkin::models::checkin::CheckinStatus::Failed => failed += 1,
            ccr_checkin::models::checkin::CheckinStatus::Skipped => skipped += 1,
        }
    }

    let response = serde_json::json!({
        "results": results,
        "summary": {
            "total": results.len(),
            "success": success,
            "already_checked_in": already_checked_in,
            "failed": failed,
            "skipped": skipped
        }
    });

    Ok(response)
}

#[ccr_tauri_command_macros::command]
pub async fn start_checkin_job(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    account_ids: Vec<String>,
) -> Result<Value, String> {
    let account_metas = load_checkin_job_accounts(account_ids).await?;
    if account_metas.is_empty() {
        return Err("No accounts selected for checkin".to_string());
    }

    let job_id = format!("checkin-{}", Uuid::new_v4());
    let logs = account_metas
        .iter()
        .map(|meta| {
            CheckinJobLogEntry::pending(
                meta.account_id.clone(),
                meta.account_name.clone(),
                meta.provider_name.clone(),
            )
        })
        .collect();
    let snapshot = CheckinJobSnapshot::new(job_id.clone(), logs);
    state.insert_checkin_job(snapshot.clone()).await;

    let response = StartCheckinJobResponse {
        job_id: job_id.clone(),
        snapshot: snapshot.clone(),
    };

    let checkin_dir = checkin_dir_str()?;
    let http_client = state.http_client.clone();
    tauri::async_runtime::spawn(run_checkin_job(
        app_handle,
        job_id,
        account_metas,
        checkin_dir,
        http_client,
    ));

    serde_json::to_value(response).map_err(|e| format!("Serialization error: {}", e))
}

#[ccr_tauri_command_macros::command]
pub async fn get_checkin_job_status(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<Value, String> {
    let snapshot = state
        .get_checkin_job(&job_id)
        .await
        .ok_or_else(|| format!("Checkin job '{}' not found", display_label(&job_id)))?;

    serde_json::to_value(snapshot).map_err(|e| format!("Serialization error: {}", e))
}

fn records_for_display(mut response: CheckinRecordsResponse) -> Result<Value, String> {
    let before = response.records.len();
    response.records.retain_mut(|record| {
        if contains_token(&record.account_id) || contains_token(&record.id) {
            return false;
        }
        mask_fields([
            &mut record.account_name,
            &mut record.provider_name,
            &mut record.message,
            &mut record.error_code,
            &mut record.reward,
        ]);
        true
    });
    // 高级查询返回的是整个结果集的计数，不是本页行数。
    response.total = response
        .total
        .saturating_sub(before - response.records.len());
    serde_json::to_value(response).map_err(|e| format!("Serialization error: {}", e))
}

#[ccr_tauri_command_macros::command]
#[allow(clippy::too_many_arguments)]
pub async fn get_checkin_records(
    _state: State<'_, AppState>,
    account_id: Option<String>,
    limit: Option<usize>,
    status: Option<String>,
    provider_id: Option<String>,
    keyword: Option<String>,
    page: Option<usize>,
    page_size: Option<usize>,
) -> Result<Value, String> {
    run_blocking(move || {
        let record_manager = RecordManager::new();

        // 任一高级过滤/分页参数出现即走 SQL 级过滤；否则保留旧 limit 语义（兼容存量调用）
        let use_advanced = status.is_some()
            || provider_id.is_some()
            || keyword.is_some()
            || page.is_some()
            || page_size.is_some();

        let response = if use_advanced {
            let page = page.unwrap_or(1).max(1);
            let page_size = page_size.or(limit).unwrap_or(20).clamp(1, 500);
            let (records, total) = record_manager
                .get_paginated_advanced(
                    status.as_deref(),
                    account_id.as_deref(),
                    provider_id.as_deref(),
                    keyword.as_deref(),
                    page,
                    page_size,
                )
                .map_err(|e| format!("Failed to get records: {}", e))?;
            CheckinRecordsResponse {
                records: records.into_iter().map(Into::into).collect(),
                total,
            }
        } else if let Some(aid) = account_id.as_deref() {
            record_manager
                .get_by_account(aid, limit)
                .map_err(|e| format!("Failed to get records: {}", e))?
        } else {
            record_manager
                .get_all(limit)
                .map_err(|e| format!("Failed to get records: {}", e))?
        };

        records_for_display(response)
    })
    .await
}

// —— Balance 查询 ——

#[ccr_tauri_command_macros::command]
pub async fn get_balance(state: State<'_, AppState>, account_id: String) -> Result<Value, String> {
    check_display_id(&account_id)?;
    let checkin_dir = checkin_dir_str()?;
    let service = CheckinService::with_client(checkin_dir, state.http_client.clone());

    let mut snapshot = service
        .query_balance(&account_id)
        .await
        .map_err(|e| display_label(&format!("Failed to query balance: {}", e)))?;

    snapshot.currency = display_label(&snapshot.currency);
    serde_json::to_value(snapshot).map_err(|e| format!("Serialization error: {}", e))
}

#[ccr_tauri_command_macros::command]
pub async fn get_balance_history(
    _state: State<'_, AppState>,
    account_id: String,
    days: Option<usize>,
) -> Result<Value, String> {
    run_blocking(move || {
        let balance_manager = BalanceManager::new();
        let history = balance_manager
            .get_history(&account_id, days)
            .map_err(|e| format!("Failed to get balance history: {}", e))?;
        history_for_display(history)
    })
    .await
}

fn history_for_display(mut response: ccr_checkin::BalanceHistoryResponse) -> Result<Value, String> {
    check_display_id(&response.account_id)?;
    let mut previous = None;
    for row in response.history.iter_mut().rev() {
        row.currency = display_label(&row.currency);
        if row.currency == "****"
            || row.currency.trim().is_empty()
            || previous != Some(&row.currency)
        {
            row.change = None;
        }
        previous = Some(&row.currency);
    }
    serde_json::to_value(response).map_err(|e| format!("Serialization error: {}", e))
}

#[ccr_tauri_command_macros::command]
pub async fn get_balance_stats(_state: State<'_, AppState>) -> Result<Value, String> {
    run_blocking(|| {
        let balance_manager = BalanceManager::new();
        let balance_map = balance_manager
            .get_latest_map()
            .map_err(|e| format!("Failed to get balances: {}", e))?;

        Ok(balance_stats_for_display(balance_map))
    })
    .await
}

fn balance_stats_for_display(balance_map: HashMap<String, BalanceSnapshot>) -> Value {
    let mut balances: Vec<_> = balance_map
        .into_values()
        .filter(|row| !contains_token(&row.account_id) && !contains_token(&row.id))
        .collect();
    // 旧端三个汇总字段只表示美元。保留各站原单位，缺少美元时不伪造零余额。
    let mut dollars = None;
    for row in &mut balances {
        row.currency = display_label(&row.currency);
        if ccr_checkin::overview::known_unit(&row.currency) == Some("USD") {
            let (remaining, quota, used) = dollars.get_or_insert((0., 0., 0.));
            *remaining += row.remaining_quota;
            *quota += row.total_quota;
            *used += row.used_quota;
        }
    }
    serde_json::json!({
        "total_accounts": balances.len(),
        "total_remaining_quota": dollars.map(|v| v.0),
        "total_quota": dollars.map(|v| v.1),
        "total_used_quota": dollars.map(|v| v.2),
        "balances": balances
    })
}

// —— Export 导出 ——

#[ccr_tauri_command_macros::command]
pub async fn export_checkin_data(
    _state: State<'_, AppState>,
    options: Value,
) -> Result<Value, String> {
    let checkin_dir = checkin_dir_str()?;
    let opts: ExportOptions =
        serde_json::from_value(options).map_err(|e| format!("Invalid export options: {}", e))?;
    run_blocking(move || {
        let export_manager = ExportManager::new(&checkin_dir);
        let data = export_manager
            .export(&opts)
            .map_err(|e| format!("Failed to export data: {}", e))?;
        serde_json::to_value(data).map_err(|e| format!("Serialization error: {}", e))
    })
    .await
}

#[ccr_tauri_command_macros::command]
pub async fn export_checkin_stats(_state: State<'_, AppState>) -> Result<Value, String> {
    let checkin_dir = checkin_dir_str()?;
    run_blocking(move || {
        let service = CheckinService::new(checkin_dir);

        let stats = service
            .get_today_stats()
            .map_err(|e| format!("Failed to get stats: {}", e))?;

        serde_json::to_value(stats).map_err(|e| format!("Serialization error: {}", e))
    })
    .await
}

// —— CDK 充值 ——

// CDK 回执允许嵌套站点响应。仅处理返回副本，保留实际充值状态和普通字段。
fn mask_cdk_receipt(value: &mut Value) {
    match value {
        Value::String(text) if contains_token(text) => *text = "****".into(),
        Value::Object(fields) => {
            fields.retain(|name, _| !contains_token(name));
            fields.values_mut().for_each(mask_cdk_receipt);
        }
        Value::Array(items) => items.iter_mut().for_each(mask_cdk_receipt),
        _ => {}
    }
}

#[ccr_tauri_command_macros::command]
pub async fn execute_cdk_recharge(
    state: State<'_, AppState>,
    account_id: String,
    cdk_code: String,
) -> Result<Value, String> {
    let mut result = ccr_checkin::services::cdk_recharge::execute(
        &checkin_dir_str()?,
        ccr_db::database::DbAccess::Global,
        state.http_client.clone(),
        &account_id,
        &ccr_core::Secret::new(cdk_code),
    )
    .await
    .map_err(|error| display_label(&error))?;
    mask_cdk_receipt(&mut result);
    Ok(result)
}

#[ccr_tauri_command_macros::command]
pub async fn get_cdk_history(
    _state: State<'_, AppState>,
    account_id: Option<String>,
) -> Result<Value, String> {
    run_blocking(move || {
        // CDK history is not separately stored; return checkin records as a proxy
        let record_manager = RecordManager::new();

        let response = if let Some(aid) = account_id.as_deref() {
            record_manager
                .get_by_account(aid, Some(50))
                .map_err(|e| format!("Failed to get CDK history: {}", e))?
        } else {
            record_manager
                .get_all(Some(50))
                .map_err(|e| format!("Failed to get CDK history: {}", e))?
        };

        records_for_display(response)
    })
    .await
}

// —— WAF Cookie 管理 ——

#[ccr_tauri_command_macros::command]
pub async fn list_waf_cookies(_state: State<'_, AppState>) -> Result<Value, String> {
    run_blocking(|| {
        // WafCookieManager provides per-provider lookup; list all by getting all providers
        let provider_manager = ProviderManager::new();
        let providers = provider_manager.load_all().unwrap_or_default();

        let waf_manager = WafCookieManager::new();
        let mut waf_entries: Vec<Value> = Vec::new();

        for provider in providers
            .iter()
            .filter(|provider| !contains_token(&provider.id))
        {
            if let Ok(Some(cookies)) = waf_manager.get_valid(&provider.id) {
                waf_entries.push(serde_json::json!({
                    "provider_id": provider.id,
                    "provider_name": display_label(&provider.name),
                    "cookies": cookies
                }));
            }
        }

        Ok(serde_json::json!({
            "waf_cookies": waf_entries,
            "total": waf_entries.len()
        }))
    })
    .await
}

#[ccr_tauri_command_macros::command]
pub async fn add_waf_cookie(
    _state: State<'_, AppState>,
    provider_id: String,
    cookie: String,
) -> Result<Value, String> {
    check_display_id(&provider_id)?;
    let cookies = parse_waf_cookies(&cookie)?;

    run_blocking(move || {
        let waf_manager = WafCookieManager::new();
        waf_manager
            .save(&provider_id, cookies.clone())
            .map_err(|e| format!("Failed to save WAF cookie: {}", e))?;

        Ok(serde_json::json!({
            "provider_id": provider_id,
            "cookies_count": cookies.len(),
            "message": "WAF cookies saved successfully"
        }))
    })
    .await
}

fn parse_waf_cookies(cookie: &str) -> Result<HashMap<String, String>, String> {
    if contains_token(cookie) {
        return Err("No valid cookies provided".into());
    }
    let cookies: HashMap<String, String> = serde_json::from_str(cookie)
        .unwrap_or_else(|_| WafCookieManager::parse_cookie_pairs(cookie));
    if cookies.is_empty() {
        return Err("No valid cookies provided".into());
    }
    Ok(cookies)
}

#[ccr_tauri_command_macros::command]
pub async fn delete_waf_cookie(_state: State<'_, AppState>, id: String) -> Result<String, String> {
    run_blocking(move || {
        // `id` is treated as provider_id for WAF cookies
        let waf_manager = WafCookieManager::new();
        let deleted = waf_manager
            .delete(&id)
            .map_err(|e| format!("Failed to delete WAF cookie: {}", e))?;

        if deleted {
            Ok(format!(
                "WAF cookies for provider {} deleted",
                display_label(&id)
            ))
        } else {
            Ok(format!(
                "No WAF cookies found for provider {}",
                display_label(&id)
            ))
        }
    })
    .await
}

// —— 内置 Provider 与导入导出 ——

#[ccr_tauri_command_macros::command]
pub async fn list_builtin_providers() -> Result<Value, String> {
    run_blocking(|| {
        use ccr_checkin::managers::checkin::builtin_providers::get_builtin_providers;
        let providers = get_builtin_providers();
        let total = providers.len();
        Ok(serde_json::json!({
            "providers": providers,
            "total": total,
        }))
    })
    .await
}

#[ccr_tauri_command_macros::command]
pub async fn add_builtin_provider(provider_id: String) -> Result<Value, String> {
    run_blocking(move || {
        use ccr_checkin::managers::checkin::builtin_providers::get_builtin_providers;

        let providers = get_builtin_providers();
        let builtin = providers
            .iter()
            .find(|p| p.id == provider_id)
            .ok_or_else(|| format!("Builtin provider '{}' not found", provider_id))?;

        let checkin_provider = builtin.to_checkin_provider();

        let manager = ProviderManager::new();
        let req = CreateProviderRequest {
            name: checkin_provider.name,
            base_url: checkin_provider.base_url,
            checkin_path: Some(checkin_provider.checkin_path),
            balance_path: Some(checkin_provider.balance_path),
            user_info_path: Some(checkin_provider.user_info_path),
            auth_header: Some(checkin_provider.auth_header),
            auth_prefix: Some(checkin_provider.auth_prefix),
            // 落库记录内置站来源，后续 CDK/WAF 反查不再依赖 name
            builtin_id: checkin_provider.builtin_id,
        };
        let provider = manager
            .create(req)
            .map_err(|e| format!("Failed to create provider: {}", e))?;
        serde_json::to_value(provider).map_err(|e| format!("Serialization error: {}", e))
    })
    .await
}

#[ccr_tauri_command_macros::command]
pub async fn get_checkin_account_cookies(
    _state: State<'_, AppState>,
    account_id: String,
) -> Result<Value, String> {
    let checkin_dir = checkin_dir_str()?;
    run_blocking(move || {
        let account_manager = AccountManager::new(&checkin_dir);

        let (cookies_json, api_user) =
            account_manager.get_cookies_json(&account_id).map_err(|_| {
                "Could not read account cookies. Check the account and original device key."
                    .to_owned()
            })?;

        Ok(serde_json::json!({
            "account_id": account_id,
            // 编辑表单回填需要原文：显式 expose（掩码化改造属 typed-ipc 任务）
            "cookies_json": cookies_json.expose(),
            "api_user": api_user,
        }))
    })
    .await
}

#[ccr_tauri_command_macros::command]
pub async fn export_checkin_config(options: Option<Value>) -> Result<Value, String> {
    let checkin_dir = checkin_dir_str()?;
    let opts: ccr_checkin::models::checkin::ExportOptions = if let Some(v) = options {
        serde_json::from_value(v).map_err(|e| format!("Invalid export options: {}", e))?
    } else {
        ccr_checkin::models::checkin::ExportOptions::default()
    };
    run_blocking(move || {
        let export_manager = ExportManager::new(&checkin_dir);
        let data = export_manager
            .export(&opts)
            .map_err(|e| format!("Failed to export config: {}", e))?;
        serde_json::to_value(data).map_err(|e| format!("Serialization error: {}", e))
    })
    .await
}

#[ccr_tauri_command_macros::command]
pub async fn preview_checkin_import(data: Value) -> Result<Value, String> {
    let checkin_dir = checkin_dir_str()?;
    let export_data: ccr_checkin::models::checkin::ExportData =
        serde_json::from_value(data).map_err(|e| format!("Invalid import data: {}", e))?;
    run_blocking(move || {
        let export_manager = ExportManager::new(&checkin_dir);
        let preview = export_manager
            .preview_import(&export_data)
            .map_err(|e| format!("Failed to preview import: {}", e))?;
        serde_json::to_value(preview).map_err(|e| format!("Serialization error: {}", e))
    })
    .await
}

#[ccr_tauri_command_macros::command]
pub async fn import_checkin_config(data: Value, options: Option<Value>) -> Result<Value, String> {
    let checkin_dir = checkin_dir_str()?;
    let export_data: ccr_checkin::models::checkin::ExportData =
        serde_json::from_value(data).map_err(|e| format!("Invalid import data: {}", e))?;
    let import_opts: ccr_checkin::models::checkin::ImportOptions = if let Some(v) = options {
        serde_json::from_value(v).map_err(|e| format!("Invalid import options: {}", e))?
    } else {
        ccr_checkin::models::checkin::ImportOptions::default()
    };
    run_blocking(move || {
        let export_manager = ExportManager::new(&checkin_dir);
        let result = export_manager
            .import(export_data, &import_opts)
            .map_err(|e| format!("Failed to import config: {}", e))?;
        serde_json::to_value(result).map_err(|e| format!("Serialization error: {}", e))
    })
    .await
}

// —— Dashboard ——

#[ccr_tauri_command_macros::command]
pub async fn get_account_dashboard(
    _state: State<'_, AppState>,
    account_id: String,
    year: Option<i32>,
    month: Option<u32>,
    days: Option<u32>,
) -> Result<Value, String> {
    let checkin_dir = checkin_dir_str()?;
    run_blocking(move || {
        let service = CheckinService::new(checkin_dir);

        let now = chrono::Local::now();
        let y = year.unwrap_or(now.year());
        let m = month.unwrap_or(now.month());
        let d = days.unwrap_or(30);

        let dashboard = service
            .get_account_dashboard(&account_id, y, m, d)
            .map_err(|e| format!("Failed to get dashboard: {}", e))?;

        dashboard_for_display(dashboard)
    })
    .await
}

fn dashboard_for_display(mut dashboard: CheckinAccountDashboardResponse) -> Result<Value, String> {
    let account = &mut dashboard.account;
    for id in [
        &account.id,
        &account.provider_id,
        &dashboard.calendar.account_id,
        &dashboard.trend.account_id,
    ] {
        check_display_id(id)?;
    }
    account.name = display_label(&account.name);
    account.provider_name = display_label(&account.provider_name);
    mask_fields([&mut account.balance_currency]);
    serde_json::to_value(dashboard).map_err(|e| format!("Serialization error: {}", e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ccr_checkin::core::error::CheckinServiceError;

    #[test]
    fn waf_input_cannot_hide_a_token_behind_a_duplicate_key() {
        let suffix = "x".repeat(43);
        for raw in [
            format!(r#"{{"cf_clearance":"nap\u005f{suffix}","cf_clearance":"ordinary"}}"#),
            format!("cf_clearance=nap_{suffix}; cf_clearance=ordinary"),
        ] {
            assert!(!parse_waf_cookies(&raw).unwrap_err().contains(&suffix));
        }
        for raw in [r#"{"cf_clearance":"ordinary"}"#, "cf_clearance=ordinary"] {
            assert_eq!(parse_waf_cookies(raw).unwrap()["cf_clearance"], "ordinary");
        }
    }

    #[test]
    fn balance_stats_only_total_dollars_and_distinguish_zero_from_no_dollars() {
        let row = |id: &str, unit: &str, n: f64| {
            (
                id.to_owned(),
                BalanceSnapshot::new(id.into(), n + 1., 1., n, unit.into()),
            )
        };
        let quota = row("site", "quota · https://fixture.invalid", 100.);
        let dollars = row("usd", "USD", 2.);
        let stats = balance_stats_for_display(HashMap::from([
            quota.clone(),
            dollars,
            row("cny", "CNY", 7.),
        ]));
        assert_eq!(stats["total_remaining_quota"], 2.);
        assert_eq!(stats["total_quota"], 3.);
        assert_eq!(stats["total_used_quota"], 1.);
        assert_eq!(stats["total_accounts"], 3);
        assert_eq!(stats["balances"].as_array().unwrap().len(), 3);
        assert_eq!(
            balance_stats_for_display(HashMap::from([row("zero", "USD", 0.)]))["total_remaining_quota"],
            0.
        );
        let unknown = balance_stats_for_display(HashMap::from([quota, row("unknown", "", 42.)]));
        for key in ["total_remaining_quota", "total_quota", "total_used_quota"] {
            assert!(unknown[key].is_null());
        }
    }

    #[test]
    fn records_hide_unsafe_ids_before_counting_and_paging_the_same_matching_rows() {
        use ccr_db::database::{self, DbAccess};
        let pool = database::create_memory_pool().unwrap();
        pool.get()
            .unwrap()
            .execute_batch(database::schema::CREATE_TABLES_SQL)
            .unwrap();
        let manager = RecordManager::with_db(DbAccess::Pool(pool));
        let token = format!("nap_{}", "t".repeat(43));
        for index in 0..7 {
            let mut record =
                ccr_checkin::CheckinRecord::failed("account".into(), "page fixture".into(), None);
            record.id = format!("r-{index}");
            record.checked_in_at = chrono::DateTime::from_timestamp(index, 0).unwrap();
            if index == 6 {
                record.id = token.clone();
            } else if index == 0 {
                record.account_id = token.clone();
            }
            manager.add(record).unwrap();
        }
        let read = |page, size| {
            let (records, total) = manager
                .get_paginated_advanced(Some("failed"), None, None, Some("fixture"), page, size)
                .unwrap();
            records_for_display(CheckinRecordsResponse {
                records: records.into_iter().map(Into::into).collect(),
                total,
            })
            .unwrap()
        };
        let first = read(1, 5);
        assert_eq!(first["total"], 5);
        assert_eq!(first["records"].as_array().unwrap().len(), 5);
        assert_eq!(first["records"][0]["id"], "r-5");
        assert_eq!(first["records"][4]["id"], "r-1");
        for page in [2, usize::MAX] {
            let empty = read(page, 5);
            assert_eq!(empty["total"], 5);
            assert_eq!(empty["records"], serde_json::json!([]));
        }
        let last = read(2, 3);
        assert_eq!(last["records"].as_array().unwrap().len(), 2);
        assert_eq!(last["records"][0]["id"], "r-2");
        assert_eq!(last["total"], 5);
        assert_eq!(manager.get_all_raw().unwrap().len(), 7);
    }

    #[test]
    fn checkin_and_cdk_records_exclude_unsafe_ids_and_mask_old_values() {
        let token = format!("nap_{}", "h".repeat(43));
        let mut row: ccr_checkin::CheckinRecordInfo = ccr_checkin::CheckinRecord::success(
            "ordinary-id".into(),
            Some(token.clone()),
            Some(token.clone()),
        )
        .into();
        row.account_name = Some(token.clone());
        row.provider_name = Some("Known".into());
        row.error_code = Some(token.clone());
        let mut bad_id = row.clone();
        bad_id.id = token.clone();
        let mut bad_account = row.clone();
        bad_account.account_id = token.clone();
        let view = records_for_display(CheckinRecordsResponse {
            records: vec![row.clone(), bad_id, bad_account],
            total: 12,
        })
        .unwrap();
        assert!(!view.to_string().contains(&token));
        assert_eq!(view["records"].as_array().unwrap().len(), 1);
        assert_eq!(view["records"][0]["id"], row.id);
        assert_eq!(view["records"][0]["provider_name"], "Known");
        assert_eq!(view["records"][0]["account_id"], "ordinary-id");
        assert_eq!(view["total"], 10);
        assert_eq!(row.message.as_deref(), Some(token.as_str()));
    }

    #[test]
    fn balance_history_and_receipts_hide_old_tokens_without_changing_normal_identifiers() {
        let token = format!("nap_{}", "b".repeat(43));
        let mut snapshot = BalanceSnapshot::new("normal".into(), 3., 1., 2., "USD".into());
        let mut recent = ccr_checkin::BalanceHistoryItem::from(&snapshot);
        recent.change = Some(1.);
        let mut old = recent.clone();
        old.currency = token.clone();
        let history = history_for_display(ccr_checkin::BalanceHistoryResponse {
            account_id: "normal".into(),
            history: vec![recent.clone(), recent, old],
            total: 3,
        })
        .unwrap();
        assert_eq!(history["history"][0]["change"], 1.);
        assert!(history["history"][1]["change"].is_null());
        assert!(!history.to_string().contains(&token));
        snapshot.currency = token.clone();
        let mut unsafe_row = snapshot.clone();
        unsafe_row.account_id = token.clone();
        let stats = balance_stats_for_display(HashMap::from([
            ("normal".into(), snapshot),
            (token.clone(), unsafe_row),
        ]));
        assert_eq!(stats["total_accounts"], 1);
        assert!(!stats.to_string().contains(&token));
        let result = result_for_display(build_failed_checkin_result_with_code(
            &test_meta(),
            token.clone(),
            "crypto_error",
        ));
        assert_eq!(result.account_id, "acc-1");
        assert_eq!(result.error_code.as_deref(), Some("crypto_error"));
        assert_eq!(result.message.as_deref(), Some("****"));
        assert!(check_display_id(&token).is_err());
    }

    #[test]
    fn cdk_display_keeps_outcome_without_echoing_nested_token_keys_or_values() {
        let token = format!("nap_{}", "k".repeat(43));
        let mut receipt = serde_json::json!({
            "success":true,"response":token,
            "history":[{"label":"ordinary", "message":token, (token.clone()):true}]
        });
        mask_cdk_receipt(&mut receipt);
        assert_eq!(receipt["success"], true);
        assert_eq!(receipt["history"][0]["label"], "ordinary");
        assert!(!receipt.to_string().contains(&token));
    }

    #[test]
    fn dashboard_hides_old_names_and_rejects_unsafe_account_links() {
        let token = format!("nap_{}", "d".repeat(43));
        let fixture = serde_json::json!({
            "account": {
                "id":"account", "provider_id":"site", "enabled":true,
                "name":token, "provider_name":token, "balance_currency":token
            },
            "streak":{"current_streak":0, "longest_streak":0, "total_check_in_days":0},
            "calendar":{
                "account_id":"account", "year":2026, "month":2, "days":[],
                "month_stats":{
                    "total_days":28, "checked_in_days":0, "check_in_rate":0, "total_quota_increment":0
                }
            },
            "trend":{
                "account_id":"account", "start_date":"2026-02-01",
                "end_date":"2026-02-28", "data_points":[]
            }
        });
        let mut dashboard: CheckinAccountDashboardResponse =
            serde_json::from_value(fixture).unwrap();
        let view = dashboard_for_display(dashboard.clone()).unwrap();
        assert!(!view.to_string().contains(&token));
        assert_eq!(view["account"]["id"], "account");
        assert_eq!(view["account"]["provider_id"], "site");
        dashboard.account.provider_id = token.clone();
        assert!(
            !dashboard_for_display(dashboard)
                .unwrap_err()
                .contains(&token)
        );
    }

    #[test]
    fn checkin_provider_display_preserves_lookup_ids_and_hides_misplaced_tokens() {
        let token = format!("nap_{}", "t".repeat(43));
        let unsafe_name = CheckinProvider::new(token.clone(), "https://fixture.invalid".into());
        let ordinary = CheckinProvider::new("Local".into(), "https://local.invalid".into());
        let mut unsafe_id = ordinary.clone();
        unsafe_id.id = token.clone();
        let labels = provider_display_names(vec![unsafe_name.clone(), ordinary.clone(), unsafe_id]);
        assert_eq!(labels[&ordinary.id], "Local");
        assert_eq!(labels[&unsafe_name.id], "****");
        assert!(!labels.contains_key(&token));
    }

    fn test_meta() -> CheckinJobAccountMeta {
        CheckinJobAccountMeta {
            account_id: "acc-1".to_string(),
            account_name: "test-account".to_string(),
            provider_name: "TestProvider".to_string(),
        }
    }

    // Job 路径 Ok(Err(error)) 分支必须透传服务层 error_code，不得覆盖为 task_error
    #[test]
    fn job_failure_preserves_crypto_error_code() {
        let error = CheckinServiceError::Crypto("decrypt failed".to_string());
        let result = build_failed_checkin_result_with_code(
            &test_meta(),
            format!("Checkin failed: {}", error),
            error.error_code(),
        );

        assert_eq!(result.status, CheckinStatus::Failed);
        assert_eq!(result.error_code.as_deref(), Some("crypto_error"));
        assert_eq!(
            result.message.as_deref(),
            Some("Checkin failed: Crypto error: decrypt failed")
        );
    }

    #[test]
    fn job_failure_preserves_waf_blocked_error_code() {
        let error = CheckinServiceError::Api("检测到 WAF 挑战页面（响应为 HTML）".to_string());
        let result = build_failed_checkin_result_with_code(
            &test_meta(),
            format!("Checkin failed: {}", error),
            error.error_code(),
        );

        assert_eq!(result.error_code.as_deref(), Some("waf_blocked"));
    }
}
