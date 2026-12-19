//! New API v1 refresh-cookie sessions (upstream v1.0.0-rc.22+).
//!
//! `new_api_refresh` 是 HttpOnly 长期会话 Cookie，每次调用 `/api/user/auth/refresh` 换取
//! 15 分钟访问 JWT 时都会轮换，旧值只在很短的重放窗口内有效。轮换值另存在账户行之外的
//! 加密文件中：账户密文参与身份绑定，就地改写会让进行中的签到或待确认记录失效。
use super::token::Session;
use super::*;
use crate::CheckinAccount;
use ccr_core::Secret;
use serde_json::Value;
use std::fs::{File, TryLockError};
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

pub(crate) const REFRESH_COOKIE: &str = "new_api_refresh";
const REFRESH_PATH: &str = "/api/user/auth/refresh";
const JWT_SAFETY_MARGIN: Duration = Duration::from_secs(60);
const JWT_MAX_TTL: Duration = Duration::from_secs(14 * 60);
const JWT_DEFAULT_TTL: Duration = Duration::from_secs(13 * 60);

struct CachedJwt {
    token: Secret,
    user: String,
    expires_at: Instant,
}

type JwtCacheKey = (PathBuf, String, String);

fn jwt_cache() -> &'static Mutex<HashMap<JwtCacheKey, CachedJwt>> {
    static CACHE: OnceLock<Mutex<HashMap<JwtCacheKey, CachedJwt>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cache_key(dir: &Path, account: &CheckinAccount, bound: &str) -> JwtCacheKey {
    (dir.to_path_buf(), account.id.clone(), bound.to_owned())
}

fn read_cached_jwt(key: &JwtCacheKey) -> Option<(Secret, String)> {
    let mut cache = jwt_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let entry = cache.get(key)?;
    if entry.expires_at > Instant::now() {
        return Some((entry.token.clone(), entry.user.clone()));
    }
    cache.remove(key);
    None
}

fn store_cached_jwt(key: JwtCacheKey, token: Secret, user: String, ttl: Duration) {
    if ttl.is_zero() {
        return;
    }
    let mut cache = jwt_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache.insert(
        key,
        CachedJwt {
            token,
            user,
            expires_at: Instant::now() + ttl,
        },
    );
}

/// Remove a cached access JWT after a 401 so the next refresh exchanges again.
pub(super) fn evict_cached_jwt(dir: &Path, account: &CheckinAccount) {
    let key = cache_key(dir, account, &binding(account));
    let mut cache = jwt_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache.remove(&key);
}

// 解析上游 access_expires_at（兼容 Unix 秒整数与 RFC3339），扣除 60s 余量并封顶 14 分钟。
fn jwt_ttl(json: &Value) -> Duration {
    let now = chrono::Utc::now();
    let expires = json["data"]["access_expires_at"]
        .as_i64()
        .and_then(|secs| chrono::DateTime::<chrono::Utc>::from_timestamp(secs, 0))
        .or_else(|| {
            json["data"]["access_expires_at"]
                .as_str()
                .and_then(|raw| chrono::DateTime::parse_from_rfc3339(raw).ok())
                .map(|dt| dt.to_utc())
        });
    let Some(expires) = expires else {
        return JWT_DEFAULT_TTL;
    };
    let remaining = expires
        .signed_duration_since(now)
        .to_std()
        .unwrap_or(Duration::ZERO);
    remaining.saturating_sub(JWT_SAFETY_MARGIN).min(JWT_MAX_TTL)
}

/// Whether a rotated `new_api_refresh` cookie bound to this account exists on disk.
///
/// 纯只读元数据检查：不创建目录、不解密密文、不联系站点。
pub fn is_session_renewed(checkin_dir: &Path, account: &CheckinAccount) -> bool {
    let (store, _) = store_paths(checkin_dir, &account.id);
    let Ok(meta) = std::fs::symlink_metadata(&store) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    read_store(&store).is_some_and(|stored| stored.binding == binding(account))
}

#[derive(Serialize, Deserialize)]
struct Stored {
    binding: String,
    sealed: String,
}

fn store_paths(dir: &Path, account_id: &str) -> (PathBuf, PathBuf) {
    let token = ccr_core::core::guarded_write::content_version_token(account_id.as_bytes());
    (
        dir.join(format!("refresh-{token}.json")),
        dir.join(format!("refresh-{token}.lock")),
    )
}

// 绑定原始凭据密文：用户重新填写 Cookie 后，旧的轮换值立即作废。
fn binding(account: &CheckinAccount) -> String {
    ccr_core::core::guarded_write::content_version_token(
        format!(
            "refresh-v1:{}:{}",
            account.id, account.cookies_json_encrypted
        )
        .as_bytes(),
    )
}

