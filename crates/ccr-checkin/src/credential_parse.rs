//! Smart parser for pasted check-in credentials and WAF verification cookies.
//!
//! Accepts JSON objects, `Cookie:` / `document.cookie` strings, multi-line HTTP
//! headers, `curl` command snippets (bash `\` and Windows cmd `^` line
//! continuations), and Bearer tokens while rejecting control characters and
//! conflicting duplicate keys. Summaries and error values never echo secret input.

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

/// Input format detected by smart credential parsing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmartCredentialFormat {
    Cookie,
    Header,
    Json,
    Curl,
    Bearer,
}

/// Redacted summary of parsed credentials containing key names and token kind only.
/// Never stores or formats secret values or raw user identifiers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmartCredentialSummary {
    pub format: SmartCredentialFormat,
    pub recognized_keys: Vec<String>,
    pub has_api_user: bool,
    pub token_kind: Option<DetectedCredentialKind>,
}

struct InternalParse {
    cookies: BTreeMap<String, String>,
    api_user: Option<String>,
    format: SmartCredentialFormat,
    has_bearer_header: bool,
    bearer_is_personal_token: bool,
    recognized_keys: Vec<String>,
}

impl InternalParse {
    fn into_summary(self) -> SmartCredentialSummary {
        let token_kind = if self.bearer_is_personal_token {
            Some(DetectedCredentialKind::PersonalToken)
        } else if self
            .cookies
            .get("new_api_refresh")
            .is_some_and(|value| !value.is_empty())
        {
            Some(DetectedCredentialKind::RefreshCookie)
        } else if self.has_bearer_header {
            Some(DetectedCredentialKind::BearerToken)
        } else if !self.cookies.is_empty() {
            Some(DetectedCredentialKind::LegacyCookie)
        } else {
            None
        };
        SmartCredentialSummary {
            format: self.format,
            recognized_keys: self.recognized_keys,
            has_api_user: self.api_user.is_some(),
            token_kind,
        }
    }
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

fn parse_bearer_token(value: &str) -> Result<&str, CredentialParseError> {
    let trimmed = value.trim();
    let token = trimmed
        .get(..7)
        .filter(|prefix| prefix.eq_ignore_ascii_case("bearer "))
        .map(|_| trimmed[7..].trim())
        .ok_or(CredentialParseError::InvalidFormat)?;
    if token.is_empty()
        || token
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == ';')
    {
        return Err(CredentialParseError::InvalidFormat);
    }
    Ok(token)
}

fn is_valid_bearer_header_value(value: &str) -> bool {
    parse_bearer_token(value).is_ok()
}

fn is_bearer_prefix(raw: &str) -> bool {
    raw.get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("bearer "))
        || raw.split_once(':').is_some_and(|(header, rest)| {
            header.trim().eq_ignore_ascii_case("authorization")
                && is_valid_bearer_header_value(rest)
        })
}

fn is_curl_command(raw: &str) -> bool {
    let trimmed = raw.trim_start();
    let rest = if let Some(prefix) = trimmed.get(..8)
        && prefix.eq_ignore_ascii_case("curl.exe")
    {
        &trimmed[8..]
    } else if let Some(prefix) = trimmed.get(..4)
        && prefix.eq_ignore_ascii_case("curl")
    {
        &trimmed[4..]
    } else {
        return false;
    };
    rest.starts_with(char::is_whitespace)
}

fn set_bearer_token(
    slot: &mut Option<String>,
    raw_value: &str,
) -> Result<(), CredentialParseError> {
    let token = parse_bearer_token(raw_value)?;
    if let Some(previous) = slot.as_deref() {
        if previous != token {
            return Err(CredentialParseError::DuplicateCookieKey);
        }
        return Ok(());
    }
    *slot = Some(token.to_owned());
    Ok(())
}

fn build_recognized_keys(
    cookies: &BTreeMap<String, String>,
    has_api_user: bool,
    has_bearer_header: bool,
) -> Vec<String> {
    let mut keys: Vec<String> = cookies.keys().cloned().collect();
    if has_api_user && !keys.iter().any(|k| k == "api_user") {
        keys.push("api_user".to_owned());
    }
    if has_bearer_header && !keys.iter().any(|k| k == "authorization_bearer") {
        keys.push("authorization_bearer".to_owned());
    }
    keys.sort();
    keys
}

