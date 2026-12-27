# Dependency Governance

> Root/GPUI dependency drift checks for the independent desktop manifest.

---

## Scenario: Version sync target registry

### 1. Scope / Trigger
- Trigger: changing the root version, either `scripts/version/version-sync` script, or a path listed in `SYNC_TARGETS`.
- `just ci` starts with read-only version validation. `just version-sync` is an explicit maintenance command.

### 2. Signatures
- Windows sync: `scripts/version/version-sync.ps1 [-Check] [-Verbose]`
- Unix sync: `bash scripts/version/version-sync.sh [--check|-c] [--verbose|-v]`
- Root gate: `just version-sync` and `just version-check`

### 3. Contracts
- `SYNC_TARGETS` must list only current canonical version targets that exist in the working tree.
- Keep the GPUI package (`ccr-desktop/Cargo.toml`), shared crates and VS Code extension aligned. Retired `ccr-ui` files are not version targets.
- Keep PowerShell and Bash target lists behaviorally aligned.
- Keep `scripts/version/version-sync.Tests.ps1`, `scripts/version/version-sync.bats`, and `scripts/README.md` aligned with the active target list.

### 4. Validation & Error Matrix
- Target path listed but missing -> fail in `just version-check` and `just version-sync`.
- A required manifest with no parseable version fails validation.
- Bash and PowerShell target lists differ -> cross-platform CI drift risk; update both before accepting the change.
- Tests or README still create/document a removed target -> stale contract; update them with the script change.

### 5. Good/Base/Bad Cases
- Good: changing a GPUI version in isolation fails `just version-check`.
- Bad: requiring a retired frontend package or a UI source constant to establish the product version.

### 6. Tests Required
- Run `./scripts/version/version-sync.ps1 -Check -Verbose` after editing Windows sync behavior.
- Run `bash -n scripts/version/version-sync.sh` after editing Bash sync behavior.
- Run `just version-check` to prove the first `just ci` step succeeds without rewriting version files. Run `just version-sync` only when a version update is authorized.
- Run final `just ci` for release-ready version-sync changes.
## Scenario: Root/GPUI dependency drift gate

### 1. Scope / Trigger
- Trigger: changing root `[workspace.dependencies]`, `ccr-desktop/Cargo.toml`, or dependency-governance scripts.
- Security updates to either `Cargo.lock` also require verification of both independent lockfiles.
- GPUI is an independent workspace that shares Rust dependencies and path crates with the CLI.
- The gate detects new repeated dependency version drift before CI or release builds silently diverge.

### 2. Signatures
- Canonical validator: `python scripts/drift/check_dependency_drift.py [--verbose]`
- Metadata: `scripts/drift/dependency-drift-allowlist.json`
- Development toolchain source: `rust-toolchain.toml` with channel `1.98.0`; crate manifests independently keep `rust-version = "1.95"`.
- Desktop exception constants: `DESKTOP_MSRV = "1.100"` and `DESKTOP_TOOLCHAIN = "1.100.1"` in `scripts/drift/check_dependency_drift.py` (`validate_desktop_pin`).
- Hosted MSRV gate: `.github/workflows/ci.yml` job `workspace-msrv` explicitly uses Rust `1.95.0` and runs `cargo check --workspace --all-targets --all-features`.
- Root gate: `just version-check` must invoke the Python dependency drift checker for Windows, Linux, and macOS recipe variants.
- `just audit` checks the root lock and invokes `just gpui-audit` for `ccr-desktop/Cargo.lock`. Record the advisory database revision and whether fetching succeeded.

