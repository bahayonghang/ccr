//! 两种存储只交付已核对归属的消息头和片段；可见消息共用同一个组装和分页流程。
use super::*;

pub(super) fn read_page(
    source: &AgentSessionSourceRef,
    before: Option<u32>,
    limit: usize,
) -> Result<BoundedProviderPage> {
    let mut window = BoundedMessageWindow::new(source, before, limit);
    if source.kind == AgentSessionSourceKind::SqliteMember {
        read_sqlite(
            &source.physical_path,
            source.member_id.as_deref().unwrap_or_default(),
            &mut window,
        )?;
    } else {
        read_bundle(source, &mut window)?;
    }
    Ok(window.finish())
}

enum Projection<'a> {
    Private,
    Call,
    Content(ContentKind<'a>),
}

struct Message<'a> {
    projection: Projection<'a>,
    body: MessageParts,
    degraded: bool,
}

impl Message<'_> {
    fn accept(&mut self, mut part: Value) {
        if !part.is_object() {
            self.degraded = true;
            return;
        }
        // 私密头仍核对每个片段的归属，但不展开正文。
        if matches!(self.projection, Projection::Private) {
            return;
        }
        check_block(&mut part, &mut self.degraded);
        if let Projection::Content(kind) = self.projection {
            self.body.visit(&part, kind);
        } else if self.body.call_name.is_none() && is_call(&part) && !private_event(&part) {
            // 调用头下所有片段都要核验，但只有调用片段能补名。
            self.body.call_name = call_name(&part);
        }
    }
}

