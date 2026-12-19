//! Local scope, first-use actions and navigation of the check-in workbench.
use super::operations::EditorKind;
use super::*;
use crate::shell::{badge, flat_tooltip, page_header};
use gpui_kit::MouseButton;
use gpui_kit::component::{ActiveTheme, FocusTrapElement, IconName, input::Input};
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
        self.directory.clear_drawer();
        self.directory.clear_highlights();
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

    fn add_button(
        &self,
        provider: bool,
        primary: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (id, en, zh) = if provider {
            ("checkin-new-provider", "Custom provider", "自定义提供商")
        } else {
            ("checkin-new-account", "Add account", "添加账户")
        };
        let disabled = self.operation.busy || (!provider && self.selected_provider().is_none());
        let raw = Button::new(id)
            .label(text(cx, en, zh))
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
            }));
        let button = if primary {
            semantics::button(raw.primary(), disabled, false, cx)
        } else {
            surface::outlined_button(raw, disabled, false, cx)
        };
        self.origin_control(id, button)
    }

    #[inline(never)]
    fn first_use(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let has_provider = self.data().is_some_and(|data| !data.providers.is_empty());
        let (id, state_badge, tone, title, body) = if matches!(
            self.snapshot,
            Some(CheckinSnapshot::NoDatabase)
        ) {
            (
                "checkin-absent",
                text(cx, "No database", "无本地库"),
                crate::theme::Tone::Neutral,
                text(
                    cx,
                    "No local check-in database was found.",
                    "尚无本机签到数据库。",
                ),
                text(
                    cx,
                    "Browsing does not create a database. Add a built-in or custom provider to get started.",
                    "浏览不会创建数据库。选择内置站点或添加自定义提供商即可开始。",
                ),
            )
        } else if has_provider {
            (
                "checkin-empty",
                text(cx, "Ready for account", "待添加账户"),
                crate::theme::Tone::Info,
                text(cx, "No saved check-in accounts.", "尚无签到账户。"),
                text(
                    cx,
                    "Pick a configured provider above or browse the catalog below.",
                    "在上方已配置站点或下方目录中选择提供商以继续。",
                ),
            )
        } else {
            (
                "checkin-empty",
                text(cx, "No providers", "无已配站点"),
                crate::theme::Tone::Neutral,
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
        // 每视图最多一个高强调主按钮：有站点时主按钮为「添加账户」，无库/空库时为「自定义提供商」。
        let mut actions = div()
            .flex()
            .flex_wrap()
            .items_center()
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
            .child(self.add_button(true, !has_provider, cx));
        if has_provider {
            actions = actions.child(self.add_button(false, true, cx));
        }
        let empty = div()
            .id(id)
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(SharedString::from(format!("{steps}. {title} {body}")))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .flex_basis(theme::text_size(320.))
                    .flex_grow(1.)
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .child(badge::icon_tag(
                                "checkin-onboarding-state",
                                IconName::Info,
                                state_badge,
                                tone,
                                cx,
                            ))
                            .child(
                                div()
                                    .text_size(theme::text_size(theme::BODY_SIZE))
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .child(steps),
                            ),
                    )
                    .child(
                        div()
                            .text_size(theme::text_size(theme::META_SIZE))
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("{title} {body}")),
                    ),
            )
            .child(actions);
        let card = surface::surface_card(cx)
            .px(px(14.))
            .py(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.));
        if let Some(data) = self.data().filter(|d| !d.providers.is_empty()) {
            let current = self.selected_provider().map(|p| &p.id);
            let mut options = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(theme::CONTROL_GAP))
                .child(
                    div()
                        .text_size(theme::text_size(theme::META_SIZE))
                        .text_color(cx.theme().muted_foreground)
                        .child(text(cx, "Configured", "已配置")),
                );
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
            card.child(empty).child(options).into_any_element()
        } else {
            card.child(empty).into_any_element()
        }
    }

    pub(super) fn render_workbench(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let modal_open = self.editor.is_some();
        let modal_human = modal_open && self.human.is_some();
        let modal_sub2api = self
            .editor
            .as_ref()
            .and_then(|editor| match &editor.kind {
                operations::EditorKind::AddAccount(target, _) => Some(target),
                _ => editor.reviewed_site.as_ref(),
            })
            .is_some_and(|target| super::enrollment::is_sub2api_target(self.data(), target));
        if let Some(editor) = self.editor.as_mut() {
            editor.sync_placeholders(modal_sub2api, window, cx);
        }
        if modal_open {
            self.sync_smart_api_user(window, cx);
        }
        let viewport_width = window.viewport_size().width;
        let viewport_height = window.viewport_size().height;
        let mut page = div()
            .id("checkin-page")
            .test_support()
            .track_focus(&self.focus)
            .tab_stop(false)
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p(px(theme::content_padding(viewport_width)));
        let scope = text(cx, "Local check-ins", "本机签到");
        let show_jobs = !matches!(
            self.tab,
            CheckinTab::Providers | CheckinTab::Transfer | CheckinTab::Schedule
        ) && !self.enrolling()
            && self.human.is_none()
            && self.schedule_draft.is_none();
        let reload_label = if self.busy {
            text(cx, "Reading…", "读取中…")
        } else if self.message.is_some() {
            text(cx, "Retry local read", "重读本机数据")
        } else {
            text(cx, "Reload", "重新读取")
        };
        let reload_disabled = self.busy || self.human.is_some();
        let mut header_reload = surface::outlined_button(
            Button::new("checkin-read")
                .label(reload_label)
                .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            modal_open || reload_disabled,
            self.busy,
            cx,
        );
        if modal_open {
            header_reload = header_reload.tab_stop(false);
        }
        let right_actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(theme::CONTROL_GAP))
            .child(header_reload)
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
            .child(header)
            // 页头与分段导航始终紧贴同一位置，消除首次配置态与有账户态的纵向跳动。
            .child(self.tabs(
                window.viewport_size().width < theme::data_row_height(1180., cx),
                cx,
            ));
        if !modal_open {
            if let Some(error) = self.admission_error {
                body = body.child(super::operations::warning(
                    "checkin-admission-error",
                    super::operations::error(cx, error),
                ));
            }
            if self.busy || self.message.is_some() {
                body = body.child(self.read_status_banner(cx));
            }
        }
        body = body.children(self.deferred_notice(cx));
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
                        .text_size(theme::text_size(theme::META_SIZE))
                        .text_color(cx.theme().muted_foreground)
                        .font_features(theme::tabular_figures())
                        .child(progress),
                );
            }
            let overview = (self.tab == CheckinTab::Overview).then_some(&self.dashboard);
            body = body.child(balances::summary(data, overview, cx));
        }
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
        if let Some(review) = &self.human
            && !modal_open
        {
            body = body.child(self.human_panel(review, false, cx));
        } else if let Some(draft) = &self.schedule_draft {
            body = body.child(self.schedule_editor(draft, window, cx));
        } else if self.confirmation.is_some() {
            body = body.child(self.entry_confirmation(cx));
        } else if let Some(id) = &self.selected
            && self.data().is_some()
        {
            if !modal_open
                && (self.operation.busy
                    || (!self.detail_replaced()
                        && self.detail_operation.as_ref().is_some_and(|(target, _)| {
                            self.record_target_for(id).as_ref() == Some(target)
                        })))
            {
                body = body.child(self.render_operation_result(cx));
            }
            let wide = viewport_width >= px(1150.)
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
            if !modal_open {
                body = body.child(self.render_operation_result(cx));
            }
            body = body.child(self.render_extended(window, cx));
        } else if self.snapshot.is_some() {
            if !modal_open
                && (self.operation.busy
                    || self.operation.result.is_some()
                    || self.operation.extended.is_some())
            {
                body = body.child(self.render_operation_result(cx));
            }
            match self.tab {
                CheckinTab::Overview => body = body.child(self.overview_panel(window, cx)),
                CheckinTab::Accounts => {
                    if self.show_overview {
                        body = body
                            .child(self.first_use(cx))
                            .child(self.builtin_catalog(viewport_width, cx));
                    } else {
                        let width = viewport_width;
                        let compact = width < theme::data_row_height(1180., cx);
                        let wide = !compact && width >= theme::data_row_height(1400., cx);
                        body = body.child(self.accounts_panel(compact, wide, cx));
                    }
                }
                CheckinTab::Providers => {
                    if let Some(data) = self.data().filter(|d| !d.providers.is_empty()) {
                        let count = data.providers.len();
                        let saved_scope = if is_chinese(cx) {
                            format!("已保存 {count} 家")
                        } else {
                            format!("{count} saved")
                        };
                        body = body
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(theme::CONTROL_GAP))
                                    .child(badge::section_heading(
                                        text(cx, "Configured providers", "已配置提供商"),
                                        Some(SharedString::from(saved_scope)),
                                        cx,
                                    ))
                                    .child(self.add_button(true, true, cx)),
                            )
                            .children(self.render_provider_rows(data, cx));
                    } else {
                        body = body.child(self.first_use(cx));
                    }
                    body = body.child(self.builtin_catalog(viewport_width, cx));
                }
                CheckinTab::Records => {
                    let wide = viewport_width >= theme::data_row_height(1280., cx);
                    body = body.child(self.records_panel(wide, cx));
                }
                CheckinTab::Schedule => body = body.child(self.schedule_panel(window, cx)),
                CheckinTab::Transfer => {}
            }
        } else if !modal_open
            && matches!(
                self.operation.extended.as_deref(),
                Some(crate::runtime::checkin::ExtendedReport::Changed { .. })
            )
        {
            // 重读失败时，关闭工具或返回页面仍能核对已经提交的删除。
            body = body.child(self.render_operation_result(cx));
        }
        page = page.child(body);
        let modal = if modal_open {
            let max_dialog_h = (f32::from(viewport_height) - 32.) * 0.88;
            Some(self.render_editor_overlay(modal_human, px(max_dialog_h.max(240.)), cx))
        } else {
            None
        };
        let drawer = if !modal_open {
            self.active_drawer_provider()
                .map(|p| self.render_catalog_drawer(p, viewport_width, modal_open, cx))
        } else {
            None
        };
        if drawer.is_none() {
            self.restore_control(window, cx);
        }
        div()
            .id("checkin-root")
            .relative()
            .size_full()
            .child(page)
            .children(drawer)
            .children(modal)
            .into_any_element()
    }

    fn read_status_banner(&self, cx: &App) -> gpui_kit::AnyElement {
        let status = self
            .message
            .map(|m| service_error(cx, m))
            .unwrap_or_else(|| text(cx, "Reading saved accounts…", "正在读取签到账户…"));
        if self.message.is_some() {
            super::operations::warning("checkin-status", status)
        } else {
            div()
                .id("checkin-status")
                .test_support()
                .role(gpui_kit::Role::Status)
                .aria_label(status)
                .child(status)
                .into_any_element()
        }
    }

    #[inline(never)]
    fn modal_read_status_banner(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let banner = self.read_status_banner(cx);
        if self.message.is_none() {
            return banner;
        }
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(theme::CONTROL_GAP))
            .child(div().min_w_0().flex_1().child(banner))
            .child(surface::outlined_button(
                Button::new("checkin-modal-retry")
                    .label(text(cx, "Retry read", "重试读取"))
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                self.busy || self.human.is_some(),
                self.busy,
                cx,
            ))
            .into_any_element()
    }

    fn render_editor_overlay(
        &self,
        modal_human: bool,
        max_dialog_h: Pixels,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        // 只做编排：内容、页头、滚动正文与弹窗外壳各自在不内联的函数里构建，
        // 使本帧在调用开户步骤渲染时不再占用大块栈。
        let Some(parts) = self.modal_content(modal_human, cx) else {
            return div().into_any_element();
        };
        let title = parts.title;
        let header = self.modal_header(title, parts.subtitle, parts.steps, cx);
        let body = self.modal_scroll_body(modal_human, parts.body, cx);
        self.modal_frame(title, header, body, parts.footer, max_dialog_h, cx)
    }

    #[inline(never)]
    fn modal_content(&self, modal_human: bool, cx: &mut Context<Self>) -> Option<ModalContent> {
        if modal_human && let Some(review) = &self.human {
            return Some(ModalContent {
                title: text(cx, "Manual verification", "人工验证"),
                subtitle: None,
                steps: None,
                body: self.human_panel(review, true, cx).into_any_element(),
                footer: None,
            });
        }
        let parts = self.render_editor_modal(cx)?;
        Some(ModalContent {
            title: parts.title,
            subtitle: parts.subtitle,
            steps: parts.steps,
            body: parts.body,
            footer: Some(parts.footer),
        })
    }

    #[inline(never)]
    fn modal_header(
        &self,
        title: &'static str,
        subtitle: Option<gpui_kit::AnyElement>,
        steps: Option<gpui_kit::AnyElement>,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let layers = theme::layers(cx);
        let busy = self.operation.foreground_busy();
        let close_label = text(cx, "Close", "关闭");
        let close_btn = div()
            .id("checkin-modal-close-tip")
            .tooltip(flat_tooltip::flat(close_label))
            .child(semantics::ghost_button(
                Button::new("checkin-modal-close")
                    .icon(IconName::Close)
                    .accessibility_label(close_label)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.human.is_some() {
                            this.end_human(cx);
                        } else if !this.operation.foreground_busy() {
                            this.close_editor();
                            cx.notify();
                        }
                    })),
                busy,
                false,
                cx,
            ));
        div()
            .flex_shrink_0()
            .px(px(20.))
            .py(px(14.))
            .border_b_1()
            .border_color(layers.divider.color())
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .id("checkin-modal-title")
                                    .role(gpui_kit::Role::Heading)
                                    .aria_level(2)
                                    .text_size(theme::text_size(theme::SECTION_TITLE_SIZE))
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .children(subtitle),
                    )
                    .child(div().flex().flex_shrink_0().items_center().child(close_btn)),
            )
            .children(steps)
            .into_any_element()
    }

    #[inline(never)]
    fn modal_scroll_body(
        &self,
        modal_human: bool,
        content: gpui_kit::AnyElement,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let mut scroll_body = div()
            .id("checkin-modal-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(20.))
            .py(px(16.))
            .flex()
            .flex_col()
            .gap(px(theme::CONTROL_GAP + 2.));
        if let Some(error) = self.admission_error {
            scroll_body = scroll_body.child(super::operations::warning(
                "checkin-admission-error",
                super::operations::error(cx, error),
            ));
        }
        if self.busy || self.message.is_some() {
            scroll_body = scroll_body.child(self.modal_read_status_banner(cx));
        }
        if !modal_human
            && (!self.enrolling()
                || self.operation.busy
                || matches!(self.operation.result, Some(Err(_))))
        {
            scroll_body = scroll_body.child(self.render_operation_result(cx));
        }
        scroll_body.child(content).into_any_element()
    }

    #[inline(never)]
    fn modal_frame(
        &self,
        title: &'static str,
        header: gpui_kit::AnyElement,
        body: gpui_kit::AnyElement,
        footer: Option<gpui_kit::AnyElement>,
        max_dialog_h: Pixels,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let layers = theme::layers(cx);
        let editor_focus = self
            .editor
            .as_ref()
            .map(|e| e.focus.clone())
            .unwrap_or_else(|| self.focus.clone());
        let dialog_surface = div()
            .id("checkin-modal-dialog")
            .test_support()
            .role(gpui_kit::Role::Dialog)
            .aria_label(title)
            .w_full()
            .max_h(max_dialog_h)
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(layers.flyout.color())
            .border_1()
            .border_color(layers.stroke_strong.color())
            .rounded(px(theme::INPUT_RADIUS))
            .shadow(theme::modal_shadow(cx))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|this, event: &gpui_kit::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    if this.human.is_some() {
                        this.end_human(cx);
                        cx.stop_propagation();
                    } else if !this.operation.foreground_busy() {
                        this.close_editor();
                        cx.stop_propagation();
                        cx.notify();
                    }
                }
            }))
            .child(header)
            .child(body)
            .when_some(footer, |d, footer| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .px(px(20.))
                        .py(px(12.))
                        .border_t_1()
                        .border_color(layers.divider.color())
                        .child(footer),
                )
            });
        let dialog = div()
            .w(px(560.))
            .max_w_full()
            .child(dialog_surface)
            .focus_trap("checkin-modal-trap", &editor_focus);
        div()
            .id("checkin-modal-backdrop")
            .test_support()
            .absolute()
            .inset_0()
            .occlude()
            .bg(theme::modal_backdrop(cx))
            .flex()
            .items_center()
            .justify_center()
            .p(px(16.))
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if !this.operation.foreground_busy() {
                        if this.human.is_some() {
                            this.end_human(cx);
                        } else {
                            this.close_editor();
                            cx.notify();
                        }
                    }
                    cx.stop_propagation();
                }),
            )
            .child(dialog)
            .into_any_element()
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
                    .child(self.add_button(false, false, cx))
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
            .gap(px(8.))
            .px(px(14.))
            .py(px(10.))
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
                .px(px(14.))
                .py(px(12.))
                .gap(px(8.))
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

/// 设置弹窗的内容部分：编辑器或人工验证面板。
struct ModalContent {
    title: &'static str,
    subtitle: Option<gpui_kit::AnyElement>,
    steps: Option<gpui_kit::AnyElement>,
    body: gpui_kit::AnyElement,
    footer: Option<gpui_kit::AnyElement>,
}
