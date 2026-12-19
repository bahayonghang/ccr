//! Smart parser for pasted check-in credentials and WAF verification cookies.
//!
//! Accepts JSON objects, `Cookie:` / `document.cookie` strings, and optional
//! `New-Api-User:` header lines while rejecting control characters and
//! conflicting duplicate keys. Error values never echo secret input.

use serde::de::{self, Deserialize, Deserializer, MapAccess, Visitor};
use std::collections::{BTreeMap, HashMap};
use std::fmt;

const DUP_KEY_MARKER: &str = "__ccr_duplicate_key__";

/// Normalized credential payload parsed from user-supplied text.
#[derive(Clone, PartialEq, Eq)]
pub struct ParsedCredentials {
    pub cookies: BTreeMap<String, String>,
    pub api_user: Option<String>,
}

impl fmt::Debug for ParsedCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let keys: Vec<&str> = self.cookies.keys().map(String::as_str).collect();
        f.debug_struct("ParsedCredentials")
            .field("cookie_keys", &keys)
            .field("has_api_user", &self.api_user.is_some())
            .finish()
    }
}

/// Safe parse error that never exposes the raw credential input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialParseError {
    Empty,
    InvalidFormat,
    DuplicateCookieKey,
    InvalidApiUser,
}

impl fmt::Display for CredentialParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("credential input is empty"),
            Self::InvalidFormat => f.write_str("credential input format is invalid"),
            Self::DuplicateCookieKey => {
                f.write_str("credential input contains duplicate cookie keys")
            }
            Self::InvalidApiUser => f.write_str("credential input contains an invalid api_user"),
        }
    }
}

impl std::error::Error for CredentialParseError {}

#[derive(Debug, PartialEq, Eq)]
enum JsonNode {
    Object(BTreeMap<String, JsonNode>),
    String(String),
    Uint(u64),
    Other(String),
}

impl<'de> Deserialize<'de> for JsonNode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct NodeVisitor;

        impl<'de> Visitor<'de> for NodeVisitor {
            type Value = JsonNode;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON object, string, or unsigned integer")
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
                Ok(JsonNode::String(value.to_owned()))
            }

            fn visit_string<E: de::Error>(self, value: String) -> Result<Self::Value, E> {
                Ok(JsonNode::String(value))
            }

            fn visit_u64<E: de::Error>(self, value: u64) -> Result<Self::Value, E> {
                Ok(JsonNode::Uint(value))
            }

            fn visit_bool<E: de::Error>(self, value: bool) -> Result<Self::Value, E> {
                Ok(JsonNode::Other(value.to_string()))
            }

            fn visit_i64<E: de::Error>(self, value: i64) -> Result<Self::Value, E> {
                Ok(JsonNode::Other(value.to_string()))
            }

            fn visit_f64<E: de::Error>(self, value: f64) -> Result<Self::Value, E> {
                Ok(JsonNode::Other(value.to_string()))
            }

            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(JsonNode::Other("null".to_owned()))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Self::Value, A::Error> {
                let mut map = BTreeMap::new();
                while let Some((key, value)) = access.next_entry::<String, JsonNode>()? {
                    if let Some(previous) = map.get(&key) {
                        if previous != &value {
                            return Err(de::Error::custom(DUP_KEY_MARKER));
                        }
                        continue;
                    }
                    map.insert(key, value);
                }
                Ok(JsonNode::Object(map))
            }
        }

        deserializer.deserialize_any(NodeVisitor)
    }
}

fn is_valid_cookie_name(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|b| {
            b.is_ascii_graphic()
                && !matches!(
                    b,
                    b';' | b'='
                        | b','
                        | b':'
                        | b'"'
                        | b'\\'
                        | b'<'
                        | b'>'
                        | b'('
                        | b')'
                        | b'@'
                        | b'/'
                        | b'['
                        | b']'
                        | b'?'
                        | b'{'
                        | b'}'
                )
        })
}

fn is_valid_cookie_value(value: &str) -> bool {
    !value.is_empty() && !value.chars().any(|c| c.is_control() || c == ';')
}

