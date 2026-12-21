//! Codex 会话投影；不把事件镜像当作独立的第二轮对话。
use super::*;
use serde::de::{IgnoredAny, MapAccess, SeqAccess, Visitor, value::MapAccessDeserializer};
use std::collections::HashMap;

// rollout 首条元数据可带大段 base_instructions；仅反序列化身份和可见性所需字段。
#[derive(Deserialize, Serialize)]
struct RolloutHeader {
    #[serde(rename = "type")]
    kind: String,
    role: Option<String>,
    #[serde(deserialize_with = "header_object")]
    payload: Option<HeaderIdentity>,
    #[serde(default, deserialize_with = "header_object")]
    message: Option<HeaderMessage>,
    #[serde(default, deserialize_with = "header_object")]
    session: Option<Markers>,
}

#[derive(Deserialize, Serialize)]
struct HeaderIdentity {
    #[serde(rename = "type")]
    kind: Option<String>,
    role: Option<String>,
    id: String,
}

#[derive(Deserialize, Serialize)]
struct HeaderMessage {
    #[serde(rename = "type")]
    kind: Option<String>,
    role: Option<String>,
    #[serde(default, deserialize_with = "header_object")]
    payload: Option<Markers>,
}

#[derive(Deserialize, Serialize)]
struct Markers {
    #[serde(rename = "type")]
    kind: Option<String>,
    role: Option<String>,
}

// serde 结构体也接受位置数组。只向结构体转交原始对象，非对象不提供身份或私有标记。
// 不使用 untagged 或 flatten，以免为大段无关字段构造中间树。
fn header_object<'de, D, T>(de: D) -> std::result::Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct Object<T>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> Visitor<'de> for Object<T> {
        type Value = Option<T>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("rollout header field")
        }

        fn visit_map<M: MapAccess<'de>>(
            self,
            map: M,
        ) -> std::result::Result<Self::Value, M::Error> {
            T::deserialize(MapAccessDeserializer::new(map)).map(Some)
        }

        fn visit_seq<S: SeqAccess<'de>>(
            self,
            mut seq: S,
        ) -> std::result::Result<Self::Value, S::Error> {
            while seq.next_element::<IgnoredAny>()?.is_some() {}
            Ok(None)
        }

        fn visit_unit<E>(self) -> std::result::Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_str<E>(self, _: &str) -> std::result::Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_bool<E>(self, _: bool) -> std::result::Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_i64<E>(self, _: i64) -> std::result::Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_u64<E>(self, _: u64) -> std::result::Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_f64<E>(self, _: f64) -> std::result::Result<Self::Value, E> {
            Ok(None)
        }
    }
    de.deserialize_any(Object(std::marker::PhantomData))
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
    let size = reader.skip_until(b'\n')?;
    reader.seek_relative(-i64::try_from(size).map_err(std::io::Error::other)?)?;
    match serde_json::from_reader::<_, RolloutHeader>(reader.take(size as u64)) {
        Ok(header) => Ok(Some(serde_json::to_value(header)?)),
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
    if value["type"] != "event_msg" || private_message(value) {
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