fn finalize_parse(
    mut cookies: BTreeMap<String, String>,
    api_user: Option<String>,
    format: SmartCredentialFormat,
    bearer_token: Option<String>,
) -> Result<InternalParse, CredentialParseError> {
    let has_bearer_header = bearer_token.is_some();
    let bearer_is_personal_token = bearer_token
        .as_deref()
        .is_some_and(|token| token.starts_with("nap_"));
    if let Some(token) = bearer_token.as_deref()
        && !bearer_is_personal_token
    {
        if let Some(previous) = cookies.get("access_token") {
            if previous != token {
                return Err(CredentialParseError::DuplicateCookieKey);
            }
        } else {
            cookies.insert("access_token".to_owned(), token.to_owned());
        }
    }
    if cookies.is_empty() && !bearer_is_personal_token {
        return Err(CredentialParseError::InvalidFormat);
    }
    let recognized_keys = build_recognized_keys(&cookies, api_user.is_some(), has_bearer_header);
    Ok(InternalParse {
        cookies,
        api_user,
        format,
        has_bearer_header,
        bearer_is_personal_token,
        recognized_keys,
    })
}

fn parse_json_internal(raw: &str) -> Result<InternalParse, CredentialParseError> {
    let parsed = parse_json_input(raw)?;
    let recognized_keys = build_recognized_keys(&parsed.cookies, parsed.api_user.is_some(), false);
    Ok(InternalParse {
        cookies: parsed.cookies,
        api_user: parsed.api_user,
        format: SmartCredentialFormat::Json,
        has_bearer_header: false,
        bearer_is_personal_token: false,
        recognized_keys,
    })
}

const FLATTENED_HEADER_MARKERS: &[&str] = &[
    "new-api-user:",
    "rix-api-user:",
    "veloera-user:",
    "api-user:",
    "api_user:",
    "authorization:",
    "cookie:",
    "host:",
    "user-agent:",
    "origin:",
    "referer:",
    "accept:",
    "accept-language:",
    "accept-encoding:",
    "content-type:",
    "content-length:",
    "connection:",
    "cache-control:",
    "pragma:",
];

/// 当单行输入框剥离了 `\r`/`\n` 时，按已知 HTTP 请求头名重新还原行边界。
fn split_flattened_headers(raw: &str) -> std::borrow::Cow<'_, str> {
    if raw.contains('\n') || raw.contains('\r') {
        return std::borrow::Cow::Borrowed(raw);
    }
    let Some((first_header, _)) = raw.split_once(':') else {
        return std::borrow::Cow::Borrowed(raw);
    };
    if !is_header_name(first_header.trim()) || first_header.contains('=') {
        return std::borrow::Cow::Borrowed(raw);
    }
    let lower = raw.to_ascii_lowercase();
    let mut split_points = Vec::new();
    for marker in FLATTENED_HEADER_MARKERS {
        let mut offset = 0usize;
        while let Some(pos) = lower[offset..].find(marker) {
            let idx = offset + pos;
            offset = idx + marker.len();
            if idx == 0 {
                continue;
            }
            // 避免把 `Set-Cookie:` 拆成 `Set-` 和 `Cookie:`，以及把 `New-Api-User:` 拆成 `New-` 和 `Api-User:`。
            if (*marker == "cookie:" && lower[..idx].ends_with("set-"))
                || (*marker == "api-user:"
                    && (lower[..idx].ends_with("new-") || lower[..idx].ends_with("rix-")))
            {
                continue;
            }
            // 仅在前面不是 `=` 或 `;`（即不是 Cookie 值内部字段）时拆分。
            if matches!(lower.as_bytes()[idx - 1], b'=' | b';') {
                continue;
            }
            split_points.push(idx);
        }
    }
    if split_points.is_empty() {
        return std::borrow::Cow::Borrowed(raw);
    }
    split_points.sort_unstable();
    split_points.dedup();
    let mut out = String::with_capacity(raw.len() + split_points.len());
    let mut last = 0usize;
    for pt in split_points {
        out.push_str(&raw[last..pt]);
        out.push('\n');
        last = pt;
    }
    out.push_str(&raw[last..]);
    std::borrow::Cow::Owned(out)
}

