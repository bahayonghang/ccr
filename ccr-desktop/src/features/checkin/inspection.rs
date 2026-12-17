//! Explicit account diagnostics. Historical queries live in the records tab and detail.
use super::*;
use crate::runtime::checkin::InspectionReport;
impl CheckinView {
    pub(in crate::features::checkin) fn report_matches(
        &self,
        account: &crate::runtime::checkin::CredentialTarget,
        target: &crate::runtime::checkin::EnrollmentTarget,
    ) -> bool {
        self.site_matches(&account.id, target)
            && self
                .rows()
                .iter()
                .any(|row| row.id == account.id && row.version.identity == account.identity)
    }

    fn site_matches(
        &self,
        account: &str,
        target: &crate::runtime::checkin::EnrollmentTarget,
    ) -> bool {
        if let Some(editor) = &self.extended
            && (editor.provider.as_ref().is_some_and(|site| site != target)
                || editor.accounts.len() != 1
                || !editor.accounts.contains(account))
        {
            return false;
        }
        self.data().is_some_and(|data| {
            data.providers.iter().any(|p| &p.target == target)
                && data
                    .accounts
                    .iter()
                    .any(|row| row.id == account && row.provider_id == target.id)
        })
    }

    pub(in crate::features::checkin) fn redemption_feedback(
        success: bool,
        cx: &App,
    ) -> gpui_kit::AnyElement {
        crate::features::checkin::operations::feedback(
            "checkin-cdk-outcome",
            if success {
                text(cx, "Recharge succeeded.", "充值成功。")
            } else {
                text(
                    cx,
                    "Redemption not confirmed. Check the account before retrying.",
                    "尚未确认兑换结果，请先核对账户再决定是否重试。",
                )
            },
            success,
        )
    }

    pub(super) fn render_inspection(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let mut row = div().flex().flex_wrap().gap(px(theme::CONTROL_GAP));
        if let Some(editor) = &self.extended
            && editor.accounts.len() == 1
            && let Some(account) = editor.accounts.first()
            && editor
                .provider
                .as_ref()
                .map_or(self.tab != CheckinTab::Providers, |target| {
                    self.site_matches(account, target)
                })
        {
            row = row
                .child(self.diagnostic_control(account, "checkin-test-connection", false, cx))
                .child(self.diagnostic_control(account, "checkin-validate-waf", true, cx));
        }
        row.into_any_element()
    }
    pub(in crate::features::checkin) fn render_inspection_report(
        &self,
        report: &InspectionReport,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let (account, target) = match report {
            InspectionReport::Connection {
                account, target, ..
            }
            | InspectionReport::Waf {
                account, target, ..
            } => (account, target),
        };
        if !self.report_matches(account, target) {
            return div().into_any_element();
        }
        let mut root = div()
            .id("checkin-inspection-result")
            .test_support()
            .flex()
            .flex_col()
            .gap(px(theme::CONTROL_GAP))
            .flex_shrink_0();
        match report {
            InspectionReport::Connection {
                account, success, ..
            } => {
                let label = format!(
                    "{} · {}",
                    ccr_checkin::services::checkin_service::redact_provider_feedback(&account.id),
                    if *success {
                        text(cx, "Connection succeeded", "连接成功")
                    } else {
                        text(
                            cx,
                            "Provider response did not confirm access",
                            "提供商响应未确认访问成功",
                        )
                    }
                );
                root = root
                    .role(gpui_kit::Role::Status)
                    .aria_label(SharedString::from(label.clone()))
                    .child(label);
            }
            InspectionReport::Waf {
                account,
                success,
                status,
                challenge,
                ..
            } => {
                let label = format!(
                    "{} · {} · {} · {}",
                    ccr_checkin::services::checkin_service::redact_provider_feedback(&account.id),
                    if *success {
                        text(cx, "WAF access validated", "WAF 访问校验成功")
                    } else {
                        text(cx, "WAF access was not validated", "未能确认 WAF 访问成功")
                    },
                    status
                        .map(|value| value.to_string())
                        .unwrap_or_else(|| text(cx, "No HTTP response", "无 HTTP 响应").into()),
                    challenge
                );
                root = root
                    .role(gpui_kit::Role::Status)
                    .aria_label(SharedString::from(label.clone()))
                    .child(label);
            }
        }
        root.into_any_element()
    }
}