### 3. Contracts
- Parse root `Cargo.toml` `[workspace.dependencies]`.
- Parse `ccr-desktop/Cargo.toml` `[dependencies]`.
- Compare only dependencies repeated in both manifests.
- Matching versions pass.
- Non-matching versions pass only if the JSON allowlist supplies non-empty `owner`, `rationale`, and ISO `expires` fields.
- Expired, duplicate, stale, or ownerless exceptions fail; active exceptions must not exceed `max_active_exceptions` (currently 3).
- A stale allowlist entry fails when the dependency disappears from either manifest or the two versions become equal.
- Every root workspace crate must declare MSRV 1.95; upgrading the ordinary CI compiler must not rewrite these declarations.
- `ccr-desktop/Cargo.toml` declares `rust-version = "1.100"` and `ccr-desktop/rust-toolchain.toml` pins `1.100.1`. Missing files or drift fail validation. The GPUI workspace has its own lockfile and target directory. Record toolchain changes in `ccr-desktop/dependencies.md`.
- Root workspace development and release jobs use the `1.98.0` development pin. The dedicated root `workspace-msrv` job stays on `1.95.0`, and `root-required` must fail closed when it fails.
- Windows recipes call `python`; Linux and macOS recipes call `python3`. Both invoke the same Python validator.
- For a narrow security update, record each lockfile's before/after package versions, checksums, dependency lists, and package count. Verify checksums against the registry. Preserve existing audit warnings and failed attempts; do not add ignores to obtain a passing result.
- A vulnerable package in a lockfile does not establish that the package is active in the built feature/target graph. Record that boundary separately from the audit result. A successful development-toolchain check does not replace the MSRV check.

### 4. Validation & Error Matrix
- Root Cargo manifest missing -> fail.
- GPUI Cargo manifest missing -> fail.
- `[workspace.dependencies]` cannot be parsed -> fail.
- GPUI `[dependencies]` cannot be parsed -> fail.
- Repeated dependency versions differ and dependency is not allowlisted -> fail.
- Allowlisted dependency is no longer repeated -> fail.
- Allowlisted dependency versions now match -> fail until the allowlist entry is removed.
- Exception owner/rationale missing, expiry invalid/past, or active count above 3 -> fail.
- Crate MSRV differs from 1.95 or development toolchain differs from 1.98.0 -> fail.
- `ccr-desktop/Cargo.toml` `rust-version` differs from 1.100, `ccr-desktop/rust-toolchain.toml` channel differs from 1.100.1, or either file is missing -> fail.
- An ordinary root workspace job uses a Rust version other than 1.98.0, the explicit MSRV job is missing/not 1.95.0, or `root-required` omits it -> fail.
- Only one independent lockfile audited, fetch failed, or the checked lockfile differs from the delivered file -> incomplete security evidence.

### 5. Good/Base/Bad Cases
- Good: `serde` repeats with the same version in both manifests.
- Good: `rust-toolchain.toml` and ordinary CI use 1.98.0 while crate `rust-version` remains 1.95 and the dedicated MSRV job compiles all workspace targets on 1.95.0.
- Base: `toml` differs with owner `desktop-platform`, a migration rationale, and a future expiry while parser compatibility is being evaluated.
- Bad: adding `anyhow = "1.0.90"` to GPUI while root workspace uses `1.0.102` without an allowlist reason.
- Bad: leaving an allowlist entry after the GPUI version is aligned with root.
- Bad: duplicating parsing logic outside the Python validator or leaving an exception without an accountable owner and expiry.
- Bad: raising `rust-version` because the development compiler was upgraded, or changing every hosted job to 1.98.0 without retaining an executable 1.95.0 MSRV gate.
- Base: GPUI has a separate toolchain pin; never raise the root MSRV to match it.

### 6. Tests Required
- Run `python scripts/drift/check_dependency_drift.py --verbose` after validator, manifest, toolchain, or exception changes.
- Run `python -m unittest scripts.drift.test_check_dependency_drift scripts.ci.test_check_workflow_governance` after changing the development/MSRV split.
- Verify each Rust surface with its own toolchain. A successful root 1.98 build is not MSRV evidence.
- Run `just version-check` to prove the root gate includes version, doc, and dependency drift checks.
- Run `git diff --check` before commit.

