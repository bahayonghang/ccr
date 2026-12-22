use super::{
    AgentSessionAgentId, call_or_tool, codex, message_layers, private_event, private_marker,
};
use serde_json::Value;

const OPEN: &str = "<INSTRUCTIONS>";
const CLOSE: &str = "</INSTRUCTIONS>";

// 只把未被反引号单独引用的标签当作指令边界，按原文顺序扫描。
fn instruction_tags(text: &str) -> impl Iterator<Item = (usize, &'static str)> + '_ {
    text.match_indices('<').filter_map(|(at, _)| {
        let tag = [OPEN, CLOSE]
            .into_iter()
            .find(|tag| text[at..].starts_with(tag))?;
        let quoted = text[..at].ends_with('`') && text[at + tag.len()..].starts_with('`');
        (!quoted).then_some((at, tag))
    })
}

fn after_instructions(content: &str) -> Option<&str> {
    let mut depth = 0usize;
    for (at, tag) in instruction_tags(content) {
        if tag == OPEN {
            depth += 1;
        } else {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                return Some(&content[at + tag.len()..]);
            }
        }
    }
    None
}

fn instructions_header(line: &str, rest: &str) -> bool {
    if line == "# AGENTS.md instructions" {
        return true;
    }
    let Some(path) = line.strip_prefix("# AGENTS.md instructions for ") else {
        return false;
    };
    // 问句后可能还有补充要求；Windows 扩展路径前缀里的问号不是问句。
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    rest.starts_with(OPEN)
        || (!path.contains(['?', '？'])
            && (path.starts_with(['/', '\\', '~', '.'])
                || matches!(path.as_bytes(), [_, b':', b'/' | b'\\', ..])
                || !path.contains(char::is_whitespace)))
}

fn question_after_path(rest: &str) -> bool {
    let Some(next) = rest.lines().next() else {
        return false;
    };
    // 工单号不是 Markdown 标题。问句可以引用标签，但不能从完整或残缺的指令块中取标题。
    if next.starts_with('<')
        || next
            .strip_prefix('#')
            .is_some_and(|tail| !tail.starts_with(|c: char| c.is_ascii_digit()))
        || !next.contains(['?', '？'])
    {
        return false;
    }
    let mut opened = false;
    for line in rest.lines() {
        for (at, tag) in instruction_tags(line) {
            if tag == CLOSE {
                if opened {
                    return false;
                }
                continue;
            }
            // 句中引用的标签后须紧跟问号，问号后可有补充；仍扫描后续标签以排除完整块。
            if line[..at].trim().is_empty()
                || !line[at + tag.len()..].trim_start().starts_with(['?', '？'])
            {
                return false;
            }
            opened = true;
        }
    }
    true
}

/// Return the first usable title line, excluding recognized startup context.
pub fn session_title_line(mut content: &str) -> Option<&str> {
    const REQUEST: &str = "## My request for Codex:";
    const BLOCKS: &[(&str, &str)] = &[
        ("<user_instructions>", "</user_instructions>"),
        ("<environment_context>", "</environment_context>"),
        ("<turn_aborted>", "</turn_aborted>"),
        ("<ide_opened_file>", "</ide_opened_file>"),
    ];
    loop {
        content = content.trim_start();
        let line = content.lines().next()?.trim_end();
        let rest = content[line.len()..].trim_start();
        if instructions_header(line, rest) {
            // 路径独占首行时只接受紧随其后的明确问句，不把无标记的模板余文当标题。
            if !rest.starts_with(OPEN)
                && (!line.starts_with("# AGENTS.md instructions for ")
                    || !question_after_path(rest))
            {
                return None;
            }
            content = rest;
        } else if content.starts_with(OPEN) {
            content = after_instructions(content)?;
        } else if let Some((_, end)) = BLOCKS.iter().find(|(start, _)| content.starts_with(start)) {
            content = content.split_once(end)?.1;
        } else if line == "# Context from my IDE setup:" {
            while content.lines().next()?.trim() != REQUEST {
                content = content.split_once('\n')?.1;
            }
        } else if line == REQUEST {
            content = rest;
        } else {
            return Some(line);
        }
    }
}

/// Project the same searchable title for cached and newly indexed sessions.
pub fn archive_title(archive_id: &str, title: Option<&str>) -> String {
    title
        .and_then(session_title_line)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("#{}", &blake3::hash(archive_id.as_bytes()).to_hex()[..10]))
}

pub(super) fn request(content: &str) -> Option<String> {
    const LIMIT: usize = 120;
    let line = session_title_line(content)?;
    let mut chars = line.chars();
    let title: String = chars.by_ref().take(LIMIT).collect();
    // 只有完整首行已判定为请求时才保留被截掉的问号，不能放宽旧模板的过滤。
    if instructions_header(title.trim_end(), "")
        && let Some(mark) = chars.find(|c| matches!(c, '?' | '？'))
    {
        let prefix: String = title.chars().take(LIMIT - 2).collect();
        return Some(format!("{prefix}…{mark}"));
    }
    Some(title)
}

// 跨块模板只在用户正文内拼接，独立于展示预算。超长首块直接借用原文取短标题。
#[derive(Default)]
pub(super) enum UserProse {
    #[default]
    Empty,
    Fragments(String),
    Resolved(Option<String>),
}

impl UserProse {
    pub(super) fn push(&mut self, mut text: &str) {
        if matches!(self, Self::Empty) {
            text = text.trim_start();
            if text.is_empty() {
                return;
            }
            if text.len() >= super::MAX_MESSAGE_BYTES {
                *self = Self::Resolved(request(text));
                return;
            }
            *self = Self::Fragments(String::new());
        }
        if let Self::Fragments(prose) = self {
            let mut clipped = false;
            super::append_bounded_text(prose, text, &mut clipped);
            if clipped {
                *self = Self::Resolved(request(prose));
            }
        }
    }

