//! Configured providers and the bundled catalog share the read-only local projection.
use super::*;
use crate::runtime::checkin::Operation;
use ccr_checkin::managers::checkin::builtin_providers::get_builtin_provider_by_id;
use gpui_kit::prelude::FluentBuilder;
use operations::EditorKind;

use crate::runtime::checkin::CheckinProviderRow;
use crate::runtime::checkin::protocol_probe::{
    DetectedPanel, ProbeFailure, ProtocolProbeReport, apply_probe_non_destructive,
    probe_provider_url_blocking,
};
use crate::shell::{badge, flat_tooltip};
use crate::theme::Tone;
use ccr_checkin::protocol::{Capability, ProviderTemplate};
use gpui_kit::component::{ActiveTheme, Icon, IconName};
#[cfg(test)]
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;

#[derive(Clone)]
enum ProbeUiStatus {
    Probing,
    Done {
        report: Box<ProtocolProbeReport>,
        filled: Vec<&'static str>,
        kept: Vec<&'static str>,
    },
}

struct ProviderProbeSlot {
    base_field_id: gpui_kit::EntityId,
    probed_url: Option<String>,
    request_id: u64,
    status: Option<ProbeUiStatus>,
    _task: Option<Task<()>>,
    _sub: Option<Subscription>,
}

thread_local! {
    static PROBE_SLOTS: RefCell<HashMap<gpui_kit::EntityId, ProviderProbeSlot>> =
        RefCell::new(HashMap::new());
    #[cfg(test)]
    static TEST_ALLOW_LOOPBACK: Cell<bool> = const { Cell::new(false) };
}

fn allow_loopback_probe() -> bool {
    #[cfg(test)]
    {
        TEST_ALLOW_LOOPBACK.with(Cell::get)
    }
    #[cfg(not(test))]
    {
        false
    }
}

fn read_probe_status(
    view_id: gpui_kit::EntityId,
    base_field_id: gpui_kit::EntityId,
    current_url: &str,
) -> Option<ProbeUiStatus> {
    PROBE_SLOTS.with(|slots| {
        let mut map = slots.borrow_mut();
        let slot = map.get_mut(&view_id)?;
        if slot.base_field_id != base_field_id {
            map.remove(&view_id);
            return None;
        }
        // 站址与探测时刻不一致时立即作废旧结论并取消在途任务
        if slot.probed_url.as_deref() != Some(current_url.trim()) {
            slot.probed_url = None;
            slot.status = None;
            slot._task = None;
            slot.request_id = slot.request_id.wrapping_add(1);
            return None;
        }
        slot.status.clone()
    })
}

fn is_probe_busy(view_id: gpui_kit::EntityId, base_field_id: gpui_kit::EntityId) -> bool {
    PROBE_SLOTS.with(|slots| {
        slots.borrow().get(&view_id).is_some_and(|slot| {
            slot.base_field_id == base_field_id
                && matches!(slot.status, Some(ProbeUiStatus::Probing))
        })
    })
}

fn invalidate_probe_slot(
    view_id: gpui_kit::EntityId,
    base_field_id: gpui_kit::EntityId,
    url: &str,
) {
    PROBE_SLOTS.with(|slots| {
        let mut map = slots.borrow_mut();
        let Some(slot) = map.get_mut(&view_id) else {
            return;
        };
        if slot.base_field_id == base_field_id && slot.probed_url.as_deref() != Some(url.trim()) {
            slot.probed_url = None;
            slot.status = None;
            slot._task = None;
            slot.request_id = slot.request_id.wrapping_add(1);
        }
    });
}

impl Editor {
    pub(super) fn provider_template(&self) -> ProviderTemplate {
        if let Some(template) = self.template {
            return template;
        }
        if let EditorKind::Provider(Some(target)) = &self.kind {
            if target.capabilities == Default::default() {
                return ProviderTemplate::Unknown;
            }
            if target.capabilities.checkin == Capability::Unsupported {
                return ProviderTemplate::BalanceOnly;
            }
        }
        ProviderTemplate::NewApi
    }
}

impl CheckinView {
    pub(super) fn provider_review_pending(&self, editor: &Editor) -> bool {
        matches!(&editor.kind, EditorKind::Provider(Some(target)) if !self.data().is_some_and(|data|data.providers.iter().any(|row| &row.target == target)))
    }

    pub(super) fn linked_accounts(&self, editor: &Editor) -> usize {
        if let EditorKind::Provider(Some(target)) = &editor.kind {
            return self
                .data()
                .map_or(0, |data| account_count(data, &target.id));
        }
        0
    }

