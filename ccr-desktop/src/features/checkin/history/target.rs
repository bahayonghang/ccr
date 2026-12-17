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
        let identity = self
            .rows()
            .iter()
            .find(|row| row.id == target.account)
            .filter(|row| {
                !repair
                    || matches!(&self.history.records, Some((_, Ok(Some(page))))
                    if page.rows.iter().any(|r| r.id == record && r.matches_identity(row)))
            })
            .map(|row| row.version.identity.clone());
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
                            || this.human.is_some()
                            || this.confirmation.is_some()
                        {
                            return;
                        }
                        let Completion::Success(snapshot) = result.as_ref() else {
                            this.history.navigation_failed = true;
                            return;
                        };
                        let current = matches!(snapshot, CheckinSnapshot::Accounts(data)
                            if data.accounts.iter().find(|a| a.id == target.account)
                                .filter(|a| !repair || Some(&a.version.identity) == identity.as_ref())
                                .and_then(CheckinAccountRow::record_target).as_ref() == Some(&target));
                        // 保留原来的分页、滚动位置和按钮。账户已被删除或 ID 复用时只使该行失效。
                        if !current {
                            if let Some((_, Ok(Some(page)))) = &mut this.history.records
                                && let Some(row) = page.rows.iter_mut().find(|row| row.id == record)
                            {
                                row.target = None;
                            }
                            this.focus_control(&format!("checkin-record-unavailable-{}", account_control_id(&record)));
                            return;
                        }
                        this.remember_active_accounts();
                        this.accept(snapshot.clone());
                        let kind = if repair { "repair" } else { "detail" };
                        let origin = format!("checkin-record-{kind}-{}", account_control_id(&record));
                        if repair {
                            let key = account_control_id(&record);
                            let selected = this.rows().iter().find(|row| row.id == target.account)
                                .and_then(|row| row.recovery.as_ref())
                                .filter(|r| r.matches_record(&record)).cloned();
                            this.open_credential_repair(&target.account, &origin, selected.as_ref(), navigation::RepairControls {
                                retry: format!("checkin-record-retry-{key}"),
                                fallback: format!("checkin-record-detail-{key}"),
                            }, window, cx);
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
