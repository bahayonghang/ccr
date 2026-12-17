use crate::utils::mask_sensitive;
use serde_json::Value;

const MAX_DEPTH: usize = 4;
const MAX_JSON_BYTES: usize = 8192;
const MAX_ARRAY_LEN: usize = 32;

const SENSITIVE_KEYS: &[&str] = &[
    "token",
    "apikey",
    "authorization",
    "cookie",
    "cookies",
    "password",
    "secret",
    "bearer",
    "accesstoken",
    "refreshtoken",
    "sessiontoken",
    "privatekey",
    "clientsecret",
    "authjson",
    "cookiesjson",
];

pub fn normalize_log_key(key: &str) -> String {
    key.chars()
        .filter(char::is_ascii_alphanumeric)
        .flat_map(|ch| ch.to_lowercase())
        .collect()
}

pub fn is_sensitive_log_key(key: &str) -> bool {
    let normalized = normalize_log_key(key);
    SENSITIVE_KEYS.contains(&normalized.as_str())
}

pub fn redact_log_text(input: &str) -> String {
    redact_log_text_with_keys(input, &[])
}

pub fn redact_log_value(value: &Value) -> Value {
    redact_value_inner(value, 0, 0, &[]).0
}

fn redact_value_inner(
    value: &Value,
    depth: usize,
    used_bytes: usize,
    additional: &[&str],
) -> (Value, usize) {
    if depth > MAX_DEPTH || used_bytes > MAX_JSON_BYTES {
        return (truncated_object(), used_bytes);
    }

    match value {
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            let mut bytes = used_bytes;
            for (key, child) in map {
                bytes = bytes.saturating_add(key.len());
                if bytes > MAX_JSON_BYTES {
                    return (truncated_object(), bytes);
                }
                if !additional.is_empty() && additional.contains(&normalize_log_key(key).as_str()) {
                    bytes = bytes.saturating_add(4);
                    out.insert(key.clone(), Value::String("****".into()));
                } else if is_sensitive_log_key(key) {
                    let masked = match child {
                        Value::String(text) => Value::String(mask_sensitive(text)),
                        _ => Value::String(mask_sensitive(&child.to_string())),
                    };
                    bytes = bytes.saturating_add(estimate_value_bytes(&masked));
                    out.insert(key.clone(), masked);
                } else {
                    let (redacted, next_bytes) =
                        redact_value_inner(child, depth + 1, bytes, additional);
                    bytes = next_bytes;
                    out.insert(key.clone(), redacted);
                }
            }
            (Value::Object(out), bytes)
        }
        Value::Array(items) => {
            let mut out = Vec::new();
            let mut bytes = used_bytes;
            for (index, item) in items.iter().enumerate() {
                if index >= MAX_ARRAY_LEN {
                    break;
                }
                let (redacted, next_bytes) = redact_value_inner(item, depth + 1, bytes, additional);
                bytes = next_bytes;
                out.push(redacted);
            }
            (Value::Array(out), bytes)
        }
        Value::String(text) => {
            let redacted = redact_log_text_with_keys(text, additional);
            let next = used_bytes.saturating_add(redacted.len());
            (Value::String(redacted), next)
        }
        other => {
            let next = used_bytes.saturating_add(estimate_value_bytes(other));
            (other.clone(), next)
        }
    }
}

fn truncated_object() -> Value {
    serde_json::json!({ "truncated": true })
}

fn estimate_value_bytes(value: &Value) -> usize {
    serde_json::to_vec(value)
        .map(|bytes| bytes.len())
        .unwrap_or(0)
}

/// Additional field names are normalized like the built-in keys. Fully suppress
/// their values in provider text and JSON before applying normal log redaction.
pub fn redact_log_text_with_keys(input: &str, additional: &[&str]) -> String {
    // 先按结构识别键，再处理文本。换行和嵌套值不能让附加的凭据键失去遮蔽。
    if let Ok(value) = serde_json::from_str::<Value>(input.trim())
        && matches!(value, Value::Object(_) | Value::Array(_))
    {
        return redact_value_inner(&value, 0, 0, additional).0.to_string();
    }
    redact_free_text(input, additional)
}

