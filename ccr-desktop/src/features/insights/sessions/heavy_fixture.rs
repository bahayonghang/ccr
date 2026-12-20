//! Reusable synthetic heavy-session fixture for unit/shell tests and native Windows measurements.
//!
//! 合成 1 个重会话（共 120 条消息：20 条更早消息 + 首页 100 条消息，混合短消息、中等长度消息与
//! 6 条逼近 256 KiB 上限的长消息，其中 1 条超过 256 KiB 用于验证归档截断标记），以及可选的
//! 若干轻量兄弟会话（用于左侧会话列表对照滚动与切换会话回归）。全部数据为合成内容，不含任何
//! 真实用户路径、正文或凭据。
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::runtime::insights::InsightsPaths;
use crate::runtime::{ConfigSource, Services};
use ccr_app::runtime::RuntimeOwner;
use ccr_app::sessions::{self, SessionListRequest};
use ccr_db::database;
use ccr_store::sessions::AgentSessionProviderRegistry;
use serde_json::json;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// File stem and indexed `session_id` of the synthetic heavy session.
pub(crate) const HEAVY_SESSION_ID: &str = "rollout-000-heavy";

/// Optional OpenCode companion; unlike Codex JSONL it preserves nonstandard roles.
const MIXED_SESSION_ID: &str = "synthetic-mixed-roles";

/// Number of messages returned on the first (latest) detail page.
pub(crate) const HEAVY_PAGE_MESSAGES: usize = 100;

/// Number of older messages placed before the latest page so `has_older == true`.
pub(crate) const HEAVY_OLDER_MESSAGES: usize = 20;

/// Total messages written into the synthetic heavy session JSONL.
pub(crate) const HEAVY_TOTAL_MESSAGES: usize = HEAVY_OLDER_MESSAGES + HEAVY_PAGE_MESSAGES;

/// Storage layer single-message byte cap (mirrors `ccr_store::sessions::providers::MAX_MESSAGE_BYTES`).
pub(crate) const MAX_MESSAGE_BYTES: usize = 256 * 1024;

/// 0-based indices within the latest 100-message page that carry near-256 KiB payloads.
pub(crate) const LONG_MESSAGE_PAGE_INDICES: [usize; 6] = [3, 18, 35, 55, 75, 92];

/// Target payload sizes (in bytes, before clip) for each of the 6 extra-long messages.
/// Index 5 (page index 92) intentionally exceeds 256 KiB so `clipped == true` is exercised.
const LONG_MESSAGE_TARGET_BYTES: [usize; 6] = [
    220 * 1024,
    235 * 1024,
    245 * 1024,
    250 * 1024,
    240 * 1024,
    268 * 1024,
];

/// 0-based index within the latest 100-message page that exceeds 256 KiB and gets clipped.
pub(crate) const CLIPPED_MESSAGE_PAGE_INDEX: usize = 92;

/// 0-based indices within the latest 100-message page with medium-length bodies (24..=120 lines)
/// for folding threshold evaluation in follow-up tickets.
pub(crate) const MEDIUM_MESSAGE_PAGE_INDICES: [usize; 8] = [8, 24, 42, 50, 62, 70, 82, 88];
const MEDIUM_MESSAGE_LINE_COUNTS: [usize; 8] = [24, 36, 48, 60, 75, 90, 105, 120];

/// Isolated native preferences written alongside the fixture when requested.
#[derive(Clone, Debug)]
pub(crate) struct NativePreferencesSpec {
    pub(crate) ui_font: Option<String>,
    pub(crate) ui_size: u8,
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) language: String,
}

impl Default for NativePreferencesSpec {
    fn default() -> Self {
        Self {
            ui_font: None,
            ui_size: 14,
            width: 1280.0,
            height: 800.0,
            language: "zh".into(),
        }
    }
}

/// Metadata and paths for a materialized heavy-session fixture directory.
#[derive(Clone, Debug)]
pub(crate) struct HeavySessionFixtureInfo {
    pub(crate) profiles: PathBuf,
    pub(crate) registry: PathBuf,
    pub(crate) usage_root: PathBuf,
    pub(crate) archive_db: PathBuf,
    pub(crate) provider_home: PathBuf,
    pub(crate) fixture_json: PathBuf,
    pub(crate) heavy_jsonl_path: PathBuf,
    pub(crate) heavy_archive_id: String,
    pub(crate) mixed_archive_id: Option<String>,
    pub(crate) sibling_archive_ids: Vec<String>,
    pub(crate) page_message_count: usize,
    pub(crate) total_message_count: usize,
    pub(crate) first_page_ordinal_range: (u32, u32),
    pub(crate) long_message_ordinals: Vec<u32>,
    pub(crate) clipped_ordinal: u32,
    pub(crate) page_total_bytes: usize,
    pub(crate) page_total_lines: usize,
}

