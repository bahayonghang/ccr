# CCR Scripts

Root `scripts/` holds repository-owned maintenance gates. Duty scripts live in
`version/`, `drift/`, `ci/`, and `quality/`. The root layer only has this
catalog, `scripts/__init__.py`, and `scripts/common.py` (`REPO_ROOT`).

Workspace layout used by these scripts:

- Installable CLI crate: `crates/ccr`
- Database crate: `crates/ccr-db`
- Shared types crate: `crates/ccr-types`
- Desktop project: `ccr-desktop` (GPUI)
- VS Code extension: `ccr-vscode`
- Docs, scripts, and examples: root `docs/`, `scripts/`, `examples/`
- Collected artifacts: root `outputs/` when present

> The root `Cargo.toml` is the workspace manifest, not a `cargo install --path`
> target. Install from source with `cargo install --path crates/ccr`.

## version/

Keeps workspace crates, the GPUI desktop and the VS Code extension aligned with the root
`Cargo.toml`.

`SYNC_TARGETS` currently covers:

- `crates/ccr-types/Cargo.toml`
- `crates/ccr-db/Cargo.toml`
- `ccr-desktop/Cargo.toml` (independent `ccr-gpui` package)
- `ccr-vscode/package.json`

```bash
just version-sync
just version-check
bash scripts/version/version-sync.sh --check --verbose
```

```powershell
.\scripts\version\version-sync.ps1 -Check -Verbose
```

`version-sync.bats` and `version-sync.Tests.ps1` live beside the scripts.
Run them with `just test-scripts` when Bats or Pester is installed.

## drift/

Single Python implementations for dependency drift and documentation drift.

- `check_dependency_drift.py` compares root `[workspace.dependencies]` with
  `ccr-desktop/Cargo.toml`, validates
  `scripts/drift/dependency-drift-allowlist.json`, checks MSRV, and rejects
  internal crate dependencies on the umbrella `ccr` facade.
- `check_doc_drift.py` checks the docs Bun pin, lockfile policy and desktop documentation.

```powershell
python scripts/drift/check_dependency_drift.py --verbose
python scripts/drift/check_doc_drift.py --verbose
python -m unittest scripts.drift.test_check_dependency_drift
python -m unittest scripts.drift.test_check_doc_drift
just version-check
just dependency-governance-check
```

## ci/

Hosted workflow governance and product-surface relevance.

- `ci_surface_policy.py` decides whether a pull request is relevant for
  `root`, `gpui`, or `vscode`. Changing
  `scripts/ci/ci_surface_policy.py` makes all three surfaces relevant.
- Required checks: `Root Workspace Required`, `GPUI Required` and `VS Code Required`.
  The root workflow runs `just docs-check`. Tagged releases use `just gpui-package`
  for the desktop and its matching CLI, separate from the standalone CLI and VSIX.
- `install_prebuilt_tool.py` downloads pinned `just`, `cargo-audit`, and
  `cargo-llvm-cov` release binaries. Hosted jobs must not compile those tools.
- `check_workflow_governance.py` checks action pins, pull requests plus
  main pushes, required aggregators, just recipes, coverage policy, and
  serial test annotations.
- README files and prose under `docs/` do not select a surface. Docs package
  and VitePress inputs still do. Workflows do not set `paths:`; a skipped
  workflow would leave the required check pending.

```powershell
python scripts/ci/ci_surface_policy.py --surface root --base <sha> --head <sha>
python scripts/ci/check_workflow_governance.py
python -m unittest scripts.ci.test_check_workflow_governance scripts.ci.test_install_prebuilt_tool
just workflow-governance-check
```

## quality/

Formatting, secret-write policy, coverage thresholds, and Copilot assets.

- `check_json_format.py` formats the explicit human-authored JSON inventory.
- `check_secret_writes.py` rejects direct async writes and
  `AtomicWriter` chains without `.secret(true)` in credential modules.
- `check_coverage_thresholds.py` enforces llvm-cov overall / gateway lines.
- `check-copilot-assets.mjs` checks Copilot workspace files and naming.

```powershell
python scripts/quality/check_json_format.py
python scripts/quality/check_json_format.py --write
python -m unittest scripts.quality.test_check_json_format
python scripts/quality/check_secret_writes.py
node scripts/quality/check-copilot-assets.mjs
just json-format-check
just secret-write-check
just copilot-check
```

## Recommended flow

```bash
# 1. Change the version source
vim Cargo.toml

# 2. Check sync targets
just version-check

# 3. Repair versions when needed
just version-sync
```

## Maintenance

- Keep Bash and PowerShell `version-sync` target lists aligned.
- When a directory moves, update this catalog before changing callers.
- Collect pipeline artifacts under root `outputs/`.
- Python checkers import `REPO_ROOT` from `scripts.common`.
