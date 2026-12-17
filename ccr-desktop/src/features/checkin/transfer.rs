//! Native dialogs select paths only. Confirmation is separate from selection and preview.
use super::*;
use ccr_app::runtime::{AdmissionError, TaskSubscription};
use std::path::PathBuf;

impl CheckinView {
    pub(super) fn cancel_tools(&mut self) {
        self.admission_error = None;
        let Some(editor) = &mut self.extended else {
            return;
        };
        let restore = matches!(editor.pending, Some(ExtendedCommand::Restore(_)));
        editor.preview = PreviewRead::default();
        editor.pending = None;
        editor.enter_confirmation = false;
        if restore {
            self.focus_control("restore-backup");
        } else if self.tab == CheckinTab::Transfer {
            editor.refocus_path = true;
        }
    }

    pub(super) fn pick_transfer(
        &mut self,
        save: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = &mut self.extended else {
            return;
        };
        self.generation += 1;
        let request = self.generation;
        editor.hide_previous = true;
        editor.preview = PreviewRead {
            request: Some(request),
            picking: true,
            ..Default::default()
        };
        let open_dialog = (!save).then(|| {
            cx.prompt_for_paths(gpui_kit::PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: None,
            })
        });
        let save_dialog = save
            .then(|| self.services.profile_export_directory())
            .flatten()
            .map(|dir| cx.prompt_for_new_path(&dir, Some("checkin.json")));
        editor.preview.task = Some(cx.spawn_in(window, async move |weak, cx| {
            let result = if let Some(dialog) = open_dialog {
                dialog
                    .await
                    .ok()
                    .and_then(|r| r.ok())
                    .map(|paths| paths.and_then(|mut p| p.pop()))
            } else if let Some(dialog) = save_dialog {
                dialog.await.ok().and_then(|r| r.ok())
            } else {
                None
            };
            let _ = weak.update_in(cx, |this, window, cx| {
                let Some(editor) = &mut this.extended else {
                    return;
                };
                if editor.preview.request != Some(request) {
                    return;
                }
                editor.preview.request = None;
                editor.preview.picking = false;
                editor.refocus_path = true;
                match result {
                    Some(Some(path)) => match path.to_str() {
                        Some(value) if !value.contains(['\r', '\n']) => {
                            editor.path.update(cx, |state, cx| {
                                state.set_value(value.to_owned(), window, cx)
                            });
                            editor.preview.source = Some(path);
                        }
                        _ => editor.preview.error = Some(OperationError::PickerUnavailable),
                    },
                    Some(None) => (),
                    None => editor.preview.error = Some(OperationError::PickerUnavailable),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn preview_import(&mut self, cx: &mut Context<Self>) {
        self.read_transfer(cx, Services::checkin_import_preview, |this, session, _| {
            if let Some(editor) = &mut this.extended {
                editor.preview.session = Some(session);
            }
        });
    }

    pub(super) fn review_backup(&mut self, cx: &mut Context<Self>) {
        self.read_transfer(
            cx,
            |services, key, _| services.checkin_backup_preview(key),
            |this, point, cx| this.propose_extended(ExtendedCommand::Restore(point), cx),
        );
    }

    fn read_transfer<T: 'static>(
        &mut self,
        cx: &mut Context<Self>,
        read: impl FnOnce(
            &Services,
            RequestKey,
            PathBuf,
        ) -> Result<TaskSubscription<Arc<T>, OperationError>, AdmissionError>,
        accept: impl FnOnce(&mut Self, Arc<T>, &mut Context<Self>) + 'static,
    ) {
        let Some(editor) = &mut self.extended else {
            return;
        };
        self.generation += 1;
        let request = self.generation;
        editor.hide_previous = true;
        let path = PathBuf::from(editor.path.read(cx).value().as_str());
        editor.preview = PreviewRead {
            request: Some(request),
            source: Some(path.clone()),
            ..Default::default()
        };
        let key = RequestKey {
            environment: EnvironmentId::Local("application".into()),
            platform: Platform::Claude,
            generation: request,
            request_id: request,
        };
        match read(&self.services, key, path) {
            Ok(mut subscription) => {
                editor.preview.task = Some(cx.spawn(async move |weak, cx| {
                    while let Some(event) = subscription.next().await {
                        if let TaskEvent::Terminal(result) = event {
                            let _ = weak.update(cx, |this, cx| {
                                let Some(editor) = &mut this.extended else {
                                    return;
                                };
                                if editor.preview.request != Some(request) {
                                    return;
                                }
                                editor.preview.request = None;
                                match result.as_ref() {
                                    Completion::Success(value) => accept(this, value.clone(), cx),
                                    Completion::Failed(error)
                                    | Completion::CleanupFailed(error) => {
                                        editor.preview.error = Some(*error)
                                    }
                                    _ => editor.preview.error = Some(OperationError::Interrupted),
                                }
                                cx.notify();
                            });
                            break;
                        }
                    }
                }));
            }
            Err(_) => {
                editor.preview.request = None;
                editor.preview.error = Some(OperationError::Interrupted);
            }
        }
        cx.notify();
    }
}
