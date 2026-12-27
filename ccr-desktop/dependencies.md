# GPUI Kit 1.1.0 and D-Bus security

`gpui-kit =1.1.0` keeps the `gpui-pre` feature name but selects official GPUI
0.3.0. Its Windows backend requires `windows` 0.62 and `accesskit_windows`
0.34. Use the existing 0.34.0 UIA close-race fix from before #325, not the
0.35 adapter for the older Kit. The independent Rust 1.100.1 pin is unchanged.

Linux Secret Service and notifications use the fixed `zbus` 6.9.0. The AT-SPI
and portal dependencies still require 5.x. Until they migrate or a fixed 5.x
is [released upstream](https://github.com/z-galaxy/zbus/issues/2264), the desktop
workspace patches **only** 5.19.0 with the library sources from the MIT-licensed
[registry archive](https://crates.io/crates/zbus/5.19.0) (SHA-256
`5db4be7c075cb421e4b7ee645541604239bd243ba7c357511f4ff3a74b555907`).
The manifest omits upstream test, example and bench targets and their development
dependencies. The [RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724)
backport consumes extensions, rejects reserved code zero and masks unknown flag
bits. `cargo audit` does not check local path packages. Run `cargo test --locked
--test zbus_header -- --skip export_bindings` here to exercise the decoder, not
just the lockfile. Remove the patch and test-only dependency once the normal
Linux graph uses only patched registry versions.

## Historical dependency decisions

# Direct dependency decision — 2026-10-17

> The Kit version, features and MSRV below were superseded on 2026-12-07; see
> [GPUI Kit 0.12.0 upgrade](#gpui-kit-0120-upgrade--2026-12-07).

Checked the official [crates.io API](https://crates.io/api/v1/crates/gpui-kit) on the implementation day.
`max_stable_version` and `newest_version` both returned **0.7.3**, published
2026-10-12, not yanked, Apache-2.0. Raw registry response is retained at
`outputs/desktop/foundation/gpui-kit-registry.json` (generated local evidence).
This independently rechecks the planning snapshot.

| Direct dependency | Latest stable candidate | Selected | Features | Declared upstream MSRV | Reason / source |
| --- | --- | --- | --- | --- | --- |
| gpui-kit (normal) | 0.7.3 | =0.7.3 | default-features=false; component, assets | Not declared (`rust_version: null`) | Single application facade pins matching GPUI/Base/Component/platform family. [Registry](https://crates.io/crates/gpui-kit/0.7.3), [manifest](https://docs.rs/crate/gpui-kit/0.7.3/source/Cargo.toml) |
| gpui-kit (dev) | 0.7.3 | =0.7.3 | component, assets, test-support | Not declared | Same facade; test-support only under dev-dependencies for actual control interaction tests. [Testing contract](https://docs.rs/crate/gpui-kit/0.7.3/source/TESTING.md) |

There are no other direct external or domain dependencies in the foundation probe.
The lockfile is application-owned and must be committed with the manifest. Registry versions and
checksums were pinned there; the foundation used no git main, Cargo patch or local source override.
The narrowly scoped task 02 Windows adapter exception is documented below.
`cargo generate-lockfile` resolved 826 packages; at that time (history, see the MSRV policy below)
the resolver targeted the then-declared Rust 1.95. That resolver choice was not execution evidence for an MSRV.

The Kit manifest binds the gpui-pre **0.3.9** family and Base / Component / Assets **0.7.3**.
Normal target `cargo tree --locked --edges normal` contains neither Tauri nor GPUI Fast.
Cargo's lockfile / metadata also retains optional GPUI Fast packages; their presence alone does not
mean the normal application enables that backend. `gpui-fast`, profiler, inspector, speech,
tree-sitter languages, WebView and JS extension features are not selected by this application.
Component's own fixed transitive parsers / editor dependencies still appear in the lock graph.

MSRV policy (current since 2026-12-07): this independent workspace declares
`rust-version = "1.100"` and pins its own `rust-toolchain.toml` to Rust **1.100.1**. The reason is
gpui-pre 0.3.15, which gpui-kit 0.12.0 pins exactly: it calls `str::trim_prefix`, stable only from
Rust 1.100 (1.98 and 1.99 fail with E0658). The repository root CLI and the Tauri app are unchanged:
development toolchain 1.98.0 and MSRV 1.95, as required by
[`dependency-governance.md`](../.trellis/spec/ccr/backend/dependency-governance.md), which records
this desktop exception and whose checker validates both desktop values. Hosted CI does not build
this workspace; only the local `just desktop-*` recipes compile it, on 1.100.1. Upstream Kit does
not declare an MSRV, so the toolchain pin is the compatibility evidence for Windows; a real
`cargo +1.100 check` on Linux/macOS was not run.

History: from the 2026-10-17 foundation until the 2026-12-07 Kit 0.12.0 upgrade, the application
declared Rust 1.95 to match the repository crates and inherited development compiler 1.98.0 from
`../rust-toolchain.toml`; MSRV evidence then required an actual `cargo +1.95 check --locked
--all-targets`.

The upstream snapshot and defaults for platform text rendering are retained, including Kit's
macOS font-kit configuration. [Upstream setup](https://gpui-kit.com/docs/getting-started/).
Latest compatible transitive selections, platform libraries, licensing, audit warnings and
unavailable targets are recorded with commands in the task evidence; no audit ignore is added.


## Shared application service dependencies — 2026-10-18

Official registry candidate metadata is retained under
`outputs/desktop/services/{tokio,tokio-util,async-channel}-registry.json`.
The new `ccr-app` package has MSRV 1.95, matching its domain owners.
It has no GPUI, Tauri, umbrella `ccr`, or WebView dependency. Desktop consumes it
as a path dependency; root CLI default-members are unchanged.

| New direct dependency | Latest stable candidate | Selected / lock | Features | Upstream MSRV | Source / exception |
| --- | --- | --- | --- | --- | --- |
| `ccr-app` (desktop / Tauri) | local workspace 7.5.0 | local path 7.5.0 | none | 1.95 | `crates/ccr-app/Cargo.toml`; shared configuration list and bounded runtime |
| `ccr-config`, `ccr-core` (ccr-app) | local workspace 7.5.0 | local path 7.5.0 | existing domain defaults | 1.95 | Domain parsing, persistence, errors and Secret owner; no alternative DB |
| `async-channel` (ccr-app) | 2.5.0 | 2.5.0 in all three locks | default `std` | 1.60 | [Registry](https://crates.io/crates/async-channel/2.5.0); bounded receiver compatible with GPUI executor |
| `tokio` (ccr-app) | 1.53.3 | workspace requirement 1.53.1; root/Tauri locks 1.53.1, desktop lock 1.53.3 | workspace features (`fs`, `io-util`, `macros`, `net`, `process`, `rt-multi-thread`, `signal`, `sync`, `time`); dev adds `test-util` | 1.71 | [Registry](https://crates.io/crates/tokio/1.53.3); preserve existing root/Tauri resolution to avoid unrelated upgrade |
| `tokio-util` (ccr-app) | 0.7.20 | workspace requirement 0.7.19; root/Tauri locks 0.7.19, desktop lock 0.7.20 | `rt` | 1.71 (0.7.19), 1.85 (0.7.20) | [Registry](https://crates.io/crates/tokio-util/0.7.20); existing cancellation/task tracker compatible release retained in root/Tauri |
| `tempfile` (ccr-app dev only) | 3.27.0 | workspace requirement/lock 3.27.0 | default `getrandom` | 1.63 | [Official registry API](https://crates.io/api/v1/crates/tempfile), independently checked 2026-10-18; raw response `outputs/desktop/services/tempfile-registry.json`; no new global installation |

Adding domain crates initially made Cargo's MSRV fallback resolver downgrade
existing desktop transitive choices: font-types 0.12.7, h2 0.4.20,
libredox 0.1.25, open 5.4.4, redox_users 0.5.3, rustls-native-certs 0.8.5,
schannel 0.1.30, zbus_names 4.3.5, zvariant 5.15.1, zvariant_derive 5.15.1.
All ten were restored to the foundation selections using precise Cargo updates;
no manifest pin or permanent resolver override was added. Only newly needed
shared-domain dependencies were resolved. Final `--locked` Windows metadata
passes; native and platform acceptance are recorded separately.

## Windows accessibility adapter exception — 2026-10-18 (updated 2026-12-07)

Only this independent desktop workspace patches `accesskit_windows` **0.35.3**
to `vendor/accesskit_windows`. Its edition 2024, MSRV **1.87**, public API,
features and dependency requirements remain unchanged. Registry archive SHA-256:
`2cf48dbd04039df6029473f97881c7302010896ff48fa1d967422f312f44a12c`.
The crate's own VCS metadata pins upstream commit
`6d0a5fef47a2b4a4395b8689eb6db9d35874f7f8`, `adapters/windows`.
MIT, Apache-2.0 and Chromium-derived license notices are retained in the vendor directory.

The selected GPUI Windows 0.3.15 family requires the compatible `0.35` adapter.
The official crates.io API was rechecked on 2026-12-07: latest stable is 0.35.3
(published 2026-12-06, not yanked, declared MSRV 1.87). Upstream 0.35.3 and
upstream `main` at the pinned commit still unwrap `ClientToScreen`, so the
exception is carried forward with identical semantics. The local exception fixes
the actual invalid-HWND panic observed during Alt+F4: fallible coordinate
conversion propagates `UIA_E_ELEMENTNOTAVAILABLE` through four existing provider
methods, retaining normal accessibility rather than disabling it. No made-up
coordinates or panic catch is used in production.
`vendor/accesskit_windows/CCR-PATCH.md` records the source, focused diff, version
history and reproducible no-window test gate.

Only the adapter lock entry changes from registry checksum to a repository path.
The registry `accesskit_windows 0.34.0` entry remains in the lock only as the
dependency of the optional, unselected GPUI Fast Windows backend; it is not built.
Root CLI and Tauri workspaces do not inherit this `[patch.crates-io]` entry.

History: from 2026-10-18 to 2026-12-07 the exception pinned 0.34.0 (upstream
`c88605b96d04431f9c3c792464a0f2f253480e94`, `platforms/windows`, MSRV 1.85) for
the GPUI Windows 0.3.9 family; task 02 `research/native-close-race.md` holds the
original failure evidence.

## Command favorites/history domain reuse — 2026-10-18

| New direct dependency | Candidate / selected | Features | MSRV | Source / reason |
| --- | --- | --- | --- | --- |
| `ccr-db` | local 7.5.0 / path 7.5.0 | existing domain defaults; no custom feature | 1.95 | `crates/ccr-db/Cargo.toml`; sole desktop UI-state SQL, UUID and persistence owner |
| `ccr-core` | local 7.5.0 / path 7.5.0 | existing domain defaults | 1.95 | `crates/ccr-core/Cargo.toml`; reuse existing text redaction before native projection |
| `tempfile` (desktop dev) | 3.27.0 / =3.27.0 | defaults | 1.63 | Reuses the implementation-day official registry verification and source response in the shared-service table above; private file database tests, no global HOME mutation |

Adding ccr-db requires its existing crypto/YAML dependencies (including the domain's
deprecated serde_yaml 0.9.34 release); this task does not replace the owner's
serialization or encryption choices. Cargo initially downgraded seven already
locked optional platform packages under MSRV fallback. Precise updates restore
font-types 0.12.7, libredox 0.1.25, open 5.4.4, redox_users 0.5.3,
zbus_names 4.3.5, zvariant 5.15.1 and zvariant_derive 5.15.1.
No permanent resolver override, root/Tauri lock update or unrelated dependency
upgrade is introduced. Locked checks are recorded in task 03 domain evidence.


## Configuration / Profiles domain reuse — 2026-10-18

The implementation-day official crates.io responses are retained in
`outputs/desktop/profiles/services/{toml,serde_json,walkdir}-registry.json`.
These are current registry checks, rather than the planning snapshot.

| New direct dependency | Candidate / selected | Features | Declared MSRV | Source / reason |
| --- | --- | --- | --- | --- |
| `ccr-config` (desktop) | local 7.5.0 / path 7.5.0 | existing defaults | 1.95 | `crates/ccr-config/Cargo.toml`; sole profile catalog, typed patches, validation, canonical source, backup/import/export owner |
| `ccr-cli` (desktop) | local 7.5.0 / path 7.5.0 | default empty features; no TUI/TS enabled | 1.95 | `crates/ccr-cli/Cargo.toml`; existing platform/apply/off/operation journal and security owner |
| `ccr-codex` (desktop) | local 7.5.0 / path 7.5.0 | existing defaults | 1.95 | `crates/ccr-codex/Cargo.toml`; existing runtime/auth normalization and explicit environment export |
| `ccr-store` (desktop) | local 7.5.0 / path 7.5.0 | existing defaults | 1.95 | `crates/ccr-store/Cargo.toml`; configuration operation history, separate from command UI recents |
| `serde_json` (desktop + ccr-app) | 1.0.154 / =1.0.154 | default std; domain-unified features retained | 1.71 | [Official registry](https://crates.io/api/v1/crates/serde_json); existing Tauri platform-specific field decoders extracted for both adapters |
| `toml` (desktop + ccr-app) | 1.1.8+spec-1.1.0 / =1.1.8 | default std/serde/parse/display; existing unified preserve_order retained | 1.85 | [Official registry](https://crates.io/api/v1/crates/toml); existing domain typed patch values and safe syntax-location validation; no replacement profile parser/persistence |
| `walkdir` (ccr-app) | 2.5.0 / =2.5.0 | no optional features | Not declared | [Official registry](https://crates.io/api/v1/crates/walkdir); shared existing depth-3 .bak/.backup cleanup policy with explicit managed root |

Only `ccr-app` adds the three direct external dependencies in the root graph.
The desktop graph already had serde_json 1.0.154, toml 1.1.8 and walkdir 2.5.0.
The root/Tauri shared graphs previously locked serde_json 1.0.151 and toml 1.1.4;
selecting the current compatible stable candidates updates those two plus the
four required TOML family packages (serde_spanned, toml_datetime, toml_parser,
toml_writer). No unrelated package version/source/checksum was removed or upgraded.
`outputs/desktop/profiles/services/lock-delta.json` retains the three-way comparison.
Tauri dependency-name version qualifiers change with the TOML family as expected.
The desktop graph adds 44 previously absent packages required by the actual
existing domain crates and does not remove or upgrade existing package records.

No ccr umbrella, Tauri, GPUI or WebView dependency is introduced into ccr-app.
The root CLI default-members and legacy public recipes remain unchanged.
Root and Tauri verification after the first runs uses the project-resolved real
Cargo/rustc 1.98.0 with its bin directory prepended only in the child process;
`outputs/desktop/profiles/services/toolchain.json` records exact paths/versions.
Desktop verification continues through its normal project-local Cargo resolver.
MSRV 1.95 and final native acceptance remain separate checks recorded in task04.


## Windows brand resource compilation — 2026-11-07

`embed-resource = =3.0.12` is now a direct build dependency. The exact package,
checksum, and transitive graph were already locked through GPUI; only the
`ccr-gpui` dependency edge is added, with no package upgrades or new resolver
run. The build script invokes it only for Windows, reusing the installed
Windows SDK resource compiler. Resource failure stops the build. Other target
builds keep their existing icon behavior.

The executable embeds the repository's existing `ccr-ui/src-tauri/icons/icon.ico`
as resource ID 1 (`assets/ccr.ico`, identical SHA-256 recorded in task research).
The sidebar embeds `ccr-ui/public/icons/icon.png` directly at compile time;
it adds no image/network library or runtime asset lookup. These are existing
MIT repository brand outputs; the canonical input/generator ownership stays
with `branding/icon-source.png` and `ccr-ui/scripts/generate_icons.py`.
Native taskbar/window appearance remains separate from build evidence.

## GPUI Kit 0.12.0 upgrade — 2026-12-07

#325 (spec #324) moves the only GPUI facade to `gpui-kit =0.12.0`. The official
crates.io API returned `max_stable_version` = `newest_version` = **0.12.0**
(published 2026-11-30, not yanked, Apache-2.0, `rust_version: null`).

| Direct dependency | Selected | Features | Reason |
| --- | --- | --- | --- |
| gpui-kit (normal) | =0.12.0 | default-features=false; gpui-pre, component, assets, x11 | Same single facade. Since 0.10 the backend and Linux X11 are explicit features, so they are now named rather than inherited from defaults; `web-threads` stays off. |
| gpui-kit (dev) | =0.12.0 | the same plus test-support | Kit headless control tests. |

Kit 0.12.0 pins the gpui-pre **0.3.15** family (`gpui-pre`, `gpui-pre-windows`,
`gpui-pre-platform`, Linux `gpui-pre-linux` with `x11rb`) and Base / Component /
Assets **0.12.0**. The lock was refreshed with `cargo update -p gpui-kit` only;
other direct dependencies are unchanged. The lock grows from 1012 to 1025
packages (35 package names added, 13 removed). The Windows normal graph has a
single `windows` / `windows-core` 0.62.2 family, and `cargo tree -i gpui-fast`
selects nothing; GPUI Fast packages appear only as unselected optional lock entries.

Toolchain / MSRV: gpui-pre 0.3.15 (`gpui-pre-macros`, `gpui-pre-linux`) calls
`str::trim_prefix`, which is stable only from Rust 1.100; 1.98 and 1.99 fail with
E0658. This independent workspace therefore pins `rust-toolchain.toml` to
**1.100.1** and declares `rust-version = "1.100"`. The repository root CLI / Tauri
toolchain remains 1.98.0. A real `cargo +1.100 check` on Linux/macOS was not run.

One migration is behavioural: gpui-pre 0.3.15's static `KeyBinding::new` no longer
parses the `secondary-` modifier and panics at startup, so the quit shortcut in
`src/shell/close.rs` is now written per platform (`cmd-q` on macOS, `ctrl-q` elsewhere).

API migration notes and the source probe for the following Mica tickets are in
[`../.trellis/research/gpui-mica-324/upgrade-probe.md`](../.trellis/research/gpui-mica-324/upgrade-probe.md).

Icon assets (#329): `gpui_kit::assets::Assets` embeds only the 106 component
default icons in `gpui-kit-assets 0.12.0`'s `default-icons.txt`, while
`gpui_kit::assets::IconName` names the full Lucide catalog. The app registers
`src/assets.rs` `AppAssets`, which composes that default bundle with a few
extra icons selected through the crate's own `icon_assets!` macro (SVG bytes
borrowed from the already-locked crate at compile time). No dependency,
feature, lock entry, network fetch or runtime lookup is added.

## Direct `windows` dependency for material queries — 2026-12-07

#327 (spec #324) adds one Windows-only direct dependency so the material
adapter (`src/material/system.rs`) can read the facts the R1 table needs through
documented APIs only:

| Direct dependency | Selected | Features | Reason |
| --- | --- | --- | --- |
| windows (`cfg(target_os = "windows")`) | =0.62.2 | default-features=false; `Wdk_System_SystemServices`, `Win32_Foundation`, `Win32_Graphics_Dwm` (#328), `Win32_System_SystemInformation`, `Win32_UI_Accessibility`, `Win32_UI_WindowsAndMessaging`, `UI_ViewManagement` | `RtlGetVersion` (build number, not manifest-shimmed), `SystemParametersInfoW(SPI_GETHIGHCONTRAST)`, and `UISettings::AdvancedEffectsEnabled` (system transparency effects). |

The version is pinned to the exact `windows` 0.62.2 that gpui-pre-windows
0.3.15 already resolves, so the lock gains only one dependency edge under
`ccr-gpui` and no new package. With `cargo tree --target x86_64-pc-windows-msvc
-e normal,build,dev`, `-i windows@0.62.2` lists `ccr-gpui` beside
gpui-pre-windows and accesskit_windows, while `-i windows@0.57.0` and
`-i windows@0.61.3` print nothing: those lock entries belong to optional
packages that the Windows graph does not select. Every query that
fails returns `None`, and the resolver treats every unknown as opaque.

## Window dark-mode writer — 2026-12-07

#328 (spec #324) writes the application's effective light/dark into
`DWMWA_USE_IMMERSIVE_DARK_MODE` (`src/theme/dark_mode.rs`). It adds the
`Win32_Graphics_Dwm` feature to the direct `windows` entry above
(`DwmSetWindowAttribute`) and one Windows-only direct dependency:

| Direct dependency | Selected | Features | Reason |
| --- | --- | --- | --- |
| raw-window-handle (`cfg(target_os = "windows")`) | =0.6.2 | default | `HasWindowHandle` is how GPUI 0.3.15 exposes a window's Win32 `HWND`; gpui does not re-export the trait. |

Both are already in the Windows build graph through gpui-pre-windows 0.3.15
(which enables `Win32_Graphics_Dwm` and depends on raw-window-handle 0.6), so
the lock gains one dependency edge under `ccr-gpui` and no new package. The
system settings hook uses `UISettings.ColorValuesChanged` and
`AdvancedEffectsEnabledChanged`, covered by the existing `UI_ViewManagement`
feature.

## Remaining direct dependencies and shared SQLite stack — 2026-12-07

#326 (spec #324) moves every remaining desktop direct dependency to the latest
stable crates.io release and moves the shared SQLite stack to upstream releases.
The official crates.io API (`/api/v1/crates/<name>/versions`) was rechecked on
the implementation day; yanked and pre-release versions were ignored.

| Direct dependency | Latest stable (published) | Selected | Declared upstream MSRV | Notes |
| --- | --- | --- | --- | --- |
| `dirs` | 7.0.0 (2026-09-05) | =7.0.0 (was =6.0.0) | Not declared | Same `dirs-sys 0.5.0`. The only source change from 6.0.0 is Windows `preference_dir()` moving from Local to Roaming AppData; CCR does not call it. `home_dir`, `config_dir` and `data_local_dir` resolve the same (comparison below). The root and Tauri graphs were already on 7.0.0. |
| `rusqlite` | 0.43.0 (2026-11-15) | =0.43.0 (was =0.41.1) | 1.89.0 | Same version as the root workspace. See the SQLite stack below. |
| `serde_json` (desktop + ccr-app) | 1.0.157 (2026-12-07) | =1.0.157 (was =1.0.154) | 1.71 | `ccr-app` carries the same exact pin, so both move together; root and Tauri locks follow. |
| `sysinfo` (desktop + ccr-app) | 0.40.5 (2026-11-30) | =0.40.5 (was =0.40.3) | 1.95 | Same shared pin as above. Root/Tauri locks also take `libc` 0.2.191, which 0.40.5 requires. |
| `tokio` | 1.54.1 (2026-10-21) | =1.54.1 (was =1.53.3) | 1.85 | Desktop only. The workspace requirement stays `1.53.1`; root/Tauri locks are unchanged. |
| `tokio-util` | 0.7.20 (2026-10-09) | 0.7.20 (was 0.7.19) | 1.85 | The desktop lock was already on 0.7.20; only the requirement moves. |
| `toml` (desktop + ccr-app) | 1.2.3+spec-1.1.0 (2026-11-25) | =1.2.3 (was =1.1.8) | 1.85 | Same shared pin; the TOML family (`serde_spanned`, `toml_datetime`, `toml_parser`, `toml_writer`) moves with it in all three locks. |
| `sha2` (dev) | 0.11.3 (2026-11-30) | =0.11.3 (was =0.11.1) | 1.88 | Test-only digest. |
| `chrono` | 0.4.45 | =0.4.45 | 1.62.0 | Already latest. |
| `reqwest` | 0.13.5 | =0.13.5 | 1.85.0 | Already latest. |
| `tempfile` (dev) | 3.27.0 | =3.27.0 | 1.63 | Already latest. |
| `embed-resource` (build) | 3.0.12 | =3.0.12 | 1.76 | Already latest. |
| `gpui-kit` | 0.12.0 | =0.12.0 | Not declared | Unchanged since #325. |

Nothing was held back. Every selected MSRV is at or below the root toolchain
(1.98.0), so the root and Tauri graphs need no toolchain change. The desktop
lock was refreshed with precise `cargo update -p` calls only; `dirs 6.0.0`
left the desktop graph. `dirs 5.0.1` remains only as a build-time transitive
dependency (`gpui-kit-assets` → `rust-embed-impl` → `shellexpand`).

### Shared SQLite stack

| Crate | Before | After | Source |
| --- | --- | --- | --- |
| `rusqlite` (root, Tauri, desktop) | 0.41.1 | 0.43.0 | crates.io |
| `r2d2_sqlite` (root workspace) | 0.35.0 via local path patch | 0.38.0 | crates.io; requires `rusqlite ^0.43` |
| `libsqlite3-sys` | 0.39.1 | 0.40.0 | crates.io, through `rusqlite` |

Upstream `r2d2_sqlite 0.38.0` depends on `rusqlite ^0.43`, so the local copy
under `third_party/r2d2-sqlite` and the three `[patch.crates-io]` entries
(root, `ccr-ui/src-tauri`, `ccr-desktop`) are removed. No script, workflow,
`deny.toml` or justfile referenced the copy. Each of the three locks resolves
exactly one `libsqlite3-sys` (0.40.0).

Behaviour review against the removed copy (upstream 0.35.0 with only the
`rusqlite` requirement moved):

- `r2d2_sqlite`: the in-memory source now always adds `SQLITE_OPEN_URI`; the
  `Debug` output prints the flags field. CCR's in-memory pool uses the default
  flags, which already contain `SQLITE_OPEN_URI`, and the read-only pool uses a
  file source, so pool behaviour is unchanged.
- `rusqlite` 0.42/0.43: bundled SQLite 3.54.1, several use-after-free fixes,
  and `prepare` / `execute` now return `Error::Empty` for empty or
  comment-only SQL; `execute_batch` still accepts it. CCR's dynamic SQL is
  always built from non-empty fragments; the migration, pool and backup tests
  pass in all three graphs.

The governance contract is in
[`../.trellis/spec/ccr/backend/dependency-governance.md`](../.trellis/spec/ccr/backend/dependency-governance.md)
("SQLite native link compatibility").

### `dirs` 6 → 7 resolution comparison

A throwaway crate outside the repository linked both `dirs 6.0.0` and
`dirs 7.0.0` and compared the results on Windows 11 for the same user:

| Function | Equal | Used by CCR |
| --- | --- | --- |
| `home_dir` | yes | yes |
| `config_dir` | yes | yes (desktop preferences) |
| `config_local_dir` | yes | no |
| `data_dir` | yes | no |
| `data_local_dir` | yes | yes (desktop remote usage cache) |
| `cache_dir` | yes | no |
| `preference_dir` | no (Local → Roaming AppData) | no |

Linux and macOS were not compared at runtime. The source diff shows no change
for those platforms.
