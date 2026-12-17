// Checkin Repository - SQLite data access layer for checkin module
// Replaces JSON file storage for providers, accounts, records, and balances

pub mod balance_policy;
pub mod notifications;
pub mod overview;
pub mod schedule;

use super::checkin_history::AttemptStatus;
use chrono::{DateTime, NaiveTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashMap;
use tracing::debug;

use crate::models::checkin::{
    account::CheckinAccount,
    balance::BalanceSnapshot,
    provider::CheckinProvider,
    record::{CheckinRecord, CheckinStatus},
};

fn local_window() -> rusqlite::Result<(DateTime<Utc>, DateTime<Utc>)> {
    let now = chrono::Local::now();
    let midnight = now
        .date_naive()
        .and_time(NaiveTime::MIN)
        .and_local_timezone(chrono::Local)
        .earliest()
        .ok_or(rusqlite::Error::InvalidQuery)?;
    Ok((midnight.to_utc(), now.to_utc()))
}
// ═══════════════════════════════════════════════════════════
// Provider Operations
// ═══════════════════════════════════════════════════════════

/// Insert a new provider
#[allow(dead_code)]
pub fn insert_provider(
    conn: &Connection,
    provider: &CheckinProvider,
) -> Result<(), rusqlite::Error> {
    let created_at = provider.created_at.to_rfc3339();
    let updated_at = provider.updated_at.map(|dt| dt.to_rfc3339());

    let inserted = conn.execute(
        "INSERT INTO checkin_providers (id, name, base_url, checkin_path, balance_path,
         user_info_path, auth_header, auth_prefix, enabled, created_at, updated_at, builtin_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            provider.id,
            provider.name,
            provider.base_url,
            provider.checkin_path,
            provider.balance_path,
            provider.user_info_path,
            provider.auth_header,
            provider.auth_prefix,
            if provider.enabled { 1 } else { 0 },
            created_at,
            updated_at,
            provider.builtin_id,
        ],
    )?;

    if inserted != 1 {
        return Err(rusqlite::Error::StatementChangedRows(inserted));
    }
    debug!("Inserted check-in provider");
    Ok(())
}

/// Get all providers
#[allow(dead_code)]
pub fn get_all_providers(conn: &Connection) -> Result<Vec<CheckinProvider>, rusqlite::Error> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, name, base_url, checkin_path, balance_path, user_info_path,
                auth_header, auth_prefix, enabled, created_at, updated_at, builtin_id
         FROM checkin_providers
         ORDER BY name ASC",
    )?;

    let providers = stmt
        .query_map([], row_to_provider)?
        .collect::<Result<Vec<_>, _>>()?;

    Ok(providers)
}

/// Get provider by ID
#[allow(dead_code)]
pub fn get_provider_by_id(
    conn: &Connection,
    id: &str,
) -> Result<Option<CheckinProvider>, rusqlite::Error> {
    conn.query_row(
        "SELECT id, name, base_url, checkin_path, balance_path, user_info_path,
                auth_header, auth_prefix, enabled, created_at, updated_at, builtin_id
         FROM checkin_providers WHERE id = ?1",
        params![id],
        row_to_provider,
    )
    .optional()
}

/// Update provider
#[allow(dead_code)]
pub fn update_provider(
    conn: &Connection,
    provider: &CheckinProvider,
) -> Result<bool, rusqlite::Error> {
    let updated_at = Utc::now().to_rfc3339();

    let affected = conn.execute(
        "UPDATE checkin_providers SET
         name = ?1, base_url = ?2, checkin_path = ?3, balance_path = ?4,
         user_info_path = ?5, auth_header = ?6, auth_prefix = ?7, enabled = ?8, updated_at = ?9,
         builtin_id = ?10
         WHERE id = ?11",
        params![
            provider.name,
            provider.base_url,
            provider.checkin_path,
            provider.balance_path,
            provider.user_info_path,
            provider.auth_header,
            provider.auth_prefix,
            if provider.enabled { 1 } else { 0 },
            updated_at,
            provider.builtin_id,
            provider.id,
        ],
    )?;

    Ok(affected > 0)
}

/// Backfill builtin_id for a provider row only when it is still NULL
#[allow(dead_code)]
pub fn set_provider_builtin_id_if_missing(
    conn: &Connection,
    provider_id: &str,
    builtin_id: &str,
) -> Result<bool, rusqlite::Error> {
    let affected = conn.execute(
        "UPDATE checkin_providers SET builtin_id = ?1 WHERE id = ?2 AND builtin_id IS NULL",
        params![builtin_id, provider_id],
    )?;
    Ok(affected > 0)
}

pub fn provider_has_accounts(conn: &Connection, id: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM checkin_accounts WHERE provider_id=?1)",
        [id],
        |row| row.get(0),
    )
}

/// Delete provider by ID
#[allow(dead_code)]
pub fn delete_provider(conn: &Connection, id: &str) -> Result<bool, rusqlite::Error> {
    let deleted = conn.execute("DELETE FROM checkin_providers WHERE id = ?1", params![id])?;
    Ok(deleted > 0)
}

// ═══════════════════════════════════════════════════════════
// Account Operations
// ═══════════════════════════════════════════════════════════

/// Insert a new account
#[allow(dead_code)]
pub fn insert_account(conn: &Connection, account: &CheckinAccount) -> Result<(), rusqlite::Error> {
    let created_at = account.created_at.to_rfc3339();
    let updated_at = account.updated_at.map(|dt| dt.to_rfc3339());
    let last_checkin_at = account.last_checkin_at.map(|dt| dt.to_rfc3339());
    let last_balance_check_at = account.last_balance_check_at.map(|dt| dt.to_rfc3339());

    let inserted = conn.execute(
        "INSERT INTO checkin_accounts (id, provider_id, name, cookies_json_encrypted, api_user,
         enabled, created_at, updated_at, last_checkin_at, last_balance_check_at, extra_config)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            account.id,
            account.provider_id,
            account.name,
            account.cookies_json_encrypted,
            account.api_user,
            if account.enabled { 1 } else { 0 },
            created_at,
            updated_at,
            last_checkin_at,
            last_balance_check_at,
            account.extra_config,
        ],
    )?;

    if inserted != 1 {
        return Err(rusqlite::Error::StatementChangedRows(inserted));
    }
    debug!("Inserted check-in account");
    Ok(())
}

/// Get all accounts
#[allow(dead_code)]
pub fn get_all_accounts(conn: &Connection) -> Result<Vec<CheckinAccount>, rusqlite::Error> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, provider_id, name, cookies_json_encrypted, api_user, enabled,
                created_at, updated_at, last_checkin_at, last_balance_check_at, extra_config
         FROM checkin_accounts
         ORDER BY created_at DESC",
    )?;

    let accounts = stmt
        .query_map([], row_to_account)?
        .collect::<Result<Vec<_>, _>>()?;

    Ok(accounts)
}

/// Get accounts by provider ID
#[allow(dead_code)]
pub fn get_accounts_by_provider(
    conn: &Connection,
    provider_id: &str,
) -> Result<Vec<CheckinAccount>, rusqlite::Error> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, provider_id, name, cookies_json_encrypted, api_user, enabled,
                created_at, updated_at, last_checkin_at, last_balance_check_at, extra_config
         FROM checkin_accounts
         WHERE provider_id = ?1
         ORDER BY created_at DESC",
    )?;

    let accounts = stmt
        .query_map(params![provider_id], row_to_account)?
        .collect::<Result<Vec<_>, _>>()?;

    Ok(accounts)
}

