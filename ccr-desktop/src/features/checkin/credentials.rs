//! A read belongs to one editor instance, never the app's retained job state.
use super::*;
use crate::runtime::checkin::{AccountCredentials, OperationError};
use ccr_core::core::guarded_write::content_version_token;

#[derive(Default)]
pub(super) struct CredentialRead {
    pub loading: bool,
    pub failed: Option<OperationError>,
    pub advanced: bool,
    request: u64,
    loaded: Option<AccountCredentials>,
    initial_cookies: Option<String>,
    initial_api_user: Option<String>,
    pub(super) revision: Option<String>,
    task: Option<Task<()>>,
}

impl CredentialRead {
    pub(super) fn cookie_field_index(&self) -> usize {
        if self.advanced { 1 } else { 3 }
    }
}

impl operations::Editor {
    pub(super) fn credentials_locked(&self) -> bool {
        matches!(self.kind, operations::EditorKind::Account(_))
            && self.credentials.revision.is_none()
    }
    pub(super) fn api_user_patch(&self, value: Option<String>) -> Option<String> {
        value.filter(|user| {
            self.credentials.initial_api_user.as_ref()
                != Some(&content_version_token(user.as_bytes()))
        })
    }

    pub(super) fn extracted_api_user(&self, cx: &App) -> Option<String> {
        if self.token || self.credentials.advanced || !self.fields[2].read(cx).value().is_empty() {
            return None;
        }
        let value = self.fields[3].read(cx).value();
        let trimmed = value.trim();
        if !ccr_checkin::credential_parse::looks_like_structured_credentials(trimmed) {
            return None;
        }
        ccr_checkin::credential_parse::parse_credentials_input(trimmed, false)
            .ok()
            .and_then(|parsed| parsed.api_user)
    }

    pub(super) fn cookie_patch(
        &self,
        cx: &App,
    ) -> Result<Option<ccr_core::Secret>, crate::runtime::checkin::OperationError> {
        let value = self.fields[self.credentials.cookie_field_index()]
            .read(cx)
            .value();
        if self.credentials_locked()
            && (!value.is_empty() || !self.fields[2].read(cx).value().is_empty())
        {
            return Err(self
                .credentials
                .failed
                .unwrap_or(OperationError::TargetsChanged));
        }
        if value.is_empty() {
            return Ok(None);
        }
        if self.credentials.advanced {
            if self.credentials.initial_cookies.as_ref()
                == Some(&content_version_token(value.as_bytes()))
            {
                return Ok(None);
            }
            return Ok(Some(value.to_string().into()));
        }
        let original = self.fields[1].read(cx).value();
        let mut cookies: serde_json::Value = serde_json::from_str(if original.is_empty() {
            "{}"
        } else {
            original.as_str()
        })
        .map_err(|_| crate::runtime::checkin::OperationError::Invalid)?;
        let trimmed = value.trim();
        if ccr_checkin::credential_parse::looks_like_structured_credentials(trimmed) {
            let parsed = ccr_checkin::credential_parse::parse_credentials_input(trimmed, false)
                .map_err(|_| crate::runtime::checkin::OperationError::Invalid)?;
            let original_map = cookies.clone();
            let map = cookies
                .as_object_mut()
                .ok_or(crate::runtime::checkin::OperationError::Invalid)?;
            for (k, v) in parsed.cookies {
                map.insert(k, serde_json::Value::String(v));
            }
            if matches!(self.kind, operations::EditorKind::Account(_)) && cookies == original_map {
                return Ok(None);
            }
            return Ok(Some(cookies.to_string().into()));
        }
        if matches!(self.kind, operations::EditorKind::Account(_))
            && cookies.get("session").and_then(serde_json::Value::as_str) == Some(value.as_str())
        {
            return Ok(None);
        }
        cookies
            .as_object_mut()
            .ok_or(crate::runtime::checkin::OperationError::Invalid)?
            .insert(
                "session".into(),
                serde_json::Value::String(value.to_string()),
            );
        Ok(Some(cookies.to_string().into()))
    }
}

