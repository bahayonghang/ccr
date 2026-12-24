//! Index feedback uses only typed scan outcomes, never raw provider diagnostics.
use super::{InsightsSnapshot, InsightsView, providers::agent_name};
use crate::{
    locales::{service_error, text},
    runtime::insights::{RefreshStatus, index::Snapshot},
    shell::badge,
    theme::{self, Tone},
};
use ccr_app::{runtime::EnvironmentId, sessions::refresh::RefreshIssue};
use ccr_usage::ReportTimezone;
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::ActiveTheme;
use gpui_kit::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled, div,
};

pub(super) fn tag(view: &InsightsView, state: &Snapshot, cx: &App) -> Option<AnyElement> {
    let (label, tone) = match &state.status {
        RefreshStatus::Running(_) => (text(cx, "Indexing…", "正在索引…"), Tone::Info),
        RefreshStatus::Failed(..) => (text(cx, "Index failed", "索引失败"), Tone::Danger),
        RefreshStatus::Interrupted(_) => (text(cx, "Index interrupted", "索引中断"), Tone::Danger),
        RefreshStatus::Finished(..) if state.remote_failed() => {
            (text(cx, "Index failed", "索引失败"), Tone::Danger)
        }
        RefreshStatus::Finished(_, r) if r.total.errors > 0 => {
            (text(cx, "Partial failure", "部分来源失败"), Tone::Warning)
        }
        _ if matches!(
            view.snapshot.as_deref(),
            Some(InsightsSnapshot::Sessions {
                archive_present: false,
                ..
            })
        ) =>
        {
            (text(cx, "Not indexed", "未索引"), Tone::Neutral)
        }
        RefreshStatus::Finished(_, r)
            if r.total.upserted == 0 && r.missing == 0 && r.titles_updated == 0 =>
        {
            (text(cx, "No changes", "索引无变化"), Tone::Success)
        }
        RefreshStatus::Finished(..) => (text(cx, "Index updated", "索引已更新"), Tone::Success),
        RefreshStatus::Idle => return None,
    };
    Some(
        badge::tag("session-status", label, tone, cx)
            .role(Role::Status)
            .test_support()
            .into_any_element(),
    )
}

/// 本机显示归档已保存的完整索引时间，与概览同一来源、同用报告时区；
/// SSH 快照只有进程内的捕获时间，仍写 UTC。
fn last_complete(view: &InsightsView, state: &Snapshot) -> Option<String> {
    let saved = match view.snapshot.as_deref() {
        Some(InsightsSnapshot::Sessions { index, .. }) => index.and_then(|i| i.completed_at()),
        _ => None,
    };
    // 索引刚提交、列表还没重读时，进程内的时间更新。
    let at = saved.max(state.last_success)?;
    let clock = view.requests.report_clock();
    let local = matches!(view.requests.environment(), EnvironmentId::Local(_));
    Some(if local && clock.timezone == ReportTimezone::Local {
        clock.local_time(at).format("%Y-%m-%d %H:%M:%S").to_string()
    } else {
        at.format("%Y-%m-%d %H:%M:%S UTC").to_string()
    })
}

pub(super) fn info(view: &InsightsView, state: &Snapshot, cx: &App) -> AnyElement {
    let when = last_complete(view, state).unwrap_or_else(|| text(cx, "unknown", "未知").into());
    let mut parts = vec![format!(
        "{}{when}",
        text(cx, "Last complete index: ", "上次完整索引：")
    )];
    match &state.status {
        RefreshStatus::Finished(_, report) => {
            for provider in &report.providers {
                if provider.issues.is_empty() {
                    continue;
                }
                let reasons = provider
                    .issues
                    .iter()
                    .map(|issue| match issue {
                        RefreshIssue::Discovery => text(cx, "discovery", "来源发现"),
                        RefreshIssue::Fingerprint => text(cx, "fingerprint", "指纹读取"),
                        RefreshIssue::Parse => text(cx, "parse", "记录解析"),
                    })
                    .collect::<Vec<_>>()
                    .join(" / ");
                parts.push(format!("{}: {reasons}", agent_name(provider.agent)));
            }
        }
        RefreshStatus::Failed(_, error) => parts.push(service_error(cx, error.message()).into()),
        RefreshStatus::Interrupted(_) => parts.push(
            text(
                cx,
                "No result. Refresh the index to retry.",
                "未收到结果，请刷新索引重试。",
            )
            .into(),
        ),
        _ => {}
    }
    let label = parts.join(" · ");
    div()
        .id("session-index-info")
        .test_support()
        .role(Role::Status)
        .aria_label(label.clone())
        .text_size(theme::text_size(theme::META_SIZE))
        .text_color(cx.theme().muted_foreground)
        .child(label)
        .into_any_element()
}