/// Get enabled accounts
#[allow(dead_code)]
pub fn get_enabled_accounts(conn: &Connection) -> Result<Vec<CheckinAccount>, rusqlite::Error> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, provider_id, name, cookies_json_encrypted, api_user, enabled,
                created_at, updated_at, last_checkin_at, last_balance_check_at, extra_config
         FROM checkin_accounts
         WHERE enabled = 1
         ORDER BY created_at DESC",
    )?;

    let accounts = stmt
        .query_map([], row_to_account)?
        .collect::<Result<Vec<_>, _>>()?;

    Ok(accounts)
}

/// Get account by ID
#[allow(dead_code)]
pub fn get_account_by_id(
    conn: &Connection,
    id: &str,
) -> Result<Option<CheckinAccount>, rusqlite::Error> {
    conn.query_row(
        "SELECT id, provider_id, name, cookies_json_encrypted, api_user, enabled,
                created_at, updated_at, last_checkin_at, last_balance_check_at, extra_config
         FROM checkin_accounts WHERE id = ?1",
        params![id],
        row_to_account,
    )
    .optional()
}

/// Update an account, keeping already stored legacy associations readable.
/// A stale row must not move an account back to a since-deleted provider.
#[allow(dead_code)]
pub fn update_account(
    conn: &Connection,
    account: &CheckinAccount,
) -> Result<bool, rusqlite::Error> {
    let updated_at = Utc::now().to_rfc3339();
    let last_checkin_at = account.last_checkin_at.map(|dt| dt.to_rfc3339());
    let last_balance_check_at = account.last_balance_check_at.map(|dt| dt.to_rfc3339());

    let affected = conn.execute(
        "UPDATE checkin_accounts SET
         provider_id = ?1, name = ?2, cookies_json_encrypted = ?3, api_user = ?4,
         enabled = ?5, updated_at = ?6, last_checkin_at = ?7, last_balance_check_at = ?8,
         extra_config = ?9
         WHERE id = ?10 AND (provider_id = ?1 OR EXISTS (
             SELECT 1 FROM checkin_providers WHERE id = ?1
         ))",
        params![
            account.provider_id,
            account.name,
            account.cookies_json_encrypted,
            account.api_user,
            if account.enabled { 1 } else { 0 },
            updated_at,
            last_checkin_at,
            last_balance_check_at,
            account.extra_config,
            account.id,
        ],
    )?;

    Ok(affected > 0)
}

/// Delete account by ID
#[allow(dead_code)]
pub fn delete_account(conn: &Connection, id: &str) -> Result<bool, rusqlite::Error> {
    let deleted = conn.execute("DELETE FROM checkin_accounts WHERE id = ?1", params![id])?;
    Ok(deleted > 0)
}

/// Delete accounts by provider ID
#[allow(dead_code)]
pub fn delete_accounts_by_provider(
    conn: &Connection,
    provider_id: &str,
) -> Result<usize, rusqlite::Error> {
    let deleted = conn.execute(
        "DELETE FROM checkin_accounts WHERE provider_id = ?1",
        params![provider_id],
    )?;
    Ok(deleted)
}

// ═══════════════════════════════════════════════════════════
// Record Operations
// ═══════════════════════════════════════════════════════════

fn status_text(status: CheckinStatus) -> &'static str {
    match status {
        CheckinStatus::Success => "success",
        CheckinStatus::AlreadyCheckedIn => "already_checked_in",
        CheckinStatus::Failed => "failed",
        CheckinStatus::Skipped => "skipped",
    }
}

/// Classify a loaded receipt with the same rules as history and the day summary.
pub fn attempt_status(record: &CheckinRecord) -> AttemptStatus {
    AttemptStatus::from_storage(status_text(record.status), record.error_code.as_deref())
}

/// Apply a response only to the original unresolved attempt, preserving its timestamp.
pub fn resolve_attempt(conn: &Connection, record: &CheckinRecord) -> rusqlite::Result<bool> {
    Ok(conn.execute(
        "UPDATE checkin_records SET status=?3,message=?4,error_code=?5,reward=?6,
         balance_before=?7,balance_after=?8
         WHERE id=?1 AND account_id=?2 AND status='failed'
         AND error_code='result_unknown' AND checked_in_at=?9
         AND NOT EXISTS(SELECT 1 FROM checkin_records newer
                        WHERE newer.account_id=?2 AND newer.rowid>checkin_records.rowid)",
        params![
            record.id,
            record.account_id,
            status_text(record.status),
            record.message,
            record.error_code,
            record.reward,
            record.balance_before,
            record.balance_after,
            record.checked_in_at.to_rfc3339()
        ],
    )? == 1)
}

/// Insert a new checkin record
#[allow(dead_code)]
pub fn insert_record(conn: &Connection, record: &CheckinRecord) -> Result<(), rusqlite::Error> {
    let checked_in_at = record.checked_in_at.to_rfc3339();
    let status_str = status_text(record.status);

    let inserted = conn.execute(
        "INSERT INTO checkin_records (id, account_id, status, message, error_code, reward,
         balance_before, balance_after, checked_in_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            record.id,
            record.account_id,
            status_str,
            record.message,
            record.error_code,
            record.reward,
            record.balance_before,
            record.balance_after,
            checked_in_at,
        ],
    )?;

    if inserted != 1 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    debug!("Inserted checkin record: {}", record.id);
    Ok(())
}

/// Verify the original provisional row after all insert triggers have run.
pub fn verify_submission(conn: &Connection, record: &CheckinRecord) -> rusqlite::Result<()> {
    conn.query_row(
        "SELECT 1 FROM checkin_records
         WHERE id=?1 AND account_id=?2 AND checked_in_at=?3 AND message IS ?4
         AND status='failed' AND error_code='result_unknown'
         AND reward IS NULL AND balance_before IS NULL AND balance_after IS NULL
         AND NOT EXISTS (SELECT 1 FROM checkin_records newer
                         WHERE newer.account_id=?2 AND newer.rowid>checkin_records.rowid)",
        params![
            record.id,
            record.account_id,
            record.checked_in_at.to_rfc3339(),
            record.message
        ],
        |_| Ok(()),
    )
}

/// Get records by account ID with limit
#[allow(dead_code)]
pub fn get_records_by_account(
    conn: &Connection,
    account_id: &str,
    limit: usize,
) -> Result<Vec<CheckinRecord>, rusqlite::Error> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, account_id, status, message, error_code, reward, balance_before, balance_after, checked_in_at
         FROM checkin_records
         WHERE account_id = ?1
         ORDER BY checked_in_at DESC
         LIMIT ?2",
    )?;

    let records = stmt
        .query_map(params![account_id, limit as i64], row_to_record)?
        .collect::<Result<Vec<_>, _>>()?;

    Ok(records)
}

/// Get all records with limit
#[allow(dead_code)]
pub fn get_all_records(
    conn: &Connection,
    limit: usize,
) -> Result<Vec<CheckinRecord>, rusqlite::Error> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, account_id, status, message, error_code, reward, balance_before, balance_after, checked_in_at
         FROM checkin_records
         ORDER BY checked_in_at DESC
         LIMIT ?1",
    )?;

    let records = stmt
        .query_map(params![limit as i64], row_to_record)?
        .collect::<Result<Vec<_>, _>>()?;

    Ok(records)
}

