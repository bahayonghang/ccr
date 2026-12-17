//! # ccr-checkin
//!
//! Checkin 业务域。

pub mod core;
pub mod managers;
pub mod services;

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
    let key = std::cell::OnceCell::new();
    ccr_db::database::checkin_compat::prepare_write(database, |ciphertext| {
        key.get_or_init(|| CryptoManager::load_existing(crypto).ok())
            .as_ref()
            .is_some_and(|key| key.decrypt(ciphertext).is_ok())
    })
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