fn insert_cookie(
    cookies: &mut BTreeMap<String, String>,
    key: &str,
    value: &str,
) -> Result<(), CredentialParseError> {
    if !is_valid_cookie_name(key) || !is_valid_cookie_value(value) {
        return Err(CredentialParseError::InvalidFormat);
    }
    if let Some(previous) = cookies.get(key) {
        if previous != value {
            return Err(CredentialParseError::DuplicateCookieKey);
        }
        return Ok(());
    }
    cookies.insert(key.to_owned(), value.to_owned());
    Ok(())
}

fn set_api_user(slot: &mut Option<String>, raw: &str) -> Result<(), CredentialParseError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(CredentialParseError::InvalidApiUser);
    }
    if let Some(previous) = slot.as_deref() {
        if previous != trimmed {
            return Err(CredentialParseError::InvalidApiUser);
        }
        return Ok(());
    }
    *slot = Some(trimmed.to_owned());
    Ok(())
}

fn is_api_user_json_key(key: &str) -> bool {
    matches!(
        key,
        "api_user" | "apiUser" | "new_api_user" | "new-api-user"
    )
}

fn is_api_user_header(name: &str) -> bool {
    name.eq_ignore_ascii_case("new-api-user")
        || name.eq_ignore_ascii_case("rix-api-user")
        || name.eq_ignore_ascii_case("veloera-user")
        || name.eq_ignore_ascii_case("api-user")
        || name.eq_ignore_ascii_case("api_user")
}

fn is_header_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn parse_cookie_pairs(
    input: &str,
    cookies: &mut BTreeMap<String, String>,
) -> Result<(), CredentialParseError> {
    let mut saw_pair = false;
    for part in input.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let Some((key, value)) = part.split_once('=') else {
            return Err(CredentialParseError::InvalidFormat);
        };
        insert_cookie(cookies, key.trim(), value.trim())?;
        saw_pair = true;
    }
    if !saw_pair {
        return Err(CredentialParseError::InvalidFormat);
    }
    Ok(())
}

fn parse_json_node_api_user(
    slot: &mut Option<String>,
    node: &JsonNode,
) -> Result<(), CredentialParseError> {
    match node {
        JsonNode::String(s) => set_api_user(slot, s),
        JsonNode::Uint(n) => set_api_user(slot, &n.to_string()),
        JsonNode::Object(_) | JsonNode::Other(_) => Err(CredentialParseError::InvalidApiUser),
    }
}

fn parse_json_input(raw: &str) -> Result<ParsedCredentials, CredentialParseError> {
    let node: JsonNode = serde_json::from_str(raw).map_err(|err| {
        if err.to_string().contains(DUP_KEY_MARKER) {
            CredentialParseError::DuplicateCookieKey
        } else {
            CredentialParseError::InvalidFormat
        }
    })?;
    let JsonNode::Object(map) = node else {
        return Err(CredentialParseError::InvalidFormat);
    };
    let mut cookies = BTreeMap::new();
    let mut api_user = None;

    if let Some(inner) = map.get("cookies") {
        // 包装格式：{"cookies": {...} | "k=v; ...", "api_user": "..."}
        match inner {
            JsonNode::Object(entries) => {
                for (k, v) in entries {
                    let JsonNode::String(val) = v else {
                        return Err(CredentialParseError::InvalidFormat);
                    };
                    insert_cookie(&mut cookies, k, val)?;
                }
            }
            JsonNode::String(s) => parse_cookie_pairs(s, &mut cookies)?,
            JsonNode::Uint(_) | JsonNode::Other(_) => {
                return Err(CredentialParseError::InvalidFormat);
            }
        }
        for (k, v) in &map {
            if k == "cookies" {
                continue;
            }
            if is_api_user_json_key(k) {
                parse_json_node_api_user(&mut api_user, v)?;
            } else {
                return Err(CredentialParseError::InvalidFormat);
            }
        }
    } else {
        // 扁平格式：{"session": "...", "api_user": "..."}
        for (k, v) in &map {
            if is_api_user_json_key(k) {
                parse_json_node_api_user(&mut api_user, v)?;
                continue;
            }
            let JsonNode::String(val) = v else {
                return Err(CredentialParseError::InvalidFormat);
            };
            insert_cookie(&mut cookies, k, val)?;
        }
    }

    if cookies.is_empty() {
        return Err(CredentialParseError::InvalidFormat);
    }
    Ok(ParsedCredentials { cookies, api_user })
}

