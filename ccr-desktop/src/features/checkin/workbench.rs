//! Local scope, first-use actions and navigation of the check-in workbench.
use super::operations::EditorKind;
use super::*;
use crate::shell::{badge, page_header};
use gpui_kit::component::{ActiveTheme, IconName, input::Input};
use gpui_kit::prelude::FluentBuilder;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CheckinTab {
    Overview,
    Accounts,
    Providers,
    Records,
    Schedule,
    Transfer,
}

impl CheckinView {
    pub(super) fn switch_tab(
        &mut self,
        tab: CheckinTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tab = tab;
        self.human = None;
        if tab != CheckinTab::Schedule {
            self.schedule_calendar = None;
        }
        self.admission_error = None;
        self.provider_detail = None;
        self.navigation.clear();
        self.editor = None;
        self.schedule_draft = None;
        self.enrollment_receipt = None;
        self.directory.pending = None;
        self.scroll.set_offset(Default::default());
        self.confirmation = None;
        self.cdk = None;
        self.extended = None;
        self.selected = None;
        self.operation = self.services.checkin_operation_state();
        if tab == CheckinTab::Transfer {
            self.open_extended(window, cx);
        } else if tab == CheckinTab::Schedule {
            self.refresh(cx);
        }
        cx.notify();
    }

