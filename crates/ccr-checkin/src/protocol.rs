//! Provider declarations for the local check-in workbench.

use crate::CheckinProvider;
use crate::builtin_providers::{CatalogBinding, resolve_builtin_for_provider};

/// Retain a deployment's base path while excluding userinfo, queries and fragments.
/// Plain HTTP is restricted to local development.
pub fn normalized_address(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let (_, authority) = raw.split_once("://")?;
    if authority.starts_with('/')
        || authority.split('/').next()?.contains('@')
        || raw.contains('\\')
        || raw.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let url = reqwest::Url::parse(raw).ok()?;
    let host = url.host_str()?.trim_matches(['[', ']']);
    if url.scheme() != "https"
        && host != "localhost"
        && !host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
    {
        return None;
    }
    crate::builtin_providers::normalized_base_url(raw)
}

/// Validate the exact concatenated targets used by the request layer.
pub fn validated_origin(provider: &CheckinProvider) -> Option<String> {
    let base = normalized_address(&provider.base_url)?;
    let origin = reqwest::Url::parse(&base).ok()?.origin();
    let site = resolve_builtin_for_provider(provider);
    let validation = crate::WafCookieManager::policy_for_provider(provider)
        .and_then(|policy| policy.validation_path);
    for path in [
        Some(provider.checkin_path.as_str()),
        Some(provider.balance_path.as_str()),
        Some(provider.user_info_path.as_str()),
        validation.as_deref(),
        site.as_ref()
            .and_then(|s| s.cdk_config.as_ref())
            .and_then(|c| c.topup_path.as_deref()),
    ]
    .into_iter()
    .flatten()
    .filter(|p| !p.is_empty())
    {
        if !path.starts_with('/')
            || path.starts_with("//")
            || path.contains(['\\', '?', '#', '%'])
            || path.chars().any(|c| c.is_whitespace() || c.is_control())
            || path.split('/').any(|s| matches!(s, "." | ".."))
            || reqwest::Url::parse(&format!(
                "{}{path}",
                provider.base_url.trim_end_matches('/')
            ))
            .ok()?
            .origin()
                != origin
        {
            return None;
        }
    }
    Some(origin.ascii_serialization())
}

/// Each operation has its own independent support and observation status.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Capability {
    #[default]
    Unknown,
    Declared,
    KnownIssue,
    Unsupported,
}

impl Capability {
    pub fn available(self) -> bool {
        self == Self::Declared
    }
}

/// Capabilities are derived without contacting a provider.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct ProviderCapabilities {
    pub checkin: Capability,
    pub balance: Capability,
    pub identity: Capability,
    pub verification: Capability,
    pub cdk: Capability,
}

impl ProviderCapabilities {
    pub fn inspect(provider: &CheckinProvider) -> Self {
        use Capability::{Declared, KnownIssue, Unknown, Unsupported};
        let catalog = resolve_builtin_for_provider(provider);
        if CatalogBinding::inspect(provider).requires_review()
            || (provider.builtin_id.is_some() && catalog.is_none())
            || validated_origin(provider).is_none()
            || (provider.checkin_path.is_empty()
                && provider.balance_path.is_empty()
                && provider.user_info_path.is_empty())
        {
            return Self::default();
        }
        let builtin = catalog.as_ref();
        let path = |path: &str| {
            if path.trim().is_empty() {
                Unsupported
            } else {
                Declared
            }
        };
        Self {
            checkin: match builtin {
                Some(site) if site.checkin_bugged => KnownIssue,
                Some(site) if !site.supports_checkin => Unsupported,
                _ => path(&provider.checkin_path),
            },
            balance: path(&provider.balance_path),
            identity: path(&provider.user_info_path),
            verification: if builtin
                .is_some_and(|site| site.requires_waf_bypass || site.requires_cf_clearance)
            {
                Declared
            } else {
                Unknown
            },
            cdk: if builtin.is_some_and(|site| site.cdk_config.is_some()) {
                Declared
            } else {
                Unsupported
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtin_providers::get_builtin_provider_by_id;

    #[test]
    fn invalid_endpoint_or_unknown_template_never_enables_site_requests() {
        let mut site = CheckinProvider::new(
            "Custom".into(),
            "https://EXAMPLE.invalid:443/tenant/".into(),
        );
        assert_eq!(
            normalized_address(&site.base_url).as_deref(),
            Some("https://example.invalid/tenant")
        );
        for path in [
            "//host/self",
            ".other/self",
            "/../self",
            "/%2E%2e/self",
            "/a?token=x",
            "/a\\b",
        ] {
            site.balance_path = path.into();
            assert_eq!(
                ProviderCapabilities::inspect(&site),
                ProviderCapabilities::default()
            );
        }
        for base in [
            "http://insecure.invalid",
            "https://x@y",
            "https://host/#local",
            "https:///example.invalid",
            "https://x/\\y",
        ] {
            assert_eq!(normalized_address(base), None);
        }
        site.checkin_path.clear();
        site.balance_path.clear();
        site.user_info_path.clear();
        assert_eq!(
            ProviderCapabilities::inspect(&site),
            ProviderCapabilities::default()
        );
    }

    #[test]
    fn protocol_distinguishes_each_operation_and_never_promises_a_success() {
        let catalog = |id| {
            get_builtin_provider_by_id(id)
                .unwrap()
                .to_checkin_provider()
        };
        let inspect = |id| ProviderCapabilities::inspect(&catalog(id));
        let standard = inspect("builtin-hotaru");
        assert_eq!(standard.identity, Capability::Declared);
        assert_eq!(standard.checkin, Capability::Declared);
        assert_eq!(standard.cdk, Capability::Unsupported);
        let read_only = inspect("builtin-coderouter");
        assert_eq!(read_only.balance, Capability::Declared);
        assert_eq!(read_only.checkin, Capability::Unsupported);
        assert_eq!(
            inspect("builtin-agentrouter").checkin,
            Capability::KnownIssue
        );
        assert_eq!(
            inspect("builtin-anyrouter").verification,
            Capability::Declared
        );
        assert_eq!(inspect("builtin-x666").cdk, Capability::Declared);
        let mut moved = catalog("builtin-x666");
        moved.base_url = "https://unrelated.invalid".into();
        let moved = ProviderCapabilities::inspect(&moved);
        assert_eq!(moved.cdk, Capability::Unknown);
        assert!(!moved.checkin.available());
    }
}
