//! Fixed New API routes for scoped personal access tokens (v1.0.0-rc.52).
use super::evidence::{Refusal, refusal, response_levels};
use super::*;
use crate::{CheckinAccount, access};
use ccr_core::Secret;
use serde_json::Value;

pub(super) enum ExecutionAuth {
    Cookies(CookieCredentials),
    Token(Box<Session>),
    Sub2Api(Box<super::super::sub2api::Sub2ApiSession>),
}

pub(super) enum Probe {
    Read(Option<UserInfoProbe>),
    PolicyChanged,
}

impl ExecutionAuth {
    pub(super) fn has_api_user(&self) -> bool {
        match self {
            Self::Cookies(c) => c.has_api_user(),
            Self::Token(_) => true,
            Self::Sub2Api(session) => session.has_api_user(),
        }
    }

    pub(super) async fn probe(
        &self,
        service: &CheckinService,
        account: &CheckinAccount,
        site: &CheckinProvider,
        expected_date: NaiveDate,
        follow_up: bool,
    ) -> Result<Probe> {
        match self {
            Self::Cookies(c) => service
                .fetch_user_info_probe(site, c, follow_up)
                .await
                .map(Probe::Read),
            Self::Sub2Api(session) => session.probe(follow_up).await.map(Some).map(Probe::Read),
            Self::Token(session) => {
                let profile = session
                    .request(Route::Profile, !follow_up, || Ok(()))
                    .await?;
                Route::Profile.verify_date(&profile, expected_date)?;
                service.request_target(&account.id)?;
                // 等待身份响应时，账户、站点或密钥都可能已经变化。
                // 刷新所得的会话不绑定令牌密文，沿用同一会话；账户变化由上方 request_target 拦截。
                let current = if session.refreshed {
                    None
                } else {
                    Some(service.token_session(account, site)?)
                };
                let current = current.as_ref().unwrap_or(session);
                // 令牌额外需要一次独立的状态读取，等待身份响应期间定时授权可能已被撤回。
                if !service.authorized(&account.id, follow_up)? {
                    return Ok(Probe::PolicyChanged);
                }
                let checked = current.checked(expected_date, !follow_up).await?;
                // 身份响应不能代替状态接口，但相互矛盾的两次读取不能授权签到或解除待确认。
                if Route::Profile
                    .verify_status(&profile)?
                    .is_some_and(|flag| flag != checked)
                {
                    return Err(Route::Status.unknown());
                }
                Ok(Probe::Read(Some(UserInfoProbe {
                    checked_in_today: Some(checked),
                    ..Default::default()
                })))
            }
        }
    }
}

impl CheckinService {
    pub(super) fn execution_auth(
        &self,
        account: &CheckinAccount,
        site: &CheckinProvider,
    ) -> Result<ExecutionAuth> {
        if access::uses_token(account) {
            self.token_session(account, site)
                .map(Box::new)
                .map(ExecutionAuth::Token)
        } else if super::super::sub2api::is_sub2api_provider(site) {
            let credentials = credentials_for(&self.checkin_dir, account)?;
            let challenge = self.challenge_cookie_header(site)?;
            super::super::sub2api::Sub2ApiSession::from_credentials(
                site,
                &credentials,
                challenge,
                self.proxy_url.as_deref(),
            )
            .map(Box::new)
            .map(ExecutionAuth::Sub2Api)
        } else {
            credentials_for(&self.checkin_dir, account).map(ExecutionAuth::Cookies)
        }
    }

    pub(super) fn token_session(
        &self,
        account: &CheckinAccount,
        site: &CheckinProvider,
    ) -> Result<Session> {
        if !self
            .pinned_account
            .as_ref()
            .is_some_and(|i| i.matches(account, site))
            || self.pinned_provider.is_none()
        {
            return Err(CheckinServiceError::Account(
                "Review this account before using its token".into(),
            ));
        }
        let key = CryptoManager::load_existing(&self.checkin_dir).map_err(|_| key_error())?;
        let token = access::open(&key, account, site).map_err(|e| match e {
            crate::account_manager::AccountError::CryptoError(_) => key_error(),
            _ => CheckinServiceError::Account("Token binding changed".into()),
        })?;
        self.new_api(token, &account.api_user)
    }

    /// Test an unsaved personal token against the selected profile endpoint only.
    pub async fn test_token_enrollment(&self, token: &Secret, user: &str) -> Result<u64> {
        self.new_api(token.clone(), user)?.profile().await?;
        user.parse().map_err(|_| invalid())
    }