// 片段按存储顺序逐个读入；读取失败时不交付半条消息，过滤掉的消息不占序号。
fn assemble(
    window: &mut BoundedMessageWindow,
    header: &Value,
    timestamp: Option<DateTime<Utc>>,
    read_parts: impl FnOnce(&mut Message<'_>) -> Result<()>,
) -> Result<bool> {
    let mut degraded = !header.is_object();
    let author = match header["role"].as_str() {
        Some(role) if role.trim().is_empty() => {
            degraded = true;
            None
        }
        role => role,
    };
    let role = author.unwrap_or("unknown");
    let projection = if private_event(header) {
        Projection::Private
    } else if is_call(header) {
        Projection::Call
    } else if tool_role(role) {
        Projection::Content(ContentKind::ToolMessage(header))
    } else {
        Projection::Content(ContentKind::Prose(role, AgentSessionAgentId::OpenCode))
    };
    let mut message = Message {
        projection,
        body: MessageParts {
            opencode_parts: true,
            ..Default::default()
        },
        degraded,
    };
    read_parts(&mut message)?;
    window.degraded |= message.degraded;
    // 未核实的作者不能由片段自行确认，也不能据此提供首问。
    if author.is_none() {
        message.body.user_prose = titles::UserProse::Empty;
    }
    Ok(message
        .body
        .finish(role.to_owned(), header, timestamp)
        .is_none_or(|message| window.push(message)))
}

// 两种存储核对归属后，在已解码的片段上单独核验一次。每个子字段只走一条分支，
// 不依赖正文的选取、裁剪或调用名是否已知，也不把坏块改成能证明返回的空数组。
fn check_block(part: &mut Value, degraded: &mut bool) {
    match part {
        Value::String(_) => return,
        Value::Array(items) => {
            for item in items {
                check_block(item, degraded);
            }
            return;
        }
        Value::Object(_) => {}
        _ => {
            *degraded = true;
            return;
        }
    }
    if private_event(part) {
        return;
    }
    if text_block(part) && !part["text"].is_string() {
        // 损坏的文本块整体跳过，不能改读其 content。
        *degraded = true;
        *part = Value::Null;
        return;
    }
    check_fields(part, degraded);
}

// 只按块自身的格式核验字段，不用外层是否允许展示正文来判断完整度。
fn check_fields(part: &mut Value, degraded: &mut bool) {
    let kind = type_field(part);
    if matches!(kind, TypeField::Invalid) {
        *degraded = true;
        *part = Value::Null;
        return;
    }
    let class = message_kind(part);
    let legacy = matches!(kind, TypeField::Untyped);
    if legacy || matches!(class, Some(MessageKind::Result)) {
        if legacy {
            let tool = matches!(class, Some(MessageKind::Result | MessageKind::Call));
            check_legacy(part, tool, degraded);
        }
        check_text(part, degraded);
        for key in ["content", "output"] {
            if let Some(field) = part.get_mut(key) {
                check_block(field, degraded);
            }
        }
        return;
    }
    match class {
        Some(MessageKind::Tool) => check_state(part, degraded),
        Some(MessageKind::Wrapper) if text_block(part) => {}
        Some(MessageKind::Speaker(_) | MessageKind::Wrapper) => {
            if let Some(content) = part.get_mut("content") {
                check_block(content, degraded);
            } else {
                check_text(part, degraded);
            }
        }
        _ => {}
    }
}

// 旧格式的身份和字段完整度分开核实，调用名不能替损坏的字段背书。
fn check_legacy(part: &Value, tool: bool, degraded: &mut bool) {
    let supplied = ["text", "content", "output"]
        .iter()
        .any(|key| part.get(key).is_some());
    *degraded |= !tool && !supplied && explicit_tool_name(part).is_none();
}

// 具名工具只认状态里的输出；调用、步骤和私有状态不授权展开其他字段。
fn check_state(part: &mut Value, degraded: &mut bool) {
    let Some(state) = part.get_mut("state") else {
        return;
    };
    if state.is_object() && !private_event(state) && matches!(type_field(state), TypeField::Invalid)
    {
        // 损坏的 state 清空后再投影，确保不提供输出或结果错误标志，同时保留外层 type:tool 调用名。
        *degraded = true;
        *state = Value::Null;
        return;
    }
    if matches!(
        message_kind(state),
        Some(MessageKind::Wrapper | MessageKind::Result | MessageKind::Speaker(_))
    ) && let Some(output) = state.get_mut("output").filter(|v| !v.is_null())
    {
        check_block(output, degraded);
    }
}

fn check_text(part: &mut Value, degraded: &mut bool) {
    if let Some(text) = part.get_mut("text")
        && !text.is_string()
    {
        // 只有 content 可嵌套；坏的 text 回退不能成为可搜索的请求。
        *degraded = true;
        *text = Value::Null;
    }
}

// 只有已读到的坏 JSON 可以局部降级；底层读错必须让本次快照失败并保留重试机会。
fn read_companion(path: &Path) -> Result<Option<Value>> {
    let file = File::open(path).map_err(CcrError::IoError)?;
    match serde_json::from_reader(BufReader::new(SessionInput(file))) {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.is_io() => Err(CcrError::IoError(error.into())),
        Err(_) => Ok(None),
    }
}

fn read_bundle(source: &AgentSessionSourceRef, window: &mut BoundedMessageWindow) -> Result<()> {
    if !owned::checked(&source.root, &source.physical_path, false)? {
        return Err(owned::invalid());
    }
    let session: Value =
        serde_json::from_reader(File::open(&source.physical_path).map_err(CcrError::IoError)?)
            .map_err(|_| owned::invalid())?;
    owned::verify_owner(&session, "id", &source.physical_path)?;
    owned::bundle(source, |message, parts| {
        let header = read_companion(message)?.unwrap_or(Value::Null);
        owned::verify_owner(&header, "id", message)?;
        owned::verify_owner(&header, "sessionID", &source.physical_path)?;
        let timestamp = json_timestamp(&header["time"]["created"]);
        assemble(window, &header, timestamp, |assembly| {
            for part_path in parts {
                let Some(part) = read_companion(part_path)? else {
                    assembly.degraded = true;
                    continue;
                };
                owned::verify_owner(&part, "id", part_path)?;
                owned::verify_owner(&part, "sessionID", &source.physical_path)?;
                owned::verify_owner(&part, "messageID", message)?;
                assembly.accept(part);
            }
            Ok(())
        })
    })
}

fn read_sqlite(path: &Path, member: &str, window: &mut BoundedMessageWindow) -> Result<()> {
    let conn = open_sqlite_read_only(path)?;
    let message_error = || CcrError::DatabaseError("opencode message query failed".into());
    let part_error = || CcrError::DatabaseError("opencode part query failed".into());
    let mut message_stmt = conn
        .prepare(
            "SELECT id, data, time_created FROM message WHERE session_id = ?1 \
             ORDER BY time_created, id",
        )
        .map_err(|_| message_error())?;
    let mut rows = message_stmt.query([member]).map_err(|_| message_error())?;
    let mut part_stmt = conn
        .prepare(
            "SELECT id, data FROM part WHERE session_id = ?1 AND message_id = ?2 \
             ORDER BY time_created, id",
        )
        .map_err(|_| part_error())?;
    // 区分 SQLite 语句执行/行迭代故障与合法取行后的列值解码失败；前者必须上抛保留旧摘要。
    while let Some(row) = rows.next().map_err(|_| message_error())? {
        if !window.wants_more() {
            break;
        }
        let Ok(message_id) = row.get::<_, String>(0) else {
            window.degraded = true;
            continue;
        };
        // 头损坏时仍按主键验证独立 part；可解码的 BLOB 也须检查归属与私有类型。
        let header = row
            .get_ref(1)
            .map_err(|_| message_error())?
            .as_bytes()
            .ok()
            .and_then(|bytes| serde_json::from_slice(bytes).ok())
            .unwrap_or(Value::Null);
        let created = ClockUnit::Auto.sqlite(row.get_ref(2).map_err(|_| message_error())?);
        owned::verify_id(&header, "sessionID", member)?;
        owned::verify_id(&header, "id", &message_id)?;
        let more = assemble(window, &header, created, |assembly| {
            let mut part_rows = part_stmt
                .query(params![member, message_id])
                .map_err(|_| part_error())?;
            while let Some(part_row) = part_rows.next().map_err(|_| part_error())? {
                let (Ok(part_id), Ok(part)) =
                    (part_row.get::<_, String>(0), part_row.get::<_, String>(1))
                else {
                    assembly.degraded = true;
                    continue;
                };
                let part = serde_json::from_str(&part).unwrap_or(Value::Null);
                owned::verify_id(&part, "id", &part_id)?;
                owned::verify_id(&part, "sessionID", member)?;
                owned::verify_id(&part, "messageID", &message_id)?;
                assembly.accept(part);
            }
            Ok(())
        })?;
        if !more {
            break;
        }
    }
    Ok(())
}
