//! State-free owner for the existing explicit CDK recharge command.
use crate::account_manager::AccountError;
use crate::managers::checkin::builtin_providers::resolve_builtin_for_provider;
use crate::services::cdk_service::{CdkExtraConfig, CdkService};
use crate::{AccountManager, CheckinServiceError, CryptoManager, ProviderManager};
use ccr_core::Secret;
use ccr_db::database::DbAccess;
use serde_json::Value;
use std::path::Path;

const SEALED: &str = "ccr_cdk_encrypted_v1";
const CREDENTIALS: [&str; 3] = ["fuli_cookies", "b4u_cdk_cookies", "x666_access_token"];

fn open_credentials(
    config: &mut serde_json::Map<String, Value>,
    key: &CryptoManager,
) -> Result<serde_json::Map<String, Value>, AccountError> {
    let mut fields = serde_json::Map::new();
    for name in CREDENTIALS {
        if let Some(value) = config.remove(name) {
            fields.insert(name.into(), value);
        }
    }
    if let Some(sealed) = config.remove(SEALED) {
        let clear = key
            .decrypt(sealed.as_str().ok_or(AccountError::InvalidConfig)?)
            .map_err(|_| AccountError::CryptoError("CDK credentials unavailable".into()))?;
        let stored: serde_json::Map<String, Value> =
            serde_json::from_str(clear.expose()).map_err(|_| AccountError::InvalidConfig)?;
        fields.extend(stored);
    }
    Ok(fields)
}

// 导入与恢复只校验本机扩展密文，不改写旧扩展、不返回凭据。
pub(crate) fn verify_sealed_credentials(
    extra: &str,
    key: &CryptoManager,
) -> Result<(), AccountError> {
    if let Ok(mut config) = serde_json::from_str::<serde_json::Map<String, Value>>(extra)
        && config.contains_key(SEALED)
    {
        open_credentials(&mut config, key)?;
    }
    Ok(())
}

fn can_redeem(kind: &str, extra: &CdkExtraConfig, has_code: bool, topup: bool) -> bool {
    if extra.contains_personal_token() {
        return false;
    }
    if has_code {
        return topup;
    }
    let valid_cookies = |cookies: &std::collections::HashMap<String, String>| {
        !cookies.is_empty()
            && cookies.iter().all(|(key, value)| {
                !key.is_empty()
                    && !value.is_empty()
                    && reqwest::header::HeaderValue::from_str(&format!("{key}={value}")).is_ok()
            })
    };
    match kind {
        "runawaytime" => topup && extra.fuli_cookies.as_ref().is_some_and(valid_cookies),
        "b4u" => topup && extra.b4u_cdk_cookies.as_ref().is_some_and(valid_cookies),
        "x666" => extra.x666_access_token.as_ref().is_some_and(|s| {
            !s.trim().is_empty() && reqwest::header::HeaderValue::from_str(s).is_ok()
        }),
        _ => false,
    }
}

pub async fn execute(
    checkin_dir: &Path,
    db: DbAccess,
    client: reqwest::Client,
    account_id: &str,
    code: &Secret,
) -> Result<Value, String> {
    let mut result = execute_checked(checkin_dir, db, client, account_id, code, |_| true)
        .await
        .map_err(|error| error.to_string())?;
    if let Some(fields) = result.as_object_mut() {
        fields.remove("spin_attempted");
    }
    Ok(result)
}

/// Retain local key and credential errors for the native recovery UI.
pub async fn execute_checked(
    checkin_dir: &Path,
    db: DbAccess,
    client: reqwest::Client,
    account_id: &str,
    code: &Secret,
    reviewed: impl FnOnce(&crate::CheckinProvider) -> bool + Send + 'static,
) -> Result<Value, CheckinServiceError> {
    execute_for_account(checkin_dir, db, client, account_id, code, move |_, site| {
        reviewed(site)
    })
    .await
}

