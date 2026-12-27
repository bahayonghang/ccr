<!-- TRELLIS:START -->
# mini-trellis

Use relevant project knowledge before proposing a design, changing behavior or explaining how the project works. When the current context leaves a gap, open the relevant entry in `.trellis/index.md` or use `mini-trellis-session-insight` for project documents and earlier decisions. Check the source's conditions against the current task. Handle ordinary requests directly.

When the user confirms or corrects a project rule, save it once in the document that owns it unless asked not to save. Use `mini-trellis-remember` (`/mini-trellis:remember` in Claude Code and OpenCode) for ordinary knowledge and project descriptions. Use `mini-trellis-update-spec` for durable contracts and their indexes. Keep conditions, source and implementation status together. Update affected descriptions when behavior changes. Keep task-only decisions and progress in the original plan. A journal entry is optional even with an older guide. Record one on request or for a milestone or handoff worth finding by date. Work with no new knowledge needs no research or journal entry.

Use `mini-trellis-plan` to create a mini task (使用 mini 创建任务) or design a plan. Revise an existing plan at its original path. Use `mini-trellis-task` to find a plan, check its status, or carry out authorized work. A request to find or check a task is read-only.

When the user confirms a choice or changes a plan's scope, update the original plan with the decision and its authorization limits. Verify that each affected request can be followed by name or ID to its work, status and acceptance check. If implementation is also requested, save the decision before or with the first implementation edit and continue within the agreed scope.

Managed by mini-trellis. Edits outside this block are preserved.
<!-- TRELLIS:END -->

# CCR Repository Guidelines

## Non-Obvious Constraints
- **Usage boundary**: `crates/ccr-usage` owns read-only SQLite projections over the installed `llmusage` CLI DB; desktop adapters own CLI sync, NDJSON, and DTO/error mapping only.
- **Visual truth**: `ccr-ui/DESIGN.md` (and `ccr-desktop/DESIGN.md` + `CONTEXT.md` for GPUI) are the visual sources of truth. Tool availability does not grant UI operation authorization.
- **Safety**: Never commit personal configs, tokens, or home-directory runtime files; use fixtures. Preserve secret masking, backups before destructive changes, file locking, and atomic writes in config/sync flows.
- **External mirrors & review**: Ignore nested instruction files under `ref/`. `xhigh`/`low`/`medium` are Codex `model_reasoning_effort` values only. Report all findings in code/UI reviews without pre-filtering by severity.

## Verification Discipline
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

## Agent Skill References
- Issue tracker (`bahayonghang/ccr` via `gh`): `docs/agents/issue-tracker.md`
- Canonical triage labels (1:1 mapping): `docs/agents/triage-labels.md`
- Domain docs (`GLOSSARY.md`, `docs/adr/`, `ccr-desktop/CONTEXT.md`): `docs/agents/domain.md`
