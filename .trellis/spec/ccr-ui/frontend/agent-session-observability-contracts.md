# Agent Session Observability Contracts

> Cross-layer contracts for the local-only `/agent-sessions` browser. These rules apply to provider discovery, the usage archive, typed Tauri IPC, and the React surface.

---

## Scenario: add or change an Agent session provider

### 1. Scope / Trigger

- Trigger: adding a session family or source variant, changing discovery/parsing, changing the archive schema, changing any `agent_sessions_*` command/DTO, or changing the `/agent-sessions` list/detail/refresh flow.
- The v1 registry is independent of `ccr_config::Platform` and contains exactly Grok, Claude, Codex, OpenCode, Pi, OMP, Antigravity, and Kimi.
- Source kinds are `file`, `bundle`, and `sqlite_member`. Antigravity IDE/CLI share one family; Kimi includes `kimi-legacy` and `kimi-code`, not Kimi Work.
- External Agent files and databases are read-only. CCR persists only normalized summaries, fingerprints, source identity, and state in the usage archive; message bodies remain provider-owned and are loaded on demand.

### 2. Signatures

Typed commands and generated frontend functions:

```ts
agentSessionsList(request: AgentSessionListRequestDto): Promise<AgentSessionPageDto>
agentSessionsGetDetail(request: AgentSessionDetailRequestDto): Promise<AgentSessionDetailDto>
agentSessionsGetProviderStatus(): Promise<AgentSessionProviderStatusDto[]>
agentSessionsStartRefresh(): Promise<StartSessionIndexJobResponse>
agentSessionsGetRefreshStatus(jobId: string): Promise<SessionIndexJobSnapshot>
```

Repository/provider boundaries:

```rust
get_agent_session_archive_page(conn, &AgentSessionArchiveQuery) -> Result<Vec<AgentSessionArchiveRow>>
get_agent_session_archive_source(conn, archive_id) -> Result<Option<AgentSessionArchiveSource>>
AgentSessionProviderRegistry::discover(agent) -> Result<Vec<AgentSessionSourceRef>>
AgentSessionProviderRegistry::read_message_page(source, before, limit) -> Result<AgentSessionMessagePage>
```

Database ownership:

- `usage_session_archive` is keyed by opaque `archive_id`; physical identity is unique on `(platform, file_path, source_member_id)`.
- `usage_session_source_state` is keyed by `(platform, source_path, source_kind)` and owns incremental source fingerprints.
- Migration v17 must preserve fresh-schema and upgraded-schema parity and must replace legacy path-derived renderer IDs with stable `as-<sha256>` IDs.

### 3. Contracts

