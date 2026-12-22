# crates/ Agent Notes

Scoped constraints for `crates/**`, supplementing root `AGENTS.md`. Run Cargo/`just` commands from repo root.

- Keep domain services in owning crates (`ccr-app` for shared desktop orchestration, `ccr-types` for cross-crate DTOs, `ccr-usage` for read-only `llmusage` SQL) and match surrounding `thiserror`/`anyhow` error patterns.
- Preserve DB migration compatibility and dry-run/confirmation gates on destructive cleanup.
