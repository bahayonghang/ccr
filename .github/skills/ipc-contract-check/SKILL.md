---
name: ipc-contract-check
description: "Audit Tauri IPC contract alignment across ccr-ui Rust command definitions, handler_registry.rs manifest, and frontend invoke() wrappers. Invoke explicitly with /ipc-contract-check or when verifying command wiring."
disable-model-invocation: true
---

# IPC Contract Check

核对 `ccr-ui` 的三处 Tauri IPC 耦合点是否一致：
1. `ccr-ui/src-tauri/src/commands/*.rs`（Rust 命令实现）
2. `ccr-ui/src-tauri/src/commands/handler_registry.rs` 与 `ccr-ui/src/api/generated/command-manifest.json`（注册表与 manifest）
3. `ccr-ui/src/api/domains/*.ts` 及兼容门面 `ccr-ui/src/api/tauri.ts`（前端 `invoke()` 字符串与参数 key）

注册表内部一致性由 `.trellis/spec/ccr/backend/tauri-handler-registry.md` 规定的测试与 `just tauri-bindings-check` 保障；本 Skill 专门对账编译期发现不了的前端 `invoke()` 字符串和参数 key。

## 流程

1. **先跑基线校验**（失败先修基线）：
   ```bash
   just tauri-test
   just tauri-bindings-check
   ```
2. **集合比对**（对比 `command-manifest.json` 集合 `H` 与 `ccr-ui/src/api/` 中 `invoke(...)` 字面量集合 `F`）：
   - `F - H`：前端调用了未注册命令（阻塞级，运行时报 `unknown command`）。
   - `H - F`：后端已注册但前端未调用（疑似死代码或遗漏）。
   - 确认 `wsl_*` 等 Windows-only 命令仅位于 `WINDOWS_COMMAND_MODULES`，未混入 base 注册表。
3. **参数名抽检**：抽检本次改动涉及的 5–10 个命令，确认前端 `invoke()` 参数对象 key 与 Rust 函数签名 `snake_case` 参数名严格 1:1 一致。
4. **前端静检**：确认 `cd ccr-ui && bun run type-check && bun run lint` 通过。

## 报告要点与范围边界

- 只输出紧凑对账结论：`H`/`F` 数量、阻塞项（`F - H` + `文件:行号`）、待清理项（`H - F`）、参数名偏差。
- 仅审契约一致性，只读产出报告，不修改业务代码，不替代安全或权限审计。