    pub(super) fn provider_settings(
        &self,
        editor: &Editor,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        use crate::shell::badge;
        let linked = self.linked_accounts(editor);
        let current = editor.provider_template();
        let mut group = div().flex().flex_col().gap(px(8.));
        if self.provider_review_pending(editor) {
            return group.child(operations::warning("checkin-provider-impact",text(cx,"Confirm the latest site and linked accounts before saving. Reopen the editor if the site changed.","请先核对最新站点和关联账户。站点变化后请重新打开编辑器。")));
        }
        if let EditorKind::Provider(Some(target)) = &editor.kind {
            let local = self
                .data()
                .and_then(|data| data.providers.iter().find(|p| p.id == target.id));
            let label = local.map(|row| row.address_label(cx)).unwrap_or_default();
            let impact = format!(
                "{label} · {linked} {} · {}",
                if linked == 1 {
                    text(cx, "account", "个关联账户")
                } else {
                    text(cx, "accounts", "个关联账户")
                },
                if linked > 0 {
                    text(
                        cx,
                        "Disabling pauses provider requests for all linked accounts. To change endpoints, add a separate provider.",
                        "停用后所有关联账户将停止请求。更换地址或路径请另建提供商。",
                    )
                } else {
                    text(
                        cx,
                        "Leave fields blank to keep saved values. Endpoint changes clear verification caches.",
                        "编辑时留空保留原值。更改地址或路径会清除验证缓存。",
                    )
                }
            );
            group = group.child(
                div()
                    .id("checkin-provider-impact")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(impact.clone())
                    .child(impact),
            );
        }
        let mut templates = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(text(cx, "Protocol", "协议模板"));
        for (template, id, label) in [
            (
                ProviderTemplate::NewApi,
                "new-api",
                text(cx, "New API", "New API 兼容"),
            ),
            (
                ProviderTemplate::BalanceOnly,
                "balance",
                text(cx, "Balance only", "仅余额"),
            ),
            (
                ProviderTemplate::Unknown,
                "unknown",
                text(cx, "Unknown", "未知协议"),
            ),
        ] {
            templates = templates.child(badge::filter_chip(
                Button::new(format!("checkin-template-{id}"))
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(editor) = &mut this.editor
                            && editor.provider_template() != template
                        {
                            editor.template = Some(template);
                            cx.notify();
                        }
                    })),
                current == template,
                locked || linked > 0,
                cx,
            ));
        }
        group = group.child(templates);
        let probe_busy = is_probe_busy(cx.entity_id(), editor.fields[1].entity_id());
        let probe_url = editor.fields[1].read(cx).value().to_string();
        let probe_status =
            read_probe_status(cx.entity_id(), editor.fields[1].entity_id(), &probe_url);
        let probe_button = surface::outlined_button(
            Button::new("checkin-probe-protocol")
                .label(if probe_busy {
                    text(cx, "Probing…", "探测中…")
                } else {
                    text(cx, "Detect protocol", "探测站点协议")
                })
                .on_click(cx.listener(|this, _, window, cx| {
                    this.trigger_protocol_probe(window, cx);
                })),
            locked || linked > 0 || probe_busy,
            false,
            cx,
        );
        group = group.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .child(probe_button)
                .child(
                    div()
                        .text_size(theme::text_size(theme::META_SIZE))
                        .text_color(cx.theme().muted_foreground)
                        .child(text(
                            cx,
                            "Read-only public GET · no credentials sent",
                            "仅只读探测公开接口，不携带任何凭据",
                        )),
                ),
        );
        if let Some(status) = probe_status {
            group = group.child(render_probe_status(&status, cx));
        }
        if current == ProviderTemplate::Unknown {
            return group.child(text(cx,"Save the site only. No credentials, tests or check-in requests until a compatible protocol is selected.", "仅保存站点，选择兼容协议后才能添加凭据、测试或签到。"));
        }
        let disclosure = Button::new("checkin-provider-advanced")
            .label(if editor.advanced_provider {
                text(cx, "Hide advanced settings", "收起高级设置")
            } else {
                text(cx, "Advanced settings", "高级设置")
            })
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(editor) = &mut this.editor {
                    editor.advanced_provider = !editor.advanced_provider;
                    cx.notify();
                }
            }));
        group = group.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .child(semantics::ghost_button(
                    semantics::disclosure(disclosure, editor.advanced_provider),
                    locked,
                    false,
                    cx,
                ))
                .child(text(
                    cx,
                    "HTTPS · Cookie · Not tested on save",
                    "HTTPS · Cookie · 保存时不联网测试",
                )),
        );
        if editor.advanced_provider {
            group = group.child(text(cx, "Use paths starting with /. Header and prefix are metadata only. Do not enter keys here.", "路径以 / 开头。认证头与前缀仅记录配置，不在此处填写密钥。"));
        }
        group
    }

    #[inline(never)]
    fn trigger_protocol_probe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        if self.linked_accounts(editor) > 0 || self.operation.busy {
            return;
        }
        let view_id = cx.entity_id();
        let base_field = editor.fields[1].clone();
        let base_field_id = base_field.entity_id();
        let target_url = base_field.read(cx).value().trim().to_owned();
        let allow_loopback = allow_loopback_probe();

        let sub = cx.subscribe(&base_field, move |this, input, event, cx| {
            if matches!(event, InputEvent::Change) {
                let next = input.read(cx).value().to_string();
                let should_notify = PROBE_SLOTS.with(|slots| {
                    slots.borrow().get(&view_id).is_some_and(|slot| {
                        slot.base_field_id == base_field_id
                            && slot.probed_url.as_deref() != Some(next.trim())
                    })
                });
                if should_notify {
                    invalidate_probe_slot(view_id, base_field_id, &next);
                    let _ = this;
                    cx.notify();
                }
            }
        });

        let request_id = PROBE_SLOTS.with(|slots| {
            let mut map = slots.borrow_mut();
            let next_id = map
                .get(&view_id)
                .map_or(1, |slot| slot.request_id.wrapping_add(1));
            map.insert(
                view_id,
                ProviderProbeSlot {
                    base_field_id,
                    probed_url: Some(target_url.clone()),
                    request_id: next_id,
                    status: Some(ProbeUiStatus::Probing),
                    _task: None,
                    _sub: Some(sub),
                },
            );
            next_id
        });
        cx.notify();

        let probed_url = target_url.clone();
        let bg = cx
            .background_executor()
            .spawn(async move { probe_provider_url_blocking(&target_url, allow_loopback) });
        let task = cx.spawn_in(window, async move |weak, cx| {
            let report = bg.await;
            let _ = weak.update_in(cx, |this, window, cx| {
                let still_current = PROBE_SLOTS.with(|slots| {
                    slots.borrow().get(&view_id).is_some_and(|slot| {
                        slot.base_field_id == base_field_id
                            && slot.request_id == request_id
                            && slot.probed_url.as_deref() == Some(probed_url.as_str())
                    })
                });
                if !still_current {
                    return;
                }
                let Some(editor) = &mut this.editor else {
                    invalidate_probe_slot(view_id, base_field_id, "");
                    return;
                };
                if editor.fields[1].entity_id() != base_field_id
                    || editor.fields[1].read(cx).value().trim() != probed_url
                {
                    invalidate_probe_slot(view_id, base_field_id, "");
                    cx.notify();
                    return;
                }
                let current_fields = crate::runtime::checkin::protocol_probe::ProviderDraftFields {
                    checkin_path: editor.fields[2].read(cx).value().to_string(),
                    balance_path: editor.fields[3].read(cx).value().to_string(),
                    user_info_path: editor.fields[4].read(cx).value().to_string(),
                    auth_header: editor.fields[5].read(cx).value().to_string(),
                };
                let prefill = apply_probe_non_destructive(&current_fields, &report);
                for (idx, value) in [
                    (2usize, prefill.checkin_path),
                    (3usize, prefill.balance_path),
                    (4usize, prefill.user_info_path),
                    (5usize, prefill.auth_header),
                ] {
                    if let Some(val) = value {
                        editor.fields[idx].update(cx, |state, cx| {
                            state.set_value(val, window, cx);
                        });
                    }
                }
                if editor.template.is_none()
                    && let Some(template) = prefill.suggested_template
                {
                    editor.template = Some(template);
                }
                PROBE_SLOTS.with(|slots| {
                    if let Some(slot) = slots.borrow_mut().get_mut(&view_id)
                        && slot.request_id == request_id
                    {
                        slot.status = Some(ProbeUiStatus::Done {
                            report: Box::new(report),
                            filled: prefill.filled,
                            kept: prefill.kept,
                        });
                        slot._task = None;
                    }
                });
                cx.notify();
            });
        });
        PROBE_SLOTS.with(|slots| {
            if let Some(slot) = slots.borrow_mut().get_mut(&view_id)
                && slot.request_id == request_id
            {
                slot._task = Some(task);
            }
        });
    }
}

