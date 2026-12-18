//! Local provider discovery shared by first use and provider management.
use super::operations::EditorKind;
use super::*;
use crate::{
    runtime::checkin::{Operation, Outcome},
    shell::badge,
};
use ccr_checkin::builtin_providers::{BuiltinProvider, get_builtin_providers};
use gpui_kit::component::{ActiveTheme, Icon, IconName, input::Input};
use gpui_kit::prelude::FluentBuilder;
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
        self.scroll.set_offset(Default::default());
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

    pub(super) fn builtin_catalog(&self, cx: &mut Context<Self>) -> gpui_kit::Div {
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
        let mut cards = div().flex().flex_wrap().gap(px(12.));
        let mut found = false;
        for provider in PROVIDERS.iter().filter(|p| {
            self.directory.filter.matches(p)
                && (p.name.to_lowercase().contains(&query)
                    || p.domain.to_lowercase().contains(&query))
        }) {
            cards = cards.child(self.catalog_card(provider, cx));
            found = true;
        }
        if !found {
            cards = cards
                .items_center()
                .child(text(cx, "No providers match.", "没有匹配的提供商。"))
                .child(semantics::ghost_button(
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
                ));
        }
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
            .child(cards)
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
        let action = match site {
            Site::New => text(cx, "Add", "添加"),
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
        let review = matches!(site, Site::Review { .. });
        let warning = p.checkin_bugged || Capability::Verification.matches(p) || review;
        div()
            .id(format!("catalog-{}", p.id))
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(format!("{} · {} · {details} · {action}", p.name, p.domain))
            .flex()
            .flex_col()
            .flex_basis(theme::text_size(280.))
            .flex_grow(1.)
            .min_w_0()
            .max_w(theme::text_size(420.))
            .gap(px(8.))
            .p(px(12.))
            .rounded(px(theme::PANEL_RADIUS))
            .bg(layers.sheet_solid.color())
            .border_1()
            .border_color(layers.divider.color())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .justify_center()
                                    .size(theme::text_size(32.))
                                    .rounded(px(8.))
                                    .bg(layers.well.color())
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .child(p.name.chars().take(1).collect::<String>()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .truncate()
                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                            .child(p.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(theme::text_size(theme::META_SIZE))
                                            .text_color(cx.theme().muted_foreground)
                                            .child(p.domain.clone()),
                                    ),
                            ),
                    )
                    .when(!review, |header| {
                        header.child(
                            self.origin_control(
                                &key,
                                surface::outlined_button(
                                    Button::new(key.clone())
                                        .label(action)
                                        .accessibility_label(format!(
                                            "{action} {} · {}",
                                            p.name, p.domain
                                        ))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.choose_site(&p.id, window, cx)
                                        })),
                                    self.operation.busy,
                                    false,
                                    cx,
                                ),
                            ),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_grow(1.)
                    .gap(px(4.))
                    .text_size(theme::text_size(theme::META_SIZE))
                    .child(
                        Icon::new(if warning {
                            IconName::TriangleAlert
                        } else {
                            IconName::Info
                        })
                        .size(px(16.)),
                    )
                    .child(div().min_w_0().flex_1().child(details)),
            )
            .when(!p.description.is_empty(), |card| {
                card.child(
                    div()
                        .min_w_0()
                        .max_w_full()
                        .truncate()
                        .text_size(theme::text_size(theme::META_SIZE))
                        .text_color(cx.theme().muted_foreground)
                        .child(p.description.clone()),
                )
            })
            .when(review, |card| {
                card.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(4.))
                        .text_size(theme::text_size(theme::META_SIZE))
                        .child(action)
                        .child(surface::outlined_button(
                            Button::new(format!("catalog-review-{}", p.id))
                                .label(text(cx, "View providers", "查看提供商"))
                                .accessibility_label(format!("{action} · {}", p.name))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.choose_site(&p.id, window, cx)
                                })),
                            self.operation.busy,
                            false,
                            cx,
                        )),
                )
            })
    }
}
