//! Read-only, local-calendar check-in summaries over existing accounts.
pub mod calendar;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use ccr_db::database::repositories::{
    checkin_history::AttemptStatus, checkin_repo::overview as repo,
};
use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, TimeZone, Utc};

pub(crate) const FRESH_FOR: Duration = Duration::hours(24);

use crate::{
    BalanceSnapshot, CheckinAccount, CheckinProvider,
    record_manager::{AccountDay, Recovery, TodayStats, day_start},
    services::checkin_service::evaluate_skip_reason,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Completed,
    Already,
    Pending,
    Credentials,
    Permission(&'static str),
    IdentityChanged,
    DeviceKey,
    Verification,
    Temporary,
    Failed,
    Unconfirmed,
    Skipped,
    Disabled,
    SiteDisabled,
    Unsupported,
    MissingSite,
}

impl Outcome {
    fn from_attempt(status: AttemptStatus, code: Option<&str>) -> (AccountDay, Self) {
        let day = AccountDay::from_attempt(status, code);
        let outcome = match day {
            AccountDay::Completed if status == AttemptStatus::AlreadyCheckedIn => Self::Already,
            AccountDay::Completed => Self::Completed,
            AccountDay::Skipped => Self::Skipped,
            AccountDay::Credentials => Self::Credentials,
            AccountDay::Failed if code == Some("crypto_error") => Self::DeviceKey,
            AccountDay::Failed if code == Some("profile_denied") => {
                Self::Permission("profile_denied")
            }
            AccountDay::Failed if code == Some("wallet_read_denied") => {
                Self::Permission("wallet_read_denied")
            }
            AccountDay::Failed if code == Some("wallet_write_denied") => {
                Self::Permission("wallet_write_denied")
            }
            AccountDay::Verification => Self::Verification,
            AccountDay::Temporary => Self::Temporary,
            AccountDay::Failed => Self::Failed,
            AccountDay::Unknown | AccountDay::PendingConfirmation => Self::Unconfirmed,
            AccountDay::NoRecord => Self::Pending,
            AccountDay::Disabled => Self::Disabled,
            AccountDay::Unsupported => Self::Unsupported,
        };
        (day, outcome)
    }

    pub fn complete(self) -> bool {
        matches!(self, Self::Completed | Self::Already)
    }
}

// 旧库的单位字段可能包含任意文本。只保留明确的货币代码或计量单位。
/// Return a recognized unit without assigning a currency to an ambiguous symbol.
pub fn known_unit(s: &str) -> Option<&str> {
    match s.trim() {
        "积分" | "points" => Some("points"),
        "美元" => Some("USD"),
        "天" => Some("days"),
        "€" => Some("EUR"),
        unit @ ("credits" | "tokens" | "days" | "$" | "¥" | "£") => Some(unit),
        unit @ ("USD" | "CNY" | "EUR" | "GBP" | "JPY" | "HKD" | "TWD" | "CAD" | "AUD" | "SGD"
        | "KRW" | "INR" | "CHF" | "BRL" | "USDT" | "USDC") => Some(unit),
        _ => None,
    }
}

pub(crate) fn quota_unit(account: &CheckinAccount, site: &CheckinProvider) -> Option<String> {
    (crate::access::uses_token(account) && crate::access::supported(site))
        .then(|| crate::access::quota_unit(site))
}

// 旧库和普通站点响应可能写入任意单位，只有绑定站点与账户类型都相符才确认原始额度。
pub(crate) fn verified_unit<'a>(unit: &'a str, quota: Option<&str>) -> Option<&'a str> {
    known_unit(unit).or_else(|| (quota == Some(unit.trim())).then_some(unit.trim()))
}

/// Read a unit from a snapshot already verified by the overview projection.
pub fn projected_unit(s: &str) -> Option<&str> {
    known_unit(s).or_else(|| {
        let origin = s.strip_prefix("quota · ")?;
        let url = reqwest::Url::parse(origin).ok()?;
        (url.origin().ascii_serialization() == origin
            && crate::protocol::normalized_address(origin).is_some()
            && crate::services::checkin_service::redact_provider_feedback(origin) == origin)
            .then_some(s)
    })
}

