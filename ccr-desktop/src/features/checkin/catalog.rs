//! Local provider discovery shared by first use and provider management.
use super::operations::EditorKind;
use super::*;
use crate::{
    runtime::checkin::{Operation, Outcome},
    shell::{badge, flat_tooltip},
    theme::Tone,
};
use ccr_checkin::builtin_providers::{BuiltinProvider, get_builtin_providers};
use gpui_kit::component::{ActiveTheme, IconName, input::Input};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::relative;
use std::sync::LazyLock;

static PROVIDERS: LazyLock<Vec<BuiltinProvider>> = LazyLock::new(get_builtin_providers);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Capability {
    All,
    Checkin,
    Balance,
    Identity,
    Verification,
    Cdk,
}

impl Capability {
    fn matches(self, p: &BuiltinProvider) -> bool {
        match self {
            Self::All => true,
            Self::Checkin => p.supports_checkin,
            Self::Balance => !p.balance_path.trim().is_empty(),
            Self::Identity => !p.user_info_path.trim().is_empty(),
            Self::Verification => p.requires_waf_bypass || p.requires_cf_clearance,
            Self::Cdk => p.cdk_config.is_some(),
        }
    }
}

const FILTERS: [(Capability, &str, &str, &str); 6] = [
    (Capability::All, "all", "All", "全部"),
    (Capability::Checkin, "checkin", "Check-in", "签到"),
    (Capability::Balance, "balance", "Balance", "余额"),
    (
        Capability::Identity,
        "identity",
        "Identity test",
        "身份测试",
    ),
    (
        Capability::Verification,
        "verification",
        "Needs verification",
        "需人工验证",
    ),
    (Capability::Cdk, "cdk", "CDK", "CDK"),
];

fn placeholder(cx: &App) -> &'static str {
    text(cx, "Search name or domain", "搜索名称或域名")
}

pub(super) struct Directory {
    search: Entity<InputState>,
    filter: Capability,
    pub(super) pending: Option<String>,
    _changes: Subscription,
}

impl Directory {
    pub(super) fn new(window: &mut Window, cx: &mut Context<CheckinView>) -> Self {
        let prompt = placeholder(cx);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(prompt));
        let changes = cx.subscribe(&search, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            search,
            filter: Capability::All,
            pending: None,
            _changes: changes,
        }
    }

    pub(super) fn update_language(&self, window: &mut Window, cx: &mut Context<CheckinView>) {
        let prompt = placeholder(cx);
        self.search
            .update(cx, |input, cx| input.set_placeholder(prompt, window, cx));
    }
}