fn parse_header_or_cookie_lines_internal(raw: &str) -> Result<InternalParse, CredentialParseError> {
    let normalized = split_flattened_headers(raw);
    let mut cookies = BTreeMap::new();
    let mut api_user = None;
    let mut bearer_token = None;
    let mut saw_non_cookie_header = false;
    let mut non_empty_lines = 0usize;

    for line in normalized.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        non_empty_lines += 1;
        // 优先识别 `Header-Name: value` 行（如 `Cookie:`、`Authorization:` 与 `New-Api-User:`）。
        if let Some((header, rest)) = line.split_once(':') {
            let header_trimmed = header.trim();
            if is_header_name(header_trimmed) && !header_trimmed.contains('=') {
                if header_trimmed.eq_ignore_ascii_case("cookie") {
                    parse_cookie_pairs(rest.trim(), &mut cookies)?;
                } else if is_api_user_header(header_trimmed) {
                    saw_non_cookie_header = true;
                    set_api_user(&mut api_user, rest)?;
                } else if header_trimmed.eq_ignore_ascii_case("authorization") {
                    saw_non_cookie_header = true;
                    if rest
                        .trim()
                        .get(..7)
                        .is_some_and(|p| p.eq_ignore_ascii_case("bearer "))
                    {
                        set_bearer_token(&mut bearer_token, rest)?;
                    }
                } else {
                    saw_non_cookie_header = true;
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

    let format = if non_empty_lines == 1 && !saw_non_cookie_header {
        SmartCredentialFormat::Cookie
    } else {
        SmartCredentialFormat::Header
    };
    finalize_parse(cookies, api_user, format, bearer_token)
}

fn tokenize_curl_args(raw: &str) -> Result<Vec<String>, CredentialParseError> {
    let bytes = raw.as_bytes();
    let mut i = 0;
    let mut tokens = Vec::new();
    while i < bytes.len() {
        // 跳过空白与 bash `\` / Windows cmd `^` 行续接符。
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if (bytes[i] == b'\\' || bytes[i] == b'^') && i + 1 < bytes.len() {
            if bytes[i + 1] == b'\n' {
                i += 2;
                continue;
            }
            if bytes[i + 1] == b'\r' && i + 2 < bytes.len() && bytes[i + 2] == b'\n' {
                i += 3;
                continue;
            }
            // 单行输入框剥离换行后，token 边界处独立出现的 `\` 或 `^` 后紧跟空白即为续行符。
            if matches!(bytes[i + 1], b' ' | b'\t') {
                i += 2;
                continue;
            }
        }
        let mut token = String::new();
        while i < bytes.len() {
            let b = bytes[i];
            if b.is_ascii_whitespace() {
                break;
            }
            // Windows DevTools `Copy as cURL (cmd)` 使用 `^"...^"` 包裹参数并转义特殊符号。
            if b == b'^' && i + 1 < bytes.len() && bytes[i + 1] == b'"' {
                i += 2;
                let mut closed = false;
                while i < bytes.len() {
                    if bytes[i] == b'^' && i + 1 < bytes.len() && bytes[i + 1] == b'"' {
                        i += 2;
                        closed = true;
                        break;
                    }
                    if bytes[i] == b'\\'
                        && i + 2 < bytes.len()
                        && bytes[i + 1] == b'^'
                        && bytes[i + 2] == b'"'
                    {
                        token.push('"');
                        i += 3;
                        continue;
                    }
                    if bytes[i] == b'\\' && i + 1 < bytes.len() && bytes[i + 1] == b'"' {
                        token.push('"');
                        i += 2;
                        continue;
                    }
                    if bytes[i] == b'^' && i + 1 < bytes.len() {
                        let next = bytes[i + 1];
                        if next == b'\n' {
                            i += 2;
                            continue;
                        }
                        if next == b'\r' && i + 2 < bytes.len() && bytes[i + 2] == b'\n' {
                            i += 3;
                            continue;
                        }
                        let ch = raw[i + 1..]
                            .chars()
                            .next()
                            .ok_or(CredentialParseError::InvalidFormat)?;
                        token.push(ch);
                        i += 1 + ch.len_utf8();
                        continue;
                    }
                    let ch = raw[i..]
                        .chars()
                        .next()
                        .ok_or(CredentialParseError::InvalidFormat)?;
                    if ch.is_control() {
                        return Err(CredentialParseError::InvalidFormat);
                    }
                    token.push(ch);
                    i += ch.len_utf8();
                }
                if !closed {
                    return Err(CredentialParseError::InvalidFormat);
                }
                continue;
            }
            // Bash `$'...'` 与普通单引号 `'...'`。
            if b == b'\'' || (b == b'$' && i + 1 < bytes.len() && bytes[i + 1] == b'\'') {
                let ansi_c = b == b'$';
                i += if ansi_c { 2 } else { 1 };
                let mut closed = false;
                while i < bytes.len() {
                    if ansi_c && bytes[i] == b'\\' && i + 1 < bytes.len() {
                        let next = bytes[i + 1];
                        match next {
                            b'\'' => token.push('\''),
                            b'\\' => token.push('\\'),
                            _ => return Err(CredentialParseError::InvalidFormat),
                        }
                        i += 2;
                        continue;
                    }
                    if bytes[i] == b'\'' {
                        i += 1;
                        closed = true;
                        break;
                    }
                    let ch = raw[i..]
                        .chars()
                        .next()
                        .ok_or(CredentialParseError::InvalidFormat)?;
                    if ch.is_control() {
                        return Err(CredentialParseError::InvalidFormat);
                    }
                    token.push(ch);
                    i += ch.len_utf8();
                }
                if !closed {
                    return Err(CredentialParseError::InvalidFormat);
                }
                continue;
            }
            // 双引号 `"..."`。
            if b == b'"' {
                i += 1;
                let mut closed = false;
                while i < bytes.len() {
                    if bytes[i] == b'"' {
                        i += 1;
                        closed = true;
                        break;
                    }
                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        let next = bytes[i + 1];
                        if next == b'\n' {
                            i += 2;
                            continue;
                        }
                        if next == b'\r' && i + 2 < bytes.len() && bytes[i + 2] == b'\n' {
                            i += 3;
                            continue;
                        }
                        let ch = raw[i + 1..]
                            .chars()
                            .next()
                            .ok_or(CredentialParseError::InvalidFormat)?;
                        match ch {
                            '"' | '\\' | '$' | '`' => token.push(ch),
                            other if other.is_control() => {
                                return Err(CredentialParseError::InvalidFormat);
                            }
                            other => {
                                token.push('\\');
                                token.push(other);
                            }
                        }
                        i += 1 + ch.len_utf8();
                        continue;
                    }
                    let ch = raw[i..]
                        .chars()
                        .next()
                        .ok_or(CredentialParseError::InvalidFormat)?;
                    if ch.is_control() {
                        return Err(CredentialParseError::InvalidFormat);
                    }
                    token.push(ch);
                    i += ch.len_utf8();
                }
                if !closed {
                    return Err(CredentialParseError::InvalidFormat);
                }
                continue;
            }
            if (b == b'\\' || b == b'^') && i + 1 < bytes.len() {
                if bytes[i + 1] == b'\n'
                    || (bytes[i + 1] == b'\r' && i + 2 < bytes.len() && bytes[i + 2] == b'\n')
                {
                    break;
                }
                let ch = raw[i + 1..]
                    .chars()
                    .next()
                    .ok_or(CredentialParseError::InvalidFormat)?;
                if ch.is_control() {
                    return Err(CredentialParseError::InvalidFormat);
                }
                token.push(ch);
                i += 1 + ch.len_utf8();
                continue;
            }
            let ch = raw[i..]
                .chars()
                .next()
                .ok_or(CredentialParseError::InvalidFormat)?;
            if ch.is_control() {
                return Err(CredentialParseError::InvalidFormat);
            }
            token.push(ch);
            i += ch.len_utf8();
        }
        tokens.push(token);
    }
    Ok(tokens)
}

fn parse_curl_header_value(
    value: &str,
    cookies: &mut BTreeMap<String, String>,
    api_user: &mut Option<String>,
    bearer_token: &mut Option<String>,
) -> Result<(), CredentialParseError> {
    let Some((header, rest)) = value.split_once(':') else {
        return Ok(());
    };
    let header_trimmed = header.trim();
    if !is_header_name(header_trimmed) {
        return Ok(());
    }
    if header_trimmed.eq_ignore_ascii_case("cookie") {
        parse_cookie_pairs(rest.trim(), cookies)?;
    } else if is_api_user_header(header_trimmed) {
        set_api_user(api_user, rest)?;
    } else if header_trimmed.eq_ignore_ascii_case("authorization")
        && rest
            .trim()
            .get(..7)
            .is_some_and(|p| p.eq_ignore_ascii_case("bearer "))
    {
        set_bearer_token(bearer_token, rest)?;
    }
    Ok(())
}

fn parse_curl_internal(raw: &str) -> Result<InternalParse, CredentialParseError> {
    let tokens = tokenize_curl_args(raw)?;
    if tokens.is_empty() {
        return Err(CredentialParseError::Empty);
    }
    let mut cookies = BTreeMap::new();
    let mut api_user = None;
    let mut bearer_token = None;
    let mut i = 1usize;
    while i < tokens.len() {
        let arg = tokens[i].as_str();
        if arg == "-H" || arg == "--header" {
            let value = tokens
                .get(i + 1)
                .ok_or(CredentialParseError::InvalidFormat)?;
            parse_curl_header_value(value, &mut cookies, &mut api_user, &mut bearer_token)?;
            i += 2;
        } else if let Some(value) = arg.strip_prefix("--header=") {
            parse_curl_header_value(value, &mut cookies, &mut api_user, &mut bearer_token)?;
            i += 1;
        } else if let Some(value) = arg.strip_prefix("-H")
            && !value.is_empty()
        {
            parse_curl_header_value(value, &mut cookies, &mut api_user, &mut bearer_token)?;
            i += 1;
        } else if arg == "-b" || arg == "--cookie" {
            let value = tokens
                .get(i + 1)
                .ok_or(CredentialParseError::InvalidFormat)?;
            if value.contains('=') {
                parse_cookie_pairs(value, &mut cookies)?;
            }
            i += 2;
        } else if let Some(value) = arg.strip_prefix("--cookie=") {
            if value.contains('=') {
                parse_cookie_pairs(value, &mut cookies)?;
            }
            i += 1;
        } else if let Some(value) = arg.strip_prefix("-b")
            && !value.is_empty()
        {
            if value.contains('=') {
                parse_cookie_pairs(value, &mut cookies)?;
            }
            i += 1;
        } else {
            i += 1;
        }
    }
    finalize_parse(cookies, api_user, SmartCredentialFormat::Curl, bearer_token)
}

fn parse_bearer_internal(raw: &str) -> Result<InternalParse, CredentialParseError> {
    if raw.contains('\n') || raw.contains('\r') {
        return Err(CredentialParseError::InvalidFormat);
    }
    let header_value = raw
        .split_once(':')
        .filter(|(header, _)| header.trim().eq_ignore_ascii_case("authorization"))
        .map(|(_, rest)| rest.trim())
        .unwrap_or(raw);
    let mut bearer_token = None;
    set_bearer_token(&mut bearer_token, header_value)?;
    finalize_parse(
        BTreeMap::new(),
        None,
        SmartCredentialFormat::Bearer,
        bearer_token,
    )
}

fn parse_internal(
    raw: &str,
    allow_bare_session: bool,
) -> Result<InternalParse, CredentialParseError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CredentialParseError::Empty);
    }
    if trimmed.starts_with('{') {
        return parse_json_internal(trimmed);
    }
    if is_curl_command(trimmed) {
        return parse_curl_internal(trimmed);
    }
    if is_bearer_prefix(trimmed) && !trimmed.contains('\n') && !trimmed.contains('\r') {
        return parse_bearer_internal(trimmed);
    }
    if looks_like_structured_credentials(trimmed) {
        return parse_header_or_cookie_lines_internal(trimmed);
    }
    if allow_bare_session {
        if !is_valid_cookie_value(trimmed) {
            return Err(CredentialParseError::InvalidFormat);
        }
        let mut cookies = BTreeMap::new();
        cookies.insert("session".to_owned(), trimmed.to_owned());
        let recognized_keys = vec!["session".to_owned()];
        return Ok(InternalParse {
            cookies,
            api_user: None,
            format: SmartCredentialFormat::Cookie,
            has_bearer_header: false,
            bearer_is_personal_token: false,
            recognized_keys,
        });
    }
    Err(CredentialParseError::InvalidFormat)
}

