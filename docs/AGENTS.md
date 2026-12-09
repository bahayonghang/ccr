# docs/ Agent Notes

Scoped constraints for `docs/`, supplementing root `AGENTS.md`.

- Keep Chinese (`index.md`, `guide/`, `reference/`) and English (`en/`) pages in parity unless excluded by `scripts/audit-docs.mjs`, and update `.vitepress/config.mjs` when adding/moving/removing navigable pages.
- Verify with `just docs-check` (or `cd docs && bun run audit && bun run build`). Never hand-edit `.vitepress/dist/` or `.vitepress/cache/`.
