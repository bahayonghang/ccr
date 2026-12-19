//! Daily and per-attempt status copy for the account list, results and history.
use super::catalog_drawer::{dialect_key, dialect_label, origin_meta, probe_status_meta};
use super::*;
use crate::runtime::checkin::{CheckinProviderRow, OperationState};
use ccr_checkin::builtin_providers::get_builtin_provider_by_id;
use ccr_checkin::catalog_probe::CatalogProbeStatus;
use ccr_checkin::catalog_sync::CatalogEntryOrigin;
use ccr_checkin::protocol::Capability;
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
    let pending = eligible
        .saturating_sub(done)
        .saturating_sub(failed)
        .saturating_sub(uncertain)
        .saturating_sub(skipped);
    let details = breakdown(cx, pending, uncertain, failed, skipped);
    if is_chinese(cx) {
        format!("今日 · 可签到 {eligible} · 已签到 {done} · {details}")
    } else {
        format!("Today · {eligible} eligible · {done} checked in · {details}")
    }
}

/// Normalized dialect and provenance metadata shared by account rows and provider cards.
pub(super) struct ProviderMeta {
    pub(super) dialect_label: &'static str,
    pub(super) origin_label: &'static str,
    pub(super) origin_tooltip: &'static str,
    pub(super) origin_icon: IconName,
    pub(super) origin_tone: theme::Tone,
    pub(super) probe_label: Option<String>,
    pub(super) probe_icon: IconName,
    pub(super) probe_tone: theme::Tone,
    pub(super) probe_tooltip: Option<String>,
    pub(super) measured: Option<bool>,
    pub(super) known_issue: bool,
    pub(super) primary_source_label: String,
    pub(super) primary_source_tooltip: String,
    pub(super) primary_source_icon: IconName,
    pub(super) primary_source_tone: theme::Tone,
}

