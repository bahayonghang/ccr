//! Daily and per-attempt status copy for the account list, results and history.
use super::*;
use ccr_checkin::record_manager::AccountDay;
use gpui_kit::component::IconName;

pub(super) fn label(status: AccountDay, cx: &App) -> &'static str {
    match status {
        AccountDay::Unknown => text(cx, "Unknown", "未知"),
        AccountDay::NoRecord => text(cx, "Not checked in", "待签到"),
        AccountDay::Completed => text(cx, "Completed", "已完成"),
        AccountDay::Failed => text(cx, "Failed", "失败"),
        AccountDay::Temporary => text(cx, "Temporary failure", "临时失败"),
        AccountDay::PendingConfirmation => text(cx, "Needs confirmation", "待确认"),
        AccountDay::Credentials => text(cx, "Credentials expired", "凭据失效"),
        AccountDay::Verification => text(cx, "Verification required", "需验证"),
        AccountDay::Skipped => text(cx, "Skipped", "已跳过"),
        AccountDay::Unsupported => text(cx, "Unsupported", "不支持"),
        AccountDay::Disabled => text(cx, "Disabled", "已停用"),
    }
}

pub(super) fn icon(day: AccountDay) -> IconName {
    match day {
        AccountDay::Credentials
        | AccountDay::Failed
        | AccountDay::Temporary
        | AccountDay::Verification
        | AccountDay::PendingConfirmation => IconName::TriangleAlert,
        AccountDay::Completed => IconName::Check,
        _ => IconName::Info,
    }
}

pub(super) fn tone(day: AccountDay) -> theme::Tone {
    match day {
        AccountDay::Completed => theme::Tone::Success,
        AccountDay::Failed | AccountDay::Credentials => theme::Tone::Danger,
        AccountDay::Temporary | AccountDay::Verification | AccountDay::PendingConfirmation => {
            theme::Tone::Warning
        }
        AccountDay::NoRecord | AccountDay::Unknown => theme::Tone::Info,
        AccountDay::Skipped | AccountDay::Unsupported | AccountDay::Disabled => {
            theme::Tone::Neutral
        }
    }
}

pub(super) fn advice(code: Option<&str>, cx: &App) -> Option<&'static str> {
    Some(match code? {
        "attempt_changed" => text(
            cx,
            "Account or result changed. Reload before deciding whether to retry.",
            "账户或结果已变更，请重新读取并核对后再决定是否重试。",
        ),
        "balance_refresh_failed" => text(cx, "Balance refresh failed", "余额刷新失败"),
        "result_unknown" | "unknown" | "unconfirmed" => text(
            cx,
            "Check the site. Verification only reads the status.",
            "请到站点确认。核实状态只会读取结果。",
        ),
        "temporary" => text(
            cx,
            "No check-in was submitted. Try again later.",
            "尚未提交签到，请稍后重试。",
        ),
        "profile_denied" => text(cx, "Check profile:read.", "请核对 profile:read 权限。"),
        "wallet_read_denied" => text(
            cx,
            "Check wallet:read and the site's check-in setting.",
            "请核对 wallet:read 和站点签到开关。",
        ),
        "wallet_write_denied" => text(
            cx,
            "Check wallet:write and site verification.",
            "请核对 wallet:write 和站点验证要求。",
        ),
        "token_invalid" => text(
            cx,
            "Replace the expired or invalid personal token.",
            "请替换失效或无效的用户令牌。",
        ),
        "cookie_expired" => text(
            cx,
            "Check the credentials for this account.",
            "请核对此账户的凭据。",
        ),
        "cf_blocked" | "waf_blocked" => text(
            cx,
            "Complete verification on the site.",
            "请到站点完成人工验证。",
        ),
        "account_disabled" => text(cx, "Enable the account first.", "请先启用账户。"),
        "stopped" => text(cx, "Stopped before submission.", "提交前已停止。"),
        "policy_changed" => text(
            cx,
            "The schedule or today's status changed.",
            "策略或今日状态已变化。",
        ),
        "provider_disabled" => text(cx, "Enable the provider first.", "请先启用提供商。"),
        "provider_unsupported" => text(
            cx,
            "Check the provider's check-in support.",
            "请核对站点是否支持签到。",
        ),
        "in_progress" => text(
            cx,
            "Check-in in progress. Wait for the result.",
            "签到进行中，请等候结果。",
        ),
        "day_changed" | "not_pending" => {
            text(cx, "Read today's status again.", "请重新读取今日状态。")
        }
        "api_error" => text(
            cx,
            "Check the provider's response before trying again.",
            "请先核对站点返回的原因。",
        ),
        _ => return None,
    })
}

pub(super) fn summary(
    cx: &App,
    eligible: usize,
    done: usize,
    failed: usize,
    uncertain: usize,
    skipped: usize,
) -> String {
    if eligible == 0 {
        return text(
            cx,
            "No enabled accounts support check-in.",
            "没有支持签到的启用账户。",
        )
        .into();
    }
    let pending = eligible - done - failed - uncertain - skipped;
    let details = breakdown(cx, pending, uncertain, failed, skipped);
    if is_chinese(cx) {
        format!("今日 · 可签到 {eligible} · 已签到 {done} · {details}")
    } else {
        format!("Today · {eligible} eligible · {done} checked in · {details}")
    }
}

pub(super) fn breakdown(
    cx: &App,
    pending: usize,
    uncertain: usize,
    failed: usize,
    skipped: usize,
) -> String {
    if is_chinese(cx) {
        format!("待签到 {pending} · 待确认 {uncertain} · 失败 {failed} · 跳过 {skipped}")
    } else {
        format!("{pending} pending · {uncertain} to verify · {failed} failed · {skipped} skipped")
    }
}