    pub(super) fn title(self) -> Option<String> {
        match self {
            Self::Empty => None,
            Self::Fragments(prose) => request(&prose),
            Self::Resolved(title) => title,
        }
    }
}

fn rejected(layer: &Value) -> bool {
    private_event(layer) || call_or_tool(layer)
}

// session_meta 可提供标题但不是正文；其角色与子记录仍须通过同一隐私检查。
pub(super) fn visible(value: &Value) -> bool {
    // 会话头的载荷独立提供 ID 和目录，即使另有 message 也要核对。
    let header = value["type"] == "session_meta";
    (header || !private_marker(&value["type"]))
        && !private_marker(&value["role"])
        && !call_or_tool(value)
        && !message_layers(value).skip(1).any(rejected)
        && !(header
            && value["message"].is_object()
            && message_layers(&value["payload"]).any(rejected))
        && !message_layers(&value["session"]).any(rejected)
}

pub(super) fn explicit(content: &str) -> Option<String> {
    session_title_line(content).map(str::to_owned)
}

// 独立命名取最后一次，旧消息附带的标题与目录各取首个；一次判定只读同一条选中链。
#[derive(Default)]
pub(super) struct JsonlMetadata {
    named: Option<String>,
    attached: Option<String>,
    cwd: Option<String>,
}

impl JsonlMetadata {
    pub(super) fn record_unprojected(&mut self, value: &Value, agent: AgentSessionAgentId) {
        self.record(value, agent, || {
            if value["type"] == "event_msg" {
                codex::event(value).map(|message| message.role == "user")
            } else {
                super::selected_message(value, agent).map(|message| message.user_speech)
            }
        });
    }

    pub(super) fn record(
        &mut self,
        value: &Value,
        agent: AgentSessionAgentId,
        user_speech: impl FnOnce() -> Option<bool>,
    ) {
        let session_title = || value["session"]["title"].as_str().and_then(explicit);
        if agent == AgentSessionAgentId::Kimi
            && let Some(event) = super::kimi_event(value)
        {
            // 只在确有候选时复用专属正文投影。调用事件不提供搜索字段。
            if matches!(event, super::KimiEvent::Call(_))
                || call_or_tool(value)
                || message_layers(&value["session"]).any(rejected)
                || ![value, &value["session"]]
                    .into_iter()
                    .any(|v| v["title"].is_string() || v["cwd"].is_string())
            {
                return;
            }
            let Some(message) = event.project(value) else {
                return;
            };
            if self.attached.is_none() {
                self.attached = session_title().or_else(|| {
                    value["title"]
                        .as_str()
                        .filter(|_| message.user_speech)
                        .and_then(explicit)
                });
            }
        } else if visible(value) {
            if let Some(name) = metadata(value) {
                self.named = Some(name);
            }
            if self.attached.is_none() && self.named.is_none() {
                self.attached =
                    session_title().or_else(|| legacy_message_title(value, user_speech));
            }
        } else {
            return;
        }
        if self.cwd.is_none() {
            self.cwd = directory(value, agent);
        }
    }

    pub(super) fn finish(self) -> (Option<String>, Option<String>) {
        (self.named.or(self.attached), self.cwd)
    }
}

pub(super) fn jsonl(
    values: &[Value],
    agent: AgentSessionAgentId,
) -> (Option<String>, Option<String>) {
    let mut metadata = JsonlMetadata::default();
    for value in values {
        metadata.record_unprojected(value, agent);
    }
    metadata.finish()
}

fn directory(value: &Value, agent: AgentSessionAgentId) -> Option<String> {
    if agent == AgentSessionAgentId::Codex
        && value["type"] == "session_meta"
        && let Some(cwd) = super::nonblank(&value["payload"]["cwd"])
    {
        return Some(cwd);
    }
    super::nonblank(&value["cwd"]).or_else(|| super::nonblank(&value["session"]["cwd"]))
}

fn legacy_message_title(
    value: &Value,
    user_speech: impl FnOnce() -> Option<bool>,
) -> Option<String> {
    let title = value.get("title")?.as_str()?;
    if value["type"] != "user" && !message_layers(value).any(|layer| layer["role"] == "user") {
        return None;
    }
    // 有正文时核实实际发言人；只有不带正文的旧命名才单独核对身份。
    let user = if let Some(user) = user_speech() {
        user
    } else if value["type"] == "event_msg" {
        return None;
    } else {
        let mut user = value["type"] == "user";
        for layer in message_layers(value) {
            if super::message_content(value, layer, "user").is_some() {
                return None;
            }
            match super::message_kind(layer)? {
                super::MessageKind::Speaker(role) => user = role == "user",
                super::MessageKind::Wrapper => {}
                _ => return None,
            }
        }
        user
    };
    if user { explicit(title) } else { None }
}

pub(super) fn metadata(value: &Value) -> Option<String> {
    let specific = match value.get("type").and_then(Value::as_str) {
        Some("session_meta") => value.pointer("/payload/title"),
        Some("custom-title") => value.get("customTitle"),
        Some("session_info") => value.get("name"),
        Some("session") => None,
        Some("event_msg") => return None,
        // 正文识别出的发言人和消息包装不能凭顶层 title 冒充会话改名。
        Some(_) if super::message_kind(value).is_some() => return None,
        _ if value.get("role").is_some() || super::message_child(value).is_some() => return None,
        _ => None,
    };
    [
        specific,
        value.get("title"),
        value.pointer("/session/title"),
    ]
    .into_iter()
    .flatten()
    .find_map(|field| explicit(field.as_str()?))
}