    fn new_api(&self, token: Secret, user: &str) -> Result<Session> {
        let site = self
            .pinned_provider
            .as_deref()
            .filter(|p| p.enabled && access::supported(p))
            .ok_or_else(|| CheckinServiceError::Provider("Unsupported New API site".into()))?;
        if !access::valid_pair(&token, user) {
            return Err(invalid());
        }
        // 独立无 Cookie 客户端。只沿用显式代理，禁止重定向、自动重试和浏览器挑战处理。
        let mut builder = provider_client_builder()
            .no_proxy()
            .retry(reqwest::retry::never());
        if let Some(proxy) = self.proxy_url.as_deref() {
            builder = builder.proxy(Proxy::all(proxy).map_err(|_| transport())?);
        }
        Ok(Session {
            client: builder.build().map_err(|_| transport())?,
            cookie: self.challenge_cookie_header(site)?,
            site: site.clone(),
            token,
            user: user.to_owned(),
            refreshed: false,
            from_cache: false,
        })
    }

    /// Cached WAF / Cloudflare challenge cookies for Bearer sessions.
    ///
    /// 仅携带通过 `safe_challenge` 的挑战 Cookie（如 AnyRouter 的 `acw_tc`），从不附带登录会话。
    pub(super) fn challenge_cookie_header(&self, site: &CheckinProvider) -> Result<Option<String>> {
        let mut cookies = HashMap::new();
        if let Some(waf) = self.get_cached_waf_cookies(site)? {
            cookies = merge_cookies(&cookies, &waf);
        }
        if let Some(cf) = self.get_cached_cf_cookies(&site.id)? {
            cookies = merge_cookies(&cookies, &cf);
        }
        let header = cookie_header_string(&cookies);
        if header.is_empty() {
            return Ok(None);
        }
        reqwest::header::HeaderValue::from_str(&header).map_err(|_| invalid())?;
        Ok(Some(header))
    }
}

fn key_error() -> CheckinServiceError {
    CheckinServiceError::Crypto("Check the original device key".into())
}
fn transport() -> CheckinServiceError {
    CheckinServiceError::Network("New API connection failed".into())
}
fn invalid() -> CheckinServiceError {
    denied("token_invalid", "Check the personal token and site user.")
}
fn denied(code: &'static str, message: &str) -> CheckinServiceError {
    CheckinServiceError::ProviderResponse {
        code,
        message: message.into(),
    }
}

pub(super) struct Session {
    pub(super) client: Client,
    pub(super) site: CheckinProvider,
    pub(super) token: Secret,
    pub(super) user: String,
    /// Challenge cookies (WAF / Cloudflare) sent alongside the Bearer token.
    pub(super) cookie: Option<String>,
    /// The token is a short-lived access JWT exchanged from a `new_api_refresh` cookie.
    pub(super) refreshed: bool,
    /// The JWT was loaded from the in-memory cache and may be refreshed once on 401.
    pub(super) from_cache: bool,
}

#[derive(Clone, Copy)]
enum Route {
    Profile,
    Status,
    Submit,
}

impl Route {
    fn verify_date(self, json: &Value, expected: NaiveDate) -> Result<()> {
        let expected = expected.to_string();
        if response_levels(json)
            .into_iter()
            .filter_map(|o| o.get("checkin_date"))
            .any(|date| date.as_str() != Some(expected.as_str()))
        {
            return Err(self.unknown());
        }
        Ok(())
    }

    fn verify_status(self, json: &Value) -> Result<Option<bool>> {
        let objects = response_levels(json);
        let checked = checked_status(json).map_err(|_| self.unknown())?;
        let duplicate = response_messages(json).any(is_already_checked_in_message);
        if json["success"] == true
            && objects
                .iter()
                .filter_map(|o| o.get("enabled"))
                .any(|enabled| enabled != true)
        {
            return Err(self.unknown());
        }
        // 状态接口仍须明确返回 stats.checked_in_today。兼容字段只用于发现矛盾。
        if json["data"]
            .get("stats")
            .is_some_and(|stats| !stats.is_object())
            || (!matches!(self, Self::Profile) && json["data"]["status"].is_number())
            || (duplicate && checked == Some(false))
            || (matches!(self, Self::Submit)
                && (duplicate || checked == Some(false) && json["success"] == true))
            || (json["success"] == false && (duplicate || checked == Some(true)))
        {
            return Err(self.unknown());
        }
        Ok(checked.or(duplicate.then_some(true)))
    }

