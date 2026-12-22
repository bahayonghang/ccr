//! 两种存储只交付已核对归属的消息头和片段；可见消息共用同一个组装和分页流程。
use super::*;
use rusqlite::types::ValueRef;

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

enum RecordKind<'a> {
    Header,
    Part { message_id: &'a str },
}

// 无法定位或无法解码的片段可跳过；消息头损坏时保留键，按 JSON null 恢复。
// 归属冲突和底层读取失败只走 Err，不能混入上述两类可恢复的记录。
struct Record<'a> {
    id: &'a str,
    data: Value,
}

impl<'a> Record<'a> {
    fn checked(id: &'a str, data: Value, session: &str, kind: RecordKind<'_>) -> Result<Self> {
        owned::verify_id(&data, "id", id)?;
        owned::verify_id(&data, "sessionID", session)?;
        if let RecordKind::Part { message_id } = kind {
            owned::verify_id(&data, "messageID", message_id)?;
        }
        Ok(Self { id, data })
    }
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

// 片段按存储顺序逐个读入；读取失败时不交付半条消息，过滤掉的消息不占序号。
fn assemble(
    window: &mut BoundedMessageWindow,
    record: Option<Record<'_>>,
    timestamp: Option<DateTime<Utc>>,
    read_parts: impl FnOnce(&str, &mut Message<'_>) -> Result<()>,
) -> Result<bool> {
    let Some(record) = record else {
        window.degraded = true;
        return Ok(window.wants_more());
    };
    let header = &record.data;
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
    read_parts(record.id, &mut message)?;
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

impl Message<'_> {
    fn accept(&mut self, record: Option<Record<'_>>) {
        let Some(mut part) = record.map(|r| r.data).filter(Value::is_object) else {
            self.degraded = true;
            return;
        };
        // 私密头仍核对每个片段的归属，但不展开正文。
        if matches!(self.projection, Projection::Private) {
            return;
        }
        self.check_block(&mut part);
        if let Projection::Content(kind) = self.projection {
            self.body.visit(&part, kind);
        } else if self.body.call_name.is_none() && is_call(&part) && !private_event(&part) {
            // 调用头下所有片段都要核验，但只有调用片段能补名。
            self.body.call_name = call_name(&part);
        }
    }

    // 只清空损坏的分支，保留兄弟片段和数组位置；全被过滤的数组不是显式空返回。
    fn discard(&mut self, field: &mut Value) {
        self.degraded = true;
        *field = Value::Null;
    }

    // 各字段只按块自身的格式核验一次，不受正文选取、裁剪或调用名是否已知影响。
    fn check_block(&mut self, part: &mut Value) {
        match part {
            Value::String(_) => return,
            Value::Array(items) => {
                for item in items {
                    self.check_block(item);
                }
                return;
            }
            Value::Object(_) if private_event(part) => return,
            Value::Object(_) => {}
            _ => return self.discard(part),
        }
        let kind = type_field(part);
        if matches!(kind, TypeField::Invalid) || (text_block(part) && !part["text"].is_string()) {
            // 损坏的文本块整体跳过，不能改读其 content 或借用其调用名。
            return self.discard(part);
        }
        let class = message_kind(part);
        let legacy = matches!(kind, TypeField::Untyped);
        if legacy || matches!(class, Some(MessageKind::Result)) {
            // 旧格式的身份和字段完整度分开核实，调用名不能替损坏的字段背书。
            if legacy
                && !matches!(class, Some(MessageKind::Result | MessageKind::Call))
                && !["text", "content", "output"]
                    .iter()
                    .any(|key| part.get(key).is_some())
                && explicit_tool_name(part).is_none()
            {
                return self.discard(part);
            }
            self.check_text(part);
            for key in ["content", "output"] {
                if let Some(field) = part.get_mut(key) {
                    self.check_block(field);
                }
            }
            return;
        }
        match class {
            Some(MessageKind::Tool) => self.check_state(part),
            Some(MessageKind::Wrapper) if text_block(part) => {}
            Some(MessageKind::Speaker(_) | MessageKind::Wrapper) => {
                if let Some(content) = part.get_mut("content") {
                    self.check_block(content);
                } else {
                    self.check_text(part);
                }
            }
            _ => {}
        }
    }

    // 具名工具只认状态里的输出；调用、步骤和私有状态不授权展开其他字段。
    fn check_state(&mut self, part: &mut Value) {
        let Some(state) = part.get_mut("state") else {
            return;
        };
        if private_event(state) {
            return;
        }
        if matches!(type_field(state), TypeField::Invalid) {
            // 状态不再提供输出或错误，但保留已核实的外层调用名。
            return self.discard(state);
        }
        if matches!(
            message_kind(state),
            Some(MessageKind::Wrapper | MessageKind::Result | MessageKind::Speaker(_))
        ) && let Some(output) = state.get_mut("output").filter(|v| !v.is_null())
        {
            self.check_block(output);
        }
    }

    fn check_text(&mut self, part: &mut Value) {
        if let Some(text) = part.get_mut("text")
            && !text.is_string()
        {
            // 只有 content 可嵌套；坏的 text 回退不能成为可搜索的请求。
            self.discard(text);
        }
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
    let member = owned::identifier(&source.physical_path)?;
    owned::bundle(source, |message, parts| {
        let header = Record::checked(
            owned::identifier(message)?,
            read_companion(message)?.unwrap_or(Value::Null),
            member,
            RecordKind::Header,
        )?;
        let timestamp = json_timestamp(&header.data["time"]["created"]);
        assemble(window, Some(header), timestamp, |message_id, assembly| {
            for part_path in parts {
                // 路径已核验；只有坏 JSON 跳过标识核对，合法的 JSON null 也必须核对。
                let part = match read_companion(part_path)? {
                    Some(data) => Some(Record::checked(
                        owned::identifier(part_path)?,
                        data,
                        member,
                        RecordKind::Part { message_id },
                    )?),
                    None => None,
                };
                assembly.accept(part);
            }
            Ok(())
        })
    })
}

// 只在成功取行后解码列值。主键必须是文本，不能用载荷中的 id 代替。
// 消息头还接受可解码的 BLOB，以免绕过归属和可见性核验；片段仍按文本列读取。
fn sqlite_record<'a>(
    key: ValueRef<'a>,
    payload: ValueRef<'_>,
    member: &str,
    kind: RecordKind<'_>,
) -> Result<Option<Record<'a>>> {
    let Ok(id) = key.as_str() else {
        return Ok(None);
    };
    let bytes = match payload {
        ValueRef::Text(bytes) => Some(bytes),
        ValueRef::Blob(bytes) if matches!(kind, RecordKind::Header) => Some(bytes),
        _ => None,
    };
    let data = bytes.and_then(|bytes| serde_json::from_slice(bytes).ok());
    Record::checked(id, data.unwrap_or(Value::Null), member, kind).map(Some)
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
        let header = sqlite_record(
            row.get_ref(0).map_err(|_| message_error())?,
            row.get_ref(1).map_err(|_| message_error())?,
            member,
            RecordKind::Header,
        )?;
        let created = ClockUnit::Auto.sqlite(row.get_ref(2).map_err(|_| message_error())?);
        let more = assemble(window, header, created, |message_id, assembly| {
            let mut part_rows = part_stmt
                .query(params![member, message_id])
                .map_err(|_| part_error())?;
            while let Some(part_row) = part_rows.next().map_err(|_| part_error())? {
                assembly.accept(sqlite_record(
                    part_row.get_ref(0).map_err(|_| part_error())?,
                    part_row.get_ref(1).map_err(|_| part_error())?,
                    member,
                    RecordKind::Part { message_id },
                )?);
            }
            Ok(())
        })?;
        if !more {
            break;
        }
    }
    Ok(())
}
