# crates/ Agent Notes

Scoped constraints for `crates/**`, supplementing root `AGENTS.md`. Run Cargo/`just` commands from repo root.

- Keep domain services in owning crates (`ccr-app` for shared desktop orchestration, `ccr-types` for cross-crate DTOs, `ccr-usage` for read-only `llmusage` SQL); `crates/ccr` is entry + 7.x re-export facade only (guarded by `architecture_guards.rs` and `public_api_compat.rs`).
- Match surrounding `thiserror`/`anyhow` error patterns; production `unwrap()` is blocked by `just lint-strict`.
- Iterate narrowly with `cargo test -p <crate> -- --skip export_bindings`. Preserve secret masking, backup-before-write, atomic writes, DB migration compatibility, and dry-run/confirmation gates on destructive cleanup.
