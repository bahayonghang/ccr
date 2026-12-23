# ccr-db Backend Guidelines

> Desktop/check-in/usage SQLite storage and data services.

## Scope

`crates/ccr-db` owns the desktop database layer: SQLite connection pools, schema/migrations, repositories, check-in models, usage import, and monitoring log persistence. It is independent of Axum/Tauri response types.

Reference files:

- `crates/ccr-db/src/lib.rs`
- `crates/ccr-db/src/database/mod.rs`
- `crates/ccr-db/src/core/error.rs`
- `crates/ccr-db/src/services/usage_import_service.rs`

## Structure

Keep the existing storage split:

- `database/` for pool setup, schema, migrations, and repositories.
- `models/` for check-in, platform, usage, and monitoring data.
- `services/` for import, conversion, and log persistence.
- `core/` for database/migration errors.

Do not add UI command handlers or HTTP response conversion in this crate.

### Check-in attempts (#368)

Use the existing record ID as the attempt ID. Before sending a check-in, persist a provisional `failed` row with `error_code=result_unknown` inside the admitted writer transaction. Resolve the same account and record only while the code still indicates an unresolved attempt and no later row has been inserted for that account. Never hold a SQLite writer across a network wait. Keep historical rows when IDs are reused. For the current day, compare full instants against both account and provider creation times and exclude future rows. The service owns the day boundary and the decision to submit. New submission IDs combine a fresh nonce with a digest bound to the timestamp and the captured account and provider identity, including the encrypted credentials. For cookie-only accounts, include the observed preflight user ID in a per-attempt digest and keep its plaintext out of the identifier. Read the placeholder back after triggers run. A later skipped attempt also blocks the conditional update.

