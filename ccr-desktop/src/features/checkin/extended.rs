//! Native account tools. Secret fields start empty and are released on leaving.
use super::*;
#[path = "inspection.rs"]
mod inspection;
#[path = "transfer.rs"]
mod transfer;
use crate::runtime::checkin::{ExtendedCommand, ExtendedReport, Operation, OperationError};
use ccr_checkin::managers::checkin::export_manager::ImportSession;
use gpui_kit::component::{
    FocusTrapElement,
    input::{Input, InputState},
};
use gpui_kit::{AppContext, Entity};
use std::collections::BTreeSet;

pub(super) struct ExtendedUi {
    pub(super) accounts: BTreeSet<String>,
    provider: Option<crate::runtime::checkin::EnrollmentTarget>,
    path: Entity<InputState>,
    _path_changed: Subscription,
    preview: PreviewRead,
    pub(super) hide_previous: bool,
    refocus_path: bool,
    cookies: Entity<InputState>,
    pending: Option<ExtendedCommand>,
    enter_confirmation: bool,
    focus: FocusHandle,
    clear_after: bool,
    show_waf_status: bool,
}
#[derive(Default)]
struct PreviewRead {
    request: Option<u64>,
    source: Option<std::path::PathBuf>,
    task: Option<Task<()>>,
    session: Option<Arc<ImportSession>>,
    error: Option<OperationError>,
    picking: bool,
}

impl ExtendedUi {
    pub(super) fn has_transfer_draft(&self, cx: &App) -> bool {
        self.pending.is_some()
            || self.preview.request.is_some()
            || self.preview.session.is_some()
            || !self.path.read(cx).value().is_empty()
    }

    pub(super) fn blocks_jobs(&self) -> bool {
        self.pending.is_some() || self.preview.request.is_some()
    }
}

impl CheckinView {
    pub(super) fn open_provider_verification(
        &mut self,
        target: crate::runtime::checkin::EnrollmentTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_extended(window, cx);
        if let Some(editor) = &mut self.extended {
            editor.provider = Some(target);
        }
        self.scroll.set_offset(Default::default());
    }