/// Get records with SQL-level pagination and optional filters
/// Returns (records, total_count)
#[allow(dead_code)]
pub fn get_records_paginated(
    conn: &Connection,
    status: Option<&str>,
    account_id: Option<&str>,
    page: usize,
    page_size: usize,
) -> Result<(Vec<CheckinRecord>, usize), rusqlite::Error> {
    // Build dynamic WHERE clause
    let mut conditions = Vec::new();
    let mut param_values: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();

    if let Some(s) = status {
        conditions.push(format!("status = ?{}", param_values.len() + 1));
        param_values.push(Box::new(s.to_string()));
    }
    if let Some(aid) = account_id {
        conditions.push(format!("account_id = ?{}", param_values.len() + 1));
        param_values.push(Box::new(aid.to_string()));
    }

    let where_clause = if conditions.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", conditions.join(" AND "))
    };

    // Count total
    let count_sql = format!("SELECT COUNT(*) FROM checkin_records {}", where_clause);
    let params_ref: Vec<&dyn rusqlite::types::ToSql> =
        param_values.iter().map(|p| p.as_ref()).collect();
    let total: i64 = conn.query_row(&count_sql, params_ref.as_slice(), |row| row.get(0))?;
    let total = total as usize;

    // Fetch page
    let offset = (page.saturating_sub(1)) * page_size;
    let select_sql = format!(
        "SELECT id, account_id, status, message, error_code, reward, balance_before, balance_after, checked_in_at
         FROM checkin_records {}
         ORDER BY checked_in_at DESC
         LIMIT ?{} OFFSET ?{}",
        where_clause,
        param_values.len() + 1,
        param_values.len() + 2,
    );

    let mut all_params: Vec<Box<dyn rusqlite::types::ToSql>> = param_values;
    all_params.push(Box::new(page_size as i64));
    all_params.push(Box::new(offset as i64));
    let all_params_ref: Vec<&dyn rusqlite::types::ToSql> =
        all_params.iter().map(|p| p.as_ref()).collect();

    let mut stmt = conn.prepare(&select_sql)?;
    let records = stmt
        .query_map(all_params_ref.as_slice(), row_to_record)?
        .collect::<Result<Vec<_>, _>>()?;

    Ok((records, total))
}

fn advanced_status_filter(parameter: usize) -> String {
    format!(
        "(CASE WHEN r.status NOT IN ('failed','skipped','success','already_checked_in') OR (r.status='failed' AND r.error_code IN ('result_unknown','unknown','unconfirmed')) THEN 'pending_confirmation' ELSE r.status END) = ?{parameter}"
    )
}

/// Get records with SQL-level pagination and advanced optional filters.
/// Supports provider_id and keyword search without falling back to in-memory filtering.
/// Returns (records, total_count).
#[allow(dead_code)]
pub fn get_records_paginated_advanced(
    conn: &Connection,
    status: Option<&str>,
    account_id: Option<&str>,
    provider_id: Option<&str>,
    keyword: Option<&str>,
    page: usize,
    page_size: usize,
) -> Result<(Vec<CheckinRecord>, usize), rusqlite::Error> {
    get_records_page(
        conn,
        status,
        account_id,
        provider_id,
        keyword,
        (page, page_size),
        None,
    )
}

/// Apply an optional display policy to both IDs before counting and paging.
pub fn get_records_page(
    conn: &Connection,
    status: Option<&str>,
    account_id: Option<&str>,
    provider_id: Option<&str>,
    keyword: Option<&str>,
    (page, page_size): (usize, usize),
    visible: Option<fn(&str) -> bool>,
) -> Result<(Vec<CheckinRecord>, usize), rusqlite::Error> {
    let mut conditions = Vec::new();
    let mut param_values: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();

    if let Some(visible) = visible {
        use rusqlite::functions::FunctionFlags;
        let flags = FunctionFlags::SQLITE_UTF8
            | FunctionFlags::SQLITE_DIRECTONLY
            | FunctionFlags::SQLITE_DETERMINISTIC;
        conn.create_scalar_function("ccr_display_id", 1, flags, move |ctx| {
            Ok(visible(ctx.get_raw(0).as_str()?))
        })?;
        conditions.push("ccr_display_id(r.id) AND ccr_display_id(r.account_id)".into());
    }

    if let Some(s) = status {
        conditions.push(advanced_status_filter(param_values.len() + 1));
        param_values.push(Box::new(s.to_string()));
    }
    if let Some(aid) = account_id {
        conditions.push(format!("r.account_id = ?{}", param_values.len() + 1));
        param_values.push(Box::new(aid.to_string()));
    }
    if let Some(pid) = provider_id {
        conditions.push(format!("a.provider_id = ?{}", param_values.len() + 1));
        param_values.push(Box::new(pid.to_string()));
    }
    if let Some(raw_keyword) = keyword.map(str::trim).filter(|v| !v.is_empty()) {
        let keyword_pattern = format!("%{}%", raw_keyword.to_lowercase());
        let p1 = param_values.len() + 1;
        let p2 = p1 + 1;
        let p3 = p2 + 1;
        let p4 = p3 + 1;
        conditions.push(format!(
            "(LOWER(r.account_id) LIKE ?{p1} OR LOWER(COALESCE(r.message, '')) LIKE ?{p2} OR LOWER(a.name) LIKE ?{p3} OR LOWER(COALESCE(p.name, '')) LIKE ?{p4})"
        ));
        param_values.push(Box::new(keyword_pattern.clone()));
        param_values.push(Box::new(keyword_pattern.clone()));
        param_values.push(Box::new(keyword_pattern.clone()));
        param_values.push(Box::new(keyword_pattern));
    }

    let from_clause = "FROM checkin_records r
         LEFT JOIN checkin_accounts a ON a.id = r.account_id
         LEFT JOIN checkin_providers p ON p.id = a.provider_id";
    let where_clause = if conditions.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", conditions.join(" AND "))
    };

    let count_sql = format!("SELECT COUNT(*) {} {}", from_clause, where_clause);
    let params_ref: Vec<&dyn rusqlite::types::ToSql> =
        param_values.iter().map(|p| p.as_ref()).collect();
    let total: i64 = conn.query_row(&count_sql, params_ref.as_slice(), |row| row.get(0))?;
    let total = total as usize;

    let offset = page.saturating_sub(1).saturating_mul(page_size);
    if offset >= total || page_size == 0 {
        return Ok((Vec::new(), total));
    }
    let select_sql = format!(
        "SELECT r.id, r.account_id, r.status, r.message, r.error_code, r.reward, r.balance_before, r.balance_after, r.checked_in_at
         {} {}
         ORDER BY r.checked_in_at DESC, r.id DESC
         LIMIT ?{} OFFSET ?{}",
        from_clause,
        where_clause,
        param_values.len() + 1,
        param_values.len() + 2,
    );

    let mut all_params: Vec<Box<dyn rusqlite::types::ToSql>> = param_values;
    all_params.push(Box::new(page_size as i64));
    all_params.push(Box::new(offset as i64));
    let all_params_ref: Vec<&dyn rusqlite::types::ToSql> =
        all_params.iter().map(|p| p.as_ref()).collect();

    let mut stmt = conn.prepare(&select_sql)?;
    let records = stmt
        .query_map(all_params_ref.as_slice(), row_to_record)?
        .collect::<Result<Vec<_>, _>>()?;

    Ok((records, total))
}

