//! Provider catalog metadata projection, multi-dimensional search helpers, and detail drawer.
//!
//! 抽屉保持无阴影、实色 `sheet-solid` 阅读面，并与 `modal_frame` 共用相同的遮罩与 Esc 关闭语义。
use super::catalog::{MergedCatalogItem, Site};
use super::*;
use crate::{
    runtime::checkin::CheckinData,
    shell::{badge, flat_tooltip},
    theme::{self, Tone},
};
use ccr_checkin::builtin_providers::{
    BuiltinProvider, CDK, CatalogProviderEntry, NEW_API_LEGACY, NEW_API_V1, SELF_AUTO, SUB2API,
    VELOERA, WONG, get_catalog_entry_by_id,
};
use ccr_checkin::catalog_probe::{CatalogProbeResult, CatalogProbeStatus, CatalogProbeTarget};
use ccr_checkin::catalog_sync::CatalogEntryOrigin;
use ccr_checkin::services::checkin_service::redact_provider_feedback;
use gpui_kit::MouseButton;
use gpui_kit::component::{ActiveTheme, FocusTrapElement, Icon, IconName};
use gpui_kit::prelude::FluentBuilder;

/// Canonical dialect key used for filtering and display (falls back to `"unspecified"`).
pub(super) fn dialect_key(p: &BuiltinProvider) -> &'static str {
    match p.dialect.as_deref() {
        Some(NEW_API_V1) => NEW_API_V1,
        Some(NEW_API_LEGACY) => NEW_API_LEGACY,
        Some(VELOERA) => VELOERA,
        Some(WONG) => WONG,
        Some(SUB2API) => SUB2API,
        Some(SELF_AUTO) => SELF_AUTO,
        Some(CDK) => CDK,
        _ => "unspecified",
    }
}

/// Human-readable label for a canonical dialect key.
pub(super) fn dialect_label(key: &str, cx: &App) -> &'static str {
    match key {
        NEW_API_V1 => "New API v1",
        NEW_API_LEGACY => text(cx, "New API legacy", "New API 兼容"),
        VELOERA => "Veloera",
        WONG => "Wong",
        SUB2API => "Sub2API",
        SELF_AUTO => text(cx, "Self-auto", "查询自签"),
        CDK => "CDK",
        _ => text(cx, "Unspecified", "未标注"),
    }
}

/// Display text, tone, and icon for a catalog entry's maintenance status.
pub(super) fn maintenance_meta(status: Option<&str>, cx: &App) -> (&'static str, Tone, IconName) {
    match status {
        Some("active") => (text(cx, "Active", "正常"), Tone::Success, IconName::Check),
        Some("degraded") => (
            text(cx, "Degraded", "状态降级"),
            Tone::Warning,
            IconName::TriangleAlert,
        ),
        Some("maintenance") => (
            text(cx, "Maintenance", "维护暂停"),
            Tone::Warning,
            IconName::TriangleAlert,
        ),
        Some("migrated") => (text(cx, "Migrated", "已迁移"), Tone::Info, IconName::Info),
        _ => (
            text(cx, "Unspecified", "未标注"),
            Tone::Neutral,
            IconName::Info,
        ),
    }
}

/// Case-insensitive search matching name, domain, aliases, tags, and description.
pub(super) fn matches_search(p: &BuiltinProvider, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    p.name.to_lowercase().contains(query)
        || p.domain.to_lowercase().contains(query)
        || p.description.to_lowercase().contains(query)
        || p.aliases
            .as_ref()
            .is_some_and(|list| list.iter().any(|item| item.to_lowercase().contains(query)))
        || p.tags
            .as_ref()
            .is_some_and(|list| list.iter().any(|item| item.to_lowercase().contains(query)))
}

/// Count saved accounts linked to a local provider row ID.
pub(super) fn account_count(data: Option<&CheckinData>, provider_id: &str) -> usize {
    data.map_or(0, |d| {
        d.accounts
            .iter()
            .filter(|row| row.provider_id == provider_id)
            .count()
    })
}