fn parse_header_or_cookie_lines(raw: &str) -> Result<ParsedCredentials, CredentialParseError> {
    let mut cookies = BTreeMap::new();
    let mut api_user = None;

    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        // 优先识别 `Header-Name: value` 行（如 `Cookie:` 与 `New-Api-User:`）。
        if let Some((header, rest)) = line.split_once(':') {
            let header_trimmed = header.trim();
            if is_header_name(header_trimmed) && !header_trimmed.contains('=') {
                if header_trimmed.eq_ignore_ascii_case("cookie") {
                    parse_cookie_pairs(rest.trim(), &mut cookies)?;
                } else if is_api_user_header(header_trimmed) {
                    set_api_user(&mut api_user, rest)?;
                }
                continue;
            }
        }
        if line.contains('=') {
            parse_cookie_pairs(line, &mut cookies)?;
        } else {
            return Err(CredentialParseError::InvalidFormat);
        }
    }

    if cookies.is_empty() {
        return Err(CredentialParseError::InvalidFormat);
    }
    Ok(ParsedCredentials { cookies, api_user })
}

/// Return `true` when `raw` looks like JSON, multi-line headers, a `Cookie:`
/// header, or a `key=value` cookie pair rather than a bare (possibly
/// base64-padded) session value such as `MTcyNjAw==`.
pub fn looks_like_structured_credentials(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.starts_with('{')
        || trimmed.contains('\n')
        || trimmed.contains('\r')
        || trimmed.contains(';')
        || trimmed
            .get(..7)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("cookie:"))
    {
        return true;
    }
    if let Some((key, val)) = trimmed.split_once('=') {
        let val = val.trim();
        return is_valid_cookie_name(key.trim())
            && !val.is_empty()
            && !val.chars().all(|c| c == '=');
    }
    false
}

/// Parse pasted check-in credentials from JSON, `Cookie:` / `document.cookie`,
/// multi-line HTTP headers (with optional `New-Api-User:`), or an optional bare
/// session value when `allow_bare_session` is true.
pub fn parse_credentials_input(
    raw: &str,
    allow_bare_session: bool,
) -> Result<ParsedCredentials, CredentialParseError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CredentialParseError::Empty);
    }
    if trimmed.starts_with('{') {
        return parse_json_input(trimmed);
    }
    if looks_like_structured_credentials(trimmed) {
        return parse_header_or_cookie_lines(trimmed);
    }
    if allow_bare_session {
        if !is_valid_cookie_value(trimmed) {
            return Err(CredentialParseError::InvalidFormat);
        }
        let mut cookies = BTreeMap::new();
        cookies.insert("session".to_owned(), trimmed.to_owned());
        return Ok(ParsedCredentials {
            cookies,
            api_user: None,
        });
    }
    Err(CredentialParseError::InvalidFormat)
}

/// Credential family inferred from pasted user input without echoing secrets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectedCredentialKind {
    /// New API v1 personal access token (`nap_...` or `Authorization: Bearer nap_...`).
    PersonalToken,
    /// Cookie payload carrying a non-empty `new_api_refresh` session cookie.
    RefreshCookie,
    /// Standard cookie payload or bare session value.
    LegacyCookie,
}

/// Detect which credential flow matches `raw`, or `None` when empty/invalid.
pub fn detect_credential_kind(raw: &str) -> Option<DetectedCredentialKind> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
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
        .map(|_| candidate[7..].trim())
        .unwrap_or(candidate);
    if bearer.starts_with("nap_")
        && !bearer.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Some(DetectedCredentialKind::PersonalToken);
    }
    // 拦截 `key=` 这类空值赋值，避免被 allow_bare_session 当作裸 session。
    if !trimmed.starts_with('{')
        && !trimmed.contains('\n')
        && !trimmed.contains('\r')
        && !trimmed.contains(';')
        && let Some((key, value)) = trimmed.split_once('=')
        && is_valid_cookie_name(key.trim())
        && value.trim().is_empty()
    {
        return None;
    }
    let parsed = parse_credentials_input(trimmed, true).ok()?;
    if parsed
        .cookies
        .get("new_api_refresh")
        .is_some_and(|value| !value.is_empty())
    {
        Some(DetectedCredentialKind::RefreshCookie)
    } else {
        Some(DetectedCredentialKind::LegacyCookie)
    }
}