For recovery (#370), retain the original record ID and exact timestamp in the overview attempt projection. Use them for selection and revalidation. Never replace the original failed row on retry. Only a pending submission can be resolved in place.

### Optional balance preferences (#371)

`checkin_repo::balance_policy` reads missing tables as no consent and no thresholds. Only explicit settings writes create the optional tables in the admitted transaction. `checkin_balance_schedule` holds a single local plan. `checkin_balance_limits` stores one threshold per account and unit, bound to the reviewed identity. Keep the latest triggering sample ID and the original low timestamp together with the balance write. Do not create either table while browsing old databases.

Before deleting an account, compare all its threshold rows with the verified backup under the same lock as the deletion. Treat a missing optional table as an empty set. This protects thresholds added or updated after the backup from cascade deletion.

Reject ignored balance inserts. Verify a threshold save or deletion by reading back the affected unit. After retention cleanup, verify the inserted sample by ID, the exact account refresh time and the account's complete set of limits before committing. Any mismatch rolls back the refresh.

## Local check-in notifications (#374)

Read receipt bodies independently of notification settings. Surface unreadable rows as gaps without exposing raw contents. Use the original attempt IDs and timestamps to verify daily links, retaining the exact local day bounds.

`checkin_repo::notifications` reads missing storage as an empty inbox. Only explicit settings edits, completed tasks and enabled daily summaries create `main.checkin_inbox`. The validated immediate writer compares settings and claims event IDs, daily dates and low-balance episodes before handing any request to the desktop. Reject triggers and read back written values. The 100-message read limit must not remove older deduplication keys.

## Local check-in policy (#372)

`checkin_repo::schedule` reads a single optional document from
`main.checkin_schedule`. A missing table is valid for old clients. Only an
explicit save may add the table inside the caller's admitted check-in write
transaction. Reject malformed rows, triggers and ignored writes. Verify the
document before commit. The policy belongs only to this local database and
is separate from exported credentials, account extensions and attempt history.

For scheduled check-ins (#373), prefix the random attempt nonce with
`checkin_repo::schedule::ATTEMPT_PREFIX` before binding it to the site user and
timestamp. Preserve the ID across provisional submission and resolution.
Read recent automatic attempts from the same ledger, filtering out future
rows and reused identities. Keep provider messages and credentials out of this
projection. The retry budget comes from all actual daily attempts, independent
of the recent history display limit. Project only allowlisted reason codes.
After a scheduled completion, a failed balance follow-up may set an empty
`error_code` to `balance_refresh_failed` for the same admitted identity,
record ID, timestamp and status. Compare every original receipt field
including nullable reward, message and balance values before the update
and again after triggers run. Roll back the marker on any mismatch.

## Database Patterns

Use `rusqlite` and `r2d2_sqlite` through `DbPool`. Pool construction and PRAGMAs (`WAL`, `busy_timeout`, `foreign_keys`, ...) are owned by `ccr_core::core::sqlite` — the single SQLite seam for the whole workspace; `ccr_db::database` re-exports `DbPool`/`DbConnection`/`PoolConfig` from it and adds the `DbError` boundary. Do not add another pool factory or a forwarding `pool` submodule.

The Tauri app initializes `~/.ccr-ui/ccr-ui.db` through `initialize_app_pool_verified(ccr_checkin::device_key_verifier(...))`. One pool (max_size=8) is created, migrations run once, and the SAME instance is registered as `GLOBAL_POOL` and returned for `AppState.db_pool`. Never open a second pool on `ccr-ui.db`. Usage archive uses a separate pool via `create_usage_archive_pool()`. Only this archive accepts its v1001/1002 import markers.

GPUI command state and observer initialization use `local_metadata_pool()` to prepare the initial and observer tables without importing legacy JSON or upgrading existing check-in tables. This shares the pool with `local_checkin_pool()`. Neither caller publishes a partially upgraded pool. Full application initialization reuses that pool and only registers it on success. After publication, repeated initialization checks the database path and reuses the global pool without running migrations again. The no-verifier entry points fail closed if a schema change requires checking encrypted accounts. Exercise publication, refusal, retry and reuse with an active writer in the isolated child in `database/mod.rs`.

The native check-in writer and full application migrations share `database::checkin_compat`. Compare the schema and markers in a single snapshot. For missing check-in columns (or a full-client v10 balance rewrite), recheck under `BEGIN IMMEDIATE`, verify the original credentials, and verify a private SQLite snapshot before the schema change. Commit only once all expected columns and version markers survive. Native check-in writes never run v10 or unrelated application migrations.

`database::checkin_recovery` manages one optional `checkin_import_recovery` row in the shared database. Only a confirmed import into existing storage with committed changes publishes it, inside the same transaction. It records a generated filename, UTC timestamp, full snapshot checksum and post-import configuration fingerprint. A reader treats an absent table as no recovery point. Restore under `BEGIN IMMEDIATE`, check the marker and exact current rows, and back up before changing data. Restore only changed providers/accounts. Reject unknown columns, new dependencies and side effects from triggers or cascades. Verify the result and consume the marker in the same commit.

For the check-in account table, `checkin_repo::attempt_states` returns only
one outcome per account in the supplied time window. Prefer completion, then pending confirmation, then the latest failure or skip by instant and ID.
The `ccr-checkin` facade supplies the business day boundary and eligible account set to the shared projection.

Provider and account timestamps, plus record timestamps in the daily statistics
export, accept RFC 3339 and the UTC text written by SQLite `CURRENT_TIMESTAMP`,
including fractional seconds. Never substitute the
read time for a stored creation date. Invalid timestamps fail the read.
`matches_delete_backup` streams the entire account row, records and balances
against the verified backup under the live write lock before later deletions.

Explicit embedding/fixture initialization uses `initialize_app_pool_at(path,
migration_home)`, which refuses an already-bound global pool and returns that
same newly registered instance. `create_app_pool_at` creates an independent
captured pool without registration. `create_usage_archive_pool_at(path,
migration_home, legacy_ui_path)` keeps the archive separate and passes both
legacy roots to the existing migration owner without resolving HOME. Preserve
ordinary wrapper behavior; exercise process-global registration in an isolated
subprocess instead of resetting the singleton or serializing the full suite.

Repository/manager code reaches the database either through the global-path free functions `with_connection`/`transaction`, or through an injected `DbAccess` handle (`Global` | `Pool(DbPool)`, same `DbError` surface). Managers that need unit tests should take `DbAccess` (constructor keeps a `Global` default so callers don't change); see `ccr-checkin` `AccountManager::with_db` for the pilot pattern.

Usage archive storage lives under `~/.ccr/analytics/usage.db`, honoring `CCR_DATA_DIR`/`CCR_ROOT`. Desktop UI state uses `~/.ccr-ui/ccr-ui.db`.

For read-only upstream usage databases, open with `SQLITE_OPEN_READ_ONLY` as `UsageImportService` does. Do not migrate or mutate upstream tool databases.

### Convention: Additive column migrations

**What**: Adding a column to an existing table requires updating both `schema.rs` `CREATE_TABLES_SQL` (so fresh databases get the column directly) and a guarded migration in `migrations.rs` (`is_migration_applied` + `table_has_column` guard around `ALTER TABLE ... ADD COLUMN`, so existing databases upgrade idempotently).

**Why**: Either half alone diverges fresh-install schema from upgraded schema; the `table_has_column` guard keeps the migration safe to re-run and safe against fresh databases that already carry the column.

**Exception**: `usage_session_index_state` in the session archive is created only by `usage_repo::ensure_session_index_record` inside the index transaction, because GPUI opens archives without running migrations. See the #414 section in `ccr-app/backend/shared-desktop-services.md`.

**Example**: migration v15 `checkin_providers_builtin_id` adds `checkin_providers.builtin_id TEXT NULL` — a nullable link to the providers-catalog entry id. Old rows stay NULL (consumers fall back to name matching); `set_provider_builtin_id_if_missing` writes only NULL rows and never overwrites an existing value.

## Decision Record: SQLite Seam Shape (2026-07-05, 07-03-arch-sqlite-seam)

Evidence: `.trellis/tasks/archive/2026-07/07-03-arch-sqlite-seam/research/veto-research.md`.

- **Three database files stay separate — do not propose merging.** `~/.ccr/data.db` (CLI process, ccr-store) vs `~/.ccr-ui/ccr-ui.db` (desktop process) vs `~/.ccr/analytics/usage.db` (durable archive, deliberately split out of ccr-ui.db in aa5af6c1). Different processes, roots, and lifecycles.
- **The two migration runners stay separate.** ccr-store uses a name-based `migrations(id, name, applied_at)` table; ccr-db uses a version-based `migrations(version, name, applied_at)` table — same table name, different schema, both with published history. Merging runners would rewrite published migration semantics for no benefit.
- **No cross-stack seam crate.** CLI-side crates (ccr/ccr-cli → ccr-store) do not depend on ccr-db; a shared seam inside ccr-db would drag migrations + check-in models into every CLI build. The seam is `ccr_core::core::sqlite`, which both stacks already consume.
- Error direction follows the CcrError Freeze ADR: the seam speaks primitives, ccr-db wraps into `DbError`, ccr-store wraps into `CcrError` at its own boundary; no `impl From<DbError> for CcrError`.

## Native check-in record queries (#367)

`repositories::checkin_history::read_page` runs inside one short-lived read-only transaction. Count and page use identical filters, including inclusive local calendar days and literal search over redacted fields. Use `checkin_repo::saved_time` for RFC 3339 values and the UTC timestamps written by SQLite. Sort by instant and record ID, retaining every attempt and returning up to 20 rows. Never join a record to a newer account or provider reusing the same ID. Unresolved targets remain visible in the unfiltered ledger.

Include both IDs and both creation times in the account history cache key. Resolve `RecordTarget::read` inside the transaction that reads the detail. Reject a changed target and omit attempts and balance samples predating the current account or provider.

Account detail and overview share `checkin_repo::overview` projections. Apply the optional account filter in SQL before decoding attempts and computing the prior sample. Preserve instant and ID ordering across SQLite UTC and RFC 3339 values. Keep calendar policy and reward verification in `ccr-checkin`.

Bind account filters to `RecordTarget` and provider filters to `RecordProvider`. Recheck both in the read transaction before counting and paging. Allow renames. Return an explicit stale selection and zero matches if an ID was reused.

`checkin_repo::latest_balance_states` compares mixed-format samples by instant, resolving ties by full timestamp precision and ID. An unreadable timestamp makes only the affected account's latest balance unavailable. Never substitute the read time. Keep all other account and record reads usable.

## Error Handling

Use `DbError` and `MigrationError`. Convert `rusqlite`, IO, and serialization errors at the database boundary and include operation context. (`ExecutorError` and `core/executor.rs` were deleted in 07-03-arch-sqlite-seam: zero callers workspace-wide, a leftover from the pre-Tauri web backend.)

Do not use catch-all strings when the caller needs to distinguish pool, migration, query, or serialization failures.

## Logging

Use `tracing::info!` for database initialization and import summaries; `debug!`/`warn!` for import details and skipped records. Avoid logging raw request/response bodies or sensitive account fields.

## Testing

Use `database::initialize_for_test()` for in-memory SQLite tests and local mutex guards where global database state is involved. Use `TempDir` for imported usage files and fixture databases.

## Verification

For database changes, run:

- `just fmt-check`
- `cargo test -p ccr-db -- --test-threads=1`
- `just lint-strict`

Run UI/Tauri checks as well when `ccr-ui/src-tauri` consumers are affected.

## Scenario: Transactional migrations and v3 usage repair

### 1. Scope / Trigger

- Trigger: changing ccr-db schema migrations, data backfills, migration
  postconditions, or history markers.
- Published migration numbers are immutable. Historical v3 backfill gaps are
  repaired by v16; never rewrite an existing v3 marker in place.

### 2. Signatures

- `apply_migration(conn, version, name, migrate, validate_postconditions, marker_name)`
- `run_migration_v16(conn: &Connection) -> MigrationResult<()>`
- `migration_rejections(version, row_id, error_code, created_at)` with primary
  key `(version, row_id)`.

### 3. Contracts

- One SQLite transaction contains schema/data work, postcondition validation,
  count-bearing marker insertion, and commit.
- v16 processes every row whose extracted usage fields are missing. Each
  candidate ends as repaired or as one coded rejection; raw JSON is never
  stored in rejection details.
- Row decode and UPDATE errors propagate and roll back rejections, data, schema,
  and marker. Malformed business JSON is the only expected row rejection.
- A real file database with repair candidates is copied with `VACUUM INTO`
  before v16; the backup must pass `PRAGMA integrity_check`. In-memory databases
  skip this file-only preflight.

### 4. Validation & Error Matrix

- Row decode or UPDATE fails -> transaction rolls back; no marker.
- Malformed `record_json` -> `malformed_record_json` rejection; no raw payload.
- `processed != repaired + rejected` -> fail postcondition and roll back.
- Remaining inconsistent rows do not equal rejection rows -> fail and roll
  back.
- Backup creation/open/integrity check fails -> do not begin v16 mutation.

### 5. Good/Base/Bad Cases

- Good: one valid and one malformed candidate produce
  `repair_usage_v3_backfill[processed=2,repaired=1,rejected=1]`.
- Base: no candidates records a zero-count marker without a backup.
- Bad: `.filter_map(|row| row.ok())`, ignored UPDATE results, or inserting the
  marker outside the data transaction.

### 6. Tests Required

- Inject a BLOB row id and a failing UPDATE trigger; assert no marker or partial
  accounting, then prove retry succeeds.
- Fail after transactional DDL and assert both table and marker are absent.
- Upgrade a file-backed historical-v3 fixture twice; assert exactly one
  pre-migration backup, backup `integrity_check = ok`, v16 idempotence, and
  stable repaired/rejected counts.
- Run `cargo test -p ccr-db migration -- --test-threads=1`, full ccr-db tests,
  `just lint-strict`, and `just test`.

### 7. Wrong vs Correct

#### Wrong

```rust
for row in rows.filter_map(|row| row.ok()) {
    let _ = update.execute(params![row]);
}
conn.execute(INSERT_MIGRATION_SQL, params![version, name, now])?;
```

#### Correct

```rust
apply_migration(conn, version, name, migrate, validate_postconditions, marker_name)?;
```

Success means committed schema/data plus verified postconditions and a marker,
not merely that a backfill loop returned.

## Scenario: UTF-8 migration source comments

### 1. Scope / Trigger

- Trigger: editing comments or string-adjacent documentation in
  `crates/ccr-db/src/database/migrations.rs`.

### 2. Signatures

- Source encoding: UTF-8.
- Corruption search:
  `rg -n '鍔|浠|璇|鐨|鏁|鏍|锛|鈥|�' crates/ccr-db/src/database/migrations.rs`.

### 3. Contracts

- Preserve migration code and published SQL while repairing mojibake comments.
- Reconstruct comment meaning from the adjacent operation; do not guess data or
  change executable strings as part of an encoding-only repair.

### 4. Validation & Error Matrix

- Known corruption marker remains -> acceptance fails.
- Executable SQL or migration behavior changes in an encoding-only diff ->
  split and review as a migration change.

### 5. Good/Base/Bad Cases

- Good: replace a corrupted comment above the pricing query with
  `// 加载定价表`.
- Base: leave valid English or Chinese comments unchanged.
- Bad: re-encode the whole file blindly or modify SQL while claiming a comment
  repair.

### 6. Tests Required

- Run the corruption search and assert zero matches.
- Run `cargo test -p ccr-db migration -- --test-threads=1` and `just fmt-check`.

### 7. Wrong vs Correct

#### Wrong

```rust
// 鍔犺浇瀹氫环琛?
```

#### Correct

```rust
// 加载定价表
```

## Scenario: Checked monitoring persistence and failed COMMIT

### 1. Scope / Trigger

- Changing `LogPersistenceService`, its checked monitoring consumers, or
  `log_repo::insert_logs_batch`.

### 2. Signatures

- `LogPersistenceService::with_db(config, DbAccess)` captures the database for
  every operation; `new(config)` retains the ordinary Global default.
- `append_entry_checked(&MonitoringEntry) -> LogPersistenceTicket` and
  `force_flush_checked() -> LogFlushReceipt` supplement the existing unit APIs.
- `LogPersistenceTicket::{entry_id, state}` identifies one submitted entry;
  states are Buffered, Attempting, Committed and Failed with an attempted flag.

### 3. Contracts

- Queue admission is not persistence. A ticket becomes Committed only after
  the repository's successful COMMIT. Pool checkout failure is not a database
  attempt; a transaction error is an attempted failure.
- Ordinary append/flush calls can flush mixed ordinary/checked batches. They
  must update the same per-entry tickets. Consumers attribute their own IDs,
  not the whole mixed batch receipt, and account each terminal ticket once.
- A flush receipt's remaining buffer is not proof that another drained batch
  has finished. Retain and join real I/O before declaring a run terminal.
- Preserve threshold, capacity, failure-drop and INSERT OR REPLACE behavior.
  Pending tickets fail when their owner drops; already terminal results stay
  terminal. Captured Pool access never falls back to Global.
- On INSERT **or COMMIT** error, attempt ROLLBACK before returning the original
  SQLite error. A failed COMMIT may leave the pooled connection in a transaction.
  Rollback remains best effort; do not claim recovery from catastrophic I/O.

### 4. Validation & Error Matrix

- Pool unavailable -> Failed(attempted=false), zero committed.
- Transaction/COMMIT error -> Failed(attempted=true), zero committed; failed
  rows cannot leak into a later successful batch.
- Ordinary caller flushes a mixed batch -> checked tickets still resolve.
- Flush still executing -> Attempting remains observable until actual I/O ends.

### 5. Good/Base/Bad Cases

- Good: caller retains its ticket through ordinary threshold flush and counts
  Committed once after successful COMMIT.
- Base: ordinary unit callers keep their existing behavior and signature.
- Bad: count an append invocation, a drained buffer or the whole mixed receipt
  as the checked run's durable rows.

### 6. Tests Required

- `cargo test -p ccr-db log_persistence -- --skip export_bindings`, default
  parallelism: mixed threshold/unit final flush, failure/drop, isolated Global
  failure, and real owned SQLite lock with Attempting until joined I/O.
- `checked_commit_failure_rolls_back_before_reusing_the_connection`: a temporary
  DELETE-journal database plus a reader lock forces real COMMIT BUSY; assert the
  original error, restored autocommit, failed IDs absent and later batch clean.
- Strict all-target/all-feature Clippy and affected desktop adapter checks.

### 7. Wrong vs Correct

```rust
// Wrong: COMMIT can fail while the transaction is still active.
conn.execute_batch("COMMIT")?;
```

```rust
// Correct: preserve the original error and release the failed transaction.
if let Err(error) = conn.execute_batch("COMMIT") {
    let _ = conn.execute_batch("ROLLBACK");
    return Err(error);
}
```