fn read_store(path: &Path) -> Option<Stored> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

// 先写唯一临时文件再替换，避免崩溃留下半个文件或并发写冲突。
fn write_store(path: &Path, stored: &Stored) -> Result<()> {
    let failed = || CheckinServiceError::Record("Cannot save the renewed session".into());
    let temporary = path.with_extension(format!("json.{}.tmp", std::process::id()));
    let payload = serde_json::to_vec(stored).map_err(|_| failed())?;
    if std::fs::write(&temporary, payload).is_err() {
        let _ = std::fs::remove_file(&temporary);
        return Err(failed());
    }
    if std::fs::rename(&temporary, path).is_err() {
        let _ = std::fs::remove_file(&temporary);
        return Err(failed());
    }
    Ok(())
}

/// Whether the saved cookies carry a New API v1 refresh session.
pub(crate) fn has_refresh(credentials: &CookieCredentials) -> bool {
    credentials
        .cookies
        .get(REFRESH_COOKIE)
        .is_some_and(|value| !value.is_empty())
}

/// The rotated refresh cookie from `Set-Cookie`, when the response carries one.
fn rotated(headers: &reqwest::header::HeaderMap) -> Option<String> {
    headers
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .filter_map(|value| value.split(';').next())
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == REFRESH_COOKIE)
        .map(|(_, value)| value.trim().to_owned())
        .filter(|value| {
            !value.is_empty() && value.bytes().all(|b| b.is_ascii_graphic() && b != b';')
        })
}

// JWT 只含 base64url 与点号；其余字符说明响应不是访问令牌。
fn access_token(json: &Value) -> Option<&str> {
    json["data"]["access_token"].as_str().filter(|token| {
        token.split('.').count() == 3
            && token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    })
}