    pub(super) fn open_extended(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = cx.new(|cx| InputState::new(window, cx));
        let path_changed =
            cx.subscribe(&path, |this, input, event, cx| {
                if matches!(event, InputEvent::Change)
                    && let Some(editor) = &mut this.extended
                    && !this.operation.busy
                    && editor.pending.is_none()
                    && editor.preview.source.as_deref().is_none_or(|reviewed| {
                        reviewed.as_os_str() != input.read(cx).value().as_str()
                    })
                {
                    editor.preview = PreviewRead::default();
                    editor.hide_previous = true;
                    cx.notify();
                }
            });
        self.extended = Some(ExtendedUi {
            accounts: BTreeSet::new(),
            provider: None,
            path,
            _path_changed: path_changed,
            preview: Default::default(),
            hide_previous: false,
            refocus_path: false,
            cookies: cx.new(|cx| InputState::new(window, cx).masked(true)),
            pending: None,
            enter_confirmation: false,
            focus: cx.focus_handle(),
            clear_after: false,
            show_waf_status: false,
        });
        self.observe(cx);
        self.operation = self.services.checkin_operation_state();
        cx.notify();
    }
    fn propose_extended(&mut self, command: ExtendedCommand, cx: &mut Context<Self>) {
        if self.operation.busy {
            return;
        }
        if let Some(editor) = &mut self.extended {
            editor.hide_previous = true;
            editor.pending = Some(command);
            editor.enter_confirmation = true;
            if self.tab == CheckinTab::Transfer {
                self.scroll.set_offset(Default::default());
            }
        }
        cx.notify();
    }
    pub(super) fn render_extended(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let Some(editor) = &mut self.extended else {
            return div().into_any_element();
        };
        if editor.refocus_path && !self.operation.busy {
            use gpui_kit::Focusable;
            editor.refocus_path = false;
            window.focus(&editor.path.read(cx).focus_handle(cx), cx);
        }
        if editor.clear_after && !self.operation.busy {
            editor.clear_after = false;
            if self.operation.result.is_some_and(|result| result.is_ok()) {
                editor
                    .cookies
                    .update(cx, |state, cx| state.set_value("", window, cx));
            }
        }
        let blocked = self.operation.busy || editor.pending.is_some();
        let mut root = div()
            .id("checkin-extended")
            .test_support()
            .flex()
            .flex_col()
            .gap(px(theme::CONTROL_GAP))
            .items_start()
            .flex_shrink_0()
            .on_key_down(cx.listener(|this, event: &gpui_kit::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape"
                    && let Some(editor) = &mut this.extended
                    && (editor.pending.is_some()
                        || editor.preview.session.is_some()
                        || editor.preview.request.is_some())
                {
                    this.cancel_tools();
                    cx.stop_propagation();
                    cx.notify();
                }
            }));
        if self.tab == CheckinTab::Transfer {
            root = root
                .w_full()
                .min_w_0()
                .p(px(12.))
                .bg(theme::layers(cx).sheet_solid.color());
        }
        if self.tab != CheckinTab::Transfer {
            root = root.child(semantics::ghost_button(
                Button::new("checkin-tools-close")
                    .label(if self.tab == CheckinTab::Providers {
                        text(cx, "Back to providers", "返回提供商")
                    } else {
                        text(cx, "Back to accounts", "返回账户")
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.tab == CheckinTab::Providers {
                            this.extended = None;
                            this.admission_error = None;
                            this.close_editor();
                            cx.notify();
                        } else {
                            this.switch_tab(CheckinTab::Accounts, window, cx);
                        }
                    })),
                blocked,
                false,
                cx,
            ));
        }
        if self
            .extended
            .as_ref()
            .is_some_and(|editor| editor.pending.is_some())
        {
            return root
                .children(self.render_extended_confirmation(window, cx))
                .into_any_element();
        }
        if self.tab == CheckinTab::Transfer {
            return root
                .children(self.render_transfer_controls(cx))
                .children(self.render_extended_results(cx))
                .into_any_element();
        }
        if let Some(snapshot) = self.data() {
            if self.tab != CheckinTab::Providers {
                root = root.children(self.render_batch_accounts(snapshot, cx));
                root = root.children(self.render_selected_account_links(cx));
            }
            root = root.children(self.render_waf_controls(snapshot, cx));
        }
        root = root.child(self.render_inspection(cx));
        root = root.children(self.render_extended_results(cx));
        root.into_any_element()
    }

    fn submit_extended_confirmation(&mut self, cx: &mut Context<Self>) {
        if self.operation.busy || self.busy {
            return;
        }
        let Some(command) = self
            .extended
            .as_mut()
            .and_then(|editor| editor.pending.take())
        else {
            return;
        };
        let clear_after = matches!(command, ExtendedCommand::WafSave { .. });
        let mut reviewed = Some(Operation::Extended(command));
        self.try_start(&mut reviewed, cx);
        let Some(editor) = &mut self.extended else {
            return;
        };
        if let Some(Operation::Extended(command)) = reviewed {
            editor.pending = Some(command);
            return;
        }
        editor.hide_previous = false;
        editor.clear_after = clear_after;
        if self.tab == CheckinTab::Transfer {
            editor.preview = PreviewRead {
                source: Some(editor.path.read(cx).value().as_str().into()),
                ..Default::default()
            };
            editor.refocus_path = true;
        }
    }

    fn render_extended_confirmation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui_kit::AnyElement> {
        let mut children = Vec::new();
        let Some(editor) = &mut self.extended else {
            return children;
        };

        if editor.enter_confirmation {
            editor.enter_confirmation = false;
            window.focus(&editor.focus, cx);
        }
        let message = match editor.pending.as_ref() {
            Some(ExtendedCommand::Checkin(_)) => text(
                cx,
                "Send check-in requests for the selected accounts? Each outcome is retained.",
                "向所选账户发送签到请求？每个账户的结果都会保留。",
            ),
            Some(ExtendedCommand::ExportStats(_)) => text(
                cx,
                "Export today's counts only? No names, credentials, balances or history. Choose a new file.",
                "仅导出今日计数？不含名称、凭据、余额和流水。目标必须为新文件。",
            ),
            Some(ExtendedCommand::Export(_)) => text(
                cx,
                "Export sites, account names, user IDs and encrypted cookies? Keep this file private. Another device cannot decrypt it without the original key. Excludes token accounts, history, balances, cache and credentials from extensions.",
                "导出站点、账户名、用户 ID 和加密 Cookies？请妥善保管文件。其他设备没有原密钥无法解密。不含令牌账户、流水、余额、缓存或扩展凭据。",
            ),
            Some(ExtendedCommand::Restore(_)) => text(
                cx,
                "Undo the last import in the shared desktop database? A verified backup is taken first. Only providers and accounts revert, including removing newly imported rows. History, balances and other features stay unchanged. Original key required.",
                "撤销共享桌面库的上次导入？先校验当前库备份，再还原站点和账户并移除本次新增项。保留流水、余额和其他功能的数据。恢复凭据需要原密钥。",
            ),
            Some(ExtendedCommand::Import { session, .. }) if session.target_missing() => text(
                cx,
                "Create the local database and import? No prior database to back up.",
                "新建本机数据库并导入？首次建库，没有旧库可备份。",
            ),
            Some(ExtendedCommand::Import {
                overwrite: true, ..
            }) => text(
                cx,
                "Overwrite matching local sites and accounts? This can replace credentials and change account links. A full database backup is verified first.",
                "覆盖冲突的站点和账户？这可能替换凭据并改变账户归属。提交前会创建并校验整库备份。",
            ),
            Some(ExtendedCommand::Import { .. }) => text(
                cx,
                "Import and skip conflicts? A verified database backup is saved first.",
                "导入并跳过冲突？提交前将保存经验证的数据库备份。",
            ),
            Some(ExtendedCommand::WafDelete(_)) => text(
                cx,
                "Clear both WAF and Cloudflare caches for the selected site?",
                "清除此站点的 WAF 和 Cloudflare 验证缓存？",
            ),
            _ => text(
                cx,
                "Update the selected site's verification cookies?",
                "更新此站点的验证 Cookie？",
            ),
        };
        if let Some(ExtendedCommand::Restore(point)) = &editor.pending {
            children.push(transfer_status(
                "checkin-restore-source",
                format!(
                    "{} · {}\nbackups/{}",
                    text(cx, "Verified full database backup", "完整数据库备份已核验"),
                    point.created_at.format("%Y-%m-%d %H:%M:%S UTC"),
                    point.file
                ),
            ));
        }
        children.push(
            (div()
                .flex()
                .flex_col()
                .min_w_0()
                .max_w_full()
                .gap(px(theme::CONTROL_GAP))
                .child(super::operations::warning("checkin-transfer-risk", message))
                .child(semantics::button(
                    Button::new("checkin-tools-cancel")
                        .label(text(cx, "Cancel", "取消"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.cancel_tools();
                            cx.notify();
                        })),
                    false,
                    false,
                    cx,
                ))
                .child(semantics::button(
                    Button::new("checkin-tools-confirm")
                        .label(
                            if matches!(editor.pending, Some(ExtendedCommand::Restore(_))) {
                                text(cx, "Restore configuration", "恢复配置")
                            } else if matches!(
                                editor.pending,
                                Some(ExtendedCommand::Import {
                                    overwrite: true,
                                    ..
                                })
                            ) {
                                text(cx, "Confirm overwrite", "确认覆盖")
                            } else if matches!(editor.pending, Some(ExtendedCommand::Import { .. }))
                            {
                                text(cx, "Commit import", "提交导入")
                            } else {
                                text(cx, "Confirm", "确认")
                            },
                        )
                        .primary()
                        .on_click(
                            cx.listener(|this, _, _, cx| this.submit_extended_confirmation(cx)),
                        ),
                    self.operation.busy || self.busy,
                    false,
                    cx,
                ))
                .focus_trap("checkin-tools-trap", &editor.focus))
            .into_any_element(),
        );

        children
    }

    pub(super) fn confirm_change(
        &mut self,
        action: crate::runtime::checkin::AccountChange,
        ids: BTreeSet<String>,
        source: &str,
        cx: &mut Context<Self>,
    ) {
        use crate::runtime::checkin::{AccountChange, ChangeTarget, MAX_JOB_TARGETS};
        let by_id: std::collections::BTreeMap<_, _> =
            self.rows().iter().map(|row| (&row.id, row)).collect();
        let targets: Vec<_> = ids
            .iter()
            .filter_map(|id| by_id.get(id).copied().map(ChangeTarget::from))
            .collect();
        if targets.is_empty() || targets.len() != ids.len() || targets.len() > MAX_JOB_TARGETS {
            self.message = Some(
                "Review the accounts and select up to 1,000. / 请重新核对并选择最多 1000 个账户",
            );
            cx.notify();
            return;
        }
        let title = match action {
            AccountChange::Delete => text(
                cx,
                "Back up the local database, then delete these accounts, credentials, notes, groups, tags, check-in records and balance history?",
                "备份本机数据库后，删除以下账户、凭据、备注、分组、标签、签到记录和余额历史？",
            ),
            AccountChange::Enabled(true) => text(cx, "Enable these accounts?", "启用以下账户？"),
            AccountChange::Enabled(false) => text(cx, "Disable these accounts?", "停用以下账户？"),
        };
        let names = targets
            .iter()
            .map(ChangeTarget::label)
            .collect::<Vec<_>>()
            .join("\n");
        let notice = format!("{title} · {}\n{names}", targets.len());
        self.confirm_entry(
            Operation::Extended(ExtendedCommand::Change(action, targets)),
            notice,
            source,
            cx,
        );
    }

    fn render_batch_accounts(
        &self,
        snapshot: &CheckinData,
        cx: &mut Context<Self>,
    ) -> Vec<gpui_kit::AnyElement> {
        let mut children = Vec::new();
        let Some(editor) = &self.extended else {
            return children;
        };
        let blocked = self.operation.busy || editor.pending.is_some();
        let chosen = &editor.accounts;

        children.push(
            (text(
                cx,
                "Select accounts for batch operations",
                "选择需要批量操作的账户",
            ))
            .into_any_element(),
        );
        for (index, account) in snapshot.accounts.iter().enumerate() {
            let id = account.id.clone();
            let selected = chosen.contains(&id);
            children.push(
                (semantics::button(
                    Button::new(SharedString::from(format!("checkin-select-{index}")))
                        .label(account.name.clone())
                        .ghost()
                        .selected(selected)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(editor) = &mut this.extended
                                && !editor.accounts.insert(id.clone())
                            {
                                editor.accounts.remove(&id);
                            }
                            cx.notify();
                        })),
                    blocked,
                    false,
                    cx,
                ))
                .into_any_element(),
            );
        }
        children.push(
            (div()
                .flex()
                .flex_wrap()
                .gap(px(theme::CONTROL_GAP))
                .child(self.job_button(
                    "checkin-batch-run",
                    text(cx, "Check in selected", "签到所选账户"),
                    crate::runtime::checkin::JobAction::Checkin,
                    crate::runtime::checkin::JobScope::Selected(chosen.clone()),
                    false,
                    cx,
                ))
                .child(
                    self.origin_control(
                        "batch-delete",
                        semantics::button(
                            Button::new("checkin-batch-delete")
                                .label(text(cx, "Delete selected", "删除所选账户"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(editor) = &this.extended {
                                        this.confirm_change(
                                            crate::runtime::checkin::AccountChange::Delete,
                                            editor.accounts.clone(),
                                            "batch-delete",
                                            cx,
                                        );
                                    }
                                })),
                            blocked || chosen.is_empty(),
                            false,
                            cx,
                        ),
                    ),
                )
                .child(semantics::button(
                    Button::new("checkin-today-stats")
                        .label(text(cx, "Today's statistics", "今日统计"))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.open_records(None, window, cx)),
                        ),
                    blocked,
                    false,
                    cx,
                )))
            .into_any_element(),
        );
        children.push(
            (semantics::button(
                Button::new("checkin-balance-stats")
                    .label(text(
                        cx,
                        "Saved balance totals by currency",
                        "按货币统计已保存余额",
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.scroll.set_offset(Default::default());
                        this.refresh(cx);
                    })),
                blocked,
                false,
                cx,
            ))
            .into_any_element(),
        );

        children
    }

    fn render_selected_account_links(&self, cx: &mut Context<Self>) -> Vec<gpui_kit::AnyElement> {
        let mut children = Vec::new();
        let Some(editor) = &self.extended else {
            return children;
        };
        let blocked = self.operation.busy || editor.pending.is_some();
        let chosen = &editor.accounts;
        if chosen.len() == 1 {
            let account = chosen.first().cloned().unwrap_or_default();
            let balance = account.clone();
            let records = self.record_target_for(&account);
            let records_blocked = blocked || records.is_none();
            children.push(
                (div()
                    .flex()
                    .flex_wrap()
                    .gap(px(theme::CONTROL_GAP))
                    .child(
                        self.origin_control(
                            "checkin-history",
                            semantics::button(
                                Button::new("checkin-history")
                                    .label(text(cx, "Saved balance history", "已保存余额历史"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_account_detail(&balance, "checkin-history", cx);
                                        this.history.show_samples = true;
                                    })),
                                blocked,
                                false,
                                cx,
                            ),
                        ),
                    )
                    .child(semantics::button(
                        Button::new("checkin-cdk-records")
                            .label(text(cx, "Check-in records", "签到记录"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_records(records.clone(), window, cx)
                            })),
                        records_blocked,
                        false,
                        cx,
                    )))
                .into_any_element(),
            );
            let key = format!("tools-detail-{}", account_control_id(&account));
            let source = key.clone();
            children.push(
                self.origin_control(
                    &key,
                    semantics::ghost_button(
                        Button::new("checkin-tools-detail")
                            .label(text(cx, "Open account details", "打开账户详情"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_account_detail(&account, &source, cx)
                            })),
                        blocked,
                        false,
                        cx,
                    ),
                )
                .into_any_element(),
            );
        }

        children
    }

    fn render_waf_controls(
        &self,
        snapshot: &CheckinData,
        cx: &mut Context<Self>,
    ) -> Vec<gpui_kit::AnyElement> {
        let mut children = Vec::new();
        let Some(editor) = &self.extended else {
            return children;
        };
        let blocked = self.operation.busy || editor.pending.is_some();
        let cookies = editor.cookies.clone();
        let provider = editor.provider.clone();
        children.push((text(cx, "WAF cookies", "WAF Cookies")).into_any_element());
        for (index, item) in snapshot.providers.iter().enumerate() {
            let id = item.target.clone();
            children.push(
                (semantics::button(
                    Button::new(SharedString::from(format!("checkin-waf-provider-{index}")))
                        .label(item.address_label(cx))
                        .selected(provider.as_ref() == Some(&id))
                        .ghost()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(editor) = &mut this.extended {
                                editor.provider = Some(id.clone());
                                if this.tab == CheckinTab::Providers {
                                    editor.accounts.clear();
                                }
                                editor.cookies =
                                    cx.new(|cx| InputState::new(window, cx).masked(true));
                            }
                            cx.notify();
                        })),
                    blocked,
                    false,
                    cx,
                ))
                .into_any_element(),
            );
        }
        children.push(
            (semantics::button(
                Button::new("checkin-waf-status")
                    .label(text(cx, "Read WAF cache status", "读取 WAF 缓存状态"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(editor) = &mut this.extended {
                            editor.show_waf_status = true;
                        }
                        this.refresh(cx);
                    })),
                blocked,
                false,
                cx,
            ))
            .into_any_element(),
        );
        if editor.show_waf_status {
            for item in &snapshot.providers {
                let status = |cached| {
                    if cached {
                        text(
                            cx,
                            "Unexpired cache · not validated",
                            "缓存未过期，尚未校验",
                        )
                    } else {
                        text(cx, "Missing or expired", "缺失或过期")
                    }
                };
                let mut label = format!(
                    "{} · WAF · {} · Cloudflare · {}",
                    item.name,
                    status(item.waf_cached),
                    status(item.cf_cached)
                );
                if !item.waf_cookie_names.is_empty() {
                    label.push_str(&format!(" · {}", item.waf_cookie_names.join(", ")));
                }
                children.push(
                    div()
                        .id(format!("checkin-waf-status-{}", item.id))
                        .test_support()
                        .role(gpui_kit::Role::Status)
                        .aria_label(label.clone())
                        .child(label)
                        .into_any_element(),
                );
            }
        }
        let site = provider
            .as_ref()
            .and_then(|id| snapshot.providers.iter().find(|p| p.target == *id));
        if let Some(site) = site {
            let names = if site.waf_cookie_names.is_empty() {
                "cf_clearance".to_owned()
            } else {
                site.waf_cookie_names.join(", ")
            };
            children.push(
                format!(
                    "{} · {} · {names}",
                    site.address_label(cx),
                    text(
                        cx,
                        "Challenge cookie string or JSON only. Exclude session credentials",
                        "仅填写验证 Cookie 串或 JSON，请勿填写会话凭据"
                    )
                )
                .into_any_element(),
            );
        }
        children.push(
            (Input::new(&cookies)
                .id("checkin-waf-cookies")
                .aria_label(text(
                    cx,
                    "WAF cookies (Cookie string or JSON)",
                    "WAF Cookies（Cookie 串或 JSON）",
                ))
                .disabled(blocked))
            .into_any_element(),
        );
        if let Some(site) = site
            && let Some(id) = provider.filter(|p| p.available())
        {
            let delete = id.clone();
            let open_id = id.clone();
            let blocked_ids: BTreeSet<String> = snapshot
                .accounts
                .iter()
                .filter(|a| {
                    a.provider_id == site.id
                        && a.enabled
                        && a.today == ccr_checkin::record_manager::AccountDay::Verification
                })
                .map(|a| a.id.clone())
                .collect();
            let mut action_row = div()
                .flex()
                .flex_wrap()
                .gap(px(theme::CONTROL_GAP))
                .child(surface::outlined_button(
                    Button::new("checkin-waf-save")
                        .label(text(cx, "Save verification cookies", "保存验证 Cookie"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(editor) = &this.extended {
                                let value = ccr_core::Secret::new(
                                    editor.cookies.read(cx).value().to_string(),
                                );
                                this.propose_extended(
                                    ExtendedCommand::WafSave {
                                        provider: id.clone(),
                                        cookies: value,
                                    },
                                    cx,
                                );
                            }
                        })),
                    blocked,
                    false,
                    cx,
                ))
                .child(surface::outlined_button(
                    Button::new("checkin-waf-open-site")
                        .label(text(cx, "Open site in browser", "在浏览器打开站点"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_site_in_browser(open_id.clone(), cx);
                        })),
                    blocked || !site.enabled,
                    false,
                    cx,
                ))
                .child(surface::outlined_button(
                    Button::new("checkin-waf-delete")
                        .label(text(cx, "Clear verification caches", "清除验证缓存"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.propose_extended(ExtendedCommand::WafDelete(delete.clone()), cx)
                        })),
                    blocked,
                    false,
                    cx,
                ));
            if (site.waf_cached || site.cf_cached) && !blocked_ids.is_empty() {
                action_row = action_row.child(self.job_button(
                    "checkin-waf-retry-blocked",
                    text(cx, "Retry blocked accounts", "重试受阻账户"),
                    crate::runtime::checkin::JobAction::Checkin,
                    crate::runtime::checkin::JobScope::Selected(blocked_ids),
                    false,
                    cx,
                ));
            }
            children.push(action_row.into_any_element());
        }

        if self.tab == CheckinTab::Providers
            && let Some(site) = site
        {
            let mut accounts = div().flex().flex_wrap().gap(px(theme::CONTROL_GAP));
            for (index, account) in snapshot
                .accounts
                .iter()
                .filter(|a| a.provider_id == site.id)
                .enumerate()
            {
                let id = account.id.clone();
                accounts = accounts.child(semantics::button(
                    Button::new(format!("checkin-verification-account-{index}"))
                        .label(account.name.clone())
                        .selected(editor.accounts.contains(&id))
                        .ghost()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(editor) = &mut this.extended {
                                editor.accounts.clear();
                                editor.accounts.insert(id.clone());
                                cx.notify();
                            }
                        })),
                    blocked,
                    false,
                    cx,
                ));
            }
            children.push(accounts.into_any_element());
        }
        vec![
            surface::surface_card(cx)
                .p(px(12.))
                .flex()
                .flex_col()
                .gap(px(theme::CONTROL_GAP))
                .children(children)
                .into_any_element(),
        ]
    }

    fn render_transfer_controls(&self, cx: &mut Context<Self>) -> Vec<gpui_kit::AnyElement> {
        let mut children = Vec::new();
        let Some(editor) = &self.extended else {
            return children;
        };
        let blocked =
            self.operation.busy || editor.pending.is_some() || editor.preview.request.is_some();
        let path = editor.path.clone();

        children.push(
            (text(
                cx,
                "Choose a configuration or new export file, or enter an absolute path.",
                "选择配置文件、新的导出文件或手动输入绝对路径。",
            ))
            .into_any_element(),
        );
        children.push(
            (Input::new(&path)
                .id("checkin-transfer-path")
                .aria_label(text(cx, "Absolute file path", "文件绝对路径"))
                .w_full()
                .disabled(blocked))
            .into_any_element(),
        );
        let mut actions = div()
            .flex()
            .flex_wrap()
            .gap(px(theme::CONTROL_GAP))
            .child(semantics::button(
                Button::new("checkin-choose-file")
                    .label(text(cx, "Choose file…", "选择文件…"))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.pick_transfer(false, window, cx)),
                    ),
                blocked,
                false,
                cx,
            ))
            .child(semantics::button(
                Button::new("checkin-choose-destination")
                    .label(text(cx, "Save as…", "另存为…"))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.pick_transfer(true, window, cx)),
                    ),
                blocked || self.data().is_none(),
                false,
                cx,
            ))
            .child(semantics::button(
                Button::new("checkin-import-preview")
                    .label(text(cx, "Preview import", "预览导入"))
                    .on_click(cx.listener(|this, _, _, cx| this.preview_import(cx))),
                blocked,
                false,
                cx,
            ));
        for (id, label, stats) in [
            (
                "checkin-export",
                text(cx, "Export encrypted configuration", "导出加密配置"),
                false,
            ),
            (
                "checkin-export-stats",
                text(cx, "Export today's statistics", "导出今日统计"),
                true,
            ),
        ] {
            actions = actions.child(semantics::button(
                Button::new(id)
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(editor) = &this.extended {
                            let path = editor.path.read(cx).value().to_string().into();
                            let command = if stats {
                                ExtendedCommand::ExportStats(path)
                            } else {
                                ExtendedCommand::Export(path)
                            };
                            this.propose_extended(command, cx);
                        }
                    })),
                blocked || self.data().is_none(),
                false,
                cx,
            ));
        }
        actions = actions.child(
            self.origin_control(
                "restore-backup",
                semantics::button(
                    Button::new("checkin-restore-review")
                        .label(text(cx, "Review last import backup", "核对上次导入备份"))
                        .on_click(cx.listener(|this, _, _, cx| this.review_backup(cx))),
                    blocked,
                    false,
                    cx,
                ),
            ),
        );
        children.push(actions.into_any_element());

        if editor.preview.request.is_some() {
            let message = if editor.preview.picking {
                text(cx, "Waiting for the file picker…", "正在等待文件选择…")
            } else {
                text(cx, "Verifying local files…", "正在核验本机文件…")
            };
            children.push(transfer_status("checkin-transfer-busy", message.to_owned()));
        }
        if let Some(error) = editor.preview.error {
            children.push(super::operations::warning(
                "checkin-import-error",
                super::operations::error(cx, error),
            ));
        }
        if let Some(session) = &editor.preview.session {
            let p = &session.preview;
            let target = if session.target_missing() {
                text(
                    cx,
                    "Database will be created on this device.",
                    "将在本机创建数据库。",
                )
            } else {
                text(
                    cx,
                    "Target is the existing local database.",
                    "目标为已有本机数据库。",
                )
            };
            let summary = format!(
                "{}\n{} {} · {} {} · {} {} · {} {}\n{} {}",
                target,
                text(cx, "New providers", "新增提供商"),
                p.new_providers,
                text(cx, "Provider conflicts", "提供商冲突"),
                p.conflicting_providers,
                text(cx, "New accounts", "新增账户"),
                p.new_accounts,
                text(cx, "Account conflicts", "账户冲突"),
                p.conflicting_accounts,
                text(cx, "Skipped by default", "默认跳过"),
                p.conflicting_providers + p.conflicting_accounts
            );
            children.push(transfer_status("checkin-import-summary", summary));
            if p.new_accounts + p.conflicting_accounts > 0 {
                children.push(
                    if p.keys_encrypted {
                        text(
                            cx,
                            "Encrypted cookies require this device’s original key.",
                            "加密 Cookies 需要本机原密钥。",
                        )
                    } else {
                        text(
                            cx,
                            "The source contains plaintext cookies.",
                            "源文件含明文 Cookies。",
                        )
                    }
                    .into_any_element(),
                );
            }
            for overwrite in [false, true] {
                if overwrite && p.conflicting_accounts + p.conflicting_providers == 0 {
                    continue;
                }
                let session = session.clone();
                let button = Button::new(if overwrite {
                    "checkin-import-overwrite"
                } else {
                    "checkin-import-skip"
                })
                .label(if overwrite {
                    text(cx, "Overwrite conflicts…", "覆盖冲突…")
                } else {
                    text(cx, "Import · skip conflicts", "导入 · 跳过冲突")
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.propose_extended(
                        ExtendedCommand::Import {
                            session: session.clone(),
                            overwrite,
                        },
                        cx,
                    )
                }));
                let button = if overwrite { button } else { button.primary() };
                children.push(semantics::button(button, blocked, false, cx).into_any_element());
            }
        }
        if editor.preview.request.is_some() || editor.preview.session.is_some() {
            children.push(
                semantics::ghost_button(
                    Button::new("checkin-import-cancel")
                        .label(text(cx, "Cancel preview", "取消预览"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.cancel_tools();
                            cx.notify();
                        })),
                    false,
                    false,
                    cx,
                )
                .into_any_element(),
            );
        }
        children
    }

    fn render_extended_results(&self, cx: &mut Context<Self>) -> Vec<gpui_kit::AnyElement> {
        let mut children = Vec::new();
        if self.tab == CheckinTab::Transfer
            && (self.extended.as_ref().is_some_and(|e| e.hide_previous)
                || !matches!(
                    self.operation.extended.as_deref(),
                    Some(
                        ExtendedReport::Imported(_)
                            | ExtendedReport::Exported { .. }
                            | ExtendedReport::Restored { .. }
                    )
                ))
        {
            return children;
        }
        if let Some(report) = self.operation.extended.clone() {
            match report.as_ref() {
                ExtendedReport::Inspection(report) => {
                    children.push((self.render_inspection_report(report, cx)).into_any_element());
                }
                ExtendedReport::Batch(items) => {
                    for item in items {
                        children.push(
                            (format!(
                                "{}: {}",
                                item.account,
                                match item.result {
                                    Ok(value) => super::operations::status(cx, value),
                                    Err(error) => super::operations::error(cx, error),
                                }
                            ))
                            .into_any_element(),
                        );
                    }
                }
                ExtendedReport::Changed { .. } => {}
                ExtendedReport::WafSaved(target) => {
                    if self
                        .extended
                        .as_ref()
                        .and_then(|editor| editor.provider.as_ref())
                        != Some(target)
                        || !self
                            .data()
                            .is_some_and(|data| data.providers.iter().any(|p| &p.target == target))
                    {
                        return children;
                    }
                    children.push(super::operations::feedback(
                        "checkin-waf-updated",
                        text(cx, "WAF cache updated.", "WAF 缓存已更新。"),
                        true,
                    ));
                }
                ExtendedReport::Exported { stats } => {
                    if self.tab == CheckinTab::Transfer {
                        let message = if *stats {
                            text(cx, "Today's statistics exported.", "已导出今日统计。")
                        } else {
                            text(cx, "Encrypted configuration exported.", "已导出加密配置。")
                        };
                        children.push(transfer_status("checkin-export-receipt", message.into()));
                    }
                }
                ExtendedReport::Restored { source, rollback } => {
                    if self.tab == CheckinTab::Transfer {
                        children.push(transfer_status(
                            "checkin-restore-receipt",
                            format!(
                                "{}\nbackups/{source}\n{} · {}\nbackups/{}",
                                text(
                                    cx,
                                    "Providers and accounts restored from",
                                    "提供商和账户已恢复，来源为"
                                ),
                                text(
                                    cx,
                                    "Verified full backup before recovery",
                                    "恢复前完整库备份已校验"
                                ),
                                rollback.created_at.format("%Y-%m-%d %H:%M:%S UTC"),
                                rollback.file
                            ),
                        ));
                    }
                }
                ExtendedReport::Imported(receipt) => {
                    if self.tab == CheckinTab::Transfer {
                        let count = &receipt.counts;
                        let title = if count.success {
                            text(cx, "Last successful import", "上次成功导入")
                        } else {
                            text(
                                cx,
                                "Last import stopped before completion",
                                "上次导入未完成",
                            )
                        };
                        let backup = match receipt.backup.as_ref() {
                            Some(info) => format!(
                                "{} · {}\nbackups/{}\n{}",
                                text(cx, "Verified full database backup", "已验证完整数据库备份"),
                                info.created_at.format("%Y-%m-%d %H:%M:%S UTC"),
                                info.file,
                                text(
                                    cx,
                                    "Recovery requires the original device key.",
                                    "恢复凭据需要本机原密钥。"
                                )
                            ),
                            None => text(
                                cx,
                                "No prior database to back up.",
                                "首次建库，没有旧库可备份。",
                            )
                            .to_owned(),
                        };
                        let summary = format!(
                            "{title}\n{} {} · {} {} · {} {} · {} {}\n{backup}",
                            text(cx, "Providers imported", "已导入提供商"),
                            count.providers_imported,
                            text(cx, "Providers skipped", "跳过提供商"),
                            count.providers_skipped,
                            text(cx, "Accounts imported", "已导入账户"),
                            count.accounts_imported,
                            text(cx, "Accounts skipped", "跳过账户"),
                            count.accounts_skipped,
                        );
                        children.push(transfer_status("checkin-import-receipt", summary));
                    }
                }
                ExtendedReport::CdkSaved { account, target } => {
                    if !self.report_matches(account, target) {
                        return children;
                    }
                    children.push(
                        (text(cx, "CDK credentials saved.", "CDK 凭据已保存。")).into_any_element(),
                    );
                }
                ExtendedReport::Recharged {
                    success,
                    account,
                    target,
                } => {
                    if self.report_matches(account, target) {
                        children.push(Self::redemption_feedback(*success, cx));
                    }
                }
            }
        }

        children
    }
}

fn transfer_status(id: &'static str, message: String) -> gpui_kit::AnyElement {
    use gpui_kit::component::{Icon, IconName};
    div()
        .id(id)
        .test_support()
        .role(gpui_kit::Role::Status)
        .aria_label(SharedString::from(message.clone()))
        .flex()
        .min_w_0()
        .max_w_full()
        .gap(px(theme::CONTROL_GAP))
        .child(Icon::new(IconName::Info).size(px(theme::NAV_ICON_SIZE)))
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .children(message.lines().map(|line| div().child(line.to_owned()))),
        )
        .into_any_element()
}