#[inline(never)]
fn render_probe_status(status: &ProbeUiStatus, cx: &App) -> gpui_kit::AnyElement {
    let (icon, tone, summary) = match status {
        ProbeUiStatus::Probing => (
            IconName::Info,
            Tone::Neutral,
            text(
                cx,
                "Probing public endpoints (read-only)…",
                "正在只读探测公开状态接口…",
            )
            .to_owned(),
        ),
        ProbeUiStatus::Done {
            report,
            filled,
            kept,
        } => {
            if let Some(failure) = report.failure {
                let reason = report.reason.as_deref().unwrap_or_else(|| match failure {
                    ProbeFailure::Unreachable => text(cx, "Site unreachable", "站点不可达"),
                    ProbeFailure::ChallengeDetected => text(
                        cx,
                        "Verification challenge detected",
                        "检测到人机或 WAF 挑战页",
                    ),
                    ProbeFailure::InvalidJson => text(
                        cx,
                        "Public status endpoint returned invalid JSON",
                        "公开状态接口返回异常 JSON",
                    ),
                    ProbeFailure::RedirectBlocked => {
                        text(cx, "Redirect blocked", "已拦截重定向响应")
                    }
                    ProbeFailure::InsecureScheme => {
                        text(cx, "HTTPS URL required", "需要 HTTPS 站址")
                    }
                    ProbeFailure::InvalidUrl => text(cx, "Invalid base URL", "站址格式无效"),
                    ProbeFailure::Unrecognized => {
                        text(cx, "Unrecognized panel protocol", "未识别出已知面板协议")
                    }
                });
                (
                    IconName::TriangleAlert,
                    Tone::Warning,
                    format!(
                        "{} · {reason}",
                        text(cx, "Auto-probed · not verified", "自动探测 · 未实测验证")
                    ),
                )
            } else {
                let panel_label = match report.panel {
                    DetectedPanel::NewApiV1 => "New API v1",
                    DetectedPanel::NewApiLegacy => text(cx, "New API legacy", "New API 兼容版"),
                    DetectedPanel::Veloera => "Veloera",
                    DetectedPanel::Wong => "Wong",
                    DetectedPanel::Sub2Api => "Sub2API",
                    DetectedPanel::Challenge => text(cx, "Challenge", "挑战页"),
                    DetectedPanel::Unknown => text(cx, "Unknown", "未知"),
                };
                let mut parts = vec![
                    panel_label.to_string(),
                    text(
                        cx,
                        "Auto-probed · not verified with account",
                        "自动探测 · 尚未经账户实测验证",
                    )
                    .to_owned(),
                ];
                if let Some(dialect) = &report.dialect {
                    parts.push(dialect.clone());
                }
                if let Some(login) = &report.login_path {
                    parts.push(format!("{}: {login}", text(cx, "Login", "登录路径")));
                }
                match report.supports_checkin {
                    Some(true) => parts.push(text(cx, "Check-in enabled", "支持签到").to_owned()),
                    Some(false) => parts.push(
                        text(cx, "Check-in disabled/unsupported", "未开启或不支持签到").to_owned(),
                    ),
                    None => {}
                }
                if let Some(rate) = report.quota_per_unit {
                    parts.push(format!("quota_per_unit={rate}"));
                }
                if !filled.is_empty() {
                    parts.push(format!(
                        "{}: {}",
                        text(cx, "Prefilled", "已预填"),
                        filled.join(", ")
                    ));
                }
                if !kept.is_empty() {
                    parts.push(format!(
                        "{}: {}",
                        text(cx, "Kept manual", "保留手填"),
                        kept.join(", ")
                    ));
                }
                (IconName::Check, Tone::Success, parts.join(" · "))
            }
        }
    };
    let colors = theme::tone_colors(tone, cx.theme().mode);
    div()
        .id("checkin-probe-status")
        .test_support()
        .role(gpui_kit::Role::Status)
        .aria_label(summary.clone())
        .flex()
        .items_start()
        .gap(px(6.))
        .p(px(8.))
        .rounded(px(6.))
        .bg(colors.fill)
        .border_1()
        .border_color(colors.edge)
        .text_size(theme::text_size(theme::META_SIZE))
        .text_color(colors.ink)
        .child(Icon::new(icon).size(px(14.)))
        .child(div().min_w_0().flex_1().child(summary))
        .into_any_element()
}