impl CheckinView {
    pub(super) fn advanced_cookies(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        if self.operation.busy
            || editor.credentials_locked()
            || editor.credentials.loading
            || editor.credentials.advanced
        {
            return;
        }
        match editor.cookie_patch(cx) {
            Ok(cookies) => {
                if let Some(api_user) = editor.extracted_api_user(cx) {
                    editor.fields[2].update(cx, |state, cx| state.set_value(api_user, window, cx));
                }
                if let Some(cookies) = cookies {
                    editor.fields[1].update(cx, |state, cx| {
                        state.set_value(cookies.expose().to_owned(), window, cx)
                    });
                }
                editor.credentials.advanced = true;
            }
            Err(error) => {
                let mut state = (*self.operation).clone();
                state.result = Some(Err(error));
                self.operation = Arc::new(state);
            }
        }
        cx.notify();
    }
    pub(super) fn load_account_credentials(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let operations::EditorKind::Account(id) = &editor.kind else {
            return;
        };
        let id = id.clone();
        self.generation += 1;
        let request = self.generation;
        editor.credentials = CredentialRead {
            request,
            loading: true,
            ..Default::default()
        };
        let key = RequestKey {
            environment: EnvironmentId::Local("application".into()),
            platform: Platform::Claude,
            generation: request,
            request_id: request,
        };
        match self.services.checkin_account_credentials(
            key,
            id.clone(),
            editor.reviewed_site.clone(),
            editor
                .initial_account
                .as_ref()
                .map(|row| row.version.identity.clone()),
        ) {
            Ok(mut subscription) => {
                editor.credentials.task = Some(cx.spawn(async move |weak, cx| {
                    while let Some(event) = subscription.next().await {
                        if let TaskEvent::Terminal(result) = event {
                            let _ = weak.update(cx, |this, cx| {
                                this.accept_account_credentials(request, &id, result.as_ref(), cx);
                                cx.notify();
                            });
                            break;
                        }
                    }
                }));
            }
            Err(_) => {
                editor.credentials.loading = false;
                editor.credentials.failed = Some(OperationError::Interrupted);
            }
        }
    }

    fn accept_account_credentials(
        &mut self,
        request: u64,
        id: &str,
        result: &Completion<AccountCredentials, crate::runtime::checkin::OperationError>,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        if editor.credentials.request != request
            || !matches!(&editor.kind,
            operations::EditorKind::Account(current) if current == id)
        {
            return;
        }
        editor.credentials.loading = false;
        match result {
            Completion::Success(value) if value.account_id == id => {
                editor.credentials.failed = None;
                editor.credentials.loaded = Some(value.clone());
            }
            Completion::Failed(OperationError::Invalid) => {
                // The read-only credential owner reports an absent database or account.
                self.close_editor();
                self.busy = false;
                self.refresh(cx);
            }
            Completion::Failed(error) | Completion::CleanupFailed(error) => {
                editor.credentials.failed = Some(*error)
            }
            _ => editor.credentials.failed = Some(OperationError::Interrupted),
        }
    }

    pub(super) fn fill_account_credentials(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let Some(value) = editor.credentials.loaded.take() else {
            return;
        };
        editor.initial_name = Some(value.name.clone());
        editor.credentials.initial_cookies =
            Some(content_version_token(value.cookies.expose().as_bytes()));
        editor.credentials.initial_api_user =
            Some(content_version_token(value.api_user.expose().as_bytes()));
        editor.credentials.revision = Some(value.revision);
        for (field, value) in editor.fields.iter().zip([
            value.name.as_str(),
            value.cookies.expose(),
            value.api_user.expose(),
        ]) {
            field.update(cx, |state, cx| {
                state.set_value(value.to_owned(), window, cx)
            });
        }
        let session = serde_json::from_str::<serde_json::Value>(value.cookies.expose())
            .ok()
            .and_then(|cookies| {
                cookies
                    .get("session")
                    .and_then(|value| value.as_str())
                    .map(str::to_owned)
            })
            .unwrap_or_default();
        editor.fields[3].update(cx, |state, cx| state.set_value(session, window, cx));
    }
}

