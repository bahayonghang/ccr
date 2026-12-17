//! Explicit, receipt-bound actions shared by the overview, job panel and ledger.
use super::*;
use crate::runtime::checkin::{JobAction, JobScope};
use ccr_checkin::record_manager::AccountDay;

impl CheckinView {
    pub(super) fn recovery_action(
        &self,
        account: &CheckinAccountRow,
        source: &str,
        key: &str,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        let attempt = if account.today == AccountDay::Credentials {
            self.operation.repaired(account, None)?
        } else {
            account
                .recovery
                .as_ref()
                .filter(|a| a.permits(&account.version.identity))?
        };
        let (verb, label) = match account.today {
            AccountDay::Temporary | AccountDay::Credentials => {
                ("retry", text(cx, "Retry check-in", "再试签到"))
            }
            AccountDay::PendingConfirmation => {
                ("verify", text(cx, "Verify status only", "只核实状态"))
            }
            AccountDay::Verification => {
                return Some(self.manual_control(account, &format!("{source}-human-{key}"), cx));
            }
            _ => return None,
        };
        Some(self.job_button(
            &format!("{source}-{verb}-{key}"),
            label,
            JobAction::Checkin,
            JobScope::Recover {
                id: account.id.clone(),
                identity: account.version.identity.clone(),
                attempt: Box::new(attempt.clone()),
                verified_until: None,
            },
            false,
            cx,
        ))
    }
}
