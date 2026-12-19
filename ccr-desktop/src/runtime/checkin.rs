//! Local check-in accounts already stored in SQLite.
//! Opening this reader does not create a database, import accounts, call a provider,
//! or change the database.
use ccr_app::environments::EnvironmentPolicy;
use ccr_app::runtime::EnvironmentId;

pub mod catalog_sources;
#[cfg(feature = "native-checkin-fixture")]
pub(super) mod fixture;
pub mod history;
pub use history::*;
mod operations;
pub mod protocol_probe;
pub use operations::*;

use ccr_checkin::overview::{Overview, SavedBalances};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ccr_checkin::services::checkin_service::redact_provider_feedback;
use ccr_core::core::log_redact::redact_log_text;
use ccr_db::{database::repositories::checkin_repo, models::checkin::BalanceSnapshot};
use rusqlite::OpenFlags;

use super::{ConfigSource, Services};
use ccr_app::runtime::{AdmissionError, RequestKey, TaskSubscription};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckinError {
    Incompatible,
    Unsupported,
    Storage,
}

impl CheckinError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Incompatible => {
                "Incompatible database. Use a matching CCR version. / 数据库版本不兼容，请使用匹配的 CCR 版本。"
            }
            Self::Unsupported => {
                "Check-in accounts are read only for the local environment. / 只在本地环境读取签到账户"
            }
            Self::Storage => {
                "The local check-in database could not be read. / 无法读取本地签到数据库"
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredNumbers {
    pub remaining: String,
    pub total: String,
    pub used: String,
    pub currency: Option<String>,
    pub recorded_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoredBalance {
    Missing,
    Unusable,
    Numbers(StoredNumbers),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckinAccountRow {
    pub id: String,
    pub recovery: Option<ccr_checkin::record_manager::Recovery>,
    pub today: ccr_checkin::record_manager::AccountDay,
    pub version: ccr_checkin::account_manager::AccountVersion,
    pub profile: ccr_checkin::AccountProfile,
    pub created: chrono::DateTime<chrono::Utc>,
    pub provider_created: Option<chrono::DateTime<chrono::Utc>>,
    pub name: String,
    pub provider_id: String,
    pub provider_name: Option<String>,
    pub enabled: bool,
    pub last_checkin_at: Option<String>,
    pub last_balance_check_at: Option<String>,
    pub session_renewed: bool,
    pub balance: StoredBalance,
}

#[derive(Clone, PartialEq, Eq)]
pub struct EnrollmentTarget {
    pub token_supported: bool,
    pub created: chrono::DateTime<chrono::Utc>,
    pub id: String,
    pub catalog: ccr_checkin::builtin_providers::CatalogBinding,
    pub origin: Option<String>,
    pub capabilities: ccr_checkin::protocol::ProviderCapabilities,
    pub enabled: bool,
    fingerprint: [u8; 32],
}

impl std::fmt::Debug for EnrollmentTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EnrollmentTarget").finish_non_exhaustive()
    }
}

impl EnrollmentTarget {
    pub fn available(&self) -> bool {
        self.origin.is_some()
            && !self.catalog.requires_review()
            && self.capabilities != Default::default()
    }

    pub(crate) fn capture(provider: &ccr_db::models::checkin::CheckinProvider) -> Self {
        use sha2::{Digest, Sha256};
        // 不把 URL 或认证参数带入编辑器。旧客户端可能改址但不更新 updated_at。
        let mut digest = Sha256::new();
        digest.update(provider.created_at.to_rfc3339());
        if let Some(timestamp) = provider.updated_at {
            digest.update(timestamp.to_rfc3339());
        }
        for value in [
            &provider.name,
            provider.builtin_id.as_deref().unwrap_or_default(),
            &provider.base_url,
            &provider.checkin_path,
            &provider.balance_path,
            &provider.user_info_path,
            &provider.auth_header,
            &provider.auth_prefix,
        ] {
            digest.update(value.len().to_le_bytes());
            digest.update(value.as_bytes());
        }
        Self {
            token_supported: ccr_checkin::access::supported(provider),
            created: provider.created_at,
            id: provider.id.clone(),
            catalog: ccr_checkin::builtin_providers::CatalogBinding::inspect(provider),
            origin: ccr_checkin::protocol::validated_origin(provider)
                .filter(|origin| redact_provider_feedback(origin) == *origin),
            capabilities: ccr_checkin::protocol::ProviderCapabilities::inspect(provider),
            enabled: provider.enabled,
            fingerprint: digest.finalize().into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckinProviderRow {
    pub id: String,
    pub name: String,
    pub builtin_id: Option<String>,
    pub target: EnrollmentTarget,
    pub waf_cookie_names: Vec<String>,
    pub waf_cached: bool,
    pub cf_cached: bool,
    pub updated_at: Option<String>,
    pub enabled: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CheckinData {
    pub inbox: Option<std::sync::Arc<ccr_checkin::notifications::Inbox>>,
    pub balance_policy: Option<std::sync::Arc<ccr_checkin::balance_policy::Policy>>,
    pub balance_plan: Option<ccr_checkin::balance_policy::Plan>,
    pub schedule: Option<std::sync::Arc<ccr_checkin::schedule::Preview>>,
    pub accounts: Vec<CheckinAccountRow>,
    pub providers: Vec<CheckinProviderRow>,
    pub balances: SavedBalances,
    pub overview: std::sync::Arc<Overview>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CheckinSnapshot {
    NoDatabase,
    Accounts(CheckinData),
}

fn finite_number(value: f64) -> Option<String> {
    value.is_finite().then(|| format!("{value}"))
}

fn stored_balance(balance: &BalanceSnapshot) -> StoredBalance {
    let Some(remaining) = finite_number(balance.remaining_quota) else {
        return StoredBalance::Unusable;
    };
    let Some(total) = finite_number(balance.total_quota) else {
        return StoredBalance::Unusable;
    };
    let Some(used) = finite_number(balance.used_quota) else {
        return StoredBalance::Unusable;
    };
    let currency = ccr_checkin::overview::projected_unit(&balance.currency).map(str::to_owned);
    StoredBalance::Numbers(StoredNumbers {
        remaining,
        total,
        used,
        currency,
        recorded_at: balance.recorded_at.to_rfc3339(),
    })
}

fn project_data(
    accounts: Vec<ccr_db::models::checkin::CheckinAccount>,
    providers: Vec<ccr_db::models::checkin::CheckinProvider>,
    mut balances: HashMap<String, Option<BalanceSnapshot>>,
    cached: &std::collections::BTreeSet<String>,
) -> CheckinData {
    let sites: HashMap<_, _> = providers.iter().map(|p| (&p.id, p)).collect();
    let providers: Vec<_> = providers
        .iter()
        .map(|provider| {
            let builtin = ccr_checkin::builtin_providers::resolve_builtin_for_provider(provider);
            CheckinProviderRow {
                target: EnrollmentTarget::capture(provider),
                waf_cookie_names: ccr_checkin::WafCookieManager::policy_for_provider(provider)
                    .map(|p| p.required_cookie_names)
                    .unwrap_or_default(),
                waf_cached: cached.contains(&provider.id),
                cf_cached: cached
                    .contains(&ccr_checkin::CheckinService::cf_cache_key(&provider.id)),
                updated_at: provider.updated_at.map(|t| t.to_rfc3339()),
                builtin_id: provider
                    .builtin_id
                    .clone()
                    .or_else(|| builtin.map(|p| p.id)),
                id: provider.id.clone(),
                name: redact_provider_feedback(&provider.name),
                enabled: provider.enabled,
            }
        })
        .collect();
    let names: HashMap<_, _> = providers.iter().map(|p| (&p.id, &p.name)).collect();
    let mut summary = SavedBalances::default();
    let accounts = accounts
        .into_iter()
        .map(|account| {
            let provider_created = sites.get(&account.provider_id).map(|site| site.created_at);
            let since = account
                .created_at
                .max(provider_created.unwrap_or(account.created_at));
            let balance = match balances.remove(&account.id) {
                Some(None) => {
                    summary.unusable += 1;
                    StoredBalance::Unusable
                }
                saved => {
                    let latest = saved.flatten().filter(|b| b.recorded_at >= since);
                    summary.add(latest.as_ref(), None, None);
                    latest
                        .as_ref()
                        .map(stored_balance)
                        .unwrap_or(StoredBalance::Missing)
                }
            };
            CheckinAccountRow {
                recovery: None,
                today: ccr_checkin::record_manager::AccountDay::Unknown,
                version: ccr_checkin::account_manager::AccountVersion::capture(
                    &account,
                    sites.get(&account.provider_id).copied(),
                ),
                profile: ccr_checkin::AccountProfile::read(&account.extra_config),
                created: account.created_at,
                provider_created,
                id: account.id,
                name: redact_provider_feedback(&account.name),
                provider_name: names.get(&account.provider_id).map(|name| (*name).clone()),
                provider_id: account.provider_id,
                enabled: account.enabled,
                last_checkin_at: account
                    .last_checkin_at
                    .filter(|t| *t >= since)
                    .map(|time| time.to_rfc3339()),
                last_balance_check_at: account
                    .last_balance_check_at
                    .filter(|t| *t >= since)
                    .map(|time| time.to_rfc3339()),
                session_renewed: false,
                balance,
            }
        })
        .collect();
    CheckinData {
        inbox: None,
        balance_policy: Default::default(),
        balance_plan: Default::default(),
        schedule: None,
        accounts,
        providers,
        balances: summary,
        overview: Default::default(),
    }
}

fn read_connection(
    conn: &rusqlite::Connection,
    now: chrono::DateTime<chrono::Local>,
) -> Result<CheckinSnapshot, CheckinError> {
    read_connection_in_dir(conn, now, None)
}

fn read_connection_in_dir(
    conn: &rusqlite::Connection,
    now: chrono::DateTime<chrono::Local>,
    checkin_dir: Option<&Path>,
) -> Result<CheckinSnapshot, CheckinError> {
    let tx = conn
        .unchecked_transaction()
        .map_err(|_| CheckinError::Storage)?;
    let accounts = checkin_repo::get_all_accounts(&tx).map_err(|_| CheckinError::Storage)?;
    let renewed: std::collections::HashSet<String> = checkin_dir
        .filter(|dir| dir.is_dir())
        .map(|dir| {
            accounts
                .iter()
                .filter(|account| {
                    ccr_checkin::CheckinService::is_session_renewed(dir, account)
                })
                .map(|account| account.id.clone())
                .collect()
        })
        .unwrap_or_default();
    let providers = checkin_repo::get_all_providers(&tx).map_err(|_| CheckinError::Storage)?;
    let overview =
        Overview::read(&tx, now, &accounts, &providers).map_err(|_| CheckinError::Storage)?;
    let balances = overview.latest_balance_states();
    // 缺表可使用默认值。无法读取时只禁用对应的设置，保留账户、历史和其他策略。
    let plan = ccr_checkin::balance_policy::Plan::read(&tx).ok();
    let inbox = ccr_checkin::notifications::Inbox::read(&tx).ok();
    let policy = ccr_checkin::balance_policy::Policy::read(
        &tx,
        now.to_utc(),
        &accounts,
        &providers,
        &balances,
    )
    .ok();
    // 策略或流水损坏时关闭预览和保存，保留账户管理和其他修复入口。
    let schedule = ccr_checkin::schedule::Preview::read(&tx, now, &accounts, &providers, |_| None)
        .ok()
        .map(std::sync::Arc::new);
    let cached = checkin_repo::valid_waf_provider_ids(&tx).map_err(|_| CheckinError::Storage)?;
    tx.commit().map_err(|_| CheckinError::Storage)?;
    let mut data = project_data(accounts, providers, balances, &cached.into_iter().collect());
    for account in &mut data.accounts {
        account.session_renewed = renewed.contains(&account.id);
    }
    data.overview = std::sync::Arc::new(overview);
    data.balance_policy = policy.map(std::sync::Arc::new);
    data.balance_plan = plan;
    data.schedule = schedule;
    data.inbox = inbox.map(std::sync::Arc::new);
    let providers: HashMap<_, _> = data.providers.iter().map(|site| (&site.id, site)).collect();
    for account in &mut data.accounts {
        use ccr_checkin::record_manager::AccountDay;
        let site = providers.get(&account.provider_id);
        account.today = if !account.enabled || site.is_some_and(|site| !site.enabled) {
            AccountDay::Disabled
        } else if site.is_none_or(|site| !site.target.capabilities.checkin.available()) {
            AccountDay::Unsupported
        } else {
            data.overview.account_day(&account.id)
        };
        account.recovery = data.overview.recovery(&account.id).cloned();
    }
    Ok(CheckinSnapshot::Accounts(data))
}

fn existing_file(path: PathBuf) -> Result<Option<PathBuf>, CheckinError> {
    match std::fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() => Ok(Some(path)),
        Ok(_) => Err(CheckinError::Storage),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(CheckinError::Storage),
    }
}

fn database_path(source: &ConfigSource) -> Result<Option<PathBuf>, CheckinError> {
    match source {
        ConfigSource::Benchmark(layout) => existing_file(layout.path("ui/ccr-ui.db")),
        ConfigSource::Local => {
            let home = dirs::home_dir().ok_or(CheckinError::Storage)?;
            existing_file(home.join(".ccr-ui").join("ccr-ui.db"))
        }
        ConfigSource::Fixture { registry, .. } => {
            if !registry.is_absolute() {
                return Err(CheckinError::Storage);
            }
            let root = registry.parent().ok_or(CheckinError::Storage)?;
            existing_file(root.join("checkin.db"))
        }
    }
}

fn open_reader(path: &Path) -> Result<rusqlite::Connection, CheckinError> {
    let conn = rusqlite::Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| CheckinError::Storage)?;
    conn.busy_timeout(Duration::from_secs(5))
        .map_err(|_| CheckinError::Storage)?;
    ccr_db::database::checkin_compat::prepare_reader(&conn).map_err(|e| match e {
        ccr_db::database::checkin_compat::CompatibilityError::Incompatible => {
            CheckinError::Incompatible
        }
        _ => CheckinError::Storage,
    })?;
    Ok(conn)
}

fn read_source(source: &ConfigSource) -> Result<CheckinSnapshot, CheckinError> {
    read_source_at(source, chrono::Local::now())
}

fn read_source_at(
    source: &ConfigSource,
    now: chrono::DateTime<chrono::Local>,
) -> Result<CheckinSnapshot, CheckinError> {
    let Some(path) = database_path(source)? else {
        return Ok(CheckinSnapshot::NoDatabase);
    };
    let checkin_dir = match source {
        ConfigSource::Local => ccr_checkin::CheckinService::default_checkin_dir().ok(),
        ConfigSource::Benchmark(layout) => Some(layout.path("crypto/checkin")),
        ConfigSource::Fixture { .. } => path.parent().map(|root| root.join("checkin-crypto")),
    };
    read_connection_in_dir(&open_reader(&path)?, now, checkin_dir.as_deref())
}

impl Services {
    pub(crate) fn checkin_now(&self) -> chrono::DateTime<chrono::Local> {
        #[cfg(test)]
        if let Some(at) = *self
            .checkin_at
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            return at;
        }
        chrono::Local::now()
    }

    #[cfg(test)]
    pub(crate) fn set_checkin_at(&self, at: chrono::DateTime<chrono::Local>) {
        *self
            .checkin_at
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(at);
    }

    pub fn checkin_request(
        &self,
        key: RequestKey,
    ) -> Result<TaskSubscription<CheckinSnapshot, CheckinError>, AdmissionError> {
        let services = self.clone();
        let local = EnvironmentPolicy::Independent
            .admit(&key.environment)
            .is_ok();
        self.executor.read(key, move |_, _| {
            if !local {
                return Err(CheckinError::Unsupported);
            }
            services.checkin_snapshot()
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn balance(remaining: f64, total: f64, used: f64, currency: &str) -> BalanceSnapshot {
        let mut balance =
            BalanceSnapshot::new("account".into(), total, used, remaining, currency.into());
        balance.recorded_at = chrono::DateTime::parse_from_rfc3339("2024-04-04T00:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        balance
    }

    #[test]
    fn stored_numbers_keep_real_values_and_reject_non_finite() {
        let stored = stored_balance(&balance(7.5, 10.0, 2.5, "USD"));
        assert_eq!(
            stored,
            StoredBalance::Numbers(StoredNumbers {
                remaining: "7.5".into(),
                total: "10".into(),
                used: "2.5".into(),
                currency: Some("USD".into()),
                recorded_at: "2024-04-04T00:00:00+00:00".into(),
            })
        );
        assert_eq!(
            stored_balance(&balance(f64::NAN, 1.0, 0.0, "USD")),
            StoredBalance::Unusable
        );
        assert_eq!(
            stored_balance(&balance(1.0, f64::INFINITY, 0.0, "USD")),
            StoredBalance::Unusable
        );
    }

    #[test]
    fn new_api_review_and_quota_only_show_the_checked_origin() {
        let unit = "quota · https://example.invalid";
        let StoredBalance::Numbers(value) = stored_balance(&balance(1., 2., 1., unit)) else {
            panic!()
        };
        assert_eq!(value.currency.as_deref(), Some(unit));
        let secret = format!("nap_{}", "x".repeat(43));
        for origin in [
            "https://user:pass@example.invalid".into(),
            "https://example.invalid?private=1".into(),
            "https://example.invalid#private".into(),
            format!("https://{secret}.invalid"),
        ] {
            let site =
                ccr_db::models::checkin::CheckinProvider::new("Fixture".into(), origin.clone());
            assert!(EnrollmentTarget::capture(&site).origin.is_none());
            assert!(ccr_checkin::overview::projected_unit(&format!("quota · {origin}")).is_none());
        }
        assert!(
            ccr_checkin::overview::projected_unit("quota · https://example.invalid/private")
                .is_none()
        );
        assert!(ccr_checkin::overview::known_unit(unit).is_none());
    }

    #[test]
    fn projection_drops_cookies_provider_url_and_extra_config() {
        let mut provider = ccr_db::models::checkin::CheckinProvider::new(
            "Fixture provider".into(),
            "https://example.invalid/checkin-secret-sentinel".into(),
        );
        provider.id = "provider-1".into();
        let mut account = ccr_db::models::checkin::CheckinAccount::new(
            provider.id.clone(),
            "Desk account".into(),
            "checkin-secret-sentinel".into(),
            "checkin-secret-sentinel".into(),
        );
        account.id = "account-1".into();
        account.extra_config = r#"{"token":"checkin-secret-sentinel"}"#.into();
        let mut snapshot = balance(7.5, 10.0, 2.5, "USD");
        account.created_at = snapshot.recorded_at;
        provider.created_at = snapshot.recorded_at;
        snapshot.account_id = account.id.clone();
        let rows = project_data(
            vec![account],
            vec![provider],
            HashMap::from([(snapshot.account_id.clone(), Some(snapshot))]),
            &Default::default(),
        );
        let rendered = format!("{rows:?}");
        assert!(rendered.contains("Desk account"));
        assert!(rendered.contains("Fixture provider"));
        assert!(rendered.contains("7.5"));
        assert!(!rendered.contains("checkin-secret-sentinel"));
        assert!(!rendered.contains("example.invalid"));
        assert!(!rendered.contains("extra_config"));
        assert!(!rendered.contains("cookies"));
    }

    pub(super) fn public_read(root: &Path) -> Result<CheckinSnapshot, CheckinError> {
        use ccr_app::runtime::{Completion, Platform, RuntimeOwner, TaskEvent};
        let runtime = RuntimeOwner::new().unwrap();
        let services = Services::new(
            runtime.handle(),
            ConfigSource::Fixture {
                profiles: root.join("profiles.toml"),
                registry: root.join("registry.toml"),
                delay: Duration::ZERO,
            },
        );
        let mut result = services
            .checkin_request(RequestKey {
                environment: EnvironmentId::Local("application".into()),
                platform: Platform::Claude,
                generation: 1,
                request_id: 1,
            })
            .unwrap();
        let terminal = tokio::runtime::Runtime::new().unwrap().block_on(async {
            loop {
                if let TaskEvent::Terminal(value) = result.next().await.unwrap() {
                    break value;
                }
            }
        });
        let result = match terminal.as_ref() {
            Completion::Success(snapshot) => Ok(snapshot.clone()),
            Completion::Failed(error) => Err(*error),
            _ => panic!("reader returned no snapshot"),
        };
        runtime.shutdown();
        result
    }

    #[test]
    fn directory_at_database_path_is_a_read_error() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("checkin.db")).unwrap();
        assert_eq!(public_read(root.path()), Err(CheckinError::Storage));
    }

    #[test]
    fn malformed_sample_time_is_local_to_the_affected_account() {
        use ccr_db::models::checkin::{CheckinAccount, CheckinProvider};
        let root = tempfile::tempdir().unwrap();
        let conn = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
        ccr_db::database::migrations::run_all_migrations(&conn, root.path()).unwrap();
        let mut provider = CheckinProvider::new("Example".into(), "https://example.invalid".into());
        provider.created_at = balance(0., 0., 0., "").recorded_at;
        checkin_repo::insert_provider(&conn, &provider).unwrap();
        for id in ["mixed", "bad"] {
            let mut account =
                CheckinAccount::new(provider.id.clone(), id.into(), String::new(), String::new());
            account.id = id.into();
            account.created_at = provider.created_at;
            checkin_repo::insert_account(&conn, &account).unwrap();
        }
        conn.execute_batch(
            "INSERT INTO checkin_balances(id, account_id, total_quota, used_quota, remaining_quota, currency, recorded_at) VALUES
               ('earlier','mixed',20,11,9,'USD','2025-04-03T09:00:00Z'),
               ('later','mixed',20,8,12,'USD','2025-04-03 12:00:00'),
               ('offset','mixed',20,9,11,'USD','2025-04-03T15:00:00+04:00'),
               ('bad-date','bad',20,1,19,'USD','invalid');"
        ).unwrap();
        let CheckinSnapshot::Accounts(data) = public_read(root.path()).unwrap() else {
            panic!("expected the remaining accounts");
        };
        assert_eq!(data.accounts.len(), 2);
        assert_eq!(data.balances.unusable, 1);
        let bad = data.accounts.iter().find(|a| a.id == "bad").unwrap();
        assert_eq!(bad.balance, StoredBalance::Unusable);
        let mixed = data.accounts.iter().find(|a| a.id == "mixed").unwrap();
        assert!(
            matches!(&mixed.balance, StoredBalance::Numbers(v) if v.remaining == "12" && v.recorded_at == "2025-04-03T12:00:00+00:00")
        );
        // 未来读数与当前读数在同一毫秒内。两页必须复用同一时刻的最新样本。
        conn.execute_batch(
            "INSERT INTO checkin_balances VALUES
             ('future','mixed',95,0,95,'USD','2025-04-03T12:00:00.000001Z');",
        )
        .unwrap();
        let now = "2025-04-03T12:00:00Z".parse().unwrap();
        let CheckinSnapshot::Accounts(data) = read_connection(&conn, now).unwrap() else {
            panic!("expected the same accounts");
        };
        assert_eq!(data.balances.groups["USD"].remaining, 12.);
        assert_eq!(
            data.overview.report(&Default::default()).balances,
            data.balances
        );
        assert!(
            data.accounts
                .iter()
                .any(|a| a.id == "mixed" && a.balance == mixed.balance)
        );
    }

    #[test]
    fn local_snapshot_groups_only_latest_usable_current_accounts() {
        use ccr_db::{
            database,
            models::checkin::{CheckinAccount, CheckinProvider},
        };
        let root = tempfile::tempdir().unwrap();
        let conn = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
        database::migrations::run_all_migrations(&conn, root.path()).unwrap();
        let mut provider = CheckinProvider::new("Example".into(), "https://example.invalid".into());
        provider.created_at = balance(0., 0., 0., "").recorded_at;
        provider.builtin_id = Some("example".into());
        checkin_repo::insert_provider(&conn, &provider).unwrap();
        for id in ["a", "b", "zero", "missing", "invalid", "unknown"] {
            let mut account =
                CheckinAccount::new(provider.id.clone(), id.into(), "secret".into(), "7".into());
            account.id = id.into();
            account.created_at = provider.created_at;
            account.enabled = id != "b";
            account.last_balance_check_at = Some(balance(0., 0., 0., "").recorded_at);
            checkin_repo::insert_account(&conn, &account).unwrap();
        }
        conn.pragma_update(None, "foreign_keys", false).unwrap();
        for (id, key, day, currency, total, used, remaining) in [
            ("a", "old", 1, "EUR", 50., 40., 10.),
            ("a", "lower", 4, "USD", 70., 20., 50.),
            ("a", "winner", 4, " USD ", 20., 6., 14.),
            ("b", "b", 2, "USD", 11., 4., 7.),
            ("zero", "c", 5, "CNY", 0., 0., 0.),
            ("invalid", "d", 1, "USD", f64::INFINITY, 1., 1.),
            ("unknown", "e", 1, "   ", 1., 1., 0.),
            ("orphan", "f", 1, "USD", 200., 100., 100.),
        ] {
            let mut row = balance(remaining, total, used, currency);
            row.account_id = id.into();
            row.id = key.into();
            row.recorded_at += chrono::Duration::days(day);
            checkin_repo::insert_balance(&conn, &row).unwrap();
        }
        let CheckinSnapshot::Accounts(data) = public_read(root.path()).unwrap() else {
            panic!("existing DB")
        };
        assert_eq!(data.providers[0].builtin_id.as_deref(), Some("example"));
        let a = data.accounts.iter().find(|row| row.id == "a").unwrap();
        assert_eq!(a.provider_id, provider.id);
        assert_eq!(
            a.last_balance_check_at.as_deref(),
            Some("2024-04-04T00:00:00+00:00")
        );
        let StoredBalance::Numbers(value) = &a.balance else {
            panic!("saved balance")
        };
        assert_eq!(
            (&value.remaining, value.currency.as_deref()),
            (&"14".to_string(), Some("USD"))
        );
        let summary = &data.balances;
        assert_eq!(data.accounts.len(), 6);
        assert_eq!(
            (summary.missing, summary.unusable, summary.unknown_unit),
            (1, 1, 1)
        );
        assert_eq!(summary.groups.len(), 2);
        let usd = &summary.groups["USD"];
        assert_eq!(
            (usd.accounts, usd.remaining, usd.total, usd.used),
            (2, 21., 31., 10.)
        );
        assert_eq!(usd.from.to_rfc3339(), "2024-04-06T00:00:00+00:00");
        assert_eq!(usd.to.to_rfc3339(), "2024-04-08T00:00:00+00:00");
        let cny = &summary.groups["CNY"];
        assert_eq!(
            (cny.accounts, cny.remaining, cny.total, cny.used),
            (1, 0., 0., 0.)
        );
    }

    #[test]
    fn missing_fixture_file_does_not_create_a_database() {
        let root = tempfile::tempdir().unwrap();
        let registry = root.path().join("registry.toml");
        let source = ConfigSource::Fixture {
            profiles: root.path().join("profiles.toml"),
            registry: registry.clone(),
            delay: std::time::Duration::ZERO,
        };
        let snapshot = read_source(&source).unwrap();
        assert_eq!(snapshot, CheckinSnapshot::NoDatabase);
        assert!(!root.path().join("checkin.db").exists());
        assert!(!root.path().join("checkin.db-wal").exists());
        assert!(!root.path().join("checkin.db-shm").exists());
    }

    #[test]
    fn reading_an_existing_database_does_not_rewrite_it() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("checkin.db");
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.pragma_update(None, "journal_mode", "DELETE").unwrap();
            let mode: String = conn
                .query_row("PRAGMA journal_mode", [], |row| row.get(0))
                .unwrap();
            assert_eq!(mode, "delete");
        }
        let before = std::fs::read(&path).unwrap();
        let source = ConfigSource::Fixture {
            profiles: root.path().join("profiles.toml"),
            registry: root.path().join("registry.toml"),
            delay: std::time::Duration::ZERO,
        };
        let error = read_source(&source).unwrap_err();
        assert_eq!(error, CheckinError::Storage);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert!(!root.path().join("checkin.db-wal").exists());
        assert!(!root.path().join("checkin.db-shm").exists());
    }
}
