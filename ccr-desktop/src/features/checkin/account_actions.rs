//! Account-scoped diagnostics, CDK drafts and entry confirmations.
use super::*;
use crate::runtime::checkin::{
    CredentialTarget, ExtendedCommand, ExtendedReport, InspectionCommand, InspectionReport,
    Operation,
};
use gpui_kit::component::input::Input;

fn cdk_field_key(cdk_type: &str) -> Option<&'static str> {
    match cdk_type {
        "runawaytime" => Some("fuli_cookies"),
        "b4u" => Some("b4u_cdk_cookies"),
        "x666" => Some("x666_access_token"),
        _ => None,
    }
}

fn format_cdk_patch_input(cdk_type: &str, raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('{') {
        return raw.to_owned();
    }
    match cdk_type {
        "runawaytime" | "b4u" => {
            let Some(key) = cdk_field_key(cdk_type) else {
                return raw.to_owned();
            };
            match ccr_checkin::credential_parse::parse_credentials_input(trimmed, false) {
                Ok(parsed) if parsed.api_user.is_none() && !parsed.cookies.is_empty() => {
                    serde_json::json!({ key: parsed.cookies }).to_string()
                }
                // 无法解析为 Cookie 键值对时原样透传，交由后端 `update_account_credentials` 统一拒绝并报错。
                _ => raw.to_owned(),
            }
        }
        "x666" => serde_json::json!({ "x666_access_token": trimmed }).to_string(),
        _ => raw.to_owned(),
    }
}

pub(super) struct CdkDraft {
    target: crate::runtime::checkin::EnrollmentTarget,
    account: CredentialTarget,
    code: Entity<InputState>,
    patch: Entity<InputState>,
}

pub(super) struct Confirmation {
    operation: Operation,
    notice: String,
    source: String,
    offset: Point<Pixels>,
}

impl Confirmation {
    fn is_cdk(&self) -> bool {
        matches!(
            self.operation,
            Operation::Extended(
                ExtendedCommand::Recharge { .. } | ExtendedCommand::CdkCredentials { .. }
            )
        )
    }
}

impl CheckinView {
    pub(super) fn reconcile_account_actions(&mut self) {
        if self.threshold.as_ref().is_some_and(|draft| {
            !self
                .rows()
                .iter()
                .any(|row| self.selected.as_ref() == Some(&row.id) && draft.matches(row))
        }) {
            self.threshold = None;
        }
        if let Some(draft) = &self.cdk
            && (self.selected.as_ref() != Some(&draft.account.id)
                || !self.report_matches(&draft.account, &draft.target))
        {
            self.cdk = None;
            if self.confirmation.as_ref().is_some_and(Confirmation::is_cdk) {
                self.confirmation = None;
            }
        }
        // 编辑和启停成功后身份可能已更新。失败反馈只属于发起请求的原身份。
        if let Some((_, account)) = &self.detail_operation
            && !matches!(self.operation.result, Some(Ok(_)))
            && !self
                .rows()
                .iter()
                .any(|row| row.id == account.id && row.version.identity == account.identity)
        {
            self.detail_operation = None;
        }
    }

    pub(super) fn confirm_entry(
        &mut self,
        operation: Operation,
        notice: String,
        source: &str,
        cx: &mut Context<Self>,
    ) {
        self.job_panel.preview = 0;
        self.confirmation = Some(Confirmation {
            operation,
            notice,
            source: source.to_owned(),
            offset: self.scroll.offset(),
        });
        self.scroll.set_offset(Default::default());
        self.focus_control("entry-cancel");
        cx.notify();
    }

    pub(super) fn confirm_account(
        &mut self,
        id: &str,
        operation: Operation,
        message: &str,
        source: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.rows().iter().find(|a| a.id == id) else {
            return;
        };
        let site = self
            .data()
            .and_then(|data| data.providers.iter().find(|p| p.id == row.provider_id))
            .map(|p| p.address_label(cx))
            .unwrap_or_else(|| {
                row.provider_name.clone().unwrap_or_else(|| {
                    ccr_checkin::services::checkin_service::redact_provider_feedback(
                        &row.provider_id,
                    )
                })
            });
        let target = format!("{} · {site} · {message}", row.name);
        self.confirm_entry(operation, target, source, cx);
    }