/// Check the reviewed account and site before opening any credentials.
pub async fn execute_for_account(
    checkin_dir: &Path,
    db: DbAccess,
    client: reqwest::Client,
    account_id: &str,
    code: &Secret,
    reviewed: impl FnOnce(&crate::CheckinAccount, &crate::CheckinProvider) -> bool + Send + 'static,
) -> Result<Value, CheckinServiceError> {
    if crate::access::json_contains_token(code.expose()) {
        return Err(CheckinServiceError::Provider(
            "Check redemption method and CDK credentials".into(),
        ));
    }
    let has_code = !code.expose().is_empty();
    let directory = checkin_dir.to_path_buf();
    let account_id = account_id.to_owned();
    let (provider, config, extra, cookies, api_user, topup) =
        tokio::task::spawn_blocking(move || {
            let account_manager = AccountManager::with_db(&directory, db.clone());
            let account = account_manager
                .get(&account_id)
                .map_err(|e| CheckinServiceError::Account(e.to_string()))?;
            let provider = ProviderManager::with_db(db)
                .get(&account.provider_id)
                .map_err(|e| CheckinServiceError::Provider(e.to_string()))?;
            if !reviewed(&account, &provider) {
                return Err(CheckinServiceError::Account(
                    "Account or provider changed".into(),
                ));
            }
            let credentials = super::checkin_service::credentials_for(&directory, &account)?;
            if !provider.enabled
                || !crate::protocol::ProviderCapabilities::inspect(&provider)
                    .cdk
                    .available()
            {
                return Err(CheckinServiceError::Provider(
                    "CDK recharge unavailable for this site".into(),
                ));
            }
            let config = resolve_builtin_for_provider(&provider)
                .and_then(|p| p.cdk_config)
                .ok_or_else(|| {
                    CheckinServiceError::Provider(format!(
                        "Provider {} does not support CDK recharge",
                        provider.name
                    ))
                })?;
            let extra = if has_code {
                CdkExtraConfig::default()
            } else {
                let mut config = serde_json::from_str(&account.extra_config)
                    .map_err(|_| CheckinServiceError::InvalidCredentials)?;
                let key = CryptoManager::load_existing(&directory)
                    .map_err(|_| CheckinServiceError::Crypto("Device key unavailable".into()))?;
                let fields = open_credentials(&mut config, &key)
                    .map_err(|_| CheckinServiceError::InvalidCredentials)?;
                serde_json::from_value(Value::Object(fields))
                    .map_err(|_| CheckinServiceError::InvalidCredentials)?
            };
            let topup = config
                .topup_path
                .as_ref()
                .map(|path| provider.endpoint_url(path));
            Ok::<_, CheckinServiceError>((
                provider,
                config,
                extra,
                credentials.cookies,
                credentials.api_user,
                topup,
            ))
        })
        .await
        .map_err(|_| {
            CheckinServiceError::Account("Could not read the recharge account".into())
        })??;
    if !can_redeem(&config.cdk_type, &extra, has_code, topup.is_some()) {
        return Err(CheckinServiceError::Provider(
            "Check redemption method and CDK credentials".into(),
        ));
    }
    if has_code {
        let url = topup.as_deref().ok_or_else(|| {
            CheckinServiceError::Provider(format!(
                "No topup URL configured for provider {}",
                provider.name
            ))
        })?;
        let cookie = cookies
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("; ");
        let mut request = client
            .post(url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json");
        if !cookie.is_empty() {
            request = request.header("Cookie", cookie);
        }
        if !api_user.is_empty() {
            request = request.header("new-api-user", api_user);
        }
        let request = request
            .json(&serde_json::json!({"key":code.expose()}))
            .build()
            .map_err(|_| CheckinServiceError::InvalidCredentials)?;
        let response = client
            .execute(request)
            .await
            .map_err(|_| CheckinServiceError::Network("Recharge request failed".into()))?;
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Ok(
            serde_json::json!({"success":status.is_success(),"cdk_code":code.expose(),"status_code":status.as_u16(),"response":body}),
        );
    }
    let result = CdkService::new(None)
        .fetch_observed(
            &config.cdk_type,
            &extra,
            topup.as_deref(),
            &cookies,
            &api_user,
        )
        .await;
    serde_json::to_value(result)
        .map_err(|e| CheckinServiceError::Api(format!("Serialization error: {e}")))
}

/// Report only an observed redemption outcome.
pub fn redemption_observation(result: &Value) -> Option<bool> {
    if confirmed_redemption(result) {
        Some(true)
    } else if result["response"].is_string()
        || result["spin_attempted"] == true
        || result["failed_codes"]
            .as_array()
            .is_some_and(|failed| !failed.is_empty())
        || result["direct_reward"].is_string()
    {
        Some(false)
    } else {
        None
    }
}

/// Return true only for a confirmed code redemption or a non-empty direct reward.
pub fn confirmed_redemption(result: &Value) -> bool {
    result["success"] == true
        && (result["codes_redeemed"]
            .as_u64()
            .is_some_and(|count| count > 0)
            || result["direct_reward"].as_str().is_some_and(|reward| {
                reward
                    .parse::<f64>()
                    .is_ok_and(|amount| amount.is_finite() && amount > 0.0)
            })
            || result["response"]
                .as_str()
                .is_some_and(super::cdk_service::confirmed_topup))
}

/// Update only supplied CDK credential leaves; omitted settings and extensions survive.
pub fn update_credentials(
    checkin_dir: &Path,
    db: DbAccess,
    account_id: &str,
    patch: &Secret,
) -> Result<(), String> {
    update_credentials_checked(checkin_dir, db, account_id, patch)
        .map_err(|error| error.to_string())
}

/// Preserve a schema change detected under the account write lock for native callers.
pub fn update_credentials_checked(
    checkin_dir: &Path,
    db: DbAccess,
    account_id: &str,
    patch: &Secret,
) -> Result<(), AccountError> {
    update_credentials_reviewed(checkin_dir, db, account_id, patch, |_| true)
}

/// Seal credentials with the existing account key only for the reviewed deployment.
pub fn update_credentials_reviewed(
    checkin_dir: &Path,
    db: DbAccess,
    account_id: &str,
    patch: &Secret,
    reviewed: impl FnOnce(&crate::CheckinProvider) -> bool,
) -> Result<(), AccountError> {
    update_account_credentials(checkin_dir, db, account_id, patch, |_, site| reviewed(site))
}

/// Recheck both identities under the credential writer's lock.
pub fn update_account_credentials(
    checkin_dir: &Path,
    db: DbAccess,
    account_id: &str,
    patch: &Secret,
    reviewed: impl FnOnce(&crate::CheckinAccount, &crate::CheckinProvider) -> bool,
) -> Result<(), AccountError> {
    let patch: Value = serde_json::from_str(patch.expose())
        .map_err(|_| AccountError::InvalidPatch("Invalid CDK credential object"))?;
    let fields = patch.as_object().ok_or(AccountError::InvalidPatch(
        "Expected a CDK credential object",
    ))?;
    if fields
        .keys()
        .any(|key| !CREDENTIALS.contains(&key.as_str()))
    {
        return Err(AccountError::InvalidPatch("Unknown CDK credential field"));
    }
    let submitted = serde_json::from_value::<CdkExtraConfig>(patch.clone())
        .map_err(|_| AccountError::InvalidPatch("Invalid CDK credential value"))?;
    if submitted.contains_personal_token() {
        return Err(AccountError::InvalidPatch("Invalid CDK credential value"));
    }
    let manager = AccountManager::with_db(checkin_dir, db);
    manager.patch_extra_config(account_id, reviewed, |existing, key| {
        let mut current: Value =
            serde_json::from_str(existing).map_err(|_| AccountError::InvalidConfig)?;
        let config = current.as_object_mut().ok_or(AccountError::InvalidConfig)?;
        let mut current = open_credentials(config, key)?;
        for (key, value) in fields {
            if value.is_null() {
                current.remove(key);
            } else if let (Some(Value::Object(existing)), Value::Object(incoming)) =
                (current.get_mut(key), value)
            {
                for (name, value) in incoming {
                    existing.insert(name.clone(), value.clone());
                }
            } else {
                current.insert(key.clone(), value.clone());
            }
        }
        if !current.is_empty() {
            let clear = Secret::new(
                serde_json::to_string(&current).map_err(|_| AccountError::InvalidConfig)?,
            );
            if crate::access::json_contains_token(clear.expose()) {
                return Err(AccountError::InvalidPatch("Invalid CDK credential value"));
            }
            let sealed = key.encrypt(clear.expose()).map_err(|_| {
                AccountError::CryptoError("Could not encrypt CDK credentials".into())
            })?;
            config.insert(SEALED.into(), Value::String(sealed));
        }
        serde_json::to_string(config).map_err(|_| AccountError::InvalidConfig)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn new_api_token_cannot_be_used_as_a_redemption_credential() {
        let token = format!(r#"nap\u005f{}"#, "k".repeat(43));
        for (kind, json) in [
            (
                "runawaytime",
                format!(r#"{{"fuli_cookies":{{"{token}":"value"}}}}"#),
            ),
            (
                "b4u",
                format!(r#"{{"b4u_cdk_cookies":{{"cookie":"{token}"}}}}"#),
            ),
            ("x666", format!(r#"{{"x666_access_token":"{token}"}}"#)),
        ] {
            let extra = serde_json::from_str(&json).expect("fixture credentials");
            assert!(!can_redeem(kind, &extra, false, true));
        }
    }

    #[test]
    fn redemption_requires_an_applicable_code_or_valid_source_credentials() {
        let empty = CdkExtraConfig::default();
        for protocol in ["runawaytime", "b4u", "x666", "other"] {
            assert!(!can_redeem(protocol, &empty, false, true));
        }
        assert!(can_redeem("b4u", &empty, true, true));
        let token = CdkExtraConfig::from_json(r#"{"x666_access_token":"fixture"}"#);
        assert!(!can_redeem("x666", &token, true, false));
        assert!(can_redeem("x666", &token, false, false));
        assert!(!can_redeem("b4u", &token, false, true));
        let invalid = CdkExtraConfig::from_json(
            r#"{"x666_access_token":"bad\nvalue","fuli_cookies":{"k":"bad\nvalue"}}"#,
        );
        assert!(!can_redeem("x666", &invalid, false, false));
        assert!(!can_redeem("runawaytime", &invalid, false, true));
    }

    #[test]
    fn discovery_and_already_claimed_are_not_redemption_attempts() {
        for result in [
            json!({"success":true,"codes_redeemed":0,"failed_codes":[]}),
            json!({"success":false,"codes_redeemed":0,"failed_codes":[],"direct_reward":null}),
        ] {
            assert_eq!(redemption_observation(&result), None);
        }
        assert_eq!(
            redemption_observation(&json!({"success":false,"failed_codes":[{}]})),
            Some(false)
        );
        assert_eq!(
            redemption_observation(&json!({"success":true,"response":"denied"})),
            Some(false)
        );
        assert_eq!(
            redemption_observation(&json!({"success":true,"direct_reward":"2"})),
            Some(true)
        );
    }

    #[test]
    fn cdk_confirmation_requires_real_redemption_not_just_transport_or_discovery() {
        for unconfirmed in [
            json!({"success":true,"response":"<html>login</html>"}),
            json!({"success":true,"response":"{\"success\":false}"}),
            json!({"success":true,"codes_redeemed":0}),
            json!({"success":true,"direct_reward":"NaN"}),
            json!({"success":true,"direct_reward":"0"}),
        ] {
            assert!(!confirmed_redemption(&unconfirmed));
        }
        assert!(confirmed_redemption(
            &json!({"success":true,"response":"{\"success\":true}"})
        ));
        assert!(confirmed_redemption(
            &json!({"success":true,"codes_redeemed":1})
        ));
    }
}