/// Concise, non-redundant local configuration status including linked account count.
pub(super) fn local_status(site: &Site<'_>, accounts: usize, cx: &App) -> (String, Tone, IconName) {
    match site {
        Site::New => (
            text(cx, "Not added", "未添加").to_owned(),
            Tone::Neutral,
            IconName::Info,
        ),
        Site::Configured(_) => {
            let label = if is_chinese(cx) {
                format!("已配置 · {accounts} 个账户")
            } else {
                format!(
                    "Configured · {accounts} account{}",
                    if accounts == 1 { "" } else { "s" }
                )
            };
            (label, Tone::Success, IconName::Check)
        }
        Site::Review {
            duplicate: true, ..
        } => (
            text(cx, "Multiple saved providers", "存在多个已保存提供商").to_owned(),
            Tone::Warning,
            IconName::TriangleAlert,
        ),
        Site::Review { .. } => (
            text(cx, "Review saved address", "需核对已保存地址").to_owned(),
            Tone::Warning,
            IconName::TriangleAlert,
        ),
    }
}

/// Concise verification requirement label for cards and tables (empty when none required).
pub(super) fn verification_badge(
    p: &BuiltinProvider,
    cx: &App,
) -> Option<(&'static str, &'static str)> {
    if p.requires_waf_bypass && p.requires_cf_clearance {
        Some((
            text(cx, "WAF + CF", "WAF + CF"),
            text(
                cx,
                "Requires WAF and Cloudflare verification",
                "需要 WAF 与 Cloudflare 人工验证",
            ),
        ))
    } else if p.requires_waf_bypass {
        Some((
            "WAF",
            text(cx, "Requires WAF verification", "需要 WAF 人工验证"),
        ))
    } else if p.requires_cf_clearance {
        Some((
            "Cloudflare",
            text(
                cx,
                "Requires Cloudflare verification",
                "需要 Cloudflare 人工验证",
            ),
        ))
    } else {
        None
    }
}

/// Display text, tone, and icon for the four-state read-only liveness probe.
pub(super) fn probe_status_meta(
    status: CatalogProbeStatus,
    cx: &App,
) -> (&'static str, Tone, IconName) {
    match status {
        CatalogProbeStatus::Online => (text(cx, "Online", "在线"), Tone::Success, IconName::Check),
        CatalogProbeStatus::NeedsManualVerification => (
            text(cx, "Needs verification", "需人工验证"),
            Tone::Warning,
            IconName::TriangleAlert,
        ),
        CatalogProbeStatus::Unreachable => (
            text(cx, "Unreachable", "不可达"),
            Tone::Danger,
            IconName::CircleAlert,
        ),
        CatalogProbeStatus::Unchecked => (
            text(cx, "Unchecked", "未检测"),
            Tone::Neutral,
            IconName::Info,
        ),
    }
}

/// Display label, tone, and icon describing which layered source supplied an entry.
pub(super) fn origin_meta(origin: CatalogEntryOrigin, cx: &App) -> (&'static str, Tone, IconName) {
    match origin {
        CatalogEntryOrigin::Local => (
            text(cx, "Local configured", "本地已配置"),
            Tone::Success,
            IconName::Check,
        ),
        CatalogEntryOrigin::CustomCache => (
            text(cx, "Custom source cache", "自定义源缓存"),
            Tone::Info,
            IconName::Settings2,
        ),
        CatalogEntryOrigin::OfficialCache => (
            text(cx, "Official source cache", "官方源缓存"),
            Tone::Info,
            IconName::Globe,
        ),
        CatalogEntryOrigin::Builtin => (
            text(cx, "Built-in catalog", "内置目录"),
            Tone::Neutral,
            IconName::Info,
        ),
    }
}

/// Format an RFC3339 timestamp concisely in UTC, falling back to redacted original text.
pub(super) fn format_catalog_timestamp(raw: &str) -> String {
    if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(raw) {
        return parsed
            .with_timezone(&chrono::Utc)
            .format("%Y-%m-%d %H:%M:%S UTC")
            .to_string();
    }
    redact_provider_feedback(raw)
}

/// Runtime snapshot of a site's read-only catalog liveness probe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ProbeState {
    pub(super) result: CatalogProbeResult,
    pub(super) probing: bool,
}

