# crates/ Agent Notes

Scoped constraints for `crates/**`, supplementing root `AGENTS.md`. Read `./code_map.md` before broad searches, and run Cargo/just workspace commands from the repository root.

## Non-Obvious Boundaries
- `ccr` (`crates/ccr`) is only the installable binary entry and 7.x public API re-export facade (`src/lib.rs`, compatibility tests in `crates/ccr/tests/public_api_compat.rs`) — do not add domain services there; `src/main.rs` injects the `ccr-tui` launcher into `ccr-cli::CommandDispatcher` to avoid a `ccr-cli`↔`ccr-tui` cycle. Keep domain logic in the owning crates (`ccr-app` for framework-independent desktop orchestration, `ccr-types` for cross-crate API DTOs).
- `ccr-usage` is the sole owner of read-only `llmusage` SQL projections; do not copy usage SQL into Tauri, GPUI, or TUI.
- Match surrounding crate style and `thiserror`/`anyhow` error patterns; avoid adding `unwrap`/`expect` in production paths.
- Keep integration tests under `crates/<crate>/tests/` and iterate narrowly with `cargo test -p <crate-name> -- --skip export_bindings` before running `just test` or `just ci`.
- Preserve secret masking, backup-before-destructive-change, atomic writes, DB migration compatibility, and dry-run/confirmation gates on destructive cleanup flows.