/// Get all records with advanced optional filters (no pagination).
#[allow(dead_code)]
pub fn get_records_filtered_advanced(
    conn: &Connection,
    status: Option<&str>,
    account_id: Option<&str>,
    provider_id: Option<&str>,
    keyword: Option<&str>,
) -> Result<Vec<CheckinRecord>, rusqlite::Error> {
    let mut conditions = Vec::new();
    let mut param_values: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();

    if let Some(s) = status {
        conditions.push(advanced_status_filter(param_values.len() + 1));
        param_values.push(Box::new(s.to_string()));
    }
    if let Some(aid) = account_id {
        conditions.push(format!("r.account_id = ?{}", param_values.len() + 1));
        param_values.push(Box::new(aid.to_string()));
    }
    if let Some(pid) = provider_id {
        conditions.push(format!("a.provider_id = ?{}", param_values.len() + 1));
        param_values.push(Box::new(pid.to_string()));
    }
    if let Some(raw_keyword) = keyword.map(str::trim).filter(|v| !v.is_empty()) {
        let keyword_pattern = format!("%{}%", raw_keyword.to_lowercase());
        let p1 = param_values.len() + 1;
        let p2 = p1 + 1;
        let p3 = p2 + 1;
        let p4 = p3 + 1;
        conditions.push(format!(
            "(LOWER(r.account_id) LIKE ?{p1} OR LOWER(COALESCE(r.message, '')) LIKE ?{p2} OR LOWER(a.name) LIKE ?{p3} OR LOWER(COALESCE(p.name, '')) LIKE ?{p4})"
        ));
        param_values.push(Box::new(keyword_pattern.clone()));
        param_values.push(Box::new(keyword_pattern.clone()));
        param_values.push(Box::new(keyword_pattern.clone()));
        param_values.push(Box::new(keyword_pattern));
    }

    let from_clause = "FROM checkin_records r
         LEFT JOIN checkin_accounts a ON a.id = r.account_id
         LEFT JOIN checkin_providers p ON p.id = a.provider_id";
    let where_clause = if conditions.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", conditions.join(" AND "))
    };
    let sql = format!(
        "SELECT r.id, r.account_id, r.status, r.message, r.error_code, r.reward, r.balance_before, r.balance_after, r.checked_in_at
         {} {}
         ORDER BY r.checked_in_at DESC",
        from_clause, where_clause
    );

    let params_ref: Vec<&dyn rusqlite::types::ToSql> =
        param_values.iter().map(|p| p.as_ref()).collect();
    let mut stmt = conn.prepare(&sql)?;
    let records = stmt
        .query_map(params_ref.as_slice(), row_to_record)?
        .collect::<Result<Vec<_>, _>>()?;

    Ok(records)
}

pub struct AttemptState {
    pub account: String,
    pub status: AttemptStatus,
    pub error_code: Option<String>,
}