fn kv_row(
    id: &'static str,
    label: &'static str,
    value: String,
    mono: bool,
    cx: &App,
) -> impl IntoElement + use<> {
    div()
        .id(id)
        .test_support()
        .role(gpui_kit::Role::Label)
        .aria_label(format!("{label}: {value}"))
        .flex()
        .flex_col()
        .gap(px(2.))
        .min_w_0()
        .child(
            div()
                .text_size(theme::text_size(theme::META_SIZE))
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(
            div()
                .min_w_0()
                .text_size(theme::text_size(theme::META_SIZE + 1.))
                .when(mono, |el| {
                    el.font_family(cx.theme().mono_font_family.clone())
                })
                .child(value),
        )
}

fn section_box(title: &'static str, cx: &App) -> gpui_kit::Div {
    let layers = theme::layers(cx);
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .pt(px(10.))
        .border_t_1()
        .border_color(layers.divider.color())
        .child(
            div()
                .text_size(theme::text_size(theme::META_SIZE + 1.))
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .child(title),
        )
}

/// 站点详情抽屉内的目录探活四态区：展示 HTTP 状态、延迟、探测时间、脱敏原因与单站探活/取消操作。
#[inline(never)]
fn probe_section(
    probe: &ProbeState,
    action: Option<gpui_kit::AnyElement>,
    cx: &App,
) -> gpui_kit::AnyElement {
    let layers = theme::layers(cx);
    let result = &probe.result;
    let (badge_label, badge_tone, badge_icon) = probe_status_meta(result.status, cx);
    let safe_reason = redact_provider_feedback(&result.reason);
    let is_unchecked = result.status == CatalogProbeStatus::Unchecked;
    let detail = if is_unchecked {
        if probe.probing {
            text(
                cx,
                "Read-only liveness probe is running. You can cancel at any time.",
                "只读探活正在执行，可随时取消。",
            )
            .to_owned()
        } else if !result.reason.trim().is_empty() && result.reason != "未检测" {
            safe_reason.clone()
        } else {
            text(
                cx,
                "Not probed yet. Metadata below reflects catalog claims only.",
                "尚未探活。下方元数据仅反映目录声明，不代表本机已实测可用。",
            )
            .to_owned()
        }
    } else {
        safe_reason.clone()
    };

    let mut meta_parts = Vec::new();
    if let Some(code) = result.http_status {
        meta_parts.push(format!("HTTP {code}"));
    }
    if let Some(ms) = result.latency_ms {
        meta_parts.push(format!("{ms} ms"));
    }
    if let Some(ts) = result.probed_at.as_deref() {
        meta_parts.push(format_catalog_timestamp(ts));
    }
    let meta_line = meta_parts.join(" · ");
    let aria = if meta_line.is_empty() {
        format!(
            "{}: {badge_label}. {detail}",
            text(cx, "Liveness probe", "目录探活")
        )
    } else {
        format!(
            "{}: {badge_label} · {meta_line}. {detail}",
            text(cx, "Liveness probe", "目录探活")
        )
    };
    let mut header = div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(6.))
        .child(badge::icon_tag(
            "catalog-drawer-probe-badge",
            badge_icon,
            badge_label,
            badge_tone,
            cx,
        ));
    if let Some(btn) = action {
        header = header.child(btn);
    }
    let mut card = div()
        .p(px(10.))
        .rounded(px(theme::INPUT_RADIUS))
        .bg(layers.well.color())
        .border_1()
        .border_color(layers.divider.color())
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(header);
    if !meta_line.is_empty() {
        card = card.child(
            div()
                .id("catalog-drawer-probe-meta")
                .test_support()
                .role(gpui_kit::Role::Label)
                .aria_label(meta_line.clone())
                .font_family(cx.theme().mono_font_family.clone())
                .font_features(theme::tabular_figures())
                .text_size(theme::text_size(theme::META_SIZE))
                .text_color(cx.theme().foreground)
                .child(meta_line),
        );
    }
    card = card.child(
        div()
            .id("catalog-drawer-probe-reason")
            .test_support()
            .role(gpui_kit::Role::Label)
            .aria_label(detail.clone())
            .text_size(theme::text_size(theme::META_SIZE))
            .text_color(cx.theme().muted_foreground)
            .child(detail),
    );
    section_box(text(cx, "Liveness probe", "目录探活"), cx)
        .id("catalog-drawer-probe")
        .test_support()
        .role(gpui_kit::Role::Group)
        .aria_label(aria)
        .child(card)
        .into_any_element()
}