    fn tabs(&self, compact: bool, cx: &mut Context<Self>) -> gpui_kit::Div {
        let mut tabs = page_header::capsule(cx);
        if !self.show_overview {
            tabs = tabs.child(semantics::tab(
                Button::new("checkin-tab-overview")
                    .ghost()
                    .label(text(cx, "Check-in overview", "签到总览"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.switch_tab(CheckinTab::Overview, window, cx)
                    })),
                self.tab == CheckinTab::Overview,
                false,
                cx,
            ));
        }
        let (accounts_en, accounts_zh) = if self.show_overview {
            ("Check-in overview", "签到总览")
        } else {
            ("Accounts", "账户管理")
        };
        for (tab, id, en, zh) in [
            (
                CheckinTab::Accounts,
                "checkin-tab-accounts",
                accounts_en,
                accounts_zh,
            ),
            (
                CheckinTab::Providers,
                "checkin-tab-providers",
                "Providers",
                "提供商",
            ),
            (
                CheckinTab::Records,
                "checkin-tab-records",
                "Check-in records",
                "签到记录",
            ),
            (
                CheckinTab::Schedule,
                "checkin-tab-schedule",
                "Auto check-in",
                "自动签到",
            ),
            (
                CheckinTab::Transfer,
                "checkin-tab-transfer",
                "Import & export",
                "导入导出",
            ),
        ] {
            let caption = match tab {
                CheckinTab::Accounts if compact && self.show_overview => "Overview",
                CheckinTab::Records if compact => "Records",
                CheckinTab::Transfer if compact => "Transfer",
                _ => en,
            };
            tabs = tabs.child(semantics::tab(
                Button::new(id)
                    .ghost()
                    .label(text(cx, caption, zh))
                    .accessibility_label(text(cx, en, zh))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.switch_tab(tab, window, cx)),
                    ),
                self.tab == tab,
                false,
                cx,
            ));
        }
        tabs
    }

    fn selected_provider(&self) -> Option<&crate::runtime::checkin::CheckinProviderRow> {
        let rows = &self.data()?.providers;
        rows.iter().find(|p| {
            p.target.available() && self.provider_filter.as_ref().is_none_or(|id| p.id == *id)
        })
    }

    fn add_button(&self, provider: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (id, en, zh) = if provider {
            ("checkin-new-provider", "Custom provider", "自定义提供商")
        } else {
            ("checkin-new-account", "Add account", "添加账户")
        };
        self.origin_control(
            id,
            semantics::button(
                Button::new(id)
                    .label(text(cx, en, zh))
                    .when(
                        self.show_overview || self.tab == CheckinTab::Providers,
                        |b| b.primary(),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let kind = if provider {
                            EditorKind::Provider(None)
                        } else if let Some(p) = this.selected_provider() {
                            EditorKind::AddAccount(p.target.clone(), enrollment::Step::Site)
                        } else {
                            return;
                        };
                        this.remember_editor_source(id);
                        this.edit(kind, window, cx)
                    })),
                self.operation.busy || (!provider && self.selected_provider().is_none()),
                false,
                cx,
            ),
        )
    }

    fn first_use(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let has_provider = self.data().is_some_and(|data| !data.providers.is_empty());
        let (id, title, body) = if matches!(self.snapshot, Some(CheckinSnapshot::NoDatabase)) {
            (
                "checkin-absent",
                text(
                    cx,
                    "No local check-in database was found.",
                    "尚无本机签到数据库。",
                ),
                text(
                    cx,
                    "Browsing does not create a database. Add a provider to get started.",
                    "浏览不会创建数据库。添加提供商即可开始。",
                ),
            )
        } else if has_provider {
            (
                "checkin-empty",
                text(cx, "No saved check-in accounts.", "尚无签到账户。"),
                text(
                    cx,
                    "Add an account using one of your configured providers.",
                    "选择已配置的提供商，添加第一个账户。",
                ),
            )
        } else {
            (
                "checkin-empty",
                text(
                    cx,
                    "No providers configured in the local database.",
                    "本机签到数据库尚未配置提供商。",
                ),
                text(
                    cx,
                    "Choose a built-in provider or enter a custom endpoint.",
                    "选择内置提供商，或填写自定义提供商地址。",
                ),
            )
        };
        let steps = text(
            cx,
            "Choose a provider → Add an account → First check-in",
            "选择提供商 → 添加账户 → 首次签到",
        );
        let empty = div()
            .id(id)
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(SharedString::from(format!("{steps}. {title} {body}")))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .flex_basis(theme::text_size(360.))
                    .flex_grow(1.)
                    .child(
                        div()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(steps),
                    )
                    .child(
                        div()
                            .text_size(theme::text_size(theme::META_SIZE))
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("{title} {body}")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(theme::CONTROL_GAP))
                    .child(semantics::ghost_button(
                        Button::new("checkin-import-config")
                            .icon(IconName::Folder)
                            .label(text(cx, "Import configuration", "导入配置"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.switch_tab(CheckinTab::Transfer, window, cx)
                            })),
                        self.operation.busy,
                        false,
                        cx,
                    ))
                    .child(self.add_button(!has_provider, cx)),
            );
        if let Some(data) = self.data().filter(|d| !d.providers.is_empty()) {
            let current = self.selected_provider().map(|p| &p.id);
            let mut options = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(theme::CONTROL_GAP))
                .child(text(cx, "Provider", "提供商"));
            for (index, p) in data.providers.iter().enumerate() {
                let id = p.id.clone();
                options = options.child(badge::filter_chip(
                    Button::new(format!("checkin-onboarding-provider-{index}"))
                        .label(p.address_label(cx))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.provider_filter = Some(id.clone());
                            cx.notify();
                        })),
                    current == Some(&p.id),
                    !p.target.available() || self.operation.busy,
                    cx,
                ));
            }
            div()
                .flex()
                .flex_col()
                .gap(px(theme::CONTROL_GAP))
                .child(options)
                .child(empty)
                .into_any_element()
        } else {
            empty.into_any_element()
        }
    }

    pub(super) fn render_workbench(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let mut page = div()
            .id("checkin-page")
            .test_support()
            .track_focus(&self.focus)
            .tab_stop(false)
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p(px(theme::content_padding(window.viewport_size().width)));
        let scope = text(cx, "Local check-ins", "本机签到");
        let show_jobs = !matches!(
            self.tab,
            CheckinTab::Providers | CheckinTab::Transfer | CheckinTab::Schedule
        ) && !self.enrolling()
            && self.human.is_none()
            && self.schedule_draft.is_none();
        let right_actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(theme::CONTROL_GAP))
            .child(surface::outlined_button(
                Button::new("checkin-read")
                    .label(if self.busy {
                        text(cx, "Reading…", "读取中…")
                    } else if self.message.is_some() {
                        text(cx, "Retry local read", "重读本机数据")
                    } else {
                        text(cx, "Reload", "重新读取")
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                self.busy || self.human.is_some(),
                self.busy,
                cx,
            ))
            .when(
                show_jobs && !self.first_checkin_available() && self.extended.is_none(),
                |actions| actions.children(self.header_job_actions(cx)),
            );
        let header = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(theme::CONTROL_GAP + 4.))
            .child(
                div()
                    .id("checkin-scope")
                    .test_support()
                    .role(gpui_kit::Role::Group)
                    .aria_label(scope)
                    .flex()
                    .flex_wrap()
                    .items_baseline()
                    .gap(px(theme::CONTROL_GAP))
                    .child(
                        div()
                            .id("checkin-heading")
                            .test_support()
                            .role(gpui_kit::Role::Heading)
                            .aria_level(1)
                            .text_size(theme::text_size(theme::TITLE_SIZE))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(text(cx, "Check-ins", "签到管理")),
                    )
                    .child(
                        div()
                            .text_size(theme::text_size(theme::META_SIZE))
                            .text_color(cx.theme().muted_foreground)
                            .child(scope),
                    ),
            )
            .child(right_actions);
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(theme::SECTION_GAP))
            .child(header);
        if let Some(error) = self.admission_error {
            body = body.child(super::operations::warning(
                "checkin-admission-error",
                super::operations::error(cx, error),
            ));
        }
        if self.busy || self.message.is_some() {
            let status = self
                .message
                .map(|m| service_error(cx, m))
                .unwrap_or_else(|| text(cx, "Reading saved accounts…", "正在读取签到账户…"));
            body = if self.message.is_some() {
                body.child(super::operations::warning("checkin-status", status))
            } else {
                body.child(
                    div()
                        .id("checkin-status")
                        .test_support()
                        .role(gpui_kit::Role::Status)
                        .aria_label(status)
                        .child(status),
                )
            };
        }
        if show_jobs && let Some(data) = self.data().filter(|d| !d.accounts.is_empty()) {
            if self.tab == CheckinTab::Accounts {
                let progress = if data
                    .accounts
                    .iter()
                    .any(|a| a.today == ccr_checkin::record_manager::AccountDay::Unknown)
                {
                    text(
                        cx,
                        "Today's status is unavailable. Read saved data again.",
                        "今日状态不可用，请重新读取。",
                    )
                    .to_owned()
                } else {
                    let stats =
                        ccr_checkin::TodayStats::from_days(data.accounts.iter().map(|a| a.today));
                    status::summary(
                        cx,
                        stats.total,
                        stats.checked_in,
                        stats.failed,
                        stats.pending_confirmation,
                        stats.skipped,
                    )
                };
                body = body.child(
                    div()
                        .id("checkin-account-progress")
                        .test_support()
                        .role(gpui_kit::Role::Status)
                        .aria_label(progress.clone())
                        .child(progress),
                );
            }
            let overview = (self.tab == CheckinTab::Overview).then_some(&self.dashboard);
            body = body.child(balances::summary(data, overview, cx));
        }
        body = body.children(self.deferred_notice(cx));
        body = body.child(self.tabs(
            window.viewport_size().width < theme::data_row_height(1180., cx),
            cx,
        ));
        if self.tab == CheckinTab::Schedule || self.schedule_draft.is_some() {
            body = body.child(super::operations::feedback(
                "schedule-scope",
                if self.schedule_draft.is_some(){
                    text(cx,"Preview only until saved. Enabling allows requests to participating sites, including catch-up today.","预览不执行。保存并开启后，可访问参与站点并补签当天遗漏。")
                } else if self.services.checkin_timer_available() {
                    text(cx,"When enabled, check-ins continue while minimized or on other pages. Quitting stops new requests.","开启后，最小化或离页仍可签到。完全退出即停止派发。")
                } else {
                    text(cx,"Local settings only. Automatic requests are unavailable here.","仅本机设置。当前环境不允许自动请求。")
                },
                true,
            ));
        } else if (self.tab == CheckinTab::Overview
            || (self.tab == CheckinTab::Accounts && self.show_overview))
            && self.confirmation.is_none()
            && self.editor.is_none()
            && self.selected.is_none()
            && let Some(data) = self.data().filter(|d| {
                !d.accounts.is_empty() || d.balance_plan.as_ref().is_none_or(|p| p.due().is_some())
            })
        {
            body = body.child(self.balance_sampling(data, cx));
        }
        if self.human.is_none()
            && self.confirmation.is_none()
            && self.schedule_draft.is_none()
            && self.editor.is_none()
            && (matches!(
                self.tab,
                CheckinTab::Overview | CheckinTab::Accounts | CheckinTab::Schedule
            ) || self.tab == self.job_tab)
        {
            body = body.children(self.job_report(cx));
        }
        if let Some(review) = &self.human {
            body = body.child(self.human_panel(review, cx));
        } else if let Some(draft) = &self.schedule_draft {
            body = body.child(self.schedule_editor(draft, window, cx));
        } else if self.confirmation.is_some() {
            body = body.child(self.entry_confirmation(cx));
        } else if self.editor.is_some() {
            if !self.enrolling()
                || self.operation.busy
                || matches!(self.operation.result, Some(Err(_)))
            {
                body = body.child(self.render_operation_result(cx));
            }
            body = body.children(self.render_management_editor(cx));
        } else if let Some(id) = &self.selected
            && self.data().is_some()
        {
            if self.operation.busy
                || (!self.detail_replaced()
                    && self.detail_operation.as_ref().is_some_and(|(target, _)| {
                        self.record_target_for(id).as_ref() == Some(target)
                    }))
            {
                body = body.child(self.render_operation_result(cx));
            }
            let wide = window.viewport_size().width >= px(1150.)
                && matches!(self.tab, CheckinTab::Accounts | CheckinTab::Records)
                && self.extended.is_none();
            let detail = self.detail_panel(cx);
            if wide {
                body = body.child(
                    div()
                        .flex()
                        .gap(px(theme::SECTION_GAP))
                        .child(div().flex_basis(px(0.)).flex_grow(3.).min_w_0().child(
                            if self.tab == CheckinTab::Records {
                                self.records_panel(false, cx)
                            } else {
                                self.accounts_panel(true, false, cx)
                            },
                        ))
                        .child(
                            div()
                                .flex_basis(px(0.))
                                .flex_grow(2.)
                                .min_w_0()
                                .child(detail),
                        ),
                );
            } else {
                body = body.child(detail);
            }
        } else if self.extended.is_some() {
            body = body
                .child(self.render_operation_result(cx))
                .child(self.render_extended(window, cx));
        } else if self.snapshot.is_some() {
            body = body.child(self.render_operation_result(cx));
            match self.tab {
                CheckinTab::Overview => body = body.child(self.overview_panel(window, cx)),
                CheckinTab::Accounts => {
                    if self.show_overview {
                        body = body
                            .child(self.first_use(cx))
                            .child(self.builtin_catalog(cx));
                    } else {
                        let width = window.viewport_size().width;
                        let compact = width < theme::data_row_height(1180., cx);
                        let wide = !compact && width >= theme::data_row_height(1400., cx);
                        body = body.child(self.accounts_panel(compact, wide, cx));
                    }
                }
                CheckinTab::Providers => {
                    if let Some(data) = self.data().filter(|d| !d.providers.is_empty()) {
                        body = body
                            .child(div().flex().items_start().child(self.add_button(true, cx)))
                            .children(self.render_provider_rows(data, cx));
                    } else {
                        body = body.child(self.first_use(cx));
                    }
                    body = body.child(self.builtin_catalog(cx));
                }
                CheckinTab::Records => {
                    let wide = window.viewport_size().width >= theme::data_row_height(1280., cx);
                    body = body.child(self.records_panel(wide, cx));
                }
                CheckinTab::Schedule => body = body.child(self.schedule_panel(window, cx)),
                CheckinTab::Transfer => {}
            }
        } else if matches!(
            self.operation.extended.as_deref(),
            Some(crate::runtime::checkin::ExtendedReport::Changed { .. })
        ) {
            // 重读失败时，关闭工具或返回页面仍能核对已经提交的删除。
            body = body.child(self.render_operation_result(cx));
        }
        self.restore_control(window, cx);
        page = page.child(body);
        page.into_any_element()
    }

    fn accounts_panel(
        &self,
        compact: bool,
        wide: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let mut panel = div().flex().flex_col().gap(px(theme::CONTROL_GAP));
        let search = badge::search_field(
            Input::new(&self.search)
                .id("checkin-search")
                .aria_label(search_placeholder(cx)),
            cx,
        );
        let toolbar = div()
            .flex()
            .flex_wrap()
            .justify_between()
            .items_center()
            .gap(px(theme::CONTROL_GAP))
            .child(search)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(theme::CONTROL_GAP))
                    .child(self.add_button(false, cx))
                    .child(surface::outlined_button(
                        Button::new("checkin-tools-open")
                            .label(text(cx, "Account tools", "账户工具"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_detail();
                                this.open_extended(window, cx);
                            })),
                        self.operation.busy,
                        false,
                        cx,
                    )),
            );
        let all = badge::filter_chip(
            Button::new("checkin-provider-filter-all")
                .label(text(cx, "All providers", "全部提供商"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.provider_filter = None;
                    this.table.rewind();
                    this.reconcile_selection();
                    cx.notify();
                })),
            self.provider_filter.is_none(),
            false,
            cx,
        );
        let mut filters = div()
            .flex()
            .flex_wrap()
            .gap(px(theme::CONTROL_GAP))
            .child(all);
        if let Some(data) = self.data() {
            for (index, p) in data.providers.iter().enumerate() {
                let id = p.id.clone();
                filters = filters.child(badge::filter_chip(
                    Button::new(format!("checkin-provider-filter-{index}"))
                        .label(p.name.clone())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.provider_filter = Some(id.clone());
                            this.table.rewind();
                            this.reconcile_selection();
                            cx.notify();
                        })),
                    self.provider_filter.as_ref() == Some(&p.id),
                    false,
                    cx,
                ));
            }
        }
        let controls_card = surface::surface_card(cx)
            .flex()
            .flex_col()
            .gap(px(6.))
            .px(px(10.))
            .py(px(6.))
            .child(toolbar)
            .child(filters.child(self.filters_toggle(cx)))
            .children(self.account_filters(cx));
        panel = panel
            .child(controls_card)
            .children(self.selection_actions(cx));
        let rows = self.visible_accounts();
        if rows.is_empty() {
            let clear = semantics::ghost_button(
                Button::new("checkin-clear-filters")
                    .label(text(cx, "Clear filters", "清除筛选"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.provider_filter = None;
                        this.table.clear_filters();
                        this.search.update(cx, |s, cx| s.set_value("", window, cx));
                        this.query.clear();
                        cx.notify();
                    })),
                false,
                false,
                cx,
            );
            panel = panel.child(
                badge::empty_panel(
                    "checkin-no-matches",
                    IconName::Search,
                    text(cx, "No matching accounts", "没有匹配的账户"),
                    text(
                        cx,
                        "Try another account name or provider.",
                        "试试其他账户名称或提供商。",
                    ),
                    Some(clear.into_any_element()),
                    cx,
                )
                .test_support(),
            );
        } else {
            panel = panel.child(self.account_table(rows, compact, wide, cx));
        }
        panel.into_any_element()
    }

    fn detail_panel(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let mut panel = div().flex().flex_col().gap(px(theme::CONTROL_GAP));
        if let Some((index, account)) = self
            .rows()
            .iter()
            .enumerate()
            .find(|(_, a)| Some(&a.id) == self.selected.as_ref())
        {
            let back = self.origin_control(
                "back",
                semantics::ghost_button(
                    Button::new("checkin-back")
                        .label(if self.tab == CheckinTab::Accounts {
                            text(cx, "Back to accounts", "返回账户")
                        } else {
                            text(cx, "Back", "返回")
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.close_detail();
                            cx.notify();
                        })),
                    false,
                    false,
                    cx,
                ),
            );
            panel = panel.child(div().flex().items_start().child(back));
            if self.detail_replaced() {
                return panel.child(self.calendar_panel(cx)).into_any_element();
            }
            panel = panel.children(self.enrollment_result(account, cx));
            let identity = identity_lines(cx, account);
            let mut balance = balance_lines(cx, &account.balance);
            if self
                .data()
                .is_some_and(|data| data.overview.balance_is_stale(&account.id))
            {
                balance.push(
                    text(cx, "Stale · older than 24 hours", "已过期 · 超过 24 小时").to_owned(),
                );
            }
            let privacy = text(
                cx,
                "Credentials are hidden. Reading this page does not contact the provider.",
                "凭据已遮蔽，查看详情不会联系提供商。",
            );
            let label = format!("{} {} {privacy}", identity.join(" "), balance.join(" "));
            let detail = surface::surface_card(cx)
                .id("checkin-detail")
                .test_support()
                .aria_label(SharedString::from(label))
                .flex()
                .flex_col()
                .w_full()
                .px(px(12.))
                .py(px(8.))
                .gap(px(6.))
                .font_features(theme::tabular_figures())
                .child(badge::section_heading(
                    text(cx, "Connection and credentials", "连接与凭据"),
                    None,
                    cx,
                ))
                .child(self.account_controls(index, account, cx))
                .child(self.account_diagnostics(account, cx))
                .child(self.human_control(account, cx))
                .child(privacy)
                .child(badge::section_heading(
                    text(cx, "Account information", "基本信息"),
                    None,
                    cx,
                ))
                .children(identity)
                .child(self.schedule_detail(account, cx))
                .child(badge::section_heading(
                    text(cx, "Balance snapshot", "余额快照"),
                    None,
                    cx,
                ))
                .child(div().flex().flex_col().text_right().children(balance))
                .child(self.threshold_controls(index, account, cx))
                .children(self.render_selected_actions(account.today, cx))
                .child(self.calendar_panel(cx))
                .child(self.account_danger(account, cx));
            panel = panel.child(detail);
        }
        panel.into_any_element()
    }
}