/// Return `true` when `raw` looks like JSON, a `curl` command, a Bearer token,
/// multi-line headers, a `Cookie:` header, or a `key=value` cookie pair rather
/// than a bare (possibly base64-padded) session value such as `MTcyNjAw==`.
pub fn looks_like_structured_credentials(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.starts_with('{')
        || is_curl_command(trimmed)
        || is_bearer_prefix(trimmed)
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

/// Inspect pasted credentials and return a redacted summary containing only
/// detected format, recognized key names, presence of `api_user`, and token kind.
pub fn inspect_credentials_input(
    raw: &str,
    allow_bare_session: bool,
) -> Result<SmartCredentialSummary, CredentialParseError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CredentialParseError::Empty);
    }
    if !looks_like_structured_credentials(trimmed)
        && trimmed.starts_with("nap_")
        && !trimmed
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == ';')
    {
        return Ok(SmartCredentialSummary {
            format: SmartCredentialFormat::Bearer,
            recognized_keys: vec!["authorization_bearer".to_owned()],
            has_api_user: false,
            token_kind: Some(DetectedCredentialKind::PersonalToken),
        });
    }
    parse_internal(trimmed, allow_bare_session).map(InternalParse::into_summary)
}

/// Parse pasted check-in credentials from JSON, `curl` snippets, Bearer tokens,
/// `Cookie:` / `document.cookie`, multi-line HTTP headers (with optional
/// `New-Api-User:` / `Authorization: Bearer`), or an optional bare session value
/// when `allow_bare_session` is true.
///
/// Personal access tokens (`nap_...`) are rejected in cookie payloads.
pub fn parse_credentials_input(
    raw: &str,
    allow_bare_session: bool,
) -> Result<ParsedCredentials, CredentialParseError> {
    let parsed = parse_internal(raw, allow_bare_session)?;
    if parsed.cookies.is_empty() {
        return Err(CredentialParseError::InvalidFormat);
    }
    Ok(ParsedCredentials {
        cookies: parsed.cookies,
        api_user: parsed.api_user,
    })
}

