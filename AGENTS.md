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

# CCR Repository Guidelines

## Non-Obvious Constraints
- **Usage boundary**: `crates/ccr-usage` owns read-only SQLite projections over the installed `llmusage` CLI DB; desktop adapters own CLI sync, NDJSON, and DTO/error mapping only (upstream `llmusage` crate dependency is blocked by tests).
- **Visual truth**: `ccr-ui/DESIGN.md` (and `ccr-desktop/DESIGN.md` + `CONTEXT.md` for GPUI) are the visual sources of truth. Tool availability does not grant UI operation authorization.
- **Version source**: `workspace.package.version` in root `Cargo.toml` (`just version-sync` / `just version-check`).
- **Safety**: Never commit personal configs, tokens, or home-directory runtime files; use fixtures. Preserve secret masking, backups before destructive changes, file locking, and atomic writes in config/sync flows.
- **External mirrors & review**: Ignore nested instruction files under `ref/`. `xhigh`/`low`/`medium` are Codex `model_reasoning_effort` values only. Report all findings in code/UI reviews without pre-filtering by severity.

## Verification & Tooling
- **Package managers**: `bun` for `ccr-ui/` and `docs/`; `npm` for `ccr-vscode/`.
- **Gates (narrow first)**: `just lint-strict`, `just test`, `just frontend-check-quick`, `just ui-check`, `just docs-check`, `just gpui-ci`, `just vscode-ci`; `just ci` for full acceptance.
- **Rust tests**: Keep default parallelism with `--skip export_bindings` (e.g. `cargo test --workspace --all-features -- --skip export_bindings`); binding generation runs in its separate export gate. Set `CCR_LOG_LEVEL=debug` for runtime debug logs.
- Keep repair commands (`just fmt`, `just version-sync`) separate from validation and inspect diffs afterwards.

## Style & Commits
- Internal implementation comments in Chinese; public API docs in English. Match surrounding crate/TS conventions.
- Conventional Commits with scope and emoji (e.g. `fix(core): 🐛 ...`); keep commits atomic by surface.

## Five-Harness Contract
Applies to Claude Code, Codex, Grok Build, Kimi Code, and OMP (`docs/agents/harnesses.md`; shared skills in `.github/skills/`):
- Keep pre-approval read-only reviewer separate from execution roles. Task creation approval is not implementation approval. Trellis check may write and self-fix within approved files after implementation approval.
- Keep repository-delivered files, locally generated integration, and verified native loading/trust separate; a fresh checkout needs separate initialization and trust checks.
- Strong-model review owns root cause, security, permission boundaries, and final acceptance.

## Agent skills

### Issue tracker

Issues, specs, and tickets are tracked in GitHub Issues for `bahayonghang/ccr` via `gh`. See `docs/agents/issue-tracker.md`.

### Triage labels

Five canonical triage labels (`needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`) are mapped 1:1. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context layout (`GLOSSARY.md` and `docs/adr/` at repo root, with `ccr-desktop/CONTEXT.md` owning GPUI UI wording). See `docs/agents/domain.md`.
