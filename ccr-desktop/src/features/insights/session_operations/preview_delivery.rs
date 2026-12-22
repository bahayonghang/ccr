//! 每份导出预览独立决定交付。这里只接收即时核验事实，不持有正文、任务或运行时。

use ccr_app::runtime::{AdmissionError, Completion};
use std::path::PathBuf;

#[derive(Clone, Copy)]
pub(super) struct PreviewCheck {
    pub(super) same_preview: bool,
    pub(super) view_eligible: bool,
    pub(super) runtime_current: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Validation(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Feedback {
    Copied,
    Refused(AdmissionError),
}

pub(super) enum CopyResult {
    Failed,
    Verified { writer_unchanged: bool },
}

impl CopyResult {
    // 任务已受理：取消和工作线程异常也没有完成复核，不能当作队列拒绝。
    pub(super) fn from_terminal<E>(
        terminal: &Completion<(), E>,
        writer_unchanged: impl FnOnce() -> bool,
    ) -> Self {
        match terminal {
            Completion::Success(()) => Self::Verified {
                writer_unchanged: writer_unchanged(),
            },
            _ => Self::Failed,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum CopyAction {
    Ignore,
    Finish,
    Deliver,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum SaveAction {
    Ignore,
    Finish,
    PromptFailed,
    Write(PathBuf),
}

#[derive(Default)]
pub(super) struct PreviewDelivery {
    read_only: bool,
    pending: Option<Validation>,
    latest_click: u64,
    feedback: Option<Feedback>,
}

impl PreviewDelivery {
    pub(super) fn eligible(&self, check: PreviewCheck) -> bool {
        check.same_preview && !self.read_only && check.view_eligible && check.runtime_current
    }

    // 选路不占写入资格，也不改变在途复制。旧预览的回调不能结束新预览的操作。
    pub(super) fn save_selection(
        &self,
        check: PreviewCheck,
        selection: Result<Option<PathBuf>, ()>,
    ) -> SaveAction {
        if !check.same_preview {
            return SaveAction::Ignore;
        }
        if !self.eligible(check) {
            return SaveAction::Finish;
        }
        match selection {
            Ok(Some(path)) => SaveAction::Write(path),
            Ok(None) => SaveAction::Finish,
            Err(()) => SaveAction::PromptFailed,
        }
    }

    pub(super) fn feedback(&self) -> Option<Feedback> {
        self.feedback
    }

    // 先让旧成功失去交付权。即使本次争锁或写入忙，也要保留旧校验的失败终态。
    pub(super) fn click(&mut self, check: PreviewCheck) -> bool {
        if !check.same_preview || self.read_only {
            return false;
        }
        self.latest_click += 1;
        self.feedback = None;
        self.eligible(check)
    }

    pub(super) fn admitted(&mut self) -> Validation {
        let validation = Validation(self.latest_click);
        self.pending = Some(validation);
        validation
    }

    // 未受理不是来源校验失败，也没有新校验接管旧请求的失败终态。
    pub(super) fn refused(&mut self, reason: AdmissionError) {
        self.feedback = Some(Feedback::Refused(reason));
    }

    pub(super) fn finish(
        &mut self,
        validation: Validation,
        check: PreviewCheck,
        result: CopyResult,
    ) -> CopyAction {
        if !check.same_preview || self.pending != Some(validation) {
            return CopyAction::Ignore;
        }
        self.pending = None;
        match result {
            CopyResult::Failed => {
                self.read_only = true;
                self.feedback = None;
            }
            CopyResult::Verified { writer_unchanged } => {
                if validation.0 == self.latest_click && self.eligible(check) && writer_unchanged {
                    self.feedback = Some(Feedback::Copied);
                    return CopyAction::Deliver;
                }
            }
        }
        CopyAction::Finish
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CURRENT: PreviewCheck = PreviewCheck {
        same_preview: true,
        view_eligible: true,
        runtime_current: true,
    };
    const CONTENDED: PreviewCheck = PreviewCheck {
        runtime_current: false,
        ..CURRENT
    };
    const VERIFIED: CopyResult = CopyResult::Verified {
        writer_unchanged: true,
    };

    fn start(delivery: &mut PreviewDelivery) -> Validation {
        assert!(delivery.click(CURRENT));
        delivery.admitted()
    }

    #[test]
    fn a_guarded_click_blocks_only_the_earlier_success() {
        // 写入忙时预览仍有效，快照争用时有效性暂不可知；两者都没有新校验接手。
        for (check, can_reach_writer) in [(CURRENT, true), (CONTENDED, false)] {
            let mut delivery = PreviewDelivery::default();
            let success = start(&mut delivery);
            assert_eq!(delivery.click(check), can_reach_writer);
            assert_eq!(
                delivery.finish(success, CURRENT, VERIFIED),
                CopyAction::Finish
            );
            assert_eq!(delivery.feedback(), None);
            assert!(delivery.eligible(CURRENT));

            let failure = start(&mut delivery);
            delivery.click(check);
            assert_eq!(
                delivery.finish(failure, CONTENDED, CopyResult::Failed),
                CopyAction::Finish
            );
            assert!(!delivery.eligible(CURRENT));
            assert!(!delivery.click(CURRENT));
        }
    }

    #[test]
    fn refusal_supersedes_only_success_and_retry_requires_its_own_validation() {
        for reason in [AdmissionError::Full, AdmissionError::Stopped] {
            let mut delivery = PreviewDelivery::default();
            let first = start(&mut delivery);
            assert!(delivery.click(CURRENT));
            delivery.refused(reason);
            assert_eq!(
                delivery.finish(first, CURRENT, VERIFIED),
                CopyAction::Finish
            );
            assert_eq!(delivery.feedback(), Some(Feedback::Refused(reason)));
            assert!(delivery.eligible(CURRENT));

            let retry = start(&mut delivery);
            assert_eq!(delivery.feedback(), None);
            assert_eq!(
                delivery.finish(first, CURRENT, VERIFIED),
                CopyAction::Ignore
            );
            assert_eq!(
                delivery.finish(retry, CURRENT, VERIFIED),
                CopyAction::Deliver
            );
            assert_eq!(delivery.feedback(), Some(Feedback::Copied));

            let failure = start(&mut delivery);
            assert!(delivery.click(CURRENT));
            delivery.refused(reason);
            assert_eq!(
                delivery.finish(failure, CURRENT, CopyResult::Failed),
                CopyAction::Finish
            );
            assert!(!delivery.eligible(CURRENT));
            assert_eq!(delivery.feedback(), None);
            assert!(!delivery.click(CURRENT));
        }
    }

    #[test]
    fn admitted_terminal_failures_override_any_later_refusal() {
        for terminal in [
            Completion::WorkerFailed,
            Completion::Cancelled,
            Completion::Failed(()),
            Completion::CleanupFailed(()),
        ] {
            let mut delivery = PreviewDelivery::default();
            let pending = start(&mut delivery);
            assert!(delivery.click(CURRENT));
            delivery.refused(AdmissionError::Stopped);
            let result = CopyResult::from_terminal(&terminal, || true);
            assert_eq!(
                delivery.finish(pending, CURRENT, result),
                CopyAction::Finish
            );
            assert_eq!(delivery.feedback(), None);
            assert!(!delivery.eligible(CURRENT));
        }
    }

    #[test]
    fn only_the_replacement_check_can_deliver_once() {
        let mut delivery = PreviewDelivery::default();
        let first = start(&mut delivery);
        let replacement = start(&mut delivery);
        for result in [CopyResult::Failed, VERIFIED] {
            assert_eq!(delivery.finish(first, CURRENT, result), CopyAction::Ignore);
        }
        assert_eq!(
            delivery.finish(replacement, CURRENT, VERIFIED),
            CopyAction::Deliver
        );
        assert_eq!(
            delivery.finish(replacement, CURRENT, VERIFIED),
            CopyAction::Ignore
        );
        assert_eq!(delivery.feedback(), Some(Feedback::Copied));
        assert!(!delivery.eligible(CONTENDED));
        assert!(!delivery.click(CONTENDED));
        assert_eq!(delivery.feedback(), None);
        assert!(delivery.eligible(CURRENT));
    }

    #[test]
    fn an_old_preview_cannot_supersede_the_first_click_on_a_new_export() {
        let stale = PreviewCheck {
            same_preview: false,
            ..CURRENT
        };
        let old = start(&mut PreviewDelivery::default());
        let mut delivery = PreviewDelivery::default();
        let pending = start(&mut delivery);
        assert!(!delivery.click(stale));
        for result in [VERIFIED, CopyResult::Failed] {
            assert_eq!(delivery.finish(old, stale, result), CopyAction::Ignore);
        }
        assert_eq!(
            delivery.finish(pending, CURRENT, VERIFIED),
            CopyAction::Deliver
        );
    }

    #[test]
    fn a_path_choice_rechecks_the_preview_without_superseding_a_copy() {
        let mut delivery = PreviewDelivery::default();
        let pending = start(&mut delivery);
        let path = || Ok(Some(PathBuf::from("draft.md")));
        let stale = PreviewCheck {
            same_preview: false,
            ..CURRENT
        };
        let changed_scope = PreviewCheck {
            view_eligible: false,
            ..CURRENT
        };
        assert_eq!(delivery.save_selection(stale, path()), SaveAction::Ignore);
        for check in [changed_scope, CONTENDED] {
            assert_eq!(delivery.save_selection(check, path()), SaveAction::Finish);
            assert_eq!(delivery.save_selection(check, Err(())), SaveAction::Finish);
        }
        assert_eq!(
            delivery.save_selection(CURRENT, Ok(None)),
            SaveAction::Finish
        );
        assert_eq!(
            delivery.finish(pending, CURRENT, VERIFIED),
            CopyAction::Deliver
        );
        assert_eq!(
            delivery.save_selection(CURRENT, path()),
            SaveAction::Write(PathBuf::from("draft.md"))
        );

        let pending = start(&mut delivery);
        assert_eq!(
            delivery.finish(pending, CURRENT, CopyResult::Failed),
            CopyAction::Finish
        );
        assert_eq!(delivery.save_selection(CURRENT, path()), SaveAction::Finish);
    }

    #[test]
    fn a_success_requires_current_view_runtime_and_uninterrupted_writer_authority() {
        let unavailable = PreviewCheck {
            view_eligible: false,
            ..CURRENT
        };
        let interrupted = CopyResult::Verified {
            writer_unchanged: false,
        };
        for (check, result) in [
            (unavailable, VERIFIED),
            (CONTENDED, VERIFIED),
            (CURRENT, interrupted),
        ] {
            let mut delivery = PreviewDelivery::default();
            let pending = start(&mut delivery);
            assert_eq!(delivery.finish(pending, check, result), CopyAction::Finish);
            assert_eq!(delivery.feedback(), None);
            assert!(delivery.eligible(CURRENT));
        }
    }
}
