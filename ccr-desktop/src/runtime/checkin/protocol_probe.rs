//! Desktop runtime wrapper for read-only custom provider protocol probing.
//!
//! 仅转调领域层无凭据 GET 探测，并提供不覆盖用户手填内容的纯合并逻辑。

use ccr_checkin::protocol::ProviderTemplate;
pub use ccr_checkin::protocol_probe::{
    DetectedPanel, ProbeConfidence, ProbeFailure, ProbeSource, ProtocolProbeOptions,
    ProtocolProbeReport, probe_site_protocol_with_options, validate_probe_url,
};

/// Current editable path/header values in the custom provider dialog.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProviderDraftFields {
    pub checkin_path: String,
    pub balance_path: String,
    pub user_info_path: String,
    pub auth_header: String,
}

/// Non-destructive prefill plan produced from a completed protocol probe.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrefillOutcome {
    pub checkin_path: Option<String>,
    pub balance_path: Option<String>,
    pub user_info_path: Option<String>,
    pub auth_header: Option<String>,
    pub suggested_template: Option<ProviderTemplate>,
    pub filled: Vec<&'static str>,
    pub kept: Vec<&'static str>,
}

/// Probe a site's public status/settings endpoints without credentials or redirects.
pub async fn probe_provider_url(base_url: &str, allow_loopback_http: bool) -> ProtocolProbeReport {
    let options = ProtocolProbeOptions {
        allow_loopback_http,
        ..ProtocolProbeOptions::default()
    };
    probe_site_protocol_with_options(base_url, &options).await
}

/// Run [`probe_provider_url`] on a dedicated current-thread Tokio runtime for GPUI executors.
pub fn probe_provider_url_blocking(
    base_url: &str,
    allow_loopback_http: bool,
) -> ProtocolProbeReport {
    let options = ProtocolProbeOptions {
        allow_loopback_http,
        ..ProtocolProbeOptions::default()
    };
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return ProtocolProbeReport {
            target_origin: String::new(),
            panel: DetectedPanel::Unknown,
            dialect: None,
            login_path: None,
            status_path: None,
            checkin_path: None,
            checkin_status_path: None,
            balance_path: None,
            user_info_path: None,
            auth_header: None,
            supports_checkin: None,
            quota_per_unit: None,
            confidence: ProbeConfidence::None,
            source: ProbeSource::AutoProbed,
            failure: Some(ProbeFailure::Unreachable),
            reason: Some("无法初始化探测运行时".into()),
        };
    };
    rt.block_on(probe_site_protocol_with_options(base_url, &options))
}

