//! CheckIn 管理器子模块。

pub mod account_manager;
mod account_profile;
pub use account_profile::{AccountProfile, ProfileEdit};
pub mod balance_manager;
pub mod balance_policy;
pub mod builtin_providers;
pub mod export_manager;
pub mod notifications;
pub mod provider_manager;
pub mod record_manager;
pub mod schedule;
pub mod waf_cookie_manager;

pub use account_manager::AccountManager;
pub use balance_manager::BalanceManager;
pub use export_manager::ExportManager;
pub use provider_manager::ProviderManager;
pub use record_manager::{RecordManager, TodayStats};
pub use waf_cookie_manager::WafCookieManager;

use ccr_db::database::{DbAccess, checkin_compat};
use std::path::PathBuf;

// 存储探测与实际写入之间可能已有另一客户端升级。拿到写锁后再验版本，
// 此前不得创建密钥或清理缓存。闭包只使用本事务，禁止再次借池。
fn with_writer<T, E>(
    db: &DbAccess,
    write: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<T, E>,
) -> Result<T, E>
where
    E: From<crate::core::error::DbError> + From<checkin_compat::CompatibilityError>,
{
    db.with_connection(|conn| {
        let tx =
            rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
        let result = checkin_compat::validate_writer(&tx)
            .map_err(E::from)
            .and_then(|()| write(&tx));
        if result.is_ok() {
            tx.commit()?;
        }
        Ok(result)
    })?
}

/// 获取签到数据目录: `~/.ccr/checkin/`
pub fn get_checkin_dir() -> Result<PathBuf, crate::core::error::DbError> {
    let home = dirs::home_dir().ok_or(crate::core::error::DbError::HomeDirNotFound)?;
    let dir = home.join(".ccr").join("checkin");
    if !dir.exists() {
        std::fs::create_dir_all(&dir)
            .map_err(|e| crate::core::error::DbError::DirectoryCreation(e.to_string()))?;
    }
    Ok(dir)
}
