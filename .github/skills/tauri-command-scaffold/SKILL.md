---
name: tauri-command-scaffold
description: "Guide for adding a new Tauri IPC command to ccr-ui: Rust #[ccr_tauri_command_macros::command], handler_registry.rs registration, React src/api/domains wrapper, and ts-rs binding sync."
---

# Tauri Command Scaffold

为 `ccr-ui` 新增 Tauri IPC 命令时的 5 处同步清单。注册与类型契约以 `.trellis/spec/ccr/backend/tauri-handler-registry.md` 和 `.trellis/spec/ccr/backend/typed-ipc-bindings.md` 为准（冲突时以 spec 为准）。

## 必须同步的 5 处

1. `ccr-ui/src-tauri/src/commands/<module>.rs` — 新增命令函数（复用已有平台子模块，如 `claude_mcp.rs`、`codex_auth.rs`，不往主文件堆砌）
2. `ccr-ui/src-tauri/src/commands/handler_registry.rs` — 在 `define_command_registry!` 对应 domain 注册（Windows/WSL 专用命令仅放 `WINDOWS_COMMAND_MODULES`，不进 base 表；按 spec 更新计数断言）
3. `ccr-ui/src/api/domains/<domain>.ts` — 新增 `invoke()` 包装（`src/api/tauri.ts` 是冻结兼容门面，禁止新增 wrapper）
4. `ccr-ui/src/types/generated/` — 用 `ts-rs` 导出强类型 DTO，并跑 `just tauri-bindings-check`
5. `docs/{en/,}reference/tauri-command-inventory.md` — 同步生成的命令清单（`just tauri-command-inventory`）

## 关键约束

- **命名与错误**：Rust 命令用 `snake_case` 且平台命令带前缀（`claude_*`/`codex_*`/`gemini_*`/`droid_*`/`opencode_*`/`checkin_*`/`waf_*`/`sync_*`/`wsl_*`）；返回 `Result<T, String>`，错误信息禁止泄漏密钥或完整 token。
- **异步文件 I/O**：命令内同步文件 I/O 必须包裹进 `tokio::task::spawn_blocking`。
- **前后端参数对齐**：`invoke('cmd_name', { ... })` 对象 key 必须与 Rust 参数名完全一致（`snake_case`）；纯前端/Vitest 环境通过 `isTauriRuntime()` 兜底。
- **事件推送（可选）**：长任务进度在 Rust 侧通过 `AppHandle::emit(...)` 推送，前端用 `@tauri-apps/api/event` 的 `listen()` 并在卸载时反注册。

## 最小样板

```rust
#[ccr_tauri_command_macros::command]
pub async fn <platform>_<verb>_<noun>(name: String) -> Result<MyDto, String> {
    tokio::task::spawn_blocking(move || {
        core_module::do_work(name).map_err(|e| format!("<verb> <noun> failed: {e}"))
    })
    .await
    .map_err(|e| format!("Task join error: {e}"))?
}
```

## 验证命令

```bash
just tauri-check
just tauri-clippy
just tauri-bindings-check
cd ccr-ui && bun run type-check && bun run lint
```

- 仅当任务明确需要原生 Tauri 窗口 API 时再启动 `just tauri-dev`；普通前端联调与视觉检查优先走 web 预览（见 `ccr-ui-visual-workflow`）。
