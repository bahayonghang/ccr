# ccr-ui Agent Notes

Scoped constraints for `ccr-ui/`, supplementing root `AGENTS.md`.

- **Web preview first**: Default to `bun run dev:web -- --host 127.0.0.1 --strictPort` (`http://127.0.0.1:5173/`); start `tauri:dev` only when native Tauri window APIs are required. Tauri-only `invoke()` failures in plain web mode are runtime limitations, not browser bugs.
- **Visual work**: `DESIGN.md` (airy-glass workbench) is the visual truth. Inspect rendered screenshots directly for visual edits; tool availability is not UI operation authorization.
- **Tauri commands**: Offload blocking file I/O via `tokio::task::spawn_blocking` and return `Result<T, String>`.