    fn refused(self) -> CheckinServiceError {
        match self {
            Self::Profile => denied("profile_denied", "Identity denied. Check profile:read."),
            Self::Status => denied(
                "wallet_read_denied",
                "Check-in status denied. Check wallet:read.",
            ),
            Self::Submit => denied(
                "wallet_write_denied",
                "Check-in denied. Check wallet:write.",
            ),
        }
    }
    fn unknown(self) -> CheckinServiceError {
        match self {
            Self::Submit => denied("result_unknown", "Verify the check-in before retrying."),
            _ => denied("api_error", "No reliable site response."),
        }
    }
}

impl Session {
    async fn request(
        &self,
        route: Route,
        preflight: bool,
        before_send: impl FnOnce() -> Result<()>,
    ) -> Result<Value> {
        let checkin_url = crate::builtin_providers::effective_checkin_url(&self.site);
        let request = match route {
            Route::Profile => self.client.get(self.site.user_info_url()),
            _ if crate::builtin_providers::effective_checkin_path(&self.site).is_empty() => {
                return Err(CheckinServiceError::Provider("Check-in unavailable".into()));
            }
            Route::Status => self.client.get(&checkin_url),
            Route::Submit => self
                .client
                .post(&checkin_url)
                .header("Content-Type", "application/json"),
        };
        let mut request = apply_browser_headers(request, self.site.base_url.trim_end_matches('/'))
            .header("X-Requested-With", "XMLHttpRequest")
            .bearer_auth(self.token.expose());
        // v1 会话（JWT）不再使用用户标识头；个人令牌保留以兼容旧部署。
        if !self.refreshed {
            request = request.header("New-Api-User", &self.user);
        }
        if let Some(cookie) = &self.cookie {
            request = request.header("Cookie", cookie);
        }
        let request = request.build().map_err(|_| invalid())?;
        before_send()?;
        // 只有签到前的只读探测超时能进入定时重试。POST 超时仍须先核对结果。
        let failed = |error: reqwest::Error| {
            if preflight && !matches!(route, Route::Submit) && error.is_timeout() {
                denied("temporary", "Site temporarily unavailable.")
            } else {
                transport()
            }
        };
        let response = self.client.execute(request).await.map_err(failed)?;
        let status = response.status();
        let headers = response.headers().clone();
        let body = response.text().await.map_err(|error| {
            if !matches!(route, Route::Submit)
                && let Some(message) = interrupted_read_denial(status)
            {
                return denied("api_error", &message);
            }
            failed(error)
        })?;
        self.interpret(route, status, &headers, &body)
    }

    fn interpret(
        &self,
        route: Route,
        status: reqwest::StatusCode,
        headers: &reqwest::header::HeaderMap,
        body: &str,
    ) -> Result<Value> {
        if status.is_redirection() {
            return Err(route.unknown());
        }
        if status.is_server_error() || matches!(status.as_u16(), 408 | 429) {
            if matches!(route, Route::Submit) {
                return Err(route.unknown());
            }
            let json = serde_json::from_str(body).unwrap_or_else(|_| Value::String(body.into()));
            return Err(match refusal(&json) {
                Some(Refusal::Verification) => {
                    denied("cf_blocked", "Complete verification on the site.")
                }
                Some(Refusal::Credentials) => invalid(),
                Some(Refusal::Denied) => denied("api_error", "The site declined this operation."),
                None => {
                    identity_challenge_response(status, headers, body)?;
                    denied("temporary", "Site temporarily unavailable.")
                }
            });
        }
        let Ok(mut json) = serde_json::from_str::<Value>(body) else {
            identity_challenge_response(status, headers, body)?;
            return Err(route.unknown());
        };
        // 只读请求保留人工验证入口。提交后的冲突回执仍须保留待确认。
        let challenge = refusal(&json) == Some(Refusal::Verification);
        if challenge && !matches!(route, Route::Submit) {
            return Err(denied("cf_blocked", "Complete verification on the site."));
        }
        // 每一条路由独立核对身份，不允许用另一位用户的回执解锁本账户。
        for object in response_levels(&json) {
            for id in [object.get("id"), object.get("user_id")]
                .into_iter()
                .flatten()
            {
                if id.as_str() != Some(self.user.as_str())
                    && id.as_u64().is_none_or(|id| id.to_string() != self.user)
                {
                    return Err(match route {
                        Route::Profile => invalid(),
                        _ => route.unknown(),
                    });
                }
            }
        }
        route.verify_status(&json)?;
        let scope = status == 403 && json["code"] == "ACCESS_TOKEN_SCOPE_DENIED";
        let origin_forbidden = status == 403 && json["code"] == "AUTH_ORIGIN_FORBIDDEN";
        let credentials = status == 401
            && matches!(
                json["code"].as_str(),
                Some(
                    "ACCESS_TOKEN_EXPIRED"
                        | "AUTH_UNAUTHORIZED"
                        | "AUTH_TOKEN_EXPIRED"
                        | "ACCESS_TOKEN_LEGACY_RETIRED"
                )
            );
        if scope || origin_forbidden || credentials {
            // 通用证据解析器只识别数值 code。已验证的协议码另行区分。
            if let Some(object) = json.as_object_mut() {
                object.remove("code");
            }
        }
        let signals = evidence(status, &json, false);
        if json["success"] == false
            && matches!(
                signals,
                Evidence::Credentials | Evidence::Denied | Evidence::Verification
            )
        {
            if response_levels(&json).into_iter().any(|object| {
                object.get("quota_awarded").is_some() || object.get("checkin_date").is_some()
            }) || (challenge && (scope || origin_forbidden || credentials))
            {
                return Err(route.unknown());
            }
            if challenge {
                return Err(denied("cf_blocked", "Complete verification on the site."));
            }
            if origin_forbidden {
                return Err(denied("api_error", "The site rejected the request origin."));
            }
            if scope {
                return Err(route.refused());
            }
            if status == 401 {
                return Err(invalid());
            }
            if response_messages(&json).any(|msg| {
                let lower = msg.to_ascii_lowercase();
                lower.contains("not enabled") || msg.contains("未启用")
            }) {
                return Err(denied("api_error", "Check-in is unavailable on this site."));
            }
            return Err(denied("api_error", "The site declined this operation."));
        }
        if challenge
            || !status.is_success()
            || json["success"] != true
            || signals != Evidence::Accepted
            || !json["data"].is_object()
        {
            return Err(route.unknown());
        }
        if matches!(route, Route::Profile)
            && (json["data"]["id"].as_u64().is_none()
                || json["data"].get("status").is_some_and(|v| v != 1))
        {
            return Err(invalid());
        }
        Ok(json)
    }