enum Site<'a> {
    New,
    Configured(&'a str),
    Review { id: &'a str, duplicate: bool },
}

impl CheckinView {
    fn catalog_site(&self, builtin: &str) -> Site<'_> {
        let Some(data) = self.data() else {
            return Site::New;
        };
        let mut matches = data
            .providers
            .iter()
            .filter(|row| row.target.catalog.claims(builtin));
        match matches.next() {
            None => Site::New,
            Some(row) if matches.next().is_some() => Site::Review {
                id: &row.id,
                duplicate: true,
            },
            Some(row) if row.target.available() => Site::Configured(&row.id),
            Some(row) => Site::Review {
                id: &row.id,
                duplicate: false,
            },
        }
    }

    fn choose_site(&mut self, builtin: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.operation.busy || self.snapshot.is_none() {
            return;
        }
        match self.catalog_site(builtin) {
            Site::Configured(id) => {
                let provider = id.to_owned();
                self.remember_editor_source(&format!("catalog-action-{builtin}"));
                self.open_catalog_account(provider, window, cx);
            }
            Site::New => {
                if self.start(Operation::AddBuiltin(builtin.to_owned()), cx) {
                    self.remember_editor_source(&format!("catalog-action-{builtin}"));
                    self.directory.pending = Some(builtin.to_owned());
                }
            }
            Site::Review { id, .. } => {
                let id = id.to_owned();
                self.switch_tab(CheckinTab::Providers, window, cx);
                self.focus_control(&format!("provider-{id}"));
                self.provider_detail = Some(id);
            }
        }
    }

    fn open_catalog_account(
        &mut self,
        provider: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(row) = self
            .data()
            .and_then(|s| s.providers.iter().find(|p| p.id == provider))
        {
            self.edit(
                EditorKind::AddAccount(row.target.clone(), enrollment::Step::Method),
                window,
                cx,
            );
        }
    }

    pub(super) fn finish_catalog_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.operation.busy {
            return;
        }
        let Some(builtin) = self.directory.pending.take() else {
            return;
        };
        // 写入完成后必须等本机重读；不使用列表首项或名称猜测写入对象。
        if matches!(self.operation.result, Some(Ok(Outcome::Saved)))
            && let Site::Configured(id) = self.catalog_site(&builtin)
            && id == builtin
        {
            self.open_catalog_account(builtin, window, cx);
        } else {
            self.close_editor();
        }
    }

    pub(super) fn builtin_catalog(
        &self,
        viewport_width: Pixels,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let total = PROVIDERS.len();
        let declared = PROVIDERS.iter().filter(|p| p.supports_checkin).count();
        let issues = PROVIDERS
            .iter()
            .filter(|p| p.supports_checkin && p.checkin_bugged)
            .count();
        let summary = if is_chinese(cx) {
            format!(
                "内置提供商 {total} 家，{declared} 家声明支持签到，其中 {issues} 家有已知异常。目录声明未经实测。"
            )
        } else {
            format!(
                "{total} providers · {declared} declare check-in · {issues} known issue{} · Catalog claims, not verified",
                if issues == 1 { "" } else { "s" }
            )
        };
        let query = self.directory.search.read(cx).value().trim().to_lowercase();
        let pending = self.directory.pending.is_some();
        let mut toolbar = div().flex().flex_wrap().items_center().gap(px(8.));
        for (capability, id, en, zh) in FILTERS {
            toolbar = toolbar.child(badge::filter_chip(
                Button::new(format!("catalog-filter-{id}"))
                    .label(text(cx, en, zh))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.directory.filter = capability;
                        cx.notify();
                    })),
                self.directory.filter == capability,
                pending,
                cx,
            ));
        }
        toolbar = toolbar.child(badge::search_field(
            Input::new(&self.directory.search)
                .id("catalog-search")
                .disabled(pending)
                .aria_label(placeholder(cx)),
            cx,
        ));
        let matched: Vec<&'static BuiltinProvider> = PROVIDERS
            .iter()
            .filter(|p| {
                self.directory.filter.matches(p)
                    && (p.name.to_lowercase().contains(&query)
                        || p.domain.to_lowercase().contains(&query))
            })
            .collect();
        let avail = (f32::from(viewport_width)
            - theme::sidebar_width(viewport_width)
            - 2. * theme::content_padding(viewport_width)
            - theme::SHEET_EDGE)
            .max(0.);
        let scale = f32::from(cx.theme().font_size) / theme::BODY_SIZE;
        let min_card = 300. * scale;
        let cols = (((avail + 12.) / (min_card + 12.)).floor() as usize).clamp(1, 4) as u16;
        let listing = if matched.is_empty() {
            let clear = semantics::ghost_button(
                Button::new("catalog-clear")
                    .label(text(cx, "Clear filters", "清除筛选"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        use gpui_kit::Focusable;
                        this.directory.filter = Capability::All;
                        this.directory
                            .search
                            .update(cx, |state, cx| state.set_value("", window, cx));
                        window.focus(&this.directory.search.read(cx).focus_handle(cx), cx);
                        cx.notify();
                    })),
                pending,
                false,
                cx,
            );
            div().w_full().child(
                badge::empty_panel(
                    "catalog-empty",
                    IconName::Search,
                    text(cx, "No providers match.", "没有匹配的提供商。"),
                    text(
                        cx,
                        "Try another name, domain or capability filter.",
                        "试试其他名称、域名或能力筛选。",
                    ),
                    Some(clear.into_any_element()),
                    cx,
                )
                .test_support(),
            )
        } else {
            let mut grid = div().grid().grid_cols(cols).gap(px(12.)).w_full();
            for provider in matched {
                grid = grid.child(self.catalog_card(provider, cx));
            }
            grid
        };
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .flex_shrink_0()
            .child(
                div()
                    .id("catalog-summary")
                    .test_support()
                    .role(gpui_kit::Role::Label)
                    .aria_label(summary.clone())
                    .text_size(theme::text_size(theme::META_SIZE))
                    .text_color(cx.theme().muted_foreground)
                    .child(summary),
            )
            .child(toolbar)
            .child(listing)
    }

    fn catalog_card(
        &self,
        p: &'static BuiltinProvider,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let site = self.catalog_site(&p.id);
        let mut claims: Vec<_> = FILTERS
            .iter()
            .skip(1)
            .filter(|(cap, ..)| cap.matches(p))
            .map(|(_, _, en, zh)| text(cx, en, zh))
            .collect();
        if !p.supports_checkin {
            claims.insert(0, text(cx, "No check-in", "不支持签到"));
        }
        if p.checkin_bugged {
            claims.push(text(cx, "Known issue: check-in", "签到有已知异常"));
        }
        let details = claims.join(" · ");
        let status_summary = match site {
            Site::New => text(cx, "Add account", "添加账户"),
            Site::Configured(_) => text(cx, "Configured · Add account", "已添加 · 添加账户"),
            Site::Review {
                duplicate: true, ..
            } => text(cx, "Multiple saved providers", "存在多个已保存的提供商"),
            Site::Review { .. } => text(
                cx,
                "Configured · Review saved address",
                "已添加 · 请核对已保存地址",
            ),
        };
        let key = format!("catalog-action-{}", p.id);
        let layers = theme::layers(cx);
        let mode = cx.theme().mode;
        let review = matches!(site, Site::Review { .. });
        let configured = matches!(site, Site::Configured(_));
        let hover_border = layers.stroke_strong.color();
        let (avatar_bg, avatar_edge, avatar_ink) = if configured {
            let tone = theme::tone_colors(Tone::Success, mode);
            (tone.fill, tone.edge, tone.ink)
        } else if review {
            let tone = theme::tone_colors(Tone::Warning, mode);
            (tone.fill, tone.edge, tone.ink)
        } else {
            (
                layers.well.color(),
                layers.divider.color(),
                cx.theme().foreground,
            )
        };
        let action_control = if review {
            surface::outlined_button(
                Button::new(format!("catalog-review-{}", p.id))
                    .label(text(cx, "View providers", "查看提供商"))
                    .accessibility_label(format!("{status_summary} · {}", p.name))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.choose_site(&p.id, window, cx)),
                    ),
                self.operation.busy,
                false,
                cx,
            )
            .into_any_element()
        } else {
            // 已配置与未配置站点都以开户为终点：统一文案与次级样式，状态由卡片徽章表达。
            self.origin_control(
                &key,
                surface::outlined_button(
                    Button::new(key.clone())
                        .label(text(cx, "Add account", "添加账户"))
                        .accessibility_label(format!("{status_summary} {} · {}", p.name, p.domain))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.choose_site(&p.id, window, cx)
                        })),
                    self.operation.busy,
                    false,
                    cx,
                ),
            )
            .into_any_element()
        };
        let header = div()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .size(theme::text_size(36.))
                            .rounded(px(8.))
                            .bg(avatar_bg)
                            .border_1()
                            .border_color(avatar_edge)
                            .text_color(avatar_ink)
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(p.name.chars().take(1).collect::<String>()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .id(format!("catalog-name-{}", p.id))
                                    .min_w_0()
                                    .truncate()
                                    .text_size(theme::text_size(theme::BODY_SIZE + 1.))
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .tooltip(flat_tooltip::flat(p.name.clone()))
                                    .child(p.name.clone()),
                            )
                            .child(
                                div()
                                    .id(format!("catalog-domain-{}", p.id))
                                    .min_w_0()
                                    .truncate()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_size(theme::text_size(theme::META_SIZE))
                                    .text_color(cx.theme().muted_foreground)
                                    .tooltip(flat_tooltip::flat(p.domain.clone()))
                                    .child(p.domain.clone()),
                            ),
                    ),
            )
            .child(action_control);
        let mut tags = div().flex().flex_wrap().items_center().gap(px(4.));
        if p.checkin_bugged {
            tags = tags.child(badge::icon_tag(
                format!("catalog-cap-checkin-{}", p.id),
                IconName::TriangleAlert,
                text(cx, "Known issue", "签到异常"),
                Tone::Warning,
                cx,
            ));
        } else if !p.supports_checkin {
            tags = tags.child(badge::icon_tag(
                format!("catalog-cap-checkin-{}", p.id),
                IconName::Ban,
                text(cx, "Balance only", "仅余额"),
                Tone::Neutral,
                cx,
            ));
        } else {
            tags = tags.child(badge::tag(
                format!("catalog-cap-checkin-{}", p.id),
                text(cx, "Check-in", "支持签到"),
                Tone::Success,
                cx,
            ));
        }
        if p.supports_checkin && !p.balance_path.trim().is_empty() {
            tags = tags.child(badge::tag(
                format!("catalog-cap-balance-{}", p.id),
                text(cx, "Balance", "余额"),
                Tone::Neutral,
                cx,
            ));
        }
        if p.cdk_config.is_some() {
            tags = tags.child(badge::tag(
                format!("catalog-cap-cdk-{}", p.id),
                "CDK",
                Tone::Info,
                cx,
            ));
        }
        if Capability::Verification.matches(p) {
            let reason = if p.requires_waf_bypass && p.requires_cf_clearance {
                text(
                    cx,
                    "Requires WAF and Cloudflare verification",
                    "需要 WAF 与 Cloudflare 人工验证",
                )
            } else if p.requires_waf_bypass {
                text(cx, "Requires WAF verification", "需要 WAF 人工验证")
            } else {
                text(
                    cx,
                    "Requires Cloudflare verification",
                    "需要 Cloudflare 人工验证",
                )
            };
            tags = tags.child(
                badge::icon_tag(
                    format!("catalog-cap-verify-{}", p.id),
                    IconName::TriangleAlert,
                    text(cx, "Verification", "需人工验证"),
                    Tone::Warning,
                    cx,
                )
                .tooltip(flat_tooltip::flat(reason)),
            );
        }
        let body = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(tags)
            .when(!p.description.is_empty(), |col| {
                col.child(
                    div()
                        .id(format!("catalog-desc-{}", p.id))
                        .min_w_0()
                        .w_full()
                        .line_height(relative(1.45))
                        .text_size(theme::text_size(theme::META_SIZE))
                        .text_color(cx.theme().muted_foreground)
                        .tooltip(flat_tooltip::flat(p.description.clone()))
                        .child(p.description.clone()),
                )
            });
        let hint = if review {
            status_summary
        } else {
            category_hint(p, cx)
        };
        let mut footer = div()
            .pt(px(8.))
            .border_t_1()
            .border_color(layers.divider.color())
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.));
        if configured {
            footer = footer.child(badge::icon_tag(
                format!("catalog-state-{}", p.id),
                IconName::Check,
                text(cx, "Configured", "已配置"),
                Tone::Success,
                cx,
            ));
        } else if review {
            footer = footer.child(badge::icon_tag(
                format!("catalog-state-{}", p.id),
                IconName::TriangleAlert,
                text(cx, "Review", "需核对"),
                Tone::Warning,
                cx,
            ));
        }
        footer = footer.child(
            div()
                .min_w_0()
                .flex_1()
                .text_size(theme::text_size(theme::META_SIZE))
                .text_color(if review {
                    cx.theme().warning
                } else {
                    cx.theme().muted_foreground
                })
                .child(hint),
        );
        div()
            .id(format!("catalog-{}", p.id))
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(format!(
                "{} · {} · {details} · {status_summary}",
                p.name, p.domain
            ))
            .w_full()
            .h_full()
            .min_w_0()
            .flex()
            .flex_col()
            .justify_between()
            .gap(px(8.))
            .px(px(14.))
            .py(px(12.))
            .rounded(px(theme::PANEL_RADIUS))
            .bg(layers.sheet_solid.color())
            .border_1()
            .border_color(layers.divider.color())
            .hover(move |style| style.border_color(hover_border))
            .child(header)
            .child(body)
            .child(footer)
    }
}

fn category_hint(p: &BuiltinProvider, cx: &App) -> &'static str {
    if p.requires_waf_bypass && p.requires_cf_clearance {
        text(cx, "WAF & Cloudflare", "需 WAF 与 Cloudflare 绕过")
    } else if p.requires_waf_bypass {
        text(cx, "WAF bypass", "需 WAF 绕过")
    } else if p.requires_cf_clearance {
        text(cx, "Cloudflare", "需 Cloudflare 绕过")
    } else if p.cdk_config.is_some() {
        text(cx, "CDK redemption", "支持 CDK 兑换")
    } else if !p.supports_checkin {
        text(cx, "Balance only", "仅余额查询")
    } else {
        text(cx, "Standard site", "标准站点")
    }
}
