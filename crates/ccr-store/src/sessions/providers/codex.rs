//! Codex 会话投影；不把事件镜像当作独立的第二轮对话。
use super::*;
use serde::de::{DeserializeSeed, Error as _, IgnoredAny, MapAccess, Visitor};
use std::{cell::Cell, collections::HashMap};

// serde_json 的流式 deserialize_option 在 visit_some 前预读值的首字节。
// 只观察这次预读，不消费或回放输入；分词、转义、跳过和完整性检查均由 serde_json 完成。
struct HeaderInput<'a, R> {
    input: R,
    preview: &'a Cell<Option<u8>>,
}

impl<R: Read> Read for HeaderInput<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.input.read(buf)?;
        if self.preview.get().is_none() {
            self.preview
                .set(buf[..n].iter().copied().find(|b| !b.is_ascii_whitespace()));
        }
        Ok(n)
    }
}

#[derive(Clone, Copy)]
enum HeaderPart {
    Root,
    Identity,
    Markers,
}

// serde_json 仍会在解码缓冲区存放整个键；只识别字段，不再复制未知键。
#[derive(Deserialize)]
#[serde(field_identifier, rename_all = "lowercase")]
enum HeaderField {
    Role,
    Type,
    Id,
    Payload,
    Message,
    Session,
    #[serde(other)]
    Other,
}

struct Header<'a> {
    part: HeaderPart,
    preview: &'a Cell<Option<u8>>,
}

impl<'de> DeserializeSeed<'de> for Header<'_> {
    type Value = Value;

    fn deserialize<D: serde::Deserializer<'de>>(
        self,
        de: D,
    ) -> std::result::Result<Value, D::Error> {
        self.preview.set(None);
        de.deserialize_option(self)
    }
}

impl<'de> Visitor<'de> for Header<'_> {
    type Value = Value;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("rollout header object")
    }

    fn visit_none<E>(self) -> std::result::Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_some<D: serde::Deserializer<'de>>(
        self,
        de: D,
    ) -> std::result::Result<Value, D::Error> {
        match self.preview.get() {
            Some(b'{') => de.deserialize_map(self),
            Some(_) => IgnoredAny::deserialize(de).map(|_| Value::Null),
            // 如果读入器不再提供该预读，不得绕过私有标记检查。
            None => Err(D::Error::custom("missing header lookahead")),
        }
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> std::result::Result<Value, M::Error> {
        use HeaderField as F;
        use HeaderPart::*;
        let mut projected = serde_json::Map::new();
        while let Some(key) = map.next_key::<F>()? {
            let child = |part| Header {
                part,
                preview: self.preview,
            };
            let (key, field) = match (self.part, key) {
                (_, F::Role) => ("role", Value::from(map.next_value::<Option<String>>()?)),
                (_, F::Type) => ("type", Value::from(map.next_value::<Option<String>>()?)),
                (Identity, F::Id) => ("id", Value::String(map.next_value()?)),
                (Root, F::Payload) => ("payload", map.next_value_seed(child(Identity))?),
                (Root, F::Session) => ("session", map.next_value_seed(child(Markers))?),
                // 仅递归投影信封标记，正文和无关大字段仍流式跳过。
                (_, F::Message) => ("message", map.next_value_seed(child(Markers))?),
                (_, F::Payload) => ("payload", map.next_value_seed(child(Markers))?),
                _ => {
                    map.next_value::<IgnoredAny>()?;
                    continue;
                }
            };
            if projected.insert(key.to_owned(), field).is_some() {
                return Err(M::Error::custom("duplicate header field"));
            }
        }
        Ok(Value::Object(projected))
    }
}

fn leading_header(file: File) -> std::io::Result<Option<Value>> {
    let mut reader = BufReader::new(file);
    // 先跳过空白，再限定到该物理行，不能把截断后恰好完整的 JSON 前缀当作可信 ID。
    loop {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            return Ok(None);
        }
        let n = buf
            .iter()
            .take_while(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
            .count();
        if n == 0 {
            if buf[0] != b'{' {
                return Ok(None);
            }
            break;
        }
        reader.consume(n);
    }
    let Some(size) = utf8_line_size(&mut reader)? else {
        return Ok(None);
    };
    reader.seek_relative(-i64::try_from(size).map_err(std::io::Error::other)?)?;
    parse_header(reader.take(size as u64))
}

