# Dashboard Presentation Contracts

> Executable contracts for `ccr-ui/src/views/dashboard/dashboardPresentation.ts` and the `DashboardView.tsx` children it feeds (`DashboardNextActions`, `DashboardUsageMovement`, `DashboardSignalStream`, `DashboardPlatformMatrix`) under `ccr-ui/src/features/usage/dashboard/`. Readiness copy, pill, and reason checklist render in `DashboardView` itself (`08-25-home-runtime-layout` removed `DashboardReadinessLedger`).

---

## Scenario: Sessions honesty state (`sessionIndexState`) — never render a fake 0

### 1. Scope / Trigger

- Trigger: touching sessions rendering on the Overview home (usage panel metric row, platform ticker cells), or changing `compute_home_overview`'s `needs_session_index` / `active_session_index` flags.
- Introduced by `09-03-overview-home-restructure`: requests/tokens come from the external `llmusage` crate while sessions come from ccr-db `session_archive` (`src-tauri/src/services/usage.rs:1151`). When the archive is not indexed, the backend returns `total_sessions: 0` — indistinguishable from a real zero without the bootstrap flag.

### 2. Signatures

- `DashboardSessionIndexState = 'indexing' | 'unindexed' | null` (`dashboardPresentation.ts`).
- `DashboardPresentation.sessionIndexState` — `null` when indexed (numbers trustworthy); `'unindexed'` when `bootstrap.needs_session_index` is true and no index job is running; `'indexing'` when `snapshot.readiness.active_session_index` is also true.
- Consumed as props by `DashboardUsageMovement` (`UsageSessionMetricCell` in `DashboardUsageMetricsRow.tsx`) and `DashboardPlatformMatrix` (`sessionsCellMetric`).

### 3. Contracts

- When `sessionIndexState` is non-null, the usage panel sessions cell renders the honesty label (`dashboard.usage.sessionsUnindexed` / `sessionsIndexing`) as an info-colored link to `/usage` with the `sessionsUnindexedHint` tooltip — **not** the placeholder `0`.
- Platform ticker cells render `–` (en dash, muted, same tooltip) for sessions instead of `0`.
- When `sessionIndexState` is `null`, a real `0` renders normally (indexed archive, zero sessions is honest).
- Do not extend the IPC contract for this: `bootstrap.needs_session_index` and `snapshot.readiness.active_session_index` already ship in `HomeUsageOverviewResponse`.

### 4. Tests Required

- `ccr-ui/tests/dashboard/dashboard-presentation.smoke.test.ts` — `sessionIndexState` null / unindexed / indexing derivation.
- `ccr-ui/tests/dashboard/dashboard-usage-movement.smoke.test.tsx` — honesty label + `/usage` link in both states.
- `ccr-ui/tests/dashboard/dashboard-platform-matrix.smoke.test.tsx` — third metric group renders; `–` under `unindexed`.

---

## Scenario: Signal severity gating (core vs. frontend-log noise)

### 1. Scope / Trigger

- Trigger: changing `countSignals`, `buildReadiness`, or `buildActions` in `dashboardPresentation.ts`, or adding a new aggregate health/alert indicator anywhere on the Dashboard that's driven by `MonitoringEntry[]`.
- Introduced by `07-07-ui-shell-home` to fix a screenshot-confirmed bug: a single frontend retry-log error (e.g. `logger.error('Failed to save Claude profile:', ...)` in `ClaudeCodeProfilesView`) was simultaneously flipping the readiness card to "attention", turning the signals tile red, and injecting an "open monitoring" action — three amplifications of one piece of noise.

### 2. Signatures

- `isCoreSignal(entry: MonitoringEntry): boolean` — `entry.channel` is not in `{frontend, runtime}` (`dashboardPresentation.ts`).
- `countSignals(logs: MonitoringEntry[]): DashboardSignalCounts` — filters through `isCoreSignal` before computing `errors`/`warnings`/`total`.
- `channel: 'frontend'` comes from `normalizeLoggerEntry`. `channel: 'runtime'` comes from the Tauri tracing bridge. Neither drives readiness. Domain events stay `checkin`, `usage`, `environment`, `sync`, `task`, `app`, `system`.

### 3. Contracts