/// Builds a fresh synthetic heavy-session fixture inside a temporary directory
/// and returns ready-to-use desktop `Services` for unit or GPUI shell tests.
pub(crate) fn build_in_tempdir(
    extra_list_sessions: usize,
) -> (
    tempfile::TempDir,
    RuntimeOwner,
    Services,
    HeavySessionFixtureInfo,
) {
    build_scenario(extra_list_sessions, false)
}

/// Adds a mixed-role reading session on request without changing the Codex benchmark.
pub(crate) fn build_scenario(
    extra_list_sessions: usize,
    include_roles: bool,
) -> (
    tempfile::TempDir,
    RuntimeOwner,
    Services,
    HeavySessionFixtureInfo,
) {
    let root = tempfile::tempdir().expect("tempdir for heavy session fixture");
    let info = materialize(root.path(), extra_list_sessions, None, include_roles);
    let owner = RuntimeOwner::new().expect("runtime owner");
    let services = Services::new(
        owner.handle(),
        ConfigSource::Fixture {
            profiles: info.profiles.clone(),
            registry: info.registry.clone(),
            delay: Duration::ZERO,
        },
    )
    .with_insights_paths(InsightsPaths {
        usage_root: info.usage_root.clone(),
        archive_db: info.archive_db.clone(),
        provider_home: info.provider_home.clone(),
    });
    (root, owner, services, info)
}

