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

pub(super) fn projection(columns: &[String]) -> (String, ClockUnit) {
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
    let kind = field(columns, &["type"]);
    // 旧表可能没有类型列或使用数字编码，只有明确的私有标记才排除该行。
    let unit = if time.ends_with("_ms") {
        ClockUnit::Milliseconds
    } else {
        ClockUnit::Auto
    };
    (
        format!("{role}, {body}, {time}, {tool}, {error}, {output}, CAST({kind} AS TEXT)"),
        unit,
    )
}

pub(super) fn decode(
    row: &rusqlite::Row<'_>,
    unit: ClockUnit,
) -> rusqlite::Result<Option<AgentSessionMessage>> {
    let role = row
        .get::<_, Option<String>>(0)?
        .unwrap_or_else(|| "unknown".into());
    let kind = row.get::<_, Option<String>>(6)?;
    if !visible_role(&role) || kind.as_deref().is_some_and(private_label) {
        return Ok(None);
    }
    let timestamp = match row.get_ref(2)? {
        ValueRef::Integer(n) => unit.integer(n),
        ValueRef::Real(n) => unit.fractional(n),
        ValueRef::Text(text) => std::str::from_utf8(text).ok().and_then(|s| unit.text(s)),
        _ => None,
    };
    let tool_name = row
        .get::<_, Option<String>>(3)?
        .filter(|name| !name.trim().is_empty());
    if call_label(&role) || kind.as_deref().is_some_and(call_label) {
        let speaker = if tool_role(&role) || call_label(&role) {
            "tool"
        } else {
            &role
        };
        return Ok(display_message(
            speaker,
            String::new(),
            tool_name,
            timestamp,
        ));
    }
    if tool_role(&role) || kind.as_deref() == Some("tool_result") {
        let error = match row.get_ref(4)? {
            ValueRef::Integer(1) => Some(true),
            ValueRef::Integer(0) => Some(false),
            _ => None,
        };
        let output = row.get::<_, Option<String>>(5)?;
        let text = match output {
            Some(ref text) if !text.is_empty() => output,
            _ => row.get::<_, Option<String>>(1)?.or(output),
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
