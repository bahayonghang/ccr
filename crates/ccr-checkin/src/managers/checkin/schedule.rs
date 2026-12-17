//! Local check-in preferences and side-effect-free schedule previews.
use serde::{Deserialize, Serialize};
mod preview;
pub use preview::{DispatchHistory, Exclusion, Permit, Preview, ScheduledAttempt, Trigger};

/// Local wall-clock minutes in [start, end), with at most two retry delays.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub start: u16,
    pub end: u16,
    pub catch_up: bool,
    pub refresh_balance: bool,
    pub retry_minutes: Vec<u16>,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            start: 480,
            end: 600,
            catch_up: true,
            refresh_balance: true,
            retry_minutes: vec![5, 15],
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Schedule {
    pub enabled: bool,
    pub parallel: u8,
    pub per_site: u8,
    pub policy: Policy,
}

impl Default for Schedule {
    fn default() -> Self {
        Self {
            enabled: false,
            parallel: 3,
            per_site: 1,
            policy: Policy::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Invalid {
    Window,
    Concurrency,
    Retry,
}

impl Policy {
    pub fn validate(&self) -> Result<(), Invalid> {
        if self.start >= self.end || self.end > 1440 {
            return Err(Invalid::Window);
        }
        let delays = &self.retry_minutes;
        if delays.len() > 2
            || delays.iter().any(|n| !(1..=1439).contains(n))
            || delays.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return Err(Invalid::Retry);
        }
        Ok(())
    }
}

impl Schedule {
    pub fn validate(&self) -> Result<(), Invalid> {
        if !(1..=16).contains(&self.parallel) || !(1..=self.parallel).contains(&self.per_site) {
            return Err(Invalid::Concurrency);
        }
        self.policy.validate()
    }
}

use crate::{
    CheckinAccount, CheckinProvider,
    account_manager::{AccountError, AccountVersion},
};
use ccr_core::core::guarded_write::content_version_token;
use ccr_db::database::{DbAccess, repositories::checkin_repo as repo};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum Rule {
    #[default]
    Inherit,
    Off,
    Custom(Policy),
}

#[derive(Clone)]
pub enum Edit {
    Global(Schedule),
    Accounts(BTreeSet<String>, Rule),
}

#[derive(Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    #[serde(default)]
    consent: bool,
    global: Schedule,
    overrides: BTreeMap<String, Rule>,
}

#[derive(Clone, PartialEq, Eq)]
struct Target {
    key: String,
    version: AccountVersion,
}

/// A reviewed local configuration bound to the exact account and provider rows.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Book {
    stored: Stored,
    revision: Option<String>,
    draft: bool,
    targets: BTreeMap<String, Target>,
}

impl std::fmt::Debug for Book {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Book")
            .field("global", self.global())
            .finish_non_exhaustive()
    }
}

impl Book {
    /// Read alongside the account rows in one transaction. Never initialize a missing document.
    pub fn read(
        conn: &rusqlite::Connection,
        accounts: &[CheckinAccount],
        providers: &[CheckinProvider],
    ) -> rusqlite::Result<Self> {
        let raw = repo::schedule::load(conn)?;
        let mut stored: Stored = raw
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(|_| rusqlite::Error::InvalidQuery)?
            .unwrap_or_default();
        // 旧界面明确承诺只保存预览。保留窗口和账户覆盖，须在可执行版本重新开启。
        stored.global.enabled &= stored.consent;
        if stored.global.validate().is_err()
            || stored
                .overrides
                .values()
                .any(|rule| matches!(rule, Rule::Custom(p) if p.validate().is_err()))
        {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let sites: HashMap<_, _> = providers.iter().map(|p| (&p.id, p)).collect();
        let mut targets = BTreeMap::new();
        for a in accounts {
            let site = sites.get(&a.provider_id).copied();
            let identity = serde_json::to_vec(&(
                &a.id,
                a.created_at,
                &a.provider_id,
                site.map(|p| p.created_at),
            ))
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
            targets.insert(
                a.id.clone(),
                Target {
                    key: content_version_token(&identity),
                    version: AccountVersion::capture(a, site),
                },
            );
        }
        Ok(Self {
            stored,
            targets,
            revision: raw.map(|s| content_version_token(s.as_bytes())),
            draft: false,
        })
    }

    pub fn global(&self) -> &Schedule {
        &self.stored.global
    }

    pub fn rule(&self, id: &str) -> Rule {
        self.targets
            .get(id)
            .and_then(|a| self.stored.overrides.get(&a.key))
            .cloned()
            .unwrap_or_default()
    }

    /// Apply a draft in memory so a caller can inspect its effects before saving.
    pub fn edited(&self, edit: &Edit) -> Result<Self, AccountError> {
        let mut next = self.clone();
        next.draft = true;
        let invalid = |_| AccountError::InvalidConfig;
        match edit {
            Edit::Global(plan) => {
                plan.validate().map_err(invalid)?;
                next.stored.global = plan.clone();
                next.stored.consent = plan.enabled;
            }
            Edit::Accounts(ids, rule) => {
                if ids.is_empty() {
                    return Err(AccountError::Changed);
                }
                if let Rule::Custom(p) = rule {
                    p.validate().map_err(invalid)?;
                }
                for id in ids {
                    let key = &self.targets.get(id).ok_or(AccountError::Changed)?.key;
                    if rule == &Rule::Inherit {
                        next.stored.overrides.remove(key);
                    } else {
                        next.stored.overrides.insert(key.clone(), rule.clone());
                    }
                }
            }
        }
        Ok(next)
    }

    /// Revalidate all reviewed rows and the previous policy under one write lock.
    pub fn save(&self, db: &DbAccess, edit: &Edit) -> Result<(), AccountError> {
        let next = self.edited(edit)?;
        let policy =
            serde_json::to_string(&next.stored).map_err(|_| AccountError::InvalidConfig)?;
        super::with_writer(db, |tx| {
            let current = Self::read(
                tx,
                &repo::get_all_accounts(tx)?,
                &repo::get_all_providers(tx)?,
            )?;
            if self != &current {
                return Err(AccountError::Changed);
            }
            repo::schedule::save(tx, &policy)?;
            Ok(())
        })
    }
}
