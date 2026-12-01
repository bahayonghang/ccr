# docs/ Agent Notes

Scoped constraints for the VitePress documentation site (`docs/`), supplementing root `AGENTS.md`.

- Keep Chinese (`index.md`, `guide/`, `reference/`) and English (`en/`) active pages in locale parity unless explicitly excluded by `scripts/audit-docs.mjs`.
- Update `.vitepress/config.mjs` whenever adding, moving, or removing navigable pages, and avoid documenting commands absent from the `justfile` or `package.json` scripts.
- Verify docs changes with `bun run build && bun run audit` inside `docs/` (or root `just docs-check`).
- Never hand-edit generated output under `.vitepress/dist/` or `.vitepress/cache/`.
