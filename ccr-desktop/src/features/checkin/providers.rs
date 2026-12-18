//! Configured providers and the bundled catalog share the read-only local projection.
use super::*;
use crate::runtime::checkin::Operation;
use ccr_checkin::managers::checkin::builtin_providers::get_builtin_provider_by_id;
use operations::EditorKind;

use crate::runtime::checkin::CheckinProviderRow;
use crate::shell::badge;
use crate::theme::Tone;
use ccr_checkin::protocol::{Capability, ProviderTemplate};
use gpui_kit::component::{ActiveTheme, Icon, IconName};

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
                text(cx, "accounts", "个关联账户"),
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
            let count = format!("{linked} {}", text(cx, "accounts", "个关联账户"));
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
            let mut badges = div().flex().flex_wrap().items_center().gap(px(4.)).child(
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
            );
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
            let mut row = surface::surface_card(cx)
                .flex()
                .flex_col()
                .gap(px(10.))
                .p(px(16.))
                .flex_shrink_0()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .min_w_0()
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
