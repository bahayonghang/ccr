//! Shared interpretation of identity and business-level check-in responses.
use super::{CookieCredentials, is_cf_challenge, is_waf_challenge};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Evidence {
    Accepted,
    Denied,
    Credentials,
    Verification,
    Unknown,
}

impl Evidence {
    pub(super) fn failure(
        self,
        status: reqwest::StatusCode,
        message: &str,
        cookies: &super::HashMap<String, String>,
    ) -> super::CheckinServiceError {
        if self == Self::Verification {
            return super::CheckinServiceError::Api("Cloudflare verification required".into());
        }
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

// 采纳签到提示的每一层都要同时核对身份，不能让另一用户的统计清除待确认。
pub(super) fn response_user(json: &Value) -> super::Result<Option<String>> {
    let mut user = None;
    for id in response_levels(json)
        .into_iter()
        .flat_map(|object| [object.get("id"), object.get("user_id")])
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

// 用户令牌的签到状态位于 data.stats，不能只检查外层业务信号。
pub(super) fn response_levels(json: &Value) -> [&Value; 3] {
    [json, &json["data"], &json["data"]["stats"]]
}

// 解析、分类和展示使用同一组消息来源。不能让外层的普通提示遮住内层拒绝。
pub(super) fn response_messages(json: &Value) -> impl Iterator<Item = &str> {
    response_levels(json).into_iter().flat_map(|object| {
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

// 逐句识别明确的验证要求。通过提示中的验证名称不能和其他句子的 required 拼成挑战。
fn requires_verification(text: &str) -> bool {
    // 中英文紧邻时会被下方分词视作一个词，单独保留协议中的空令牌提示。
    if text.contains("turnstile令牌为空")
        || text.contains("验证失败")
        || text.contains("验证未通过")
        || [
            "需要验证",
            "需要人机验证",
            "请先验证",
            "请完成人机验证",
            "请先完成人机验证",
            "需完成人机验证",
        ]
        .iter()
        .any(|key| {
            text.match_indices(key)
                .any(|(i, _)| !text[..i].ends_with(['不', '无']))
        })
    {
        return true;
    }
    // 同时支持 verification_required 等状态码和带空格的文案。只匹配相邻完整词。
    let words: Vec<_> = text
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    for (index, &name) in words.iter().enumerate() {
        if !matches!(name, "turnstile" | "verification" | "captcha") {
            continue;
        }
        let before = &words[..index];
        let after = &words[index + 1..];
        if matches!(before, [.., "no"] | [.., "no", "turnstile"]) {
            continue;
        }
        if matches!(
            before,
            [.., "invalid" | "missing"]
                | [.., "please", "complete"]
                | [.., "please", "complete", "the"]
        ) || matches!(
            after,
            ["please", "complete", ..] | ["token", "is", "empty", ..] | ["令牌为空", ..]
        ) {
            return true;
        }
        let rest = match after {
            [
                "verification" | "validation" | "challenge" | "check" | "token",
                rest @ ..,
            ] => rest,
            _ => after,
        };
        let rest = match rest {
            ["is" | "has", rest @ ..] => rest,
            _ => rest,
        };
        if matches!(
            rest,
            ["failed" | "missing" | "invalid" | "error" | "required", ..]
        ) || after == ["challenge"]
        {
            return true;
        }
    }
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Refusal {
    Verification,
    Credentials,
    Denied,
}

pub(super) fn refusal(json: &Value) -> Option<Refusal> {
    // 只读响应控制字段，不把账户名、余额单位等用户数据当作错误。
    let fields = response_levels(json)
        .into_iter()
        .flat_map(|object| std::iter::once(object).chain(object.get("error")));
    let mut denied = false;
    let mut credentials = false;
    for object in fields.clone() {
        match number(&object["code"]) {
            Some(401 | 403) => credentials = true,
            Some(400 | 404 | 405 | 409 | 422) => denied = true,
            _ => {}
        }
    }
    let messages = fields.flat_map(|object| {
        MESSAGE_KEYS
            .into_iter()
            .chain(["code", "status"])
            .filter_map(move |key| object.get(key)?.as_str())
    });
    for message in json.as_str().into_iter().chain(messages) {
        let message = message.trim().to_ascii_lowercase();
        // 同一条提示也可能同时说明验证通过和权限不足，分句核对独立的拒绝信号。
        for clause in message
            .split([';', '；', '.', '。', '!', '！', '?', '？', '\n'])
            .flat_map(|clause| clause.split(" but "))
        {
            // 保留「Turnstile, please complete」这种名称和要求间的逗号。
            if requires_verification(clause) {
                return Some(Refusal::Verification);
            }
            for text in clause.split([',', '，']).map(str::trim) {
                let rejection = rejection(text);
                credentials |= matches!(
                    text,
                    "access_token_expired"
                        | "auth_unauthorized"
                        | "auth_token_expired"
                        | "access_token_legacy_retired"
                ) || rejection == Some(Evidence::Credentials);
                denied |= matches!(
                    text,
                    "access_token_scope_denied"
                        | "insufficient permissions"
                        | "auth_origin_forbidden"
                        | "checkin_disabled"
                        | "check-in feature is not enabled"
                        | "签到功能未启用"
                ) || text.contains("权限不足")
                    || text.contains("没有权限")
                    || text.starts_with("permission denied:")
                    || text.starts_with("access denied:")
                    || rejection == Some(Evidence::Denied);
            }
        }
    }
    if credentials {
        Some(Refusal::Credentials)
    } else {
        denied.then_some(Refusal::Denied)
    }
}

// 预查和余额读取均未提交签到，直接报告拒绝原因。
pub(super) fn read_denial(
    status: reqwest::StatusCode,
    json: &Value,
    cookies: &super::HashMap<String, String>,
) -> Option<super::CheckinServiceError> {
    // 沿用统一脱敏路径，保留 HTTP 状态和明确的拒绝提示。不把整段响应写入流水。
    let decision = match refusal(json)? {
        Refusal::Verification => Evidence::Verification,
        Refusal::Credentials => Evidence::Credentials,
        Refusal::Denied if matches!(status.as_u16(), 401 | 403) => Evidence::Credentials,
        Refusal::Denied => Evidence::Denied,
    };
    let message = response_messages(json)
        .find(|m| matches!(rejection(m), Some(Evidence::Denied | Evidence::Credentials)))
        .unwrap_or("User information denied");
    Some(decision.failure(status, message, cookies))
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
    for (depth, object) in response_levels(json).into_iter().enumerate() {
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
                    Value::Number(_) if depth == 1 => {}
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
    // 正常包络可能夹带验证要求或权限拒绝。即使其他字段肯定，也不能据此确认身份或记成功。
    // 仅 code=200 和明确的凭据失效同时出现时，仍给出凭据修复提示。
    if let Some(refusal) = refusal(json) {
        if affirmative || nested_success {
            return Evidence::Unknown;
        }
        if refusal == Refusal::Credentials || denied == Some(Evidence::Credentials) {
            return Evidence::Credentials;
        }
        if status.is_success()
            && matches!(number(&json["code"]), Some(0 | 200))
            && !super::explicitly_denied(json)
            && number(&json["ret"]) != Some(0)
        {
            return Evidence::Unknown;
        }
        if refusal == Refusal::Verification && denied == Some(Evidence::Denied) {
            return Evidence::Verification;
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
