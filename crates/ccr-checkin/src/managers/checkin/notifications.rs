//! Redacted receipts and local notification policy.
use super::{account_manager::AccountIdentity, with_writer};
use ccr_db::database::{
    DbAccess,
    checkin_compat::CompatibilityError as Error,
    repositories::checkin_repo::{self as repo, notifications as store},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::record_manager::{AccountDay, day_start};

impl Summary {
    fn prior<T: chrono::TimeZone>(now: &DateTime<T>) -> rusqlite::Result<DateTime<T>> {
        day_start(now, None)?
            .checked_sub_signed(chrono::Duration::nanoseconds(1))
            .map(|at| at.with_timezone(&now.timezone()))
            .ok_or(rusqlite::Error::InvalidQuery)
    }

    pub fn due<T: chrono::TimeZone>(
        conn: &rusqlite::Connection,
        now: DateTime<T>,
    ) -> rusqlite::Result<bool> {
        if !Settings::read(conn)?.daily {
            return Ok(false);
        }
        let date = Self::prior(&now)?.date_naive();
        Ok(store::load(conn, &format!("day/{date}"))?.is_none())
    }

    /// Recompute the previous local day from confirmed history under the writer lock.
    pub fn close<T: chrono::TimeZone>(
        db: &DbAccess,
        now: DateTime<T>,
    ) -> Result<Option<Request>, Error> {
        let end = Self::prior(&now)?;
        let date = end.date_naive();
        let id = format!("day/{date}");
        with_writer(db, |tx| {
            let prefs = Settings::read(tx)?;
            if !prefs.daily || store::load(tx, &id)?.is_some() {
                return Ok(None);
            }
            let mut sites = repo::get_all_providers(tx)?;
            sites.retain(|p| p.created_at <= end.to_utc());
            let mut accounts = repo::get_all_accounts(tx)?;
            accounts.retain(|a| a.created_at <= end.to_utc());
            let overview = crate::overview::Overview::read(tx, end.clone(), &accounts, &sites)?;
            let report = overview.report(&Default::default());
            if !report.history_available {
                return Err(Error::Incompatible);
            }
            let Some(day) = report.days.get(&date) else {
                return Ok(None);
            };
            let attempts = store::day_attempts(tx, day_start(&end, None)?, end.to_utc())?;
            let summary = Summary {
                date,
                completed: report.completed,
                targets: report.targets,
                failed: report.failed,
                pending: report.pending_confirmation,
                skipped: report.skipped,
                rewards: day.rewards.clone(),
            };
            let excluded = report
                .exclusions
                .iter()
                .map(|(id, _)| id)
                .collect::<std::collections::HashSet<_>>();
            let items: Vec<_> = accounts
                .iter()
                .filter(|account| !excluded.contains(&account.id))
                .filter_map(|account| {
                    let result = match overview.account_day(&account.id) {
                        AccountDay::Completed => ResultKind::Completed,
                        AccountDay::PendingConfirmation => ResultKind::Unconfirmed,
                        AccountDay::Skipped | AccountDay::Disabled | AccountDay::Unsupported => {
                            ResultKind::Skipped
                        }
                        AccountDay::NoRecord | AccountDay::Unknown => return None,
                        _ => ResultKind::Failed,
                    };
                    let site = sites.iter().find(|p| p.id == account.provider_id);
                    let identity = AccountIdentity::capture(account, site);
                    let mut item = Item::new(&identity, result, false);
                    // 汇总包含整天的尝试。旧记录缺少凭据绑定或跨身份时，只保留结果。
                    if !attempts.get(&account.id).is_some_and(|rows| {
                        rows.iter()
                            .all(|row| identity.owns_attempt(&row.id, row.at))
                    }) {
                        item.account = None;
                    }
                    Some(item)
                })
                .collect();
            if items.is_empty() {
                return Ok(None);
            }
            let event = Event {
                id: id.clone(),
                at: now.to_utc(),
                kind: Kind::Daily,
                items,
                summary: Some(summary),
            };
            let body = serde_json::to_string(&event).map_err(|_| Error::Incompatible)?;
            store::put(tx, &id, &body)?;
            Ok(
                (prefs.system && (!prefs.failures_only || report.failed > 0)).then_some(Request {
                    id,
                    message: Message::Daily,
                }),
            )
        })
    }
}

pub fn new_receipt() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub system: bool,
    pub failures_only: bool,
    pub exceptions: bool,
    pub daily: bool,
}

impl Settings {
    pub fn read(conn: &rusqlite::Connection) -> rusqlite::Result<Self> {
        store::load(conn, "settings")?
            .map(|raw| serde_json::from_str(&raw))
            .transpose()
            .map(Option::unwrap_or_default)
            .map_err(|_| rusqlite::Error::InvalidQuery)
    }

    pub fn save(self, db: &DbAccess, next: Self) -> Result<(), Error> {
        with_writer(db, |tx| {
            if Self::read(tx)? != self {
                return Err(Error::Conflict);
            }
            let body = serde_json::to_string(&next).map_err(|_| Error::Incompatible)?;
            Ok(store::put(tx, "settings", &body)?)
        })
    }
}

/// Only these fixed categories can cross the system boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    Daily,
    Completed,
    Failed,
    Low,
    Unconfirmed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub id: String,
    pub message: Message,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Daily,
    ManualCheckin,
    ManualBalance,
    Scheduled,
    Periodic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResultKind {
    Completed,
    Already,
    Updated,
    Recent,
    Failed,
    Skipped,
    Unconfirmed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    account: Option<String>,
    #[serde(skip)]
    rechecked: bool,
    pub result: ResultKind,
    pub balance_failed: bool,
    pub low_since: Option<DateTime<Utc>>,
}