/// Compute field updates that only fill empty inputs and never overwrite user values.
pub fn apply_probe_non_destructive(
    current: &ProviderDraftFields,
    report: &ProtocolProbeReport,
) -> PrefillOutcome {
    let mut outcome = PrefillOutcome::default();
    if report.failure.is_some()
        || matches!(
            report.panel,
            DetectedPanel::Unknown | DetectedPanel::Challenge
        )
    {
        return outcome;
    }

    let mut apply = |slot: &mut Option<String>,
                     existing: &str,
                     candidate: Option<&str>,
                     label: &'static str| {
        let Some(value) = candidate.map(str::trim).filter(|v| !v.is_empty()) else {
            return;
        };
        if existing.trim().is_empty() {
            *slot = Some(value.to_owned());
            outcome.filled.push(label);
        } else {
            outcome.kept.push(label);
        }
    };

    apply(
        &mut outcome.checkin_path,
        &current.checkin_path,
        report.checkin_path.as_deref(),
        "checkin_path",
    );
    apply(
        &mut outcome.balance_path,
        &current.balance_path,
        report.balance_path.as_deref(),
        "balance_path",
    );
    apply(
        &mut outcome.user_info_path,
        &current.user_info_path,
        report.user_info_path.as_deref(),
        "user_info_path",
    );
    apply(
        &mut outcome.auth_header,
        &current.auth_header,
        report.auth_header.as_deref(),
        "auth_header",
    );

    outcome.suggested_template = if report.supports_checkin == Some(false)
        || (report.panel == DetectedPanel::Sub2Api && report.supports_checkin != Some(true))
    {
        Some(ProviderTemplate::BalanceOnly)
    } else if report.checkin_path.is_some() && report.panel != DetectedPanel::Sub2Api {
        Some(ProviderTemplate::NewApi)
    } else {
        None
    };

    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    fn veloera_report() -> ProtocolProbeReport {
        ProtocolProbeReport {
            target_origin: "https://veloera.invalid".into(),
            panel: DetectedPanel::Veloera,
            dialect: Some("veloera".into()),
            login_path: Some("/login".into()),
            status_path: Some("/api/status".into()),
            checkin_path: Some("/api/user/check_in".into()),
            checkin_status_path: Some("/api/user/check_in_status".into()),
            balance_path: Some("/api/user/self".into()),
            user_info_path: Some("/api/user/self".into()),
            auth_header: Some("Veloera-User".into()),
            supports_checkin: Some(true),
            quota_per_unit: Some(500_000.0),
            confidence: ProbeConfidence::High,
            source: ProbeSource::AutoProbed,
            failure: None,
            reason: Some("识别为 Veloera 协议方言".into()),
        }
    }

    #[test]
    fn fills_only_empty_fields_and_preserves_manual_entries() {
        let current = ProviderDraftFields {
            checkin_path: "/custom/checkin".into(),
            balance_path: "   ".into(),
            user_info_path: String::new(),
            auth_header: "X-My-User".into(),
        };
        let outcome = apply_probe_non_destructive(&current, &veloera_report());
        assert_eq!(outcome.checkin_path, None);
        assert_eq!(outcome.balance_path.as_deref(), Some("/api/user/self"));
        assert_eq!(outcome.user_info_path.as_deref(), Some("/api/user/self"));
        assert_eq!(outcome.auth_header, None);
        assert_eq!(outcome.filled, vec!["balance_path", "user_info_path"]);
        assert_eq!(outcome.kept, vec!["checkin_path", "auth_header"]);
        assert_eq!(outcome.suggested_template, Some(ProviderTemplate::NewApi));
    }

    #[test]
    fn failed_or_unknown_probe_never_prefills_any_field() {
        let mut failed = veloera_report();
        failed.failure = Some(ProbeFailure::ChallengeDetected);
        failed.panel = DetectedPanel::Challenge;
        let outcome = apply_probe_non_destructive(&ProviderDraftFields::default(), &failed);
        assert_eq!(outcome, PrefillOutcome::default());
    }

    #[test]
    fn sub2api_suggests_balance_only_and_leaves_checkin_path_empty() {
        let report = ProtocolProbeReport {
            target_origin: "https://sub2.invalid".into(),
            panel: DetectedPanel::Sub2Api,
            dialect: Some("sub2api".into()),
            login_path: Some("/login".into()),
            status_path: Some("/api/v1/settings/public".into()),
            checkin_path: None,
            checkin_status_path: None,
            balance_path: Some("/api/v1/auth/me".into()),
            user_info_path: Some("/api/v1/auth/me".into()),
            auth_header: None,
            supports_checkin: Some(false),
            quota_per_unit: None,
            confidence: ProbeConfidence::High,
            source: ProbeSource::AutoProbed,
            failure: None,
            reason: None,
        };
        let outcome = apply_probe_non_destructive(&ProviderDraftFields::default(), &report);
        assert_eq!(outcome.checkin_path, None);
        assert_eq!(outcome.balance_path.as_deref(), Some("/api/v1/auth/me"));
        assert_eq!(
            outcome.suggested_template,
            Some(ProviderTemplate::BalanceOnly)
        );
    }

    #[test]
    fn sub2api_with_checkin_enabled_preserves_checkin_path_and_avoids_balance_only() {
        let report = ProtocolProbeReport {
            target_origin: "https://sub2-checkin.invalid".into(),
            panel: DetectedPanel::Sub2Api,
            dialect: Some("sub2api".into()),
            login_path: Some("/login".into()),
            status_path: Some("/api/v1/settings/public".into()),
            checkin_path: Some("/api/v1/redeem/checkin".into()),
            checkin_status_path: Some("/api/v1/redeem/checkin/status".into()),
            balance_path: Some("/api/v1/auth/me".into()),
            user_info_path: Some("/api/v1/auth/me".into()),
            auth_header: None,
            supports_checkin: Some(true),
            quota_per_unit: None,
            confidence: ProbeConfidence::High,
            source: ProbeSource::AutoProbed,
            failure: None,
            reason: None,
        };
        let outcome = apply_probe_non_destructive(&ProviderDraftFields::default(), &report);
        assert_eq!(
            outcome.checkin_path.as_deref(),
            Some("/api/v1/redeem/checkin")
        );
        assert_ne!(
            outcome.suggested_template,
            Some(ProviderTemplate::BalanceOnly)
        );
    }
}