#[inline(never)]
fn platform_declarations_section(
    entry: Option<&CatalogProviderEntry>,
    drafts: &[PlatformDraftAvailability],
    cx: &App,
) -> gpui_kit::AnyElement {
    let mut section = section_box(text(cx, "Platform declarations", "平台接入声明"), cx)
        .id("catalog-drawer-platforms")
        .test_support();
    let Some(platforms) = entry
        .and_then(|e| e.platforms.as_ref())
        .and_then(|v| v.as_object())
        .filter(|map| !map.is_empty())
    else {
        return section
            .child(
                div()
                    .id("catalog-drawer-platforms-empty")
                    .test_support()
                    .text_size(theme::text_size(theme::META_SIZE))
                    .text_color(cx.theme().muted_foreground)
                    .child(text(
                        cx,
                        "No Claude Code or Codex endpoint is declared for this provider, so profile draft handoff is unavailable.",
                        "该站点未声明 Claude Code 或 Codex 接口地址，暂不支持带入配置方案草稿。",
                    )),
            )
            .into_any_element();
    };
    let mut keys: Vec<&String> = platforms.keys().collect();
    keys.sort();
    let mut rows = div().flex().flex_col().gap(px(8.));
    for key in keys {
        let base_url = entry
            .and_then(|e| e.platform_base_url(key))
            .unwrap_or_else(|| text(cx, "Endpoint missing", "未声明地址").to_owned());
        let draft_state = drafts.iter().find(|state| match state {
            PlatformDraftAvailability::Ready(d) => platform_key(d.platform) == key.as_str(),
            PlatformDraftAvailability::Blocked { key: k, .. } => *k == key.as_str(),
        });
        let mut item_col = div().flex().flex_col().gap(px(4.)).child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .child(badge::tag(
                    format!("catalog-drawer-platform-{key}"),
                    key.clone(),
                    Tone::Neutral,
                    cx,
                ))
                .child(
                    div()
                        .min_w_0()
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_size(theme::text_size(theme::META_SIZE))
                        .text_color(cx.theme().muted_foreground)
                        .child(base_url),
                ),
        );
        match draft_state {
            Some(PlatformDraftAvailability::Ready(_)) => {
                item_col = item_col.child(
                    div()
                        .id(format!("catalog-drawer-platform-status-{key}"))
                        .test_support()
                        .role(gpui_kit::Role::Status)
                        .aria_label(text(
                            cx,
                            "Ready for unsaved profile draft without credentials",
                            "可带入未保存配置方案草稿，绝不携带签到凭据",
                        ))
                        .text_size(theme::text_size(theme::META_SIZE))
                        .text_color(cx.theme().muted_foreground)
                        .child(text(
                            cx,
                            "Ready for unsaved profile draft (no credentials carried).",
                            "可带入未保存配置方案草稿（不携带签到凭据）。",
                        )),
                );
            }
            Some(PlatformDraftAvailability::Blocked {
                platform,
                reason_en,
                reason_zh,
                ..
            }) => {
                let reason = text(cx, reason_en, reason_zh);
                item_col = item_col
                    .child(
                        div()
                            .id(format!("catalog-drawer-platform-blocked-tip-{key}"))
                            .tooltip(flat_tooltip::flat(reason))
                            .child(surface::outlined_button(
                                Button::new(format!("catalog-drawer-platform-blocked-{key}"))
                                    .label(platform_draft_action_label(*platform, cx)),
                                true,
                                false,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .id(format!("catalog-drawer-platform-reason-{key}"))
                            .test_support()
                            .role(gpui_kit::Role::Status)
                            .aria_label(reason)
                            .text_size(theme::text_size(theme::META_SIZE))
                            .text_color(theme::tone_colors(Tone::Warning, cx.theme().mode).ink)
                            .child(reason),
                    );
            }
            None => {}
        }
        rows = rows.child(item_col);
    }
    section = section.child(rows);
    let has_supported_key = drafts.iter().any(|state| {
        matches!(
            state,
            PlatformDraftAvailability::Ready(_) | PlatformDraftAvailability::Blocked { .. }
        )
    });
    section = section.child(
        div()
            .text_size(theme::text_size(theme::META_SIZE))
            .text_color(cx.theme().muted_foreground)
            .child(if has_supported_key {
                text(
                    cx,
                    "Profile drafts prefill name and base URL only. No check-in credentials are carried.",
                    "方案草稿仅预填名称与接口地址，绝不携带签到凭据。",
                )
            } else {
                text(
                    cx,
                    "No Claude Code or Codex endpoint is declared for this provider.",
                    "该站点未声明 Claude Code 或 Codex 接入地址。",
                )
            }),
    );
    section.into_any_element()
}

#[inline(never)]
fn capabilities_section(p: &BuiltinProvider, cx: &App) -> gpui_kit::Div {
    let none = || text(cx, "None", "无").to_owned();
    let d_key = dialect_key(p);
    let d_label = dialect_label(d_key, cx);
    let d_badge_label = if d_key == "unspecified" {
        if is_chinese(cx) {
            format!("方言：{d_label}")
        } else {
            format!("Dialect: {d_label}")
        }
    } else {
        d_label.to_owned()
    };
    let checkin_state = if p.checkin_bugged {
        text(cx, "Known issue", "签到异常")
    } else if p.supports_checkin {
        text(cx, "Supported", "支持签到")
    } else {
        text(cx, "Balance only", "仅余额")
    };
    let verify = verification_badge(p, cx)
        .map(|(_, reason)| reason.to_owned())
        .unwrap_or_else(none);
    let mut section = section_box(text(cx, "Capabilities & protocol", "能力声明与协议"), cx)
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .child(
                    badge::tag("catalog-drawer-dialect", d_badge_label, Tone::Neutral, cx)
                        .gap(px(4.))
                        .child(
                            Icon::new(gpui_kit::assets::IconName::GitBranch)
                                .size(px(theme::META_SIZE)),
                        )
                        .test_support(),
                )
                .child(badge::icon_tag(
                    "catalog-drawer-checkin",
                    if p.checkin_bugged {
                        IconName::TriangleAlert
                    } else if p.supports_checkin {
                        IconName::Check
                    } else {
                        IconName::Ban
                    },
                    checkin_state,
                    if p.checkin_bugged {
                        Tone::Warning
                    } else if p.supports_checkin {
                        Tone::Success
                    } else {
                        Tone::Neutral
                    },
                    cx,
                )),
        )
        .child(
            div()
                .grid()
                .grid_cols(2)
                .gap(px(10.))
                .child(kv_row(
                    "catalog-drawer-kv-verify",
                    text(cx, "Verification", "人工验证"),
                    verify,
                    false,
                    cx,
                ))
                .child(kv_row(
                    "catalog-drawer-kv-auth",
                    text(cx, "Auth metadata", "认证头元数据"),
                    format!("{} ({})", p.auth_header, p.auth_prefix),
                    true,
                    cx,
                ))
                .child(kv_row(
                    "catalog-drawer-kv-checkin",
                    text(cx, "Check-in path", "签到路径"),
                    p.checkin_path.clone().unwrap_or_else(none),
                    true,
                    cx,
                ))
                .child(kv_row(
                    "catalog-drawer-kv-checkin-status",
                    text(cx, "Check-in status path", "签到状态路径"),
                    p.checkin_status_path.clone().unwrap_or_else(none),
                    true,
                    cx,
                ))
                .child(kv_row(
                    "catalog-drawer-kv-balance",
                    text(cx, "Balance path", "余额路径"),
                    if p.balance_path.trim().is_empty() {
                        none()
                    } else {
                        p.balance_path.clone()
                    },
                    true,
                    cx,
                ))
                .child(kv_row(
                    "catalog-drawer-kv-identity",
                    text(cx, "Identity path", "身份路径"),
                    if p.user_info_path.trim().is_empty() {
                        none()
                    } else {
                        p.user_info_path.clone()
                    },
                    true,
                    cx,
                ))
                .child(kv_row(
                    "catalog-drawer-kv-status",
                    text(cx, "Status path", "状态路径"),
                    p.status_path.clone().unwrap_or_else(none),
                    true,
                    cx,
                ))
                .child(kv_row(
                    "catalog-drawer-kv-login",
                    text(cx, "Login path", "登录路径"),
                    p.login_path.clone().unwrap_or_else(none),
                    true,
                    cx,
                )),
        );
    if let Some(cdk) = &p.cdk_config {
        section = section.child(kv_row(
            "catalog-drawer-kv-cdk",
            text(cx, "CDK source", "CDK 来源"),
            format!("{} · {}", cdk.cdk_type, cdk.cdk_source_url),
            true,
            cx,
        ));
    }
    if let Some(oauth) = &p.oauth_config {
        let mut kinds = Vec::new();
        if oauth.github_client_id.is_some() {
            kinds.push("GitHub");
        }
        if oauth.linuxdo_client_id.is_some() {
            kinds.push("LinuxDo");
        }
        let oauth_text = if kinds.is_empty() {
            oauth.oauth_state_path.clone()
        } else {
            format!("{} · {}", kinds.join(", "), oauth.oauth_state_path)
        };
        section = section.child(kv_row(
            "catalog-drawer-kv-oauth",
            text(cx, "OAuth metadata", "OAuth 声明"),
            oauth_text,
            true,
            cx,
        ));
    }
    section
}