/// Credential family inferred from pasted user input without echoing secrets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectedCredentialKind {
    /// New API v1 personal access token (`nap_...` or `Authorization: Bearer nap_...`).
    PersonalToken,
    /// Non-`nap_` Bearer token (such as a Sub2API JWT).
    BearerToken,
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
    // 拦截 `key=` 这类空值赋值，避免被 allow_bare_session 当作裸 session。
    if !trimmed.starts_with('{')
        && !is_curl_command(trimmed)
        && !is_bearer_prefix(trimmed)
        && !trimmed.contains('\n')
        && !trimmed.contains('\r')
        && !trimmed.contains(';')
        && let Some((key, value)) = trimmed.split_once('=')
        && is_valid_cookie_name(key.trim())
        && value.trim().is_empty()
    {
        return None;
    }
    inspect_credentials_input(trimmed, true)
        .ok()
        .and_then(|summary| summary.token_kind)
}

/// Parse pasted WAF verification cookies from JSON or a `Cookie:` string.
/// Bare session tokens, Bearer headers, and `api_user` wrapper fields are rejected.
pub fn parse_waf_cookies_input(raw: &str) -> Result<HashMap<String, String>, CredentialParseError> {
    let parsed = parse_internal(raw, false)?;
    if parsed.api_user.is_some()
        || parsed.has_bearer_header
        || parsed.format == SmartCredentialFormat::Bearer
        || parsed.cookies.is_empty()
    {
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
        .expect("flat JSON with api_user should parse");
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
        .expect("wrapped JSON cookie string should parse");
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
        let parsed =
            parse_credentials_input(raw, false).expect("multi-line HTTP headers should parse");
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
        let parsed = parse_credentials_input("session=same; session=same", false)
            .expect("identical duplicate cookie keys should parse");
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
        let parsed = parse_credentials_input("bare-token", true)
            .expect("bare session should parse when opted in");
        assert_eq!(
            parsed.cookies.get("session").map(String::as_str),
            Some("bare-token")
        );
    }

    #[test]
    fn waf_parser_accepts_cookie_string_and_rejects_api_user() {
        let map = parse_waf_cookies_input("Cookie: cf_clearance=ok; acw_sc__v2=v2")
            .expect("WAF cookie string should parse");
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
        let bare2 = parse_credentials_input("MTcyNjAw==", true)
            .expect("double-padded base64 bare session should parse");
        assert_eq!(
            bare2.cookies.get("session").map(String::as_str),
            Some("MTcyNjAw==")
        );
        let bare1 = parse_credentials_input("MTcyNjAw=", true)
            .expect("single-padded base64 bare session should parse");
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
        .expect("debug redaction fixture should parse");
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
        assert_eq!(
            detect_credential_kind("Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiI3In0.sig"),
            Some(DetectedCredentialKind::BearerToken)
        );
    }

    #[test]
    fn parses_curl_bash_and_cmd_snippets_and_redacts_summary() {
        let bash_curl = "curl 'https://example.invalid/api/user/self' \\\n  -H 'Cookie: session=bash-secret; cf_clearance=cf-secret; new_api_refresh=ref-secret' \\\n  -H 'New-Api-User: 88' \\\n  -H 'User-Agent: fixture'";
        let parsed = parse_credentials_input(bash_curl, false)
            .expect("bash curl snippet with backslash continuation should parse");
        assert_eq!(
            parsed.cookies.get("session").map(String::as_str),
            Some("bash-secret")
        );
        assert_eq!(
            parsed.cookies.get("cf_clearance").map(String::as_str),
            Some("cf-secret")
        );
        assert_eq!(
            parsed.cookies.get("new_api_refresh").map(String::as_str),
            Some("ref-secret")
        );
        assert_eq!(parsed.api_user.as_deref(), Some("88"));

        let summary = inspect_credentials_input(bash_curl, false)
            .expect("bash curl summary should inspect cleanly");
        assert_eq!(summary.format, SmartCredentialFormat::Curl);
        assert!(summary.has_api_user);
        assert_eq!(
            summary.token_kind,
            Some(DetectedCredentialKind::RefreshCookie)
        );
        assert_eq!(
            summary.recognized_keys,
            vec!["api_user", "cf_clearance", "new_api_refresh", "session"]
        );
        let debug_text = format!("{summary:?}");
        assert!(!debug_text.contains("bash-secret"));
        assert!(!debug_text.contains("cf-secret"));
        assert!(!debug_text.contains("ref-secret"));
        assert!(!debug_text.contains("88"));

        let cmd_curl = "curl.exe ^\"https://example.invalid/api/v1/auth/me^\" ^\r\n  -H ^\"Authorization: Bearer eyJ-cmd-secret^\" ^\r\n  --cookie ^\"acw_tc=acw-secret^\"";
        let cmd_parsed = parse_credentials_input(cmd_curl, false)
            .expect("Windows cmd curl snippet with caret continuation should parse");
        assert_eq!(
            cmd_parsed.cookies.get("access_token").map(String::as_str),
            Some("eyJ-cmd-secret")
        );
        assert_eq!(
            cmd_parsed.cookies.get("acw_tc").map(String::as_str),
            Some("acw-secret")
        );
        let cmd_summary = inspect_credentials_input(cmd_curl, false)
            .expect("cmd curl summary should inspect cleanly");
        assert_eq!(cmd_summary.format, SmartCredentialFormat::Curl);
        assert_eq!(
            cmd_summary.recognized_keys,
            vec!["access_token", "acw_tc", "authorization_bearer"]
        );
        let cmd_debug = format!("{cmd_summary:?}");
        assert!(!cmd_debug.contains("eyJ-cmd-secret"));
        assert!(!cmd_debug.contains("acw-secret"));
    }

    #[test]
    fn parses_bare_bearer_and_rejects_conflicts_control_chars_and_waf_bearer() {
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiI0MiJ9.sig_secret";
        let parsed = parse_credentials_input(&format!("Bearer {jwt}"), false)
            .expect("bare Bearer token should parse");
        assert_eq!(
            parsed.cookies.get("access_token").map(String::as_str),
            Some(jwt)
        );
        let summary = inspect_credentials_input(&format!("Authorization: Bearer {jwt}"), false)
            .expect("Authorization Bearer summary should inspect");
        assert_eq!(summary.format, SmartCredentialFormat::Bearer);
        assert_eq!(
            summary.recognized_keys,
            vec!["access_token", "authorization_bearer"]
        );
        assert_eq!(
            summary.token_kind,
            Some(DetectedCredentialKind::BearerToken)
        );
        assert!(!format!("{summary:?}").contains("sig_secret"));

        let pat_summary = inspect_credentials_input("Bearer nap_example_pat_secret", false)
            .expect("personal access token summary should inspect");
        assert_eq!(pat_summary.format, SmartCredentialFormat::Bearer);
        assert_eq!(
            pat_summary.token_kind,
            Some(DetectedCredentialKind::PersonalToken)
        );
        assert_eq!(pat_summary.recognized_keys, vec!["authorization_bearer"]);
        assert_eq!(
            parse_credentials_input("Bearer nap_example_pat_secret", false),
            Err(CredentialParseError::InvalidFormat)
        );

        assert_eq!(
            parse_credentials_input(
                "curl https://example.invalid -H 'Cookie: session=a' -H 'Cookie: session=b'",
                false
            ),
            Err(CredentialParseError::DuplicateCookieKey)
        );
        assert_eq!(
            parse_credentials_input(
                "curl https://example.invalid -H 'Authorization: Bearer t1' -H 'Authorization: Bearer t2'",
                false
            ),
            Err(CredentialParseError::DuplicateCookieKey)
        );
        assert_eq!(
            parse_credentials_input(
                "curl https://example.invalid -H 'Cookie: access_token=t1' -H 'Authorization: Bearer t2'",
                false
            ),
            Err(CredentialParseError::DuplicateCookieKey)
        );
        assert_eq!(
            parse_credentials_input(
                "curl https://example.invalid -H 'Cookie: session=a\x07b'",
                false
            ),
            Err(CredentialParseError::InvalidFormat)
        );
        assert_eq!(
            parse_credentials_input("Bearer bad\x07token", false),
            Err(CredentialParseError::InvalidFormat)
        );
        assert_eq!(
            parse_credentials_input("Bearer ", false),
            Err(CredentialParseError::InvalidFormat)
        );
        assert_eq!(
            parse_waf_cookies_input(&format!("Authorization: Bearer {jwt}")),
            Err(CredentialParseError::InvalidFormat)
        );
        assert_eq!(
            parse_waf_cookies_input("curl https://example.invalid -H 'Authorization: Bearer abc'"),
            Err(CredentialParseError::InvalidFormat)
        );
        assert!(
            !format!(
                "{}",
                parse_credentials_input("Bearer bad\x07secret_val", false)
                    .expect_err("control char in bearer must fail")
            )
            .contains("secret_val")
        );
    }

    #[test]
    fn inspects_header_json_cookie_formats_and_curl_variants() {
        let json_summary = inspect_credentials_input(
            r#"{"session":"s1","api_user":"12","cf_clearance":"c1"}"#,
            false,
        )
        .expect("JSON summary should inspect");
        assert_eq!(json_summary.format, SmartCredentialFormat::Json);
        assert!(json_summary.has_api_user);
        assert_eq!(
            json_summary.recognized_keys,
            vec!["api_user", "cf_clearance", "session"]
        );

        let header_summary = inspect_credentials_input(
            "Host: example.invalid\nNew-Api-User: 12\nCookie: session=s1; acw_tc=t1",
            false,
        )
        .expect("header summary should inspect");
        assert_eq!(header_summary.format, SmartCredentialFormat::Header);
        assert!(header_summary.has_api_user);
        assert_eq!(
            header_summary.recognized_keys,
            vec!["acw_tc", "api_user", "session"]
        );

        let cookie_summary = inspect_credentials_input("Cookie: session=s1; acw_tc=t1", false)
            .expect("single Cookie header summary should inspect");
        assert_eq!(cookie_summary.format, SmartCredentialFormat::Cookie);
        assert!(!cookie_summary.has_api_user);
        assert_eq!(cookie_summary.recognized_keys, vec!["acw_tc", "session"]);

        let inline_curl = parse_credentials_input(
            "curl 'https://example.invalid' -b 'session=s1; acw_tc=t1' --header=\"New-Api-User: 7\"",
            false,
        )
        .expect("curl -b and --header= should parse");
        assert_eq!(
            inline_curl.cookies.get("session").map(String::as_str),
            Some("s1")
        );
        assert_eq!(inline_curl.api_user.as_deref(), Some("7"));

        let unclosed_curl =
            parse_credentials_input("curl 'https://example.invalid -H 'Cookie: a=1'", false);
        assert_eq!(unclosed_curl, Err(CredentialParseError::InvalidFormat));
    }

    #[test]
    fn parses_single_line_flattened_headers_and_curl_continuations() {
        let flat_headers =
            "Host: example.invalidNew-Api-User: 4242Cookie: session=hd-secret; acw_tc=acw-secret";
        let summary = inspect_credentials_input(flat_headers, false)
            .expect("flattened headers from single-line paste should inspect");
        assert_eq!(summary.format, SmartCredentialFormat::Header);
        assert!(summary.has_api_user);
        assert_eq!(
            summary.recognized_keys,
            vec!["acw_tc", "api_user", "session"]
        );
        let parsed =
            parse_credentials_input(flat_headers, false).expect("flattened headers should parse");
        assert_eq!(parsed.api_user.as_deref(), Some("4242"));
        assert_eq!(
            parsed.cookies.get("session").map(String::as_str),
            Some("hd-secret")
        );

        let flat_bash_curl = "curl 'https://example.invalid/api/user/self' \\  -H 'Cookie: session=cb-secret' \\  -H 'New-Api-User: 9191'";
        let parsed_bash = parse_credentials_input(flat_bash_curl, false)
            .expect("flattened bash curl should parse");
        assert_eq!(parsed_bash.api_user.as_deref(), Some("9191"));
        assert_eq!(
            parsed_bash.cookies.get("session").map(String::as_str),
            Some("cb-secret")
        );

        let flat_cmd_curl = "curl.exe ^\"https://example.invalid/api/v1/auth/me^\" ^  -H ^\"Authorization: Bearer eyJ-cc-secret^\"";
        let parsed_cmd =
            parse_credentials_input(flat_cmd_curl, false).expect("flattened cmd curl should parse");
        assert_eq!(
            parsed_cmd.cookies.get("access_token").map(String::as_str),
            Some("eyJ-cc-secret")
        );

        assert_eq!(
            parse_credentials_input("Host: example.invalidCookie: session=a\x07b", false),
            Err(CredentialParseError::InvalidFormat)
        );
    }
}
