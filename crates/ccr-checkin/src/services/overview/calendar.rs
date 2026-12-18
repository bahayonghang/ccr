//! Single-account history uses the same local day, reward and sampling policies as the overview.
use super::{explicit_reward, repo};
use ccr_db::database::repositories::checkin_history::{AttemptStatus, RecordTarget};
use chrono::{DateTime, Datelike, Days, Duration, Months, NaiveDate, TimeZone, Utc};
use rusqlite::{Connection, Result};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default)]
pub struct DayAttempts {
    pub statuses: Vec<AttemptStatus>,
    pub reward: Option<(String, f64)>,
}

impl DayAttempts {
    pub fn completed(&self) -> bool {
        self.statuses
            .iter()
            .any(|s| matches!(s, AttemptStatus::Success | AttemptStatus::AlreadyCheckedIn))
    }
}

/// Retain each local attempt but award only the first verified success of the day.
fn attempts<T: TimeZone>(
    conn: &Connection,
    target: &RecordTarget,
    through: &DateTime<T>,
    quota: Option<&str>,
) -> Result<BTreeMap<NaiveDate, DayAttempts>> {
    let since = target.created.max(target.provider_created);
    let mut days = BTreeMap::new();
    for row in repo::attempts_for(conn, since, Some(&target.account))? {
        if row.checked_at < since || row.checked_at > *through {
            continue;
        }
        let date = row
            .checked_at
            .with_timezone(&through.timezone())
            .date_naive();
        let day = days.entry(date).or_insert_with(DayAttempts::default);
        let status = AttemptStatus::from_storage(&row.status, row.error.as_deref());
        if day.reward.is_none() && status == AttemptStatus::Success {
            day.reward = row
                .reward
                .as_deref()
                .and_then(|s| explicit_reward(s, quota));
        }
        day.statuses.push(status);
    }
    Ok(days)
}

#[derive(Clone, Debug)]
pub struct DayNumbers {
    pub source: NaiveDate,
    pub unit: String,
    pub stale: bool,
    pub remaining: f64,
    pub total: f64,
    pub used: f64,
}

#[derive(Clone, Debug)]
pub enum DayBalance {
    Missing,
    Unavailable,
    Unusable {
        source: NaiveDate,
        unit: Option<String>,
    },
    Measured(DayNumbers),
    CarriedForward(DayNumbers),
}

