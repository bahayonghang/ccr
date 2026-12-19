//! One local writer per account, with a durable receipt before the provider POST.
use super::*;
use crate::record_manager::{AccountDay, Recovery, SubmissionGate, submission_gate};
use chrono::Utc;
use std::fs::{File, TryLockError};

#[derive(Clone, Default)]
pub(super) struct CheckinClock {
    now: Option<std::sync::Arc<dyn Fn() -> chrono::DateTime<Utc> + Send + Sync>>,
    // 现有站点未声明重置规则。只接受明确绑定站点的可信规则，不能从账户资料或响应中猜测。
    pub(super) reset: Option<(String, chrono::NaiveTime)>,
}

impl CheckinClock {
    pub(super) fn now(&self) -> chrono::DateTime<Local> {
        self.now
            .as_ref()
            .map_or_else(Utc::now, |clock| clock())
            .with_timezone(&Local)
    }

    pub(super) fn reset(&self, provider_id: &str) -> Option<chrono::NaiveTime> {
        self.reset
            .as_ref()
            .filter(|(id, _)| provider_id == id)
            .map(|(_, at)| *at)
    }
}

impl CheckinExecutionResult {
    /// Only failures before submission with explicit transient evidence can be retried automatically.
    pub fn retryable(&self) -> bool {
        self.status == CheckinStatus::Failed && self.error_code.as_deref() == Some("temporary")
    }
}

fn acquire(directory: &std::path::Path, id: &str) -> Result<Option<File>> {
    // 保留文件名，防止并发客户端打开两个不同文件。进程退出时操作系统释放锁。
    let token = ccr_core::core::guarded_write::content_version_token(id.as_bytes());
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join(format!("checkin-{token}.lock")))
        .map_err(|_| CheckinServiceError::Record("Cannot open check-in lock".into()))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(_) => Err(CheckinServiceError::Record("Cannot lock account".into())),
    }
}

#[derive(Clone)]
pub(super) struct ScheduleGate {
    permit: crate::schedule::Permit,
    active: std::sync::Arc<dyn Fn() -> bool + Send + Sync>,
}