/// Materializes an isolated synthetic heavy-session fixture directory at `root`.
///
/// The directory contains `profiles.toml`, `config.toml`, `usage/`, `home/.codex/...`,
/// indexed `archive.db`, `fixture.json`, and optionally `desktop-gpui/preferences.json`.
pub(crate) fn materialize(
    root: &Path,
    extra_list_sessions: usize,
    preferences: Option<&NativePreferencesSpec>,
    include_roles: bool,
) -> HeavySessionFixtureInfo {
    fs::create_dir_all(root).expect("create fixture root");
    let profiles = root.join("profiles.toml");
    let registry = root.join("config.toml");
    let usage_root = root.join("usage");
    let archive_db = root.join("archive.db");
    let provider_home = root.join("home");

    fs::write(&profiles, "").expect("write profiles.toml");
    fs::write(&registry, "").expect("write config.toml");
    fs::create_dir_all(&usage_root).expect("create usage root");

    let sessions_dir = provider_home.join(".codex/sessions/2026/11/06");
    fs::create_dir_all(&sessions_dir).expect("create codex sessions dir");

    let heavy_jsonl_path = sessions_dir.join(format!("{HEAVY_SESSION_ID}.jsonl"));
    write_heavy_session_jsonl(&heavy_jsonl_path);
    if include_roles {
        write_mixed_roles(&provider_home).expect("write mixed-role OpenCode bundle");
    }

    let sibling_dir = provider_home.join(".codex/sessions/2026/11/05");
    if extra_list_sessions > 0 {
        fs::create_dir_all(&sibling_dir).expect("create sibling sessions dir");
        for index in 1..=extra_list_sessions {
            let path = sibling_dir.join(format!("rollout-{index:03}-control.jsonl"));
            write_sibling_session_jsonl(&path, index);
        }
    }

    let pool = database::create_pool(&archive_db, None).expect("create archive pool");
    database::migrations::run_all_migrations(&pool.get().expect("db conn"), root)
        .expect("run migrations");
    let provider_registry =
        AgentSessionProviderRegistry::new(provider_home.clone()).without_environment_overrides();
    sessions::refresh::refresh_archive_with_registry(&pool, &provider_registry)
        .expect("refresh heavy fixture archive");

    let listed = sessions::list_sessions(
        &pool,
        SessionListRequest {
            limit: Some((extra_list_sessions + 1 + usize::from(include_roles)).clamp(1, 200)),
            ..Default::default()
        },
    )
    .expect("list indexed fixture sessions");

    let heavy_row = listed
        .items
        .iter()
        .find(|row| row.session_id == HEAVY_SESSION_ID)
        .expect("heavy session indexed");
    let heavy_archive_id = heavy_row.archive_id.clone();
    let mixed_archive_id = listed
        .items
        .iter()
        .find(|row| row.session_id == MIXED_SESSION_ID)
        .map(|row| row.archive_id.clone());
    assert_eq!(mixed_archive_id.is_some(), include_roles);
    let sibling_archive_ids: Vec<String> = listed
        .items
        .iter()
        .filter(|row| row.archive_id != heavy_archive_id && row.session_id != MIXED_SESSION_ID)
        .map(|row| row.archive_id.clone())
        .collect();

    let detail = sessions::get_detail_with_registry(
        &pool,
        &provider_registry,
        &heavy_archive_id,
        None,
        Some(HEAVY_PAGE_MESSAGES),
    )
    .expect("read heavy session detail page");

    let page_message_count = detail.page.messages.len();
    let first_ordinal = detail
        .page
        .messages
        .first()
        .map(|msg| msg.ordinal)
        .unwrap_or(0);
    let last_ordinal = detail
        .page
        .messages
        .last()
        .map(|msg| msg.ordinal)
        .unwrap_or(0);
    let long_message_ordinals: Vec<u32> = LONG_MESSAGE_PAGE_INDICES
        .iter()
        .map(|&page_idx| (HEAVY_OLDER_MESSAGES + page_idx) as u32)
        .collect();
    let clipped_ordinal = (HEAVY_OLDER_MESSAGES + CLIPPED_MESSAGE_PAGE_INDEX) as u32;
    let page_total_bytes: usize = detail
        .page
        .messages
        .iter()
        .map(|msg| msg.content.len())
        .sum();
    let page_total_lines: usize = detail
        .page
        .messages
        .iter()
        .map(|msg| msg.content.lines().count())
        .sum();

    if let Some(spec) = preferences {
        write_native_preferences(root, spec);
    }

    let fixture_json = root.join("fixture.json");
    let manifest = json!({
        "profiles": profiles,
        "registry": registry,
        "usage_root": usage_root,
        "archive_db": archive_db,
        "provider_home": provider_home,
        "heavy_archive_id": heavy_archive_id,
        "mixed_archive_id": mixed_archive_id,
        "session_count": listed.items.len(),
        "heavy_page_messages": page_message_count,
        "heavy_total_messages": HEAVY_TOTAL_MESSAGES,
        "heavy_long_message_ordinals": long_message_ordinals,
        "heavy_clipped_ordinal": clipped_ordinal,
        "heavy_page_total_bytes": page_total_bytes,
        "heavy_page_total_lines": page_total_lines,
    });
    fs::write(
        &fixture_json,
        serde_json::to_vec_pretty(&manifest).expect("serialize fixture.json"),
    )
    .expect("write fixture.json");

    HeavySessionFixtureInfo {
        profiles,
        registry,
        usage_root,
        archive_db,
        provider_home,
        fixture_json,
        heavy_jsonl_path,
        heavy_archive_id,
        mixed_archive_id,
        sibling_archive_ids,
        page_message_count,
        total_message_count: HEAVY_TOTAL_MESSAGES,
        first_page_ordinal_range: (first_ordinal, last_ordinal),
        long_message_ordinals,
        clipped_ordinal,
        page_total_bytes,
        page_total_lines,
    }
}

fn write_native_preferences(root: &Path, spec: &NativePreferencesSpec) {
    let prefs_path = root.join("desktop-gpui/preferences.json");
    fs::create_dir_all(prefs_path.parent().expect("prefs parent")).expect("create prefs dir");
    let mut obj = json!({
        "version": 1,
        "environment": "local",
        "theme": "light",
        "language": spec.language,
        "confirm_quit": false,
        "ui_font_size": spec.ui_size,
        "mono_font_size": 12,
        "window": {
            "x": 80.0,
            "y": 60.0,
            "width": spec.width,
            "height": spec.height,
            "maximized": false
        }
    });
    if let Some(font) = &spec.ui_font
        && let Some(map) = obj.as_object_mut()
    {
        map.insert("ui_font".into(), json!(font));
    }
    fs::write(
        &prefs_path,
        serde_json::to_vec_pretty(&obj).expect("serialize preferences.json"),
    )
    .expect("write preferences.json");
}