// IgnoredAny 跳过的字符串不保证是 UTF-8。定位行尾时核实原始字节，跨块只保留残缺码点。
fn utf8_line_size(reader: &mut impl BufRead) -> std::io::Result<Option<usize>> {
    const CHUNK: usize = 8192;
    let mut buf = Vec::with_capacity(CHUNK + 3);
    let mut size = 0;
    loop {
        let n = reader
            .by_ref()
            .take(CHUNK as u64)
            .read_until(b'\n', &mut buf)?;
        size += n;
        let end = n == 0 || buf.last() == Some(&b'\n');
        match std::str::from_utf8(&buf) {
            Ok(_) if end => break,
            Ok(_) => buf.clear(),
            Err(e) if !end && e.error_len().is_none() => {
                buf.drain(..e.valid_up_to());
            }
            Err(_) => return Ok(None),
        }
    }
    Ok(Some(size))
}

fn parse_header(input: impl Read) -> std::io::Result<Option<Value>> {
    let preview = Cell::new(None);
    let mut de = serde_json::Deserializer::from_reader(HeaderInput {
        input,
        preview: &preview,
    });
    let header = Header {
        part: HeaderPart::Root,
        preview: &preview,
    };
    match header
        .deserialize(&mut de)
        .and_then(|value| de.end().map(|()| value))
    {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.is_io() => Err(error.into()),
        Err(_) => Ok(None),
    }
}

#[derive(Default)]
struct NameIndex {
    titles: HashMap<String, String>,
    incomplete: bool,
}

pub(super) struct Names {
    home: PathBuf,
    by_id: std::sync::OnceLock<Option<NameIndex>>,
    pub(super) revision: String,
}

impl std::fmt::Debug for Names {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Names").finish_non_exhaustive()
    }
}

impl Names {
    pub(super) fn read(home: &Path) -> Result<Option<Self>> {
        let index = home.join("session_index.jsonl");
        if !owned::checked(home, &index, false)? {
            return Ok(None);
        }
        let mut revision = String::new();
        append_stat(&mut revision, &index)?;
        Ok(Some(Self {
            home: home.to_owned(),
            by_id: Default::default(),
            revision,
        }))
    }

    fn load(&self) -> Result<NameIndex> {
        let index = self.home.join("session_index.jsonl");
        if !owned::checked(&self.home, &index, false)? {
            return Err(owned::invalid());
        }
        const MAX_LINE_BYTES: usize = 1024 * 1024;
        let mut by_id = NameIndex::default();
        let mut reader = BufReader::new(File::open(index).map_err(CcrError::IoError)?);
        let mut line = Vec::new();
        loop {
            line.clear();
            if reader
                .by_ref()
                .take((MAX_LINE_BYTES + 1) as u64)
                .read_until(b'\n', &mut line)
                .map_err(CcrError::IoError)?
                == 0
            {
                break;
            }
            if line.len() > MAX_LINE_BYTES && !line.ends_with(b"\n") {
                // 不缓存超长行的余段，也不能把余段误当成下一条命名。
                reader.skip_until(b'\n').map_err(CcrError::IoError)?;
                by_id.incomplete = true;
                continue;
            }
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            // 未完成的命名索引不能证明某个会话未命名，保留旧标题并等待下次刷新。
            let Ok(value) = serde_json::from_slice::<Value>(&line) else {
                by_id.incomplete = true;
                continue;
            };
            if titles::visible(&value)
                && let Some(id) = value["id"].as_str().filter(|id| valid_member_id(id))
                && let Some(name) = value["thread_name"].as_str().and_then(titles::explicit)
            {
                by_id.titles.insert(id.to_owned(), name);
            }
        }
        Ok(by_id)
    }

    pub(super) fn title(&self, source: &AgentSessionSourceRef) -> Result<Option<&str>> {
        if source.root.parent() != Some(self.home.as_path())
            || !owned::checked(&self.home, &source.physical_path, false)?
        {
            return Err(owned::invalid());
        }
        // 只信任 rollout 首条 session_meta 的明确 ID，不从文件名、正文或其它事件猜测。
        let file = File::open(&source.physical_path).map_err(CcrError::IoError)?;
        if let Some(header) = leading_header(file).map_err(CcrError::IoError)? {
            if header["type"] != "session_meta" || !titles::visible(&header) {
                return Ok(None);
            }
            let Some(id) = header["payload"]["id"]
                .as_str()
                .filter(|id| valid_member_id(id))
            else {
                return Ok(None);
            };
            // 未变化容器不读索引正文；同轮需要比较的成员共享一次解析，包括失败结果。
            let names = self
                .by_id
                .get_or_init(|| self.load().ok())
                .as_ref()
                .ok_or_else(owned::invalid)?;
            let title = names.titles.get(id).map(String::as_str);
            if names.incomplete && title.is_none() {
                return Err(owned::invalid());
            }
            return Ok(title);
        }
        Ok(None)
    }
}

