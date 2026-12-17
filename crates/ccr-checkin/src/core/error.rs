use thiserror::Error;

pub use ccr_db::core::error::{DbError, MigrationError};

/// A balance response whose unit cannot be interpreted safely.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum BalanceUnitError {
    #[error("Unrecognized balance unit")]
    Unrecognized,
    #[error("Conflicting balance units")]
    Conflicting,
    #[error("Unsupported quota conversion")]
    Conversion,
}

/// 签到服务错误
#[derive(Debug, Error)]
pub enum CheckinServiceError {
    #[error("Provider error: {0}")]
    Provider(String),

    #[error("Account error: {0}")]
    Account(String),

    #[error("Crypto error: {0}")]
    Crypto(String),
    #[error("Saved cookies are invalid. Edit this account to replace them.")]
    InvalidCredentials,

    #[error("Network error: {0}")]
    Network(String),

    #[error("API error: {0}")]
    Api(String),

    #[error("API error: {0}")]
    BalanceUnit(#[from] BalanceUnitError),

    /// Classify provider text before removing echoed credentials from its display.
    #[error("API error: {message}")]
    ProviderResponse { message: String, code: &'static str },

    #[error("Record error: {0}")]
    Record(String),

    #[error("Balance error: {0}")]
    Balance(String),

    #[error("Database error: {0}")]
    Database(#[from] DbError),
}

// 只有明确拒绝能决定是否提交。错误呈现的宽松关键词不能把额度单位 tokens 判成凭据失效。
pub(crate) fn is_auth_denial(message: &str) -> bool {
    let text = message
        .trim()
        .trim_end_matches(['!', '.', '！', '。'])
        .to_ascii_lowercase();
    let mut words = text.split([' ', ':', '：', ',']);
    matches!(
        (words.next(), words.next()),
        (Some("unauthorized" | "forbidden"), _)
            | (Some("http"), Some("401" | "403"))
            | (
                Some("401" | "403"),
                None | Some("unauthorized" | "forbidden")
            )
    ) || matches!(
        text.as_str(),
        "未登录"
            | "登录已过期"
            | "cookie 无效"
            | "cookie missing in request"
            | "token invalid"
            | "invalid token"
            | "session expired"
            | "token expired"
            | "cookie expired"
    )
}

impl CheckinServiceError {
    pub fn error_code(&self) -> &'static str {
        match self {
            Self::Provider(_) => "provider_error",
            Self::Account(_) => "account_error",
            Self::Crypto(_) => "crypto_error",
            Self::InvalidCredentials => "cookie_expired",
            Self::Network(_) => "network_error",
            Self::ProviderResponse { code, .. } => code,
            Self::BalanceUnit(_) => "api_error",
            Self::Api(msg) => {
                if msg.contains("WAF") || msg.contains("waf") {
                    "waf_blocked"
                } else if msg.contains("Cloudflare")
                    || msg.contains("cf_clearance")
                    || msg.contains("cloudflare")
                {
                    "cf_blocked"
                } else if is_auth_denial(msg)
                    || msg.contains("401")
                    || msg.contains("403")
                    || msg.to_ascii_lowercase().contains("unauthorized")
                    || msg.contains("cookie")
                    || msg.contains("Cookie")
                    || msg.contains("token")
                    || msg.contains("expired")
                {
                    "cookie_expired"
                } else {
                    "api_error"
                }
            }
            Self::Record(_) => "api_error",
            Self::Balance(_) => "api_error",
            Self::Database(_) => "api_error",
        }
    }
}

// error_code() 的消息关键词分类是前端 hint/label 与 WAF 自动补救的隐式契约，
// 以下矩阵测试锁住关键词与优先级（WAF > Cloudflare > cookie），改动需同步前端映射
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variant_error_codes_are_stable() {
        let cases = [
            (
                CheckinServiceError::Provider("bad provider".into()),
                "provider_error",
            ),
            (
                CheckinServiceError::Account("missing account".into()),
                "account_error",
            ),
            (
                CheckinServiceError::Crypto("decrypt failed".into()),
                "crypto_error",
            ),
            (CheckinServiceError::InvalidCredentials, "cookie_expired"),
            (
                CheckinServiceError::Network("connection refused".into()),
                "network_error",
            ),
            (
                CheckinServiceError::Record("insert failed".into()),
                "api_error",
            ),
            (
                CheckinServiceError::Balance("balance missing".into()),
                "api_error",
            ),
            (
                CheckinServiceError::Database(DbError::Query("query failed".into())),
                "api_error",
            ),
        ];

        for (error, expected) in cases {
            assert_eq!(error.error_code(), expected, "error: {error}");
        }
    }

    #[test]
    fn new_api_grant_errors_keep_the_operation_even_when_messages_mention_tokens() {
        for (error, code) in [
            (
                CheckinServiceError::Account("Review this account before using its token".into()),
                "account_error",
            ),
            (
                CheckinServiceError::Account("Token binding changed".into()),
                "account_error",
            ),
            (
                CheckinServiceError::Provider("Unsupported New API site".into()),
                "provider_error",
            ),
            (
                CheckinServiceError::Provider("Check redemption method and CDK credentials".into()),
                "provider_error",
            ),
            (
                CheckinServiceError::Crypto("Check the original device key".into()),
                "crypto_error",
            ),
            (
                CheckinServiceError::Network("New API connection failed".into()),
                "network_error",
            ),
            (
                CheckinServiceError::Api("Inconsistent check-in status".into()),
                "api_error",
            ),
        ] {
            assert_eq!(error.error_code(), code);
        }
        for (code, message) in [
            ("token_invalid", "Check the personal token and site user."),
            ("profile_denied", "Identity denied. Check profile:read."),
            (
                "wallet_read_denied",
                "Check-in status denied. Check wallet:read.",
            ),
            (
                "wallet_write_denied",
                "Check-in denied. Check wallet:write.",
            ),
            ("cf_blocked", "Complete verification on the site."),
            ("waf_blocked", "Complete verification on the site."),
            ("result_unknown", "Verify the check-in before retrying."),
            ("api_error", "No reliable site response."),
            ("api_error", "The site declined this operation."),
            ("api_error", "HTTP 401: Incomplete response."),
            ("api_error", "HTTP 403: Incomplete response."),
            ("api_error", "HTTP 404: Incomplete response."),
            ("api_error", "Check-in is unavailable on this site."),
            ("temporary", "Site temporarily unavailable."),
        ] {
            let error = CheckinServiceError::ProviderResponse {
                code,
                message: message.into(),
            };
            assert_eq!(error.error_code(), code);
        }
        assert_eq!(
            CheckinServiceError::Api("WAF challenge".into()).error_code(),
            "waf_blocked"
        );
        assert_eq!(
            CheckinServiceError::Api("Cloudflare challenge".into()).error_code(),
            "cf_blocked"
        );
    }

    #[test]
    fn balance_unit_messages_map_to_api_error() {
        use super::BalanceUnitError::*;
        for issue in [Unrecognized, Conflicting, Conversion] {
            assert_eq!(CheckinServiceError::from(issue).error_code(), "api_error");
        }
        for message in [
            "Unrecognized balance unit",
            "Conflicting balance units",
            "Unsupported quota conversion",
        ] {
            assert_eq!(
                CheckinServiceError::Api(message.into()).error_code(),
                "api_error"
            );
        }
    }

    #[test]
    fn missing_balance_fields_map_to_api_error() {
        let error = CheckinServiceError::Api(
            "无法解析余额响应，缺少 quota/used_quota/balance 字段。".into(),
        );
        assert_eq!(error.error_code(), "api_error");
    }

    #[test]
    fn api_waf_keywords_map_to_waf_blocked() {
        for msg in [
            "WAF challenge",
            "检测到 WAF 挑战页面（响应为 HTML）",
            "waf challenge detected",
        ] {
            assert_eq!(
                CheckinServiceError::Api(msg.into()).error_code(),
                "waf_blocked",
                "message: {msg}"
            );
        }
    }

    #[test]
    fn api_cloudflare_keywords_map_to_cf_blocked() {
        for msg in [
            "Cloudflare challenge",
            "Cloudflare challenge page",
            "missing cf_clearance cookie value",
            "cloudflare blocked the request",
        ] {
            assert_eq!(
                CheckinServiceError::Api(msg.into()).error_code(),
                "cf_blocked",
                "message: {msg}"
            );
        }
    }

    #[test]
    fn api_auth_keywords_map_to_cookie_expired() {
        for msg in [
            "HTTP 401: 签到失败",
            "HTTP 403 Forbidden",
            "HTTP 401: Incomplete response.",
            "HTTP 403: Incomplete response.",
            "Unauthorized request",
            "unauthorized",
            "cookie missing in request",
            "Cookie 无效",
            "token invalid",
            "session expired",
        ] {
            assert_eq!(
                CheckinServiceError::Api(msg.into()).error_code(),
                "cookie_expired",
                "message: {msg}"
            );
        }
    }

    #[test]
    fn api_without_keywords_maps_to_api_error() {
        assert_eq!(
            CheckinServiceError::Api("HTTP 404: Incomplete response.".into()).error_code(),
            "api_error"
        );
        assert_eq!(
            CheckinServiceError::Api("签到接口返回异常".into()).error_code(),
            "api_error"
        );
    }

    #[test]
    fn api_keyword_priority_is_waf_then_cloudflare_then_cookie() {
        // WAF 优先于 cookie：同时命中时归类为 waf_blocked
        assert_eq!(
            CheckinServiceError::Api("WAF 挑战导致 cookie 校验失败".into()).error_code(),
            "waf_blocked"
        );
        // Cloudflare 优先于 cookie/401
        assert_eq!(
            CheckinServiceError::Api("Cloudflare returned HTTP 403".into()).error_code(),
            "cf_blocked"
        );
        // WAF 优先于 Cloudflare
        assert_eq!(
            CheckinServiceError::Api("WAF/cloudflare mixed challenge".into()).error_code(),
            "waf_blocked"
        );
    }
}
