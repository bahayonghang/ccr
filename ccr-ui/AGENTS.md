# ccr-ui Agent Notes

Scoped constraints for `ccr-ui/`, supplementing root `AGENTS.md`.

## Verification
- Narrow first: `bun run type-check`, `bun run lint` (no-fix; use `lint:fix` only when intentionally mutating), `bun run test`, `bun run build`, `bun run tauri:check` / `tauri:test`. Full local gate: `just ui-check`.

## Web Preview & Visual Work
- Default to web preview for browser/visual work: `bun run dev:web -- --host 127.0.0.1 --strictPort` (`http://127.0.0.1:5173/`). Do not start `tauri:dev` unless native Tauri window APIs are required.
- Tauri-only `invoke()` failures in plain web mode are runtime limitations, not browser bugs.
- Visual source of truth: `DESIGN.md` (airy-glass workbench). Inspect rendered screenshots directly for visual edits; tool availability is not UI operation authorization.

## Architecture Notes
- Place new IPC wrappers in `src/api/domains/<domain>.ts` (enforced by ESLint + `api-facade-boundary.smoke.test.ts`).
- Annotate Tauri commands with `#[ccr_tauri_command_macros::command]`, register in `src-tauri/src/commands/handler_registry.rs`, offload blocking file I/O via `tokio::task::spawn_blocking`, return `Result<T, String>`, and sync bindings with `just tauri-bindings-check`.
- `src-tauri/src/platform/mod.rs` defines async `ExecutionEnvironment` (`local.rs`, `wsl.rs`, `ssh.rs`).
