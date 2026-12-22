# ccr-vscode Agent Notes

Scoped constraints for `ccr-vscode/`, supplementing root `AGENTS.md`.

- **Runtime model**: No global `current_platform`; per-platform `current_profile` under `~/.ccr/` (or `$CCR_ROOT`: `config.toml` + `platforms/<platform>/profiles.toml`) is the source of truth. Direct edits preserve top-level metadata in `profiles.toml`; runtime switching delegates to `ccr <platform> profile switch <name>`.
- **Safety**: Use fixtures/temp dirs only (no real secrets) and preserve `package.json` contribution semantics.
