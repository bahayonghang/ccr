# ccr-vscode Agent Notes

Scoped constraints for `ccr-vscode/`, supplementing root `AGENTS.md`.

- **Runtime model**: No global `current_platform`; per-platform `current_profile` under `~/.ccr/` (or `$CCR_ROOT`: `config.toml` + `platforms/<platform>/profiles.toml`) is the source of truth. Direct edits preserve top-level metadata in `profiles.toml`; runtime switching delegates to `ccr <platform> profile switch <name>`.
- **Verification & safety**: `npm test` runs `npm run build` via `pretest`; run `npm run lint` for TypeScript checks and `just vscode-ci` from repo root for the full gate. Use fixtures/temp dirs only (no real secrets), preserve `package.json` contribution semantics, and never commit `dist/` or `ccr-vscode.vsix`.
