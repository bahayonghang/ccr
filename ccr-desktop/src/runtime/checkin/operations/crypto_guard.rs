//! Existing encrypted rows must never be paired with an initialized replacement key.
use super::*;

impl Storage {
    pub(super) fn require_existing_crypto(&self) -> Result<(), OperationError> {
        // 网络任务仅检查密钥是否可读，选中账户的解密失败由业务层按账户报告。
        ccr_checkin::CryptoManager::load_existing(&self.crypto)
            .map(|_| ())
            .map_err(|_| OperationError::CryptoKeyUnavailable)
    }
}

#[cfg(test)]
mod tests;