- `signalCounts` (and therefore the readiness "attention" branch, the signals status tile's tone, and the `open-monitoring` action) must only be driven by non-diagnostic channels.
- `DashboardSignalStream` must keep rendering **all** entries including `frontend` and `runtime`.
- Genuine backend/checkin/sync-channel errors still drive all three surfaces.

### 4. Validation & Error Matrix

- New frontend `logger.error(...)` or bridged `runtime` warn/error -> event stream only; must not flip readiness/tile/action.
- A new core channel from a domain backend event is counted unless added to `DIAGNOSTIC_CHANNELS`.

### 5. Good/Base/Bad Cases

- Good: a `logger.error()` call in a component only ever reaches the dashboard through the signal stream list, never through `signalCounts`.
- Bad: adding a second, separate frontend-error counter that bypasses `countSignals` for a "new" indicator — re-introduces the triple-amplification bug through a side door.

### 6. Tests Required

- `ccr-ui/tests/dashboard/dashboard-presentation.smoke.test.ts` — extend the existing `logs`-based test case (`createLog` helper) if adding a new channel or counting path; the current suite's `createLog` defaults to `channel: 'usage'` (a core channel) specifically so the frontend-exclusion logic isn't accidentally exercised by unrelated tests.

### 7. Wrong vs Correct

#### Wrong

```ts
const countSignals = (logs: MonitoringEntry[]): DashboardSignalCounts => {
  const errors = logs.filter((e) => e.level === 'error').length // counts frontend noise too
  ...
}
```

#### Correct

```ts
const isCoreSignal = (entry: MonitoringEntry) => entry.channel !== 'frontend'
const countSignals = (logs: MonitoringEntry[]): DashboardSignalCounts => {
  const coreLogs = logs.filter(isCoreSignal)
  const errors = coreLogs.filter((e) => e.level === 'error').length
  ...
}
```

---

## Scenario: `DashboardReadiness.reasons` shape (checklist rows, not sentence pills)

### 1. Scope / Trigger

- Trigger: adding, removing, or reordering a reason in `buildReadiness()`, or changing how `DashboardView.tsx` renders the header reason checklist.

### 2. Signatures

- `DashboardReadinessReason = { key: string; ok: boolean }` (`dashboardPresentation.ts`).
- `DashboardReadiness.reasons: DashboardReadinessReason[]` (renamed from the pre-`07-07-ui-shell-home` `reasonKeys: string[]`).
- Consumed by `DashboardView.tsx` header checklist: `reason.ok` picks `SIcon` name (`Check` vs `AlertTriangle`) and the icon's color class; `stripTrailingPeriod()` strips a trailing `。`/`.` from the translated string so rows read as a checklist, not sentences.

### 3. Contracts

- Every new reason pushed into the `reasons` array in `buildReadiness()` must set `ok` to the actual boolean outcome it represents (not always `false`, not a placeholder) — the ledger's icon/color is meaningless otherwise.
- Locale strings for `dashboard.readiness.reasons.*` may keep their trailing period (existing zh-CN/en-US strings do); do not strip it in the locale file — `stripTrailingPeriod()` in the component handles display, keeping the string reusable elsewhere as a full sentence if needed later.

### 4. Validation & Error Matrix

- Adding a reason without a paired `ok` boolean -> TypeScript error (`DashboardReadinessReason` requires both fields) — this is intentionally not optional.
- Renaming/removing a reason key -> update `ccr-ui/tests/dashboard/dashboard-presentation.smoke.test.ts`'s assertion (`presentation.readiness.reasons.map(r => r.key)).toContain(...)`).

### 5. Good/Base/Bad Cases

- Good: `{ key: 'dashboard.readiness.reasons.usageReady', ok: true }` for the success branch, `{ key: '...usageError', ok: false }` for the failure branch of the same conceptual check.
- Bad: `{ key: reasonKey, ok: false }` hardcoded regardless of which branch produced `reasonKey` — silently shows an alert icon on a "things are fine" reason.

---

## Scenario: First-run / empty-state detection needs a real usage signal, not just CLI count

### 1. Scope / Trigger

- Trigger: any "is this a fresh install / has the user configured anything yet" check on the Dashboard (currently `DashboardPresentation.isFirstRun`, consumed by `DashboardNextActions.tsx`'s `showOnboarding` prop).

### 2. Signatures

- `isFirstRun: input.isNativeRuntime && input.cliVersionsLoaded && !input.usageLoading && installedCliCount === 0 && (!input.overview || input.overview.summary.total_requests === 0)`.

### 3. Contracts

- `installedCliCount` only counts `isRuntimeCli: true` platforms (`claude-code`, `codex`, `antigravity` per `DashboardView.tsx`'s `platforms` list) — `opencode` is `mode: 'managed', isRuntimeCli: false` and is **never** counted, regardless of how actively it's used. Do not use `installedCliCount === 0` alone as a "nothing configured" signal; a managed-only (OpenCode) user will always read as 0.
- Pair any CLI-install-based "empty" check with a usage-based fallback (`overview.summary.total_requests === 0` or equivalent) so a user who has real activity through a managed platform isn't permanently misidentified as first-run.
- Gate on both `cliVersionsLoaded` and `!usageLoading` before evaluating — otherwise the flag can flip `true` for one tick while usage is still in flight (even for a returning user with history), then flip back once the overview loads.
- There is no dedicated "profile count" signal in `DashboardPresentationInput` today. If a future task adds one (e.g. via a new IPC call), prefer it over this heuristic and update this contract.

### 4. Validation & Error Matrix

- New managed-mode platform added to `DashboardView.tsx`'s `platforms` array -> re-check whether `isFirstRun`'s usage-fallback still covers it (it will, as long as that platform's activity flows into `overview.summary.total_requests`).
- `isFirstRun` used to gate anything more disruptive than a card's onboarding content (e.g. a modal or redirect) -> reconsider; this is a soft heuristic, not a guaranteed "zero configuration" proof.

### 5. Good/Base/Bad Cases

- Good: OpenCode-only user with real usage history -> `overview.summary.total_requests > 0` -> `isFirstRun` false -> normal action queue shown.
- Bad: gating first-run purely on `installedCliCount === 0` -> permanently true for OpenCode-only users no matter how long they've used the app.

---

## Scenario: Compact card empty/onboarding states should not import `EmptyState`

### 1. Scope / Trigger

- Trigger: adding an empty-state or onboarding affordance inside a Dashboard grid card (roughly 4–8 grid columns wide, sharing row height with a sibling card via `align-items: stretch`).

### 2. Contracts

- `ccr-ui/src/ui/empty-state.tsx` has `min-h-[300px]` and full-page/section-level padding (`p-12`) — designed for a whole view's empty state, not a card slot that shares height with a sibling action/readiness card.
- For a card-local empty/onboarding state, replicate `EmptyState`'s visual language inline (icon circle, title, description, optional numbered steps) sized to the card's existing padding/gap tokens (`--home-card-pad`, `--home-text-*`), rather than importing the component. See `DashboardNextActions.tsx`'s `ONBOARDING_STEPS` / `dashboard-actions__onboarding` block for the pattern.

### 3. Good/Base/Bad Cases

- Good: `DashboardNextActions.tsx` renders its 3-step onboarding list inline, reusing `.dashboard-action`-adjacent styling at the card's own scale.
- Bad: `{showOnboarding ? <EmptyState .../> : null}` inside a `dashboard-grid__actions` slot — forces the card (and, via `align-items: stretch`, its sibling) to at least 300px+ regardless of the grid's actual space budget.

---

## Scenario: Status-metric `tone` drives the StatTile shell only

### 1. Scope / Trigger

- Trigger: changing `src/ui/stat-tile.tsx` badge rendering, wiring `tone` in `DashboardUsageMovement.tsx`, or changing `buildStatusMetrics()` tone assignment. Home no longer consumes `statusMetrics` (`08-25-home-runtime-layout`); `buildDashboardPresentation` still produces the array.
- Introduced by `08-18-overview-home-visual`: `DashboardStatusMetric.tone` was already computed, but the ledger dropped it and usage summary tiles stayed bare.

### 2. Signatures

- `DashboardStatusMetric.tone: DashboardTone` (`neutral | success | warning | danger | accent`) — assigned in `buildStatusMetrics()`.
- `StatTile` optional `tone?: 'neutral' | 'success' | 'warning' | 'danger' | 'accent'` — the union lives on the primitive. Do not import `DashboardTone` into `StatTile`.
- Home no longer wires `statusMetrics` into StatTile. Usage summary tiles: `tone="neutral"`.

### 3. Contracts

- `tone` drives only the value's square badge shell (`.stat-tile__value--badge` + `data-tone`): 10% fill, 18% border, optional 6px tone dot. Digits stay `--color-text-primary` + `tabular-nums`.
- Omit `tone` → bare tile (label + value + hint), no shell, no `data-tone`. Other StatTile call sites stay bare unless they already pass `tone`.
- Do not change `countSignals`, `buildReadiness`, `isFirstRun`, or `buildStatusMetrics()` tone assignment on this visual path.
- Do not wrap StatTile in `ui-card`. Do not paint digits with semantic or accent ink. Do not use a solid accent fill on the number or the whole tile.

### 4. Tests Required

- `ccr-ui/tests/ui/ui-primitives.smoke.test.tsx` — bare tile without `tone`; `tone: 'success'` has `data-tone`, the badge class, no `ui-card`, and source still contains `tabular-nums`.
- `ccr-ui/tests/dashboard/dashboard-presentation.smoke.test.ts` — existing judgment expectations stay green.
- `ccr-ui/tests/shell/react-shell.smoke.test.tsx` — root route mounts `DashboardView` (`.dashboard-view`).

---

## Scenario: Platform sparkline and trackingHealth must not treat all-zero series as untracked

### 1. Scope / Trigger

- Trigger: adding fields to `DashboardPlatformRow`, changing `buildPlatformRows()`, or changing how `DashboardPlatformMatrix` decides the untracked placeholder.

### 2. Signatures

- `DashboardPlatformRow.sparkline?: number[]` — per-day `requests` from `overview.series`, mapped by `usageKey` (`gemini` → `antigravity`).
- `DashboardPlatformRow.trackingHealth?: 'live' | 'degraded' | 'missing'` — from `overview.archive.source_health`, matching `source === usageKey` or the canonical source id (`gemini` also matches `antigravity`).

### 3. Contracts

- `overview == null` or empty `series` → omit `sparkline` (leave `undefined`). Do not invent a zero array.
- Backend home series pads every homepage platform to the selected day count, including untracked ones. **All-zero `sparkline` is not an untracked signal.**
- Untracked placeholder is `trackingHealth === 'missing'` only. `degraded` still shows data. Empty `source_health` leaves `trackingHealth` undefined and must not show the placeholder.
- When `trackingHealth === 'missing'`, do not emit `sparkline` and do not surface `0` as requests/tokens.

### 4. Tests Required

- `ccr-ui/tests/dashboard/dashboard-presentation.smoke.test.ts` — date-order sparkline; `gemini` → `antigravity`; `overview == null` / empty `series` → `undefined`; all-zero series with empty `source_health` is not missing.
- `ccr-ui/tests/dashboard/dashboard-platform-matrix.smoke.test.tsx` — `state: 'missing'` shows the placeholder; all-zero series does not.

## Scenario: Empty selected window with stale llmusage sync is not usageReady

### 1. Scope / Trigger

- Trigger: changing `compute_home_overview` bootstrap flags, `window_usage_needs_refresh`, or DashboardView bootstrap import.
- Symptom: 7D totals are 0 while readiness says "Local usage archive returned real data", because `has_any_usage` is true from older events outside the window and last `llmusage` sync predates the window start.

### 2. Signatures

- `window_usage_needs_refresh(total_requests, recent_completed_at, window_start) -> bool`
- `HomeOverviewBootstrap.needs_usage_import`
- `useUsageBootstrapImport({ needsImport })`

### 3. Contracts

- `needs_usage_import` is true when there is no usage DB at all, **or** the selected window has `total_requests == 0` and `archive.recent_completed_at` is missing or local-date-before `window_start`.
- `is_warm` stays `!needs_usage_import && !needs_session_index`. A stale empty 7D window must not present `usageReady`.
- `DashboardView` starts the same bootstrap import job as the Usage page (`recentDays: 30`) when `needs_usage_import` is true. Completely empty DBs still bootstrap; historical data outside the window no longer suppresses import.
- Do not delete user `llmusage.db` or `log_entries` to hide empty windows.

### 4. Validation & Error Matrix

| Condition | Result |
| --- | --- |
| Window has requests | `needs_usage_import` false (unless cold DB) |
| Window 0 requests, last sync inside window | no extra import |
| Window 0 requests, last sync before window start | `needs_usage_import` true; dashboard bootstrap import |

### 5. Tests Required

- `window_usage_needs_refresh_when_sync_predates_empty_window`
- `compute_home_overview_marks_stale_empty_window_as_needs_import`
- `compute_home_overview_joins_usage_series_and_marks_warm_bootstrap` stays warm when today has events

## Scenario: GPUI Overview data status and scope labels state facts only

Updated 2026-12-23 for #408. The visual rules live in `ccr-desktop/DESIGN.md`; this section owns the data-to-copy contract.

### 1. Scope / Trigger

- Trigger: changing `ccr-desktop` `runtime::insights::{WorkbenchReport, SessionScope}`, `runtime/insights/data_status.rs`, `features/{data_status,usage_copy}.rs`, `features/overview/{header,model,daily,activity,insights}.rs`, `ccr_app::sessions::archive_index`, or `ccr_usage::sync_status`.
- Root cause it prevents: an early redesign said "not imported after 10-21" because the last *successful* llmusage sync was 10-21, while the chart showed real rows for 11-02 to 11-05. The last success is `MAX(finished_at)` over successful `run_log` rows of the import commands (`sync`, `sync --rebuild`, `hook-run`). It has no source attribution, so it covers any source. A run that fails can still import rows, so the last successful sync is not the last day of data.

### 2. Signatures

- `ccr_usage::UsageSyncStatus { last_success_at: Option<String>, latest: Option<SyncRunState> }`; `SyncRunState::{Succeeded, Running, Interrupted, Failed, Aborted}`.
- `UsageDataStatus::{Missing, Unreadable, Known(UsageSyncReading)}`; `UsageSyncReading { last_success: LastSuccess, stale, latest }` with `syncing()`, `abnormal()`, `needs_sync()`; `LastSuccess::{NotRecorded, UnknownTime, At("MM-DD HH:mm")}`.
- `SessionArchiveStatus::{Unreadable, Known(ArchiveIndex)}`; `ArchiveIndex::coverage(clock, since, until) -> ArchiveCoverage::{Unindexed, Stale(Option<date>), Through(date), Full}`.
- `WorkbenchReport { session_scope: SessionScope, session_count, previous_session_count, activity: Option<HomeInsightsSnapshot>, .. }`; `SessionScope::{Window, Through(date), Stale(Option<date>), Unindexed, Unreadable, Unavailable}`.
- Copy: `features::data_status::{UsageStatusCopy, UsageNotice, SessionArchiveCopy}` and `features::usage_copy::{previous_summary, previous_sessions, ChangeCopy}`.

### 3. Contracts

- Data status is read on its own, not as part of the report. It never writes the llmusage database or the session archive. SSH environments are refused and show neither status.
- `stale` is true when the last success's local date, in the report time zone, precedes the report date, or when no success time is known. `needs_sync()` is `!syncing() && (stale || abnormal())`: an import in progress always wins.
- A `running` record counts as `Running` only when the worker lock has not expired and was taken no later than the record started (compared in whole seconds). Otherwise it is `Interrupted`, also when a lock or start time is stored but unreadable. The comparison truncates to whole seconds because `run_log` stores no fraction, so it is off by up to one second. A database without the needed tables or columns yields `latest: None`; do not guess. CCR never clears the lock or retries.
- An import started by this app reads as `Running` while it is queued or waiting for the lock, before llmusage writes its run record. That includes a first import, when the database does not exist yet: the status is then `Known`, not `Missing`. The Overview re-reads the status when such an import starts, and the whole report when it ends.
- Usage copy states only what was recorded:
  - `Last successful sync (any source) MM-DD HH:mm (zone)`, `No successful sync recorded (any source)`, or `Sync time unreadable (any source)`. Chinese copy uses `（任意来源）`.
  - The run state comes first: `Syncing usage`, `Last sync did not finish normally`, `Last sync failed`, `Last sync was aborted`.
  - `Newer usage may be incomplete` is added when the run is abnormal, or when the data is stale and a success time is known. Never write "not imported after X", and never infer why trailing days are empty.
- `Missing` leaves the reason to the read result and offers only the llmusage install link. `Unreadable` says `Cannot read sync records`, with no warning and no action. `Sync usage` appears only when `needs_sync()`.
- The sidebar notice uses the same reading and wording through `UsageNotice`. It has no date and no action of its own, and it ignores the session archive.
- The archive's age depends on the selected range, so judge it through `ArchiveIndex::coverage`. The header line and the session reading both use the dates of the shown report, so they agree after midnight until the next read. The session reading follows `SessionScope`:

| Scope | Reading | Note |
| --- | --- | --- |
| `Window` | count, including a real `0` | change against the previous period |
| `Through(date)` | count of the whole range | `Fully indexed through <date>`, no comparison |
| `Stale(date)` | `Out of date` | last complete index date or `time unknown`, plus a link to Agent sessions |
| `Unindexed` | `Unindexed` | `Archive not indexed` |
| `Unreadable` / `Unavailable` | `Unavailable` | the reason |

- A state is never shown as `0`. An unreadable archive degrades only the session readings; activity and the other metrics stay.
- A source with tokens but no requests has records: it is listed with `0 requests` and `0%`, never as `No records`. The daily chart plots requests, so such a source gets no series, and its recorded-day note counts days with requests.
- The previous period is the adjacent period of equal length, shared with the Usage page. A missing, unreadable, zero or cost-incomplete baseline shows its reason instead of a percentage.
- The daily chart draws every day of the range. When some days have no records it states `Records on M of N days`, independent of the sync state.
- Every module whose range differs from the page range names its range:
  - Activity: `Last 53 weeks · since YYYY-MM-DD`, with the year, because "since 11-03" would read as this month. Its summary reads only 53-week fields.
  - Distribution and Leaders: `All history`.
- A failed usage projection yields `activity: None`. The Overview then draws no insight modules. It does not zero-fill them.
- Usage SQL stays in `crates/ccr-usage`. These modules reuse `HomeInsightsSnapshot` and add no SQL.

### 4. Tests Required

- `crates/ccr-usage/src/sync_status.rs`: `finished_imports_report_their_outcome_and_keep_the_last_success`, `running_needs_a_live_lock_taken_before_the_record`, `only_import_commands_count_in_record_order`, `older_databases_report_only_the_last_success`, `unreadable_records_are_an_error_and_not_a_missing_success`
- `ccr-desktop/src/runtime/insights/data_status/tests.rs`: `last_success_uses_the_report_timezone_and_marks_older_days_stale`, `a_new_import_is_offered_only_when_stale_or_abnormal`, `status_is_read_on_its_own_without_writing_the_database`, `session_archive_status_never_creates_or_writes_the_archive`
- `ccr-desktop/src/runtime/insights/tests.rs`: `unreadable_archive_keeps_activity_and_only_sessions_degrade`, `workbench_never_reads_an_outdated_archive_as_zero_sessions`, `workbench_and_usage_page_compare_the_same_previous_period`, `failed_usage_projection_yields_no_activity`
- `ccr-desktop/src/features/overview/tests.rs`: `recorded_days_are_a_fact_apart_from_sync_state`, `kpis_state_why_a_previous_period_cannot_be_compared`, `chinese_copy_keeps_scopes_and_freshness`, `missing_projection_states_its_reason_and_draws_no_insights`
- `ccr-desktop/src/features/overview/tests/usage_status.rs`: `each_sync_state_names_itself_and_offers_only_a_useful_entry`, `a_first_import_shows_as_syncing_from_start_to_finish`
- `ccr-desktop/src/features/overview/tests/session_archive.rs`: `each_archive_state_is_named_and_only_an_outdated_one_has_a_link`, `the_header_line_dates_the_archive_and_warns_only_when_out_of_date`, `past_midnight_the_header_still_judges_by_the_shown_report`
- `ccr-desktop/src/features/overview/tests/platforms.rs`: `a_source_with_tokens_but_no_requests_is_still_a_recorded_row`