fn account_count(data: &CheckinData, id: &str) -> usize {
    data.accounts
        .iter()
        .filter(|row| row.provider_id == id)
        .count()
}

impl CheckinView {
    pub(super) fn render_provider_rows(
        &self,
        snapshot: &CheckinData,
        cx: &mut Context<Self>,
    ) -> Vec<gpui_kit::AnyElement> {
        let mut children = Vec::new();
        let locked = self.operation.busy;
        for (index, p) in snapshot.providers.iter().enumerate() {
            let linked = account_count(snapshot, &p.id);
            let policy = p.builtin_id.as_deref().and_then(get_builtin_provider_by_id);
            let status = cache_status(p, policy.as_ref(), cx);
            let caps = self.operation.provider_status(&p.target);
            let connection = match caps.identity {
                Capability::Verified => text(
                    cx,
                    "Connection · Verified this session",
                    "连接 · 本次运行实测成功",
                ),
                Capability::Failed => text(
                    cx,
                    "Connection · Failed this session",
                    "连接 · 本次运行实测失败",
                ),
                _ => text(
                    cx,
                    "Connection · Not tested this session",
                    "连接 · 本次运行尚未测试",
                ),
            };
            let enabled = if p.enabled {
                text(cx, "Enabled", "已启用")
            } else {
                text(cx, "Disabled", "已停用")
            };
            let count = format!(
                "{linked} {}",
                if linked == 1 {
                    text(cx, "account", "个关联账户")
                } else {
                    text(cx, "accounts", "个关联账户")
                }
            );
            let summary = format!("{enabled} · {count} · {connection} · {status}");
            let action = if p.enabled {
                text(cx, "Disable", "停用")
            } else {
                text(cx, "Enable", "启用")
            };
            let impact = format!(
                "{} · {count} · {action} · {}",
                p.address_label(cx),
                if p.enabled {
                    text(
                        cx,
                        "Pause requests for all linked accounts?",
                        "暂停所有关联账户的站点请求？",
                    )
                } else {
                    text(
                        cx,
                        "Allow requests for all linked accounts?",
                        "允许所有关联账户向此站点发送请求？",
                    )
                }
            );
            let meta = status::provider_meta(p, &self.directory, &self.operation, cx);
            let mut badges = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(4.))
                .child(
                    badge::icon_tag(
                        format!("checkin-provider-enabled-{index}"),
                        if p.enabled {
                            IconName::Check
                        } else {
                            IconName::TriangleAlert
                        },
                        enabled,
                        if p.enabled {
                            Tone::Success
                        } else {
                            Tone::Neutral
                        },
                        cx,
                    )
                    .test_support(),
                )
                .child(
                    status::dialect_tag(
                        format!("checkin-provider-dialect-{index}"),
                        meta.dialect_label,
                        cx,
                    )
                    .test_support()
                    .tooltip(flat_tooltip::flat(format!(
                        "{}: {}",
                        text(cx, "Protocol dialect", "协议方言"),
                        meta.dialect_label
                    ))),
                )
                .child(
                    badge::icon_tag(
                        format!("checkin-provider-origin-{index}"),
                        meta.origin_icon,
                        meta.origin_label,
                        meta.origin_tone,
                        cx,
                    )
                    .test_support()
                    .tooltip(flat_tooltip::flat(meta.origin_tooltip)),
                );
            if meta.known_issue {
                badges = badges.child(
                    badge::icon_tag(
                        format!("checkin-provider-issue-{index}"),
                        IconName::TriangleAlert,
                        text(cx, "Known issue", "已知异常"),
                        Tone::Warning,
                        cx,
                    )
                    .test_support(),
                );
            }
            if let Some(ref probe_label) = meta.probe_label {
                badges = badges.child(
                    badge::icon_tag(
                        format!("checkin-provider-probe-{index}"),
                        meta.probe_icon,
                        probe_label.clone(),
                        meta.probe_tone,
                        cx,
                    )
                    .test_support()
                    .when_some(meta.probe_tooltip.clone(), |el, tip| {
                        el.tooltip(flat_tooltip::flat(tip))
                    }),
                );
            }
            if let Some(ok) = meta.measured {
                let (m_icon, m_label, m_tone) = if ok {
                    (
                        IconName::Check,
                        text(cx, "Verified", "实测成功"),
                        Tone::Success,
                    )
                } else {
                    (
                        IconName::CircleAlert,
                        text(cx, "Test failed", "实测失败"),
                        Tone::Danger,
                    )
                };
                badges = badges.child(
                    badge::icon_tag(
                        format!("checkin-provider-measured-{index}"),
                        m_icon,
                        m_label,
                        m_tone,
                        cx,
                    )
                    .test_support(),
                );
            }
            if !p.target.available() {
                badges = badges.child(
                    badge::icon_tag(
                        format!("checkin-provider-review-{index}"),
                        IconName::TriangleAlert,
                        text(cx, "Review address", "需核对地址"),
                        Tone::Warning,
                        cx,
                    )
                    .test_support(),
                );
            } else {
                for (name, key, cached, required) in [
                    (
                        "WAF",
                        "waf",
                        p.waf_cached,
                        policy.as_ref().is_some_and(|b| b.requires_waf_bypass),
                    ),
                    (
                        "CF",
                        "cf",
                        p.cf_cached,
                        policy.as_ref().is_some_and(|b| b.requires_cf_clearance),
                    ),
                ] {
                    if cached || required {
                        let (icon, label, tone) = if cached {
                            (
                                IconName::Check,
                                if is_chinese(cx) {
                                    format!("{name} 已缓存")
                                } else {
                                    format!("{name} cached")
                                },
                                Tone::Success,
                            )
                        } else {
                            (
                                IconName::TriangleAlert,
                                if is_chinese(cx) {
                                    format!("{name} 缺失")
                                } else {
                                    format!("{name} missing")
                                },
                                Tone::Warning,
                            )
                        };
                        badges = badges.child(
                            badge::icon_tag(
                                format!("checkin-provider-{key}-badge-{index}"),
                                icon,
                                label,
                                tone,
                                cx,
                            )
                            .test_support(),
                        );
                    }
                }
            }
            let layers = theme::layers(cx);
            let mode = cx.theme().mode;
            let (avatar_bg, avatar_edge, avatar_ink) = if !p.target.available() {
                let tone = theme::tone_colors(Tone::Warning, mode);
                (tone.fill, tone.edge, tone.ink)
            } else if p.enabled {
                let tone = theme::tone_colors(Tone::Success, mode);
                (tone.fill, tone.edge, tone.ink)
            } else {
                (
                    layers.well.color(),
                    layers.divider.color(),
                    cx.theme().muted_foreground,
                )
            };
            let highlighted = self.directory.highlighted_provider_id.as_deref() == Some(&p.id);
            let mut row = surface::surface_card(cx)
                .id(format!("checkin-provider-card-{index}"))
                .test_support()
                .relative()
                .flex()
                .flex_col()
                .gap(px(8.))
                .px(px(14.))
                .py(px(12.))
                .flex_shrink_0()
                .when(highlighted, |card| {
                    card.border_color(cx.theme().primary).child(
                        div()
                            .id(format!("checkin-provider-highlight-bar-{index}"))
                            .test_support()
                            .absolute()
                            .left(px(0.))
                            .top(px(10.))
                            .bottom(px(10.))
                            .w(px(3.))
                            .rounded(px(1.5))
                            .bg(cx.theme().primary),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .min_w(px(240.))
                                .max_w_full()
                                .flex_1()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .child(
                                    div()
                                        .flex()
                                        .flex_shrink_0()
                                        .items_center()
                                        .justify_center()
                                        .size(theme::text_size(36.))
                                        .rounded(px(8.))
                                        .bg(avatar_bg)
                                        .border_1()
                                        .border_color(avatar_edge)
                                        .text_color(avatar_ink)
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        .child(p.name.chars().take(1).collect::<String>()),
                                )
                                .child(
                                    div()
                                        .id(format!("checkin-provider-address-{index}"))
                                        .test_support()
                                        .role(gpui_kit::Role::Label)
                                        .aria_label(p.address_label(cx))
                                        .min_w_0()
                                        .text_size(theme::text_size(theme::BODY_SIZE + 1.))
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        .child(p.address_label(cx)),
                                ),
                        )
                        .child(badges),
                )
                .child(
                    div()
                        .id(format!("checkin-provider-summary-{index}"))
                        .test_support()
                        .role(gpui_kit::Role::Status)
                        .aria_label(summary.clone())
                        .flex()
                        .gap(px(4.))
                        .text_size(theme::text_size(theme::META_SIZE))
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            Icon::new(if !p.enabled || !p.target.available() {
                                IconName::TriangleAlert
                            } else {
                                IconName::Info
                            })
                            .size(px(16.)),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .child(format!("{enabled} · {connection} · {status}")),
                        )
                        .child(
                            div()
                                .font_features(theme::tabular_figures())
                                .text_right()
                                .child(count),
                        ),
                );
            let add = p.target.clone();
            let edit = p.target.clone();
            let toggle = p.target.clone();
            let info = p.id.clone();
            let locate = p.id.clone();
            let delete = p.target.clone();
            let expanded = self.provider_detail.as_ref() == Some(&p.id);
            let primary_controls = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .child(
                    self.origin_control(
                        &format!("provider-add-{}", p.id),
                        surface::outlined_button(
                            Button::new(format!("checkin-provider-add-{index}"))
                                .label(text(cx, "Add account", "添加账户"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.remember_editor_source(&format!(
                                        "provider-add-{}",
                                        add.id
                                    ));
                                    this.edit(
                                        EditorKind::AddAccount(
                                            add.clone(),
                                            enrollment::Step::Method,
                                        ),
                                        window,
                                        cx,
                                    );
                                })),
                            locked || !p.target.available(),
                            false,
                            cx,
                        ),
                    ),
                )
                .child(surface::outlined_button(
                    Button::new(format!("checkin-provider-accounts-{index}"))
                        .label(text(cx, "View associated accounts", "查看关联账户"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.switch_tab(CheckinTab::Accounts, window, cx);
                            this.provider_filter = Some(locate.clone());
                            this.query.clear();
                            this.search
                                .update(cx, |input, cx| input.set_value("", window, cx));
                            this.scroll.set_offset(Default::default());
                            this.focus_control("checkin-new-account");
                            cx.notify();
                        })),
                    linked == 0,
                    false,
                    cx,
                ))
                .child(
                    self.origin_control(
                        &format!("provider-{}", p.id),
                        surface::outlined_button(
                            Button::new(("checkin-edit-provider", index))
                                .label(text(cx, "Edit provider", "编辑提供商"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.remember_editor_source(&format!("provider-{}", edit.id));
                                    this.edit(EditorKind::Provider(Some(edit.clone())), window, cx);
                                })),
                            locked,
                            false,
                            cx,
                        ),
                    ),
                )
                .child(
                    self.origin_control(
                        &format!("provider-toggle-{}", p.id),
                        surface::outlined_button(
                            Button::new(format!("checkin-provider-toggle-{index}"))
                                .label(if p.enabled {
                                    text(cx, "Disable", "停用")
                                } else {
                                    text(cx, "Enable", "启用")
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let request = ccr_db::models::checkin::UpdateProviderRequest {
                                        enabled: Some(!toggle.enabled),
                                        name: None,
                                        base_url: None,
                                        checkin_path: None,
                                        balance_path: None,
                                        user_info_path: None,
                                        auth_header: None,
                                        auth_prefix: None,
                                    };
                                    let operation = Operation::UpdateProvider(
                                        toggle.clone(),
                                        Box::new(request),
                                        linked,
                                    );
                                    if linked == 0 {
                                        this.start(operation, cx);
                                    } else {
                                        this.confirm_entry(
                                            operation,
                                            impact.clone(),
                                            &format!("provider-toggle-{}", toggle.id),
                                            cx,
                                        );
                                    }
                                })),
                            locked,
                            false,
                            cx,
                        ),
                    ),
                )
                .child(surface::outlined_button(
                    semantics::disclosure(
                        Button::new(format!("checkin-provider-info-{index}"))
                            .label(text(cx, "Capabilities", "站点能力"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.provider_detail = (!expanded).then(|| info.clone());
                                cx.notify();
                            })),
                        expanded,
                    ),
                    false,
                    false,
                    cx,
                ));
            let catalog_entry = p.builtin_id.as_deref().and_then(|id| {
                self.directory
                    .catalog_items()
                    .iter()
                    .find(|item| item.provider.id == id)
                    .map(|item| item.entry.clone())
                    .or_else(|| {
                        ccr_checkin::builtin_providers::get_catalog_entry_by_id(id).cloned()
                    })
            });
            let platform_drafts =
                collect_platform_drafts(catalog_entry.as_ref(), &p.name, p.target.available());
            let catalog_match_id = p.builtin_id.as_deref().and_then(|id| {
                self.directory
                    .catalog_items()
                    .iter()
                    .any(|item| item.provider.id == id)
                    .then(|| id.to_owned())
            });
            let mut primary_controls = primary_controls;
            if let Some(builtin_id) = catalog_match_id {
                let target_id = builtin_id.clone();
                primary_controls = primary_controls.child(
                    self.origin_control(
                        &format!("provider-catalog-{}", p.id),
                        surface::outlined_button(
                            Button::new(format!("checkin-provider-in-catalog-{index}"))
                                .icon(IconName::Search)
                                .label(text(cx, "View in catalog", "在目录中查看"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.locate_in_catalog(&target_id, window, cx);
                                })),
                            false,
                            false,
                            cx,
                        ),
                    ),
                );
            }
            let mut blocked_notes = Vec::new();
            for state in platform_drafts {
                match state {
                    PlatformDraftAvailability::Ready(draft) => {
                        let key = platform_key(draft.platform);
                        let label = platform_draft_action_label(draft.platform, cx);
                        primary_controls = primary_controls.child(
                            div()
                                .id(format!("checkin-provider-draft-tip-{key}-{index}"))
                                .tooltip(flat_tooltip::flat(text(
                                    cx,
                                    "Opens an unsaved profile draft with name and base URL only. No check-in credentials are carried.",
                                    "以未保存配置方案草稿打开名称与接口地址，绝不携带签到凭据。",
                                )))
                                .child(surface::outlined_button(
                                    Button::new(format!("checkin-provider-draft-{key}-{index}"))
                                        .icon(IconName::ChevronRight)
                                        .label(label)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.emit_profile_draft(draft.clone(), cx);
                                        })),
                                    locked,
                                    false,
                                    cx,
                                )),
                        );
                    }
                    PlatformDraftAvailability::Blocked {
                        platform,
                        key,
                        reason_en,
                        reason_zh,
                    } => {
                        let reason = text(cx, reason_en, reason_zh);
                        primary_controls = primary_controls.child(
                            div()
                                .id(format!("checkin-provider-draft-blocked-tip-{key}-{index}"))
                                .tooltip(flat_tooltip::flat(reason))
                                .child(surface::outlined_button(
                                    Button::new(format!(
                                        "checkin-provider-draft-blocked-{key}-{index}"
                                    ))
                                    .label(platform_draft_action_label(platform, cx)),
                                    true,
                                    false,
                                    cx,
                                )),
                        );
                        if !blocked_notes
                            .iter()
                            .any(|(_, existing)| existing == &reason)
                        {
                            blocked_notes.push((key, reason));
                        }
                    }
                }
            }
            let delete_locked = locked || linked > 0;
            let delete_button = Button::new(("checkin-delete-provider", index))
                .label(text(cx, "Delete provider", "删除提供商"))
                .text_color(if delete_locked {
                    cx.theme().muted_foreground
                } else {
                    cx.theme().danger
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    let Some(provider) = this
                        .data()
                        .and_then(|data| data.providers.iter().find(|p| p.target == delete))
                    else {
                        return;
                    };
                    let notice = format!(
                        "{} · {}",
                        provider.address_label(cx),
                        text(
                            cx,
                            "Delete this provider and its verification cache?",
                            "删除此提供商和验证缓存？"
                        )
                    );
                    this.confirm_entry(
                        Operation::DeleteProvider(delete.clone()),
                        notice,
                        &format!("provider-delete-{}", delete.id),
                        cx,
                    );
                }));
            let controls = div()
                .pt(px(10.))
                .border_t_1()
                .border_color(layers.divider.color())
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(primary_controls)
                .child(self.origin_control(
                    &format!("provider-delete-{}", p.id),
                    surface::outlined_button(delete_button, delete_locked, false, cx),
                ));
            row = row.child(controls);
            for (key, reason) in blocked_notes {
                row = row.child(
                    div()
                        .id(format!("checkin-provider-draft-reason-{key}-{index}"))
                        .test_support()
                        .role(gpui_kit::Role::Status)
                        .aria_label(reason)
                        .text_size(theme::text_size(theme::META_SIZE))
                        .text_color(theme::tone_colors(Tone::Warning, cx.theme().mode).ink)
                        .child(reason),
                );
            }
            if linked > 0 {
                row = row.child(
                    div()
                        .text_size(theme::text_size(theme::META_SIZE))
                        .child(text(
                            cx,
                            "Remove linked accounts before deleting this provider.",
                            "移除关联账户后才可删除此提供商。",
                        )),
                );
            }
            if expanded {
                let details = format!("{} · {status}", capability_labels(caps, cx));
                row = row.child(
                    div()
                        .id("checkin-provider-status")
                        .test_support()
                        .role(gpui_kit::Role::Status)
                        .aria_label(details.clone())
                        .flex()
                        .gap(px(4.))
                        .child(
                            Icon::new(if p.target.available() {
                                IconName::Info
                            } else {
                                IconName::TriangleAlert
                            })
                            .size(px(16.)),
                        )
                        .child(div().min_w_0().child(details)),
                );
                let target = p.target.clone();
                row = row.child(
                    self.origin_control(
                        &format!("provider-waf-{}", p.id),
                        surface::outlined_button(
                            Button::new(format!("checkin-provider-waf-{index}"))
                                .label(text(cx, "Manage verification cookies", "管理验证 Cookie"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.remember_editor_source(&format!(
                                        "provider-waf-{}",
                                        target.id
                                    ));
                                    this.open_provider_verification(target.clone(), window, cx);
                                })),
                            locked || !p.target.available(),
                            false,
                            cx,
                        ),
                    ),
                );
                if linked == 1
                    && let Some(account) = snapshot.accounts.iter().find(|a| a.provider_id == p.id)
                {
                    row = row.child(self.diagnostic_control(
                        &account.id,
                        "checkin-provider-test",
                        false,
                        cx,
                    ));
                } else if linked > 1 {
                    row = row.child(text(
                        cx,
                        "Select a linked account to test the connection.",
                        "选择一个关联账户测试连接。",
                    ));
                }
            }
            children.push(row.into_any_element());
        }
        children
    }
}

