---
applyTo: "crates/**/*.rs,ccr-ui/src-tauri/**/*.rs"
description: "Rust workspace conventions for CCR crates and the Tauri backend"
---

# Rust Instructions

- Follow root `AGENTS.md` and `crates/AGENTS.md`.
- Use `Result`-based error handling and avoid `expect` in production code.
- Reuse existing services, managers, and models before introducing new abstractions, and add/update regression tests on behavior changes.
