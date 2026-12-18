//! Capture the invoking control by stable identity, including sources outside the account list.
use super::*;
use std::cell::Cell;

struct Origin {
    control: String,
    offset: Point<Pixels>,
    repair: Option<RepairControls>,
}

#[derive(Clone)]
pub(super) struct RepairControls {
    pub retry: String,
    pub fallback: String,
}

pub(super) struct Navigation {
    detail: Option<Origin>,
    editor: Option<Origin>,
    target: String,
    fallback: Option<String>,
    pending: bool,
    return_offset: Option<Point<Pixels>>,
    mounted: Cell<bool>,
    anchor: FocusHandle,
    receipt: FocusHandle,
}

impl Navigation {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            detail: None,
            editor: None,
            target: String::new(),
            fallback: None,
            pending: false,
            return_offset: None,
            mounted: Cell::new(false),
            anchor: cx.focus_handle().tab_stop(false),
            receipt: cx.focus_handle().tab_stop(true),
        }
    }

    pub(super) fn clear(&mut self) {
        self.detail = None;
        self.editor = None;
        self.target.clear();
        self.fallback = None;
        self.pending = false;
        self.return_offset = None;
    }
}

impl CheckinView {
    pub(super) fn receipt_focus(&self, key: &str) -> Option<&FocusHandle> {
        (self.navigation.target == key).then_some(&self.navigation.receipt)
    }

    // uniform_list 在布局阶段才挂载行；在第一次恢复焦点前按 ID 确认目标仍在表中。
    pub(super) fn expect_row_focus(&self, id: &str) {
        if !self.navigation.pending {
            return;
        }
        let key = account_control_id(id);
        if ["row-", "more-", "checkin-run-", "checkin-refresh-"]
            .iter()
            .any(|prefix| self.navigation.target.strip_prefix(prefix) == Some(key.as_ref()))
        {
            self.navigation.mounted.set(true);
        }
    }
    pub(super) fn origin_control<E: IntoElement + 'static>(
        &self,
        key: &str,
        button: E,
    ) -> impl IntoElement + use<E> {
        let mut anchor = div()
            .id(format!("checkin-focus-{key}"))
            .flex_shrink_0()
            .max_w_full();
        if self.navigation.target == key {
            self.navigation.mounted.set(true);
            anchor = anchor.track_focus(&self.navigation.anchor).tab_stop(false);
        }
        anchor.child(button)
    }

    fn origin(&self, control: &str) -> Origin {
        Origin {
            control: control.to_owned(),
            offset: self.scroll.offset(),
            repair: None,
        }
    }

    pub(super) fn focus_control(&mut self, key: &str) {
        self.navigation.target = key.to_owned();
        self.navigation.fallback = None;
        self.navigation.pending = true;
        self.navigation.return_offset = None;
    }

    fn restore_origin(&mut self, origin: Origin) {
        self.focus_control(&origin.control);
        self.navigation.fallback = origin.repair.map(|keys| keys.fallback);
        self.navigation.return_offset = Some(origin.offset);
    }

    pub(super) fn restore_control(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 保存修复后会先重读账户，再读取流水。等原页挂载后才可恢复滚动和焦点。
        let reading_page = self.tab == CheckinTab::Records
            && self.navigation.target.starts_with("checkin-record-")
            && self.data().is_some()
            && self.history.waiting_for_records();
        let modal_target = matches!(self.navigation.target.as_str(), "enroll-step" | "human");
        if self.editor.is_some() && !modal_target {
            self.navigation.mounted.set(false);
            return;
        }
        let panel = self.navigation.target == "job-toggle" && self.navigation.mounted.get();
        if self.navigation.pending
            && (panel || (!self.busy && !self.operation.busy && !reading_page))
        {
            // 原入口随保存消失且不可再试时，焦点仍留在同一行。
            if !self.navigation.mounted.get()
                && let Some(fallback) = self.navigation.fallback.take()
            {
                self.navigation.target = fallback;
                cx.notify();
                return;
            }
            self.navigation.pending = false;
            if let Some(offset) = self.navigation.return_offset.take() {
                self.scroll.set_offset(offset);
            }
            let anchor = if self.navigation.mounted.get() {
                self.navigation.anchor.clone()
            } else {
                self.focus.clone()
            };
            window.focus(&anchor, cx);
            window.on_next_frame(move |window, cx| {
                if anchor.is_focused(window) {
                    window.focus_next(cx);
                }
            });
        }
        self.navigation.mounted.set(false);
    }

    pub(super) fn open_account_detail(&mut self, id: &str, source: &str, cx: &mut Context<Self>) {
        if self.rows().iter().any(|row| row.id == id) {
            self.editor = None;
            self.confirmation = None;
            self.cdk = None;
            self.navigation.editor = None;
            self.navigation.detail = Some(self.origin(source));
            self.history.reset_detail();
            self.selected = Some(id.to_owned());
            self.scroll.set_offset(Default::default());
            self.focus_control("back");
        } else {
            self.focus_control(source);
        }
        cx.notify();
    }

    pub(super) fn close_detail(&mut self) {
        self.editor = None;
        self.enrollment_receipt = None;
        self.confirmation = None;
        self.selected = None;
        self.cdk = None;
        if let Some(origin) = self.navigation.detail.take() {
            self.restore_origin(origin);
        }
    }

    pub(super) fn open_account_credentials(
        &mut self,
        id: &str,
        source: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.rows().iter().any(|row| row.id == id) {
            self.remember_editor_source(source);
            self.edit(operations::EditorKind::Account(id.to_owned()), window, cx);
        } else {
            self.focus_control(source);
            cx.notify();
        }
    }

    pub(super) fn remember_editor_source(&mut self, source: &str) {
        self.navigation.editor = Some(self.origin(source));
    }

    pub(super) fn open_credential_repair(
        &mut self,
        id: &str,
        source: &str,
        selected: Option<&ccr_checkin::record_manager::Recovery>,
        controls: RepairControls,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_account_credentials(id, source, window, cx);
        if let Some(origin) = &mut self.navigation.editor {
            origin.repair = Some(controls);
        }
        // 开启编辑器只授权所选流水。余额失败和旧任务不继承当前账户的最新尝试。
        if let Some(row) = self
            .editor
            .as_mut()
            .and_then(|editor| editor.initial_account.as_mut())
            && row.recovery.as_ref() != selected
        {
            row.recovery = None;
        }
    }

    pub(super) fn show_created_account(&mut self, id: &str) {
        let origin = self.navigation.editor.take();
        self.close_editor();
        self.navigation.detail = if self.tab == CheckinTab::Accounts && self.show_overview {
            // 首次开户后总览目录已收起，返回时应聚焦实际创建的账户。
            self.provider_filter = None;
            Some(Origin {
                control: format!("row-{}", account_control_id(id)),
                offset: Default::default(),
                repair: None,
            })
        } else {
            origin
        };
        self.selected = Some(id.to_owned());
        self.scroll.set_offset(Default::default());
        self.focus_control("back");
    }

    pub(super) fn focus_repaired_attempt(&mut self) {
        if let Some(origin) = &mut self.navigation.editor
            && let Some(controls) = &origin.repair
        {
            origin.control.clone_from(&controls.retry);
        }
    }

    pub(super) fn close_editor(&mut self) {
        self.admission_error = None;
        self.editor = None;
        self.schedule_draft = None;
        if let Some(origin) = self.navigation.editor.take() {
            self.restore_origin(origin);
        }
    }
}