// 保留无关联的历史，但旧身份的签到不能归给同 ID 的新账户或站点。
fn belongs_to_current_identity(
    row: &rusqlite::Row,
    first: usize,
    at: DateTime<Utc>,
) -> rusqlite::Result<bool> {
    for index in [first, first + 1] {
        if let Some(created) = row.get::<_, Option<String>>(index)?
            && saved_time(&created, index)? > at
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Read the prevailing outcome per account in a bounded window without provider messages.
pub fn attempt_states(
    conn: &Connection,
    since: DateTime<Utc>,
    through: DateTime<Utc>,
) -> rusqlite::Result<Vec<AttemptState>> {
    // 保留按日期的索引筛选，涵盖 UTC 和有偏移的旧时间，再用完整时间戳精确判断。
    let lower = (since.date_naive() - chrono::Days::new(2)).to_string();
    let upper = (through.date_naive() + chrono::Days::new(3)).to_string();
    let mut statement = conn.prepare(
        "SELECT r.account_id,r.status,r.error_code,r.checked_in_at,a.created_at,p.created_at
         FROM checkin_records r LEFT JOIN checkin_accounts a ON a.id=r.account_id
         LEFT JOIN checkin_providers p ON p.id=a.provider_id
         WHERE r.checked_in_at >= ?1 AND r.checked_in_at < ?2
         ORDER BY julianday(r.checked_in_at) DESC,r.id DESC",
    )?;
    let mut rows = statement
        .query_map([lower, upper], |r| {
            let at = saved_time(&r.get::<_, String>(3)?, 3)?;
            let error_code: Option<String> = r.get(2)?;
            Ok((
                at,
                belongs_to_current_identity(r, 4, at)?,
                AttemptState {
                    account: r.get(0)?,
                    status: AttemptStatus::from_storage(
                        &r.get::<_, String>(1)?,
                        error_code.as_deref(),
                    ),
                    error_code,
                },
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // 完成优先，其次是待确认。失败和跳过按精确时间及 ID 取最后一次。
    rows.sort_by_key(|(at, _, row)| std::cmp::Reverse((row.status.day_priority(), *at)));
    let mut seen = std::collections::HashSet::new();
    Ok(rows
        .into_iter()
        .filter_map(|(at, current, row)| {
            (current && (since..=through).contains(&at) && seen.insert(row.account.clone()))
                .then_some(row)
        })
        .collect())
}

/// Aggregate today's local status for a set of accounts in a single query.
/// Returns (checked_in_count, failed_count).
#[allow(dead_code)]
pub fn get_today_status_counts(
    conn: &Connection,
    account_ids: &[String],
) -> Result<(usize, usize), rusqlite::Error> {
    if account_ids.is_empty() {
        return Ok((0, 0));
    }
    let (start, now) = local_window()?;
    let requested: std::collections::HashSet<_> = account_ids.iter().collect();
    let (mut checked_in, mut failed) = (0, 0);
    for row in attempt_states(conn, start, now)? {
        if !requested.contains(&row.account) {
            continue;
        }
        match row.status {
            AttemptStatus::Success | AttemptStatus::AlreadyCheckedIn => checked_in += 1,
            AttemptStatus::Failed => failed += 1,
            _ => {}
        }
    }
    Ok((checked_in, failed))
}

/// Get today's records for an account
pub fn get_today_records(
    conn: &Connection,
    account_id: &str,
) -> Result<Vec<CheckinRecord>, rusqlite::Error> {
    let (start, now) = local_window()?;
    account_attempts(conn, account_id, start, now)
}
/// Read one account's attempts in an inclusive interval, accepting legacy SQLite timestamps.
pub fn account_attempts(
    conn: &Connection,
    account_id: &str,
    start: DateTime<Utc>,
    now: DateTime<Utc>,
) -> rusqlite::Result<Vec<CheckinRecord>> {
    let mut stmt = conn.prepare_cached(
        "SELECT r.id,r.account_id,r.status,r.message,r.error_code,r.reward,r.balance_before,r.balance_after,r.checked_in_at,
                a.created_at,p.created_at
         FROM checkin_records r LEFT JOIN checkin_accounts a ON a.id=r.account_id
         LEFT JOIN checkin_providers p ON p.id=a.provider_id
         WHERE r.account_id = ?1 AND julianday(r.checked_in_at) BETWEEN julianday(?2) AND julianday(?3)
         ORDER BY julianday(r.checked_in_at) DESC, r.id DESC",
    )?;
    let mut query = stmt.query(params![account_id, start.to_rfc3339(), now.to_rfc3339()])?;
    let mut rows = Vec::new();
    // SQLite 的 julianday 会舍入到毫秒。用原始精度复核边界。
    while let Some(row) = query.next()? {
        let record = row_to_record(row)?;
        if (start..=now).contains(&record.checked_in_at)
            && belongs_to_current_identity(row, 9, record.checked_in_at)?
        {
            rows.push(record);
        }
    }
    rows.sort_by_key(|record| std::cmp::Reverse(record.checked_in_at));
    Ok(rows)
}

/// Delete records by account ID
#[allow(dead_code)]
pub fn delete_records_by_account(
    conn: &Connection,
    account_id: &str,
) -> Result<usize, rusqlite::Error> {
    let deleted = conn.execute(
        "DELETE FROM checkin_records WHERE account_id = ?1",
        params![account_id],
    )?;
    Ok(deleted)
}

// ═══════════════════════════════════════════════════════════
// Balance Operations
// ═══════════════════════════════════════════════════════════

/// Insert a new balance snapshot
#[allow(dead_code)]
pub fn insert_balance(conn: &Connection, balance: &BalanceSnapshot) -> Result<(), rusqlite::Error> {
    let recorded_at = balance.recorded_at.to_rfc3339();

    let written = conn.execute(
        "INSERT INTO checkin_balances (id, account_id, total_quota, used_quota, remaining_quota,
         currency, recorded_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            balance.id,
            balance.account_id,
            balance.total_quota,
            balance.used_quota,
            balance.remaining_quota,
            balance.currency,
            recorded_at,
        ],
    )?;

    if written != 1 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    debug!("Inserted balance snapshot");
    Ok(())
}

/// Read the exact inserted sample after all related writes and triggers have run.
pub fn balance_by_id(conn: &Connection, id: &str) -> rusqlite::Result<BalanceSnapshot> {
    conn.query_row(
        "SELECT id, account_id, total_quota, used_quota, remaining_quota, currency, recorded_at
         FROM checkin_balances WHERE id=?1",
        [id],
        row_to_balance,
    )
}

/// Get latest balance for an account
#[allow(dead_code)]
pub fn get_latest_balance(
    conn: &Connection,
    account_id: &str,
) -> Result<Option<BalanceSnapshot>, rusqlite::Error> {
    conn.query_row(
        "SELECT id, account_id, total_quota, used_quota, remaining_quota, currency, recorded_at
         FROM checkin_balances
         WHERE account_id = ?1
         ORDER BY recorded_at DESC
         LIMIT 1",
        params![account_id],
        row_to_balance,
    )
    .optional()
}

/// Get balance history for an account
#[allow(dead_code)]
pub fn get_balance_history(
    conn: &Connection,
    account_id: &str,
    limit: usize,
) -> Result<Vec<BalanceSnapshot>, rusqlite::Error> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, account_id, total_quota, used_quota, remaining_quota, currency, recorded_at
         FROM checkin_balances
         WHERE account_id = ?1
         ORDER BY recorded_at DESC
         LIMIT ?2",
    )?;

    let balances = stmt
        .query_map(params![account_id, limit as i64], row_to_balance)?
        .collect::<Result<Vec<_>, _>>()?;

    Ok(balances)
}

/// Delete balances by account ID
#[allow(dead_code)]
pub fn delete_balances_by_account(
    conn: &Connection,
    account_id: &str,
) -> Result<usize, rusqlite::Error> {
    let deleted = conn.execute(
        "DELETE FROM checkin_balances WHERE account_id = ?1",
        params![account_id],
    )?;
    Ok(deleted)
}

/// Get all balances (with limit)
#[allow(dead_code)]
pub fn get_all_balances(
    conn: &Connection,
    limit: usize,
) -> Result<Vec<BalanceSnapshot>, rusqlite::Error> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, account_id, total_quota, used_quota, remaining_quota, currency, recorded_at
         FROM checkin_balances
         ORDER BY recorded_at DESC
         LIMIT ?1",
    )?;

    let balances = stmt
        .query_map(params![limit as i64], row_to_balance)?
        .collect::<Result<Vec<_>, _>>()?;

    Ok(balances)
}

/// Return one current snapshot per account with a determinable latest balance.
pub fn get_latest_balances_for_all(
    conn: &Connection,
) -> Result<Vec<BalanceSnapshot>, rusqlite::Error> {
    Ok(latest_balance_states(conn)?
        .into_values()
        .flatten()
        .collect())
}

/// Missing keys have no samples. A present key with None means the latest
/// sample cannot be established safely for that account.
pub fn latest_balance_states(
    conn: &Connection,
) -> rusqlite::Result<HashMap<String, Option<BalanceSnapshot>>> {
    // SQLite 先筛选最后一毫秒的候选行，再按 UTC 完整精度和稳定 ID 决胜。
    // 无效时间无法确定先后，只将所属账户标为不可用，不能伪造当前时间。
    let mut stmt = conn.prepare_cached(
        "WITH samples AS (
             SELECT id, account_id, total_quota, used_quota, remaining_quota, currency, recorded_at,
                    julianday(recorded_at) AS stamp,
                    MAX(julianday(recorded_at)) OVER (PARTITION BY account_id) AS latest
             FROM checkin_balances
         )
         SELECT id, account_id, total_quota, used_quota, remaining_quota, currency, recorded_at
         FROM samples WHERE stamp IS NULL OR stamp = latest",
    )?;
    let mut balances = HashMap::<String, Option<BalanceSnapshot>>::new();
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let account = row.get::<_, String>(1)?;
        let candidate = row_to_balance(row).ok();
        let replace = match (balances.get(&account), &candidate) {
            (Some(Some(old)), Some(new)) => (new.recorded_at, &new.id) > (old.recorded_at, &old.id),
            (Some(None), _) => false,
            _ => true,
        };
        if replace {
            balances.insert(account, candidate);
        }
    }
    Ok(balances)
}

/// Delete old balances (older than specified days)
#[allow(dead_code)]
pub fn delete_old_balances(conn: &Connection, days: i64) -> Result<usize, rusqlite::Error> {
    let cutoff = (Utc::now() - chrono::Duration::days(days)).to_rfc3339();
    let deleted = conn.execute(
        "DELETE FROM checkin_balances WHERE recorded_at < ?1",
        params![cutoff],
    )?;
    Ok(deleted)
}

// ═══════════════════════════════════════════════════════════
// WAF Cookies Operations
// ═══════════════════════════════════════════════════════════

/// Cloudflare and WAF credentials share a table with separate key spaces.
pub fn cf_cache_key(provider_id: &str) -> String {
    format!("cf-{provider_id}")
}

