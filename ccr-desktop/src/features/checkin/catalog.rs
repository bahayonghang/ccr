//! Local provider discovery shared by first use and provider management.
use super::catalog_drawer::{
    account_count, dialect_key, dialect_label, local_status, matches_search, verification_badge,
};
use super::operations::EditorKind;
use super::*;
use crate::{
    runtime::{
        checkin::{Operation, Outcome},
        preferences::{CheckinCatalogView, normalize_checkin_favorites},
    },
    shell::{badge, flat_tooltip, page_header},
    theme::{self, Tone},
};
use ccr_checkin::builtin_providers::{BuiltinProvider, get_builtin_providers};
use gpui_kit::component::{ActiveTheme, IconName, input::Input};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::relative;
use std::sync::LazyLock;

static PROVIDERS: LazyLock<Vec<BuiltinProvider>> = LazyLock::new(get_builtin_providers);

/// Emitted when the user updates catalog favorites or layout view so `Shell` persists them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogPreferencesChanged {
    pub favorites: Vec<String>,
    pub view: CheckinCatalogView,
}

impl gpui_kit::EventEmitter<CatalogPreferencesChanged> for CheckinView {}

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

pub(super) fn placeholder(cx: &App) -> &'static str {
    text(
        cx,
        "Search name, domain, alias or tag",
        "搜索名称、域名、别名或标签",
    )
}

pub(super) struct Directory {
    search: Entity<InputState>,
    filter: Capability,
    dialect: String,
    only_configured: bool,
    only_favorites: bool,
    pub(super) favorites: Vec<String>,
    pub(super) view: CheckinCatalogView,
    pub(super) drawer_id: Option<String>,
    drawer_origin: Option<String>,
    drawer_scroll: Option<Point<Pixels>>,
    pub(super) drawer_focus: FocusHandle,
    pub(super) drawer_close_focus: FocusHandle,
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
            dialect: "all".to_owned(),
            only_configured: false,
            only_favorites: false,
            favorites: Vec::new(),
            view: CheckinCatalogView::Grid,
            drawer_id: None,
            drawer_origin: None,
            drawer_scroll: None,
            drawer_focus: cx.focus_handle().tab_stop(false),
            drawer_close_focus: cx.focus_handle().tab_stop(false),
            pending: None,
            _changes: changes,
        }
    }

    pub(super) fn update_language(&self, window: &mut Window, cx: &mut Context<CheckinView>) {
        let prompt = placeholder(cx);
        self.search
            .update(cx, |input, cx| input.set_placeholder(prompt, window, cx));
    }

    pub(super) fn is_favorite(&self, id: &str) -> bool {
        self.favorites.iter().any(|fav| fav == id)
    }

    pub(super) fn clear_drawer(&mut self) {
        self.drawer_id = None;
        self.drawer_origin = None;
        self.drawer_scroll = None;
    }

    fn has_active_filters(&self, query: &str) -> bool {
        !query.is_empty()
            || self.filter != Capability::All
            || self.dialect != "all"
            || self.only_configured
            || self.only_favorites
    }
}