// 首次有效事件才需要回退候选；正式发言一旦出现，就同时排除过去和将来的镜像。
pub(super) enum Selection<T> {
    Undecided,
    WithEvents(T),
    Transcript,
}

impl<T: Clone> Selection<T> {
    pub(super) fn accepts_events(&self) -> bool {
        !matches!(self, Self::Transcript)
    }

    pub(super) fn fallback_for_event(&mut self, ordinary: &T) -> Option<&mut T> {
        if matches!(self, Self::Undecided) {
            *self = Self::WithEvents(ordinary.clone());
        }
        self.fallback()
    }

    // 只核对已投影的普通消息；空壳、私密记录、调用和独立返回都不能证明有发言。
    pub(super) fn fallback_for_ordinary(
        &mut self,
        message: &AgentSessionMessage,
    ) -> Option<&mut T> {
        if matches!(message.role.as_str(), "user" | "assistant") {
            *self = Self::Transcript;
        }
        self.fallback()
    }

    fn fallback(&mut self) -> Option<&mut T> {
        match self {
            Self::WithEvents(target) => Some(target),
            _ => None,
        }
    }

    pub(super) fn finish(self, ordinary: T) -> T {
        match self {
            Self::WithEvents(target) => target,
            _ => ordinary,
        }
    }
}

pub(super) fn summary(source: &AgentSessionSourceRef) -> Result<SummaryMessages> {
    let mut ordinary = SummaryCounts::default();
    let mut selection = Selection::Undecided;
    let mut metadata = titles::JsonlMetadata::default();
    let mut first_request = None;
    for value in read_jsonl_values(source, &mut ordinary.degraded)? {
        let is_event = value["type"] == "event_msg";
        if is_event && !selection.accepts_events() && first_request.is_some() {
            // 已有首问的镜像只需核对元数据；仅旧标题需要再确认发言人。
            metadata.record_unprojected(&value, AgentSessionAgentId::Codex);
            continue;
        }
        let selected = if is_event {
            event(&value).map(SelectedMessage::single)
        } else {
            selected_message(&value, AgentSessionAgentId::Codex)
        };
        metadata.record(&value, AgentSessionAgentId::Codex, || {
            selected.as_ref().map(|message| message.user_speech)
        });
        let Some(SelectedMessage { mut message, .. }) = selected else {
            continue;
        };
        // 首问按源顺序独立取证，镜像也可以提供标题，但不能贡献计数或时间。
        first_request = first_request.or(message.request_title.take());
        if is_event {
            if let Some(fallback) = selection.fallback_for_event(&ordinary) {
                fallback.record(&message);
            }
        } else {
            if let Some(fallback) = selection.fallback_for_ordinary(&message) {
                fallback.record(&message);
            }
            ordinary.record(&message);
        }
    }
    let (name, cwd) = metadata.finish();
    Ok(SummaryMessages {
        retained: Vec::new(),
        overflow: selection.finish(ordinary),
        title: name.or(first_request),
        cwd,
    })
}

pub(super) fn event(value: &Value) -> Option<AgentSessionMessage> {
    if value["type"] != "event_msg" || private_message(value) || is_call(value) {
        return None;
    }
    // 与普通消息选择同一分支；只有缺少显式发言人时才按事件类型推断。
    let payload = message_child(value)?;
    if is_call(payload) {
        return None;
    }
    let implied = match payload["type"].as_str()? {
        "user_message" => "user",
        "agent_message" => "assistant",
        _ => return None,
    };
    let role = explicit_role(payload)
        .or_else(|| explicit_role(value))
        .unwrap_or(implied);
    if tool_role(role) {
        return None;
    }
    display_message(
        role,
        payload["message"].as_str()?.to_owned(),
        None,
        message_timestamp(value, payload),
    )
}