    pub(super) async fn profile(&self) -> Result<Value> {
        self.request(Route::Profile, false, || Ok(())).await
    }

    pub(super) async fn balance(&self, account_id: &str) -> Result<BalanceSnapshot> {
        let profile = self.profile().await?;
        let data = &profile["data"];
        let remaining = data["quota"]
            .as_i64()
            .ok_or_else(|| Route::Profile.unknown())? as f64;
        let used = data["used_quota"]
            .as_u64()
            .ok_or_else(|| Route::Profile.unknown())? as f64;
        // 上游允许自定义换算率，仅使用原始额度单位。
        Ok(BalanceSnapshot::new(
            account_id.into(),
            remaining + used,
            used,
            remaining,
            access::quota_unit(&self.site),
        ))
    }

    async fn checked(&self, expected_date: NaiveDate, preflight: bool) -> Result<bool> {
        let json = self.request(Route::Status, preflight, || Ok(())).await?;
        Route::Status.verify_date(&json, expected_date)?;
        if json["data"]["enabled"] != true {
            return Err(denied("api_error", "Check-in is unavailable on this site."));
        }
        json["data"]["stats"]["checked_in_today"]
            .as_bool()
            .ok_or_else(|| Route::Status.unknown())
    }

    pub(super) async fn submit(
        &self,
        expected_date: NaiveDate,
        before_post: impl FnOnce() -> Result<()>,
    ) -> Result<CheckinSuccessOutcome> {
        let response = self.request(Route::Submit, false, before_post).await?;
        Route::Submit.verify_date(&response, expected_date)?;
        if response["data"].get("checkin_date").is_none() {
            return Err(Route::Submit.unknown());
        }
        if let Some(amount) = response["data"]["quota_awarded"].as_u64() {
            if response_levels(&response)
                .into_iter()
                .filter_map(|o| o.get("quota_awarded"))
                .any(|quota| quota.as_u64() != Some(amount))
            {
                return Err(Route::Submit.unknown());
            }
            return Ok(CheckinSuccessOutcome {
                status: CheckinStatus::Success,
                message: "Check-in confirmed.".into(),
                reward: Some(format!("{amount} {}", access::quota_unit(&self.site))),
            });
        }
        if let Some(points) = response["data"]["points_awarded"].as_u64() {
            if response_levels(&response)
                .into_iter()
                .filter_map(|o| o.get("points_awarded"))
                .any(|value| value.as_u64() != Some(points))
            {
                return Err(Route::Submit.unknown());
            }
            return Ok(CheckinSuccessOutcome {
                status: CheckinStatus::Success,
                message: "Check-in confirmed.".into(),
                reward: Some(format!("+{points} 积分")),
            });
        }
        Err(Route::Submit.unknown())
    }
}
