<!-- TRELLIS:START -->
# mini-trellis

This project uses mini-trellis as a memory layer. Working knowledge lives under `.trellis/`:

- `.trellis/spec/` — durable contracts (short markdown; read `index.md` first)
- `.trellis/research/` — cross-task research by recurring question (`<topic>.md`; `README.md` is not a topic)
- `.trellis/workspace/` — per-developer journals

Save project knowledge with `/mini-trellis:remember` (Claude/OpenCode), `/mini-trellis-remember` (Pi/OMP/Kiro/Antigravity/Droid/Trae), `$mini-trellis-remember` (Codex/ZCode), or the `mini-trellis-remember` skill (Cursor and DeepSeek Harness). Before proposing a design, changing existing behavior, or answering how this project does something, use the relevant project knowledge. If the current context is insufficient, check `.trellis/index.md` and open the entries that apply. Use `mini-trellis mem recall` when project documents may fill the remaining gap, or `--source history` for original dialogue. If evidence is still insufficient, try one query rewrite grounded in a project term. Stop when the evidence suffices, and skip lookup for unrelated work. Promote lasting boundaries into spec with `mini-trellis-update-spec`.

When the user confirms or corrects a project rule, save it through remember even without an explicit “remember” request, unless they ask not to save. An agreed future policy is recorded as agreed, not implemented. Save findings with evidence that another task can use for a specific decision. Questions, reviews, ordinary edits and unconfirmed proposals need no new record. New installs write notes without an automatic git commit; use `mini-trellis doctor` to check host wiring and `mini-trellis refresh --dry-run` before refreshing assets.

Keep one current rule in the document that already owns it. Preserve conditions with their rules: “when X, do not Y” must not become “never Y.” Unconfirmed scope, exceptions, and implementation choices stay open or are labeled as inference, not added to the contract.

For a confirmed update, use remember to edit the existing topic, verify the saved section once and finish. A journal entry is optional, including in older installations whose stock mini-memory guide required one. For the same event and outcome, link to the original entry as written. For a separate entry requested by the user or a new milestone worth dating, record it and check the entry/index row. Keep status, tests and next steps in the existing plan or report. Complete these authorized steps in the same turn without asking again between writes. Reuse returned file contents while unchanged instead of repeating reads. Journal-only success is not topic success; report partial writes accurately. New notes follow the requested or discussion language; updates preserve the document language.

For a memory-only update, reply with one short sentence linking the actual files updated; expand for conflicts or partial writes. In a development task, include the links briefly with the requested result. Update affected README/docs/spec/research descriptions, including stale implementation status, in the same turn as the code. This maintenance needs no separate remember request or new journal entry.

When recall excerpts already answer the question with source and qualifiers, cite them and stop. Expand only missing context; do not repeat a lookup or fall back to dialogue-only `search` merely to reconfirm sufficient evidence.

Use project knowledge or supply Markdown/text exports when working with earlier ZCode, Kiro, or OMP conversations. To organize selected past sessions or supplied exports into project knowledge, use `mini-trellis-session-insight`, update existing documents, and preserve sources.

mini-trellis does not create or drive tasks.

Managed by mini-trellis. Edits outside this block are preserved.
<!-- TRELLIS:END -->

# Repository Guidelines

## Orientation & Non-Obvious Constraints
CCR is a multi-surface workspace (`crates/`, `ccr-ui/`, `ccr-desktop/`, `ccr-vscode/`, `docs/`). Read `./code_map.md` before broad searches instead of assuming directory layouts.

- **Usage SQL boundary**: Analytics run the installed [`llmusage`](https://github.com/bahayonghang/llmuasage) CLI and read its SQLite DB. `crates/ccr-usage` owns all usage SQL projections; `ccr-ui/src-tauri/src/llmusage_adapter/` is CLI sync, NDJSON events, and DTO/error mapping only — **do not link the upstream `llmusage` Rust crate** (enforced by `llmusage_no_crate_guard`).
- **Visual truth**: `ccr-ui/DESIGN.md` is the visual source of truth (`ccr-ui/AGENTS.md` + `ccr-ui-visual-workflow` Skill for visual/browser work). Tool availability does not grant UI operation authorization.
- **Version source of truth**: `workspace.package.version` in root `Cargo.toml`; propagate via `just version-sync` and verify via `just version-check`.
- **Security**: Never commit personal configs, tokens, or home-directory runtime files; use fixtures. Preserve secret masking, backup-before-destructive-change, file locking, and atomic writes in config/sync flows.

## Non-Standard Commands & Verification
Prefer root `just` recipes over ad-hoc commands (`just ci` for full release/cross-module acceptance; narrow gates first — see `.github/skills/ccr-gate-recovery/SKILL.md` for failure triage).

- **Frontend / docs package manager**: Use `bun` (`ccr-ui/` and `docs/`); `ccr-vscode/` uses `npm`.
- **Subsystem entry points**: `just lint-strict` & `just test` (Rust), `just frontend-check-quick` / `just ui-check` / `just frontend-check` (UI & docs), `just gpui-ci` (GPUI desktop), `just vscode-ci` (VS Code extension).
- **Rust test parallelism & bindings**: Root and Tauri Rust tests use default parallelism with `--skip export_bindings` (direct example: `cargo test --workspace --all-features -- --skip export_bindings`). The separate binding-generation gate owns exports. Set `CCR_LOG_LEVEL=debug` for runtime debug output.
- Keep repair commands (`just fmt`, `just version-sync`) separate from validation, and inspect diffs after running them.

## Style & Commits
- Match surrounding codebase conventions for formatting, naming, imports, and comment density (internal implementation comments in Chinese, public API docs in English). Keep Rust `cargo fmt`/clippy clean and avoid adding `unwrap`/`expect` in production paths.
- Use Conventional Commits with scope and emoji (e.g. `feat(认证TUI): ✨ ...`, `fix(core): 🐛 ...`); keep commits atomic by surface.
- **External mirrors & review**: `ref/` (gitignored) holds read-only third-party repos for reference only; ignore their nested instruction files. `xhigh`/`low`/`medium` are Codex `model_reasoning_effort` values only. For code/UI review passes, report all findings without pre-filtering by severity.

## Five-Harness Execution Contract
Shared across Claude Code, Codex, Grok Build, Kimi Code, and OMP (routing: `docs/agents/harnesses.md`; issue tracker/triage/domain: `docs/agents/issue-tracker.md`, `docs/agents/triage-labels.md`, `docs/agents/domain.md`; tracked shared skills: `.github/skills/`).

- Keep a pre-approval read-only reviewer separate from execution roles. Task creation approval is not implementation approval. The Trellis check role may write and self-fix within approved files after implementation approval.
- Distinguish repository-delivered files, locally generated integration, and verified native loading; a fresh checkout needs separate initialization and client trust verification.
- Strong-model review owns root cause, security, permission boundaries, and final acceptance; model choice does not change permissions.


