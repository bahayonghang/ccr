//! Shared admission rules for manual, post-check-in and periodic balance sampling.
use super::{account_manager::AccountIdentity, with_writer};
use crate::{
    BalanceSnapshot, CheckinAccount, CheckinProvider,
    overview::{FRESH_FOR, known_unit, usable},
};
use ccr_db::database::{
    DbAccess,
    checkin_compat::CompatibilityError as Error,
    repositories::checkin_repo::{self, balance_policy as store},
};
use chrono::{DateTime, Duration, Utc};
use std::collections::{BTreeMap, HashMap};
mod schedule;
pub use schedule::{Plan, ScheduleEdit};

/// Only a successful refresh in the preceding half-open window suppresses a request.
pub fn recent(saved: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
    saved.is_some_and(|at| (Duration::zero()..Duration::seconds(30)).contains(&(now - at)))
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Policy {
    limits: BTreeMap<String, BTreeMap<String, f64>>,
    low: HashMap<String, DateTime<Utc>>,
}

pub struct ThresholdEdit {
    account: String,
    identity: AccountIdentity,
    unit: String,
    prior: Option<f64>,
    amount: Option<f64>,
}

// 阈值归属不随启停或改名变化。发送请求和确认编辑仍须校验完整的 AccountIdentity。
fn threshold_owner(account: &CheckinAccount, site: &CheckinProvider) -> Option<String> {
    let bytes = serde_json::to_vec(&(
        "balance-limit-v1",
        &account.id,
        account.created_at,
        &account.cookies_json_encrypted,
        &account.api_user,
        &site.id,
        site.created_at,
        &site.builtin_id,
        &site.base_url,
        &site.balance_path,
        &site.auth_header,
        &site.auth_prefix,
    ))
    .ok()?;
    Some(ccr_core::core::guarded_write::content_version_token(&bytes))
}

impl Policy {
    /// Project only alerts attached to this identity and its latest valid sample.
    pub fn read(
        conn: &rusqlite::Connection,
        now: DateTime<Utc>,
        accounts: &[CheckinAccount],
        sites: &[CheckinProvider],
        balances: &HashMap<String, Option<BalanceSnapshot>>,
    ) -> rusqlite::Result<Self> {
        let mut result = Self::default();
        let accounts: HashMap<_, _> = accounts.iter().map(|a| (&a.id, a)).collect();
        let sites: HashMap<_, _> = sites.iter().map(|p| (&p.id, p)).collect();
        for limit in store::limits(conn, None)? {
            let Some(account) = accounts.get(&limit.account) else {
                continue;
            };
            let Some(site) = sites.get(&account.provider_id) else {
                continue;
            };
            if !valid(&limit.unit, limit.amount)
                || threshold_owner(account, site).as_ref() != Some(&limit.identity)
            {
                continue;
            }
            result
                .limits
                .entry(limit.account.clone())
                .or_default()
                .insert(limit.unit.clone(), limit.amount);
            if let Some(Some(sample)) = balances.get(&limit.account)
                && limit.sample.as_ref() == Some(&sample.id)
                && known_unit(&sample.currency) == Some(limit.unit.as_str())
                && usable(sample)
                && sample.remaining_quota < limit.amount
                && (Duration::zero()..=FRESH_FOR).contains(&(now - sample.recorded_at))
                && let Some(since) = limit.since.and_then(|v| v.parse::<DateTime<Utc>>().ok())
                && since <= sample.recorded_at
            {
                result.low.insert(limit.account, since);
            }
        }
        Ok(result)
    }

    pub fn low_since(&self, id: &str) -> Option<DateTime<Utc>> {
        self.low.get(id).copied()
    }

    pub fn limits(&self, id: &str) -> impl Iterator<Item = (&String, &f64)> {
        self.limits.get(id).into_iter().flatten()
    }

    /// A new threshold arms on the next successful sample, never on a read.
    pub fn threshold(
        &self,
        id: &str,
        identity: &AccountIdentity,
        unit: &str,
        amount: Option<f64>,
    ) -> Option<ThresholdEdit> {
        let prior = self
            .limits
            .get(id)
            .and_then(|limits| limits.get(unit))
            .copied();
        if !valid(unit, amount.or(prior)?) {
            return None;
        }
        Some(ThresholdEdit {
            account: id.to_owned(),
            identity: identity.clone(),
            unit: unit.to_owned(),
            prior,
            amount,
        })
    }
}

fn valid(unit: &str, amount: f64) -> bool {
    known_unit(unit) == Some(unit) && amount.is_finite() && amount > 0.
}

impl ThresholdEdit {
    /// Compare the reviewed account and unit after acquiring the write lock.
    pub fn save(self, db: &DbAccess) -> Result<(), Error> {
        with_writer(db, |tx| {
            let account = self
                .identity
                .checked(tx, &self.account)
                .map_err(|e| match e {
                    rusqlite::Error::QueryReturnedNoRows => Error::Conflict,
                    other => other.into(),
                })?;
            let site = checkin_repo::get_provider_by_id(tx, &account.provider_id)?
                .ok_or(Error::Conflict)?;
            let identity = threshold_owner(&account, &site).ok_or(Error::Conflict)?;
            let prior = store::limits(tx, Some(&self.account))?
                .into_iter()
                .find(|row| row.unit == self.unit && row.identity == identity)
                .map(|r| r.amount);
            if prior != self.prior {
                return Err(Error::Conflict);
            }
            if prior == self.amount {
                return Ok(());
            }
            let row = store::Limit {
                account: self.account,
                identity,
                unit: self.unit,
                amount: self.amount.or(prior).ok_or(Error::Conflict)?,
                since: None,
                sample: None,
            };
            store::set_limit(tx, &row, self.amount.is_none())?;
            self.identity.checked(tx, &row.account)?;
            Ok(())
        })
    }
}

// 与余额写入同一事务。连续低值保持同一事件起点，达到阈值后才重新布防。
pub(super) fn observe(
    tx: &rusqlite::Transaction<'_>,
    account: &CheckinAccount,
    sample: &BalanceSnapshot,
) -> Result<Vec<store::Limit>, Error> {
    let mut limits = store::limits(tx, Some(&account.id))?;
    let Some(unit) = known_unit(&sample.currency) else {
        return Ok(limits);
    };
    let Some(limit) = limits.iter_mut().find(|l| l.unit == unit) else {
        return Ok(limits);
    };
    let site = checkin_repo::get_provider_by_id(tx, &account.provider_id)?;
    if !usable(sample)
        || !valid(unit, limit.amount)
        || site
            .as_ref()
            .and_then(|site| threshold_owner(account, site))
            .as_ref()
            != Some(&limit.identity)
    {
        return Ok(limits);
    }
    if sample.remaining_quota < limit.amount {
        limit
            .since
            .get_or_insert_with(|| sample.recorded_at.to_rfc3339());
        limit.sample = Some(sample.id.clone());
    } else {
        limit.since = None;
        limit.sample = None;
    }
    store::set_limit(tx, limit, false)?;
    Ok(limits)
}