impl CheckinService {
    /// Exchange the account's `new_api_refresh` cookie for a v1 access session.
    ///
    /// Returns `Ok(None)` when the cookies carry no refresh session or the site is not
    /// eligible for New API v1 Bearer routes; the legacy cookie flow then applies.
    pub(super) async fn refresh_session(
        &self,
        account: &CheckinAccount,
        site: &CheckinProvider,
        credentials: &CookieCredentials,
    ) -> Result<Option<Session>> {
        if !has_refresh(credentials) || !site.enabled || !crate::access::supported(site) {
            return Ok(None);
        }
        let bound = binding(account);
        let key = cache_key(&self.checkin_dir, account, &bound);
        let challenge = self.challenge_cookie_header(site)?;
        let build_client = || {
            let mut builder = provider_client_builder()
                .no_proxy()
                .retry(reqwest::retry::never());
            if let Some(proxy) = self.proxy_url.as_deref() {
                builder = builder.proxy(
                    Proxy::all(proxy)
                        .map_err(|_| CheckinServiceError::Network("Invalid proxy".into()))?,
                );
            }
            builder
                .build()
                .map_err(|_| CheckinServiceError::Network("New API connection failed".into()))
        };
        if let Some((token, user)) = read_cached_jwt(&key) {
            if credentials.has_api_user() && credentials.api_user != user {
                evict_cached_jwt(&self.checkin_dir, account);
            } else {
                return Ok(Some(Session {
                    client: build_client()?,
                    site: site.clone(),
                    token,
                    user,
                    cookie: challenge,
                    refreshed: true,
                    from_cache: true,
                }));
            }
        }
        let crypto = CryptoManager::load_existing(&self.checkin_dir)
            .map_err(|_| CheckinServiceError::Crypto("Check the original device key".into()))?;
        let (store, lock) = store_paths(&self.checkin_dir, &account.id);
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock)
            .map_err(|_| CheckinServiceError::Record("Cannot open session lock".into()))?;
        // 同一账户同一时刻只允许一次刷新：并发刷新会让其中一方拿到已作废的旧值。
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                return Err(CheckinServiceError::ProviderResponse {
                    code: "temporary",
                    message: "Session renewal in progress. Try again shortly.".into(),
                });
            }
            Err(_) => return Err(CheckinServiceError::Record("Cannot lock session".into())),
        }
        let current = read_store(&store)
            .filter(|stored| stored.binding == bound)
            .and_then(|stored| crypto.decrypt(&stored.sealed).ok())
            .map(|secret| secret.expose().to_owned())
            .unwrap_or_else(|| credentials.cookies[REFRESH_COOKIE].clone());

        let origin = site.base_url.trim_end_matches('/');
        let mut cookie = format!("{REFRESH_COOKIE}={current}");
        if let Some(extra) = &challenge {
            cookie = format!("{cookie}; {extra}");
        }
        let client = build_client()?;
        // 开启安全 Cookie 的部署会校验 Origin / Referer，与站点根地址保持一致。
        let request = apply_browser_headers(client.post(site.endpoint_url(REFRESH_PATH)), origin)
            .header("Content-Type", "application/json")
            .header("X-Requested-With", "XMLHttpRequest")
            .header("Cookie", cookie)
            .body("{}")
            .build()
            .map_err(|_| CheckinServiceError::InvalidCredentials)?;
        let response = client
            .execute(request)
            .await
            .map_err(|e| CheckinServiceError::Network(e.to_string()))?;
        let status = response.status();
        let headers = response.headers().clone();
        let next = rotated(&headers);
        let body = response
            .text()
            .await
            .map_err(|e| CheckinServiceError::Network(e.to_string()))?;
        // 先保存轮换值：服务端已作废旧值，即便后续解析失败也不能丢掉新值。
        if let Some(next) = next.filter(|next| *next != current) {
            let sealed = crypto
                .encrypt(&next)
                .map_err(|_| CheckinServiceError::Crypto("Could not encrypt the session".into()))?;
            write_store(
                &store,
                &Stored {
                    binding: bound,
                    sealed,
                },
            )?;
        }
        identity_challenge_response(status, &headers, &body)?;
        if status.is_server_error() || matches!(status.as_u16(), 408 | 429) {
            return Err(CheckinServiceError::ProviderResponse {
                code: "temporary",
                message: "Session renewal temporarily unavailable.".into(),
            });
        }
        let json: Value = serde_json::from_str(&body)
            .map_err(|_| CheckinServiceError::Api("Session renewal returned no JSON".into()))?;
        if status == 403 && json["code"] == "AUTH_ORIGIN_FORBIDDEN" {
            return Err(CheckinServiceError::ProviderResponse {
                code: "api_error",
                message: "The site rejected the request origin.".into(),
            });
        }
        if !status.is_success() || json["success"] != true {
            // 401 或业务拒绝：刷新 Cookie 已过期或被撤销，需要重新登录后粘贴。
            return Err(CheckinServiceError::InvalidCredentials);
        }
        let token = access_token(&json)
            .ok_or_else(|| CheckinServiceError::Api("Session renewal returned no token".into()))?;
        let user = json["data"]["user"]["id"]
            .as_u64()
            .ok_or_else(|| CheckinServiceError::Api("Session renewal returned no user".into()))?
            .to_string();
        if credentials.has_api_user() && credentials.api_user != user {
            return Err(CheckinServiceError::InvalidCredentials);
        }
        let secret = Secret::new(token.to_owned());
        store_cached_jwt(key, secret.clone(), user.clone(), jwt_ttl(&json));
        Ok(Some(Session {
            client,
            site: site.clone(),
            token: secret,
            user,
            cookie: challenge,
            refreshed: true,
            from_cache: false,
        }))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn rotated_cookie_is_read_from_set_cookie_only_for_the_refresh_name() {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.append(
            reqwest::header::SET_COOKIE,
            "other=1; Path=/".parse().unwrap(),
        );
        assert_eq!(rotated(&headers), None);
        headers.append(
            reqwest::header::SET_COOKIE,
            "new_api_refresh=next-value; Path=/api/user/auth; HttpOnly; SameSite=Strict"
                .parse()
                .unwrap(),
        );
        assert_eq!(rotated(&headers).as_deref(), Some("next-value"));
    }

    #[test]
    fn only_jwt_shaped_access_tokens_are_accepted() {
        let ok = serde_json::json!({"data": {"access_token": "aGVhZA.Ym9keQ.c2ln-_"}});
        assert_eq!(access_token(&ok), Some("aGVhZA.Ym9keQ.c2ln-_"));
        for bad in ["", "nap_abc", "a.b", "a.b.c d", "a.b.c;d"] {
            let json = serde_json::json!({"data": {"access_token": bad}});
            assert_eq!(access_token(&json), None, "{bad}");
        }
    }

    #[test]
    fn rotated_value_is_bound_to_the_original_ciphertext() {
        let dir = tempfile::tempdir().unwrap();
        let mut account = CheckinAccount::new(
            "site".into(),
            "Account".into(),
            "cipher-a".into(),
            "7".into(),
        );
        let (store, _) = store_paths(dir.path(), &account.id);
        write_store(
            &store,
            &Stored {
                binding: binding(&account),
                sealed: "sealed".into(),
            },
        )
        .unwrap();
        assert!(read_store(&store).is_some_and(|s| s.binding == binding(&account)));
        // 重新粘贴 Cookie 会更换密文，旧的轮换值不再被采信。
        account.cookies_json_encrypted = "cipher-b".into();
        assert!(read_store(&store).is_some_and(|s| s.binding != binding(&account)));
    }
}
