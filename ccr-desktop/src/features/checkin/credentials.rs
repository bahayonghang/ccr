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

    pub(super) fn smart_summary(
        &self,
        cx: &App,
    ) -> Option<
        Result<
            ccr_checkin::credential_parse::SmartCredentialSummary,
            ccr_checkin::credential_parse::CredentialParseError,
        >,
    > {
        if self.token
            || self.credentials.advanced
            || matches!(self.kind, operations::EditorKind::Provider(_))
        {
            return None;
        }
        let value = self.fields[3].read(cx).value();
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return None;
        }
        Some(ccr_checkin::credential_parse::inspect_credentials_input(
            trimmed, true,
        ))
    }

    pub(super) fn extracted_api_user(&self, cx: &App) -> Option<String> {
        if self.token || self.credentials.advanced {
            return None;
        }
        let entered = self.fields[2].read(cx).value();
        if !entered.is_empty() && self.auto_filled_api_user.as_deref() != Some(entered.as_str()) {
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
        if let Some(jwt) = extract_bearer_jwt_paste(trimmed) {
            let original_map = cookies.clone();
            cookies
                .as_object_mut()
                .ok_or(crate::runtime::checkin::OperationError::Invalid)?
                .insert("access_token".into(), serde_json::Value::String(jwt));
            if matches!(self.kind, operations::EditorKind::Account(_)) && cookies == original_map {
                return Ok(None);
            }
            return Ok(Some(cookies.to_string().into()));
        }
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
            && self.credentials.initial_cookies.as_ref()
                == Some(&content_version_token(original.as_bytes()))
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
    pub(super) fn sync_smart_api_user(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.token
            || editor.credentials.advanced
            || editor.credentials_locked()
            || matches!(editor.kind, operations::EditorKind::Provider(_))
        {
            return;
        }
        let current = editor.fields[2].read(cx).value().to_string();
        let is_auto = editor.auto_filled_api_user.as_deref() == Some(current.as_str());
        if !current.is_empty() && !is_auto {
            editor.auto_filled_api_user = None;
            return;
        }
        let extracted = {
            let value = editor.fields[3].read(cx).value();
            let trimmed = value.trim();
            if ccr_checkin::credential_parse::looks_like_structured_credentials(trimmed) {
                ccr_checkin::credential_parse::parse_credentials_input(trimmed, false)
                    .ok()
                    .and_then(|parsed| parsed.api_user)
            } else {
                None
            }
        };
        if let Some(api_user) = extracted {
            if current != api_user {
                editor.fields[2].update(cx, |state, cx| {
                    state.set_value(api_user.clone(), window, cx)
                });
            }
            editor.auto_filled_api_user = Some(api_user);
        } else if is_auto {
            editor.fields[2].update(cx, |state, cx| state.set_value("", window, cx));
            editor.auto_filled_api_user = None;
        }
    }

    pub(super) fn advanced_cookies(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        if self.operation.busy || editor.credentials_locked() || editor.credentials.loading {
            return;
        }
        if editor.credentials.advanced {
            let raw = editor.fields[1].read(cx).value();
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                editor.credentials.advanced = false;
                cx.notify();
                return;
            }
            match serde_json::from_str::<serde_json::Value>(trimmed)
                .ok()
                .and_then(|value| value.as_object().cloned())
            {
                Some(map) => {
                    let session = map
                        .get("session")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    editor.fields[3].update(cx, |state, cx| state.set_value(session, window, cx));
                    editor.credentials.advanced = false;
                }
                None => {
                    let mut state = (*self.operation).clone();
                    state.result = Some(Err(OperationError::Invalid));
                    self.operation = Arc::new(state);
                }
            }
            cx.notify();
            return;
        }
        match editor.cookie_patch(cx) {
            Ok(cookies) => {
                if let Some(api_user) = editor.extracted_api_user(cx) {
                    editor.fields[2].update(cx, |state, cx| {
                        state.set_value(api_user.clone(), window, cx)
                    });
                    editor.auto_filled_api_user = Some(api_user);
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

/// 从用户粘贴的 `Authorization: Bearer <jwt>` 或 `Bearer <jwt>` 提取 JWT，绝不回显密文。
pub(super) fn extract_bearer_jwt_paste(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\n') || trimmed.contains('\r') {
        return None;
    }
    let candidate = trimmed
        .split_once(':')
        .filter(|(header, _)| header.trim().eq_ignore_ascii_case("authorization"))
        .map(|(_, value)| value.trim())
        .unwrap_or(trimmed);
    let bearer = candidate
        .get(..7)
        .filter(|prefix| prefix.eq_ignore_ascii_case("bearer "))
        .map(|_| candidate[7..].trim())?;
    if bearer.is_empty()
        || bearer.starts_with("nap_")
        || !bearer.bytes().all(|b| b.is_ascii_graphic() && b != b';')
    {
        return None;
    }
    Some(bearer.to_owned())
}

/// Sub2API 站点专属中英文认证说明（明确区分 Bearer JWT 与 New API session Cookie / Api-User）。
pub(super) fn sub2api_guide_copy(cx: &App) -> &'static str {
    text(
        cx,
        "Sub2API requires a Bearer access token (JWT), not a New API session Cookie or Api-User. Sign in on the site and paste your JWT (or JSON with access_token / auth_token / token) above. If check-in is forbidden or the token expires, verify role permissions and sign in again. CCR never reads browser storage.",
        "Sub2API 需要 Bearer 访问令牌（JWT），不是 New API 的 session Cookie / Api-User。登录站点后复制 JWT（或含 access_token / auth_token / token 的 JSON）粘贴到上方；若提示角色无权签到或令牌失效，请确认账号权限并重新登录获取 JWT。CCR 不会读取浏览器数据。",
    )
}

/// Sub2API 专属错误说明，避免把 New API 的 Cookie / scope 文案套用到 Sub2API 站点。
pub(super) fn sub2api_failure_copy(error: OperationError, cx: &App) -> &'static str {
    match error {
        OperationError::Invalid | OperationError::TokenInvalid => text(
            cx,
            "Enter an account name and a valid Sub2API Bearer access token (JWT), Authorization: Bearer <jwt>, or JSON containing access_token / auth_token / token. New API session Cookie and Api-User are not used.",
            "请填写账户名称和有效的 Sub2API Bearer 访问令牌（JWT），支持裸 JWT、Authorization: Bearer <jwt> 或含 access_token / auth_token / token 的 JSON。无需填写 New API 的 session Cookie 或 Api-User。",
        ),
        OperationError::Credentials => text(
            cx,
            "Sub2API access token is invalid, expired, revoked, or the account is inactive. Sign in again and update your Bearer JWT.",
            "Sub2API 访问令牌无效、已过期、已撤销，或账号未激活/已停用。请重新登录站点并更新 Bearer JWT。",
        ),
        OperationError::ProviderResponse => text(
            cx,
            "The Sub2API site declined this request (daily check-in may be disabled, account role forbidden, or response malformed).",
            "Sub2API 站点拒绝了该请求（可能是签到已关闭、账号角色无权签到或响应格式异常）。",
        ),
        OperationError::Challenge => text(
            cx,
            "A WAF/Cloudflare verification challenge was detected. Complete verification in your browser and retry.",
            "检测到 WAF/Cloudflare 验证挑战，请先在浏览器完成验证后重试。",
        ),
        OperationError::Temporary => text(
            cx,
            "The Sub2API site is rate limiting requests or temporarily unavailable. Try again later.",
            "Sub2API 站点正在限流或暂时不可用，请稍后再试。",
        ),
        OperationError::Interrupted => text(
            cx,
            "Sub2API identity verification timed out or was interrupted. Test again.",
            "Sub2API 身份核对超时或中断，请重新测试。",
        ),
        OperationError::Network => text(
            cx,
            "Sub2API request failed or timed out. Check the connection and retry.",
            "Sub2API 请求失败或超时，请检查网络后重试。",
        ),
        value => operations::error(cx, value),
    }
}

/// 供凭据编辑入口复用的 Sub2API 提示条。
#[cfg_attr(not(test), allow(dead_code))]
#[inline(never)]
pub(super) fn sub2api_credentials_notice(cx: &App) -> gpui_kit::AnyElement {
    operations::feedback(
        "checkin-sub2api-credentials-notice",
        sub2api_guide_copy(cx),
        true,
    )
}

/// 供凭据编辑入口复用的 Sub2API 错误提示条。
#[cfg_attr(not(test), allow(dead_code))]
#[inline(never)]
pub(super) fn sub2api_error_notice(error: OperationError, cx: &App) -> gpui_kit::AnyElement {
    operations::warning(
        "checkin-sub2api-error-notice",
        sub2api_failure_copy(error, cx),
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

    #[gpui_kit::test]
    async fn sub2api_enrollment_and_error_copy_avoid_new_api_hints(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiI3In0.sub2_gpui_sig";
        assert_eq!(
            extract_bearer_jwt_paste(&format!("Authorization: Bearer {jwt}")).as_deref(),
            Some(jwt)
        );
        assert_eq!(
            extract_bearer_jwt_paste(&format!("Bearer {jwt}")).as_deref(),
            Some(jwt)
        );
        assert_eq!(
            extract_bearer_jwt_paste(&format!("Bearer nap_{}", "a".repeat(43))),
            None
        );
        assert_eq!(extract_bearer_jwt_paste("session=legacy"), None);
        assert_eq!(extract_bearer_jwt_paste("Bearer two parts"), None);
        assert!(super::super::enrollment::is_sub2api_paths(
            "/api/v1/redeem/checkin",
            "/api/v1/auth/me",
            "/api/v1/auth/me",
        ));
        assert!(!super::super::enrollment::is_sub2api_paths(
            "/api/user/checkin",
            "/api/user/self",
            "/api/user/self",
        ));

        let root = tempfile::tempdir().unwrap();
        let owner = RuntimeOwner::new().unwrap();
        let site = ccr_checkin::builtin_providers::get_builtin_provider_by_id("builtin-apifuli")
            .unwrap()
            .to_checkin_provider();
        let services = Services::new(
            owner.handle(),
            ConfigSource::Fixture {
                profiles: root.path().join("profiles.toml"),
                registry: root.path().join("registry.toml"),
                delay: Duration::ZERO,
            },
        );
        let db = root.path().join("checkin.db");
        let conn = rusqlite::Connection::open(&db).unwrap();
        let migrations = tempfile::tempdir().unwrap();
        ccr_db::database::migrations::run_all_migrations(&conn, migrations.path()).unwrap();
        ccr_db::database::repositories::checkin_repo::insert_provider(&conn, &site).unwrap();
        drop(conn);

        for width in [760., 1280.] {
            let (handle, view) = cx.update(|cx| {
                gpui_kit::init(cx);
                crate::theme::init(cx);
                let options = WindowOptions {
                    window_bounds: Some(gpui_kit::WindowBounds::Windowed(
                        gpui_kit::Bounds::centered(
                            None,
                            gpui_kit::size(gpui_kit::px(width), gpui_kit::px(760.)),
                            cx,
                        ),
                    )),
                    ..Default::default()
                };
                gpui_kit::open_window(options, cx, |window, cx| {
                    cx.new(|cx| CheckinView::new(services.clone(), window, cx))
                })
                .unwrap()
            });
            cx.update(|cx| view.update(cx, |this, cx| this.refresh(cx)));
            cx.wait_for(handle, Duration::from_secs(10), |w, _| {
                w.try_find("checkin-new-account").is_some()
            })
            .await;
            cx.update_window(handle, |_, w, cx| {
                w.click("checkin-new-account", cx);
                w.render_frame(cx);
                w.click(("checkin-provider-choice", 0usize), cx);
                w.render_frame(cx);
                assert!(w.try_find("enroll-cookie").is_none());
                assert!(w.try_find("enroll-token").is_none());
                assert!(w.find("enroll-sub2api-badge").visible());
                let guide_node = w.find("enroll-browser-guide-text");
                let guide_label = guide_node.label().unwrap();
                assert!(guide_label.contains("Sub2API"), "{guide_label}");
                assert!(guide_label.contains("Bearer"), "{guide_label}");
                assert!(guide_label.contains("JWT"), "{guide_label}");
                assert!(!guide_label.contains("profile:read"), "{guide_label}");
                assert!(!guide_label.contains("wallet:read"), "{guide_label}");
                assert!(!guide_label.contains("new_api_refresh"), "{guide_label}");
                let btn = w.find("enroll-open-site").bounds();
                assert!(
                    !guide_node.bounds().intersects(&btn),
                    "{width}: guide {:?} overlaps button {btn:?}",
                    guide_node.bounds()
                );
                for err in [
                    OperationError::Invalid,
                    OperationError::TokenInvalid,
                    OperationError::Credentials,
                    OperationError::ProviderResponse,
                    OperationError::Challenge,
                ] {
                    let msg = super::super::enrollment::failure_message(err, false, true, cx);
                    assert!(!msg.contains("profile:read"), "{err:?}: {msg}");
                    assert!(!msg.contains("wallet:read"), "{err:?}: {msg}");
                    assert!(!msg.contains("new_api_refresh"), "{err:?}: {msg}");
                    assert!(
                        !msg.contains("Check the cookies and API user"),
                        "{err:?}: {msg}"
                    );
                }
                let _ = sub2api_credentials_notice(cx);
                let _ = sub2api_error_notice(OperationError::Credentials, cx);
                view.update(cx, |this, cx| this.suspend(cx));
                w.remove_window();
            })
            .unwrap();
        }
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