/// Upsert WAF cookies for a provider
#[allow(dead_code)]
pub fn upsert_waf_cookies(
    conn: &Connection,
    provider_id: &str,
    cookies_json: &str,
    fetched_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
) -> Result<(), rusqlite::Error> {
    let fetched_at_str = fetched_at.to_rfc3339();
    let expires_at_str = expires_at.to_rfc3339();

    conn.execute(
        "INSERT OR REPLACE INTO checkin_waf_cookies (provider_id, cookies_json, fetched_at, expires_at)
         VALUES (?1, ?2, ?3, ?4)",
        params![provider_id, cookies_json, fetched_at_str, expires_at_str],
    )?;

    debug!("Upserted WAF cookies for provider: {}", provider_id);
    Ok(())
}

/// Get WAF cookies for a provider (if not expired)
#[allow(dead_code)]
pub fn get_valid_waf_cookies(
    conn: &Connection,
    provider_id: &str,
) -> Result<Option<String>, rusqlite::Error> {
    let now = Utc::now().to_rfc3339();

    conn.query_row(
        "SELECT cookies_json FROM checkin_waf_cookies
         WHERE provider_id = ?1 AND expires_at > ?2",
        params![provider_id, now],
        |row| row.get(0),
    )
    .optional()
}

/// Read cache availability without exposing cookie values or removing expired rows.
pub fn valid_waf_provider_ids(conn: &Connection) -> Result<Vec<String>, rusqlite::Error> {
    let mut stmt =
        conn.prepare("SELECT provider_id FROM checkin_waf_cookies WHERE expires_at > ?1")?;
    stmt.query_map([Utc::now().to_rfc3339()], |row| row.get(0))?
        .collect()
}

/// Delete expired WAF cookies
#[allow(dead_code)]
pub fn delete_expired_waf_cookies(conn: &Connection) -> Result<usize, rusqlite::Error> {
    let now = Utc::now().to_rfc3339();
    let deleted = conn.execute(
        "DELETE FROM checkin_waf_cookies WHERE expires_at <= ?1",
        params![now],
    )?;
    Ok(deleted)
}

/// Delete WAF cookies by provider ID
#[allow(dead_code)]
pub fn delete_waf_cookies_by_provider(
    conn: &Connection,
    provider_id: &str,
) -> Result<bool, rusqlite::Error> {
    let deleted = conn.execute(
        "DELETE FROM checkin_waf_cookies WHERE provider_id = ?1",
        params![provider_id],
    )?;
    Ok(deleted > 0)
}

// ═══════════════════════════════════════════════════════════
// Row Conversion Helpers
// ═══════════════════════════════════════════════════════════

/// Parse an RFC 3339 timestamp or a UTC value written by SQLite CURRENT_TIMESTAMP.
pub fn saved_time(value: &str, column: usize) -> rusqlite::Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .map(|at| at.with_timezone(&Utc))
        .or_else(|_| {
            chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S%.f")
                .map(|at| at.and_utc())
        })
        .map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(
                column,
                rusqlite::types::Type::Text,
                Box::new(e),
            )
        })
}

/// Compare every stored column removed by account deletion against the verified backup.
/// The caller holds the live write lock. Stream rows in key order to bound memory.
pub fn matches_delete_backup(
    live: &Connection,
    backup: &Connection,
    id: &str,
) -> rusqlite::Result<bool> {
    // 阈值表按需创建。备份后才创建时，仅拒绝已写入新阈值的目标，不影响其他账户。
    let limits = match (
        balance_policy::exists(live, "checkin_balance_limits")?,
        balance_policy::exists(backup, "checkin_balance_limits")?,
    ) {
        (true, true) => {
            Some("SELECT * FROM main.checkin_balance_limits WHERE account_id=?1 ORDER BY unit")
        }
        (false, false) => None,
        _ if balance_policy::limits(live, Some(id))?
            == balance_policy::limits(backup, Some(id))? =>
        {
            None
        }
        _ => return Ok(false),
    };
    for sql in [
        "SELECT * FROM checkin_accounts WHERE id=?1",
        "SELECT * FROM checkin_records WHERE account_id=?1 ORDER BY id",
        "SELECT * FROM checkin_balances WHERE account_id=?1 ORDER BY id",
    ]
    .into_iter()
    .chain(limits)
    {
        let mut current = live.prepare(sql)?;
        let mut saved = backup.prepare(sql)?;
        if !current.column_names().eq(saved.column_names()) {
            return Ok(false);
        }
        let columns = current.column_count();
        let mut current = current.query([id])?;
        let mut saved = saved.query([id])?;
        loop {
            match (current.next()?, saved.next()?) {
                (Some(a), Some(b)) => {
                    for index in 0..columns {
                        if a.get_ref(index)? != b.get_ref(index)? {
                            return Ok(false);
                        }
                    }
                }
                (None, None) => break,
                _ => return Ok(false),
            }
        }
    }
    Ok(true)
}

fn row_to_provider(row: &rusqlite::Row) -> Result<CheckinProvider, rusqlite::Error> {
    let id: String = row.get(0)?;
    let name: String = row.get(1)?;
    let base_url: String = row.get(2)?;
    let checkin_path: String = row.get(3)?;
    let balance_path: String = row.get(4)?;
    let user_info_path: String = row.get(5)?;
    let auth_header: String = row.get(6)?;
    let auth_prefix: String = row.get(7)?;
    let enabled: i32 = row.get(8)?;
    let created_at_str: String = row.get(9)?;
    let updated_at_str: Option<String> = row.get(10)?;
    let builtin_id: Option<String> = row.get(11)?;

    let created_at = saved_time(&created_at_str, 9)?;
    let updated_at = updated_at_str.map(|s| saved_time(&s, 10)).transpose()?;

    Ok(CheckinProvider {
        id,
        name,
        base_url,
        checkin_path,
        balance_path,
        user_info_path,
        auth_header,
        auth_prefix,
        enabled: enabled != 0,
        builtin_id,
        created_at,
        updated_at,
    })
}

fn row_to_account(row: &rusqlite::Row) -> Result<CheckinAccount, rusqlite::Error> {
    let id: String = row.get(0)?;
    let provider_id: String = row.get(1)?;
    let name: String = row.get(2)?;
    let cookies_json_encrypted: String = row.get(3)?;
    let api_user: String = row.get(4)?;
    let enabled: i32 = row.get(5)?;
    let created_at_str: String = row.get(6)?;
    let updated_at_str: Option<String> = row.get(7)?;
    let last_checkin_at_str: Option<String> = row.get(8)?;
    let last_balance_check_at_str: Option<String> = row.get(9)?;
    let extra_config: String = row
        .get::<_, Option<String>>(10)?
        .unwrap_or_else(|| "{}".to_string());

    let created_at = saved_time(&created_at_str, 6)?;
    let updated_at = updated_at_str.map(|s| saved_time(&s, 7)).transpose()?;
    let last_checkin_at = last_checkin_at_str.map(|s| saved_time(&s, 8)).transpose()?;
    let last_balance_check_at = last_balance_check_at_str
        .map(|s| saved_time(&s, 9))
        .transpose()?;

    Ok(CheckinAccount {
        id,
        provider_id,
        name,
        cookies_json_encrypted,
        api_user,
        enabled: enabled != 0,
        created_at,
        updated_at,
        last_checkin_at,
        last_balance_check_at,
        extra_config,
    })
}

