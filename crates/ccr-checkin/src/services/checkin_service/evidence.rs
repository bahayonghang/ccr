//! Shared interpretation of identity and business-level check-in responses.
use super::{CookieCredentials, is_cf_challenge, is_waf_challenge};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Evidence {
    Accepted,
    Denied,
    Credentials,
    Unknown,
}

impl Evidence {
    pub(super) fn failure(
        self,
        status: reqwest::StatusCode,
        message: &str,
        cookies: &super::HashMap<String, String>,
    ) -> super::CheckinServiceError {
        let mut error = super::provider_response_error(status, message, cookies);
        if self == Self::Credentials
            && let super::CheckinServiceError::ProviderResponse { code, .. } = &mut error
        {
            *code = "cookie_expired";
        }
        error
    }
}

fn number(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

// 用户信息可平铺或放在 data 内。有多个标识时必须相互一致，且匹配本次请求。
pub(super) fn response_user(json: &Value) -> super::Result<Option<String>> {
    let mut user = None;
    for id in [json.get("id"), json["data"].get("id")]
        .into_iter()
        .flatten()
    {
        let actual = match id {
            Value::String(s) if !s.trim().is_empty() && s != "0" => s.to_owned(),
            Value::Number(n) if n.as_u64().is_some_and(|id| id > 0) => n.to_string(),
            _ => return Err(super::CheckinServiceError::InvalidCredentials),
        };
        if user.as_ref().is_some_and(|prior| prior != &actual) {
            return Err(super::CheckinServiceError::InvalidCredentials);
        }
        user = Some(actual);
    }
    Ok(user)
}

const MESSAGE_KEYS: [&str; 4] = ["message", "msg", "data", "error"];

// 解析、分类和展示使用同一组消息来源。不能让外层的普通提示遮住内层拒绝。
pub(super) fn response_messages(json: &Value) -> impl Iterator<Item = &str> {
    std::iter::once(json)
        .chain(json.get("data"))
        .flat_map(|object| {
            MESSAGE_KEYS
                .into_iter()
                .filter_map(move |key| object.get(key)?.as_str())
        })
}

pub(super) fn response_message(json: &Value) -> Option<&str> {
    response_messages(json)
        .find(|message| rejection(message).is_some())
        .or_else(|| response_messages(json).next())
}

// 只识别明确的错误语句。普通提示、奖励文案不能单独判定请求成功或失败。
fn rejection(text: &str) -> Option<Evidence> {
    if crate::core::error::is_auth_denial(text) {
        return Some(Evidence::Credentials);
    }
    match text
        .trim()
        .trim_end_matches(['!', '.', '！', '。'])
        .to_ascii_lowercase()
        .as_str()
    {
        "failed" | "failure" | "error" | "denied" | "permission denied" | "access denied" => {
            Some(Evidence::Denied)
        }
        "timeout" | "gateway timeout" | "request timeout" | "timed out" | "请求超时" => {
            Some(Evidence::Unknown)
        }
        _ => None,
    }
}

// 预查还没提交，网关状态不能盖过明确的凭据或权限拒绝。提交后的同类响应仍待确认。
pub(super) fn preflight_denial(json: &Value, body: &str) -> Option<super::CheckinServiceError> {
    // 只读响应控制字段，不把账户名、余额单位等用户数据当作错误。原文不进流水。
    let fields = [json, &json["data"], &json["data"]["stats"], &json["error"]];
    let mut denied = false;
    let mut credentials = false;
    for object in fields {
        match number(&object["code"]) {
            Some(401 | 403) => credentials = true,
            Some(400 | 404 | 405 | 409 | 422) => denied = true,
            _ => {}
        }
    }
    let messages = fields.into_iter().flat_map(|object| {
        MESSAGE_KEYS
            .into_iter()
            .chain(["code", "status"])
            .filter_map(move |key| object.get(key)?.as_str())
    });
    for message in json
        .as_str()
        .or_else(|| json.is_null().then_some(body))
        .into_iter()
        .chain(messages)
    {
        let text = message.trim().to_ascii_lowercase();
        if text.contains("turnstile")
            || text.contains("verification required")
            || text.contains("人机验证")
            || text.contains("需要验证")
        {
            return Some(super::CheckinServiceError::Api(
                "Cloudflare verification required".into(),
            ));
        }
        let rejection = rejection(&text);
        credentials |= matches!(
            text.as_str(),
            "access_token_expired"
                | "auth_unauthorized"
                | "auth_token_expired"
                | "access_token_legacy_retired"
        ) || rejection == Some(Evidence::Credentials);
        denied |= matches!(
            text.as_str(),
            "access_token_scope_denied" | "insufficient permissions"
        ) || text.contains("权限不足")
            || text.contains("没有权限")
            || rejection == Some(Evidence::Denied);
    }
    (denied || credentials).then(|| super::CheckinServiceError::ProviderResponse {
        code: if credentials {
            "cookie_expired"
        } else {
            "api_error"
        },
        message: "User information denied".into(),
    })
}

// HTTP 与外层业务字段共同判定。code=200 只能表示正常返回，不能抵消明确的拒绝。
// 同时出现肯定和拒绝、超时或无效状态时，预查不得授权，提交后保留待确认。
pub(super) fn evidence(status: reqwest::StatusCode, json: &Value, duplicate: bool) -> Evidence {
    if status.is_server_error() || status.is_redirection() || matches!(status.as_u16(), 408 | 429) {
        return Evidence::Unknown;
    }
    let mut denied = matches!(status.as_u16(), 401 | 403).then_some(Evidence::Credentials);
    let mut affirmative = duplicate;
    let mut nested_success = false;
    for (depth, object) in std::iter::once(json).chain(json.get("data")).enumerate() {
        let mut accepted = false;
        let mut refused = false;
        if let Some(ret) = object.get("ret") {
            match number(ret) {
                Some(1) => accepted = true,
                Some(0) => refused = true,
                _ => return Evidence::Unknown,
            }
        }
        if let Some(code) = object.get("code") {
            match number(code) {
                Some(0 | 200) => {}
                Some(401 | 403) => denied = Some(Evidence::Credentials),
                Some(400 | 404 | 405 | 409 | 422) => refused = true,
                _ => return Evidence::Unknown,
            }
        }
        if let Some(success) = object.get("success") {
            match success.as_bool() {
                Some(true) => accepted = true,
                // 只有明确的重复签到提示能解释外层 success=false。
                Some(false) => refused |= !duplicate || depth != 0,
                None => return Evidence::Unknown,
            }
        }
        for key in std::iter::once("status").chain(MESSAGE_KEYS) {
            let Some(value) = object.get(key) else {
                continue;
            };
            match value.as_str().and_then(rejection) {
                Some(Evidence::Credentials) => denied = Some(Evidence::Credentials),
                Some(Evidence::Denied) => refused = true,
                Some(_) => return Evidence::Unknown,
                None if key == "status" => match value {
                    Value::String(s) if s == "success" => accepted = true,
                    Value::Bool(false) => refused = true,
                    Value::Bool(true) => {}
                    // 用户对象里的数字状态是账户元数据，不代表签到成功。
                    Value::Number(_) if depth != 0 => {}
                    _ => return Evidence::Unknown,
                },
                None if key == "error"
                    && !value.is_null()
                    && value != false
                    && value != ""
                    && value != 0 =>
                {
                    return Evidence::Unknown;
                }
                None => {}
            }
        }
        if depth == 0 {
            affirmative |= accepted;
        } else {
            nested_success |= accepted;
            if refused {
                return Evidence::Unknown;
            }
        }
        if refused {
            denied.get_or_insert(Evidence::Denied);
        }
    }
    if let Some(reason) = denied {
        return if affirmative || nested_success {
            Evidence::Unknown
        } else {
            reason
        };
    }
    if duplicate || (status.is_success() && (affirmative || json.get("code").is_some())) {
        Evidence::Accepted
    } else {
        Evidence::Unknown
    }
}

impl super::CheckinService {
    // 开户及连接测试都要求可展示的明确用户 ID。挑战页、余额样本和拒绝响应均不确认身份。
    pub(super) fn confirmed_user(
        status: reqwest::StatusCode,
        body: &str,
        credentials: &CookieCredentials,
    ) -> Option<u64> {
        if !status.is_success() || is_waf_challenge(body) || is_cf_challenge(status, body) {
            return None;
        }
        let json = serde_json::from_str::<Value>(body).ok()?;
        let id = number(&json["data"]["id"])?;
        (id > 0
            && json["success"] == true
            && response_user(&json).is_ok()
            && evidence(status, &json, false) == Evidence::Accepted
            && (!credentials.has_api_user() || credentials.api_user == id.to_string()))
        .then_some(id)
    }
}
