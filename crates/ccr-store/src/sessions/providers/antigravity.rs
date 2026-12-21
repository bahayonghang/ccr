//! SQLite 摘要和转录共用的字段选择、解码和可见性规则。
use super::*;
use rusqlite::types::ValueRef;

fn field(columns: &[String], choices: &[&'static str]) -> &'static str {
    choices
        .iter()
        .copied()
        .find(|name| columns.iter().any(|c| c.eq_ignore_ascii_case(name)))
        .unwrap_or("NULL")
}

pub(super) fn projection(columns: &[String]) -> String {
    // 只插入固定白名单中的标识符，不拼接来自数据库的列名。
    let role = field(columns, &["role", "sender"]);
    let body = field(columns, &["content", "text", "message"]);
    let time = field(
        columns,
        &[
            "timestamp",
            "created_at",
            "time_created",
            "createdAt",
            "create_time",
            "timestamp_ms",
            "created_at_ms",
        ],
    );
    let tool = field(columns, &["tool_name", "toolName"]);
    let error = field(columns, &["is_error", "isError"]);
    let output = field(columns, &["output"]);
    format!("{role}, {body}, {time}, {tool}, {error}, {output}")
}

pub(super) fn decode(row: &rusqlite::Row<'_>) -> rusqlite::Result<Option<AgentSessionMessage>> {
    let role = row
        .get::<_, Option<String>>(0)?
        .unwrap_or_else(|| "unknown".into());
    if !visible_role(&role) {
        return Ok(None);
    }
    let timestamp = match row.get_ref(2)? {
        ValueRef::Integer(n) => parse_unix_timestamp(n),
        ValueRef::Real(n) => parse_fractional_timestamp(n),
        ValueRef::Text(text) => std::str::from_utf8(text).ok().and_then(parse_timestamp),
        _ => None,
    };
    let tool_name = row
        .get::<_, Option<String>>(3)?
        .filter(|name| !name.trim().is_empty());
    if matches!(role.as_str(), "tool" | "tool_result" | "toolResult") {
        let error = match row.get_ref(4)? {
            ValueRef::Integer(1) => Some(true),
            ValueRef::Integer(0) => Some(false),
            _ => None,
        };
        let body = row.get::<_, Option<String>>(1)?;
        let text = match body {
            Some(ref text) if !text.is_empty() => body,
            _ => row.get::<_, Option<String>>(5)?.or(body),
        };
        return Ok(tool_result_message(
            text.as_deref(),
            tool_name,
            error,
            timestamp,
        ));
    }
    Ok(display_message(&role, row.get(1)?, tool_name, timestamp))
}
