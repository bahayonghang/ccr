//! Existing encrypted rows must never be paired with an initialized replacement key.
use super::*;
use ccr_checkin::core::crypto::CryptoManager;

impl Storage {
    pub(super) fn require_existing_crypto(&self) -> Result<(), OperationError> {
        CryptoManager::load_existing(&self.crypto)
            .map(|_| ())
            .map_err(|_| OperationError::CryptoKeyUnavailable)
    }

    /// Empty captured storage keeps the existing first-use initialization path.
    pub(super) fn guard_crypto_initialization(&self) -> Result<(), OperationError> {
        self.accounts()
            .verify_device_key()
            .map_err(|error| match error {
                ccr_checkin::account_manager::AccountError::CryptoError(_) => {
                    OperationError::CryptoKeyUnavailable
                }
                _ => OperationError::Storage,
            })
    }
}

#[cfg(test)]
mod tests;
