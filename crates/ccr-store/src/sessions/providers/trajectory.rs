//! 轨迹的字段顺序不代表消息顺序。每层只暂存当前信封和四个子数组的字节范围。
use super::*;
use serde::de::{DeserializeSeed, Error as _, MapAccess, SeqAccess, Visitor};
use std::{
    cell::RefCell,
    io::{self, Seek, SeekFrom},
    ops::Range,
};

const CHILDREN: [&str; 4] = ["messages", "steps", "trajectory", "events"];

pub(super) fn read(
    file: File,
    window: &mut BoundedMessageWindow,
    counts: Option<&mut SummaryCounts>,
) -> Result<()> {
    let input = Input(RefCell::new(BufReader::new(file)));
    let mut de = serde_json::Deserializer::from_reader(&input);
    let mut root = Node::Project {
        input: &input,
        window,
        counts,
    };
    root.deserialize(&mut de)
        .and_then(|_| de.end())
        .map_err(|_| CcrError::ConfigError("antigravity trajectory is invalid".into()))
}

// serde_json 在解码对象期间仍持有读取器。只在字段边界移动同一缓冲句柄，
// 子数组读完后恢复父级位置，不重新打开路径，也不自行识别 JSON 分隔符。
struct Input(RefCell<BufReader<File>>);

impl Read for &Input {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.borrow_mut().read(buf)
    }
}

impl Input {
    fn position(&self) -> io::Result<u64> {
        self.0.borrow_mut().stream_position()
    }

    fn replay(&self, span: Range<u64>, node: &mut Node<'_>) -> serde_json::Result<()> {
        let seek = |offset| {
            self.0
                .borrow_mut()
                .seek(SeekFrom::Start(offset))
                .map_err(serde_json::Error::io)
        };
        let resume = self.position().map_err(serde_json::Error::io)?;
        seek(span.start)?;
        let mut range = self.take(span.end - span.start);
        let mut de = serde_json::Deserializer::from_reader(&mut range);
        if !node.deserialize(&mut de)? {
            return Err(serde_json::Error::custom("expected trajectory array"));
        }
        de.end()?;
        if range.limit() != 0 {
            return Err(serde_json::Error::custom("short trajectory array"));
        }
        seek(resume)?;
        Ok(())
    }
}

struct Child<'a>(&'a Input);

impl<'de> DeserializeSeed<'de> for Child<'_> {
    type Value = Option<Range<u64>>;

    fn deserialize<D: serde::Deserializer<'de>>(
        self,
        de: D,
    ) -> std::result::Result<Self::Value, D::Error> {
        let start = self.0.position().map_err(D::Error::custom)?;
        if !Node::Validate.deserialize(de)? {
            return Ok(None);
        }
        let end = self.0.position().map_err(D::Error::custom)?;
        Ok(Some(start..end))
    }
}

enum Node<'a> {
    // 不用 IgnoredAny，跳过的字符串也必须通过 UTF-8、转义和嵌套深度校验。
    Validate,
    Project {
        input: &'a Input,
        window: &'a mut BoundedMessageWindow,
        counts: Option<&'a mut SummaryCounts>,
    },
}

impl<'de> DeserializeSeed<'de> for &mut Node<'_> {
    type Value = bool;

    fn deserialize<D: serde::Deserializer<'de>>(
        self,
        de: D,
    ) -> std::result::Result<bool, D::Error> {
        de.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for &mut Node<'_> {
    // 仅数组型子字段参与递归；同名的对象、字符串等不独立产生消息。
    type Value = bool;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("trajectory JSON value")
    }

    fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> std::result::Result<bool, S::Error> {
        while seq.next_element_seed(&mut *self)?.is_some() {}
        Ok(true)
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> std::result::Result<bool, M::Error> {
        let Node::Project {
            input,
            window,
            counts,
        } = self
        else {
            while map.next_key::<String>()?.is_some() {
                map.next_value_seed(&mut Node::Validate)?;
            }
            return Ok(false);
        };
        let input = *input;
        let mut children = [const { None }; CHILDREN.len()];
        let mut fields = serde_json::Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if let Some(i) = CHILDREN.iter().position(|name| *name == key) {
                children[i] = map.next_value_seed(Child(input))?;
            } else if message_field(&key) {
                fields.insert(key, map.next_value()?);
            } else {
                map.next_value_seed(&mut Node::Validate)?;
            }
        }
        let value = Value::Object(fields);
        if private_event(&value) {
            return Ok(false);
        }
        if let Some(message) = normalize_message(&value, AgentSessionAgentId::Antigravity) {
            if let Some(counts) = counts {
                window.had_source_messages = true;
                counts.record(&message);
            } else if !window.push(message) {
                // 到达游标后只校验余下输入，不再构造消息或回读已校验的数组。
                *self = Node::Validate;
                return Ok(false);
            }
        }
        drop(value);
        for span in children.into_iter().flatten() {
            if matches!(self, Node::Validate) {
                break;
            }
            input.replay(span, self).map_err(M::Error::custom)?;
        }
        Ok(false)
    }

    fn visit_str<E>(self, _: &str) -> std::result::Result<bool, E> {
        Ok(false)
    }
    fn visit_bool<E>(self, _: bool) -> std::result::Result<bool, E> {
        Ok(false)
    }
    fn visit_i64<E>(self, _: i64) -> std::result::Result<bool, E> {
        Ok(false)
    }
    fn visit_u64<E>(self, _: u64) -> std::result::Result<bool, E> {
        Ok(false)
    }
    fn visit_f64<E>(self, _: f64) -> std::result::Result<bool, E> {
        Ok(false)
    }
    fn visit_unit<E>(self) -> std::result::Result<bool, E> {
        Ok(false)
    }
}

// 仅保留共享投影使用的信封字段，不能把旁路元数据数组当成消息或整段缓存。
fn message_field(key: &str) -> bool {
    matches!(
        key,
        "type"
            | "role"
            | "message"
            | "payload"
            | "timestamp"
            | "time"
            | "content"
            | "text"
            | "prompt"
            | "tool_name"
            | "toolName"
            | "tool"
            | "name"
            | "function"
            | "state"
            | "output"
            | "is_error"
            | "isError"
            | "input"
            | "event"
            | "part"
    )
}