### 7. Wrong vs Correct
#### Wrong
```bash
# Independent platform parser with a separate inline allowlist.
declare -A ALLOWED_DRIFT=([toml]="temporary")
```

#### Correct
```bash
python3 scripts/drift/check_dependency_drift.py "$@"
```

## Scenario: Docs package manager and lock authority

### 1. Scope / Trigger
- Trigger: changing `docs/package.json`, docs dependency installation/build recipes, `docs/README.md`, or `scripts/drift/check_doc_drift.py`.
- Applies because the VitePress site uses Bun in CI and `docs/bun.lock` is its only maintained dependency resolution.

### 2. Signatures
- Manifest: `docs/package.json`.
- Canonical Bun toolchain pin: `docs/package.json#packageManager`.
- Lock authority: `docs/bun.lock`.
- Focused build: `cd docs && bun install --frozen-lockfile && bun run audit && bun run build`.
- Root recipes: `just docs` and `just docs-check`.
- Drift gate: `python scripts/drift/check_doc_drift.py --verbose`, included by `just version-check`.

### 3. Contracts
- Do not create or maintain `docs/package-lock.json`; npm is not a second docs dependency authority.
- Pin Bun to an exact `bun@x.y.z` version in the docs manifest.
- Root docs recipes install from `docs/bun.lock` with `bun install --frozen-lockfile` before building or auditing.
- `docs/README.md` must state that `docs/bun.lock` is the only maintained docs dependency lockfile.
- Keep npm usage under `ccr-vscode/` independent; the docs lock policy must not rewrite the extension's npm workflow.

### 4. Validation & Error Matrix
- `docs/bun.lock` missing -> docs drift gate fails.
- `docs/package-lock.json` exists, including as ignored local residue -> docs drift gate fails.
- README omits the lock authority statement -> docs drift gate fails.
- Missing or non-exact Bun version -> docs drift gate fails.
- Manifest and lock disagree -> frozen Bun install fails without rewriting the lock.
- A docs recipe invokes npm -> reject as a second resolver path even if the current build succeeds.

### 5. Good/Base/Bad Cases
- Good: `just docs` runs a frozen Bun install followed by `bun run build`.
- Base: `docs/.gitignore` keeps `package-lock.json` ignored while the drift gate also rejects a locally generated copy.
- Bad: `npm install` in a root docs recipe, or keeping both `docs/bun.lock` and `docs/package-lock.json` as dependency authorities.
- Bad: removing npm commands from `ccr-vscode/`; that package intentionally keeps its own npm lock authority.

### 6. Tests Required
- `python -m unittest scripts.drift.test_check_doc_drift` covers missing docs files, forbidden docs npm lock, missing README authority, and the happy path.
- `python scripts/drift/check_doc_drift.py --verbose` and `just version-check` prove the repository state follows the lock policy.
- `cd docs && bun install --frozen-lockfile && bun run audit && bun run build` and `just docs-check` validate the focused docs path.
- Run final `just ci` for release-ready governance changes.

### 7. Wrong vs Correct
#### Wrong
```just
docs:
    cd docs && npm install && npm run build
```

#### Correct
```just
docs:
    cd docs && bun install --frozen-lockfile && bun run build
```

## Scenario: SQLite native link compatibility

### 1. Scope / Trigger
- Trigger: changing `rusqlite`, `r2d2_sqlite`, `ccr-core`, `ccr-db`, `ccr-checkin`, or the desktop manifest's direct `rusqlite`.
- Applies because `rusqlite` and `r2d2_sqlite` both resolve through `libsqlite3-sys`, whose `links = "sqlite3"` contract allows only one version in a Cargo dependency graph.
- CI covers two independent locks: `Cargo.lock` and `ccr-desktop/Cargo.lock`. Each must hold exactly one `libsqlite3-sys`.

