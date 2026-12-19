//! Provider catalog metadata projection, multi-dimensional search helpers, and detail drawer.
//!
//! 抽屉保持无阴影、实色 `sheet-solid` 阅读面，并与 `modal_frame` 共用相同的遮罩与 Esc 关闭语义。
use super::catalog::{Site, placeholder};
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
        Some("active") => (text(cx, "Active", "维护中"), Tone::Success, IconName::Check),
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

/// SLOT(#383): 当目录探活服务接入后，替换为来自运行态的实时探活结果快照。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum ProbeState {
    #[default]
    Unchecked,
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

/// SLOT(#383): 站点详情抽屉内的目录探活状态区；后续在此渲染 HTTP 状态、探测时间与「立即探活」按钮。
#[inline(never)]
fn probe_section(probe: &ProbeState, cx: &App) -> gpui_kit::AnyElement {
    let layers = theme::layers(cx);
    let (badge_label, detail) = match probe {
        ProbeState::Unchecked => (
            text(cx, "Unchecked", "未检测"),
            text(
                cx,
                "Live reachability probing is not connected yet. Metadata below reflects static catalog claims only.",
                "目录探活尚未接入。下方元数据仅反映静态目录声明，不代表本机已实测可用。",
            ),
        ),
    };
    let aria = format!(
        "{}: {badge_label}. {detail}",
        text(cx, "Liveness probe", "目录探活")
    );
    section_box(text(cx, "Liveness probe", "目录探活"), cx)
        .id("catalog-drawer-probe")
        .test_support()
        .role(gpui_kit::Role::Group)
        .aria_label(aria)
        .child(
            div()
                .p(px(10.))
                .rounded(px(theme::INPUT_RADIUS))
                .bg(layers.well.color())
                .border_1()
                .border_color(layers.divider.color())
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(badge::icon_tag(
                    "catalog-drawer-probe-badge",
                    IconName::Info,
                    badge_label,
                    Tone::Neutral,
                    cx,
                ))
                .child(
                    div()
                        .text_size(theme::text_size(theme::META_SIZE))
                        .text_color(cx.theme().muted_foreground)
                        .child(detail),
                ),
        )
        .into_any_element()
}

/// SLOT(#386): 平台接入声明展示区；后续在此挂载「一键带入配置方案」按钮跳转目标平台草稿。
#[inline(never)]
fn platform_declarations_section(
    entry: Option<&CatalogProviderEntry>,
    cx: &App,
) -> Option<gpui_kit::AnyElement> {
    let platforms = entry?.platforms.as_ref()?.as_object()?;
    if platforms.is_empty() {
        return None;
    }
    let mut keys: Vec<&String> = platforms.keys().collect();
    keys.sort();
    let mut rows = div().flex().flex_col().gap(px(6.));
    for key in keys {
        let base_url = entry
            .and_then(|e| e.platform_base_url(key))
            .unwrap_or_else(|| text(cx, "Default endpoint", "默认地址").to_owned());
        rows = rows.child(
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
    }
    Some(
        section_box(text(cx, "Platform declarations", "平台接入声明"), cx)
            .id("catalog-drawer-platforms")
            .test_support()
            .child(rows)
            .child(
                div()
                    .text_size(theme::text_size(theme::META_SIZE))
                    .text_color(cx.theme().muted_foreground)
                    .child(text(
                        cx,
                        "Profile draft handoff is reserved for platform configuration flow.",
                        "平台方案草稿交接槽位已预留，仅预填地址且绝不携带签到凭据。",
                    )),
            )
            .into_any_element(),
    )
}

#[inline(never)]
fn capabilities_section(p: &BuiltinProvider, cx: &App) -> gpui_kit::Div {
    let none = || text(cx, "None", "无").to_owned();
    let d_key = dialect_key(p);
    let d_label = dialect_label(d_key, cx);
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
                    badge::tag("catalog-drawer-dialect", d_label, Tone::Neutral, cx)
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
fn metadata_section(p: &BuiltinProvider, cx: &App) -> gpui_kit::Div {
    let (maint_label, maint_tone, maint_icon) =
        maintenance_meta(p.maintenance_status.as_deref(), cx);
    let source = p
        .source_repo
        .clone()
        .unwrap_or_else(|| text(cx, "Built-in catalog", "应用内置目录").to_owned());
    let updated = p
        .catalog_updated_at
        .clone()
        .unwrap_or_else(|| text(cx, "Unspecified", "未标注").to_owned());
    let website = p.website_url.clone().unwrap_or_else(|| p.base_url.clone());
    let mut section = section_box(text(cx, "Metadata & source", "来源与维护信息"), cx)
        .child(
            div().flex().flex_wrap().items_center().gap(px(6.)).child(
                badge::icon_tag(
                    "catalog-drawer-maintenance",
                    maint_icon,
                    maint_label,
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
                    text(cx, "Source repo", "来源仓库"),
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
        p: &'static BuiltinProvider,
        viewport_width: Pixels,
        modal_open: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let layers = theme::layers(cx);
        let badge_colors = theme::catalog_badge::catalog_badge(&p.id, &p.name, cx);
        let site = self.catalog_site(&p.id);
        let accounts = match &site {
            Site::Configured(id) => account_count(self.data(), id),
            _ => 0,
        };
        let (status_text, status_tone, status_icon) = local_status(&site, accounts, cx);
        let review = matches!(site, Site::Review { .. });
        let favorite = self.directory.is_favorite(&p.id);
        let width_f = f32::from(viewport_width).min(460.).max(320.);
        let entry = get_catalog_entry_by_id(&p.id);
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
                        this.toggle_favorite(&p.id, cx);
                    })),
                self.operation.busy,
                false,
                cx,
            ));
        let primary_action = if review {
            surface::outlined_button(
                Button::new("catalog-drawer-action")
                    .label(text(cx, "View providers", "查看提供商"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.drawer_choose_site(&p.id, window, cx);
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
                        this.drawer_choose_site(&p.id, window, cx);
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
        let action_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(primary_action)
            // SLOT(#386): 在此挂载「一键带入配置方案」按钮，读取 entry.platforms 并跳转平台方案草稿。
            .child(badge::icon_tag(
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
            .child(probe_section(&ProbeState::Unchecked, cx))
            .child(metadata_section(p, cx))
            .child(capabilities_section(p, cx))
            .children(platform_declarations_section(entry, cx));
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

/// Read-only search placeholder accessor reused by drawer tests if needed.
#[allow(dead_code)]
pub(super) fn search_hint(cx: &App) -> &'static str {
    placeholder(cx)
}