impl CheckinService {
    /// Require the reviewed schedule to remain valid through preflight and submission.
    pub fn with_schedule(
        mut self,
        permit: crate::schedule::Permit,
        active: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Self {
        self.schedule = Some(ScheduleGate {
            permit,
            active: std::sync::Arc::new(active),
        });
        self
    }

    pub(super) fn authorized(&self, id: &str, follow_up: bool) -> Result<bool> {
        let Some(gate) = &self.schedule else {
            return Ok(true);
        };
        Ok(self.db.with_connection(|conn| {
            let tx = conn.unchecked_transaction()?;
            Ok(gate.permit.current(&tx, id, self.clock.now(), follow_up)? && (gate.active)())
        })?)
    }

    /// Inject a deterministic clock and an optional verified UTC reset for a pinned fixture.
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_fixture_day(
        mut self,
        now: impl Fn() -> chrono::DateTime<Utc> + Send + Sync + 'static,
        reset: Option<chrono::NaiveTime>,
    ) -> Self {
        self.clock.now = Some(std::sync::Arc::new(now));
        self.clock.reset = self
            .pinned_provider
            .as_ref()
            .and_then(|p| reset.map(|at| (p.id.clone(), at)));
        self
    }

    /// Check one account. An unresolved submission is only eligible for read-only verification.
    pub async fn checkin(&self, account_id: &str) -> Result<CheckinExecutionResult> {
        self.checkin_controlled(account_id, || true, || {}, &mut BalanceIdentity::default())
            .await
    }

    /// Check final submission permission under the writer lock, then signal a committed
    /// provisional receipt before POST. Callbacks must be fast and must not access SQLite.
    pub async fn checkin_controlled(
        &self,
        account_id: &str,
        may_submit: impl FnOnce() -> bool,
        submitted: impl FnOnce(),
        identity: &mut BalanceIdentity,
    ) -> Result<CheckinExecutionResult> {
        self.execute_account(account_id, false, None, may_submit, submitted, identity)
            .await
    }

    /// Recheck the reviewed attempt under the account lock and the final writer transaction.
    /// Uncertain receipts can only request a read-only status check.
    pub async fn recover_checkin(
        &self,
        account_id: &str,
        recovery: &Recovery,
        may_submit: impl FnOnce() -> bool,
        submitted: impl FnOnce(),
        identity: &mut BalanceIdentity,
    ) -> Result<CheckinExecutionResult> {
        self.execute_account(
            account_id,
            recovery.day() == AccountDay::PendingConfirmation,
            Some(recovery),
            may_submit,
            submitted,
            identity,
        )
        .await
    }

    /// Verify a previous attempt without ever submitting a check-in on a stale selection.
    pub async fn verify_pending(&self, account_id: &str) -> Result<CheckinExecutionResult> {
        self.execute_account(
            account_id,
            true,
            None,
            || false,
            || {},
            &mut BalanceIdentity::default(),
        )
        .await
    }

    async fn execute_account(
        &self,
        account_id: &str,
        verify_only: bool,
        recovery: Option<&Recovery>,
        may_submit: impl FnOnce() -> bool,
        on_submission: impl FnOnce(),
        balance_identity: &mut BalanceIdentity,
    ) -> Result<CheckinExecutionResult> {
        *balance_identity = BalanceIdentity::default();
        let (account, provider) = self.request_target(account_id)?;
        let accounts = AccountManager::with_db(&self.checkin_dir, self.db.clone());
        let identity = AccountIdentity::capture(&account, Some(&provider));
        let now = self.clock.now();
        let start_at = |at| {
            crate::record_manager::day_start(&at, self.clock.reset(&provider.id))
                .map_err(|_| CheckinServiceError::Record("Invalid day".into()))
        };
        let start = start_at(now)?;
        let mut receipt = |record: CheckinRecord| {
            let skipped = record.status == CheckinStatus::Skipped;
            balance_identity.recovery = Recovery::capture(
                &account.id,
                &record.id,
                record.checked_in_at,
                AccountDay::classify(record.status, record.error_code.as_deref()),
            );
            CheckinExecutionResult {
                account_id: account.id.clone(),
                account_name: redact_provider_feedback(&account.name),
                provider_name: redact_provider_feedback(&provider.name),
                status: record.status,
                message: record.message,
                error_code: if skipped {
                    None
                } else {
                    record.error_code.clone()
                },
                skip_reason: if skipped { record.error_code } else { None },
                reward: record.reward,
                balance: record.balance_after,
            }
        };
        let save = |record: &mut CheckinRecord, resolving| {
            accounts
                .save_attempt(&identity, record, start, resolving)
                .map_err(|_| {
                    CheckinServiceError::Record("Check-in state changed or unavailable".into())
                })
        };

        if let Some((code, message)) = evaluate_skip_reason(&account, &provider) {
            let mut skipped = CheckinRecord::skipped(account.id.clone(), Some(message), code);
            skipped.checked_in_at = now.to_utc();
            if !verify_only && recovery.is_none() {
                save(&mut skipped, false)?;
            }
            return Ok(receipt(skipped));
        }
        accounts
            .admitted_account(account_id, &identity)
            .map_err(|_| CheckinServiceError::Account("Account changed".into()))?;
        let Some(_execution) = acquire(&self.checkin_dir, account_id)? else {
            return Ok(receipt(CheckinRecord::skipped(
                account.id.clone(),
                Some("正在签到，请等待本次结果".into()),
                "in_progress".into(),
            )));
        };
        let stale = || CheckinRecord::skipped(account.id.clone(), None, "attempt_changed".into());
        let current = |at: chrono::DateTime<Local>| -> Result<bool> {
            let Some(expected) = recovery else {
                return Ok(true);
            };
            if !expected.permits(&identity) {
                return Ok(false);
            }
            Ok(self
                .db
                .with_connection(|conn| expected.current(conn, account_id, start, at.to_utc()))?)
        };
        if !current(self.clock.now())? {
            return Ok(receipt(stale()));
        }
        if !self.authorized(account_id, false)? {
            return Ok(receipt(CheckinRecord::skipped(
                account.id.clone(),
                None,
                "policy_changed".into(),
            )));
        }
        let gate = self.db.with_connection(|conn| {
            submission_gate(conn, account_id, start, now.with_timezone(&Utc))
        })?;
        let already =
            || CheckinRecord::already_checked_in(account.id.clone(), Some("今日已签到".into()));
        if gate == SubmissionGate::Completed {
            return Ok(receipt(already()));
        }
        if verify_only && gate == SubmissionGate::Ready {
            return Ok(receipt(CheckinRecord::skipped(
                account.id.clone(),
                Some("当前没有待确认记录".into()),
                "not_pending".into(),
            )));
        }
        let mut pending = CheckinRecord::failed(
            account.id.clone(),
            "签到结果待确认，请到站点核实".into(),
            Some("result_unknown".into()),
        );
        if self.schedule.is_some() {
            pending.id.insert_str(
                0,
                ccr_db::database::repositories::checkin_repo::schedule::ATTEMPT_PREFIX,
            );
        }
        let resolving = if let SubmissionGate::Pending { id, at } = gate {
            if !identity.owns_attempt(&id, at) {
                return Ok(receipt(pending));
            }
            pending.id = id;
            pending.checked_in_at = at;
            true
        } else {
            false
        };
        let credentials = self.execution_auth(&account, &provider)?;
        // New API v1 站点的刷新 Cookie 先换取访问会话，之后与个人令牌走同一套
        // GET 状态 → POST 签到 → 复查流程。
        let (credentials, refresh_source) = match credentials {
            token::ExecutionAuth::Cookies(cookies) => {
                match self.refresh_session(&account, &provider, &cookies).await? {
                    Some(session) => (
                        token::ExecutionAuth::Token(Box::new(session)),
                        Some(cookies),
                    ),
                    None => (token::ExecutionAuth::Cookies(cookies), None),
                }
            }
            token => (token, None),
        };
        let date = if self.clock.reset(&provider.id).is_some() {
            start.date_naive()
        } else {
            now.date_naive()
        };
        let first_probe = credentials
            .probe(self, &account, &provider, date, false)
            .await;
        // 缓存的访问 JWT 在只读预查阶段遇 401 时，驱逐并刷新重试一次；绝不重试写请求。
        let (credentials, probe) = match (first_probe, &credentials, refresh_source.as_ref()) {
            (Err(error), token::ExecutionAuth::Token(session), Some(cookies))
                if session.from_cache && error.error_code() == "token_invalid" =>
            {
                refresh::evict_cached_jwt(&self.checkin_dir, &account);
                match self.refresh_session(&account, &provider, cookies).await {
                    Ok(Some(fresh)) => {
                        let fresh = token::ExecutionAuth::Token(Box::new(fresh));
                        let retried = fresh.probe(self, &account, &provider, date, false).await;
                        (fresh, retried)
                    }
                    Ok(None) => (credentials, Err(error)),
                    Err(refresh_error) => (credentials, Err(refresh_error)),
                }
            }
            (probe, _, _) => (credentials, probe),
        };
        let submitted = self.clock.now();
        if !current(submitted)? {
            return Ok(receipt(stale()));
        }
        if start_at(submitted)? != start {
            return Ok(receipt(CheckinRecord::skipped(
                account.id.clone(),
                Some("日期已变更，请重新确认".into()),
                "day_changed".into(),
            )));
        }
        if !resolving {
            pending.checked_in_at = submitted.to_utc();
        }
        let probe = match probe {
            Ok(token::Probe::Read(probe)) => probe,
            Ok(token::Probe::PolicyChanged) => {
                return Ok(receipt(CheckinRecord::skipped(
                    account.id.clone(),
                    None,
                    "policy_changed".into(),
                )));
            }
            Err(_) if resolving => return Ok(receipt(pending)),
            Err(e @ CheckinServiceError::Balance(_)) => return Err(e),
            Err(error) if error.error_code() == "checkin_disabled" => {
                let mut skipped = CheckinRecord::skipped(
                    account.id.clone(),
                    Some("该站点未开启签到，已跳过".into()),
                    "provider_unsupported".into(),
                );
                skipped.checked_in_at = submitted.to_utc();
                skipped.id.clone_from(&pending.id);
                save(&mut skipped, false)?;
                return Ok(receipt(skipped));
            }
            Err(error) => {
                let mut failed = CheckinRecord::failed(
                    account.id.clone(),
                    error.to_string(),
                    Some(error.error_code().into()),
                );
                failed.checked_in_at = submitted.to_utc();
                failed.id.clone_from(&pending.id);
                save(&mut failed, false)?;
                return Ok(receipt(failed));
            }
        };
        // 待确认沿用原请求的核实规则。换号或缺失用户标识都不能把待确认改成跳过。
        if !resolving
            && let Some(attempt) = recovery
            && matches!(credentials, token::ExecutionAuth::Cookies(_))
            && !attempt.permits_cookie_probe(
                &identity,
                probe.as_ref().and_then(|p| p.site_user.as_deref()),
            )
        {
            return Ok(receipt(stale()));
        }
        balance_identity.user = probe.as_ref().and_then(|p| p.site_user.clone());
        let confirms = |p: &UserInfoProbe, pending: &CheckinRecord| {
            p.checked_in_today == Some(true)
                && (credentials.has_api_user()
                    || identity.owns_user(&pending.id, p.site_user.as_deref()))
        };
        if probe.as_ref().is_some_and(|p| {
            if resolving {
                confirms(p, &pending)
            } else {
                p.checked_in_today == Some(true)
            }
        }) {
            let mut record = already();
            record.id.clone_from(&pending.id);
            record.checked_in_at = pending.checked_in_at;
            record.balance_after = probe.as_ref().and_then(probe_remaining_usd);
            if let Err(error) = save(&mut record, resolving) {
                if resolving {
                    return Ok(receipt(pending));
                }
                return Err(error);
            }
            if self.schedule.is_some() {
                balance_identity.completion = Some(record.clone());
            }
            return Ok(receipt(record));
        }
        if resolving {
            return Ok(receipt(pending));
        }

        let site_user = probe
            .as_ref()
            .and_then(|p| p.site_user.as_deref())
            .filter(|_| !credentials.has_api_user());
        // HTTP 请求构建成功才获取写锁，事务内重验身份并持久化占位。网络等待期间不占用数据库。
        let mut stopped = None;
        let before_post = || {
            accounts
                .begin_submission(&identity, site_user, &mut pending, start, |tx| {
                    let at = self.clock.now();
                    if recovery.is_some_and(|expected| {
                        !expected
                            .current(tx, account_id, start, at.to_utc())
                            .unwrap_or(false)
                    }) {
                        stopped = Some("attempt_changed");
                        return None;
                    }
                    if self.schedule.as_ref().is_some_and(|gate| {
                        !gate
                            .permit
                            .current(tx, account_id, at, false)
                            .unwrap_or(false)
                    }) {
                        stopped = Some("policy_changed");
                        return None;
                    }
                    if self.schedule.as_ref().is_some_and(|gate| !(gate.active)()) || !may_submit()
                    {
                        stopped = Some("stopped");
                        return None;
                    }
                    (start_at(at).ok() == Some(start)).then_some(at.to_utc())
                })
                .map_err(|err| match err {
                    crate::managers::checkin::account_manager::AccountError::CryptoError(
                        message,
                    ) => CheckinServiceError::Crypto(message),
                    _ => {
                        CheckinServiceError::Record("Check-in state changed or unavailable".into())
                    }
                })?;
            on_submission();
            Ok(())
        };
        let outcome = match &credentials {
            token::ExecutionAuth::Cookies(cookies) => {
                self.do_checkin(
                    &provider,
                    cookies,
                    site_user,
                    account_id,
                    &account.name,
                    before_post,
                )
                .await
            }
            token::ExecutionAuth::Token(session) => session.submit(date, before_post).await,
            token::ExecutionAuth::Sub2Api(session) => session.submit(site_user, before_post).await,
        };
        if let Some(reason) = stopped {
            return Ok(receipt(CheckinRecord::skipped(
                account.id.clone(),
                None,
                reason.into(),
            )));
        }
        let mut record = match outcome {
            Ok(outcome) if outcome.status == CheckinStatus::AlreadyCheckedIn => already(),
            Ok(outcome) => {
                CheckinRecord::success(account.id.clone(), Some(outcome.message), outcome.reward)
            }
            Err(
                e @ (CheckinServiceError::Balance(_)
                | CheckinServiceError::Crypto(_)
                | CheckinServiceError::InvalidCredentials
                | CheckinServiceError::Record(_)),
            ) => return Err(e),
            Err(ref e) if e.error_code() == "checkin_disabled" => CheckinRecord::skipped(
                account.id.clone(),
                Some("该站点未开启签到，已跳过".into()),
                "provider_unsupported".into(),
            ),
            Err(ref e)
                if matches!(e.error_code(), "network_error" | "result_unknown")
                    || (is_veloera_provider(&provider) && e.error_code() == "api_error") =>
            {
                // 只有已经返回过正式状态字段的站点才自动发起一次只读核实。
                if probe.as_ref().is_some_and(|p| p.checked_in_today.is_some())
                    && start_at(self.clock.now()).ok() == Some(start)
                    && accounts.admitted_account(account_id, &identity).is_ok()
                    && self.authorized(account_id, true).unwrap_or(false)
                    && self.execution_auth(&account, &provider).is_ok()
                    && let Ok(token::Probe::Read(Some(p))) = credentials
                        .probe(self, &account, &provider, date, true)
                        .await
                    && confirms(&p, &pending)
                    && start_at(self.clock.now()).ok() == Some(start)
                {
                    already()
                } else {
                    return Ok(receipt(pending));
                }
            }
            Err(e) => CheckinRecord::failed(
                account.id.clone(),
                e.to_string(),
                Some(e.error_code().into()),
            ),
        };
        record.id.clone_from(&pending.id);
        record.checked_in_at = pending.checked_in_at;
        record.balance_before = probe.as_ref().and_then(probe_remaining_usd);
        if save(&mut record, true).is_err() {
            return Ok(receipt(pending));
        }
        if self.schedule.is_some()
            && matches!(
                record.status,
                CheckinStatus::Success | CheckinStatus::AlreadyCheckedIn
            )
        {
            balance_identity.completion = Some(record.clone());
        }
        Ok(receipt(record))
    }
}