impl Item {
    pub fn new(identity: &AccountIdentity, result: ResultKind, balance_failed: bool) -> Self {
        Self {
            account: identity.balance_binding(),
            rechecked: false,
            result,
            balance_failed,
            low_since: None,
        }
    }

    /// Record a read-only verification without reporting a new submission.
    pub fn pending_verification(identity: &AccountIdentity) -> Self {
        Self {
            rechecked: true,
            ..Self::new(identity, ResultKind::Unconfirmed, false)
        }
    }

    pub fn matches(&self, identity: &AccountIdentity) -> bool {
        self.account.is_some() && self.account == identity.balance_binding()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub id: String,
    pub at: DateTime<Utc>,
    pub kind: Kind,
    pub items: Vec<Item>,
    pub summary: Option<Summary>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    pub date: chrono::NaiveDate,
    pub completed: usize,
    pub targets: usize,
    pub failed: usize,
    pub pending: usize,
    pub skipped: usize,
    pub rewards: std::collections::BTreeMap<String, f64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Inbox {
    pub settings: Settings,
    pub events: Vec<Event>,
}

impl Inbox {
    /// Read at most 100 receipts without creating tables.
    pub fn read(conn: &rusqlite::Connection) -> rusqlite::Result<Self> {
        let events = store::recent(conn)?
            .into_iter()
            .map(|(id, body)| {
                let event: Event =
                    serde_json::from_str(&body).map_err(|_| rusqlite::Error::InvalidQuery)?;
                let valid = match (&event.summary, event.kind) {
                    (Some(day), Kind::Daily) => {
                        id == format!("day/{}", day.date)
                            && day
                                .rewards
                                .keys()
                                .all(|unit| crate::overview::known_unit(unit).is_some())
                    }
                    (None, Kind::Daily) | (Some(_), _) => false,
                    _ => uuid::Uuid::parse_str(&id).is_ok(),
                };
                if event.id != id || !valid {
                    return Err(rusqlite::Error::InvalidQuery);
                }
                Ok(event)
            })
            .collect::<rusqlite::Result<_>>()?;
        Ok(Self {
            settings: Settings::read(conn)?,
            events,
        })
    }
}

impl Event {
    /// Claim this receipt under the validated writer lock before notifying.
    pub fn record(mut self, db: &DbAccess) -> Result<Option<Request>, Error> {
        if uuid::Uuid::parse_str(&self.id).is_err() {
            return Err(Error::Incompatible);
        }
        with_writer(db, |tx| {
            if store::load(tx, &self.id)?.is_some() {
                return Ok(None);
            }
            self.attach_alerts(tx)?;
            let settings = Settings::read(tx).unwrap_or_default();
            let body = serde_json::to_string(&self).map_err(|_| Error::Incompatible)?;
            store::put(tx, &self.id, &body)?;
            Ok(self.message(settings).map(|message| Request {
                id: self.id,
                message,
            }))
        })
    }

    fn message(&self, prefs: Settings) -> Option<Message> {
        if !prefs.system {
            return None;
        }
        if self
            .items
            .iter()
            .any(|item| item.result == ResultKind::Failed || item.balance_failed)
        {
            return Some(Message::Failed);
        }
        if prefs.failures_only {
            return None;
        }
        if prefs.exceptions && self.items.iter().any(|item| item.low_since.is_some()) {
            return Some(Message::Low);
        }
        if self
            .items
            .iter()
            .any(|item| item.result == ResultKind::Unconfirmed)
        {
            let newly_pending = self
                .items
                .iter()
                .any(|item| item.result == ResultKind::Unconfirmed && !item.rechecked);
            return (prefs.exceptions && newly_pending).then_some(Message::Unconfirmed);
        }
        (self.kind != Kind::Periodic
            && self
                .items
                .iter()
                .any(|item| matches!(item.result, ResultKind::Completed | ResultKind::Updated)))
        .then_some(Message::Completed)
    }

    fn attach_alerts(&mut self, tx: &rusqlite::Transaction<'_>) -> Result<(), Error> {
        let accounts = repo::get_all_accounts(tx)?;
        let sites = repo::get_all_providers(tx)?;
        let balances = repo::latest_balance_states(tx)?;
        let Ok(policy) =
            super::balance_policy::Policy::read(tx, self.at, &accounts, &sites, &balances)
        else {
            return Ok(());
        };
        for account in accounts {
            let Some(since) = policy.low_since(&account.id) else {
                continue;
            };
            let Some(Some(sample)) = balances.get(&account.id) else {
                continue;
            };
            let site = sites.iter().find(|site| site.id == account.provider_id);
            let identity = AccountIdentity::capture(&account, site);
            let Some(item) = self.items.iter_mut().find(|item| item.matches(&identity)) else {
                continue;
            };
            let bytes = serde_json::to_vec(&(
                &account.id,
                account.created_at,
                &account.provider_id,
                &sample.currency,
                since,
            ))
            .map_err(|_| Error::Incompatible)?;
            let key = format!(
                "low/{}",
                ccr_core::core::guarded_write::content_version_token(&bytes)
            );
            if store::claim(tx, &key, "")? {
                item.low_since = Some(since);
            }
        }
        Ok(())
    }
}
