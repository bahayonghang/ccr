# Research

Topic-level research notes.

- Write `.trellis/research/<topic>.md` while investigating.
- A topic may also be a directory: `.trellis/research/<topic>/` for research that
  carries evidence files (captures, CSVs, manifests) next to its notes.
  `mini-trellis migrate` folds each Trellis task into one of these.
- Promote durable contracts into `.trellis/spec/` (short markdown).
- Move finished or stale topics to `.trellis/research/archive/<YYYY-MM>/` (local-only, gitignored; if a topic was tracked, run `git rm -r --cached <old-path>` after moving). SessionStart does not list `archive/`.

`README.md` is not a topic.