fn redact_free_text(input: &str, additional: &[&str]) -> String {
    let mut output = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut index = 0;
    let mut byte = 0;

    while index < chars.len() {
        // 站点错误常在响应前后拼接 HTTP 状态和提示。只消费当前 JSON，后文继续扫描。
        if !additional.is_empty() && matches!(chars[index], '{' | '[') {
            let mut values =
                serde_json::Deserializer::from_str(&input[byte..]).into_iter::<Value>();
            if let Some(Ok(value)) = values.next() {
                let end = byte + values.byte_offset();
                output.push_str(&redact_value_inner(&value, 0, 0, additional).0.to_string());
                index += input[byte..end].chars().count();
                byte = end;
                continue;
            }
        }
        if let Some((consumed, replacement)) = match_cookie_header(&chars, index)
            .or_else(|| match_bearer(&chars, index))
            .or_else(|| match_sk_token(&chars, index))
            .or_else(|| match_jwt(&chars, index))
            .or_else(|| match_sensitive_assignment(&chars, index, additional))
        {
            output.push_str(&replacement);
            byte += chars[index..index + consumed]
                .iter()
                .map(|ch| ch.len_utf8())
                .sum::<usize>();
            index += consumed;
            continue;
        }

        output.push(chars[index]);
        byte += chars[index].len_utf8();
        index += 1;
    }

    output
}

/// Command output commonly uses `api_key=value` rather than valid JSON.
/// Keep the label/separators but mask the complete delimited value, including
/// escaped quoted text and truncated final lines.
fn match_sensitive_assignment(
    chars: &[char],
    start: usize,
    additional: &[&str],
) -> Option<(usize, String)> {
    let key_char = |ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-');
    if start > 0 && key_char(chars[start - 1]) {
        return None;
    }
    let key_quote = chars
        .get(start)
        .copied()
        .filter(|ch| matches!(ch, '\'' | '"'));
    let key_start = start + usize::from(key_quote.is_some());
    let mut cursor = key_start;
    while cursor < chars.len() && key_char(chars[cursor]) {
        cursor += 1;
    }
    if cursor == key_start {
        return None;
    }
    let key: String = chars[key_start..cursor].iter().collect();
    let extra_key =
        !additional.is_empty() && additional.contains(&normalize_log_key(&key).as_str());
    if !extra_key && !is_sensitive_log_key(&key) {
        return None;
    }
    if let Some(quote) = key_quote {
        if chars.get(cursor) != Some(&quote) {
            return None;
        }
        cursor += 1;
    }
    while cursor < chars.len() && chars[cursor].is_ascii_whitespace() {
        cursor += 1;
    }
    if !matches!(chars.get(cursor), Some('=' | ':')) {
        return None;
    }
    cursor += 1;
    while cursor < chars.len() && chars[cursor].is_ascii_whitespace() {
        cursor += 1;
    }
    let quote = chars
        .get(cursor)
        .copied()
        .filter(|ch| matches!(ch, '\'' | '"'));
    if quote.is_some() {
        cursor += 1;
    }
    let value_start = cursor;
    let mut escaped = false;
    while cursor < chars.len() {
        let ch = chars[cursor];
        if matches!(ch, '\n' | '\r') {
            break;
        }
        if let Some(quote) = quote {
            if ch == quote && !escaped {
                break;
            }
            escaped = ch == '\\' && !escaped;
        } else if ch.is_whitespace() || matches!(ch, ',' | ';' | '}' | ']') {
            break;
        }
        cursor += 1;
    }
    // Authorization headers carry a two-word scheme and credential.
    if quote.is_none()
        && normalize_log_key(&key) == "authorization"
        && matches!(
            chars[value_start..cursor]
                .iter()
                .collect::<String>()
                .to_ascii_lowercase()
                .as_str(),
            "basic" | "bearer"
        )
    {
        while cursor < chars.len() && matches!(chars[cursor], ' ' | '\t') {
            cursor += 1;
        }
        while cursor < chars.len()
            && !chars[cursor].is_whitespace()
            && !matches!(chars[cursor], ',' | ';')
        {
            cursor += 1;
        }
    }
    if cursor == value_start {
        return None;
    }
    let prefix: String = chars[start..value_start].iter().collect();
    let value: String = chars[value_start..cursor].iter().collect();
    Some((
        cursor - start,
        format!(
            "{prefix}{}",
            if extra_key {
                "****".to_owned()
            } else {
                mask_sensitive(&value)
            }
        ),
    ))
}