fn write_heavy_session_jsonl(path: &Path) {
    let file = File::create(path).expect("create heavy jsonl");
    let mut writer = BufWriter::new(file);

    let meta = json!({
        "timestamp": "2026-11-06T12:00:00Z",
        "type": "session_meta",
        "payload": {
            "id": "synthetic-heavy-session",
            "cwd": "/synthetic/workspace/session-scroll"
        }
    });
    writeln!(writer, "{meta}").expect("write session_meta");

    for ordinal in 0..HEAVY_TOTAL_MESSAGES {
        let minute = ordinal / 2;
        let second = (ordinal % 2) * 30;
        let timestamp = format!("2026-11-06T12:{minute:02}:{second:02}Z");

        let record = if ordinal < HEAVY_OLDER_MESSAGES {
            let role = if ordinal % 2 == 0 {
                "user"
            } else {
                "assistant"
            };
            let content = format!(
                "[synthetic-msg-{ordinal:03}] 更早分页的合成消息，用于验证翻页后回到顶部与滚动隔离。\nEarlier-page synthetic message #{ordinal:03} for pagination verification."
            );
            codex_message_record(&timestamp, role, &content)
        } else {
            let page_idx = ordinal - HEAVY_OLDER_MESSAGES;
            if let Some(record) = reading_sample(&timestamp, page_idx) {
                record
            } else if let Some(long_pos) = LONG_MESSAGE_PAGE_INDICES
                .iter()
                .position(|&idx| idx == page_idx)
            {
                let target_bytes = LONG_MESSAGE_TARGET_BYTES[long_pos];
                let content = build_long_payload(ordinal, long_pos, target_bytes);
                match long_pos {
                    0 => json!({
                        "type": "response_item", "timestamp": timestamp,
                        "payload": { "type": "function_call_output", "call_id": "build",
                            "name": "cargo_test", "output": content }
                    }),
                    1 => codex_message_record(&timestamp, "assistant", &content),
                    2 => tool_result_record(&timestamp, "git_diff", &content),
                    3 => tool_result_record(&timestamp, "search_logs", &content),
                    4 => codex_message_record(&timestamp, "assistant", &content),
                    _ => json!({
                        "type": "response_item", "timestamp": timestamp,
                        "payload": { "type": "custom_tool_call_output", "call_id": "ci",
                            "name": "ci_output", "is_error": true,
                            "output": [{"type": "input_text", "text": content}] }
                    }),
                }
            } else if let Some(med_pos) = MEDIUM_MESSAGE_PAGE_INDICES
                .iter()
                .position(|&idx| idx == page_idx)
            {
                let lines = MEDIUM_MESSAGE_LINE_COUNTS[med_pos];
                let content = build_medium_payload(ordinal, lines);
                if med_pos != 0 && med_pos % 2 == 0 {
                    tool_result_record(&timestamp, "rg_search", &content)
                } else {
                    codex_message_record(&timestamp, "assistant", &content)
                }
            } else {
                let role = match page_idx % 3 {
                    0 => "user",
                    1 => "assistant",
                    _ => "tool",
                };
                let content = build_short_payload(ordinal, page_idx);
                if role == "tool" {
                    tool_result_record(&timestamp, "read_file", &content)
                } else {
                    codex_message_record(&timestamp, role, &content)
                }
            }
        };
        writeln!(writer, "{record}").expect("write message line");
    }
    writer.flush().expect("flush heavy jsonl");
}