// 只接受带明确单位的整段数值。余额差推断、说明文本及裸数字都没有足够证据。
fn explicit_reward(value: &str, quota: Option<&str>) -> Option<(String, f64)> {
    let value = value.trim();
    let value = value.strip_prefix('+').unwrap_or(value);
    let (unit, number) = if let Some(amount) = value.strip_prefix('$') {
        ("$", amount)
    } else if let Some(amount) = value.strip_prefix('€') {
        ("EUR", amount)
    } else {
        let (amount, unit) = value.split_at(value.find(|c: char| !c.is_ascii_digit() && c != '.')?);
        (verified_unit(unit, quota)?, amount)
    };
    if !number.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let amount: f64 = number.parse().ok()?;
    amount.is_finite().then(|| (unit.to_owned(), amount))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Attempt {
    pub account: String,
    pub at: NaiveDateTime,
    pub outcome: Outcome,
    pub reward: Option<(String, f64)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    pub provider: Option<String>,
    pub account: Option<String>,
    pub unit: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Day {
    pub completed: usize,
    pub rewards: BTreeMap<String, f64>,
    pub trend: BTreeMap<String, BalanceGroup>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BalanceGroup {
    pub accounts: usize,
    pub remaining: f64,
    pub total: f64,
    pub used: f64,
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SavedBalances {
    pub groups: BTreeMap<String, BalanceGroup>,
    pub missing: usize,
    pub unusable: usize,
    pub unknown_unit: usize,
    pub stale: usize,
}

pub(crate) fn usable(b: &BalanceSnapshot) -> bool {
    [b.remaining_quota, b.total_quota, b.used_quota]
        .into_iter()
        .all(f64::is_finite)
}

fn include(groups: &mut BTreeMap<String, BalanceGroup>, b: &BalanceSnapshot, unit: &str) {
    let group = groups.entry(unit.to_owned()).or_insert(BalanceGroup {
        accounts: 0,
        remaining: 0.,
        total: 0.,
        used: 0.,
        from: b.recorded_at,
        to: b.recorded_at,
    });
    group.accounts += 1;
    group.remaining += b.remaining_quota;
    group.total += b.total_quota;
    group.used += b.used_quota;
    group.from = group.from.min(b.recorded_at);
    group.to = group.to.max(b.recorded_at);
}

impl SavedBalances {
    /// The accounts list also exposes dated historical values, without a freshness cutoff.
    pub fn add(
        &mut self,
        sample: Option<&BalanceSnapshot>,
        cutoff: Option<DateTime<Utc>>,
        unit: Option<&str>,
    ) {
        match sample {
            None => self.missing += 1,
            Some(b) if !usable(b) => self.unusable += 1,
            Some(b) => match projected_unit(&b.currency) {
                None => self.unknown_unit += 1,
                Some(currency) if unit.is_some_and(|u| u != currency) => (),
                Some(_) if cutoff.is_some_and(|t| b.recorded_at < t) => self.stale += 1,
                Some(currency) => include(&mut self.groups, b, currency),
            },
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub today: NaiveDate,
    pub history_available: bool,
    pub targets: usize,
    pub completed: usize,
    pub pending_confirmation: usize,
    pub failed: usize,
    pub skipped: usize,
    pub excluded: usize,
    pub attention: Vec<(String, Outcome)>,
    pub exclusions: Vec<(String, Outcome)>,
    pub recent: Vec<Attempt>,
    pub days: BTreeMap<NaiveDate, Day>,
    pub balances: SavedBalances,
}

impl Report {
    /// Earliest selectable date across this month and the rolling trend window.
    pub fn calendar_start(&self) -> NaiveDate {
        calendar_start(self.today)
    }

    /// First day of the rolling 30-day balance chart.
    pub fn trend_start(&self) -> NaiveDate {
        self.today - Duration::days(29)
    }

    /// Sum each account's verified daily award once, including today.
    pub fn rewards(&self, days: i64) -> BTreeMap<String, f64> {
        let mut rewards = BTreeMap::new();
        for (date, day) in &self.days {
            if (self.today - *date).num_days() < days {
                for (unit, value) in &day.rewards {
                    *rewards.entry(unit.clone()).or_default() += value;
                }
            }
        }
        rewards
    }
}

fn calendar_start(today: NaiveDate) -> NaiveDate {
    today - Duration::days(i64::from(today.day0()).max(29))
}

#[derive(Clone, Debug, PartialEq)]
struct CurrentAttempt {
    day: AccountDay,
    outcome: Outcome,
    recovery: Option<Recovery>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Overview {
    today: NaiveDate,
    current: Option<HashMap<String, CurrentAttempt>>,
    accounts: BTreeMap<String, (String, Option<Outcome>)>,
    attempts: Option<Vec<Attempt>>,
    samples: HashMap<String, BTreeMap<NaiveDate, Option<BalanceSnapshot>>>,
    invalid: HashSet<String>,
    pub units: BTreeSet<String>,
    through: DateTime<Utc>,
}

impl Overview {
    /// Use this cutoff for any account history opened from this snapshot.
    pub fn through(&self) -> DateTime<Utc> {
        self.through
    }

    /// Return the freshness of the last usable observation at the overview cutoff.
    pub fn balance_is_stale(&self, account: &str) -> bool {
        self.samples
            .get(account)
            .and_then(|days| days.values().next_back())
            .and_then(Option::as_ref)
            .is_some_and(|b| usable(b) && self.through - b.recorded_at > FRESH_FOR)
    }

    /// Use one transaction and clock for accounts, history and balance samples.
    pub fn read<T: TimeZone>(
        conn: &rusqlite::Connection,
        now: DateTime<T>,
        accounts: &[CheckinAccount],
        providers: &[CheckinProvider],
    ) -> rusqlite::Result<Self> {
        let sites: HashMap<_, _> = providers.iter().map(|p| (&p.id, p)).collect();
        let mut created = HashMap::new();
        let mut quotas = HashMap::new();
        let accounts = accounts
            .iter()
            .map(|a| {
                let since = sites
                    .get(&a.provider_id)
                    .map_or(a.created_at, |p| p.created_at.max(a.created_at));
                created.insert(a.id.as_str(), (since, a));
                if let Some(site) = sites.get(&a.provider_id)
                    && let Some(unit) = quota_unit(a, site)
                {
                    quotas.insert(a.id.as_str(), unit);
                }
                let excluded = match sites.get(&a.provider_id) {
                    None => Some(Outcome::MissingSite),
                    Some(p) => evaluate_skip_reason(a, p).map(|(code, _)| match code.as_str() {
                        "account_disabled" => Outcome::Disabled,
                        "provider_disabled" => Outcome::SiteDisabled,
                        _ => Outcome::Unsupported,
                    }),
                };
                (a.id.clone(), (a.provider_id.clone(), excluded))
            })
            .collect();
        let today = now.date_naive();
        let first = calendar_start(today);
        let through = now.with_timezone(&Utc);
        // 总览和账户表共用业务日内的同一行。流水仍按实际时间显示每次尝试。
        let start = day_start(&now, None).ok();
        let mut current = HashMap::new();
        let mut priorities = HashMap::new();
        // 多取一天覆盖时区和夏令时偏移，最终以本机日界线精确筛选。
        let since = through - Duration::days(32);
        let attempts: Option<Vec<_>> = repo::attempts(conn, since).ok().map(|rows| {
            rows.into_iter()
                .filter_map(|r| {
                    let at = r.checked_at.with_timezone(&now.timezone()).naive_local();
                    let &(created_at, account) = created.get(r.account.as_str())?;
                    if r.checked_at > through || at.date() < first || r.checked_at < created_at {
                        return None;
                    }
                    let code = r.error.as_deref();
                    let status = AttemptStatus::from_storage(&r.status, code);
                    let (day, outcome) = Outcome::from_attempt(status, code);
                    // 已按完整时间和 ID 升序排列，同等优先级保留末次结果。
                    if start.is_some_and(|start| r.checked_at >= start) {
                        let priority = priorities.entry(r.account.clone()).or_insert(0);
                        if status.day_priority() >= *priority {
                            *priority = status.day_priority();
                            let recovery = Recovery::capture(&r.account, &r.id, r.checked_at, day);
                            let outcome =
                                if matches!(outcome, Outcome::Credentials | Outcome::Permission(_))
                                    && !crate::account_manager::AccountIdentity::capture(
                                        account,
                                        sites.get(&account.provider_id).copied(),
                                    )
                                    .matches_historical_attempt(&r.id, r.checked_at)
                                {
                                    Outcome::IdentityChanged
                                } else {
                                    outcome
                                };
                            current.insert(
                                r.account.clone(),
                                CurrentAttempt {
                                    day,
                                    outcome,
                                    recovery,
                                },
                            );
                        }
                    }
                    let reward = r
                        .reward
                        .as_deref()
                        .filter(|_| outcome == Outcome::Completed)
                        .and_then(|s| {
                            explicit_reward(s, quotas.get(r.account.as_str()).map(String::as_str))
                        });
                    Some(Attempt {
                        account: r.account,
                        at,
                        outcome,
                        reward,
                    })
                })
                .collect()
        });
        let mut units: BTreeSet<_> = attempts
            .iter()
            .flatten()
            .filter_map(|r| r.reward.as_ref().map(|(unit, _)| unit.clone()))
            .collect();
        let mut samples = HashMap::new();
        let mut invalid = HashSet::new();
        for (id, rows) in repo::samples(conn, since)? {
            let Some((start, _)) = created.get(id.as_str()) else {
                continue;
            };
            let Some(rows) = rows else {
                invalid.insert(id);
                continue;
            };
            let quota = quotas.get(id.as_str()).map(String::as_str);
            let account = samples.entry(id).or_insert_with(BTreeMap::new);
            for row in rows {
                if row.at > through || row.at < *start {
                    continue;
                }
                let date = row.at.with_timezone(&now.timezone()).date_naive();
                // 行已按时间和 ID 排序。末次金额损坏只影响该日，不能回退到更早的值。
                account.insert(
                    date,
                    row.value.map(|mut sample| {
                        sample.currency = verified_unit(&sample.currency, quota)
                            .unwrap_or_default()
                            .to_owned();
                        sample
                    }),
                );
            }
        }
        for row in samples.values().flat_map(|days| days.values()).flatten() {
            if !row.currency.is_empty() && usable(row) {
                units.insert(row.currency.clone());
            }
        }
        Ok(Self {
            today,
            current: attempts.as_ref().and(start).map(|_| current),
            accounts,
            attempts,
            samples,
            invalid,
            units,
            through,
        })
    }

    /// Return the same business-day status used by the filtered overview.
    pub fn account_day(&self, id: &str) -> AccountDay {
        self.current.as_ref().map_or(AccountDay::Unknown, |rows| {
            rows.get(id).map_or(AccountDay::NoRecord, |state| state.day)
        })
    }

    /// Return the prevailing actionable attempt for an eligible account only.
    pub fn recovery(&self, id: &str) -> Option<&Recovery> {
        if self.accounts.get(id)?.1.is_some() {
            return None;
        }
        self.current.as_ref()?.get(id)?.recovery.as_ref()
    }

    /// Use the same identity, clock and ordering for the account list as for the overview.
    /// Missing keys mean no observation. A present key without a value means unusable.
    pub fn latest_balance_states(&self) -> HashMap<String, Option<BalanceSnapshot>> {
        self.samples
            .iter()
            .filter_map(|(id, days)| Some((id.clone(), days.values().next_back()?.clone())))
            .chain(self.invalid.iter().map(|id| (id.clone(), None)))
            .collect()
    }

    /// Site and account scope apply to the view. A unit restricts amounts only.
    pub fn report(&self, filter: &Filter) -> Report {
        let mut report = Report {
            today: self.today,
            history_available: self.attempts.is_some() && self.current.is_some(),
            ..Default::default()
        };
        let accounts: BTreeMap<_, _> = self
            .accounts
            .iter()
            .filter(|(id, (site, _))| {
                filter.account.as_ref().is_none_or(|a| a == *id)
                    && filter.provider.as_ref().is_none_or(|p| p == site)
            })
            .collect();
        let stats = TodayStats::from_days(
            accounts
                .iter()
                .filter(|(_, (_, excluded))| excluded.is_none())
                .map(|(id, _)| self.account_day(id)),
        );
        report.pending_confirmation = stats.pending_confirmation;
        report.failed = stats.failed;
        report.skipped = stats.skipped;
        let mut completed = HashSet::new();
        let mut awarded = HashSet::new();
        for attempt in self.attempts.iter().flatten().filter(|r| {
            accounts
                .get(&r.account)
                .is_some_and(|(_, excluded)| excluded.is_none())
        }) {
            let date = attempt.at.date();
            let key = (date, &attempt.account);
            let day = report.days.entry(date).or_default();
            if attempt.outcome.complete() && completed.insert(key) {
                day.completed += 1;
            }
            if let Some((unit, value)) = &attempt.reward
                && awarded.insert(key)
                && filter.unit.as_ref().is_none_or(|u| unit == u)
            {
                *day.rewards.entry(unit.clone()).or_default() += value;
            }
        }
        for (id, (_, exclusion)) in &accounts {
            let days = self.samples.get(*id);
            let latest = days.and_then(|days| days.values().next_back());
            if self.invalid.contains(*id) || matches!(latest, Some(None)) {
                report.balances.unusable += 1;
            } else {
                report.balances.add(
                    latest.and_then(Option::as_ref),
                    Some(self.through - FRESH_FOR),
                    filter.unit.as_deref(),
                );
            }
            for (day, sample) in days.into_iter().flatten() {
                if let Some(b) = sample
                    && *day >= report.calendar_start()
                    && usable(b)
                    && !b.currency.is_empty()
                    && filter.unit.as_ref().is_none_or(|unit| *unit == b.currency)
                {
                    include(
                        &mut report.days.entry(*day).or_default().trend,
                        b,
                        &b.currency,
                    );
                }
            }
            if let Some(reason) = exclusion {
                report.exclusions.push(((*id).clone(), *reason));
            } else if self.account_day(id) == AccountDay::Completed && report.history_available {
                report.completed += 1;
            } else if report.history_available {
                let status = self
                    .current
                    .as_ref()
                    .and_then(|rows| rows.get(*id))
                    .map_or(Outcome::Pending, |state| state.outcome);
                report.attention.push(((*id).clone(), status));
            }
        }
        report.excluded = report.exclusions.len();
        report.targets = accounts.len() - report.excluded;
        report.recent = self
            .attempts
            .iter()
            .flatten()
            .rev()
            .filter(|r| {
                accounts.contains_key(&r.account) && (self.today - r.at.date()).num_days() < 30
            })
            .take(8)
            .cloned()
            .collect();
        report
    }
}
