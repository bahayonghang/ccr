//! Shared interpretation of identity and business-level check-in responses.
use super::{CookieCredentials, is_cf_challenge, is_waf_challenge};
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Evidence {
    Accepted,
    Denied,
    Unknown,
}

fn number(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

// 用户信息可平铺或放在 data 内。有多个标识时必须相互一致，且匹配本次请求。
pub(super) fn matching_user(json: &Value, credentials: &CookieCredentials) -> bool {
    let mut expected = credentials
        .has_api_user()
        .then(|| credentials.api_user.clone());
    for id in [json.get("id"), json["data"].get("id")]
        .into_iter()
        .flatten()
    {
        let actual = match id {
            Value::String(s) if !s.trim().is_empty() && s != "0" => s.to_owned(),
            Value::Number(n) if n.as_u64().is_some_and(|id| id > 0) => n.to_string(),
            _ => return false,
        };
        if expected.get_or_insert_with(|| actual.clone()) != &actual {
            return false;
        }
    }
    true
}

// 外层提供业务成功证据。内层用户信息也可能携带拒绝、错误或超时代码。
// 未识别的状态在预查时不授权写入，提交后不能据此清除待确认。
pub(super) fn evidence(json: &Value, duplicate: bool) -> Evidence {
    let affirmative = duplicate || json["success"] == true || json["status"] == "success";
    let mut denied = false;
    for (depth, object) in std::iter::once(json).chain(json.get("data")).enumerate() {
        let mut rejected = false;
        if let Some(ret) = object.get("ret") {
            match number(ret) {
                Some(1) => {}
                Some(0) => rejected = true,
                _ => return Evidence::Unknown,
            }
        }
        if let Some(code) = object.get("code") {
            match number(code) {
                Some(0 | 200) => {}
                Some(400 | 401 | 403 | 404 | 405 | 409 | 422) => rejected = true,
                _ => return Evidence::Unknown,
            }
        }
        if object.get("success").is_some_and(|v| !v.is_boolean())
            || object
                .get("error")
                .is_some_and(|v| !v.is_null() && v != false && v != "" && v != 0)
        {
            return Evidence::Unknown;
        }
        // 只有明确的重复签到提示能解释外层 success=false，不能抵消内层拒绝。
        rejected |= (object["success"] == false && (!duplicate || depth != 0))
            || object["status"] == false
            || object["status"].as_str().is_some_and(|s| {
                matches!(
                    s.to_ascii_lowercase().as_str(),
                    "failed" | "failure" | "error" | "denied" | "unauthorized" | "forbidden"
                )
            });
        if depth == 1 && rejected {
            return Evidence::Unknown;
        }
        denied |= rejected;
    }
    if denied {
        return if affirmative {
            Evidence::Unknown
        } else {
            Evidence::Denied
        };
    }
    if affirmative || json.get("ret").is_some() || json.get("code").is_some() {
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
            && matching_user(&json, credentials)
            && evidence(&json, false) == Evidence::Accepted
            && (!credentials.has_api_user() || credentials.api_user == id.to_string()))
        .then_some(id)
    }
}