fn match_cookie_header(chars: &[char], start: usize) -> Option<(usize, String)> {
    for header in ["cookie:", "set-cookie:"] {
        if starts_with_ignore_ascii_case(chars, start, header) {
            let mut end = start + header.chars().count();
            while end < chars.len() && chars[end] != '\n' && chars[end] != '\r' {
                end += 1;
            }
            let prefix: String = chars[start..start + header.chars().count()]
                .iter()
                .collect();
            let value: String = chars[start + header.chars().count()..end].iter().collect();
            return Some((
                end - start,
                format!("{prefix}{}", mask_sensitive(value.trim())),
            ));
        }
    }
    None
}

fn match_bearer(chars: &[char], start: usize) -> Option<(usize, String)> {
    if !starts_with_ignore_ascii_case(chars, start, "bearer") {
        return None;
    }
    let mut cursor = start + 6;
    if cursor >= chars.len() || !chars[cursor].is_ascii_whitespace() {
        return None;
    }
    while cursor < chars.len() && chars[cursor].is_ascii_whitespace() {
        cursor += 1;
    }
    let token_start = cursor;
    while cursor < chars.len() && is_token_char(chars[cursor]) {
        cursor += 1;
    }
    if cursor - token_start < 8 {
        return None;
    }
    let token: String = chars[token_start..cursor].iter().collect();
    Some((cursor - start, format!("Bearer {}", mask_sensitive(&token))))
}

fn match_sk_token(chars: &[char], start: usize) -> Option<(usize, String)> {
    if start + 3 >= chars.len() {
        return None;
    }
    if start > 0 && chars[start - 1].is_ascii_alphanumeric() {
        return None;
    }
    if chars[start] != 's' || chars[start + 1] != 'k' || chars[start + 2] != '-' {
        return None;
    }
    let mut cursor = start + 3;
    while cursor < chars.len() && is_sk_char(chars[cursor]) {
        cursor += 1;
    }
    if cursor - start < 11 {
        return None;
    }
    let token: String = chars[start..cursor].iter().collect();
    Some((cursor - start, mask_sensitive(&token)))
}

fn match_jwt(chars: &[char], start: usize) -> Option<(usize, String)> {
    if start > 0 && chars[start - 1].is_ascii_alphanumeric() {
        return None;
    }
    if !starts_with_literal(chars, start, "eyJ") {
        return None;
    }
    let mut cursor = start;
    if !consume_jwt_part(chars, &mut cursor) {
        return None;
    }
    if cursor >= chars.len() || chars[cursor] != '.' {
        return None;
    }
    cursor += 1;
    if !consume_jwt_part(chars, &mut cursor) {
        return None;
    }
    if cursor >= chars.len() || chars[cursor] != '.' {
        return None;
    }
    cursor += 1;
    if !consume_jwt_part(chars, &mut cursor) {
        return None;
    }
    if cursor - start < 20 {
        return None;
    }
    let token: String = chars[start..cursor].iter().collect();
    Some((cursor - start, mask_sensitive(&token)))
}

fn consume_jwt_part(chars: &[char], cursor: &mut usize) -> bool {
    let start = *cursor;
    while *cursor < chars.len() && is_jwt_char(chars[*cursor]) {
        *cursor += 1;
    }
    *cursor - start >= 8
}

fn starts_with_ignore_ascii_case(chars: &[char], start: usize, needle: &str) -> bool {
    let needle_chars: Vec<char> = needle.chars().collect();
    if start + needle_chars.len() > chars.len() {
        return false;
    }
    chars[start..start + needle_chars.len()]
        .iter()
        .zip(needle_chars)
        .all(|(left, right)| left.eq_ignore_ascii_case(&right))
}

fn starts_with_literal(chars: &[char], start: usize, needle: &str) -> bool {
    let needle_chars: Vec<char> = needle.chars().collect();
    if start + needle_chars.len() > chars.len() {
        return false;
    }
    chars[start..start + needle_chars.len()]
        .iter()
        .zip(needle_chars)
        .all(|(left, right)| *left == right)
}