// 用真实 OpenCode 存储束保留系统和未知角色，不给 Codex 解析器塞入会被过滤掉的消息。
fn write_mixed_roles(home: &Path) -> std::io::Result<()> {
    let storage = home.join(".local/share/opencode/storage");
    let session = storage.join("session/synthetic");
    let messages = storage.join("message").join(MIXED_SESSION_ID);
    fs::create_dir_all(&session)?;
    fs::create_dir_all(&messages)?;
    fs::write(
        session.join(format!("{MIXED_SESSION_ID}.json")),
        json!({"id": MIXED_SESSION_ID, "title": "角色阅读 · Mixed roles"}).to_string(),
    )?;
    let long_reply = "  [role-body] 进度 progress\n".repeat(30);
    let rows = [
        ("system", None, "[role-body] 系统说明"),
        ("user", None, "[role-body] Question"),
        ("user", None, "[role-body] 补充条件"),
        (
            "assistant",
            Some(
                "inspect_workspace_检查构建日志_and_report_each_individual_result_to_the_requester",
            ),
            "[role-body] OK",
        ),
        ("assistant", None, "[role-body] OK"),
        ("tool", Some("inspect"), "[role-body] result"),
        ("assistant", None, "[role-body] 一\n\n  Second paragraph"),
        (
            "观察员 Observer 额外说明 Extended review role for mixed language sessions",
            None,
            "[role-body] note",
        ),
        ("user", None, "[role-body] Next"),
        ("assistant", None, long_reply.as_str()),
    ];
    for (index, (role, tool, body)) in rows.into_iter().enumerate() {
        let id = format!("mixed-{index:02}");
        let mut message = json!({"id": id, "role": role});
        if index == 3 {
            message["time"] = json!({"created": 1_793_966_400});
        }
        fs::write(messages.join(format!("{id}.json")), message.to_string())?;
        let parts = storage.join("part").join(id);
        fs::create_dir_all(&parts)?;
        fs::write(
            parts.join("body.json"),
            json!({"text": body, "tool": tool}).to_string(),
        )?;
    }
    // 一个损坏的附加块让详情报告 Partial，但不吞掉同条的完整正文。
    fs::write(storage.join("part/mixed-00/incomplete.json"), "{")
}

fn write_sibling_session_jsonl(path: &Path, index: usize) {
    let hour = 11_usize.saturating_sub(index / 60);
    let minute = 59 - (index % 60);
    let timestamp = format!("2026-11-06T{hour:02}:{minute:02}:00Z");
    let meta = json!({
        "timestamp": timestamp,
        "type": "session_meta",
        "payload": {
            "id": format!("synthetic-control-session-{index:03}"),
            "cwd": format!("/synthetic/workspace/control-{index:03}")
        }
    });
    let user = codex_message_record(
        &timestamp,
        "user",
        &format!(
            "对照会话 #{index:03}：用于左侧会话列表连续滚轮基准与会话切换验证 (Control session #{index:03})"
        ),
    );
    let assistant = codex_message_record(
        &timestamp,
        "assistant",
        &format!("收到对照会话 #{index:03} 的合成请求，正文简短不构成转录瓶颈。"),
    );
    let content = format!("{meta}\n{user}\n{assistant}\n");
    fs::write(path, content).expect("write sibling session jsonl");
}

fn codex_message_record(timestamp: &str, role: &str, text: &str) -> serde_json::Value {
    let block_type = if role == "user" {
        "input_text"
    } else {
        "output_text"
    };
    json!({
        "timestamp": timestamp,
        "type": "response_item",
        "payload": {
            "type": "message",
            "role": role,
            "content": [{ "type": block_type, "text": text }]
        }
    })
}

fn reading_sample(timestamp: &str, index: usize) -> Option<serde_json::Value> {
    Some(match index {
        1 => json!({
            "timestamp": timestamp, "type": "response_item",
            "payload": { "type": "message", "role": "assistant", "content": [
                {"type":"output_text", "text":"[tool-body] 检查中"},
                {"type":"tool_call", "name":"inspect"}
            ] }
        }),
        2 => json!({
            "type": "response_item", "timestamp": timestamp,
            "payload": { "type": "custom_tool_call_output", "call_id": "short", "is_error": true,
                "output": [{"type":"input_text", "text":"  [tool-body] ok\n\t行 🧪"}] }
        }),
        4 => codex_message_record(
            timestamp,
            "assistant",
            "[code-body] before\n```rs\n    let a = 1;\n\n\t// 行 🧪  \n```\nafter",
        ),
        5 => tool_result_record(timestamp, "read_file", "[tool-body] error: failed"),
        6 => codex_message_record(
            timestamp,
            "assistant",
            "[code-body] note\n```sh\n  echo 'fixture'\n~~~\n![plain](https://example.invalid)",
        ),
        7 => tool_result_record(
            timestamp,
            "shell",
            &format!("{}[line-tail]", "x".repeat(96 * 1024)),
        ),
        9 => codex_message_record(timestamp, "assistant", &"  短行\n".repeat(25)),
        10 => codex_message_record(timestamp, "assistant", &"中文🧪".repeat(4096)),
        11 => json!({
            "type": "response_item", "timestamp": timestamp,
            "payload": { "type": "function_call_output", "call_id": "empty",
                "is_error": true, "output": "" }
        }),
        _ => return None,
    })
}