    fn finish_confirmation(&mut self, run: bool, cx: &mut Context<Self>) {
        if run && (self.operation.busy || self.busy) {
            return;
        }
        let Some(pending) = self.confirmation.take() else {
            return;
        };
        let stale = run
            && matches!(&pending.operation, Operation::Job(job)
            if self.data().and_then(|data| job.current_targets_match(data).ok()) != Some(true));
        if stale {
            self.message =
                Some("The targets changed. Review them again. / 操作对象已变化，请重新核对");
        }
        if !run || stale {
            self.admission_error = None;
            self.scroll.set_offset(pending.offset);
            self.focus_control(&pending.source);
            cx.notify();
            return;
        }
        let job = matches!(pending.operation, Operation::Job(_));
        let cdk = pending.is_cdk();
        let mut reviewed = Some(pending.operation);
        self.try_start(&mut reviewed, cx);
        if let Some(operation) = reviewed {
            self.confirmation = Some(Confirmation {
                operation,
                ..pending
            });
            cx.notify();
            return;
        }
        if job {
            return;
        }
        if cdk {
            self.cdk = None;
        }
        self.scroll.set_offset(pending.offset);
        self.focus_control(if cdk { "cdk" } else { &pending.source });
    }

    pub(super) fn entry_confirmation(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let Some(pending) = &self.confirmation else {
            return div().into_any_element();
        };
        let mut notice = pending.notice.clone();
        let waiting = self.operation.busy || self.busy;
        if waiting {
            notice.push('\n');
            notice.push_str(text(
                cx,
                "Wait for the current task to finish or cancel this confirmation.",
                "请等待当前任务完成，或取消本次确认。",
            ));
        }
        let mut pages = None;
        if let Operation::Job(job) = &pending.operation {
            let (names, navigation) = self.preview_targets(job, cx);
            notice.push('\n');
            notice.push_str(&names);
            pages = navigation;
        }
        let (id, label) = match pending.operation {
            Operation::Extended(ExtendedCommand::Change(
                crate::runtime::checkin::AccountChange::Delete,
                _,
            )) if pending.source == "batch-delete" => (
                "checkin-tools-confirm",
                text(cx, "Confirm deletion", "确认删除"),
            ),
            Operation::Extended(ExtendedCommand::Change(
                crate::runtime::checkin::AccountChange::Delete,
                _,
            ))
            | Operation::DeleteProvider(_) => (
                "checkin-confirm-delete",
                text(cx, "Confirm deletion", "确认删除"),
            ),
            _ => ("checkin-entry-confirm", text(cx, "Confirm", "确认")),
        };
        div()
            .id("checkin-confirmation")
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(notice.clone())
            .on_key_down(cx.listener(|this, event: &gpui_kit::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.finish_confirmation(false, cx);
                    cx.stop_propagation();
                }
            }))
            .flex()
            .flex_col()
            .gap(px(theme::CONTROL_GAP))
            .child(notice)
            .children(pages)
            .child(
                div()
                    .flex()
                    .gap(px(theme::CONTROL_GAP))
                    .child(
                        self.origin_control(
                            "entry-cancel",
                            semantics::ghost_button(
                                Button::new("checkin-cancel-delete")
                                    .label(text(cx, "Cancel", "取消"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.finish_confirmation(false, cx)
                                    })),
                                false,
                                false,
                                cx,
                            ),
                        ),
                    )
                    .child(semantics::button(
                        Button::new(id).label(label).on_click(
                            cx.listener(|this, _, _, cx| this.finish_confirmation(true, cx)),
                        ),
                        waiting,
                        false,
                        cx,
                    )),
            )
            .into_any_element()
    }

    pub(super) fn diagnostic_control(
        &self,
        account: &str,
        source: &'static str,
        waf: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let target = self.data().and_then(|data| {
            let row = data.accounts.iter().find(|r| r.id == account)?;
            if waf && row.version.uses_token {
                return None;
            }
            data.providers
                .iter()
                .find(|p| p.id == row.provider_id)
                .filter(|p| p.enabled && p.target.capabilities.identity.available())
                .map(|p| (CredentialTarget::from(row), p.target.clone()))
        });
        let disabled = self.operation.busy || target.is_none();
        let label = if waf {
            text(cx, "Validate cached WAF access", "校验已缓存 WAF 访问")
        } else {
            text(cx, "Test account connection", "测试账户连接")
        };
        let button = Button::new(source)
            .label(label)
            .on_click(cx.listener(move |this, _, _, cx| {
            let Some((review, target)) = &target else {
                return;
            };
            let (command, message) = if waf {
                (
                    InspectionCommand::Waf(review.clone(), target.clone()),
                    text(
                        cx,
                        "Contact this provider with saved credentials to validate cached access?",
                        "使用已保存的凭据访问此提供商以校验缓存？",
                    ),
                )
            } else {
                (
                    InspectionCommand::Connection(review.clone(), target.clone()),
                    text(
                        cx,
                        "Contact this provider with the saved account credentials to test access?",
                        "使用此账户已保存的凭据访问该提供商以测试连接？",
                    ),
                )
            };
            this.confirm_account(
                &review.id,
                Operation::Extended(ExtendedCommand::Inspect(command)),
                message,
                source,
                cx,
            );
        }));
        self.origin_control(source, semantics::ghost_button(button, disabled, false, cx))
    }

    pub(super) fn account_diagnostics(
        &self,
        account: &CheckinAccountRow,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = account.id.clone();
        let cdk_site = self
            .data()
            .and_then(|data| data.providers.iter().find(|p| p.id == account.provider_id))
            .filter(|p| p.enabled && p.target.capabilities.cdk.available());
        let config = cdk_site
            .and_then(|p| p.builtin_id.as_deref())
            .and_then(ccr_checkin::builtin_providers::get_builtin_provider_by_id)
            .and_then(|p| p.cdk_config);
        let cdk_target = cdk_site.map(|p| p.target.clone());
        let mut actions = div()
            .flex()
            .flex_wrap()
            .gap(px(theme::CONTROL_GAP))
            .child(self.diagnostic_control(&id, "checkin-detail-connection", false, cx));
        if account.version.uses_token {
            let target = CredentialTarget::from(account);
            actions=actions.child(self.origin_control("forget-token",semantics::ghost_button(
                Button::new("checkin-forget-token").label(text(cx,"Forget personal token","移除本机用户令牌"))
                .on_click(cx.listener(move |this,_,_,cx| this.confirm_account(&target.id,
                    Operation::ForgetToken(target.clone()),
                    text(cx,"Back up the database, forget this token and disable this account? Revoke access separately on the site. Backups retain the encrypted token.","确认备份数据库、移除本机令牌并停用此账户？备份仍保留加密令牌，远程权限请另到站点撤销。"),"forget-token",cx))),
                self.operation.busy,false,cx)));
        }
        if let Some(target) = cdk_target.clone() {
            let reviewed = CredentialTarget::from(account);
            actions = actions.child(
                self.origin_control(
                    "cdk",
                    semantics::ghost_button(
                        Button::new("checkin-detail-cdk")
                            .label(text(cx, "CDK recharge", "CDK 充值"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.cdk = if this.cdk.is_some() {
                                    None
                                } else {
                                    Some(CdkDraft {
                                        target: target.clone(),
                                        account: reviewed.clone(),
                                        code: cx.new(|cx| InputState::new(window, cx).masked(true)),
                                        patch: cx
                                            .new(|cx| InputState::new(window, cx).masked(true)),
                                    })
                                };
                                cx.notify();
                            })),
                        self.operation.busy,
                        false,
                        cx,
                    ),
                ),
            );
        }
        let mut panel = div()
            .flex()
            .flex_col()
            .gap(px(theme::CONTROL_GAP))
            .child(actions);
        if let Some(draft) = self.cdk.as_ref().filter(|draft| {
            Some(&draft.target) == cdk_target.as_ref()
                && draft.account.id == account.id
                && draft.account.identity == account.version.identity
        }) && let Some(config) = config
        {
            let accepts_code = config.topup_path.is_some();
            let cdk_type = config.cdk_type.clone();
            let source = config.cdk_source_url;
            let target = draft.target.clone();
            let save_target = target.clone();
            let code = draft.code.clone();
            let patch = draft.patch.clone();
            let charge_account = draft.account.clone();
            let save_account = charge_account.clone();
            let recharge = Button::new("checkin-cdk-recharge")
                .label(text(cx, "Recharge", "充值"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let value = code.read(cx).value();
                    let message = if value.is_empty() {
                        format!("{source} · {}", text(
                            cx,
                            "Send separate CDK credentials to this service and redeem available rewards? This cannot be cancelled.",
                            "向此独立服务发送已保存的 CDK 凭据并兑换可用奖励？提交后无法取消。",
                        ))
                    } else {
                        text(
                            cx,
                            "Send a recharge request? Redemption cannot be cancelled once sent.",
                            "发送兑换请求？提交后无法取消。",
                        ).to_owned()
                    };
                    let command = ExtendedCommand::Recharge {
                        target: target.clone(),
                        account: charge_account.clone(),
                        code: value.to_string().into(),
                    };
                    this.confirm_account(
                        &charge_account.id,
                        Operation::Extended(command),
                        &message,
                        "recharge",
                        cx,
                    );
                }));
            let save_cdk_type = cdk_type.clone();
            let save = Button::new("checkin-cdk-save")
                .label(text(cx, "Save CDK credentials", "保存 CDK 凭据"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let formatted =
                        format_cdk_patch_input(&save_cdk_type, patch.read(cx).value().as_str());
                    let command = ExtendedCommand::CdkCredentials {
                        target: save_target.clone(),
                        account: save_account.clone(),
                        patch: formatted.into(),
                    };
                    let message = text(
                        cx,
                        "Save the supplied CDK credentials on this device?",
                        "将提供的 CDK 凭据保存到本机？",
                    );
                    this.confirm_account(
                        &save_account.id,
                        Operation::Extended(command),
                        message,
                        "save-cdk",
                        cx,
                    );
                }));
            let code_label = text(
                cx,
                "Recharge code (leave blank to use the external reward service)",
                "充值码（留空将使用独立奖励服务）",
            );
            let patch_label = match cdk_type.as_str() {
                "runawaytime" => text(
                    cx,
                    "Fuli CDK cookies (paste raw cookie string or JSON patch)",
                    "Fuli CDK Cookies（可直接粘贴 Cookie 串或 JSON 补丁）",
                ),
                "b4u" => text(
                    cx,
                    "B4U CDK cookies (paste raw cookie string or JSON patch)",
                    "B4U CDK Cookies（可直接粘贴 Cookie 串或 JSON 补丁）",
                ),
                "x666" => text(
                    cx,
                    "X666 access token (paste raw token or JSON patch)",
                    "X666 访问令牌（可直接粘贴令牌或 JSON 补丁）",
                ),
                _ => text(
                    cx,
                    "CDK credential patch (JSON). Supported fields: fuli_cookies, b4u_cdk_cookies, x666_access_token. Omitted fields retain saved values.",
                    "CDK 凭据补丁（JSON）。支持 fuli_cookies、b4u_cdk_cookies、x666_access_token，省略字段保留已有值。",
                ),
            };
            let mut cdk_card = surface::surface_card(cx)
                .p(px(10.))
                .flex()
                .flex_col()
                .gap(px(theme::CONTROL_GAP));
            if accepts_code {
                cdk_card = cdk_card.child(code_label).child(
                    Input::new(&draft.code)
                        .id("checkin-cdk-code")
                        .aria_label(code_label),
                );
            } else {
                cdk_card = cdk_card.child(text(
                    cx,
                    "Direct rewards only. This site cannot redeem a code.",
                    "该站点仅支持直接领取奖励，不支持输入兑换码。",
                ));
            }
            cdk_card = cdk_card
                .child(self.origin_control(
                    "recharge",
                    surface::outlined_button(recharge, self.operation.busy, false, cx),
                ))
                .child(patch_label)
                .child(
                    Input::new(&draft.patch)
                        .id("checkin-cdk-credentials")
                        .aria_label(patch_label),
                )
                .child(self.origin_control(
                    "save-cdk",
                    surface::outlined_button(save, self.operation.busy, false, cx),
                ));
            panel = panel.child(cdk_card);
        }
        if let Some(ExtendedReport::Inspection(report)) = self.operation.extended.as_deref()
            && matches!(report.as_ref(), InspectionReport::Connection { account: saved, .. } if saved.id == account.id)
        {
            panel = panel.child(self.render_inspection_report(report, cx));
        }
        let message = match self.operation.extended.as_deref() {
            Some(ExtendedReport::CdkSaved {
                account: saved,
                target,
            }) if saved.id == account.id && self.report_matches(saved, target) => {
                Some(text(cx, "CDK credentials saved.", "CDK 凭据已保存。"))
            }
            Some(ExtendedReport::Recharged {
                account: saved,
                success,
                target,
            }) if saved.id == account.id && self.report_matches(saved, target) => {
                panel = panel.child(Self::redemption_feedback(*success, cx));
                None
            }
            _ => None,
        };
        if let Some(message) = message {
            panel = panel.child(operations::feedback("checkin-cdk-saved", message, true));
        }
        panel
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn cdk_patch_wraps_plain_text_and_preserves_json() {
        let fuli = format_cdk_patch_input("runawaytime", "session=abc; cf=1");
        let parsed: ccr_checkin::CdkExtraConfig = serde_json::from_str(&fuli).unwrap();
        let map = parsed.fuli_cookies.unwrap();
        assert_eq!(map.get("session").map(String::as_str), Some("abc"));
        assert_eq!(map.get("cf").map(String::as_str), Some("1"));

        let b4u = format_cdk_patch_input("b4u", "Cookie: sid=123");
        let parsed: ccr_checkin::CdkExtraConfig = serde_json::from_str(&b4u).unwrap();
        assert_eq!(
            parsed
                .b4u_cdk_cookies
                .unwrap()
                .get("sid")
                .map(String::as_str),
            Some("123")
        );

        let x666 = format_cdk_patch_input("x666", "  jwt-token  ");
        let parsed: ccr_checkin::CdkExtraConfig = serde_json::from_str(&x666).unwrap();
        assert_eq!(parsed.x666_access_token.as_deref(), Some("jwt-token"));

        let raw_json = r#"{"fuli_cookies":{"sid":"raw"}}"#;
        assert_eq!(format_cdk_patch_input("runawaytime", raw_json), raw_json);
        let parsed: ccr_checkin::CdkExtraConfig = serde_json::from_str(raw_json).unwrap();
        assert_eq!(
            parsed.fuli_cookies.unwrap().get("sid").map(String::as_str),
            Some("raw")
        );

        assert_eq!(format_cdk_patch_input("runawaytime", "   "), "   ");
        let bad = format_cdk_patch_input("runawaytime", "not-a-cookie");
        assert!(serde_json::from_str::<ccr_checkin::CdkExtraConfig>(&bad).is_err());
        assert_eq!(format_cdk_patch_input("unknown", "plain"), "plain");
    }
}
