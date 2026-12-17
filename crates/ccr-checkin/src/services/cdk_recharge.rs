//! State-free owner for the existing explicit CDK recharge command.
use crate::account_manager::AccountError;
use crate::managers::checkin::builtin_providers::resolve_builtin_for_provider;
use crate::services::cdk_service::{CdkExtraConfig, CdkService};
use crate::{AccountManager, CheckinServiceError, ProviderManager};
use ccr_core::Secret;
use ccr_db::database::DbAccess;
use serde_json::Value;
use std::path::Path;

fn can_redeem(kind: &str, extra: &CdkExtraConfig, has_code: bool, topup: bool) -> bool {
    if has_code {
        return topup;
    }
    match kind {
        "runawaytime" => topup && extra.fuli_cookies.as_ref().is_some_and(|c| !c.is_empty()),
        "b4u" => {
            topup
                && extra
                    .b4u_cdk_cookies
                    .as_ref()
                    .is_some_and(|c| !c.is_empty())
        }
        "x666" => extra
            .x666_access_token
            .as_ref()
            .is_some_and(|s| !s.trim().is_empty()),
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
    execute_checked(checkin_dir, db, client, account_id, code, |_| true)
        .await
        .map_err(|error| error.to_string())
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
    let directory = checkin_dir.to_path_buf();
    let account_id = account_id.to_owned();
    let (provider, config, extra, cookies, api_user, topup) =
        tokio::task::spawn_blocking(move || {
            let account_manager = AccountManager::with_db(&directory, db.clone());
            let account = account_manager
                .get(&account_id)
                .map_err(|e| CheckinServiceError::Account(e.to_string()))?;
            let credentials = super::checkin_service::credentials_for(&directory, &account)?;
            let provider = ProviderManager::with_db(db)
                .get(&account.provider_id)
                .map_err(|e| CheckinServiceError::Provider(e.to_string()))?;
            if !reviewed(&provider)
                || !provider.enabled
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
            let extra = CdkExtraConfig::from_json(&account.extra_config);
            let topup = config
                .topup_path
                .as_ref()
                .map(|path| format!("{}{}", provider.base_url.trim_end_matches('/'), path));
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
    let has_code = !code.expose().is_empty();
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
        let response = request
            .json(&serde_json::json!({"key":code.expose()}))
            .send()
            .await
            .map_err(|_| CheckinServiceError::Network("Recharge request failed".into()))?;
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Ok(
            serde_json::json!({"success":status.is_success(),"cdk_code":code.expose(),"status_code":status.as_u16(),"response":body}),
        );
    }
    let result = CdkService::new(None)
        .fetch_and_topup(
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
    let patch: Value = serde_json::from_str(patch.expose())
        .map_err(|_| AccountError::InvalidPatch("Invalid CDK credential object"))?;
    let fields = patch.as_object().ok_or(AccountError::InvalidPatch(
        "Expected a CDK credential object",
    ))?;
    if fields.keys().any(|key| {
        !matches!(
            key.as_str(),
            "fuli_cookies" | "b4u_cdk_cookies" | "x666_access_token"
        )
    }) {
        return Err(AccountError::InvalidPatch("Unknown CDK credential field"));
    }
    serde_json::from_value::<CdkExtraConfig>(patch.clone())
        .map_err(|_| AccountError::InvalidPatch("Invalid CDK credential value"))?;
    let manager = AccountManager::with_db(checkin_dir, db);
    manager.patch_extra_config(account_id, |existing| {
        let mut current: Value =
            serde_json::from_str(existing).map_err(|_| AccountError::InvalidConfig)?;
        let current = current.as_object_mut().ok_or(AccountError::InvalidConfig)?;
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
        serde_json::to_string(current).map_err(|_| AccountError::InvalidConfig)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