fn tool_result_record(timestamp: &str, tool_name: &str, text: &str) -> serde_json::Value {
    json!({
        "timestamp": timestamp,
        "type": "tool_result",
        "tool_name": tool_name,
        "content": text
    })
}

fn build_short_payload(ordinal: usize, page_idx: usize) -> String {
    if page_idx == 0 {
        return format!(
            "[synthetic-msg-{ordinal:03}] 重会话首页首条消息：排查 Agent 会话转录区滚动阻尼与文本排版耗时。\nSynthetic heavy transcript first page message (page index 0, ordinal {ordinal})."
        );
    }
    if page_idx + 1 == HEAVY_PAGE_MESSAGES {
        return format!(
            "[synthetic-msg-{ordinal:03}] 重会话末条消息：滚到底部时该条目必须可见且无掉帧。\nSynthetic heavy transcript final message (page index 99, ordinal {ordinal})."
        );
    }
    let extra_lines = (page_idx % 4) + 1;
    let mut out = format!(
        "[synthetic-msg-{ordinal:03}] 合成对话第 {page_idx:02} 条：对比虚拟化前后在 1280x800 分栏 pane 下的滚轮响应。\n"
    );
    for line in 0..extra_lines {
        out.push_str(&format!(
            "  step {line}: check pane layout width, scroll delta handling, and bilingual CJK glyph shaping ({ordinal:03}-{line}).\n"
        ));
    }
    out
}

fn build_medium_payload(ordinal: usize, line_count: usize) -> String {
    let mut out = String::with_capacity(line_count * 120);
    out.push_str(&format!(
        "[synthetic-msg-{ordinal:03}] 中等长度合成输出（{line_count} 行）：用于评估折叠阈值。\n"
    ));
    for line in 1..line_count {
        out.push_str(&format!(
            "{line:04} | synthetic_module::pane::render_item_row -> width=384px lines={line_count} 中文混排样本与指标说明 #{ordinal:03}\n"
        ));
    }
    out
}