/// Parse pasted WAF verification cookies from JSON or a `Cookie:` string.
/// Bare session tokens and `api_user` wrapper fields are rejected.
pub fn parse_waf_cookies_input(raw: &str) -> Result<HashMap<String, String>, CredentialParseError> {
    let parsed = parse_credentials_input(raw, false)?;
    if parsed.api_user.is_some() {
        return Err(CredentialParseError::InvalidFormat);
    }
    Ok(parsed.cookies.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_flat_json_and_api_user() {
        let parsed = parse_credentials_input(
            r#"{"session":"abc123","cf_clearance":"xyz","api_user":"42"}"#,
            false,
        )
        .unwrap();
        assert_eq!(
            parsed.cookies.get("session").map(String::as_str),
            Some("abc123")
        );
        assert_eq!(
            parsed.cookies.get("cf_clearance").map(String::as_str),
            Some("xyz")
        );
        assert!(!parsed.cookies.contains_key("api_user"));
        assert_eq!(parsed.api_user.as_deref(), Some("42"));
    }

    #[test]
    fn parses_wrapped_json_cookie_string_and_numeric_user() {
        let parsed = parse_credentials_input(
            r#"{"cookies":"session=tok==; acw_tc=123;","api_user":99}"#,
            false,
        )
        .unwrap();
        assert_eq!(
            parsed.cookies.get("session").map(String::as_str),
            Some("tok==")
        );
        assert_eq!(
            parsed.cookies.get("acw_tc").map(String::as_str),
            Some("123")
        );
        assert_eq!(parsed.api_user.as_deref(), Some("99"));
    }

    #[test]
    fn parses_cookie_header_and_multiline_headers() {
        let raw =
            "Host: example.invalid\r\nNew-Api-User: 77\r\nCookie: session=s1; cf_clearance=c2\r\n";
        let parsed = parse_credentials_input(raw, false).unwrap();
        assert_eq!(
            parsed.cookies.get("session").map(String::as_str),
            Some("s1")
        );
        assert_eq!(
            parsed.cookies.get("cf_clearance").map(String::as_str),
            Some("c2")
        );
        assert_eq!(parsed.api_user.as_deref(), Some("77"));
    }

    #[test]
    fn rejects_empty_control_chars_and_conflicting_duplicates() {
        assert_eq!(
            parse_credentials_input("   ", true),
            Err(CredentialParseError::Empty)
        );
        assert_eq!(
            parse_credentials_input("session=a; session=b", false),
            Err(CredentialParseError::DuplicateCookieKey)
        );
        assert_eq!(
            parse_credentials_input(r#"{"session":"a","session":"b"}"#, false),
            Err(CredentialParseError::DuplicateCookieKey)
        );
        assert_eq!(
            parse_credentials_input("session=a\x07b", false),
            Err(CredentialParseError::InvalidFormat)
        );
        assert_eq!(
            parse_credentials_input("session=a\nNew-Api-User: bad user", false),
            Err(CredentialParseError::InvalidApiUser)
        );
        assert_eq!(
            parse_credentials_input(r#"{"session":"a","api_user":"1","apiUser":"2"}"#, false),
            Err(CredentialParseError::InvalidApiUser)
        );
    }

    #[test]
    fn allows_identical_duplicate_keys() {
        let parsed = parse_credentials_input("session=same; session=same", false).unwrap();
        assert_eq!(
            parsed.cookies.get("session").map(String::as_str),
            Some("same")
        );
    }

    #[test]
    fn bare_session_requires_opt_in() {
        assert_eq!(
            parse_credentials_input("bare-token", false),
            Err(CredentialParseError::InvalidFormat)
        );
        let parsed = parse_credentials_input("bare-token", true).unwrap();
        assert_eq!(
            parsed.cookies.get("session").map(String::as_str),
            Some("bare-token")
        );
    }

    #[test]
    fn waf_parser_accepts_cookie_string_and_rejects_api_user() {
        let map = parse_waf_cookies_input("Cookie: cf_clearance=ok; acw_sc__v2=v2").unwrap();
        assert_eq!(map.get("cf_clearance").map(String::as_str), Some("ok"));
        assert_eq!(map.get("acw_sc__v2").map(String::as_str), Some("v2"));
        assert_eq!(
            parse_waf_cookies_input("just-a-value"),
            Err(CredentialParseError::InvalidFormat)
        );
        assert_eq!(
            parse_waf_cookies_input(r#"{"cf_clearance":"ok","api_user":"1"}"#),
            Err(CredentialParseError::InvalidFormat)
        );
    }

    #[test]
    fn rejects_header_without_cookies_or_unknown_json_wrapper_field() {
        assert_eq!(
            parse_credentials_input("New-Api-User: 12\n", false),
            Err(CredentialParseError::InvalidFormat)
        );
        assert_eq!(
            parse_credentials_input(r#"{"cookies":"a=1","extra":"x"}"#, false),
            Err(CredentialParseError::InvalidFormat)
        );
    }

    #[test]
    fn distinguishes_base64_padded_sessions_from_structured_credentials() {
        assert!(!looks_like_structured_credentials(""));
        assert!(!looks_like_structured_credentials("bare-session"));
        assert!(!looks_like_structured_credentials("MTcyNjAw="));
        assert!(!looks_like_structured_credentials("MTcyNjAw=="));
        assert!(!looks_like_structured_credentials("你好世界="));
        assert!(looks_like_structured_credentials("session=MTcyNjAw=="));
        assert!(looks_like_structured_credentials("Cookie: session=abc"));
        assert!(looks_like_structured_credentials("cookie: session=abc"));
        assert!(looks_like_structured_credentials(
            "session=a; cf_clearance=b"
        ));
        assert!(looks_like_structured_credentials(r#"{"session":"a"}"#));
        assert!(looks_like_structured_credentials(
            "New-Api-User: 7\nCookie: session=a"
        ));
        let bare2 = parse_credentials_input("MTcyNjAw==", true).unwrap();
        assert_eq!(
            bare2.cookies.get("session").map(String::as_str),
            Some("MTcyNjAw==")
        );
        let bare1 = parse_credentials_input("MTcyNjAw=", true).unwrap();
        assert_eq!(
            bare1.cookies.get("session").map(String::as_str),
            Some("MTcyNjAw=")
        );
        assert_eq!(
            parse_waf_cookies_input("MTcyNjAw=="),
            Err(CredentialParseError::InvalidFormat)
        );
    }

    #[test]
    fn debug_output_redacts_cookie_values_and_api_user() {
        let parsed = parse_credentials_input(
            r#"{"session":"super-secret","cf_clearance":"cf-val","api_user":"998877"}"#,
            false,
        )
        .unwrap();
        let rendered = format!("{parsed:?}");
        assert!(rendered.contains("session"));
        assert!(rendered.contains("cf_clearance"));
        assert!(!rendered.contains("super-secret"));
        assert!(!rendered.contains("cf-val"));
        assert!(!rendered.contains("998877"));
    }

    #[test]
    fn detects_credential_kind_without_false_positives() {
        assert_eq!(
            detect_credential_kind("nap_example_token_123456"),
            Some(DetectedCredentialKind::PersonalToken)
        );
        assert_eq!(
            detect_credential_kind("Authorization: Bearer nap_example_token_123456"),
            Some(DetectedCredentialKind::PersonalToken)
        );
        assert_eq!(
            detect_credential_kind("new_api_refresh=rot1; acw_tc=ok"),
            Some(DetectedCredentialKind::RefreshCookie)
        );
        assert_eq!(
            detect_credential_kind(r#"{"new_api_refresh":"rot1"}"#),
            Some(DetectedCredentialKind::RefreshCookie)
        );
        assert_eq!(
            detect_credential_kind("session=legacy_val"),
            Some(DetectedCredentialKind::LegacyCookie)
        );
        assert_eq!(
            detect_credential_kind("bare-session-token"),
            Some(DetectedCredentialKind::LegacyCookie)
        );
        assert_eq!(detect_credential_kind("   "), None);
        assert_eq!(detect_credential_kind("new_api_refresh="), None);
    }
}