fn row_to_record(row: &rusqlite::Row) -> Result<CheckinRecord, rusqlite::Error> {
    let id: String = row.get(0)?;
    let account_id: String = row.get(1)?;
    let status_str: String = row.get(2)?;
    let message: Option<String> = row.get(3)?;
    let error_code: Option<String> = row.get(4)?;
    let reward: Option<String> = row.get(5)?;
    let balance_before: Option<f64> = row.get(6)?;
    let balance_after: Option<f64> = row.get(7)?;
    let checked_in_at_str: String = row.get(8)?;

    let mut error_code = error_code;
    let status = match AttemptStatus::from_storage(&status_str, error_code.as_deref()) {
        AttemptStatus::Success => CheckinStatus::Success,
        AttemptStatus::AlreadyCheckedIn => CheckinStatus::AlreadyCheckedIn,
        AttemptStatus::Skipped => CheckinStatus::Skipped,
        AttemptStatus::Failed => CheckinStatus::Failed,
        AttemptStatus::Unconfirmed => {
            if status_str != "failed" {
                error_code = Some("result_unknown".into());
            }
            CheckinStatus::Failed
        }
    };

    let checked_in_at = saved_time(&checked_in_at_str, 8)?;

    Ok(CheckinRecord {
        id,
        account_id,
        status,
        message,
        error_code,
        reward,
        balance_before,
        balance_after,
        checked_in_at,
    })
}

fn row_to_balance(row: &rusqlite::Row) -> Result<BalanceSnapshot, rusqlite::Error> {
    let recorded_at = saved_time(&row.get::<_, String>(6)?, 6)?;
    balance_at(row, recorded_at)
}