#[inline(never)]
fn metadata_section(
    p: &BuiltinProvider,
    origin: CatalogEntryOrigin,
    source_name: Option<&str>,
    layer_updated_at: Option<&str>,
    cx: &App,
) -> gpui_kit::Div {
    let (maint_label, maint_tone, maint_icon) =
        maintenance_meta(p.maintenance_status.as_deref(), cx);
    let maint_badge_label = if matches!(
        p.maintenance_status.as_deref(),
        Some("active" | "degraded" | "maintenance" | "migrated")
    ) {
        maint_label.to_owned()
    } else if is_chinese(cx) {
        format!("维护状态：{maint_label}")
    } else {
        format!("Maintenance: {maint_label}")
    };
    let (origin_label, origin_tone, origin_icon) = origin_meta(origin, cx);
    let source = source_name
        .map(redact_provider_feedback)
        .or_else(|| p.source_repo.clone())
        .unwrap_or_else(|| text(cx, "Built-in catalog", "应用内置目录").to_owned());
    let updated = p
        .catalog_updated_at
        .as_deref()
        .or(layer_updated_at)
        .map(format_catalog_timestamp)
        .unwrap_or_else(|| text(cx, "Unspecified", "未标注").to_owned());
    let website = p.website_url.clone().unwrap_or_else(|| p.base_url.clone());
    let mut section = section_box(text(cx, "Metadata & source", "来源与维护信息"), cx)
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .child(
                    badge::icon_tag(
                        "catalog-drawer-origin",
                        origin_icon,
                        origin_label,
                        origin_tone,
                        cx,
                    )
                    .test_support(),
                )
                .child(
                    badge::icon_tag(
                        "catalog-drawer-maintenance",
                        maint_icon,
                        maint_badge_label,
                        maint_tone,
                        cx,
                    )
                    .test_support(),
                ),
        )
        .child(
            div()
                .grid()
                .grid_cols(2)
                .gap(px(10.))
                .child(kv_row(
                    "catalog-drawer-kv-source",
                    text(cx, "Data source", "数据来源"),
                    source,
                    true,
                    cx,
                ))
                .child(kv_row(
                    "catalog-drawer-kv-updated",
                    text(cx, "Catalog updated", "目录更新时间"),
                    updated,
                    false,
                    cx,
                )),
        )
        .child(kv_row(
            "catalog-drawer-kv-website",
            text(cx, "Endpoint / website", "站点地址"),
            website,
            true,
            cx,
        ));
    if let Some(repo) = p
        .source_repo
        .as_deref()
        .filter(|repo| source_name.is_some() && !repo.trim().is_empty())
    {
        section = section.child(kv_row(
            "catalog-drawer-kv-repo",
            text(cx, "Source repo", "来源仓库"),
            repo.to_owned(),
            true,
            cx,
        ));
    }
    if !p.description.trim().is_empty() {
        section = section.child(kv_row(
            "catalog-drawer-kv-desc",
            text(cx, "Description", "说明"),
            p.description.clone(),
            false,
            cx,
        ));
    }
    if let Some(aliases) = p.aliases.as_ref().filter(|list| !list.is_empty()) {
        section = section.child(kv_row(
            "catalog-drawer-kv-aliases",
            text(cx, "Aliases", "别名"),
            aliases.join(", "),
            false,
            cx,
        ));
    }
    if let Some(tags) = p.tags.as_ref().filter(|list| !list.is_empty()) {
        let mut row = div().flex().flex_wrap().gap(px(4.));
        for (idx, tag) in tags.iter().enumerate() {
            row = row.child(badge::tag(
                format!("catalog-drawer-tag-{idx}"),
                tag.clone(),
                Tone::Neutral,
                cx,
            ));
        }
        section = section.child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(theme::text_size(theme::META_SIZE))
                        .text_color(cx.theme().muted_foreground)
                        .child(text(cx, "Tags", "标签")),
                )
                .child(row),
        );
    }
    section
}