fn is_token_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-' | '+' | '/' | '=')
}

fn is_sk_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-')
}

fn is_jwt_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-')
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[test]
    fn embedded_provider_json_and_truncated_assignments_preserve_only_safe_context() {
        let input = "拒绝🔒 session=first-needle HTTP 403: {\"nested\":[{\"s\\u0065ssion\":\n\"second-needle\"}]} more [{\"cf_clearance\":[\"third-needle\"]}] retry \"session\":\r\n\"last-needle";
        let safe = redact_log_text_with_keys(input, &["session", "cfclearance"]);
        assert!(!safe.contains("-needle"));
        for part in ["拒绝🔒", "HTTP 403", "more", "retry"] {
            assert!(safe.contains(part));
        }
    }

    #[derive(Deserialize)]
    struct VectorCase {
        id: String,
        kind: String,
        input: Value,
        must_not_contain: Vec<String>,
        must_contain: Vec<String>,
    }

    #[test]
    fn normalize_log_key_strips_separators() {
        assert_eq!(normalize_log_key("api_key"), "apikey");
        assert_eq!(normalize_log_key("apiKey"), "apikey");
        assert_eq!(normalize_log_key("API-KEY"), "apikey");
    }

    #[test]
    fn redact_vectors_from_shared_file() {
        let raw = include_str!("../../testdata/log_redaction_vectors.json");
        let cases: Vec<VectorCase> = serde_json::from_str(raw).unwrap();
        assert!(!cases.is_empty());

        for case in cases {
            let rendered = match case.kind.as_str() {
                "text" => redact_log_text(case.input.as_str().unwrap_or(&case.input.to_string())),
                "value" => redact_log_value(&case.input).to_string(),
                other => panic!("unknown vector kind {other}"),
            };

            for fragment in case.must_not_contain {
                assert!(
                    !rendered.contains(&fragment),
                    "{} still contains {fragment:?}: {rendered}",
                    case.id
                );
            }
            for fragment in case.must_contain {
                assert!(
                    rendered.contains(&fragment),
                    "{} missing {fragment:?}: {rendered}",
                    case.id
                );
            }
        }
    }

    #[test]
    fn ordinary_sentence_is_not_fully_masked() {
        assert_eq!(
            redact_log_text("profile applied successfully"),
            "profile applied successfully"
        );
    }
}

#[cfg(test)]
mod assignment_tests {
    use super::*;
    #[test]
    fn command_assignments_mask_sensitive_values_without_discarding_context() {
        for input in [
            "api_key=fixture-secret-value status=ready",
            "API-KEY : 'fixture secret value' status=ready",
            "prefix \"access_token\" : \"fixture \\\"secret\\\" value\" status=ready",
            "authorization: Basic Zml4dHVyZS1zZWNyZXQ= status=ready",
            "secret=fixture-secret-value\nstatus=ready",
            "password=\"fixture secret value\nstatus=ready",
        ] {
            let redacted = redact_log_text(input);
            assert!(!redacted.contains("fixture-secret-value"), "{redacted}");
            assert!(!redacted.contains("fixture secret value"), "{redacted}");
            assert!(
                !redacted.contains(r#"fixture \"secret\" value"#),
                "{redacted}"
            );
            assert!(!redacted.contains("Zml4dHVyZS1zZWNyZXQ="), "{redacted}");
            assert!(redacted.contains("status=ready"), "{redacted}");
            assert_ne!(redacted, input);
        }
        for ordinary in [
            "api_keyring=public",
            "monkey=value",
            "status = ready",
            "no token was printed",
        ] {
            assert_eq!(redact_log_text(ordinary), ordinary);
        }
    }
    #[test]
    fn long_unicode_assignment_is_bounded_by_existing_input_and_utf8_safe() {
        let input = format!("password='{}' status=ready", "密🔑".repeat(128 * 1024));
        let redacted = redact_log_text(&input);
        assert!(redacted.len() < 100);
        assert!(redacted.contains("status=ready"));
        assert_ne!(redacted, input);
    }
}