impl DayBalance {
    pub fn numbers(&self) -> Option<&DayNumbers> {
        match self {
            Self::Measured(n) | Self::CarriedForward(n) => Some(n),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct HistoryDay {
    pub date: NaiveDate,
    pub checked: bool,
    pub attempts: DayAttempts,
    pub balance: DayBalance,
}

pub type BalanceSample = (DateTime<Utc>, DayBalance);

#[derive(Clone, Debug)]
pub struct AccountHistory {
    /// The contiguous union of the selected month and its trailing trend window.
    pub days: Vec<HistoryDay>,
    pub month: NaiveDate,
    pub trend_from: NaiveDate,
    pub trend_to: NaiveDate,
    pub current_streak: usize,
    pub longest_streak: usize,
    pub total_checked_days: usize,
    pub samples: Vec<BalanceSample>,
}

fn measurement(
    value: Option<crate::BalanceSnapshot>,
    source: NaiveDate,
    through: DateTime<Utc>,
    quota: Option<&str>,
) -> DayBalance {
    let unit = value
        .as_ref()
        .and_then(|sample| super::verified_unit(&sample.currency, quota))
        .map(str::to_owned);
    if let (Some(b), Some(unit)) = (value.filter(super::usable), unit.as_ref()) {
        DayBalance::Measured(DayNumbers {
            source,
            unit: unit.clone(),
            stale: through - b.recorded_at > super::FRESH_FOR,
            remaining: b.remaining_quota,
            total: b.total_quota,
            used: b.used_quota,
        })
    } else {
        DayBalance::Unusable { source, unit }
    }
}

/// Read a calendar and trailing trend in the caller's transaction. A changed
/// account or site cannot inherit observations from a previous identity.
pub fn read<T: TimeZone>(
    conn: &Connection,
    target: &RecordTarget,
    month: NaiveDate,
    trend_days: u32,
    through: DateTime<T>,
) -> Result<Option<AccountHistory>> {
    if RecordTarget::read(conn, &target.account)?.as_ref() != Some(target) {
        return Ok(None);
    }
    let start = month.with_day(1).ok_or(rusqlite::Error::InvalidQuery)?;
    let until = start
        .checked_add_months(Months::new(1))
        .ok_or(rusqlite::Error::InvalidQuery)?;
    let today = through.date_naive();
    let trend_to = if start <= today && today < until {
        today
    } else {
        until.pred_opt().ok_or(rusqlite::Error::InvalidQuery)?
    };
    let trend_from = match trend_days {
        0 => start,
        1..=366 => trend_to
            .checked_sub_days(Days::new(u64::from(trend_days - 1)))
            .ok_or(rusqlite::Error::InvalidQuery)?,
        _ => return Err(rusqlite::Error::InvalidQuery),
    };

    let first = start.min(trend_from);
    use ccr_db::database::repositories::checkin_repo;
    let quota = checkin_repo::get_account_by_id(conn, &target.account)?
        .zip(checkin_repo::get_provider_by_id(conn, &target.provider)?)
        .and_then(|(account, site)| super::quota_unit(&account, &site));
    let mut attempts = attempts(conn, target, &through, quota.as_deref())?;
    // 覆盖本机时区偏移及夏令时变化，跨月时额外保留窗口前的末次采样。
    let lower = first.and_time(chrono::NaiveTime::MIN).and_utc() - Duration::days(2);
    let rows = repo::samples_for(conn, lower, Some(&target.account))?
        .remove(&target.account)
        .unwrap_or_else(|| Some(Vec::new()));
    let unavailable = rows.is_none();
    let mut last_known = None;
    let mut samples = Vec::new();
    let mut latest = BTreeMap::new();
    for row in rows.into_iter().flatten() {
        if row.at < target.created.max(target.provider_created) || row.at > through {
            continue;
        }
        let date = row.at.with_timezone(&through.timezone()).date_naive();
        if date >= until {
            continue;
        }
        let balance = measurement(row.value, date, through.to_utc(), quota.as_deref());
        if date < first {
            last_known = balance.numbers().cloned();
        } else {
            latest.insert(date, balance.clone());
            samples.push((row.at, balance));
        }
    }
    let completed = |date: &NaiveDate| attempts.get(date).is_some_and(|d| d.completed());
    let streak_end = if completed(&today) {
        Some(today)
    } else {
        today.pred_opt()
    };
    let current_streak = streak_end.map_or(0, |day| {
        let mut date = Some(day);
        let mut count = 0;
        while let Some(day) = date.filter(completed) {
            count += 1;
            date = day.pred_opt();
        }
        count
    });
    let mut total_checked_days = 0usize;
    let mut longest_streak = 0usize;
    let mut running_streak = 0usize;
    let mut prev_completed: Option<NaiveDate> = None;
    for (&date, day) in &attempts {
        if !day.completed() {
            continue;
        }
        total_checked_days += 1;
        if prev_completed.and_then(|d| d.succ_opt()) == Some(date) {
            running_streak += 1;
        } else {
            running_streak = 1;
        }
        longest_streak = longest_streak.max(running_streak);
        prev_completed = Some(date);
    }
    let mut days = Vec::new();
    for date in first.iter_days().take_while(|date| *date < until) {
        let balance = if unavailable {
            DayBalance::Unavailable
        } else if let Some(observation) = latest.remove(&date) {
            last_known = observation.numbers().cloned();
            observation
        } else if date <= today {
            last_known
                .clone()
                .map(DayBalance::CarriedForward)
                .unwrap_or(DayBalance::Missing)
        } else {
            DayBalance::Missing
        };
        let attempts = attempts.remove(&date).unwrap_or_default();
        days.push(HistoryDay {
            date,
            checked: attempts.completed(),
            attempts,
            balance,
        });
    }
    Ok(Some(AccountHistory {
        days,
        month: start,
        trend_from,
        trend_to,
        current_streak,
        longest_streak,
        total_checked_days,
        samples,
    }))
}
