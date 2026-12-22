# GitHub Copilot Workspace Instructions

Follow root `AGENTS.md` and nearby scoped `AGENTS.md` before editing; do not add dependencies without an explicit request.

## Boundaries

- GitHub Copilot workspace customization lives under `.github/`; tracked shared skills live only in `.github/skills/` (tool-local `.codex/skills/` and `.claude/skills/` are git-ignored).
- Codex CLI runtime/config lives under `~/.codex/`; CCR Unified Codex profiles live under `~/.ccr/platforms/codex/profiles.toml`.
- Keep GitHub Copilot and Codex CLI distinct—they are separate products with separate customization surfaces.

## Scoped Instructions

- Rust workspace: [`./instructions/rust.instructions.md`](./instructions/rust.instructions.md)
- UI and extension work: [`./instructions/ui.instructions.md`](./instructions/ui.instructions.md)
- Docs and terminology: [`./instructions/docs.instructions.md`](./instructions/docs.instructions.md)