/// Non-interactive neutral status tag displaying a protocol dialect icon and label.
pub(super) fn dialect_tag(
    id: impl Into<gpui_kit::ElementId>,
    label: &'static str,
    cx: &App,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    use gpui_kit::component::ActiveTheme;
    let colors = theme::tone_colors(theme::Tone::Neutral, cx.theme().mode);
    div()
        .id(id)
        .role(gpui_kit::Role::Label)
        .aria_label(label)
        .flex_shrink_0()
        .h(theme::text_size(theme::TAG_HEIGHT))
        .flex()
        .items_center()
        .gap(px(theme::SELECTION_RADIUS))
        .px(px(theme::CONTROL_GAP))
        .rounded(px(theme::SELECTION_RADIUS))
        .border_1()
        .border_color(colors.edge)
        .bg(colors.fill)
        .text_color(colors.ink)
        .text_size(theme::text_size(theme::META_SIZE))
        .font_weight(gpui_kit::FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(
            gpui_kit::component::Icon::new(gpui_kit::assets::IconName::GitBranch)
                .size(px(theme::META_SIZE))
                .text_color(colors.ink),
        )
        .child(label)
}

fn origin_claim_meta(
    origin: Option<CatalogEntryOrigin>,
    cx: &App,
) -> (&'static str, &'static str, IconName, theme::Tone) {
    match origin {
        Some(CatalogEntryOrigin::CustomCache) => (
            text(cx, "Custom cache", "自定义缓存"),
            text(
                cx,
                "Declared by a custom HTTPS catalog source cache. Not locally verified.",
                "来自自定义 HTTPS 目录源缓存的声明，不代表本机已实测。",
            ),
            IconName::Settings2,
            theme::Tone::Info,
        ),
        Some(CatalogEntryOrigin::OfficialCache) => (
            text(cx, "Official cache", "官方缓存"),
            text(
                cx,
                "Declared by the official community catalog cache. Not locally verified.",
                "来自官方托管社区目录缓存的声明，不代表本机已实测。",
            ),
            IconName::Globe,
            theme::Tone::Info,
        ),
        Some(CatalogEntryOrigin::Builtin | CatalogEntryOrigin::Local) => (
            text(cx, "Catalog claim", "目录声明"),
            text(
                cx,
                "Declared by the built-in catalog. Not locally verified.",
                "来自内置目录的声明，不代表本机已实测。",
            ),
            IconName::Info,
            theme::Tone::Neutral,
        ),
        None => (
            text(cx, "Custom", "自定义"),
            text(
                cx,
                "Manually configured provider without a catalog declaration.",
                "手动配置的提供商，无目录声明。",
            ),
            IconName::Info,
            theme::Tone::Neutral,
        ),
    }
}

/// Resolve honest dialect and status provenance for a configured provider row.
pub(super) fn provider_meta(
    provider: &CheckinProviderRow,
    directory: &catalog::Directory,
    operation: &OperationState,
    cx: &App,
) -> ProviderMeta {
    let catalog_item = provider.builtin_id.as_deref().and_then(|id| {
        directory
            .catalog_items()
            .iter()
            .find(|item| item.provider.id == id)
    });
    let fallback_builtin = if catalog_item.is_none() {
        provider
            .builtin_id
            .as_deref()
            .and_then(get_builtin_provider_by_id)
    } else {
        None
    };
    let builtin_ref = catalog_item
        .map(|item| &item.provider)
        .or(fallback_builtin.as_ref());

    let d_key = builtin_ref.map_or("unspecified", dialect_key);
    let d_label = dialect_label(d_key, cx);
    let origin = catalog_item.map(|item| item.origin).or_else(|| {
        fallback_builtin
            .as_ref()
            .map(|_| CatalogEntryOrigin::Builtin)
    });
    let (origin_label, origin_tooltip, origin_icon, origin_tone) = origin_claim_meta(origin, cx);

    let caps = operation.provider_status(&provider.target);
    let known_issue =
        builtin_ref.is_some_and(|b| b.checkin_bugged) || caps.checkin == Capability::KnownIssue;
    let measured = if caps.identity == Capability::Verified || caps.checkin == Capability::Verified
    {
        Some(true)
    } else if caps.identity == Capability::Failed || caps.checkin == Capability::Failed {
        Some(false)
    } else {
        None
    };

    let probe = provider
        .builtin_id
        .as_deref()
        .map(|id| directory.probe_result(id));
    let (probe_label, probe_icon, probe_tone, probe_tooltip) = match probe {
        Some(ref result) if result.status != CatalogProbeStatus::Unchecked => {
            let (raw_label, tone, icon) = probe_status_meta(result.status, cx);
            let label = if is_chinese(cx) {
                format!("本机探活 · {raw_label}")
            } else {
                format!("Probed · {raw_label}")
            };
            let tip = catalog::probe_tooltip_text(result, cx);
            (Some(label), icon, tone, Some(tip))
        }
        _ => (None, IconName::Info, theme::Tone::Neutral, None),
    };

    let (primary_source_label, primary_source_tooltip, primary_source_icon, primary_source_tone) =
        if known_issue {
            (
                text(cx, "Known issue", "已知异常").to_owned(),
                text(
                    cx,
                    "Catalog or protocol reports a known check-in issue.",
                    "目录或协议报告该站点存在已知签到异常。",
                )
                .to_owned(),
                IconName::TriangleAlert,
                theme::Tone::Warning,
            )
        } else if measured == Some(true) {
            (
                text(cx, "Verified", "实测成功").to_owned(),
                text(
                    cx,
                    "Verified by a live request during this session.",
                    "本次运行期间已通过实时请求实测成功。",
                )
                .to_owned(),
                IconName::Check,
                theme::Tone::Success,
            )
        } else if measured == Some(false) {
            (
                text(cx, "Test failed", "实测失败").to_owned(),
                text(
                    cx,
                    "A live request failed during this session.",
                    "本次运行期间实时请求实测失败。",
                )
                .to_owned(),
                IconName::CircleAlert,
                theme::Tone::Danger,
            )
        } else if let Some(ref p_label) = probe_label {
            (
                p_label.clone(),
                probe_tooltip.clone().unwrap_or_else(|| p_label.clone()),
                probe_icon.clone(),
                probe_tone,
            )
        } else {
            let (full_origin_tip, _, _) = origin.map(|o| origin_meta(o, cx)).unwrap_or((
                origin_label,
                theme::Tone::Neutral,
                IconName::Info,
            ));
            let tip = if origin.is_some() {
                format!("{origin_tooltip} ({full_origin_tip})")
            } else {
                origin_tooltip.to_owned()
            };
            (
                origin_label.to_owned(),
                tip,
                origin_icon.clone(),
                origin_tone,
            )
        };

    ProviderMeta {
        dialect_label: d_label,
        origin_label,
        origin_tooltip,
        origin_icon,
        origin_tone,
        probe_label,
        probe_icon,
        probe_tone,
        probe_tooltip,
        measured,
        known_issue,
        primary_source_label,
        primary_source_tooltip,
        primary_source_icon,
        primary_source_tone,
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