- `AgentSessionListRequestDto` accepts optional `agents`, `query`, `cwd_prefix`, `started_at`, `ended_at`, `source_state`, `fidelity`, `cursor`, and `limit`. Empty `agents` means the eight v1 families only. List ordering and keyset pagination are `(updated_at DESC, archive_id DESC)`.
- `AgentSessionDetailRequestDto` accepts `archive_id`, optional `before_cursor`, and optional `limit`. List and detail limits clamp to `1..=200`; defaults are 80 and 100 respectively.
- Each message has a stable `key` and `ordinal`; `latest` followed by `before_cursor` must not duplicate messages. Provider readers keep only the requested window in memory, and each normalized content field is at most 256 KiB with `clipped=true` when truncated.
- Availability (`not_installed | no_data | available | error`) is independent from fidelity (`full | partial | locked`). Missing or encrypted data is not a parse error.
- `ANTIGRAVITY_KEY` is optional and process-scoped. Its presence may permit a partial status, but v1 does not claim `.pb` decryption or `full` fidelity from the key alone; plaintext brain/history fallback is `partial`, and inaccessible encrypted-only data is `locked`.
- Refresh fingerprints sources before parsing. With a current, successful projection, an unchanged container must not enumerate SQLite members, parse messages, or upsert summaries. For SQLite this also rules out member fingerprinting and source state writes, including after a successful scan confirms a member disappeared or the OpenCode database is empty. Count only the remaining live members as discovered and unchanged. An absent member list alone is not proof of an empty database. Retry failures and reproject stale summaries on refresh, never on list reads. The refresh report must expose `discovered`, `unchanged`, `fingerprinted`, `parsed`, `upserted`, `partial`, `locked`, and `errors` counters.
- The renderer never receives raw source paths or secrets. Logs and user-facing error categories must not contain paths, keys, or transcript content. Detail empty states map `agent_session_*` codes to i18n; they must not render the raw code string.
- `/agent-sessions` is local-only, lives immediately above MCP Manager, and does not replace `/agents`. Non-local environments fail closed before provider/list/detail/refresh queries run; every query key includes the active environment ID.
- Local mount starts one incremental refresh (`agent_sessions_start_refresh`) so the archive can catch live discover counts. Auto-select skips `missing` / `deleted_by_user` rows and archive IDs whose detail returned `agent_session_source_unavailable` or `agent_session_source_validation_failed`, unless the user clicked that row.
- The generated client under `src/api/generated/agentSessions.ts` is the only `invoke()` owner. Feature code imports the domain facade, not Tauri directly. Both list rows and transcript rows use measured virtualization with stable keys.
- After `canonicalize`, Windows `\\?\` / `\\?\UNC\` prefixes and `ParentDir` components must not pass root containment. Compare path components, never string `starts_with`.

### 4. Validation & Error Matrix

| Condition | Required result |
| --- | --- |
| Query text over 200 characters, invalid date, reversed date range, bad cursor/filter | Reject with a stable `agent_session_*` validation error; do not query SQLite |
| Empty or longer-than-128 archive ID | `agent_session_invalid_archive_id` |
| Archive ID not found | `agent_session_not_found` |
| Stored source is outside the canonical provider root, or kind/variant/file/member shape is invalid | `agent_session_source_validation_failed`; never open the supplied path |
| Provider directory absent / installed with no sessions / usable / discovery fails | `not_installed` / `no_data` / `available` / `error` |
| Encrypted Antigravity data without usable plaintext | `locked`, not `error` and not synthetic transcript text |
| Source file missing, provider root unavailable, or source removed during detail read | `agent_session_source_unavailable`; retain the indexed summary for refresh reconciliation; do not reuse `agent_session_source_validation_failed` |
| Active environment is not local | Render local-only state and issue no Agent Session IPC |
| Generated command, permission, client, DTO, inventory, or docs drift | Binding/inventory checks fail |

### 5. Good/Base/Bad Cases

- Good: a 450-message SQLite session returns at most 200 messages, then an older non-overlapping page with stable ordinals and keys.
- Good: a second refresh of an unchanged OpenCode database reports `parsed=0` and `upserted=0` without opening or enumerating invalid members.
- Base: a provider with no source directory shows `not_installed`; an empty existing source shows `no_data`.
- Base: an Antigravity `.pb`-only installation without a usable key shows `locked`; plaintext brain/history fallback shows `partial`.
- Bad: returning `file_path` as `archive_id`, logging parser input, or trusting a renderer-supplied source path.
- Bad: mapping a deleted jsonl to `agent_session_source_validation_failed`, or rendering that raw code in the transcript empty state.
- Bad: reading every transcript message into a `Vec` and slicing after parsing, using offset pagination, or keying React Query without environment identity.

### 6. Tests Required

- `cargo test -p ccr-store --no-fail-fast`: discovery/parser fixtures for all eight families, source-shape tampering, UTF-8 clipping, stable pagination, and long JSONL/SQLite/bundle sessions.
- `cargo test -p ccr-db -- --test-threads=1`: fresh/upgrade migration parity, opaque ID backfill, shared-container members, keyset pagination, source-state fingerprints, and missing-state reconciliation.
- `cargo test --manifest-path ccr-ui/src-tauri/Cargo.toml agent_sessions --no-fail-fast`: validation/error mapping, refresh counters, typed command registration, and source restoration guards. Missing jsonl → `agent_session_source_unavailable`; wrong extension / escaped path → `agent_session_source_validation_failed`; refresh marks unseen live rows `missing`.
- `just tauri-bindings-check` and `just tauri-command-inventory-check`: command/client/DTO/permission/inventory/docs drift.
- Agent Session smoke tests: route order, local-only fail-closed behavior, environment-scoped keys, provider/fidelity states, virtualized list/transcript, responsive stacking, i18n, loading/empty/error states, and no raw `agent_session_*` code in the transcript empty state.
- Final gates: `just ui-check`, `git diff --check`, and process-scoped UTF-8 `just ci` on Windows.
- Visual evidence: light/dark, zh/en, 1440×900 and sub-900px layouts, all eight family labels, no horizontal overflow, virtualization DOM bounds, and keyboard focus/activation. Native Tauri and real local datasets remain `UNVERIFIED` until exercised directly.

### 7. Wrong vs Correct

#### Wrong

```ts
// Renderer controls a physical path and bypasses environment isolation.
invoke('agent_sessions_get_detail', { path, offset: page * 200 })
useQuery({ queryKey: ['agent-sessions', archiveId] })
```

#### Correct

```ts
// Renderer supplies only opaque identity/cursor; the backend restores and validates the source.
agentSessionsApi.agentSessionsGetDetail({ archive_id: archiveId, before_cursor: before, limit: 200 })
useQuery({ queryKey: agentSessionKeys.detail(environmentId, archiveId), enabled: localEnvironment })
```

## Scenario: GPUI Agent sessions page (2026-11-08)

### 1. Scope / Trigger

- Trigger: changing `ccr-desktop/src/features/insights/sessions/*`, the Sessions branch of `features/insights/mod.rs`, or the "Agent 会话页" section of `ccr-desktop/DESIGN.md`.
- The Workbench and Usage renderers keep their single-snapshot path. Only `Surface::Sessions` uses the list + detail slot split.

### 2. Signatures

- `SessionDetailSlot`. The list and detail each have their own `ResponseGate` and generation. Both capture the current request environment and platform.
- Filter values sent in `SessionListRequest`:
  - `agents`: multi-select, empty means all;
  - `fidelity`: `full|partial|locked`, `None` means all;
  - `source_state`: `live|missing|deleted_by_user`, `None` means all.
- `ccr_app::sessions::list_sessions` validates these values and rejects anything else with `InvalidFilter`.

### 3. Contracts

- Provider chip state mapping:

| availability | chip | selectable |
| --- | --- | --- |
| Available | identity dot + name + `n sources` | yes |
| NoData | muted dot + name + `no files` | yes |
| NotInstalled | dashed edge + hollow dot + `not installed` | yes |
| Error | circle-alert (danger) + `unreadable`; only localized allowlisted reasons or `Unknown error` in the tooltip and accessible description | yes |
| No reading | muted dot + name + `unknown` | yes |

- The chips filter archived sessions independently of current availability. Under a platform scope (`open_platform`), `agents` is locked to that platform. Replace the chips with the scoped reading, e.g. "Showing Claude sessions · Source scan: 1 source". Never substitute another provider's count.
- **Detail slot:**
  - Selecting a row loads the detail and keeps the list snapshot.
  - Paging the list keeps the detail.
  - Filter changes and explicit view resets drop the slot and its in-flight request. A background index commit reloads only the current list and preserves the reader, focus and scroll anchor.
  - A late response for a stale selection is discarded by the detail gate.
- **Search:** Enter queries at once; typing debounces for 300ms with a generation token, and an expired token does nothing.
- Search placeholder and accessible label both name title, session ID and path,
  matching the backend query. Failed/cancelled list reads retain the last
  successful provider availability so active filters remain visible, while the
  list body shows the failure instead of stale rows. The Codex trash action is
  absent when Codex is `NotInstalled`. Guard:
  `failed_list_read_keeps_provider_filters_and_codex_trash_visibility`.
- Fidelity copy: `Full record / 完整记录`, `Partial / 部分`, `Locked / 锁定`.
- **Layout:**
  - Window ≥ `SPLIT_WIDTH`: the list and the pane split 3:2. The outer columns only size the area; the solid panels sit inside them.
  - Narrower windows drill in. Focus moves to the pane on the next frame. "Back to list" restores list focus and retains the selection. Delayed focus callbacks are guarded by generation.
  - Below `SPLIT_WIDTH` or in the compact large-type layout, provider chips stay in one horizontally scrolling row. At default type the list starts above 45% of a 960×640 window. At 20px the second of two rows remains clickable and the 1200×640 split transcript scrolls independently.
  - The toolbar can wrap. It distinguishes sessions on this page, the unknown indexed total and latest activity first (local time). The two capsule groups are named Record completeness and
    Source state, with All records / All sources as their first choices.
- `insights-filter-6` stays visible and clickable while the trash is open, at every width. Esc from the restore review returns focus there. Trash decisions (the restore confirmation) render above the long row list.
- **Row text:**
  - List and detail titles truncate on one line, without a title tooltip or title text in accessibility labels. Use the same title projection as search. Reserve the full local `YYYY-MM-DD HH:mm:ss` activity timestamp.
  - The metadata segment (agent · variant · counts) never shrinks; only the path truncates.
  - The identity dot aligns with the title line. Follow `ccr-desktop/DESIGN.md` for transcript roles, tool disclosure and spacing. List counts refer to the indexed snapshot; detail counts refer to the returned page, with a total only when verified. Tool-related messages are a subset, not extra messages.
- Leaving the page clears transcript and export plaintext, cancels pending list and detail reads, and detaches the index observer without cancelling an admitted refresh.

### 4. Tests Required

- `features/insights/sessions/tests.rs`:
  - `provider_chips_toggle_several_agents_into_the_request`
  - `unavailable_providers_can_still_filter_archived_sessions`
  - `title_readings::unreadable_provider_only_describes_known_error_categories`
  - `title_readings::large_type_keeps_the_second_of_two_sessions_clickable`
  - `inner_scroll_does_not_chain_scroll_outer_session_page_at_e5_sizes`
  - `background_index::title_only_refresh_reports_an_update_once`
  - `platform_scope_locks_the_provider_and_states_it_in_one_line`
  - `long_titles_stay_on_one_line_inside_the_row`
  - `paging_bar_follows_the_next_cursor_and_the_first_page`
  - `search_typing_waits_for_the_debounce_and_enter_reads_at_once`
  - `detail_slot_keeps_only_the_latest_selection_and_list_changes_drop_it`
  - `wide_windows_keep_the_list_beside_the_opened_session`
  - `narrow_windows_drill_in_and_return_to_the_list`
  - `trash_decisions_stay_above_the_long_list_in_the_split_pane`
- `session_operations` tests:
  - `selected_codex_controls_export_cancel_and_clear_plaintext` (the Esc focus contract)
  - `session_trash_pagination_bounds_large_collections_and_keeps_controls_reachable`
  - `leaving_sessions_clears_transcript_and_export_plaintext`
  - `open_trash_keeps_search_usable_and_prompt_titles_out_of_tooltips`