impl crate::runtime::checkin::CheckinProviderRow {
    pub(super) fn address_label(&self, cx: &App) -> String {
        let origin = self
            .target
            .origin
            .as_deref()
            .unwrap_or_else(|| text(cx, "Invalid address", "无效地址"));
        if self.target.available() {
            format!("{} · {origin}", self.name)
        } else {
            format!(
                "{} · {origin} · {}",
                self.name,
                text(cx, "Review address or protocol", "请核对地址或协议")
            )
        }
    }
}

fn capability_labels(caps: ccr_checkin::protocol::ProviderCapabilities, cx: &App) -> String {
    [
        (text(cx, "Check-in", "签到"), caps.checkin),
        (text(cx, "Balance", "余额"), caps.balance),
        (text(cx, "Identity test", "身份测试"), caps.identity),
        (
            text(cx, "Manual verification", "人工验证"),
            caps.verification,
        ),
        ("CDK", caps.cdk),
    ]
    .into_iter()
    .map(|(name, state)| {
        let label = match state {
            Capability::Declared => text(cx, "declared", "已声明"),
            Capability::Verified => text(cx, "verified this session", "本次运行实测成功"),
            Capability::Failed => text(cx, "failed this session", "本次运行实测失败"),
            Capability::Unknown => text(cx, "unknown", "未知"),
            Capability::Unsupported => text(cx, "unsupported", "不支持"),
            Capability::KnownIssue => text(
                cx,
                "known issue, check-in blocked",
                "存在已知异常，已阻止签到",
            ),
        };
        format!("{name} · {label}")
    })
    .collect::<Vec<_>>()
    .join("  /  ")
}

