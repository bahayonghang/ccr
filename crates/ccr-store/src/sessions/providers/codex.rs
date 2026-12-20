//! Codex 会话投影；不把事件镜像当作独立的第二轮对话。
use super::*;

pub(super) fn transcript(value: &Value) -> bool {
    value["type"] != "event_msg"
        && normalize_message(value, AgentSessionAgentId::Codex)
            .is_some_and(|message| matches!(message.role.as_str(), "user" | "assistant"))
}

// 即使镜像出现在第一条消息之前，翻旧页也必须和整段摘要使用相同的序号。
pub(super) fn events_only(path: &Path) -> Result<bool> {
    let file = File::open(path).map_err(CcrError::IoError)?;
    for line in BufReader::new(file).lines() {
        let line = match line {
            Ok(line) => line,
            Err(error) if error.kind() == std::io::ErrorKind::InvalidData => continue,
            Err(error) => return Err(CcrError::IoError(error)),
        };
        if serde_json::from_str::<Value>(&line).is_ok_and(|value| transcript(&value)) {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn event(value: &Value) -> Option<AgentSessionMessage> {
    if value["type"] != "event_msg" {
        return None;
    }
    let payload = &value["payload"];
    let role = match payload["type"].as_str()? {
        "user_message" => "user",
        "agent_message" => "assistant",
        _ => return None,
    };
    display_message(
        role,
        payload["message"].as_str()?.to_owned(),
        None,
        message_timestamp(value, payload),
    )
}