pub(super) enum Site<'a> {
    New,
    Configured(&'a str),
    Review { id: &'a str, duplicate: bool },
}

fn available_dialects() -> Vec<(&'static str, usize)> {
    const ORDER: [&str; 8] = [
        "newapi_v1",
        "newapi_legacy",
        "veloera",
        "wong",
        "sub2api",
        "self_auto",
        "cdk",
        "unspecified",
    ];
    let mut counts = std::collections::HashMap::<&'static str, usize>::new();
    for p in PROVIDERS.iter() {
        *counts.entry(dialect_key(p)).or_default() += 1;
    }
    ORDER
        .into_iter()
        .filter_map(|key| {
            counts
                .get(key)
                .copied()
                .filter(|n| *n > 0)
                .map(|n| (key, n))
        })
        .collect()
}

impl CheckinView {
    /// Apply persisted favorite IDs and layout mode loaded from desktop preferences.
    pub fn apply_catalog_preferences(
        &mut self,
        favorites: Vec<String>,
        view: CheckinCatalogView,
        cx: &mut Context<Self>,
    ) {
        let normalized = normalize_checkin_favorites(favorites);
        if self.directory.favorites != normalized || self.directory.view != view {
            self.directory.favorites = normalized;
            self.directory.view = view;
            cx.notify();
        }
    }

    pub(super) fn emit_catalog_preferences(&self, cx: &mut Context<Self>) {
        cx.emit(CatalogPreferencesChanged {
            favorites: self.directory.favorites.clone(),
            view: self.directory.view,
        });
    }

    pub(super) fn toggle_favorite(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(pos) = self.directory.favorites.iter().position(|item| item == id) {
            self.directory.favorites.remove(pos);
        } else {
            self.directory.favorites.push(id.to_owned());
            self.directory.favorites =
                normalize_checkin_favorites(std::mem::take(&mut self.directory.favorites));
        }
        self.emit_catalog_preferences(cx);
        cx.notify();
    }

    pub(super) fn set_catalog_view(&mut self, view: CheckinCatalogView, cx: &mut Context<Self>) {
        if self.directory.view != view {
            self.directory.view = view;
            self.emit_catalog_preferences(cx);
            cx.notify();
        }
    }

    pub(super) fn open_catalog_drawer(
        &mut self,
        id: &str,
        origin: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.directory.drawer_scroll = Some(self.scroll.offset());
        self.directory.drawer_origin = Some(origin);
        self.directory.drawer_id = Some(id.to_owned());
        let anchor = self.directory.drawer_close_focus.clone();
        window.focus(&anchor, cx);
        window.on_next_frame(move |window, cx| {
            if anchor.is_focused(window) {
                window.focus_next(cx);
            }
        });
        cx.notify();
    }

    pub(super) fn close_catalog_drawer(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let origin = self.directory.drawer_origin.take();
        let saved_scroll = self.directory.drawer_scroll.take();
        self.directory.drawer_id = None;
        if let Some(offset) = saved_scroll {
            self.scroll.set_offset(offset);
        }
        if let Some(key) = origin {
            self.focus_control(&key);
        }
        cx.notify();
    }

    pub(super) fn drawer_choose_site(
        &mut self,
        builtin: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.directory.clear_drawer();
        self.choose_site(builtin, window, cx);
    }

    pub(super) fn active_drawer_provider(&self) -> Option<&'static BuiltinProvider> {
        let id = self.directory.drawer_id.as_deref()?;
        PROVIDERS.iter().find(|p| p.id == id)
    }

    pub(super) fn catalog_site(&self, builtin: &str) -> Site<'_> {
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

    fn clear_catalog_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::Focusable;
        self.directory.filter = Capability::All;
        self.directory.dialect = "all".to_owned();
        self.directory.only_configured = false;
        self.directory.only_favorites = false;
        self.directory
            .search
            .update(cx, |state, cx| state.set_value("", window, cx));
        window.focus(&self.directory.search.read(cx).focus_handle(cx), cx);
        cx.notify();
    }

    #[inline(never)]
    fn catalog_toolbar(
        &self,
        configured_count: usize,
        favorites_count: usize,
        show_clear: bool,
        pending: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let cfg_label = if is_chinese(cx) {
            format!("已配置 {configured_count}")
        } else {
            format!("Configured {configured_count}")
        };
        let fav_label = if is_chinese(cx) {
            format!("收藏 {favorites_count}")
        } else {
            format!("Favorites {favorites_count}")
        };
        // 第 1 行：高频「已配置 / 收藏」紧跟「全部方言」置前常显，各方言芯片可在同一单行内横滚。
        let mut dialects = div()
            .id("catalog-dialect-strip")
            .flex_1()
            .min_w_0()
            .overflow_x_scroll()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(badge::filter_chip(
                Button::new("catalog-dialect-all")
                    .label(text(cx, "All dialects", "全部方言"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.directory.dialect = "all".to_owned();
                        cx.notify();
                    })),
                self.directory.dialect == "all",
                pending,
                cx,
            ))
            .child(badge::filter_chip(
                Button::new("catalog-filter-configured")
                    .label(cfg_label)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.directory.only_configured = !this.directory.only_configured;
                        cx.notify();
                    })),
                self.directory.only_configured,
                pending,
                cx,
            ))
            .child(badge::filter_chip(
                Button::new("catalog-filter-favorites")
                    .icon(if self.directory.only_favorites {
                        IconName::StarFill
                    } else {
                        IconName::Star
                    })
                    .label(fav_label)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.directory.only_favorites = !this.directory.only_favorites;
                        cx.notify();
                    })),
                self.directory.only_favorites,
                pending,
                cx,
            ));
        for (key, count) in available_dialects() {
            let label = format!("{} {count}", dialect_label(key, cx));
            let key_owned = key.to_owned();
            dialects = dialects.child(badge::filter_chip(
                Button::new(format!("catalog-dialect-{key}"))
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.directory.dialect = key_owned.clone();
                        cx.notify();
                    })),
                self.directory.dialect == key,
                pending,
                cx,
            ));
        }
        let view_toggle = div().flex_shrink_0().child(
            page_header::capsule(cx)
                .child(semantics::tab(
                    Button::new("catalog-view-grid")
                        .ghost()
                        .icon(gpui_kit::assets::IconName::LayoutGrid)
                        .label(text(cx, "Cards", "卡片"))
                        .accessibility_label(text(cx, "Card grid view", "卡片网格视图"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.set_catalog_view(CheckinCatalogView::Grid, cx);
                        })),
                    self.directory.view == CheckinCatalogView::Grid,
                    pending,
                    cx,
                ))
                .child(semantics::tab(
                    Button::new("catalog-view-table")
                        .ghost()
                        .icon(gpui_kit::assets::IconName::Table)
                        .label(text(cx, "Table", "表格"))
                        .accessibility_label(text(cx, "Compact table view", "紧凑表格视图"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.set_catalog_view(CheckinCatalogView::Table, cx);
                        })),
                    self.directory.view == CheckinCatalogView::Table,
                    pending,
                    cx,
                )),
        );
        let dialect_row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .w_full()
            .min_w_0()
            .child(dialects)
            .child(view_toggle);

        // 第 2 行：能力筛选、清除筛选及搜索输入框（搜索框置末以保证按 Tab 直达首条操作）。
        let mut filter_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .w_full()
            .min_w_0();
        for (capability, id, en, zh) in FILTERS {
            filter_row = filter_row.child(badge::filter_chip(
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
        if show_clear {
            filter_row = filter_row.child(semantics::ghost_button(
                Button::new("catalog-clear")
                    .label(text(cx, "Clear filters", "清除筛选"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.clear_catalog_filters(window, cx);
                    })),
                pending,
                false,
                cx,
            ));
        }
        filter_row = filter_row.child(badge::search_field(
            Input::new(&self.directory.search)
                .id("catalog-search")
                .disabled(pending)
                .aria_label(placeholder(cx)),
            cx,
        ));
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .w_full()
            .min_w_0()
            .child(dialect_row)
            .child(filter_row)
    }

    #[inline(never)]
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
        let configured_count = PROVIDERS
            .iter()
            .filter(|p| !matches!(self.catalog_site(&p.id), Site::New))
            .count();
        let favorites_count = PROVIDERS
            .iter()
            .filter(|p| self.directory.is_favorite(&p.id))
            .count();
        let query = self.directory.search.read(cx).value().trim().to_lowercase();
        let active_filters = self.directory.has_active_filters(&query);
        let pending = self.directory.pending.is_some();

        let mut matched: Vec<(&'static BuiltinProvider, bool, bool)> = PROVIDERS
            .iter()
            .filter_map(|p| {
                let site = self.catalog_site(&p.id);
                let is_configured = !matches!(site, Site::New);
                let is_fav = self.directory.is_favorite(&p.id);
                let dialect_ok =
                    self.directory.dialect == "all" || dialect_key(p) == self.directory.dialect;
                let ok = self.directory.filter.matches(p)
                    && dialect_ok
                    && (!self.directory.only_configured || is_configured)
                    && (!self.directory.only_favorites || is_fav)
                    && matches_search(p, &query);
                ok.then_some((p, is_configured, is_fav))
            })
            .collect();
        // 已配置与收藏站点自动置顶，同层保持目录原始顺序。
        matched.sort_by_key(|(_, is_configured, is_fav)| (!*is_configured, !*is_fav));
        let shown = matched.len();

        let summary = if is_chinese(cx) {
            if active_filters {
                format!(
                    "内置提供商 {total} 家（当前显示 {shown} 家），{declared} 家声明支持签到，{issues} 家有已知异常。目录声明未经实测。"
                )
            } else {
                format!(
                    "内置提供商 {total} 家，{declared} 家声明支持签到，其中 {issues} 家有已知异常。目录声明未经实测。"
                )
            }
        } else if active_filters {
            format!(
                "{shown} of {total} providers shown · {declared} declare check-in · {issues} known issue{} · Catalog claims, not verified",
                if issues == 1 { "" } else { "s" }
            )
        } else {
            format!(
                "{total} providers · {declared} declare check-in · {issues} known issue{} · Catalog claims, not verified",
                if issues == 1 { "" } else { "s" }
            )
        };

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
                        this.clear_catalog_filters(window, cx);
                    })),
                pending,
                false,
                cx,
            );
            div()
                .w_full()
                .child(
                    badge::empty_panel(
                        "catalog-empty",
                        IconName::Search,
                        text(cx, "No providers match.", "没有匹配的提供商。"),
                        text(
                            cx,
                            "Try another name, alias, tag, dialect or capability filter.",
                            "试试其他名称、别名、标签、协议方言或能力筛选。",
                        ),
                        Some(clear.into_any_element()),
                        cx,
                    )
                    .test_support(),
                )
                .into_any_element()
        } else if self.directory.view == CheckinCatalogView::Table {
            let wide = viewport_width >= theme::data_row_height(1180., cx);
            self.catalog_table(matched, wide, cx).into_any_element()
        } else {
            let mut grid = div().grid().grid_cols(cols).gap(px(12.)).w_full();
            for (provider, _, _) in matched {
                grid = grid.child(self.catalog_card(provider, cx));
            }
            grid.into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .flex_shrink_0()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .id("catalog-summary")
                            .test_support()
                            .role(gpui_kit::Role::Label)
                            .aria_label(summary.clone())
                            .text_size(theme::text_size(theme::META_SIZE))
                            .text_color(cx.theme().muted_foreground)
                            .child(summary),
                    ),
                // SLOT(#383): 在此挂载目录同步源状态、「同步目录」与「批量探活」工具条控件。
            )
            .child(self.catalog_toolbar(
                configured_count,
                favorites_count,
                active_filters && shown > 0,
                pending,
                cx,
            ))
            .child(listing)
    }

    fn site_action_control(
        &self,
        p: &'static BuiltinProvider,
        review: bool,
        status_label: &str,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        if review {
            surface::outlined_button(
                Button::new(format!("catalog-review-{}", p.id))
                    .label(text(cx, "View providers", "查看提供商"))
                    .accessibility_label(format!("{status_label} · {}", p.name))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.choose_site(&p.id, window, cx)),
                    ),
                self.operation.busy,
                false,
                cx,
            )
            .into_any_element()
        } else {
            let key = format!("catalog-action-{}", p.id);
            self.origin_control(
                &key,
                surface::outlined_button(
                    Button::new(key.clone())
                        .label(text(cx, "Add account", "添加账户"))
                        .accessibility_label(format!("{status_label} · {} · {}", p.name, p.domain))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.choose_site(&p.id, window, cx)
                        })),
                    self.operation.busy,
                    false,
                    cx,
                ),
            )
            .into_any_element()
        }
    }

    fn favorite_button(
        &self,
        p: &'static BuiltinProvider,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let fav = self.directory.is_favorite(&p.id);
        let label = if fav {
            text(cx, "Remove from favorites", "取消收藏")
        } else {
            text(cx, "Add to favorites", "收藏站点")
        };
        div()
            .id(format!("catalog-fav-tip-{}", p.id))
            .tooltip(flat_tooltip::flat(label))
            .child(semantics::ghost_button(
                Button::new(format!("catalog-fav-{}", p.id))
                    .icon(if fav {
                        IconName::StarFill
                    } else {
                        IconName::Star
                    })
                    .accessibility_label(format!("{label} · {}", p.name))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_favorite(&p.id, cx);
                    })),
                self.operation.busy,
                false,
                cx,
            ))
    }

    fn detail_button(
        &self,
        p: &'static BuiltinProvider,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let key = format!("catalog-detail-{}", p.id);
        let origin = key.clone();
        self.origin_control(
            &key,
            semantics::ghost_button(
                Button::new(key.clone())
                    .icon(IconName::ChevronRight)
                    .label(text(cx, "Details", "详情"))
                    .accessibility_label(format!("{} · {}", text(cx, "Details", "详情"), p.name))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_catalog_drawer(&p.id, origin.clone(), window, cx);
                    })),
                false,
                false,
                cx,
            ),
        )
    }

    #[inline(never)]
    fn catalog_card(
        &self,
        p: &'static BuiltinProvider,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let site = self.catalog_site(&p.id);
        let review = matches!(site, Site::Review { .. });
        let accounts = match &site {
            Site::Configured(id) => account_count(self.data(), id),
            _ => 0,
        };
        let (status_text, status_tone, status_icon) = local_status(&site, accounts, cx);
        let layers = theme::layers(cx);
        let hover_border = layers.stroke_strong.color();
        let badge_colors = theme::catalog_badge::catalog_badge(&p.id, &p.name, cx);
        let d_key = dialect_key(p);
        let d_label = dialect_label(d_key, cx);
        let fav = self.directory.is_favorite(&p.id);

        let action_control = self.site_action_control(p, review, &status_text, cx);
        let fav_btn = self.favorite_button(p, cx);
        let detail_btn = self.detail_button(p, cx);
        let detail_origin = format!("catalog-detail-{}", p.id);

        let header = div()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(8.))
            .child(
                div()
                    .id(format!("catalog-open-{}", p.id))
                    .tab_stop(false)
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_catalog_drawer(&p.id, detail_origin.clone(), window, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .size(theme::text_size(36.))
                            .rounded(px(8.))
                            .bg(badge_colors.bg)
                            .border_1()
                            .border_color(badge_colors.edge)
                            .text_color(badge_colors.ink)
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(theme::catalog_badge::badge_initials(&p.name)),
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
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(action_control)
                    .child(fav_btn),
            );

        // 中部标签仅渲染单次能力与方言声明，底栏只展示本机配置状态与账户数，杜绝重复文案。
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
            tags = tags.child(badge::icon_tag(
                format!("catalog-cap-checkin-{}", p.id),
                IconName::Check,
                text(cx, "Check-in", "支持签到"),
                Tone::Success,
                cx,
            ));
        }
        if d_key != "unspecified" {
            tags = tags.child(badge::tag(
                format!("catalog-dialect-tag-{}", p.id),
                d_label,
                Tone::Neutral,
                cx,
            ));
        }
        if p.cdk_config.is_some() && d_key != "cdk" {
            tags = tags.child(badge::tag(
                format!("catalog-cap-cdk-{}", p.id),
                "CDK",
                Tone::Info,
                cx,
            ));
        }
        if let Some((short_label, reason)) = verification_badge(p, cx) {
            tags = tags.child(
                badge::icon_tag(
                    format!("catalog-cap-verify-{}", p.id),
                    IconName::TriangleAlert,
                    short_label,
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

        let footer = div()
            .pt(px(8.))
            .border_t_1()
            .border_color(layers.divider.color())
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(6.))
            .child(badge::icon_tag(
                format!("catalog-state-{}", p.id),
                status_icon,
                status_text.clone(),
                status_tone,
                cx,
            ))
            .child(detail_btn);

        let mut aria_parts = vec![p.name.clone(), p.domain.clone()];
        if p.checkin_bugged {
            aria_parts.push(text(cx, "Known issue", "签到异常").to_owned());
        } else if p.supports_checkin {
            aria_parts.push(text(cx, "Check-in", "支持签到").to_owned());
        } else {
            aria_parts.push(text(cx, "Balance only", "仅余额").to_owned());
        }
        if d_key != "unspecified" {
            aria_parts.push(d_label.to_owned());
        }
        if p.cdk_config.is_some() {
            aria_parts.push("CDK".to_owned());
        }
        if let Some((short_label, _)) = verification_badge(p, cx) {
            aria_parts.push(short_label.to_owned());
        }
        if fav {
            aria_parts.push(text(cx, "Favorite", "已收藏").to_owned());
        }
        aria_parts.push(status_text);

        div()
            .id(format!("catalog-{}", p.id))
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(aria_parts.join(" · "))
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

    #[inline(never)]
    fn catalog_table(
        &self,
        rows: Vec<(&'static BuiltinProvider, bool, bool)>,
        wide: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let layers = theme::layers(cx);
        let mut table = div()
            .id("catalog-table")
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(text(cx, "Provider catalog table", "提供商目录表格"))
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .rounded(px(theme::PANEL_RADIUS))
            .bg(layers.sheet_solid.color())
            .border_1()
            .border_color(layers.divider.color())
            .flex()
            .flex_col();

        let header = div()
            .w_full()
            .px(px(12.))
            .py(px(8.))
            .border_b_1()
            .border_color(layers.divider.color())
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(theme::text_size(theme::META_SIZE))
            .text_color(cx.theme().muted_foreground)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(text(cx, "Provider", "提供商")),
            )
            .when(wide, |row| {
                row.child(
                    div()
                        .w(px(120.))
                        .flex_shrink_0()
                        .child(text(cx, "Dialect", "方言")),
                )
                .child(
                    div()
                        .w(px(160.))
                        .flex_shrink_0()
                        .child(text(cx, "Capabilities", "能力")),
                )
            })
            .child(
                div()
                    .w(px(140.))
                    .flex_shrink_0()
                    .child(text(cx, "Status", "状态")),
            )
            .child(
                div()
                    .w(px(if wide { 196. } else { 148. }))
                    .flex_shrink_0()
                    .child(text(cx, "Actions", "操作")),
            );
        table = table.child(header);

        for (index, (p, _, _)) in rows.into_iter().enumerate() {
            let site = self.catalog_site(&p.id);
            let review = matches!(site, Site::Review { .. });
            let accounts = match &site {
                Site::Configured(id) => account_count(self.data(), id),
                _ => 0,
            };
            let (status_text, status_tone, status_icon) = local_status(&site, accounts, cx);
            let badge_colors = theme::catalog_badge::catalog_badge(&p.id, &p.name, cx);
            let d_key = dialect_key(p);
            let d_label = dialect_label(d_key, cx);
            let cap_label = if p.checkin_bugged {
                (
                    IconName::TriangleAlert,
                    text(cx, "Known issue", "签到异常"),
                    Tone::Warning,
                )
            } else if !p.supports_checkin {
                (
                    IconName::Ban,
                    text(cx, "Balance only", "仅余额"),
                    Tone::Neutral,
                )
            } else {
                (
                    IconName::Check,
                    text(cx, "Check-in", "支持签到"),
                    Tone::Success,
                )
            };
            let detail_origin = format!("catalog-detail-{}", p.id);
            let mut row = div()
                .id(format!("catalog-row-{}", p.id))
                .test_support()
                .w_full()
                .min_w_0()
                .px(px(12.))
                .py(px(8.))
                .flex()
                .items_center()
                .gap(px(8.));
            if index > 0 {
                row = row.border_t_1().border_color(layers.divider.color());
            }
            let identity = div()
                .id(format!("catalog-row-open-{}", p.id))
                .tab_stop(false)
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(8.))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_catalog_drawer(&p.id, detail_origin.clone(), window, cx);
                }))
                .child(
                    div()
                        .flex_shrink_0()
                        .size(theme::text_size(28.))
                        .rounded(px(6.))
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
                        .gap(px(1.))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .child(p.name.clone()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_size(theme::text_size(theme::META_SIZE))
                                .text_color(cx.theme().muted_foreground)
                                .child(if wide {
                                    p.domain.clone()
                                } else {
                                    format!("{} · {d_label}", p.domain)
                                }),
                        ),
                );
            row = row
                .child(identity)
                .when(wide, |r| {
                    r.child(
                        div()
                            .w(px(120.))
                            .flex_shrink_0()
                            .text_size(theme::text_size(theme::META_SIZE))
                            .text_color(cx.theme().muted_foreground)
                            .truncate()
                            .child(d_label),
                    )
                    .child(
                        div()
                            .w(px(160.))
                            .flex_shrink_0()
                            .flex()
                            .flex_wrap()
                            .gap(px(4.))
                            .child(badge::icon_tag(
                                format!("catalog-row-cap-{}", p.id),
                                cap_label.0,
                                cap_label.1,
                                cap_label.2,
                                cx,
                            )),
                    )
                })
                .child(
                    div()
                        .w(px(140.))
                        .flex_shrink_0()
                        .min_w_0()
                        .child(badge::icon_tag(
                            format!("catalog-row-state-{}", p.id),
                            status_icon,
                            status_text.clone(),
                            status_tone,
                            cx,
                        )),
                )
                .child(
                    div()
                        .w(px(if wide { 196. } else { 148. }))
                        .flex_shrink_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(4.))
                        .child(self.site_action_control(p, review, &status_text, cx))
                        .child(self.favorite_button(p, cx))
                        .child(self.detail_button(p, cx)),
                );
            table = table.child(row);
        }
        table
    }
}
