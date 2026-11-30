# ccr-vscode Agent Notes

Scoped constraints for `ccr-vscode/`, supplementing root `AGENTS.md`. Read `./code_map.md` before broad searches.

## Non-Obvious Runtime Model
- There is no global `current_platform` routing truth; per-platform `current_profile` under `~/.ccr/` (or `$CCR_ROOT`: `config.toml` + `platforms/<platform>/profiles.toml`) is the source of truth, and status UI reflects Claude + Codex runtimes independently.
- Direct profile field edits write `profiles.toml` while preserving top-level metadata; runtime switching delegates to the `ccr` CLI (`ccr <platform> profile switch <name>`).

## Verification & Safety
- `npm test` runs `npm run build` automatically via `pretest` (uses Node's built-in test runner through `tsx`); run `npm run lint` for TypeScript checks and `just vscode-ci` from repo root for the full gate.
- Match surrounding TypeScript formatting, naming, and colocated `*.test.ts` patterns.
- Never read/write real user secrets in tests (use fixtures and temp dirs); preserve `package.json` contribution semantics and never commit `dist/` or `ccr-vscode.vsix` unless explicitly releasing.
