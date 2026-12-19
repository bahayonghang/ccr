//! # ccr-checkin
//!
//! Checkin 业务域。

pub mod access;
pub mod core;
pub mod credential_parse;
pub mod managers;
pub mod protocol;
pub mod services;
pub use services::catalog_probe;
pub use services::catalog_sync;
pub use services::overview;
pub use services::protocol_probe;
pub use services::sub2api;

pub mod models {
    pub mod checkin {
        pub use ccr_db::models::checkin::*;
    }
}

pub use core::crypto::*;

/// Admit an existing native check-in store without creating a replacement key.
/// Only an upgrade needs to validate all ciphertext; metadata-only operations
/// on current storage continue to work without the device key.
pub fn prepare_native_write(
    database: &std::path::Path,
    crypto: &std::path::Path,
) -> Result<(), ccr_db::database::checkin_compat::CompatibilityError> {
    ccr_db::database::checkin_compat::prepare_write(database, device_key_verifier(crypto))
}

/// Verify all credentials with one lazily loaded, never initialized device key.
pub fn device_key_verifier(crypto: &std::path::Path) -> impl FnMut(&str) -> bool + '_ {
    let key = std::cell::OnceCell::new();
    move |ciphertext| {
        key.get_or_init(|| CryptoManager::load_existing(crypto).ok())
            .as_ref()
            .is_some_and(|key| access::verify(key, ciphertext).is_ok())
    }
}
pub use core::error::*;
pub use managers::checkin::*;
pub use models::checkin::*;
pub use services::cdk_service::{
    CdkError, CdkExtraConfig, CdkRedeemError, CdkService, CdkTopupResult,
};
pub use services::checkin_service::{
    CheckinExecutionResult, CheckinService, TodayCheckinStats, WafCookieValidationResult,
    resolve_checkin_proxy_url,
};
