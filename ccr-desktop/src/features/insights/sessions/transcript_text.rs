//! Inert text blocks prepared once per loaded page. Block boundaries represent one newline.
use gpui_kit::SharedString;

#[derive(Clone)]
pub(super) struct TextBlock {
    pub(super) text: SharedString,
    pub(super) mono: bool,
}

impl TextBlock {
    fn new(text: &str, mono: bool) -> Self {
        Self {
            text: text.to_owned().into(),
            mono,
        }
    }
}

// 仅识别行首的 Markdown 围栏，语言提示和围栏本身都按原文显示。
fn fence(line: &str) -> Option<(u8, usize, &str)> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let marker = *trimmed.as_bytes().first()?;
    if !matches!(marker, b'`' | b'~') {
        return None;
    }
    let count = trimmed.bytes().take_while(|&byte| byte == marker).count();
    (count >= 3).then(|| (marker, count, &trimmed[count..]))
}

const MAX_BLOCKS: usize = 256;

pub(super) fn prepare_message(text: &str, parts: &[(&str, bool)]) -> Vec<TextBlock> {
    if let [(_, tool)] = parts {
        return prepare(text, *tool);
    }
    let mut blocks: Vec<_> = parts
        .iter()
        .flat_map(|(part, tool)| prepare(part, *tool))
        .take(MAX_BLOCKS)
        .collect();
    if blocks.len() == MAX_BLOCKS {
        // 混排也只用一份预算；分界各占原文一个换行，余文原样落在最后的普通文本块。
        let offset: usize = blocks[..MAX_BLOCKS - 1]
            .iter()
            .map(|block| block.text.len() + 1)
            .sum();
        let last = &mut blocks[MAX_BLOCKS - 1];
        if offset + last.text.len() < text.len() {
            *last = TextBlock::new(&text[offset..], false);
        }
    }
    blocks
}

pub(super) fn prepare(text: &str, tool: bool) -> Vec<TextBlock> {
    if tool {
        return vec![TextBlock::new(text, true)];
    }
    let mut blocks = Vec::new();
    let mut open = None;
    let mut start = 0;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let line_start = offset;
        offset += line.len();
        let Some((marker, count, tail)) = fence(line) else {
            continue;
        };
        let Some((opening, width, code_start)) = open else {
            if marker != b'`' || !tail.contains('`') {
                open = Some((marker, count, line_start));
            }
            continue;
        };
        if marker != opening || count < width || !tail.trim().is_empty() {
            continue;
        }
        // 写入前同时计算前文和围栏，并为剩余原文保留一个普通文本块。
        let needed = usize::from(start < code_start) + 1 + usize::from(offset < text.len());
        if blocks.len() + needed > MAX_BLOCKS {
            break;
        }
        // 相邻块的纵向布局已经换行，只消耗分界的一个换行，保留其余空行和空白。
        if start < code_start {
            blocks.push(TextBlock::new(&text[start..code_start - 1], false));
        }
        let end = if offset < text.len() {
            offset - 1
        } else {
            offset
        };
        blocks.push(TextBlock::new(&text[code_start..end], true));
        start = offset;
        open = None;
    }
    // 无围栏或未闭合（包括预览截断）时不吞掉余下正文。
    if start < text.len() || blocks.is_empty() {
        blocks.push(TextBlock::new(&text[start..], false));
    }
    blocks
}
