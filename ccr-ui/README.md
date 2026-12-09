# CCR UI - React 19 + Tauri Desktop

> CCR Desktop UI for advanced AI CLI configuration, runtime monitoring, sync, and usage insight workflows.

[![Version](https://img.shields.io/badge/version-7.5.1-blue.svg)](../Cargo.toml)
[![React](https://img.shields.io/badge/React-19.3-61DAFB.svg)](https://react.dev/)
[![Tauri](https://img.shields.io/badge/Tauri-2.11-FFC131.svg)](https://tauri.app/)
[![TypeScript](https://img.shields.io/badge/TypeScript-6.0-3178C6.svg)](https://www.typescriptlang.org/)

## Current contract

- **Primary runtime**: Tauri desktop app. UI commands call the Rust backend through Tauri invoke APIs.
- **Web runtime**: Vite dev/preview surface for frontend iteration, visual checks, and smoke tests. Tauri-only invoke paths may be unavailable in a plain browser.
- **Package manager**: Bun is the only maintained frontend package manager. bun.lock is the dependency source of truth, and npm lockfiles are not maintained.
- **Design direction**: Airy-glass workbench for advanced AI CLI power users (source of truth: [`./DESIGN.md`](./DESIGN.md)); avoid generic SaaS, nested glass, mascot, `guofeng`, or `neko` branches.

## Requirements

| Tool | Required version / source |
| --- | --- |
| Bun | `bun@1.4.0` from `package.json#packageManager` |
| Node.js | Use the version bundled/required by the installed Bun and tooling |
| Rust | `>= 1.95` from `src-tauri/Cargo.toml#rust-version` |
| Rust edition | Edition 2024 |
| Tauri | 2.x, pinned in `src-tauri/Cargo.toml` and `package.json` |

Platform desktop dependencies still follow the official Tauri 2 prerequisites for Linux, macOS, and Windows.

## Install

```bash
cd ccr-ui
bun install --frozen-lockfile
```

Do not generate or commit npm lockfiles for this package.

## Development

### Desktop app

```bash
cd ccr-ui
bun run tauri:dev
```

### Web preview

```bash
cd ccr-ui
bun run dev:web -- --host 127.0.0.1 --strictPort
```

Open <http://127.0.0.1:5173/> for browser-based UI inspection. Treat failures in Tauri-only API calls as browser runtime limitations unless the task explicitly targets web compatibility.

## Verification

Run the smallest relevant check first:

```bash
# frontend
bun run type-check
bun run lint
bun run test
bun audit --audit-level=high

# Tauri backend from ccr-ui/
bun run tauri:check
bun run tauri:test

# root-level quick checks from repository root
just version-check
just frontend-check-quick
just ui-check
```

`bun run lint` is no-fix and safe for CI. Use `bun run lint:fix` only when intentionally mutating files locally.

## Build

```bash
# web bundle
bun run build:web

# desktop bundle
bun run build:desktop
```

Desktop artifacts are emitted under `src-tauri/target/release/bundle/`.

## Project map

```text
ccr-ui/
├── src/                 # React 19 application (TanStack Query, Zustand, React Router)
│   ├── shell/           # App bootstrap, layout chrome, router, route catalog, shell stores
│   ├── features/        # Domain views and feature components
│   ├── api/             # Tauri domain wrappers, generated typed clients, and frozen facade
│   ├── ui/              # Shared Radix-backed UI primitives
│   ├── types/           # TypeScript contracts and ts-rs generated bindings
│   ├── i18n/            # zh-CN / en-US localization catalogs
│   ├── styles/          # Semantic tokens and base styles
│   └── main.tsx         # Frontend entrypoint
├── src-tauri/           # Tauri Rust backend and desktop configuration
├── tests/               # Frontend smoke, architecture, and i18n tests
├── scripts/             # UI automation, boundary checks, and bundle checks
├── bun.lock             # Maintained JS dependency lockfile
├── package.json         # Bun scripts and frontend manifest
└── justfile             # UI-local command runner
```

## Core modules

- **Dashboard / Home**: runtime overview and navigation.
- **Claude Code**: profiles, settings, MCP, agents, plugins, usage insight.
- **Codex**: profiles, MCP, agents, slash commands, plugins, usage insight.
- **Gemini CLI / Antigravity / OpenCode**: configuration and compatibility workflows.
- **Command center**: controlled CLI command execution surface.
- **Sync / WebDAV**: configuration backup and restore workflows.
- **Usage analytics**: llmusage-backed local usage import and dashboards.

## API boundary

The current UI API layer is Tauri-first:

- `src/api/index.ts` is the main import surface for UI code.
- Domain APIs live under `src/api/domains/*` and generated clients under `src/api/generated/*`.
- `src/api/tauri.ts` remains a frozen compatibility facade; add new domain APIs under `src/api/domains/*`.

## Related docs

- Root repository guide: [`../AGENTS.md`](../AGENTS.md)
- UI agent notes: [`./AGENTS.md`](./AGENTS.md)
- Visual design source of truth: [`./DESIGN.md`](./DESIGN.md)
- UI engineering docs: [`./docs/README.md`](./docs/README.md)
- Root docs site: [`../docs/`](../docs/)

---

Made with React 19, Tauri 2, TypeScript 6.0, Bun, and the airy-glass workbench design system.