fn cache_status(
    provider: &CheckinProviderRow,
    policy: Option<&ccr_checkin::builtin_providers::BuiltinProvider>,
    cx: &App,
) -> String {
    if !provider.target.available() {
        return text(
            cx,
            "Review address or protocol before verification",
            "请先核对地址或协议，再进行验证",
        )
        .into();
    }
    let mut states = Vec::new();
    for (name, cached, required) in [
        (
            "WAF",
            provider.waf_cached,
            policy.is_some_and(|p| p.requires_waf_bypass),
        ),
        (
            "Cloudflare",
            provider.cf_cached,
            policy.is_some_and(|p| p.requires_cf_clearance),
        ),
    ] {
        if cached || required {
            let status = if cached {
                text(
                    cx,
                    "Unexpired cache · not validated",
                    "缓存未过期，尚未校验",
                )
            } else {
                text(
                    cx,
                    "Missing or expired verification cache",
                    "验证缓存缺失或已过期",
                )
            };
            states.push(format!("{name} · {status}"));
        }
    }
    if states.is_empty() {
        return text(
            cx,
            "No catalog verification requirement",
            "目录未指定验证要求",
        )
        .into();
    }
    states.join(" · ")
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod probe_tests {
    use super::*;
    use crate::runtime::ConfigSource;
    use crate::shell::Shell;
    use ccr_app::runtime::RuntimeOwner;
    use ccr_db::database::repositories::checkin_repo;
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{TestAppContext, WindowBounds, WindowOptions, size};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn open_size(
        cx: &mut TestAppContext,
        owner: &RuntimeOwner,
        root: &std::path::Path,
        width: f32,
        height: f32,
    ) -> gpui_kit::AnyWindowHandle {
        let services = Services::new(
            owner.handle(),
            ConfigSource::Fixture {
                profiles: root.join("profiles.toml"),
                registry: root.join("registry.toml"),
                delay: Duration::ZERO,
            },
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(gpui_kit::Bounds::centered(
                        None,
                        size(px(width), px(height)),
                        cx,
                    ))),
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    cx.new(|cx| {
                        Shell::new_with_preferences(services, Ok(Default::default()), window, cx)
                    })
                },
            )
            .unwrap()
            .0
        })
    }

    #[track_caller]
    fn wait(
        cx: &mut TestAppContext,
        handle: gpui_kit::AnyWindowHandle,
        mut ready: impl FnMut(&mut Window) -> bool,
    ) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            cx.run_until_parked();
            if cx
                .update_window(handle, |_, window, cx| {
                    window.render_frame(cx);
                    ready(window)
                })
                .unwrap()
            {
                cx.run_until_parked();
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "protocol probe UI did not reach expected state"
            );
            cx.executor().advance_clock(Duration::from_millis(10));
            std::thread::yield_now();
        }
    }

    struct LoopbackGuard;
    impl LoopbackGuard {
        fn enable() -> Self {
            TEST_ALLOW_LOOPBACK.with(|flag| flag.set(true));
            Self
        }
    }
    impl Drop for LoopbackGuard {
        fn drop(&mut self) {
            TEST_ALLOW_LOOPBACK.with(|flag| flag.set(false));
        }
    }

    async fn spawn_status_server(
        status: &'static str,
        body: &'static str,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let handle = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut raw = Vec::new();
                while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
                    let Ok(byte) = stream.read_u8().await else {
                        return;
                    };
                    raw.push(byte);
                }
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });
        (url, handle)
    }

    #[gpui_kit::test]
    fn probe_prefills_empty_fields_keeps_manual_and_invalidates_on_url_change(
        cx: &mut TestAppContext,
    ) {
        let _guard = LoopbackGuard::enable();
        cx.executor().allow_parking();
        let http = tokio::runtime::Runtime::new().unwrap();
        let (url, server) = http.block_on(spawn_status_server(
            "200 OK",
            r#"{"success":true,"data":{"check_in_enabled":true,"quota_per_unit":500000}}"#,
        ));
        let owner = RuntimeOwner::new().unwrap();
        let root = tempfile::tempdir().unwrap();
        let h = open_size(cx, &owner, root.path(), 960., 700.);
        cx.update_window(h, |_, w, cx| {
            w.render_frame(cx);
            w.click("nav-checkin", cx);
        })
        .unwrap();
        wait(cx, h, |w| w.try_find("catalog-summary").is_some());
        cx.update_window(h, |_, w, cx| {
            w.click("checkin-tab-providers", cx);
            w.render_frame(cx);
            w.click("checkin-new-provider", cx);
            w.render_frame(cx);
            w.click("checkin-provider-advanced", cx);
            w.render_frame(cx);
            // 通过真实控件焦点手填 name / base_url / checkin_path
            w.input("Custom Veloera", cx);
            w.press("tab", cx);
            w.input(&url, cx);
            w.render_frame(cx);
            w.click("checkin-input-2", cx);
            w.input("/manual/checkin", cx);
            w.render_frame(cx);
            w.click("checkin-probe-protocol", cx);
        })
        .unwrap();
        wait(cx, h, |w| {
            w.try_find("checkin-probe-status")
                .is_some_and(|node| node.label().is_some_and(|label| label.contains("Veloera")))
        });
        cx.update_window(h, |_, w, cx| {
            let label = w.find("checkin-probe-status").label().unwrap().to_owned();
            assert!(label.contains("Veloera"), "{label}");
            assert!(label.contains("500000"), "{label}");
            assert!(label.contains("not verified"), "{label}");
            assert!(label.contains("Kept manual"), "{label}");
            assert!(label.contains("checkin_path"), "{label}");
            // 变更站址后旧探测结论立即失效
            w.click("checkin-input-1", cx);
            w.input("/changed", cx);
            w.render_frame(cx);
            assert!(w.try_find("checkin-probe-status").is_none());
            // 恢复原站址再探测并保存，验证真实落盘结果保留手填且预填空字段
            w.press("backspace", cx);
            for _ in 0..7 {
                w.press("backspace", cx);
            }
            w.render_frame(cx);
            w.click("checkin-probe-protocol", cx);
        })
        .unwrap();
        wait(cx, h, |w| {
            w.try_find("checkin-probe-status")
                .is_some_and(|node| node.label().is_some_and(|label| label.contains("Veloera")))
        });
        cx.update_window(h, |_, w, cx| {
            w.click("checkin-save", cx);
        })
        .unwrap();
        wait(cx, h, |w| {
            w.try_find("checkin-provider-summary-0").is_some()
        });
        let db = rusqlite::Connection::open(root.path().join("checkin.db")).unwrap();
        let row = &checkin_repo::get_all_providers(&db).unwrap()[0];
        assert_eq!(row.checkin_path, "/manual/checkin");
        assert_eq!(row.balance_path, "/api/user/self");
        assert_eq!(row.user_info_path, "/api/user/self");
        assert_eq!(row.auth_header, "Veloera-User");
        cx.update_window(h, |_, w, _| {
            w.remove_window();
        })
        .unwrap();
        server.abort();
        owner.shutdown();
    }

    #[gpui_kit::test]
    fn probe_reports_unreachable_without_touching_fields(cx: &mut TestAppContext) {
        let _guard = LoopbackGuard::enable();
        cx.executor().allow_parking();
        let owner = RuntimeOwner::new().unwrap();
        let root = tempfile::tempdir().unwrap();
        let h = open_size(cx, &owner, root.path(), 960., 700.);
        cx.update_window(h, |_, w, cx| {
            w.render_frame(cx);
            w.click("nav-checkin", cx);
        })
        .unwrap();
        wait(cx, h, |w| w.try_find("catalog-summary").is_some());
        cx.update_window(h, |_, w, cx| {
            w.click("checkin-tab-providers", cx);
            w.render_frame(cx);
            w.click("checkin-new-provider", cx);
            w.render_frame(cx);
            w.input("Bad URL", cx);
            w.press("tab", cx);
            w.input("http://example.invalid", cx);
            w.click("checkin-probe-protocol", cx);
        })
        .unwrap();
        wait(cx, h, |w| {
            w.try_find("checkin-probe-status")
                .is_some_and(|node| node.label().is_some_and(|label| label.contains("HTTPS")))
        });
        cx.update_window(h, |_, w, _| {
            let label = w.find("checkin-probe-status").label().unwrap().to_owned();
            assert!(label.contains("HTTPS"), "{label}");
            w.remove_window();
        })
        .unwrap();
        owner.shutdown();
    }
}
