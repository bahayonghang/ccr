//! Provider declarations for the local check-in workbench.

use crate::CheckinProvider;
use crate::builtin_providers::{CatalogBinding, resolve_builtin_for_provider};

/// Retain a deployment's base path while excluding userinfo, queries and fragments.
/// Plain HTTP is restricted to local development.
pub fn normalized_address(raw: &str) -> Option<String> {
    request_address(raw.trim())
}

fn request_address(raw: &str) -> Option<String> {
    // 请求层在原值后拼接端点。不能先 trim，否则尾部空格会变成部署路径中的 %20。
    let (_, authority) = raw.split_once("://")?;
    if authority.starts_with('/')
        || crate::access::contains_token(raw)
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

/// Compare the request settings used when reusing local credentials.
/// Validate untrusted declarations separately with `validated_origin`.
pub(crate) fn same_request_config(left: &CheckinProvider, right: &CheckinProvider) -> bool {
    request_address(&left.base_url) == request_address(&right.base_url)
        && left.checkin_path == right.checkin_path
        && left.balance_path == right.balance_path
        && left.user_info_path == right.user_info_path
        && left.auth_header == right.auth_header
        && left.auth_prefix == right.auth_prefix
}

/// Validate the exact concatenated targets used by the request layer.
pub fn validated_origin(provider: &CheckinProvider) -> Option<String> {
    if crate::access::provider_contains_token(provider) {
        return None;
    }
    reqwest::header::HeaderName::from_bytes(provider.auth_header.as_bytes()).ok()?;
    if !provider.auth_prefix.is_empty() {
        reqwest::header::HeaderName::from_bytes(provider.auth_prefix.as_bytes()).ok()?;
    }
    let base = request_address(&provider.base_url)?;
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
        {
            return None;
        }
        // 单独规范化基址可能丢掉点路径前的空路径段。按请求层的方法先拼接，再比较完整目标。
        let actual = reqwest::Url::parse(&provider.endpoint_url(path)).ok()?;
        let expected = reqwest::Url::parse(&format!("{base}{path}")).ok()?;
        if actual.origin() != origin || actual != expected {
            return None;
        }
    }
    Some(origin.ascii_serialization())
}

/// Templates use the existing optional operation paths for compatibility with older databases.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderTemplate {
    NewApi,
    BalanceOnly,
    Unknown,
}

impl ProviderTemplate {
    /// Explicit template selection resets only omitted paths, never credentials.
    pub fn apply(self, request: &mut crate::UpdateProviderRequest) {
        let defaults = CheckinProvider::new(String::new(), String::new());
        match self {
            Self::NewApi => {
                request.checkin_path.get_or_insert(defaults.checkin_path);
            }
            Self::BalanceOnly => request.checkin_path = Some(String::new()),
            Self::Unknown => {
                request.checkin_path = Some(String::new());
                request.balance_path = Some(String::new());
                request.user_info_path = Some(String::new());
                return;
            }
        }
        request.balance_path.get_or_insert(defaults.balance_path);
        request
            .user_info_path
            .get_or_insert(defaults.user_info_path);
    }
}

/// Each operation has its own independent support and observation status.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Capability {
    #[default]
    Unknown,
    Declared,
    Verified,
    Failed,
    KnownIssue,
    Unsupported,
}

impl Capability {
    pub fn available(self) -> bool {
        matches!(self, Self::Declared | Self::Verified | Self::Failed)
    }
}

/// Actions that can be observed independently for a specific deployment.
#[derive(Clone, Copy)]
pub enum ProviderAction {
    Checkin,
    Balance,
    Identity,
    Verification,
    Cdk,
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
    /// Record only the operation actually attempted. A failed attempt remains retryable.
    pub fn observe(&mut self, action: ProviderAction, success: bool) {
        let slot = match action {
            ProviderAction::Checkin => &mut self.checkin,
            ProviderAction::Balance => &mut self.balance,
            ProviderAction::Identity => &mut self.identity,
            ProviderAction::Verification => &mut self.verification,
            ProviderAction::Cdk => &mut self.cdk,
        };
        if slot.available()
            || (matches!(action, ProviderAction::Verification) && *slot == Capability::Unknown)
        {
            *slot = if success {
                Capability::Verified
            } else {
                Capability::Failed
            };
        }
    }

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

    fn catalog(id: &str) -> CheckinProvider {
        let Some(entry) = get_builtin_provider_by_id(id) else {
            panic!("missing catalog fixture {id}");
        };
        entry.to_checkin_provider()
    }

    #[test]
    fn every_request_must_reach_the_full_normalized_endpoint() {
        for suffix in ["//.", "//%2e"] {
            for action in [
                ProviderAction::Identity,
                ProviderAction::Checkin,
                ProviderAction::Balance,
                ProviderAction::Verification,
                ProviderAction::Cdk,
            ] {
                let mut site = match action {
                    ProviderAction::Verification => catalog("builtin-anyrouter"),
                    ProviderAction::Cdk => catalog("builtin-b4u"),
                    _ => {
                        CheckinProvider::new("Custom".into(), "https://site.invalid/tenant".into())
                    }
                };
                site.checkin_path.clear();
                site.balance_path.clear();
                site.user_info_path.clear();
                match action {
                    ProviderAction::Identity => site.user_info_path = "/api/identity".into(),
                    ProviderAction::Checkin => site.checkin_path = "/api/checkin".into(),
                    ProviderAction::Balance => site.balance_path = "/api/balance".into(),
                    _ => {}
                }
                let Some(base) = request_address(&site.base_url) else {
                    panic!("invalid fixture address");
                };
                site.base_url = format!("{base}///");
                assert!(validated_origin(&site).is_some());
                site.base_url = format!("{base}{suffix}");
                assert_eq!(request_address(&site.base_url), Some(base));
                assert!(validated_origin(&site).is_none());
            }
        }
    }

    #[test]
    fn trim_form_input_before_saving_but_never_trim_a_stored_request_path() {
        let mut site = CheckinProvider::new("Custom".into(), "https://site.invalid/tenant ".into());
        let raw = site.clone();
        let Some(address) = normalized_address(&raw.base_url) else {
            panic!("form address should normalize");
        };
        site.base_url = address;
        assert_eq!(site.base_url, "https://site.invalid/tenant");
        assert!(validated_origin(&site).is_some());
        assert!(validated_origin(&raw).is_none());
        assert!(!same_request_config(&site, &raw));
    }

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
