//! Verify the exact account again before showing details or reading credentials.
use super::*;
use crate::runtime::checkin::RecordTarget;

impl CheckinView {
    pub(super) fn follow_record(
        &mut self,
        target: RecordTarget,
        record: String,
        repair: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.generation += 1;
        let key = RequestKey {
            environment: EnvironmentId::Local("checkin-record-target".into()),
            platform: Platform::Claude,
            generation: self.generation,
            request_id: self.generation,
        };
        let filter = self.history.filter.clone();
        self.history.navigation = None;
        self.history.navigation_failed = false;
        cx.notify();
        let Ok(mut sub) = self.services.checkin_request(key) else {
            self.history.navigation_failed = true;
            return;
        };
        self.history.navigation = Some(cx.spawn_in(window, async move |weak, cx| {
            while let Some(event) = sub.next().await {
                if let TaskEvent::Terminal(result) = event {
                    let _ = weak.update_in(cx, |this, window, cx| {
                        this.history.navigation = None;
                        cx.notify();
                        if this.tab != CheckinTab::Records
                            || this.history.filter != filter
                            || this.history.invalid_dates
                            || this.editor.is_some()
                        {
                            return;
                        }
                        let Completion::Success(snapshot) = result.as_ref() else {
                            this.history.navigation_failed = true;
                            return;
                        };
                        let current = matches!(snapshot, CheckinSnapshot::Accounts(data)
                            if data.accounts.iter().any(|a| a.id == target.account
                                && a.created == target.created && a.provider_id == target.provider)
                            && data.providers.iter().any(|p| p.id == target.provider
                                && p.target.created == target.provider_created));
                        // 保留原来的分页、滚动位置和按钮。账户已被删除或 ID 复用时只使该行失效。
                        if !current {
                            if let Some((_, Ok(Some(page)))) = &mut this.history.records
                                && let Some(row) = page.rows.iter_mut().find(|row| row.id == record)
                            {
                                row.target = None;
                            }
                            this.focus_control(&format!("checkin-record-unavailable-{record}"));
                            return;
                        }
                        this.accept(snapshot.clone());
                        let kind = if repair { "repair" } else { "detail" };
                        let origin = format!("checkin-record-{kind}-{record}");
                        if repair {
                            this.open_account_credentials(&target.account, &origin, window, cx);
                        } else {
                            this.open_account_detail(&target.account, &origin, cx);
                        }
                    });
                    break;
                }
            }
        }));
    }
}