pub(super) fn read_error_notice(error: OperationError, cx: &App) -> gpui_kit::AnyElement {
    operations::warning(
        "checkin-credential-read-error",
        operations::error(cx, error),
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::runtime::{
        ConfigSource,
        checkin::{Operation, Outcome},
    };
    use ccr_app::runtime::RuntimeOwner;
    use ccr_db::models::checkin::{CreateAccountRequest, CreateProviderRequest};
    use gpui_kit::test::{TestAppContextExt, TestWindowExt};
    use gpui_kit::{AppContext, TestAppContext, WindowOptions};
    use std::time::{Duration, Instant};

    fn run(services: &Services, operation: Operation, n: u64) {
        services
            .start_checkin(
                RequestKey {
                    environment: EnvironmentId::Local("fixture".into()),
                    platform: Platform::Claude,
                    generation: n,
                    request_id: n,
                },
                operation,
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let state = services.checkin_operation_state();
            if !state.busy {
                assert_eq!(state.result, Some(Ok(Outcome::Saved)));
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[gpui_kit::test]
    async fn missing_key_editor_requires_recovery_but_keeps_metadata_savable(
        cx: &mut TestAppContext,
    ) {
        check_key_recovery(cx, FixtureKey::Missing).await;
    }

    #[gpui_kit::test]
    async fn wrong_key_editor_requires_recovery_before_legacy_upgrade(cx: &mut TestAppContext) {
        check_key_recovery(cx, FixtureKey::WrongLegacy).await;
    }

    #[derive(Clone, Copy)]
    enum FixtureKey {
        Original,
        Missing,
        WrongLegacy,
    }

    async fn seeded_editor(
        cx: &mut TestAppContext,
        fixture: FixtureKey,
    ) -> (
        tempfile::TempDir,
        RuntimeOwner,
        ccr_checkin::AccountManager,
        String,
        gpui_kit::AnyWindowHandle,
        gpui_kit::Entity<CheckinView>,
    ) {
        cx.executor().allow_parking();
        let root = tempfile::tempdir().unwrap();
        let owner = RuntimeOwner::new().unwrap();
        let services = Services::new(
            owner.handle(),
            ConfigSource::Fixture {
                profiles: root.path().join("profiles.toml"),
                registry: root.path().join("registry.toml"),
                delay: Duration::ZERO,
            },
        );
        run(
            &services,
            Operation::AddProvider(CreateProviderRequest {
                name: "fixture".into(),
                base_url: "https://example.invalid".into(),
                checkin_path: None,
                balance_path: None,
                user_info_path: None,
                auth_header: None,
                auth_prefix: None,
                builtin_id: None,
            }),
            1,
        );
        let provider = services
            .checkin_operation_state()
            .snapshot
            .as_ref()
            .unwrap()
            .providers[0]
            .clone();
        run(
            &services,
            Operation::AddAccount(
                CreateAccountRequest {
                    provider_id: provider.id.clone(),
                    name: "original".into(),
                    cookies_json: r#"{"session":"original-secret","other":"keep"}"#.into(),
                    api_user: "7".into(),
                    extra_config: "{}".into(),
                },
                crate::runtime::checkin::EnrollmentTarget::capture(&provider),
            ),
            2,
        );
        let id = services
            .checkin_operation_state()
            .snapshot
            .as_ref()
            .unwrap()
            .accounts[0]
            .id
            .clone();
        let pool = ccr_db::database::create_pool(&root.path().join("checkin.db"), None).unwrap();
        let accounts = ccr_checkin::AccountManager::with_db(
            &root.path().join("checkin-crypto"),
            ccr_db::database::DbAccess::Pool(pool),
        );
        let key = root.path().join("checkin-crypto/crypto.key");
        if matches!(fixture, FixtureKey::WrongLegacy) {
            let conn = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
            conn.execute_batch("ALTER TABLE checkin_records DROP COLUMN error_code")
                .unwrap();
            std::fs::write(&key, "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=").unwrap();
        } else if matches!(fixture, FixtureKey::Missing) {
            std::fs::rename(&key, root.path().join("offline-key")).unwrap();
        }
        let (handle, view) = cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::init(cx);
            let options = WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(
                    gpui_kit::Bounds::centered(
                        None,
                        gpui_kit::size(gpui_kit::px(960.), gpui_kit::px(640.)),
                        cx,
                    ),
                )),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| CheckinView::new(services, window, cx))
            })
            .unwrap()
        });
        cx.update(|cx| view.update(cx, |this, cx| this.refresh(cx)));
        cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
            !view.read(cx).rows().is_empty()
        })
        .await;
        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |this, cx| {
                this.open_account_credentials(&id, "edit-account", window, cx)
            });
        })
        .unwrap();
        cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
            !view.read(cx).editor.as_ref().unwrap().credentials.loading
        })
        .await;
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .unwrap();
        (root, owner, accounts, id, handle, view)
    }

    #[gpui_kit::test]
    async fn record_repair_restores_focus_and_scroll_after_saving(cx: &mut TestAppContext) {
        use super::super::tests::history_tests::click_control;
        let (root, owner, accounts, id, handle, view) =
            seeded_editor(cx, FixtureKey::Original).await;
        let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
        let previous = accounts.get(&id).unwrap().cookies_json_encrypted;
        let name = "Desk session=hidden-name";
        db.execute(
            "UPDATE checkin_accounts SET name=?1 WHERE id=?2",
            (name, &id),
        )
        .unwrap();
        let now = chrono::Utc::now();
        for i in 0..21 {
            db.execute(
                "INSERT INTO checkin_records(id,account_id,status,error_code,checked_in_at)
                  VALUES(?1,?2,'failed','cookie_expired',?3)",
                (
                    format!("issue{i}"),
                    &id,
                    (now + chrono::Duration::seconds(i)).to_rfc3339(),
                ),
            )
            .unwrap();
        }
        click_control(cx, handle, "checkin-cancel-edit");
        click_control(cx, handle, "checkin-tab-records");
        click_control(cx, handle, "checkin-filter-failed");
        let timeout = Duration::from_secs(10);
        cx.wait_for(handle, timeout, |w, _| {
            w.try_find("checkin-records-next").is_some()
        })
        .await;
        click_control(cx, handle, "checkin-records-next");
        let source = "checkin-record-repair-issue0";
        cx.wait_for(handle, timeout, |w, _| w.try_find(source).is_some())
            .await;
        click_control(cx, handle, source);
        cx.wait_for(handle, timeout, |_, cx| {
            view.read(cx)
                .editor
                .as_ref()
                .is_some_and(|e| e.credentials.revision.is_some())
        })
        .await;
        cx.update_window(handle, |_, window, cx| {
            let fields = &view.read(cx).editor.as_ref().unwrap().fields;
            assert!(!fields[0].read(cx).value().contains("hidden-name"));
            let session = view.read(cx).editor.as_ref().unwrap().fields[3].clone();
            session.update(cx, |state, cx| state.set_value("repaired", window, cx));
        })
        .unwrap();
        click_control(cx, handle, "checkin-save");
        cx.wait_for(handle, timeout, |w, cx| {
            let v = view.read(cx);
            !v.busy
                && !v.operation.busy
                && w.try_find("checkin-editor").is_none()
                && w.try_find(source).is_some()
        })
        .await;
        assert_ne!(accounts.get(&id).unwrap().cookies_json_encrypted, previous);
        assert_eq!(accounts.get(&id).unwrap().name, name);
        cx.update_window(handle, |_, w, cx| {
            w.simulate_next_frame(cx);
            w.render_frame(cx);
            w.simulate_next_frame(cx);
            w.render_frame(cx);
            assert!(
                w.find("checkin-record-count")
                    .label()
                    .unwrap()
                    .contains("Page 2/2")
            );
            assert_eq!(w.find(source).focused(), Some(true));
            assert!(w.find(source).visible());
            view.update(cx, |this, cx| this.suspend(cx));
            w.remove_window();
        })
        .unwrap();
        owner.shutdown();
    }

    #[gpui_kit::test]
    async fn advanced_rename_preserves_concurrent_edits(cx: &mut TestAppContext) {
        let (root, owner, accounts, id, handle, view) =
            seeded_editor(cx, FixtureKey::Original).await;
        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |this, cx| this.advanced_cookies(window, cx));
            let name = view.read(cx).editor.as_ref().unwrap().fields[0].clone();
            name.update(cx, |state, cx| state.set_value("renamed", window, cx));
        })
        .unwrap();
        let key =
            ccr_checkin::CryptoManager::load_existing(&root.path().join("checkin-crypto")).unwrap();
        let ciphertext = key
            .encrypt(r#"{"session":"concurrent","other":"new"}"#)
            .unwrap();
        rusqlite::Connection::open(root.path().join("checkin.db")).unwrap().execute(
            "UPDATE checkin_accounts SET api_user='updated', enabled=0, cookies_json_encrypted=?1",
            [&ciphertext]).unwrap();
        super::super::tests::history_tests::click_control(cx, handle, "checkin-save");
        cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
            view.read(cx).editor.is_none()
        })
        .await;
        let saved = accounts.get(&id).unwrap();
        assert_eq!(saved.name, "renamed");
        assert!(
            saved.api_user == "updated"
                && !saved.enabled
                && saved.cookies_json_encrypted == ciphertext
        );
        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |this, cx| this.suspend(cx));
            window.remove_window();
        })
        .unwrap();
        owner.shutdown();
    }

    #[gpui_kit::test]
    async fn changing_a_session_requires_the_reviewed_credentials(cx: &mut TestAppContext) {
        let (root, owner, accounts, id, handle, view) =
            seeded_editor(cx, FixtureKey::Original).await;
        cx.update_window(handle, |_, window, cx| {
            let session = view.read(cx).editor.as_ref().unwrap().fields[3].clone();
            session.update(cx, |state, cx| state.set_value("ours", window, cx));
        })
        .unwrap();
        let key =
            ccr_checkin::CryptoManager::load_existing(&root.path().join("checkin-crypto")).unwrap();
        let ciphertext = key
            .encrypt(r#"{"session":"external","other":"fresh"}"#)
            .unwrap();
        rusqlite::Connection::open(root.path().join("checkin.db"))
            .unwrap()
            .execute(
                "UPDATE checkin_accounts SET cookies_json_encrypted=?1",
                [&ciphertext],
            )
            .unwrap();
        super::super::tests::history_tests::click_control(cx, handle, "checkin-save");
        cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
            !view.read(cx).operation.busy
        })
        .await;
        cx.update_window(handle, |_, window, cx| {
            assert_eq!(
                view.read(cx).operation.result,
                Some(Err(OperationError::TargetsChanged))
            );
            assert!(accounts.get(&id).unwrap().cookies_json_encrypted == ciphertext);
            view.update(cx, |this, cx| this.suspend(cx));
            window.remove_window();
        })
        .unwrap();
        owner.shutdown();
    }

    #[gpui_kit::test]
    async fn editor_verifies_the_listed_site_before_loading_credentials(cx: &mut TestAppContext) {
        let (root, owner, accounts, id, handle, view) =
            seeded_editor(cx, FixtureKey::Original).await;
        let original = accounts.get(&id).unwrap();
        cx.update_window(handle, |_, _, cx| {
            view.update(cx, |this, _| this.close_editor());
        })
        .unwrap();
        rusqlite::Connection::open(root.path().join("checkin.db"))
            .unwrap()
            .execute(
                "UPDATE checkin_providers SET base_url='https://changed.invalid'",
                [],
            )
            .unwrap();
        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |this, cx| {
                this.open_account_credentials(&id, "edit-account", window, cx)
            });
        })
        .unwrap();
        cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
            !view.read(cx).editor.as_ref().unwrap().credentials.loading
        })
        .await;
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let editor = view.read(cx).editor.as_ref().unwrap();
            assert_eq!(
                editor.credentials.failed,
                Some(OperationError::TargetsChanged)
            );
            assert!(editor.credentials_locked());
            assert!(
                editor.fields[1..]
                    .iter()
                    .all(|f| f.read(cx).value().is_empty())
            );
            assert!(
                window
                    .find("checkin-enrollment-target")
                    .label()
                    .unwrap()
                    .contains("https://example.invalid")
            );
            assert!(
                accounts.get(&id).unwrap().cookies_json_encrypted
                    == original.cookies_json_encrypted
            );
            view.update(cx, |this, cx| this.suspend(cx));
            window.remove_window();
        })
        .unwrap();
        owner.shutdown();
    }

    #[gpui_kit::test]
    async fn changing_the_provider_address_invalidates_an_open_editor(cx: &mut TestAppContext) {
        let (root, owner, accounts, id, handle, view) =
            seeded_editor(cx, FixtureKey::Original).await;
        let original = accounts.get(&id).unwrap();
        cx.update_window(handle, |_, window, cx| {
            assert!(
                window
                    .find("checkin-enrollment-target")
                    .label()
                    .unwrap()
                    .contains("https://example.invalid")
            );
            let session = view.read(cx).editor.as_ref().unwrap().fields[3].clone();
            session.update(cx, |state, cx| state.set_value("ours", window, cx));
        })
        .unwrap();
        rusqlite::Connection::open(root.path().join("checkin.db"))
            .unwrap()
            .execute(
                "UPDATE checkin_providers SET base_url='https://changed.invalid'",
                [],
            )
            .unwrap();
        super::super::tests::history_tests::click_control(cx, handle, "checkin-save");
        cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
            !view.read(cx).operation.busy
        })
        .await;
        cx.update_window(handle, |_, window, cx| {
            assert_eq!(
                view.read(cx).operation.result,
                Some(Err(OperationError::TargetsChanged))
            );
            assert!(
                accounts.get(&id).unwrap().cookies_json_encrypted
                    == original.cookies_json_encrypted
            );
            view.update(cx, |this, cx| this.suspend(cx));
            window.remove_window();
        })
        .unwrap();
        owner.shutdown();
    }

    #[gpui_kit::test]
    async fn failed_read_disables_credential_edits_until_reopened(cx: &mut TestAppContext) {
        let (root, owner, accounts, id, handle, view) =
            seeded_editor(cx, FixtureKey::Missing).await;
        std::fs::rename(
            root.path().join("offline-key"),
            root.path().join("checkin-crypto/crypto.key"),
        )
        .unwrap();
        let before = accounts.get(&id).unwrap();
        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |this, cx| this.advanced_cookies(window, cx));
            assert!(!view.read(cx).editor.as_ref().unwrap().credentials.advanced);
            let api_user = view.read(cx).editor.as_ref().unwrap().fields[2].clone();
            api_user.update(cx, |state, cx| state.set_value("unreviewed", window, cx));
        })
        .unwrap();
        super::super::tests::history_tests::click_control(cx, handle, "checkin-save");
        cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
            !view.read(cx).operation.busy
        })
        .await;
        assert!(accounts.get(&id).unwrap().api_user == "7");
        assert!(accounts.get(&id).unwrap().cookies_json_encrypted == before.cookies_json_encrypted);
        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |this, cx| this.suspend(cx));
            window.remove_window();
        })
        .unwrap();
        owner.shutdown();
    }

    #[gpui_kit::test]
    async fn failed_backup_offers_retry_and_restores_focus(cx: &mut TestAppContext) {
        check_storage_failure(cx, OperationError::BackupFailed, "retry").await;
    }

    #[gpui_kit::test]
    async fn failed_upgrade_offers_recovery_and_restores_focus(cx: &mut TestAppContext) {
        check_storage_failure(cx, OperationError::MigrationFailed, "checkin-pre-*.bak").await;
    }

    #[gpui_kit::test]
    async fn future_schema_requires_a_compatible_client_and_restores_focus(
        cx: &mut TestAppContext,
    ) {
        check_storage_failure(cx, OperationError::Incompatible, "compatible version").await;
    }

    async fn check_storage_failure(cx: &mut TestAppContext, expected: OperationError, hint: &str) {
        use crate::runtime::checkin::ExtendedCommand;
        use crate::theme::{self, Preference};
        let (root, owner, accounts, id, handle, view) =
            seeded_editor(cx, FixtureKey::Original).await;
        let path = root.path().canonicalize().unwrap();
        let db = path.join("checkin.db");
        let crypto = path.join("checkin-crypto");
        let original = accounts.get(&id).unwrap();
        if expected == OperationError::BackupFailed {
            let source = path.join("reviewed.json");
            std::fs::write(
                &source,
                serde_json::to_vec(&ccr_checkin::ExportData::new(vec![], vec![])).unwrap(),
            )
            .unwrap();
            let session =
                ccr_checkin::ExportManager::preview_file_at(&source, &db, &crypto).unwrap();
            std::fs::write(crypto.join("backups"), b"occupied").unwrap();
            cx.update(|cx| {
                view.update(cx, |this, cx| {
                    this.start(
                        Operation::Extended(ExtendedCommand::Import {
                            session: Arc::new(session),
                            overwrite: false,
                        }),
                        cx,
                    )
                })
            });
        } else {
            rusqlite::Connection::open(&db).unwrap().execute_batch(
                if expected == OperationError::MigrationFailed {
                    "ALTER TABLE checkin_records DROP COLUMN error_code;
                     DELETE FROM migrations WHERE version=8;
                     CREATE TRIGGER fail_upgrade BEFORE INSERT ON migrations WHEN NEW.version=8
                     BEGIN SELECT RAISE(ABORT,'fixture'); END;"
                } else {
                    "INSERT INTO migrations(version,name,applied_at) VALUES(999,'future','2026-01-01')"
                }).unwrap();
            cx.update_window(handle, |_, window, cx| {
                let name = view.read(cx).editor.as_ref().unwrap().fields[0].clone();
                name.update(cx, |state, cx| state.set_value("blocked", window, cx));
            })
            .unwrap();
            super::super::tests::history_tests::click_control(cx, handle, "checkin-save");
        }
        cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
            !view.read(cx).operation.busy && !view.read(cx).busy
        })
        .await;
        cx.update_window(handle, |_, window, cx| {
            assert_eq!(view.read(cx).operation.result, Some(Err(expected)));
            for preference in [Preference::Light, Preference::Dark, Preference::Black] {
                theme::apply(preference, window, cx);
                gpui_kit::component::Theme::update(cx, |t| t.font_size = gpui_kit::px(20.));
                window.render_frame(cx);
                let notice = window.find("checkin-operation-status");
                let label = notice.label().unwrap();
                assert!(label.contains(hint));
                assert!(!label.contains("original-secret"));
                assert!(!label.contains("Nothing was upgraded"));
                assert!(notice.bounds().size.width <= gpui_kit::px(960.));
            }
            window.press("escape", cx);
            window.render_frame(cx);
            window.simulate_next_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("checkin-editor").is_none());
            assert_eq!(window.find("checkin-read").focused(), Some(true));
            view.update(cx, |this, cx| this.suspend(cx));
            window.remove_window();
        })
        .unwrap();
        let saved = accounts.get(&id).unwrap();
        assert_eq!(saved.name, original.name);
        assert!(saved.cookies_json_encrypted == original.cookies_json_encrypted);
        owner.shutdown();
    }

    async fn check_key_recovery(cx: &mut TestAppContext, fixture: FixtureKey) {
        let legacy = matches!(fixture, FixtureKey::WrongLegacy);
        let (root, owner, accounts, id, handle, view) = seeded_editor(cx, fixture).await;
        let encrypted = accounts.get(&id).unwrap().cookies_json_encrypted;
        let key = root.path().join("checkin-crypto/crypto.key");
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                view.read(cx).editor.as_ref().unwrap().credentials.failed,
                Some(OperationError::CryptoKeyUnavailable)
            );
            assert_eq!(
                view.read(cx).editor.as_ref().unwrap().fields[0]
                    .read(cx)
                    .value(),
                "original"
            );
            use crate::theme::{self, ColorScheme, Preference};
            for (preference, scheme) in [
                (Preference::Light, ColorScheme::Light),
                (Preference::Dark, ColorScheme::Dark),
                (Preference::Black, ColorScheme::Oled),
            ] {
                theme::apply(preference, window, cx);
                gpui_kit::component::Theme::update(cx, |theme| theme.font_size = gpui_kit::px(20.));
                window.render_frame(cx);
                assert_eq!(theme::color_scheme(cx), scheme);
                let warning = window.find("checkin-credential-read-error");
                let label = warning.label().unwrap();
                assert!(label.contains("Restore") && label.contains("upgrade"));
                assert!(!label.contains("enter replacements"));
                assert!(!label.contains("original-secret"));
                assert!(warning.bounds().size.width <= gpui_kit::px(960.));
                assert!(window.try_find("checkin-save").is_some());
            }
            let session = view.read(cx).editor.as_ref().unwrap().fields[3].clone();
            session.update(cx, |state, cx| {
                state.set_value("must-not-replace", window, cx)
            });
        })
        .unwrap();
        super::super::tests::history_tests::click_control(cx, handle, "checkin-save");
        cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
            !view.read(cx).operation.busy
        })
        .await;
        cx.update_window(handle, |_, window, cx| {
            assert_eq!(
                view.read(cx).operation.result,
                Some(Err(OperationError::CryptoKeyUnavailable))
            );
            let editor = view.read(cx).editor.as_ref().unwrap();
            let session = editor.fields[3].clone();
            let name = editor.fields[0].clone();
            session.update(cx, |state, cx| state.set_value("", window, cx));
            name.update(cx, |state, cx| {
                state.set_value("metadata-without-key", window, cx)
            });
        })
        .unwrap();
        super::super::tests::history_tests::click_control(cx, handle, "checkin-save");
        cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
            if legacy {
                !view.read(cx).operation.busy
            } else {
                view.read(cx).editor.is_none()
            }
        })
        .await;
        if legacy {
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                assert_eq!(
                    view.read(cx).operation.result,
                    Some(Err(OperationError::CryptoKeyUnavailable))
                );
                window.press("escape", cx);
                window.render_frame(cx);
                assert!(window.try_find("checkin-editor").is_none());
            })
            .unwrap();
            assert_eq!(
                std::fs::read_to_string(&key).unwrap(),
                "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="
            );
        } else {
            assert!(!key.exists());
        }
        let account = accounts.get(&id).unwrap();
        assert_eq!(
            account.name,
            if legacy {
                "original"
            } else {
                "metadata-without-key"
            }
        );
        assert_eq!(account.cookies_json_encrypted, encrypted);
        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |this, cx| this.suspend(cx));
            window.remove_window();
        })
        .unwrap();
        owner.shutdown();
    }

    #[gpui_kit::test]
    async fn selected_credentials_fill_masked_editor_and_stale_results_are_discarded(
        cx: &mut TestAppContext,
    ) {
        cx.executor().allow_parking();
        let root = tempfile::tempdir().unwrap();
        let owner = RuntimeOwner::new().unwrap();
        let services = Services::new(
            owner.handle(),
            ConfigSource::Fixture {
                profiles: root.path().join("profiles.toml"),
                registry: root.path().join("registry.toml"),
                delay: Duration::ZERO,
            },
        );
        run(
            &services,
            Operation::AddProvider(CreateProviderRequest {
                name: "fixture".into(),
                base_url: "https://example.invalid".into(),
                checkin_path: None,
                balance_path: None,
                user_info_path: None,
                auth_header: None,
                auth_prefix: None,
                builtin_id: None,
            }),
            1,
        );
        let provider = services
            .checkin_operation_state()
            .snapshot
            .as_ref()
            .unwrap()
            .providers[0]
            .clone();
        for (n, name, cookie) in [(2, "first", "first-secret"), (3, "second", "second-secret")] {
            run(
                &services,
                Operation::AddAccount(
                    CreateAccountRequest {
                        provider_id: provider.id.clone(),
                        name: name.into(),
                        cookies_json: format!(r#"{{"session":"{cookie}","other":"opaque-extra"}}"#)
                            .into(),
                        api_user: format!("{name}-user"),
                        extra_config: "{}".into(),
                    },
                    crate::runtime::checkin::EnrollmentTarget::capture(&provider),
                ),
                n,
            );
        }
        let accounts = services
            .checkin_operation_state()
            .snapshot
            .as_ref()
            .unwrap()
            .accounts
            .clone();
        let first = accounts
            .iter()
            .find(|a| a.name == "first")
            .unwrap()
            .id
            .clone();
        let second = accounts
            .iter()
            .find(|a| a.name == "second")
            .unwrap()
            .id
            .clone();
        let (handle, view) = cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| CheckinView::new(services, window, cx))
            })
            .unwrap()
        });
        cx.update(|cx| view.update(cx, |this, cx| this.refresh(cx)));
        cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
            view.read(cx).rows().len() == 2
        })
        .await;
        let stale_request = cx
            .update_window(handle, |_, window, cx| {
                view.update(cx, |this, cx| {
                    this.edit(operations::EditorKind::Account(first.clone()), window, cx);
                    let request = this.editor.as_ref().unwrap().credentials.request;
                    assert!(this.editor.as_ref().unwrap().credentials.loading);
                    this.edit(operations::EditorKind::Account(second.clone()), window, cx);
                    request
                })
            })
            .unwrap();
        cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
            !view.read(cx).editor.as_ref().unwrap().credentials.loading
        })
        .await;
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let editor = view.read(cx).editor.as_ref().unwrap();
            assert_eq!(editor.fields[0].read(cx).value().as_str(), "second");
            assert_eq!(
                editor.fields[1].read(cx).value().as_str(),
                r#"{"session":"second-secret","other":"opaque-extra"}"#
            );
            assert_eq!(editor.fields[2].read(cx).value().as_str(), "second-user");
            assert_eq!(editor.fields[3].read(cx).value().as_str(), "second-secret");
            let session_input = editor.fields[3].clone();
            for node in gpui_kit::base::test_support::snapshots(window) {
                for visible in [node.label(), node.value()].into_iter().flatten() {
                    assert!(
                        !visible.contains("first-secret")
                            && !visible.contains("second-secret")
                            && !visible.contains("second-user")
                    );
                }
            }
            session_input.update(cx, |state, cx| {
                state.set_value("edited-session", window, cx)
            });
            window.render_frame(cx);
            assert!(
                gpui_kit::base::test_support::snapshots(window)
                    .iter()
                    .any(|node| node.label() == Some("Session cookie"))
            );
            assert!(
                !gpui_kit::base::test_support::snapshots(window)
                    .iter()
                    .any(|node| node.label() == Some("Cookies JSON"))
            );
            window.click("checkin-save", cx);
        })
        .unwrap();
        cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
            let current = view.read(cx);
            current.editor.is_none() && current.rows().iter().any(|row| row.id == second)
        })
        .await;
        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |this, cx| {
                this.open_account_credentials(&second, "edit-account", window, cx)
            });
        })
        .unwrap();
        cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
            !view.read(cx).editor.as_ref().unwrap().credentials.loading
        })
        .await;
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let editor = view.read(cx).editor.as_ref().unwrap();
            assert_eq!(editor.fields[3].read(cx).value().as_str(), "edited-session");
            let saved: serde_json::Value =
                serde_json::from_str(&editor.fields[1].read(cx).value()).unwrap();
            assert_eq!(saved["other"], "opaque-extra");
            assert_eq!(saved["session"], "edited-session");
            view.update(cx, |this, cx| this.advanced_cookies(window, cx));
            window.render_frame(cx);
            assert!(
                gpui_kit::base::test_support::snapshots(window)
                    .iter()
                    .any(|node| node.label() == Some("Cookies JSON"))
            );
            view.update(cx, |this, cx| {
                this.accept_account_credentials(
                    stale_request,
                    &first,
                    &Completion::Success(AccountCredentials {
                        account_id: first.clone(),
                        name: "stale".into(),
                        cookies: "stale-secret".into(),
                        api_user: "stale-user".into(),
                        revision: "stale".into(),
                    }),
                    cx,
                );
                assert!(this.editor.as_ref().unwrap().credentials.loaded.is_none());
                this.suspend(cx);
                assert!(this.editor.is_none());
                this.accept_account_credentials(
                    stale_request,
                    &first,
                    &Completion::Success(AccountCredentials {
                        account_id: first.clone(),
                        name: "late".into(),
                        cookies: "late-secret".into(),
                        api_user: "late-user".into(),
                        revision: "late".into(),
                    }),
                    cx,
                );
                assert!(this.editor.is_none());
            });
            window.remove_window();
        })
        .unwrap();
        owner.shutdown();
    }
}