fn build_long_payload(ordinal: usize, long_pos: usize, target_bytes: usize) -> String {
    let mut out = String::with_capacity(target_bytes + 256);
    out.push_str(&format!(
        "[synthetic-msg-{ordinal:03}] 超长合成工具日志 #{long_pos}（目标约 {} KiB）：模拟大型构建输出与代码差异，用于复现重会话滚动卡顿。\n",
        target_bytes / 1024
    ));
    let mut line = 1_usize;
    while out.len() < target_bytes {
        out.push_str(&format!(
            "{line:05} | TRACE ccr::synthetic::log[{long_pos}] status=ok elapsed_us={:04} 模块路径=crates/synthetic/mod_{:02}.rs 描述=持续滚轮滚动时全量文本重排与字形遍历样本\n",
            (line * 17) % 9973,
            line % 32
        ));
        line += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heavy_session_fixture_meets_count_size_and_clipping_invariants() {
        let (root, owner, services, info) = build_in_tempdir(3);
        assert_eq!(info.page_message_count, HEAVY_PAGE_MESSAGES);
        assert_eq!(info.total_message_count, HEAVY_TOTAL_MESSAGES);
        assert_eq!(info.sibling_archive_ids.len(), 3);
        assert_eq!(
            info.first_page_ordinal_range,
            (
                HEAVY_OLDER_MESSAGES as u32,
                (HEAVY_TOTAL_MESSAGES - 1) as u32
            )
        );
        assert_eq!(info.long_message_ordinals.len(), 6);
        assert!(
            info.page_total_bytes >= 1_200 * 1024,
            "expected heavy page >= 1.2 MiB, got {} bytes",
            info.page_total_bytes
        );

        let paths = services.insights_paths().expect("insights paths");
        let pool = database::create_pool(&paths.archive_db, None).expect("open archive db");
        let registry = AgentSessionProviderRegistry::new(paths.provider_home.clone())
            .without_environment_overrides();

        let page1 = sessions::get_detail_with_registry(
            &pool,
            &registry,
            &info.heavy_archive_id,
            None,
            Some(HEAVY_PAGE_MESSAGES),
        )
        .expect("read page 1");
        assert_eq!(page1.page.messages.len(), 100);
        assert!(page1.page.has_older);
        assert_eq!(page1.page.next_before, Some(HEAVY_OLDER_MESSAGES as u32));

        let near_cap_count = page1
            .page
            .messages
            .iter()
            .filter(|msg| msg.content.len() >= 200 * 1024)
            .count();
        assert_eq!(near_cap_count, 6);

        let clipped = page1
            .page
            .messages
            .iter()
            .find(|msg| msg.ordinal == info.clipped_ordinal)
            .expect("clipped message present");
        assert!(clipped.clipped);
        assert_eq!(clipped.tool_error, Some(true));
        assert!(clipped.content.len() <= MAX_MESSAGE_BYTES);
        assert!(clipped.content.len() >= 250 * 1024);

        // Older page reads the remaining 20 messages cleanly.
        let page2 = sessions::get_detail_with_registry(
            &pool,
            &registry,
            &info.heavy_archive_id,
            page1.page.next_before,
            Some(HEAVY_PAGE_MESSAGES),
        )
        .expect("read page 2");
        assert_eq!(page2.page.messages.len(), HEAVY_OLDER_MESSAGES);
        assert!(!page2.page.has_older);

        // Verify fixture.json and source JSONL exist inside the temp root.
        assert!(info.fixture_json.is_file());
        assert!(info.fixture_json.starts_with(root.path()));
        assert!(info.heavy_jsonl_path.is_file());
        assert!(info.heavy_jsonl_path.starts_with(root.path()));
        owner.shutdown();
    }

    #[test]
    #[ignore = "creates an isolated synthetic heavy-session fixture directory for native Windows release runs"]
    fn prepare_native_heavy_session_fixture() {
        let root = PathBuf::from(
            std::env::var("CCR_HEAVY_SESSION_FIXTURE_ROOT")
                .expect("set CCR_HEAVY_SESSION_FIXTURE_ROOT to an absolute destination directory"),
        );
        assert!(
            root.is_absolute(),
            "CCR_HEAVY_SESSION_FIXTURE_ROOT must be an absolute path"
        );
        if root.exists() {
            assert!(
                fs::read_dir(&root)
                    .expect("read destination directory")
                    .next()
                    .is_none(),
                "refusing to overwrite non-empty directory"
            );
        }
        let extra_list_sessions = std::env::var("CCR_HEAVY_FIXTURE_LIST_ROWS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(99);
        let ui_font = std::env::var("CCR_HEAVY_FIXTURE_UI_FONT")
            .ok()
            .filter(|v| !v.trim().is_empty());
        let ui_size = std::env::var("CCR_HEAVY_FIXTURE_UI_SIZE")
            .ok()
            .and_then(|v| v.parse::<u8>().ok())
            .filter(|&size| (12..=20).contains(&size))
            .unwrap_or(14);
        let width = std::env::var("CCR_HEAVY_FIXTURE_WIDTH")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(1280.0);
        let height = std::env::var("CCR_HEAVY_FIXTURE_HEIGHT")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(800.0);
        let language = std::env::var("CCR_HEAVY_FIXTURE_LANG")
            .ok()
            .filter(|v| v == "zh" || v == "en")
            .unwrap_or_else(|| "zh".into());

        let prefs = NativePreferencesSpec {
            ui_font,
            ui_size,
            width,
            height,
            language,
        };
        let include_roles = std::env::var("CCR_HEAVY_FIXTURE_ROLES").as_deref() == Ok("1");
        let info = materialize(&root, extra_list_sessions, Some(&prefs), include_roles);
        println!("fixture_json={}", info.fixture_json.display());
        println!("heavy_archive_id={}", info.heavy_archive_id);
        println!(
            "summary: list_sessions={} heavy_page_messages={} total_page_bytes={} total_page_lines={}",
            extra_list_sessions + 1 + usize::from(include_roles),
            info.page_message_count,
            info.page_total_bytes,
            info.page_total_lines
        );
        println!(
            "launch_args: --fixture-profiles \"{}\" --fixture-registry \"{}\" --insights-usage-root \"{}\" --insights-archive-db \"{}\" --insights-provider-home \"{}\"",
            info.profiles.display(),
            info.registry.display(),
            info.usage_root.display(),
            info.archive_db.display(),
            info.provider_home.display(),
        );
    }
}