impl CheckinView {
    /// Render the right-side site detail drawer without unmounting the underlying catalog.
    #[inline(never)]
    pub(super) fn render_catalog_drawer(
        &self,
        item: MergedCatalogItem,
        viewport_width: Pixels,
        modal_open: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let p = &item.provider;
        let provider_id = p.id.clone();
        let layers = theme::layers(cx);
        let badge_colors = theme::catalog_badge::catalog_badge(&p.id, &p.name, cx);
        let site = self.catalog_site(&p.id);
        let effective_origin = if matches!(site, Site::New) {
            item.origin
        } else {
            CatalogEntryOrigin::Local
        };
        let accounts = match &site {
            Site::Configured(id) => account_count(self.data(), id),
            _ => 0,
        };
        let (status_text, status_tone, status_icon) = local_status(&site, accounts, cx);
        let review = matches!(site, Site::Review { .. });
        let remote_only = matches!(site, Site::New) && get_catalog_entry_by_id(&p.id).is_none();
        let favorite = self.directory.is_favorite(&p.id);
        let width_f = f32::from(viewport_width).clamp(320., 460.);
        let entry = Some(&item.entry);
        let platform_drafts = collect_platform_drafts(entry, &p.name, !review);
        let probe_result = self.catalog_probe_result(&p.id);
        let probing = self.catalog_is_probing();
        let probe_target = CatalogProbeTarget::from_catalog_entry(&item.entry);
        let probe_action = if probing {
            Some(
                surface::outlined_button(
                    Button::new("catalog-drawer-probe-cancel")
                        .icon(IconName::Close)
                        .label(text(cx, "Cancel probe", "取消探活"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.cancel_catalog_probe(cx);
                        })),
                    false,
                    false,
                    cx,
                )
                .into_any_element(),
            )
        } else {
            probe_target.map(|target| {
                surface::outlined_button(
                    Button::new("catalog-drawer-probe-btn")
                        .icon(IconName::Globe)
                        .label(text(cx, "Probe now", "立即探活"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.probe_catalog_one(target.clone(), cx);
                        })),
                    false,
                    false,
                    cx,
                )
                .into_any_element()
            })
        };
        let probe_state = ProbeState {
            result: probe_result,
            probing,
        };
        let fav_label = if favorite {
            text(cx, "Remove from favorites", "取消收藏")
        } else {
            text(cx, "Add to favorites", "收藏站点")
        };
        let close_btn = div()
            .id("catalog-drawer-close-tip")
            .track_focus(&self.directory.drawer_close_focus)
            .tab_stop(false)
            .tooltip(flat_tooltip::flat(text(cx, "Close details", "关闭详情")))
            .child(semantics::ghost_button(
                Button::new("catalog-drawer-close")
                    .icon(IconName::Close)
                    .accessibility_label(text(cx, "Close details", "关闭详情"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.close_catalog_drawer(window, cx);
                    })),
                false,
                false,
                cx,
            ));
        let fav_id = provider_id.clone();
        let fav_btn = div()
            .id("catalog-drawer-fav-tip")
            .tooltip(flat_tooltip::flat(fav_label))
            .child(semantics::ghost_button(
                Button::new("catalog-drawer-fav")
                    .icon(if favorite {
                        IconName::StarFill
                    } else {
                        IconName::Star
                    })
                    .accessibility_label(fav_label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_favorite(&fav_id, cx);
                    })),
                self.operation.busy,
                false,
                cx,
            ));
        let action_id = provider_id.clone();
        let primary_action = if remote_only {
            div()
                .id("catalog-drawer-action-tip")
                .tooltip(flat_tooltip::flat(text(
                    cx,
                    "Remote catalog preview only. Add this site manually as a custom provider.",
                    "远端目录预览条目，请通过添加自定义提供商接入。",
                )))
                .child(surface::outlined_button(
                    Button::new("catalog-drawer-action").label(text(
                        cx,
                        "Preview only",
                        "仅目录预览",
                    )),
                    true,
                    false,
                    cx,
                ))
                .into_any_element()
        } else if review {
            surface::outlined_button(
                Button::new("catalog-drawer-action")
                    .label(text(cx, "View providers", "查看提供商"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.drawer_choose_site(&action_id, window, cx);
                    })),
                self.operation.busy,
                false,
                cx,
            )
            .into_any_element()
        } else {
            semantics::button(
                Button::new("catalog-drawer-action")
                    .primary()
                    .label(text(cx, "Add account", "添加账户"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.drawer_choose_site(&action_id, window, cx);
                    })),
                self.operation.busy,
                false,
                cx,
            )
            .into_any_element()
        };
        let header = div()
            .px(px(16.))
            .py(px(14.))
            .border_b_1()
            .border_color(layers.divider.color())
            .flex()
            .items_start()
            .justify_between()
            .gap(px(10.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .size(theme::text_size(40.))
                            .rounded(px(8.))
                            .bg(badge_colors.bg)
                            .border_1()
                            .border_color(badge_colors.edge)
                            .text_color(badge_colors.ink)
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(theme::catalog_badge::badge_initials(&p.name)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .id("catalog-drawer-title")
                                    .test_support()
                                    .text_size(theme::text_size(18.))
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .child(p.name.clone()),
                            )
                            .child(
                                div()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_size(theme::text_size(theme::META_SIZE))
                                    .text_color(cx.theme().muted_foreground)
                                    .truncate()
                                    .child(p.domain.clone()),
                            ),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(fav_btn)
                    .child(close_btn),
            );
        let mut action_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(primary_action);
        for state in &platform_drafts {
            if let PlatformDraftAvailability::Ready(draft) = state {
                let key = platform_key(draft.platform);
                let payload = draft.clone();
                action_row = action_row.child(
                    div()
                        .id(format!("catalog-drawer-draft-tip-{key}"))
                        .tooltip(flat_tooltip::flat(text(
                            cx,
                            "Opens an unsaved profile draft with name and base URL only. No check-in credentials are carried.",
                            "以未保存配置方案草稿打开名称与接口地址，绝不携带签到凭据。",
                        )))
                        .child(surface::outlined_button(
                            Button::new(format!("catalog-drawer-draft-{key}"))
                                .icon(IconName::ChevronRight)
                                .label(platform_draft_action_label(draft.platform, cx))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.emit_profile_draft(payload.clone(), cx);
                                })),
                            false,
                            false,
                            cx,
                        )),
                );
            }
        }
        let action_row = action_row.child(badge::icon_tag(
            "catalog-drawer-status",
            status_icon,
            status_text,
            status_tone,
            cx,
        ));
        let scroll_body = div()
            .id("catalog-drawer-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(16.))
            .py(px(12.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(action_row)
            .child(probe_section(&probe_state, probe_action, cx))
            .child(metadata_section(
                p,
                effective_origin,
                item.source_name.as_deref(),
                item.updated_at.as_deref(),
                cx,
            ))
            .child(capabilities_section(p, cx))
            .child(platform_declarations_section(entry, &platform_drafts, cx));
        let drawer = div()
            .id("catalog-drawer")
            .test_support()
            .role(gpui_kit::Role::Dialog)
            .aria_label(format!(
                "{} · {}",
                p.name,
                text(cx, "Site details", "站点详情")
            ))
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(layers.sheet_solid.color())
            .border_l_1()
            .border_color(layers.stroke_strong.color())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(
                cx.listener(|this, event: &gpui_kit::KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        this.close_catalog_drawer(window, cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .child(header)
            .child(scroll_body);
        let drawer_frame = div().w(px(width_f)).max_w_full().h_full().child(drawer);
        let drawer_el = if !modal_open {
            drawer_frame
                .focus_trap("catalog-drawer-trap", &self.directory.drawer_focus)
                .into_any_element()
        } else {
            drawer_frame.into_any_element()
        };
        div()
            .id("catalog-drawer-backdrop")
            .test_support()
            .absolute()
            .inset_0()
            .flex()
            .justify_end()
            .bg(theme::modal_backdrop(cx))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.close_catalog_drawer(window, cx);
                    cx.stop_propagation();
                }),
            )
            .child(drawer_el)
            .into_any_element()
    }
}
