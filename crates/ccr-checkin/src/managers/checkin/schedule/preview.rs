//! Reproducible wall-clock planning. No timers, writes, credential access or HTTP.
use super::*;
use crate::record_manager::{AccountDay, day_start};
use ccr_db::database::repositories::checkin_history::AttemptStatus;
use chrono::{DateTime, Duration, Local, NaiveTime, Offset, TimeZone, Utc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    Due,
    RunNow,
}

/// One scheduled dispatch, bound to its policy, business day, user and retry evidence.
#[derive(Clone, PartialEq, Eq)]
pub struct Permit {
    id: String,
    revision: String,
    identity: crate::account_manager::AccountIdentity,
    day: Day,
    not_before: DateTime<Utc>,
    expires: Option<DateTime<Utc>>,
    refresh_balance: bool,
}

impl Permit {
    /// Manual advancement and automatic dispatch share one attempt budget.
    fn same_attempt(&self, other: &Self) -> bool {
        self.id == other.id
            && self.identity == other.identity
            && self.revision == other.revision
            && self.day == other.day
    }

    pub fn refresh_balance(&self) -> bool {
        self.refresh_balance
    }

    pub(crate) fn current(
        &self,
        conn: &rusqlite::Connection,
        id: &str,
        now: DateTime<Local>,
        follow_up: bool,
    ) -> rusqlite::Result<bool> {
        if self.id != id
            || now.to_utc() < self.not_before
            || (!follow_up && self.expires.is_some_and(|end| now.to_utc() >= end))
            || day_start(&now, self.day.reset)? != self.day.start
            || repo::schedule::load(conn)?
                .is_none_or(|raw| content_version_token(raw.as_bytes()) != self.revision)
        {
            return Ok(false);
        }
        self.identity.checked(conn, id)?;
        if follow_up {
            return Ok(true);
        }
        // 已拿到账户锁，再检查其他客户端刚落库的结果。提交事务内还要复核一次。
        let mut current = Day {
            latest: AccountDay::NoRecord,
            temporary: vec![],
            ..self.day.clone()
        };
        for attempt in repo::overview::attempts_for(conn, self.day.start, Some(id))? {
            if attempt.checked_at <= now.to_utc() {
                current.observe(attempt);
            }
        }
        Ok(current == self.day)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exclusion {
    AnotherClient,
    Unrecorded,
    GlobalOff,
    AccountOff,
    Status(AccountDay),
    NoSlot,
    RetryLimit,
    RetryAfterReset,
}

/// Per-session attempts awaiting new evidence from the shared database.
#[derive(Default)]
pub struct DispatchHistory {
    attempts: HashMap<String, HeldAttempt>,
}

struct HeldAttempt {
    permit: Permit,
    conflict_at: Option<DateTime<Utc>>,
}

impl DispatchHistory {
    pub fn contains(&self, permit: &Permit) -> bool {
        self.attempts
            .get(&permit.id)
            .is_some_and(|held| held.permit.same_attempt(permit))
    }

    /// A lock held by another client may produce a new receipt after the local job finishes.
    pub fn remember(&mut self, permit: Permit, conflict_at: Option<DateTime<Utc>>) {
        self.attempts.insert(
            permit.id.clone(),
            HeldAttempt {
                permit,
                conflict_at,
            },
        );
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Day {
    start: DateTime<Utc>,
    reset: Option<NaiveTime>,
    since: DateTime<Utc>,
    blocked: Option<AccountDay>,
    latest: AccountDay,
    temporary: Vec<DateTime<Utc>>,
}

impl Day {
    fn observe(&mut self, attempt: repo::overview::Attempt) {
        if attempt.checked_at < self.since {
            return;
        }
        let error = attempt.error.as_deref();
        let status = AttemptStatus::from_storage(&attempt.status, error);
        // 未提交请求的停用和协议跳过由当前可用性判定，不能遮住此前的实际尝试。
        if status == AttemptStatus::Skipped
            && matches!(
                AccountDay::classify(crate::CheckinStatus::Skipped, error),
                AccountDay::Disabled | AccountDay::Unsupported
            )
        {
            return;
        }
        let day = AccountDay::from_attempt(status, error);
        if day == AccountDay::Temporary {
            self.temporary.push(attempt.checked_at);
        }
        // 成功和待确认具有优先级。临时失败不得覆盖之前的人工处理要求。
        match (self.latest, day) {
            (_, AccountDay::Completed) => self.latest = day,
            (AccountDay::Completed | AccountDay::PendingConfirmation, _) => (),
            (AccountDay::NoRecord | AccountDay::Temporary, _) => self.latest = day,
            (_, AccountDay::Temporary | AccountDay::Skipped) => (),
            _ => self.latest = day,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduledAttempt {
    pub account: String,
    pub at: DateTime<Utc>,
    pub result: AccountDay,
    pub already: bool,
    pub reason: Option<&'static str>,
}

/// Preferences and day evidence from the same local snapshot.
#[derive(Clone, Debug)]
pub struct Preview<T: TimeZone = Local> {
    pub book: Book,
    pub now: DateTime<T>,
    pub recent: Vec<ScheduledAttempt>,
    days: BTreeMap<String, Day>,
    held: BTreeMap<String, Exclusion>,
    pub recheck_at: Option<DateTime<Utc>>,
}

impl<T: TimeZone> PartialEq for Preview<T> {
    fn eq(&self, other: &Self) -> bool {
        self.book == other.book
            && self.now == other.now
            && self.now.offset().fix() == other.now.offset().fix()
            && self.days == other.days
            && self.held == other.held
            && self.recheck_at == other.recheck_at
            && self.recent == other.recent
    }
}

impl<T: TimeZone> Preview<T> {
    /// A first-use preview before a local database exists.
    pub fn empty(now: DateTime<T>) -> Self {
        Self {
            now,
            book: Book::default(),
            days: BTreeMap::new(),
            held: BTreeMap::new(),
            recheck_at: None,
            recent: Vec::new(),
        }
    }

    /// Pass only verified site-specific reset rules. Otherwise use local midnight.
    pub fn read(
        conn: &rusqlite::Connection,
        now: DateTime<T>,
        accounts: &[CheckinAccount],
        providers: &[CheckinProvider],
        reset_utc: impl Fn(&str) -> Option<NaiveTime>,
    ) -> rusqlite::Result<Self> {
        let book = Book::read(conn, accounts, providers)?;
        let sites: HashMap<_, _> = providers.iter().map(|p| (&p.id, p)).collect();
        let mut days = BTreeMap::new();
        for a in accounts {
            let reset = reset_utc(&a.provider_id);
            let start = day_start(&now, reset)?;
            let site = sites.get(&a.provider_id).copied();
            let blocked = match site {
                None => Some(AccountDay::Unsupported),
                Some(site) => crate::services::checkin_service::evaluate_skip_reason(a, site).map(
                    |(code, _)| AccountDay::classify(crate::CheckinStatus::Skipped, Some(&code)),
                ),
            };
            let since = start
                .max(a.created_at)
                .max(site.map_or(start, |p| p.created_at));
            days.insert(
                a.id.clone(),
                Day {
                    reset,
                    start,
                    since,
                    blocked,
                    latest: AccountDay::NoRecord,
                    temporary: vec![],
                },
            );
        }
        if let Some(start) = days.values().map(|d| d.start).min() {
            for attempt in repo::overview::attempts(conn, start)? {
                if attempt.checked_at <= now.to_utc()
                    && let Some(day) = days.get_mut(&attempt.account)
                {
                    day.observe(attempt);
                }
            }
        }
        let recent = repo::schedule::recent(conn, now.to_utc())?
            .into_iter()
            .map(|row| {
                let status = AttemptStatus::from_storage(&row.status, row.error.as_deref());
                ScheduledAttempt {
                    account: row.account,
                    at: row.checked_at,
                    result: AccountDay::from_attempt(status, row.error.as_deref()),
                    already: status == AttemptStatus::AlreadyCheckedIn,
                    // 流水可来自旧客户端，仅展示已知分类，禁止原样透传任意错误字符串。
                    reason: [
                        repo::schedule::REFRESH_FAILED,
                        "temporary",
                        "api_error",
                        "cookie_expired",
                        "cf_blocked",
                        "waf_blocked",
                        "result_unknown",
                        "provider_error",
                        "account_error",
                        "crypto_error",
                        "network_error",
                        "provider_unsupported",
                        "provider_disabled",
                        "account_disabled",
                    ]
                    .into_iter()
                    .find(|code| row.error.as_deref() == Some(*code)),
                }
            })
            .collect();
        Ok(Self {
            book,
            now,
            days,
            recent,
            held: BTreeMap::new(),
            recheck_at: None,
        })
    }

    /// Drop holds when the policy, identity, business day or recorded attempt changes.
    pub fn apply_history(&mut self, dispatched: &mut DispatchHistory) {
        dispatched.attempts.retain(|id, held| {
            let permit = &held.permit;
            self.days.get(id) == Some(&permit.day)
                && self.book.revision.as_ref() == Some(&permit.revision)
                && self
                    .book
                    .targets
                    .get(id)
                    .is_some_and(|t| t.version.identity == permit.identity)
        });
        self.held.clear();
        self.recheck_at = None;
        for (id, attempt) in &dispatched.attempts {
            let reason = if let Some(at) = attempt.conflict_at {
                // 从首次冲突计算固定的三次只读复查。重读界面不延长窗口，也不重发原预查。
                if let Some(next) = [5, 30, 90]
                    .into_iter()
                    .map(|s| at + Duration::seconds(s))
                    .find(|t| *t > self.now.to_utc())
                {
                    self.recheck_at = Some(self.recheck_at.map_or(next, |old| old.min(next)));
                }
                Exclusion::AnotherClient
            } else {
                Exclusion::Unrecorded
            };
            self.held.insert(id.clone(), reason);
        }
    }

    pub fn unrecorded_count(&self) -> usize {
        self.held
            .values()
            .filter(|r| **r == Exclusion::Unrecorded)
            .count()
    }

    pub fn edited(&self, edit: &Edit) -> Result<Self, AccountError> {
        let mut next = self.clone();
        next.book = self.book.edited(edit)?;
        if next.book.stored != self.book.stored {
            next.held.clear();
            next.recheck_at = None;
        }
        Ok(next)
    }

    /// Run now may advance the first check-in only. It never bypasses a retry delay.
    pub fn permit(&self, id: &str, trigger: Trigger) -> Option<Permit> {
        let day = self.days.get(id)?;
        let at = self.slot(id).ok()?;
        let now = self.now.to_utc();
        let immediate = trigger == Trigger::RunNow && day.temporary.is_empty();
        let not_before = if immediate { now } else { at };
        if self.book.draft || not_before > now {
            return None;
        }
        let policy = match self.book.rule(id) {
            Rule::Off => return None,
            Rule::Custom(p) => p,
            Rule::Inherit => self.book.global().policy.clone(),
        };
        Some(Permit {
            id: id.to_owned(),
            revision: self.book.revision.clone()?,
            identity: self.book.targets.get(id)?.version.identity.clone(),
            day: day.clone(),
            not_before,
            expires: (!immediate && !policy.catch_up).then(|| at + Duration::minutes(1)),
            refresh_balance: policy.refresh_balance,
        })
    }

    /// Keep an overdue slot intact when today's catch-up policy permits it.
    pub fn slot(&self, id: &str) -> Result<DateTime<Utc>, Exclusion> {
        let day = self.days.get(id).ok_or(Exclusion::NoSlot)?;
        if let Some(why) = self.held.get(id) {
            return Err(*why);
        }
        if let Some(blocked) = day.blocked {
            return Err(Exclusion::Status(blocked));
        }
        if !matches!(day.latest, AccountDay::NoRecord | AccountDay::Temporary) {
            return Err(Exclusion::Status(day.latest));
        }
        if !self.book.global().enabled {
            return Err(Exclusion::GlobalOff);
        }
        let policy = match self.book.rule(id) {
            Rule::Off => return Err(Exclusion::AccountOff),
            Rule::Inherit => self.book.global().policy.clone(),
            Rule::Custom(p) => p,
        };
        let key = &self.book.targets.get(id).ok_or(Exclusion::NoSlot)?.key;
        let zone = self.now.timezone();
        // 调度精度为分钟，定时器在到期后的同一分钟唤醒也属于按时执行。
        let eligible = |at| {
            self.now.to_utc().signed_duration_since(at) < Duration::minutes(1) || policy.catch_up
        };
        if let Some(last) = day.temporary.last() {
            let delay = policy
                .retry_minutes
                .get(day.temporary.len() - 1)
                .ok_or(Exclusion::RetryLimit)?;
            let at = last
                .checked_add_signed(Duration::minutes((*delay).into()))
                .ok_or(Exclusion::NoSlot)?;
            if day_start(&at.with_timezone(&zone), day.reset).ok() != Some(day.start) {
                return Err(Exclusion::RetryAfterReset);
            }
            if eligible(at) {
                return Ok(at);
            }
        }
        let mut start = day.start;
        for _ in 0..2 {
            let local = start.with_timezone(&zone);
            let next = if day.reset.is_some() {
                start.checked_add_signed(Duration::days(1))
            } else {
                local
                    .date_naive()
                    .succ_opt()
                    .and_then(|date| {
                        zone.from_local_datetime(&date.and_time(NaiveTime::MIN))
                            .earliest()
                    })
                    .map(|d| d.to_utc())
            }
            .ok_or(Exclusion::NoSlot)?;
            // 当天已发生临时失败时，错过的重试不能换成一次新的初始签到。
            if (start != day.start || day.temporary.is_empty())
                && let Some(at) = self.draw(key, &policy, start, next)
                && eligible(at)
            {
                return Ok(at);
            }
            start = next;
        }
        Err(Exclusion::NoSlot)
    }

    fn draw(
        &self,
        key: &str,
        policy: &Policy,
        start: DateTime<Utc>,
        next: DateTime<Utc>,
    ) -> Option<DateTime<Utc>> {
        let local = start.with_timezone(&self.now.timezone());
        // 以账户、业务日和生效策略做确定性伪随机抽样。避免重读或重启导致二次抽签。
        let seed = serde_json::to_vec(&(
            "ccr-schedule-v1",
            key,
            start,
            local.offset().fix().local_minus_utc(),
            policy,
        ))
        .ok()?;
        let token = content_version_token(&seed);
        let width = u32::from(policy.end - policy.start);
        let pick = u32::from_str_radix(&token[..8], 16).ok()? % width;
        // 站点重置可能把本机窗口切为两段。跳过夏令时不存在的分钟，回拨时取最早有效时刻。
        let midnight = local.date_naive().and_time(NaiveTime::MIN);
        for offset in 0..width {
            let minute = u32::from(policy.start) + (pick + offset) % width;
            for date in [midnight, midnight.checked_add_signed(Duration::days(1))?] {
                let wall = date.checked_add_signed(Duration::minutes(minute.into()))?;
                let resolved = self.now.timezone().from_local_datetime(&wall);
                for at in [resolved.clone().earliest(), resolved.latest()]
                    .into_iter()
                    .flatten()
                {
                    if (start..next).contains(&at.to_utc()) {
                        return Some(at.to_utc());
                    }
                }
            }
        }
        None
    }
}