### 2. Signatures
- Root workspace dependency: `Cargo.toml` `[workspace.dependencies]` has `rusqlite = { version = "...", features = ["bundled", "functions"] }` and `r2d2_sqlite = "..."`.
- Desktop dependency: `ccr-desktop/Cargo.toml` has a direct exact `rusqlite = { version = "=...", features = ["bundled", "functions"] }` on the same version as the root.
- Current compatibility pair (2026-12-07, #326): upstream crates.io `r2d2_sqlite = "0.38.0"` pairs with `rusqlite = "0.43.0"` / `libsqlite3-sys = "0.40.0"`.
- No workspace has a `[patch.crates-io]` entry or local copy for `r2d2_sqlite`.

### 3. Contracts
- Keep every direct `rusqlite` requirement on the `rusqlite` minor line that the selected `r2d2_sqlite` requires.
- If `rusqlite` must move to a newer minor line, first verify that a crates.io `r2d2_sqlite` release depends on that line, then bump both together in root and desktop.

### 4. Validation & Error Matrix
- Root/GPUI `rusqlite` differs -> dependency drift script fails unless explicitly reviewed and allowlisted.
- Direct `rusqlite` on a different minor line than `r2d2_sqlite` requires -> Cargo fails dependency resolution with duplicate `links = "sqlite3"`.
- Desktop `rusqlite` bumped alone can still break full resolution because path crates share the workspace requirement in the same graph.

### 5. Good/Base/Bad Cases
- Good: root and desktop all use `rusqlite 0.43.0` with upstream `r2d2_sqlite = "0.38.0"`; each lock has one `libsqlite3-sys 0.40.0`.
- Base: bump `rusqlite` only after a compatible pool dependency is published and verified.
- Bad: bumping only direct `rusqlite` because the drift check passes, while `r2d2_sqlite` still pulls an older `rusqlite` minor line.

### 6. Tests Required
- Run `cargo metadata --locked --format-version 1` for all three manifests after dependency edits to catch resolver failures.
- Count `name = "libsqlite3-sys"` in all three locks; each must be exactly 1.
- Run `just lint-strict`, `just test` and `just gpui-ci` for the pool, migration and backup tests in both graphs.
- Run `just dependency-governance-check` and `just version-check` when root/GPUI dependency versions changed.
- Run final `just ci` for release-ready dependency edits.

### 7. Wrong vs Correct
#### Wrong
```toml
rusqlite = { version = "0.43.0", features = ["bundled", "functions"] }
r2d2_sqlite = "0.37.2" # requires rusqlite 0.42 -> duplicate links = "sqlite3"
```

#### Correct
```toml
rusqlite = { version = "0.43.0", features = ["bundled", "functions"] }
r2d2_sqlite = "0.38.0"
```

## Scenario: Tauri JavaScript and Rust version alignment

### 1. Scope / Trigger
- Trigger: changing `ccr-ui/package.json`, `ccr-ui/bun.lock`, `ccr-ui/src-tauri/Cargo.toml`, or any recipe that runs `tauri build`.
- Applies because Tauri's build-time package check compares the Rust `tauri` crate with installed JavaScript Tauri packages before bundling installers.

### 2. Signatures
- JavaScript runtime dependency: `ccr-ui/package.json` `dependencies["@tauri-apps/api"]`.
- JavaScript CLI dependency: `ccr-ui/package.json` `devDependencies["@tauri-apps/cli"]`.
- Rust runtime dependency: `ccr-ui/src-tauri/Cargo.toml` `tauri = { version = "=<major>.<minor>.<patch>", ... }`.
- Verification command: `cd ccr-ui && bun run tauri info`.

### 3. Contracts
- Keep `@tauri-apps/api` on the same major/minor line as the Rust `tauri` crate.
- Keep `@tauri-apps/cli` on the same major/minor line as the Rust `tauri` crate.
- Patch versions do not have to match exactly; npm and crates.io may publish different patch sets for the same minor line.
- Refresh `ccr-ui/bun.lock` with `bun install` after changing package versions.

### 4. Validation & Error Matrix
- Rust `tauri = 2.11.x` with `@tauri-apps/api = 2.10.x` -> `tauri build` fails with "Found version mismatched Tauri packages".
- Pinning `@tauri-apps/api` to a non-existent patch such as `2.11.2` -> `bun install` fails because that package version is unavailable.
- Updating `package.json` without `bun.lock` -> install/build can continue resolving the old JavaScript package version.
- Matching major/minor lines, for example Rust `tauri = 2.11.2` and `@tauri-apps/api = 2.11.0` -> build-time version check passes.

### 5. Good/Base/Bad Cases
- Good: `tauri = "=2.11.2"`, `@tauri-apps/api = "2.11.0"`, and `@tauri-apps/cli = "2.11.2"`.
- Base: CLI patch equals Rust patch while API uses the latest published patch on the same minor line.
- Bad: leaving `@tauri-apps/api = "2.10.1"` after bumping Rust `tauri` to `2.11.x`.
- Bad: guessing that every Rust Tauri patch has a matching `@tauri-apps/api` patch without checking npm availability.

### 6. Tests Required
- Run `cd ccr-ui && bun install` after package version edits.
- Run `cd ccr-ui && bun run tauri info` to inspect resolved Rust and JavaScript Tauri package versions.
- Run `cd ccr-ui && bun run tauri:build` or root `just tauri-build` to prove the bundling path passes the mismatch check.
- Run `git diff --check` before commit.

### 7. Wrong vs Correct
#### Wrong
```json
"@tauri-apps/api": "2.10.1"
```

#### Correct
```json
"@tauri-apps/api": "2.11.0"
```

## Scenario: Unsigned release accepted-risk boundary

### 1. Scope / Trigger
- Trigger: changing `.github/workflows/release.yml`, checksum publication,
  GPUI/VSIX signing configuration, release copy, or updater dependencies.
- Applies because the user explicitly accepts unsigned release artifacts. This
  is a residual risk decision, not proof that publisher identity is verified.

### 2. Signatures
- Release workflow: `.github/workflows/release.yml`, triggered by `v*` tags.
- Integrity artifacts: per-artifact `*.sha256` files generated by `sha256sum`
  or `shasum -a 256`.
- `version` checks the tag against the root workspace and synchronized package versions before upload. CLI and VSIX run independently after this check.
- `build-gpui` uses the desktop toolchain and `just gpui-package` on Linux x86_64, Windows AMD64 and macOS ARM64. Publish each host ZIP and its `.sha256` together. Never replace its hash-bound CLI with the standalone release archive.
- No updater metadata or legacy Tauri packaging is part of a release.
- Local validation: `actionlint .github/workflows/release.yml` and
  `python scripts/ci/check_workflow_governance.py`.

### 3. Contracts
- macOS, Windows, and VSIX release artifacts may remain unsigned. The workflow
  must not require signing identities, certificate secrets, publisher tools,
  notarization, or attestation as a publication precondition.
- SHA-256 proves file integrity only. Release copy must state that it does not
  authenticate the publisher and must not describe artifacts as signed,
  notarized, attested, or publisher-verified.
- The updater remains disabled while artifacts have no authenticated update
  manifest. Enabling an updater requires a new explicit security decision and
  a verifier whose failure leaves the installed version unchanged.
- Audit finding P2-14 remains `ACCEPTED_RISK`, never `PASS`, while real platform
  and publisher signatures are absent.

### 4. Validation & Error Matrix
- Certificate/sign-tool requirement in the workflow -> reject unless the user
  supplies a new identity model and explicitly reopens signing work.
- Release copy claims publisher identity from a checksum -> reject as false
  authentication.
- Updater dependency or config appears without an authenticated manifest
  verifier -> reject; keep the updater disabled.
- Missing checksum generation or publication -> fail the unsigned release
  integrity baseline.
- Signing identities remain absent -> expected under this accepted-risk model;
  do not convert P2-14 to `PASS`.

### 5. Good/Base/Bad Cases
- Good: unsigned archives and VSIX files ship with SHA-256 files and an explicit
  warning that checksums do not prove publisher identity.
- Base: local development packages remain unsigned and use no updater metadata.
- Bad: calling a checksum-only artifact "signed" or "verified publisher".
- Bad: enabling desktop updater endpoints because transport checksums exist.

### 6. Tests Required
- `go run github.com/rhysd/actionlint/cmd/actionlint@v1.7.7 .github/workflows/release.yml`
  validates the release workflow when `actionlint` is not installed directly.
- `python -m unittest scripts.ci.test_check_workflow_governance` and
  `python scripts/ci/check_workflow_governance.py` validate pinned actions and
  workflow governance.
- Verify `just gpui-package` produces an unsigned ZIP with the desktop, matching sidecar, license and manifest. Validate both hashes before publishing.
- Run `just ci-governance-check` and final `just ci` before delivery.

### 7. Wrong vs Correct
#### Wrong
```markdown
SHA256 verified: this artifact is signed by the CCR publisher.
```

#### Correct
```markdown
This artifact is unsigned. SHA256 verifies file integrity only and does not
authenticate the publisher; automatic updates remain disabled.
```

## Scenario: Hosted workflow, tool pin, and coverage governance

### 1. Scope / Trigger
- Trigger: changing `.github/workflows/**`, `justfile`, `ccr-desktop/justfile`, coverage recipes, action pins, or test parallelism.
- Applies because hosted checks must call repository-owned gates and must not silently weaken local acceptance.

### 2. Signatures
- Governance validator: `python scripts/ci/check_workflow_governance.py`.
- Relevance resolver: `python scripts/ci/ci_surface_policy.py --surface <root|gpui|vscode> --base <sha> --head <sha>`; writes `relevant=true|false` to `$GITHUB_OUTPUT`.
- Coverage validator: `python scripts/quality/check_coverage_thresholds.py <report.json> [--overall 70] --gateway 85 --gateway-pattern <path>`.
- Local checks: `just ci-governance-check`, `just audit`, `just gpui-ci`, `just docs-check`, `just coverage-rust`, `just vscode-coverage` and `just vscode-ci`.
- Hosted files: `ci.yml`, `gpui-ci.yml` and `vscode-ci.yml`.

### 3. Contracts
- Third-party `uses:` references are immutable 40-character commit SHAs; version comments are review hints, not executable refs.
- Workflow YAML must reject duplicate mapping keys. Pull requests to `main`, `develop`, and `dev` always instantiate the three stable required contexts; product path filters live only in `SURFACE_PATHS`. Quality workflows (`ci.yml`, `gpui-ci.yml`, `vscode-ci.yml`) run on pull requests to `main`, `develop`, and `dev`, and on pushes to `main` only; cancel-in-progress applies only to `pull_request`. `release.yml` remains tag-push only.
- Stable branch-protection contexts are `Root Workspace Required`, `GPUI Required`, and `VS Code Required`. Each is a final aggregator: irrelevant changes pass after change detection, while relevant changes pass only when every heavy validation, coverage, audit, and platform matrix dependency succeeds.
- Change detection checks out full history and uses the pull request's merge-base diff (`base...head`). Changing `scripts/ci/ci_surface_policy.py` makes all three surfaces relevant. Detection failure must fail the aggregator; an empty or failed relevance output must never silently skip a required validation.
- Root Rust development, ordinary CI, and release jobs are pinned to 1.98.0; crate MSRV stays at 1.95 and `ci.yml` retains a required Rust 1.95.0 workspace check. Bun is pinned to 1.4.0, Node to 24.20.0, just to 1.58.0, and cargo-llvm-cov to 0.9.0.
- `docs/package.json#packageManager` is the canonical Bun version. Root quality runs `just docs-check`, installs Bun for OMP and docs, and uses Node for Copilot checks.
- Dependabot checks GitHub Actions, Cargo for `/` and `/ccr-desktop`, Bun for `/docs` and npm for `/ccr-vscode` monthly. Validate the matching lockfiles and package manager declarations. Local checks do not prove hosted updates succeeded.
- Root Rust and VS Code line coverage must be at least 70%; the root process gateway must reach 85%.
- Root workspace tests use default parallelism. `scripts/ci/check_workflow_governance.py` counts `#[serial]` / `#[serial_test::serial]`; current and target counts are both 0.
- GPUI validation uses Rust 1.100.1 on Linux, macOS and Windows. Run `just gpui-audit` and `just gpui-ci` against the independent workspace. No Tauri or React checkout artifacts, bindings, installers or tests are CI inputs.
- Windows/Linux/macOS `just ci` runs `gpui-ci` once (fmt-check, check, Clippy, tests with stack budget, release build), then `docs-check` and `vscode-ci`. A failed desktop test stops the aggregate.
- Root and GPUI Rust tests keep default parallelism and `--skip export_bindings`.
- Windows/Linux/macOS `ci` validates source without running `version-sync` or `fmt`. The aggregate uses `version-check` and `fmt-check`; the repair recipes remain separate, explicit commands. Preserve the same ordered checks and first failure exit on all three platforms.
- The aggregate includes OMP injection, shared harness, Copilot and skill pack checks plus final VSIX inventory validation.
- `audit` scans both `Cargo.lock` and `ccr-desktop/Cargo.lock`. A missing cargo-audit prerequisite fails with installation guidance; the check must not install a global tool. Preserve advisory warnings and database-fetch failures.
- Hosted OS lanes, root coverage, MSRV, native window behavior and remote branch protection need separate evidence. Tag-only release packaging runs separately from GPUI validation.
- Claude Code, Codex, Grok Build, Kimi Code, and OMP use the same audit policy. Each security update records advisory IDs, old/new versions, dependency chains, development/runtime scope, and verified registry integrity. Keep production reachability and native client validation as separate evidence fields.
- Audit results are time-specific evidence. If a later audit fails with unchanged lockfile hashes, preserve both receipts and capture advisory publication times. Do not infer that the advisories were newly published. Recheck all affected ranges, parent compatibility, and archive integrity before a patch; rerun the failed aggregate after the scoped checks pass.
- Bun manifests use only top-level overrides. Do not force one `brace-expansion` major across `minimatch` 3.x/9.x/10.x: 5.x exports `{ expand }`, while the legacy consumers require the module itself as a function. When a nested copy needs a patched release, bump that lockfile path inside its existing major instead of adding a Bun patch or alias.

### 4. Validation & Error Matrix
- Mutable action tag, duplicate YAML key, missing workflow, missing branch/relevance policy, PR-level `paths` filter, or missing local recipe -> governance check fails.
- Relevant product job fails/skips/cancels -> its stable required aggregator fails.
- Irrelevant product change -> heavy jobs skip, but the stable required aggregator completes successfully so branch protection never waits for a missing context.
- Root/VS Code line coverage below 70 -> corresponding coverage recipe fails.
- Root gateway below 85 or gateway path not found -> coverage validator fails closed.
- Global `--test-threads=1` or serial annotation count above 0 -> governance check fails.
- Missing GPUI matrix result, downgraded local desktop validation or missing docs gate -> fail.
- Required branch protection not readable/configured -> local files may pass, but repository-setting evidence remains `UNVERIFIED`.

### 5. Good/Base/Bad Cases
- Good: hosted workflow calls `just coverage-rust`; local and hosted execute the same threshold script.
- Good: GPUI runs through the child justfile from `ccr-desktop` so Cargo reads its own toolchain and lockfile.
- Good: a `ccr-vscode/**` PR runs VS Code validation/coverage before `VS Code Required` succeeds.
- Base: each nested `brace-expansion` resolution follows its resolved parent's range. Retained dependency patches have independent inventory checks and consume no advisory exception.
- Bad: keeping a PR-level `paths` filter on a branch-protected workflow, because an unrelated PR never creates the required context and remains pending forever.
- Bad: copying lint/test commands into workflow YAML, pinning `actions/checkout@v6`, lowering the gateway threshold, or globally overriding all `brace-expansion` consumers to 5.x.

### 6. Tests Required
- `python -m unittest scripts.ci.test_check_workflow_governance` -> path matching, event parsing, and duplicate-key cases pass.
- `python -m unittest scripts.ci.test_architecture_contract_gates` exercises the real parent and child aggregate recipes with successful and failing desktop commands. It proves propagation, not Rust suite success.
- The workflow governance suite covers canonical toolchain pins, surface relevance, matrix requirements, and local aggregate ordering.
- `python scripts/ci/check_workflow_governance.py` validates action references, stable relevance routing, required Rust MSRV lane and parallel tests.
- `just ci-governance-check` -> dependency and workflow checks pass.
- `just coverage-rust` and `just vscode-coverage` -> configured thresholds pass.
- Run final `just ci` for integrated verification.
- Inspect an actual relevant PR across Linux, Windows, and macOS, then query `main` and `dev` protection for all three exact context names; do not infer remote configuration from workflow files.

### 7. Wrong vs Correct
#### Wrong
```yaml
on:
  pull_request:
    paths: ['ccr-vscode/**']
jobs:
  test:
    steps:
      - uses: actions/checkout@v6
      - run: cargo test --workspace -- --test-threads=1
```

```json
{"overrides":{"brace-expansion":"5.0.8"}}
```

#### Correct
```yaml
on:
  pull_request:
    branches: [main, develop, dev]
# Heavy-job relevance comes from scripts/ci/ci_surface_policy.py; the required
# aggregator is always created.
jobs:
  root-required:
    name: Root Workspace Required
    if: ${{ always() }}
    needs: [changes, workspace-quality]
    runs-on: ubuntu-24.04
    steps:
      - run: test "${{ needs.workspace-quality.result }}" = success
```

```sh
just gpui-audit
just gpui-ci
just docs-check
```
## Scenario: internal crates do not depend on the umbrella facade

### 1. Scope / Trigger

- Trigger: adding or changing a dependency in `crates/*/Cargo.toml` or changing
  `scripts/drift/check_dependency_drift.py`.

### 2. Signatures

- Validator: `internal_umbrella_dependents(root) -> list[str]`.
- Gate: `just dependency-governance-check`.

### 3. Contracts

- Recursively inspect normal, development, build, and target-specific
  dependency tables in every internal crate manifest.
- `crates/ccr/Cargo.toml` is the umbrella package itself and is excluded.
- Internal crates import the owning domain crate (`ccr-cli`, `ccr-core`,
  `ccr-db`, and so on), never `ccr`. Any exception requires an explicit path in
  `INTERNAL_UMBRELLA_ALLOWLIST` and a reviewed compatibility rationale.

### 4. Validation & Error Matrix

- Internal manifest declares dependency key `ccr` -> fail with the manifest
  path and narrow-crate instruction.
- Dependency named `ccr-core` or another prefix match -> pass.
- Target-specific `ccr` dev dependency -> fail like a top-level dependency.

### 5. Good/Base/Bad Cases

- Good: an integration test imports `ccr_cli::services` directly.
- Base: the root `ccr` facade depends on its domain crates.
- Bad: an internal crate adds `ccr = { path = "../ccr" }` for convenience.

### 6. Tests Required

- `python -m unittest scripts.drift.test_check_dependency_drift` covers direct,
  target-specific, prefix, and root-facade cases.
- Run `just dependency-governance-check` and `just version-check`.

### 7. Wrong vs Correct

#### Wrong

```toml
[dev-dependencies]
ccr = { path = "../ccr" }
```

#### Correct

```toml
[dev-dependencies]
ccr-cli = { workspace = true }
```