fn balance_at(
    row: &rusqlite::Row,
    recorded_at: DateTime<Utc>,
) -> rusqlite::Result<BalanceSnapshot> {
    let id: String = row.get(0)?;
    let account_id: String = row.get(1)?;
    let total_quota: f64 = row.get(2)?;
    let used_quota: f64 = row.get(3)?;
    let remaining_quota: f64 = row.get(4)?;
    let currency: String = row.get(5)?;

    Ok(BalanceSnapshot {
        id,
        account_id,
        total_quota,
        used_quota,
        remaining_quota,
        currency,
        recorded_at,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::database::schema::CREATE_TABLES_SQL;

    fn setup_test_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(CREATE_TABLES_SQL).unwrap();
        conn
    }

    #[test]
    fn test_provider_crud() {
        let conn = setup_test_db();

        // Insert
        let provider = CheckinProvider::new(
            "Test Provider".to_string(),
            "https://api.test.com".to_string(),
        );
        insert_provider(&conn, &provider).unwrap();

        // Get all
        let providers = get_all_providers(&conn).unwrap();
        assert_eq!(providers.len(), 1);
        assert_eq!(providers[0].name, "Test Provider");

        // Get by ID
        let fetched = get_provider_by_id(&conn, &provider.id).unwrap();
        assert!(fetched.is_some());
        assert_eq!(fetched.unwrap().base_url, "https://api.test.com");

        // Delete
        let deleted = delete_provider(&conn, &provider.id).unwrap();
        assert!(deleted);

        let providers = get_all_providers(&conn).unwrap();
        assert_eq!(providers.len(), 0);
    }

    #[test]
    fn sqlite_created_dates_are_stable_across_account_and_provider_reads() {
        let conn = setup_test_db();
        let site = CheckinProvider::new("P".into(), "https://example.invalid".into());
        let account =
            CheckinAccount::new(site.id.clone(), "A".into(), "encrypted".into(), "7".into());
        insert_provider(&conn, &site).unwrap();
        insert_account(&conn, &account).unwrap();
        conn.execute_batch(
            "UPDATE checkin_providers SET created_at='2026-01-01 00:00:00', updated_at='2026-01-01 00:00:00.125';
             UPDATE checkin_accounts SET created_at='2026-01-01 00:00:00', last_balance_check_at='2026-01-01 00:00:00.125';"
        ).unwrap();
        let created = "2026-01-01T00:00:00Z".parse::<DateTime<Utc>>().unwrap();
        let changed = Some(created + chrono::Duration::milliseconds(125));
        for _ in 0..2 {
            let p = get_provider_by_id(&conn, &site.id).unwrap().unwrap();
            let a = get_account_by_id(&conn, &account.id).unwrap().unwrap();
            assert_eq!((p.created_at, p.updated_at), (created, changed));
            assert_eq!((a.created_at, a.last_balance_check_at), (created, changed));
        }
        conn.execute("UPDATE checkin_accounts SET created_at='not-a-date'", [])
            .unwrap();
        assert!(get_account_by_id(&conn, &account.id).is_err());
    }

    #[test]
    fn test_account_crud() {
        let conn = setup_test_db();

        // Insert provider first
        let provider =
            CheckinProvider::new("Provider".to_string(), "https://api.test.com".to_string());
        insert_provider(&conn, &provider).unwrap();

        // Insert account
        let account = CheckinAccount::new(
            provider.id.clone(),
            "Test Account".to_string(),
            "encrypted-cookies".to_string(),
            "12345".to_string(),
        );
        insert_account(&conn, &account).unwrap();

        // Get all
        let accounts = get_all_accounts(&conn).unwrap();
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].name, "Test Account");

        // Get by provider
        let accounts = get_accounts_by_provider(&conn, &provider.id).unwrap();
        assert_eq!(accounts.len(), 1);

        // Get enabled
        let accounts = get_enabled_accounts(&conn).unwrap();
        assert_eq!(accounts.len(), 1);

        // Delete
        let deleted = delete_account(&conn, &account.id).unwrap();
        assert!(deleted);
    }

    #[test]
    fn stale_account_updates_cannot_restore_a_removed_provider_after_an_import_move() {
        let conn = setup_test_db();
        let before = CheckinProvider::new("Before".into(), "https://before.invalid".into());
        let after = CheckinProvider::new("After".into(), "https://after.invalid".into());
        insert_provider(&conn, &before).unwrap();
        insert_provider(&conn, &after).unwrap();
        let original = CheckinAccount::new(
            before.id.clone(),
            "Account".into(),
            "synthetic".into(),
            "7".into(),
        );
        insert_account(&conn, &original).unwrap();
        let mut moved = original.clone();
        moved.provider_id = after.id.clone();
        assert!(update_account(&conn, &moved).unwrap());
        assert!(delete_provider(&conn, &before.id).unwrap());
        assert!(!update_account(&conn, &original).unwrap());
        assert_eq!(
            get_account_by_id(&conn, &moved.id)
                .unwrap()
                .unwrap()
                .provider_id,
            after.id
        );

        // Legacy migrations use the raw repository to retain existing orphan rows.
        let legacy = CheckinAccount::new(
            before.id.clone(),
            "Legacy".into(),
            "synthetic".into(),
            "7".into(),
        );
        insert_account(&conn, &legacy).unwrap();
        assert_eq!(
            get_account_by_id(&conn, &legacy.id)
                .unwrap()
                .unwrap()
                .provider_id,
            before.id
        );
    }

    #[test]
    fn test_record_operations() {
        let conn = setup_test_db();

        // Insert record
        let record = CheckinRecord::success(
            "account-1".to_string(),
            Some("签到成功".to_string()),
            Some("+10".to_string()),
        );
        insert_record(&conn, &record).unwrap();

        // Get by account
        let records = get_records_by_account(&conn, "account-1", 10).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].status, CheckinStatus::Success);

        // Get all
        let records = get_all_records(&conn, 10).unwrap();
        assert_eq!(records.len(), 1);

        // Delete by account
        let deleted = delete_records_by_account(&conn, "account-1").unwrap();
        assert_eq!(deleted, 1);
    }

    #[test]
    fn unresolved_and_future_records_are_not_counted_as_failed_or_completed_today() {
        let conn = setup_test_db();
        let today = CheckinRecord::failed("a".into(), String::new(), Some("result_unknown".into()));
        insert_record(&conn, &today).unwrap();
        let mut future = CheckinRecord::success("a".into(), None, None);
        future.checked_in_at += chrono::Duration::days(2);
        insert_record(&conn, &future).unwrap();
        assert_eq!(
            get_today_status_counts(&conn, &["a".into()]).unwrap(),
            (0, 0)
        );
        assert_eq!(get_today_records(&conn, "a").unwrap().len(), 1);
        for (status, expected) in [("pending_confirmation", 1), ("failed", 0)] {
            let (_, count) =
                get_records_paginated_advanced(&conn, Some(status), None, None, None, 1, 10)
                    .unwrap();
            assert_eq!(count, expected);
        }
    }

    #[test]
    fn test_skipped_record_roundtrip() {
        // skipped 状态以 TEXT 落库，无需 migration；读取必须还原为 Skipped 而非 Failed
        let conn = setup_test_db();

        let record = CheckinRecord::skipped(
            "account-1".to_string(),
            Some("该站点不支持签到".to_string()),
            "provider_unsupported".to_string(),
        );
        insert_record(&conn, &record).unwrap();

        let records = get_records_by_account(&conn, "account-1", 10).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].status, CheckinStatus::Skipped);
        assert_eq!(
            records[0].error_code.as_deref(),
            Some("provider_unsupported")
        );

        // skipped 不计入今日 checked_in/failed 统计
        let (checked_in, failed) =
            get_today_status_counts(&conn, &["account-1".to_string()]).unwrap();
        assert_eq!(checked_in, 0);
        assert_eq!(failed, 0);
    }

    #[test]
    fn test_get_records_paginated_advanced_preserves_column_order() {
        let conn = setup_test_db();

        let provider =
            CheckinProvider::new("Provider".to_string(), "https://api.test.com".to_string());
        insert_provider(&conn, &provider).unwrap();

        let account = CheckinAccount::new(
            provider.id.clone(),
            "Test Account".to_string(),
            "encrypted-cookies".to_string(),
            "12345".to_string(),
        );
        insert_account(&conn, &account).unwrap();

        let record = CheckinRecord::failed(
            account.id.clone(),
            "Cookie 已过期".to_string(),
            Some("cookie_expired".to_string()),
        )
        .with_balance(Some(100.0), Some(80.0));
        insert_record(&conn, &record).unwrap();

        let (records, total) = get_records_paginated_advanced(
            &conn,
            Some("failed"),
            Some(&account.id),
            Some(&provider.id),
            Some("Cookie"),
            1,
            10,
        )
        .unwrap();

        assert_eq!(total, 1);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].status, CheckinStatus::Failed);
        assert_eq!(records[0].message.as_deref(), Some("Cookie 已过期"));
        assert_eq!(records[0].error_code.as_deref(), Some("cookie_expired"));
        assert_eq!(records[0].reward.as_deref(), None);
        assert_eq!(records[0].balance_before, Some(100.0));
        assert_eq!(records[0].balance_after, Some(80.0));
    }

    #[test]
    fn test_get_records_filtered_advanced_preserves_column_order() {
        let conn = setup_test_db();

        let provider =
            CheckinProvider::new("Provider".to_string(), "https://api.test.com".to_string());
        insert_provider(&conn, &provider).unwrap();

        let account = CheckinAccount::new(
            provider.id.clone(),
            "Test Account".to_string(),
            "encrypted-cookies".to_string(),
            "12345".to_string(),
        );
        insert_account(&conn, &account).unwrap();

        let record = CheckinRecord::success(
            account.id.clone(),
            Some("签到成功".to_string()),
            Some("+10".to_string()),
        )
        .with_balance(Some(100.0), Some(110.0));
        insert_record(&conn, &record).unwrap();

        let records = get_records_filtered_advanced(
            &conn,
            Some("success"),
            Some(&account.id),
            Some(&provider.id),
            Some("签到"),
        )
        .unwrap();

        assert_eq!(records.len(), 1);
        assert_eq!(records[0].status, CheckinStatus::Success);
        assert_eq!(records[0].message.as_deref(), Some("签到成功"));
        assert_eq!(records[0].error_code.as_deref(), None);
        assert_eq!(records[0].reward.as_deref(), Some("+10"));
        assert_eq!(records[0].balance_before, Some(100.0));
        assert_eq!(records[0].balance_after, Some(110.0));
    }

    #[test]
    fn latest_balances_compare_mixed_utc_samples_at_full_precision() {
        let conn = setup_test_db();
        conn.execute_batch(
            "INSERT INTO checkin_balances(id,account_id,total_quota,used_quota,remaining_quota,currency,recorded_at)
             VALUES ('z','account-1',10,2,8,'USD','2025-01-01T09:00:00Z'),
                    ('b','account-1',10,1,9,'USD','2025-01-01 12:00:00.000000001'),
                    ('a','account-1',10,0,10,'USD','2025-01-01 12:00:00.000000002'),
                    ('x','account-2',10,0,10,'USD','invalid');"
        ).unwrap();
        let latest = get_latest_balances_for_all(&conn).unwrap();
        assert_eq!(latest.len(), 1);
        assert_eq!(latest[0].id, "a");
    }

    #[test]
    fn test_balance_operations() {
        let conn = setup_test_db();

        // Insert balance
        let balance = BalanceSnapshot::new(
            "account-1".to_string(),
            100.0,
            30.0,
            70.0,
            "USD".to_string(),
        );
        insert_balance(&conn, &balance).unwrap();

        // Get latest
        let latest = get_latest_balance(&conn, "account-1").unwrap();
        assert!(latest.is_some());
        assert_eq!(latest.unwrap().remaining_quota, 70.0);

        // Get history
        let history = get_balance_history(&conn, "account-1", 10).unwrap();
        assert_eq!(history.len(), 1);

        // Delete by account
        let deleted = delete_balances_by_account(&conn, "account-1").unwrap();
        assert_eq!(deleted, 1);
    }

    #[test]
    fn test_waf_cookies() {
        let conn = setup_test_db();

        let now = Utc::now();
        let expires = now + chrono::Duration::hours(1);

        // Upsert
        upsert_waf_cookies(&conn, "provider-1", r#"{"cf": "abc"}"#, now, expires).unwrap();

        // Get valid
        let cookies = get_valid_waf_cookies(&conn, "provider-1").unwrap();
        assert!(cookies.is_some());
        assert_eq!(cookies.unwrap(), r#"{"cf": "abc"}"#);

        // Upsert again (update)
        upsert_waf_cookies(&conn, "provider-1", r#"{"cf": "xyz"}"#, now, expires).unwrap();
        let cookies = get_valid_waf_cookies(&conn, "provider-1").unwrap();
        assert_eq!(cookies.unwrap(), r#"{"cf": "xyz"}"#);
    }
}
