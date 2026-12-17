# ccr-checkin Backend Guidelines

> Check-in business facade over ccr-db storage and provider services.

## Scope

`crates/ccr-checkin` owns check-in orchestration, CDK redemption, encrypted check-in credentials, and a facade over `ccr-db` check-in models/repositories.

Reference files:

- `crates/ccr-checkin/src/lib.rs`
- `crates/ccr-checkin/src/core/error.rs`
- `crates/ccr-checkin/src/core/crypto.rs`
- `crates/ccr-checkin/src/services/checkin_service.rs`
- `crates/ccr-checkin/src/services/cdk_service.rs`

## Structure

Keep the split:

- `core/` for crypto and check-in-specific errors.
- `managers/checkin/` for account and record management.
- `services/` for network orchestration and dashboard/stat computations.
- `models::checkin` re-exports come from `ccr-db`.

Do not duplicate check-in database models in this crate; use `ccr_db::models::checkin`.

Database access goes through named `ccr_db::database` paths. Do not reintroduce a wholesale `pub use ccr_db::database;` in `lib.rs` — it had zero external consumers and made ccr-db's entire pool/schema/repository surface part of this crate's contract (removed in 07-03-arch-sqlite-seam).

## Database And Crypto Boundaries

Database initialization is owned by `ccr-db`; tests call `database::initialize_for_test()`, or — for manager-level unit tests — inject an independent in-memory pool via `ccr_db::database::DbAccess::Pool` (see `AccountManager::with_db`; constructors keep a `DbAccess::Global` default so production callers stay unchanged). Check-in account secrets must pass through `CryptoManager` and should never be logged or stored in plaintext outside intentional encrypted fields.

`CryptoManager::decrypt` returns `ccr_core::Secret` — decrypted cookies are wrapped at the boundary, and plaintext leaves only via `expose()` at Cookie-header construction, re-encryption, and explicit plaintext export. `CreateAccountRequest`/`UpdateAccountRequest`/`ExportAccount` cookie fields are `Secret` for the same reason. The masked display string is built by iterating the cookie map and formatting each value through `Secret`'s Display — do not reintroduce a local masking rule (see Secrets And Masking in `ccr-core/backend/backend-guidelines.md`).

`AccountManager::update` must not initialize crypto for metadata-only requests
(`cookies_json: None`): preserve the original encrypted bytes even when the key
is absent. Cookie replacement loads the existing key and fails before DB writes
if it is missing or damaged; it must never generate a replacement key. Cover
both cases with an injected pool and captured temporary locks. This contract
does not redefine account creation or other legacy import/export recovery flows.

Account notes, groups and tags are plaintext display metadata under
`extra_config.ccr_account_profile`. A present profile must be a JSON object.
Ignore other shapes on read and reject profile edits without overwriting the
original account or extension data. Project only the display fields. Compare the
reviewed raw profile version inside the writer transaction. Merge only fields
edited in the form to preserve the original text behind redacted display values
and unrelated provider extensions. A reviewed enable, disable or deletion
checks both the account and provider version for each target under its own
write lock. Verify one full database backup before the first deletion. If a
later account or its associated records, balances or thresholds differ from that backup,
reject its deletion and report the failure for that target.

Network services use `reqwest` clients and proxy detection. Preserve explicit WAF/Cloudflare/cookie-expired error classification in `CheckinServiceError::error_code()`.

A successful balance query commits its sample, the account's `last_balance_check_at` (the same instant), the matching low balance episode and retention cleanup in one transaction. If persistence fails, the previous snapshot and refresh time remain available together. Native single and batch queries skip successful refreshes aged at least zero and less than 30 seconds. Before dispatching each queued account, recheck its saved eligibility, provider identity and last successful sample. Pin the admitted provider for that request.

Use `balance_policy` for independent sampling and account thresholds. The default interval is six hours with sampling disabled. Save reviewed identities only after confirmation. Claim a due cycle under the writer lock before dispatch, even when it has no eligible accounts. Wait for the committed deadline or retry after a failed claim. Recheck consent and identity before each request. Pause clears consent. The desktop owns the timer and shared operation admission.

Run scheduled jobs through `Services::run_background_checkin`. Wait for that job's own subscription. A busy scheduler can await `wait_checkin_idle` and re-evaluate its plan. Keep the foreground result, created identity, import receipt and last manual job intact even if the UI has not consumed them. Track the last consumed foreground and background revisions in the observer. Switching tabs and opening tools can read a newer state before the observer reloads the account snapshot. A completed balance cycle can advance the next deadline without producing a report. Retain the latest manual, scheduled check-in and periodic balance reports independently. Allow switching between available reports after navigation. Include Run now in the manual panel and in the saved schedule history.

Keep manual confirmations cancellable while background work runs. The displayed busy state can lag behind runtime admission. Only after admission succeeds may the UI transfer a reviewed command, clear an alert draft, advance enrollment to saving, mark a catalog addition pending or consume a schedule preview. Keep a rejection notice through the automatic reload so the user knows to retry or cancel. Recheck reviewed targets on retry. A balance update changes the account row version and requires a fresh schedule review.

Bind thresholds to the account, its credentials and the site independently of enabled state. Recheck the full reviewed identity on edits and network requests. An unreadable optional plan or threshold table disables that setting while account management and check-in preview stay available. An unreadable plan must not hide valid low balance alerts. Store and compare unrounded converted balances. Report unknown units, inconsistent units and unsupported conversions as distinct `BalanceUnitError` values in GPUI. Their shared API error code stays `api_error`. Record these remote responses as a failed balance observation even when check-in succeeded.

Arm a threshold only for future successful samples in its recognized unit. A lower balance starts or continues one episode. A value at or above the threshold clears it. Project the episode only with the latest usable sample for this identity, within the same 24-hour window as the overview. Reject conflicting or unknown explicit currencies and unsupported quota conversions. See `ccr-desktop/src/runtime/checkin/operations/balance_tests.rs`.

Native check-in and balance jobs bind the reviewed account, creation time,
enabled state, provider, encrypted cookie and API user to one opaque identity.
Revalidate it before decryption and within the transaction saving the result.
When a caller such as Tauri supplies only an account ID, the service captures
the original identity before decryption and checks it again when saving.
Both check-in and balance writes recheck schema compatibility under the write
lock. If another client upgraded the catalog while a balance request was in
flight, preserve the previous sample and last refresh time.
Do not hold a writer across a network request. A historical credential error
can open the editor only while the same identity is still current.

The optional `test-support` loopback service pins one custom provider after checking the base and all composed endpoint origins. It rejects explicit and legacy built-in identities, uses a proxy-free client with redirects disabled, and has no automatic challenge handling. Native startup owns feature, switch and marked catalog admission.

## Recovery from an individual check-in failure (#370)

Select a single current attempt by account ID, record ID, exact time and outcome within its business day. A completed or unresolved attempt takes precedence over other failures. Recheck the selection under the account lock, after the read-only probe and inside the transaction before submission. A changed selection must not insert a new skipped attempt. Keep the recovery reference out of serialized execution results.

Check a receipt's identity digest before offering its credential editor, then revalidate the selected snapshot before decrypting credentials. A historical ID without a digest still requires the selected snapshot and current attempt checks. Keep saved replacements independent per account and attempt. A newer result, changed identity or new day invalidates the affected link.

Carry the selected receipt into the editor. An older job or a failed balance refresh must never grant a retry for a different check-in. Keep unresolved status consistent across the ledger, task receipt and inbox when a cookie-only probe omits or changes its user.

Temporary failures allow a confirmed retry. Site challenges require a fresh verified review. For cookie-only requests, match the original user digest when available and bind the user seen at review to the next probe. Reject a mismatch or missing user before recording a completion or submitting again. Unresolved submissions allow only read-only reconciliation of the same row. Permission refusals never authorize a retry. See `checkin_service/execution_tests.rs` and the GPUI `recovery_tests.rs` fixtures.

## Local scheduling policy and preview (#372)

`schedule::Book::read` and `schedule::Preview::read` share the caller's account snapshot.
An absent document means global scheduling is off. Keep a broken document or
unreadable history unavailable without disabling unrelated account management.
An override binds both account and provider IDs and creation times. Save only
after checking the complete reviewed rows and previous document under the
admitted immediate transaction. Never put provider messages or credentials in
the preference document.

Apply `redact_provider_feedback` to legacy account IDs in plan labels and
confirmations. Even IDs containing only letters, digits, hyphens and underscores
can be tokens. When redaction changes an ID, give each control a separate key
derived from the original ID or its position in the frozen batch. Keep the
original identity for target checks.

Use `Preview::slot` with the captured local clock and only verified UTC site
resets. The deterministic draw uses local wall minutes in [start, end), the
business day, the stable identity and the effective policy. A due slot remains
unchanged for catch-up. With catch-up disabled, skip a missed initial slot or
retry and draw only for the next business day. Completion and pending confirmation
take precedence. Only an explicit temporary failure qualifies for a bounded
same-day retry. Evaluate account and site availability from the current snapshot.
A preflight skip for a disabled account or disabled/unsupported site preserves
prior attempt evidence and the remaining retry budget.
The preview performs no dispatch. See `crates/ccr-checkin/tests/schedule.rs`.

## Scheduled execution (#373)

An old preview-only document has no execution consent. Preserve its policy and
overrides but require an explicit global enable before issuing a permit.
Only a saved preview can authorize a request. Run now may advance an initial
attempt but cannot bypass a retry delay, exhaustion, completion or ambiguity.
The first minute from a slot counts as on time, including a timer wake after
the exact second. With catch-up off, expire that permit before the preflight
and again in the submission transaction, even if it waited in a site queue.
An explicit first run may start early. A submitted request still needs its
receipt and any permitted read-only verification.

Use the same account lock and provisional record as manual jobs. Recheck
the saved policy digest, identity, business day and attempt evidence after
admission and inside the submission transaction. Check cancellation again
before any follow-up GET. Never abandon a submitted POST because of pause
or shutdown. In preflight, explicit verification challenges and credential
or permission denials block submission, confirmation and automatic retry
even on HTTP 2xx or business success. Inspect control fields and leave
display names out of this decision. Reuse `evidence::refusal` for submitted
check-ins, enrollment, connection tests and balances. Treat an empty Turnstile
token as a verification requirement, even on a 503 preflight. Ignore phrases
that confirm or waive the challenge. Check other clauses in the same message
and the remaining control fields for explicit refusals. When permission or
verification requirements conflict with a positive receipt, keep the
submission pending. Do not apply a reward, refresh a balance, confirm an
identity or replace a sample based on that receipt. A separate read-only
verification can resolve the attempt. Count only recorded temporary preflight
failures for retry intervals, including after restart.

Desktop timers resolve the next wake from a read-only snapshot, share the
task panel and retain unconsumed foreground receipts. Keep the per-origin
slot through the optional balance refresh. A storage failure with no recorded
attempt suppresses the same permit in this session. Exclude these accounts
from both the rendered plan and Run now, including previously prepared jobs.
For a competing client holding the account lock, suppress the same attempt
and schedule up to three read-only checks at 5, 30 and 90 seconds after the
conflict. Read any new attempt from the ledger for the ordinary retry budget.
The visible plan follows local day changes even while paused or disabled.
This calendar refresh alone may only read local data. Reset
confirmation paging on each new job. Limit Run now to 1,000 participants and
split larger automatic runs into batches. Verify with
`execution_tests.rs` and the desktop runtime and view `schedule_tests.rs`.

## Check-in notifications (#374)

Use the overview's verified rewards when closing the day. Preserve each New API origin as a separate quota unit. Revalidate stored units with `overview::projected_unit` on inbox read and display. Isolate receipts containing malformed origins without disclosing the raw values.

Only a newly claimed submission may trigger an unconfirmed alert. Later verification runs retain individual receipts. Bind preflight records to the same identity as submitted attempts. Preserve aggregate results but withhold daily account links unless every included attempt verifies against the current identity. A balance observation alone cannot trigger a check-in summary.

Use `notifications` for opt-in policy and durable local receipts. Bind account actions to the reviewed identity digest. Store classifications separately from follow-up balance failures and never copy raw provider text into notifications. Reuse `balance_policy::Policy::low_since` and the last instant of the prior local date in `Overview` for episodes and daily totals. Only known explicit rewards count. The desktop may receive one fixed message category and an opaque routing key after commit. A request does not confirm delivery. A missed request is not replayed on restart.

## Native attempt history (#367)

- Use `record_manager::history_page` for GPUI record browsing. Apply the same provider redaction before keyword matching and display, including account and provider names in the detail and repair editor. Use `AttemptStatus` for filters, rows and the daily summary of enabled accounts on enabled sites supporting check-in. Unknown persisted states and uncertain failure codes remain unconfirmed. Keep the existing four-state Tauri wire model unchanged.
- Show explicit success rewards including zero. Omit legacy values marked `余额差推断` and rewards on already-completed attempts without changing stored evidence.
- Revalidate account and provider IDs and creation times when following a record. A rename is allowed. A missing or replaced target cannot open the editor. Credential reads and writes check identity again. After saving, restore the invoking control once its record page has loaded. See `ccr-desktop/src/features/checkin/history_reader_tests.rs`, `history_tests.rs` and `credentials.rs` for isolated reader and headless behavior tests.

## Error Handling

Use `CheckinServiceError` for provider/account/crypto/network/API/record/balance/database failures. Convert database failures through `Database(#[from] DbError)`.

Do not use `unwrap`/`expect` in production check-in flows. Missing cookies, tokens, balances, or DB rows should become typed service errors or absent optional values.

## Logging

Use `tracing` for provider progress, proxy mode, balance/check-in milestones, and failures. Never log cookies, bearer tokens, encrypted payload plaintext, or full auth headers.

Mask cookie assignments in legacy account and provider IDs before logging check-in or balance responses. Preserve the original IDs in storage. A balance insert can log the operation without identifiers. Keep provider-controlled JSON field names out of logs and missing-balance errors. The loopback tests in `crates/ccr-checkin/src/services/checkin_service/execution_tests.rs` capture formatted tracing events through the SQLite write.

## Scenario: WAF Cookie Recovery Contracts

### 1. Scope / Trigger

- Trigger: changing WAF recovery, Tauri command payloads, cached WAF cookie validation, or provider WAF policy.
- Scope: `WafCookieManager`, `CheckinService::validate_cached_waf_access`, and the Tauri WAF commands that bridge desktop WebView recovery to the Vue check-in flow.
- Reason: the user-facing recovery flow spans provider policy, WebView cookie extraction, encrypted account cookies, cache writes, validation requests, and frontend retry state.

### 2. Signatures

- `WafCookieManager::policy_for_provider(&CheckinProvider) -> Option<WafCookiePolicy>`
- `WafCookieManager::select_required_cookies(&HashMap<String, String>, &[String]) -> WafCookieSelection`
- `CheckinService::validate_cached_waf_access(&self, account_id: &str) -> Result<WafCookieValidationResult>`
- Tauri `open_waf_login(login_url: String, provider_id: String) -> Result<WafCookieRecoveryResult, String>`
- Tauri `validate_waf_cookie_for_account(account_id: String) -> Result<WafCookieValidationResult, String>`

### 3. Contracts

- AnyRouter WAF recovery requires `acw_tc`, `cdn_sec_tc`, and `acw_sc__v2`; these names are data-sourced from `providers-catalog.json` `wafCookieNames` and consumed only through backend `WafCookiePolicy`, never duplicated as frontend-only constants.
- A saved provider needs an exact normalized catalog base URL for WAF policy, including scheme, port and deployment path. Reject conflicting identity claims. A display name, a host substring or a stored ID alone cannot authorize a different address. An ID-only policy query remains available when no address is supplied.
- `open_waf_login` may read cookie values from the WebView runtime cookie store and `document.cookie`, but its response must expose only cookie names, missing names, status, source, provider id/name, and a diagnostic message.
- Cache writes are allowed only after `WafCookieSelection::is_complete()` is true for the provider policy.
- Retry must be gated by `validate_cached_waf_access` using merged account cookies plus cached WAF cookies, and the validation method must not update balance history or account timestamps.
- Validation URL selection must prefer `WafCookiePolicy.validation_path` and fall back to the provider's `user_info_path`.

### 4. Validation & Error Matrix

- Required cookie missing -> return `persisted=false` with `missing_cookie_names`; do not cache partial cookies.
- Cookie cache absent -> validation returns `success=false`, `challenge="none"`, and a cache-missing message.
- Validation response is WAF HTML -> `success=false`, `challenge="waf"`, and no retry.
- Validation response is Cloudflare challenge -> `success=false`, `challenge="cf"`, and no retry.
- Validation HTTP status is not success -> `success=false` with the status code and no cookie or auth values.

### 5. Good/Base/Bad Cases

- Good: all required AnyRouter cookie names are present from the WebView store, cached once, validation passes, then only previously WAF-blocked accounts are retried.
- Base: `document.cookie` reports a non-empty value but `acw_sc__v2` is missing; the UI shows the missing name and stops before retry.
- Bad: caching any non-empty cookie string or retrying after validation still returns an HTML/WAF page.

### 6. Tests Required

- Unit test provider policy matching for built-in AnyRouter and `anyrouter.top`.
- Unit test cookie parsing and required-cookie selection, asserting only names are surfaced and unrelated cookie values are not selected.
- Frontend smoke test missing-cookie diagnostics and retry gating after validation.
- Run `cargo test -p ccr-checkin -- --skip export_bindings`, `bun run type-check`, `bun run test`, and `bun run tauri:check` for cross-layer changes.

### 7. Wrong vs Correct

#### Wrong

```rust
// Any non-empty cookie is not proof that the provider WAF challenge is solved.
if !cookie_str.trim().is_empty() {
    waf_cookie_manager.save(provider_id, parse_cookie_pairs(cookie_str))?;
}
```

#### Correct

```rust
let selection = WafCookieManager::select_required_cookies(&cookies, &policy.required_cookie_names);
if selection.is_complete() {
    waf_cookie_manager.save(provider_id, selection.cookies)?;
}
```

## Scenario: Providers Catalog Single Source

### 1. Scope / Trigger

- Trigger: adding/renaming/changing a built-in check-in provider, its WAF cookie policy, CDK/OAuth metadata, or platform template data; or changing how either end parses `providers-catalog.json`.
- Scope: `crates/ccr-checkin/data/providers-catalog.json` (single source of truth), `managers/checkin/builtin_providers.rs`, `managers/checkin/waf_cookie_manager.rs`, `ccr-ui/src/configs/providersCatalog.ts`, and `checkin_providers.builtin_id` consumers.

### 2. Signatures

- Data file: `crates/ccr-checkin/data/providers-catalog.json` — `{ "schemaVersion": 1, "providers": [...] }`, all keys camelCase.
- `get_providers_catalog() -> &'static [CatalogProviderEntry]` — `include_str!` + `LazyLock`; parse errors surface as a clear message at first access.
- `get_builtin_providers() -> Vec<BuiltinProvider>` / `get_builtin_provider_by_id(&str)` — unchanged public API; entries are projected from the catalog, wire format stays snake_case for the frontend mirror.
- `resolve_builtin_for_provider(&CheckinProvider) -> Option<...>` — `builtin_id` first, name fallback for legacy rows.
- `ProviderManager::backfill_builtin_ids()` — idempotent; fills only NULL `builtin_id` rows by name/base_url match (triggered from the `list_providers` Tauri command).
- DB: `checkin_providers.builtin_id TEXT NULL` (ccr-db migration v15).

### 3. Contracts

- A catalog entry = common metadata (`id`/`name`/`description`/`domain`/`icon`/`bizCategory`/`checkinCategory`/`aliases?`/`tags?`) + optional `checkin` block (field set equivalent to `BuiltinProvider`) + optional `platforms` block (claude/codex/opencode template overrides).
- `builtin_providers.rs` must not contain provider data literals (golden-test fixtures excepted). All provider data edits happen in the JSON file.
- The `platforms` block must never contain secrets or check-in-only data (`wafCookieNames`, OAuth client ids); template projection on the frontend is whitelist-based.
- Metadata lookups prefer `builtin_id` with name and normalized address fallback for legacy rows. Before WAF policy use or GPUI CDK redemption, verify the actual deployment separately. A catalog badge cannot authorize a credential destination.
- Both ends validate `schemaVersion === 1` and must fail loudly on mismatch.

### 4. Validation & Error Matrix

- `schemaVersion` != 1 -> explicit parse error naming the expected/actual version (Rust and TS).
- Malformed JSON -> explicit error with context at first catalog access; never a silent empty list.
- Provider row with NULL `builtin_id` -> name/base_url fallback matching; backfilled lazily on `list_providers`.
- `builtin_id` set but unknown in catalog -> treated as non-builtin (no panic, no policy).

### 5. Good/Base/Bad Cases

- Good: a new community site is added only to `providers-catalog.json` (checkin block + optional platforms block) and the golden tests are updated; it appears in both the check-in built-in list and the template selector.
- Base: the user renames a provider — WAF policy, CDK form, and CDK redemption still resolve through `builtin_id`.
- Bad: reintroducing a hardcoded provider vec in Rust, hardcoding WAF cookie names in the frontend, or putting credentials into the `platforms` block.

### 6. Tests Required

- `cargo test -p ccr-checkin -- --skip export_bindings` — golden tests (22-site identity table with order, standard-site invariants, special-site full-field equality), serde roundtrip, schemaVersion rejection, platforms secret scan.
- `cargo test -p ccr-db -- --skip export_bindings` — migration v15 guard/idempotency, NULL-row compat, `set_provider_builtin_id_if_missing` only fills NULL.
- `cd ccr-ui && bun run test:smoke -- tests/configs/providers-catalog.smoke.test.ts` — schemaVersion rejection, `BuiltinProvider` mirror-field consistency against the same JSON, secret scan, builtin_id rename scenarios.

### 7. Wrong vs Correct

#### Wrong

```typescript
// name-join 断链：用户改名 provider 后查不到内置站元数据
const bp = builtinProviders.find((bp) => bp.name === provider.name);
```

#### Correct

```typescript
// builtin_id 优先，name 仅作为旧行回退
const bp = resolveBuiltinProvider(builtinProviders, provider);
```

## Scenario: Check-in Engine Hardening Contracts

### 1. Scope / Trigger

- Trigger: changing check-in/balance request construction, WAF/CF challenge detection, check-in response interpretation, result status semantics, or reward computation.
- Scope includes `crates/ccr-checkin/src/services/checkin_service.rs` and its `execution` module, `ccr-db` check-in records, GPUI jobs, and the Tauri job layer.

### 2. Signatures

- `apply_browser_headers(builder, base_url) -> RequestBuilder` supplies shared headers. Cookie-based user info, balance and check-in calls use only `build_balance_request(...)` (GET) and `build_checkin_request(...)` (POST). Scoped New API tokens use the separate cookie-free request path in `checkin_service/token.rs`.
- `is_cf_challenge(status: reqwest::StatusCode, body: &str) -> bool` / `is_waf_challenge(text: &str) -> bool` — runtime detection, evaluated on every response for every provider.
- `interpret_checkin_json(status, &serde_json::Value) -> CheckinOutcome` distinguishes `Success`, `AlreadyCheckedIn`, `Failed` and `Unconfirmed` for check-in JSON.
- `CheckinService::confirmed_user` requires a successful non-challenge response, explicit success and a positive `data.id`. Check both levels for inconsistent identifiers and denials. Match any configured API user.
- `evaluate_skip_reason(&CheckinAccount, &CheckinProvider) -> Option<(String, String)>` — skip gate before any HTTP is sent.
- `parse_user_info_probe(&Value) -> Result<UserInfoProbe>` reads explicit daily status fields and the balance sample. `CheckinService::checkin` is the shared submission path. `verify_pending` is always read-only toward the site.
- `CheckinExecutionResult.skip_reason: Option<String>`; `CheckinStatus::{Success, AlreadyCheckedIn, Failed, Skipped}` (serde snake_case, DB TEXT, no migration — `skip_reason` persists through the `error_code` column).

### 3. Contracts

- Both reqwest clients (AppState shared client and ccr-checkin self-built path) must keep the `http2` cargo feature so ALPN can negotiate h2; request headers include modern Chrome UA, `Accept`, `Accept-Language`, `Referer`/`Origin` (= provider base_url), `Sec-Fetch-Dest: empty`, `Sec-Fetch-Mode: cors`, `Sec-Fetch-Site: same-origin`; check-in POST adds `Content-Type: application/json` + `X-Requested-With: XMLHttpRequest`.
- CF detection = Newapi-checkin four signatures (403+"Just a moment" / 403+DOCTYPE+cloudflare / 503+cloudflare+challenge|checking your browser / non-JSON+DOCTYPE+challenge markers at **any** status code) plus legacy CF markers on non-success statuses. Catalog `requiresCfClearance`/WAF flags are UI hints only — never gate detection on them.
- A successful HTTP response needs one affirmative indicator such as `success=true`, `status=success`, `ret=1`, `code=0` or `code=200`. Check the outer object and its `data` for inconsistent user IDs, denial indicators and conflicting status fields. An empty object or error message cannot authorize a POST. A submitted request with an invalid or unknown result code, gateway timeout, conflicting identity or status evidence stays unconfirmed. A later read-only result may resolve the original attempt only if the conditional write succeeds. An HTTP client error alone does not prove rejection. A contradictory positive status and explicit refusal remain ambiguous. Consistent credential denials include HTTP or business codes 401 and 403, an unauthorized status, or an explicit authorization error such as `Unauthorized request` in `message`, `msg`, string `data` or `error`. Check all supported sources before accepting the displayed message. Preserve `cookie_expired` even when the envelope says `code=200`.
- Recognize complete affirmative duplicate check-in phrases on success, HTTP 400 or 409. A negative phrase containing `签到过`, a bare `already`, HTTP 401 and HTTP 403 never establish completion. Ignore rewards attached to duplicates.
- Classify provider failures from the HTTP status and original response before masking display text. Keep the real status code and numeric reward in results. Remove cookie assignments and recognizable credential echoes before keeping messages or rewards in records. A bare short preference such as the value of `consent=1` does not by itself identify a credential. Mask credential assignments in account and provider names before logging or returning a receipt.
- Skipped results (`skip_reason`: `account_disabled` / `provider_disabled` / `provider_unsupported`) must not send HTTP, must not update check-in timestamps, and are not counted as failures in job summaries (`CheckinJobSummary.skipped` is a separate counter; AlreadyCheckedIn is also never a failure).
- Count completed accounts once per business day. Use local calendar days unless a verified site rule specifies another reset. No live provider currently overrides the local day. Exclude disabled accounts, disabled providers, and unsupported sites from the eligible set. Keep earlier identities out of today's status when an ID is reused.
- Only a success receipt with explicit reward evidence contributes a reward. Never infer rewards from balance differences. Already-checked-in responses carry no second reward. A failed balance refresh leaves the completion unchanged.
- GPUI manual jobs (#369) freeze up to 1,000 reviewed targets. Recheck the entire scope before execution and each queued identity before use. Run up to three check-ins across distinct validated origins, one at a time per origin. `CheckinService::checkin_controlled` checks permission inside the submission transaction. Refusal stops the POST without saving an attempt. After provisional commit, let the request finish and retain ambiguous outcomes for verification. A stopped queue entry belongs in the task report only. Publish progress on change. Replace the last report only when the next job starts reporting. Mask legacy account and provider IDs in previews and receipts. See `ccr-desktop/src/runtime/checkin/operations/job_tests.rs` and `ccr-desktop/src/features/checkin/batch_controls.rs`.
- Refresh balances separately after successful or already-completed check-ins. Verification alone ends after the status GET. Reuse a balance only when its age is nonnegative and below 30 seconds. Reject denied responses and user IDs conflicting with the configured API user or the check-in probe, including cookie-only accounts. Preserve the original balance sample, refresh time and check-in result on failure.
- Hold the per-account OS execution lock across the request. Never hold the SQLite writer during network I/O. After acquiring `BEGIN IMMEDIATE`, recheck account and provider identity, enablement, the original key and the business day. Insert and read back the provisional record before committing. A zero-row write or a mutated placeholder aborts submission. A later row for the same account, including a skip, prevents resolution.
- `failed` with code `result_unknown`, `unknown` or `unconfirmed` means pending confirmation. Interrupted, timed-out or ambiguous submissions remain pending. A supported read-only status probe may confirm completion. Missing, negative or conflicting evidence leaves the attempt pending for manual verification. Only `temporary` on a confirmed pre-submission failure allows automatic retry. Validate the original key again before the automatic GET. The original identity digest must match the attempt ID before a restart can reconcile it. Unbound legacy attempts require manual confirmation, even if the current account reports completion. When the account has no API user, bind the preflight user ID to this attempt. Reject conflicting POST identities. Reconciliation requires the same ID even after restarting. A newly observed ID cannot establish the original identity.

### 4. Validation & Error Matrix

- CF challenge body (any of the four signatures) -> error message contains "Cloudflare" -> `error_code() == "cf_blocked"`.
- WAF HTML body -> `error_code() == "waf_blocked"` (recovery contract above still applies, unchanged).
- A recognized duplicate on an allowed status yields `AlreadyCheckedIn`. A token expiry message containing `already` remains a credential failure.
- Disabled account/provider or balance-only builtin (or explicitly empty `checkin_path`) -> `Skipped` record with `skip_reason`; default `checkin_path` (`/api/user/checkin`) must NOT be treated as unsupported.
- Unknown DB status text is unconfirmed. The four-state record projection carries `failed` with `result_unknown`, while the underlying ledger remains untouched.

### 5. Good/Base/Bad Cases

- Good: an unmarked provider returns a 200 HTML Cloudflare interstitial — runtime detection classifies it `cf_blocked` and the WAF/CF recovery flow can engage.
- Base: a `ret==1` style response with message "签到过了" is normalized to AlreadyCheckedIn and excluded from failure counts.
- Bad: re-introducing per-provider `requires_*` gating for detection, branching success on a single response style, or passing already-checked-in state via message-string prefixes.

### 6. Tests Required

- Interpretation matrix in `checkin_service.rs`: 5 success styles × already-checked-in variants (incl. HTTP 4xx shape) × CF four signatures (positive and negative) × non-JSON bodies.
- Fingerprint header assertions on built requests (UA/Sec-Fetch-\*/Content-Type/X-Requested-With) and the `http2_prior_knowledge` compile-time feature guard.
- `evaluate_skip_reason` matrix + end-to-end skip paths asserting a `skipped` record is persisted and no HTTP is sent.
- `checkin_service/execution_tests.rs` covers two clients, interrupted submission and restart, read-only reconciliation, preflight races, credential and challenge denials, late responses, local day changes and a synthetic site reset.
- Job-layer 4-state counting (`checkin_jobs.rs`) and `CheckinStatus::Skipped` DB roundtrip (`ccr-db`).
- Error-message wording changes must update the `error_code()` keyword classification tests in `core/error.rs` in the same change.

### 7. Wrong vs Correct

#### Wrong

```rust
// 仅静态标记站点才检测挑战页；已签到靠字符串前缀传递
if provider.requires_cf_clearance && is_cf_challenge(status, &text) { ... }
return Ok(format!("[ALREADY_CHECKED_IN]{}", message));
```

#### Correct

```rust
// 检测对所有响应运行时生效；状态用类型表达
if is_cf_challenge(status, &text) { /* -> cf_blocked */ }
CheckinOutcome::AlreadyCheckedIn { message } // 统一出口归一
```

## Testing

Use `TempDir` plus `database::initialize_for_test()` for service tests. Prefer deterministic timestamps for calendar/stat logic, following existing `checkin_service.rs` tests.

## Verification

For check-in changes, run:

- `just fmt-check`
- `cargo test -p ccr-checkin -- --skip export_bindings`
- `cargo test -p ccr-db -- --skip export_bindings` when shared database models or repositories change
- `just lint-strict`


## Desktop captured-root transfer and account operations

- Desktop uses captured `DbAccess` and crypto roots, including import/export and CDK helpers. Fixture mode must reject real network unless the test explicitly injects an isolated loopback client. Do not change global HOME/USERPROFILE to isolate tests.
- Native file previews bind the exact source bytes and path, captured database and crypto paths, key revision and either a missing destination or a single read-only snapshot of its providers/accounts. A missing destination previews against empty collections without creating storage. After explicit confirmation, publish a readable initial schema without replacing an existing file and recheck the writable pool’s path and rows.
- Require a source provider definition for every imported account. Preserve local provider IDs. A name or ID match requires the same normalized deployment, built-in protocol, request paths, authentication header and prefix even when skipping conflicts. Each imported site's WAF and Cloudflare (`cf-{id}`) cache keys must have a single owner across incoming and saved sites. Block orphaned associations and any change to an existing account's site or API user ID, even with no history or extension credentials.
- For identity, check-in, balance, WAF verification and CDK top-up, compare the complete URL produced by `CheckinProvider::endpoint_url` with the URL built from the normalized deployment and the same endpoint. Parse both as the HTTP client does. Reject any difference at preview and again under the write lock. Keep form normalization separate from validation of stored and imported addresses.
- Validate an existing key before creating a database or backup, including for a plaintext import into empty storage. Use the same bytes for format validation and the revision check. Verify cookies and sealed CDK credentials against the current key at preview, apply and recovery. Never invoke the legacy undecryptable-cookie fallback that replaces credentials with `{}`. Reject unknown import fields. Existing account `extra_config` and operational timestamps survive schema omissions.
- First-time native imports report no prior backup. For an existing database, only the latest import that committed changes can be undone via the captured recovery point. Check the original key, full file checksum, schema and post-import configuration before recovery. Verify a second private backup before restoring the configuration in one transaction. Keep shared data, balances and records in place. See `ccr-db::database::checkin_recovery` and `export_transfer/tests.rs`.
- Native configuration and today-statistics exports open the existing database read-only, without migrations or an initializing pool. Publish a new file atomically without replacing an existing destination. Count each eligible account once from the local day boundary through the read time. A success takes precedence over a failure. Include `pending_confirmation` and `skipped` only when their counts are nonzero, preserving the existing four-count export otherwise. Configuration JSON excludes local history and extension credentials and requires the original key. Pre-import recovery uses the shared `ccr-db::database::backup` verified SQLite snapshot owner (committed WAL included, restricted permissions). Report the generated backup basename and actual per-item counts, including partial failures. Never restore an entire database over another client's changes or claim the multi-step domain import is atomic.
- The GPUI provider catalog resolves a persisted builtin ID first. Legacy rows with a NULL ID use catalog name or normalized base URL. Protocol lookup and duplicate detection both parse the full URL before trimming trailing slashes, so default ports, host casing and dot segments resolve consistently. Browsing never backfills that identity. An explicit add reports duplicate identities and skipped inserts. Cache status reads non-expired provider IDs without loading cookie values or deleting expired rows.
- Account deletion and associated check-in/balance history deletion use one database transaction. On failure all rows remain. CDK patches merge only the supplied leaves into the extra configuration read under the write lock. Keep secret-only extra-config patches write-only and preserve omitted and unknown values.
- GPUI summarizes the latest saved snapshot per existing account across the whole local store. Group by trimmed currency and show each group’s coverage and observation time range. Keep measured zero distinct from missing or unusable values. List filters do not change these totals. The monthly projection keeps separate dates for check-in and balance sampling and exposes the source date when carrying a value within one currency.
- Account detail (#365) passes the overview clock into `overview::calendar::read` and rechecks the account and provider in the read transaction. Show all five ledger outcomes by local date, including history of currently disabled accounts. Only the first explicit, recognized reward on a successful attempt counts for each day. The final sample of a local day replaces any previous currency. Carry usable observations with their source date until the next measurement. An unusable observation interrupts carry. Staleness is relative to the captured clock.
- Connection and WAF diagnostics recheck the pinned identity through `request_target` before reading cached credentials or decrypting cookies. Bind CDK drafts and failed detail actions to the identity originally reviewed. Discard them on identity changes, even if the account ID and creation time are unchanged. A missing last check-in timestamp leaves the ledger authoritative.
- In the GPUI ledger, display built-in duplicate check-in messages relative to the attempt date. Use the same wording for accessible labels. Keep custom reasons and stored messages intact.
- Pin `AccountIdentity` as well as the provider revision for GPUI connection checks, WAF validation, CDK redemption and CDK credential updates. Check the account and provider before opening redemption credentials, under the write lock for CDK patches, and before displaying receipts. See `detail_actions_refuse_a_same_site_replacement_before_credentials_or_http`.
- The native overview (#366) reads the same local transaction and uses one captured clock. Summary and calendar count currently eligible accounts once per local day. The overview and account table use the same result for each eligible account. A success or already-checked-in result wins, followed by pending confirmation, then the latest failure or skip. The ledger keeps each attempt in its original order. Distinguish a temporary preflight failure from an ordinary failure in both the attention list and recent attempts. Label a past duplicate for its recorded day. Only the first explicit reward with a recognized unit on a successful attempt per eligible account and day contributes. Exclude inferred deltas and unparseable amounts. A failed history read leaves balances available and both progress and rewards unknown. Overview site/account filters scope reporting only. Unit filters restrict amounts, never job targets.
- The account list and overview share the last observation as of the captured clock, with row ID breaking timestamp ties. Parse RFC 3339 and SQLite UTC timestamps with the shared repository reader. Ignore rows predating the current account or provider and rows after that clock. A malformed timestamp makes only its account's balance unavailable. A malformed amount affects only the day on which that sample is last. Never fall back to an earlier amount for that day. Trim units and group recognized units only.
- The overview marks observations older than 24 hours stale and excludes them from current totals. The 30-day trend groups daily last observations by local day and unit without filling gaps. The calendar additionally covers the whole current month to date. Account-list totals retain dated snapshots. Bind selected IDs to account and provider creation times. After an identity changes, require explicit reselection or clearing before showing filtered data and repair actions. See `crates/ccr-checkin/tests/overview.rs` and `ccr-desktop/src/features/checkin/overview_tests.rs`.
- Aggregate balances by actual currency; do not fabricate conversion rates or sum different units. CDK history currently reuses check-in records and must not be labeled a separate recharge ledger. WAF manual cookie storage and request validation do not imply an embedded browser login implementation.
- Keep default test parallelism. Only repeat a known lock/SQLite-byte flake once; deterministic failures require an owning-source fix without weaker assertions.

- Retained import previews contain only source/root/version metadata and a non-secret summary. Do not retain `ExportData` in the app-owned job report: an import file may contain plaintext cookies. Apply rereads the same hash-bound bytes and parses credentials into temporary secret values only for validation and writing.

### Scoped New API tokens and manual challenges (#362)

The [desktop protocol matrix](../../../../ccr-desktop/README.md#用户令牌与人工验证362) pins New API v1.0.0-rc.52 and the official routes. Require explicit opt-in for canonical custom deployments. Never infer a grant from a prefix, a profile or a balance. Validate the returned site user before querying status. Use a cookie-free, redirect-free transport and preserve the account lock, pending record and daily submission gate. No browser state or challenge bypass is part of this protocol.

Apply the shared request headers. Check all supplied identities, status flags, business codes, denials and duplicate messages at the response root, under `data` and under `data.stats`. Cookie responses also require consistent identities and status flags at all three levels before a duplicate can clear a pending attempt. Reject conflicting evidence before submission or confirmation. Require all supplied check-in dates to match the captured business day. Award credit only when the POST contains an explicit date and amount in `data` and the other levels agree. Contradictory or unreliable POST evidence stays pending until independent read-only confirmation. Distinguish the explicit HTTP 403 `ACCESS_TOKEN_SCOPE_DENIED` envelope from expired credentials, verification challenges and ordinary business failures.

Keep raw quota and explicit rewards in the unit `quota · <validated origin>`. Only credit that unit when the stored token account still points to that origin. Apply the same account and site checks to threshold edits, persisted limits and incoming samples. Compare the unrounded sample with its own threshold. Keep provider-supplied currency parsing on the standard unit allowlist. Never pool quotas across deployments or infer an exchange rate.

The legacy Tauri account list, details and refresh receipt keep the snapshot unit. Its three dollar totals include only explicit USD balances. A missing dollar total is null and displays as a dash. A recorded zero still displays as zero. Keep site quota rewards in the history with their unit and exclude them from the unitless legacy calendar and trend rewards. Never infer rewards from balance increases. Filter unsafe actionable IDs and mask misplaced personal tokens in history, receipts and dashboard projections without changing stored records. Apply the ID filter before counting and paging history in one read transaction.

The existing encrypted column stores either legacy cookie ciphertext or a tagged AES-GCM envelope with distinct associated data. The encrypted payload binds the principal and deployment. Legacy cookie decryption must fail even when the prefix is stripped. Verify the key separately from current binding so an address change does not invalidate the entire store. Token replacements and local removal require a verified full backup under the write lock. Cookie-format export excludes token accounts and imports must not overwrite them.

Reject personal tokens in decoded cookie names and values, verification caches, redemption credentials, account metadata, profile edits and provider settings. Inspect every JSON string before collapsing duplicate keys. Ignore contaminated verification caches on read. Check configuration imports and exports before writing. Legacy overwrite must check token account conflicts and preserve the exact bound site before writing any provider. Redact misplaced tokens before and after decoding provider feedback, including persisted receipts, rewards, conflict labels and editable data. Omit unsafe identifiers from actionable lists and keep original records for authorization and storage checks.

The manual verification action opens only the reviewed HTTPS origin. The native UI captures one target for launch and explicit read-only recheck. Check it before dispatch and after the reply. Drop the subscription on cancellation or expiry of the ten-minute review window. The original deadline also applies to enrollment rechecks already in flight. A browser launch never counts as identity verification or check-in.

### Account writes and concurrent provider deletion

For GPUI cookie enrollment (#361), validate a nonempty cookie map and optional API user before both testing and saving. Only an explicit test may call the pinned provider's identity endpoint. Compare the enrollment target before dispatch and again after the response. Use a read-only connection and the provider transport without opening a device key, merging cached sessions or running cleanup. Reject business denials, login pages, missing or mismatched user IDs, and quota-only responses. Retain only a masked ID in the editor. Back, cancellation and provider changes discard the result. A skipped test stays unverified.

Confirm identity only on a successful HTTP response with an affirmative business result and a positive user ID in the data object. Check both the envelope and data for contradictory IDs, status and error fields. Treat HTTP 408, 429 and 5xx as temporary failures unless the response indicates an anti-bot challenge.

The writer captures the newly committed account identity against the locked provider. Offer a separate, confirmed single-account job only for that identity and an available check-in protocol. A failed check-in must leave the encrypted account intact and display the save and job outcomes separately. Preserve the error code so uncertain outcomes remain pending confirmation. A retained receipt describes the original attempt and cannot establish today's status. Show the verification prompt only while the account's current business day is pending. A successful same-day verification updates the original record in place and clears the prompt. Later jobs cannot replace the first receipt.

If admission is denied or the first job stops before submission, the enrollment receipt and task panel both report that the check-in did not run. Keep the saved account and create no attempt record.

Manual enrollment in either desktop client and each imported account insert or overwrite verify the target provider in the same SQLite write transaction as the account write. Skipped conflicts do not move the existing account. Import receipts count each committed account individually. An account insert must affect exactly one row, including when a trigger ignores it. A stale account update cannot reassign an account to a provider deleted after an import moved it. Legacy rows already present remain readable.

### Native legacy SQLite compatibility (#363)

- `ccr_db::database::checkin_compat` projects missing v2/v8/v15 columns only on short-lived read-only connections. Never register those views on a writer. Unknown future migrations and conflicting markers are not empty data. A failed history query must not disable unrelated account reads.
- Recheck the schema with `validate_writer` after `BEGIN IMMEDIATE` for account and provider management, CDK patches and manual WAF cache writes. If another client installed a future version after storage admission, return `Incompatible` before creating a key or modifying rows.
- Provider edits and manual WAF writes check the schema and read the provider in one snapshot so a renamed column cannot mask a version error. Abort a WAF save if expired-cookie cleanup fails. Batch deletion commits per account. On a compatibility failure, retain completed and failed items, mark the remaining selections as unattempted and display the error alongside the receipt even when reloading fails.
- First native write needing additive upgrades: `ccr_checkin::prepare_native_write` verifies existing ciphertext under `BEGIN IMMEDIATE`, takes a verified adjacent `checkin-pre-<UUID>.bak` snapshot including committed WAL via a second reader, and commits all missing columns and migration markers together. No unrelated schema or JSON migration, destructive v10 rewrite or implicit restore. Publish empty storage without replacement; do not expose the local pool globally until the full application migrations have completed.
- `AccountManager` takes the SQLite write lock before reading the current account or checking the provider. New credentials are encrypted with the same device key used to validate existing accounts. A missing, malformed, or correctly formatted but unrelated key must fail. Metadata-only changes on an already compatible schema remain usable without the key. See `ccr-desktop/src/runtime/checkin/operations/compat_tests.rs` and the backup failure test in `checkin_compat.rs`.
- Provider edits read and patch the current row under `BEGIN IMMEDIATE`. A GPUI rename omits unchanged status, API user and cookies, including in the advanced editor. Credential edits require a successful editor read. Before decryption, compare the selected list entry’s `EnrollmentTarget` with the current provider and reject unavailable or changed sites. `AccountManager::update_checked` compares the reviewed account credentials, provider ID, address, paths and authentication settings against the locked rows. A failed read leaves the credential controls disabled until the editor reopens.
- Native import takes `BEGIN IMMEDIATE` before the final check of the schema and reviewed rows. Hold the lock through a verified backup on a separate read connection and the subsequent writes. Recheck the source bytes after backup. A changed target requires a fresh preview before any import row is written. Per-row savepoints let the writer commit the successful prefix when a later item fails. After backup, report its basename and the original error even when source revalidation, key setup or commit fails. A failed transaction commit reports zero imported rows. Preserve local timestamps and extra configuration from the current account row.
- Native preview and apply keep target storage failures typed via `ExportError::Target`. A future database needs a matching client. Failure to create or verify a pre-import backup stops the import, even if a schema upgrade has already completed. Only report source format errors for the configuration being imported.

GPUI catalog enrollment checks the saved ID, legacy aliases and normalized address independently. Conflicting claims require review. Both built-in and custom additions use `ProviderManager::add_distinct` under an immediate write transaction. Compare the entire normalized base URL, preserving distinct deployment paths on the same host. Provider inserts must affect one row. Keep protocol resolution and legacy backfill separate from this read-only identity check.

The GPUI editor shows the validated origin and captures a fingerprint of the selected provider's address, identity and protocol fields. Validate actual concatenated endpoints for check-in, balance, user info, WAF validation and CDK top-up against that origin. Switching provider discards all credential fields and their undo history. Check the selection before opening a writer and again through `AccountManager::create_checked` inside the account insert transaction. The in-transaction predicate must not perform I/O. An unchanged ID or timestamp alone cannot establish that the destination is unchanged.

### GPUI provider management and request destinations

- The New API template uses the existing cookie protocol and path defaults. The balance template leaves the check-in path empty. A site with all three operation paths empty has an unknown protocol. Keep it visible, block enrollment and network operations, and never send probe writes. Header and prefix fields are configuration metadata only.
- `ProviderCapabilities::inspect` evaluates check-in, balance, identity, manual verification and CDK separately. Known broken check-ins stay blocked. Keep the last observed result per action in the current session, keyed by provider ID, revision, enabled flag and protocol fingerprint. Never infer identity from a quota-only response or verification from cookie presence. A deployment upgrade with no local configuration change has no version signal in this protocol.
- Read the reviewed provider again inside the update, deletion or verification cookie write transaction. Reject a stale selection, linked-provider deletion, and any linked change of deployment, endpoint paths or authentication settings. Clear both WAF and Cloudflare caches on an effective endpoint change or provider deletion. Repeat account linkage checks under the same lock as deletion. Before toggling a site, verify that its linked account count still matches the reviewed count, including zero.
- Use normalized HTTPS deployment URLs, allowing plain HTTP only for localhost and loopback. Use `provider_client_builder` for GPUI requests, including explicit CDK and diagnostics. Stop at redirects, even on HTTP 307. Embedded callers supplying their own HTTP client control that client's redirect policy. Redemption requires explicit confirmation and positive service evidence. Never start it as a side effect of check-in.
- A local key, cache, request construction, persistence or CDK configuration error leaves the last remote observation unchanged. No codes found and already-claimed rewards provide no evidence of redemption. A failed verification request supersedes an earlier success. Reject explicit business denials even when the response contains a balance, reward or compatible status code. Hide stale account diagnostics and redemption results when the provider revision or the selected account or site changes.
- Manual GPUI verification accepts only the selected site's complete catalog WAF challenge set or a single `cf_clearance` value for sites without that policy. Store Cloudflare separately under `cf-{provider_id}`. Read only complete site-specific challenge sets and safe single-value clearance cookies. Accept legacy clearance under the plain provider key, giving the dedicated key priority. An unexpired cache alone cannot prove access. Never merge account credentials from a shared verification cache. The same checked writer handles expiry cleanup and save. Verify the deployment under lock before clearing both cache keys.

### Existing encrypted accounts and missing keys

- Tauri cookie reads use `AccountManager::get_cookies_json`. Like `get_info`, service operations and plaintext export, decryption uses `CryptoManager::load_existing`. It cannot initialize a missing key. The legacy encrypted export can copy ciphertext without a key. With the original key, reject misplaced personal tokens in decrypted cookies before filling an editor or writing a configuration export. Legacy account imports must verify existing local credentials and check all readable incoming cookies before modifying providers. Preview, export and the legacy `providers_only` mode must not create a key. A confirmed full import into empty storage retains first-use initialization. Full database recovery preserves encrypted rows, including rows that need credential repair. Metadata-only updates preserve encrypted bytes without requiring a key. Cookie replacement requires the existing key.
- Before native AddAccount, configuration Export or Import can reach a legacy initializer, inspect accounts through the captured domain owner. Existing rows require a readable existing key; empty storage retains first-use initialization. Native import preview and commit also verify that the captured key decrypts every existing target account, including when the source cookies are plaintext. Recheck before opening the writer and again before backup, retaining source/root/database-version validation. Native check-in, balance, connection/WAF inspection and CDK recharge require the selected account's existing key before constructing a provider request.
- First initialization uses `write_guarded_versioned` with an absent-file expectation. Competing clients load the winning key. Malformed existing key files fail without replacement. Keep the legacy key format and the Tauri account and configuration formats.
- Native `CryptoKeyUnavailable` must ask the user to restore the original key, including in a batch result or CDK operation. Invalid cookie JSON after successful decryption uses the existing `cookie_expired` edit action. Tauri builds a masked response from the committed account even when the key is offline. Save receipts use `{}` for `extra_config` so CDK and OAuth secrets remain in storage. A first key directory or write failure reports a storage error. Metadata edits remain usable when no schema upgrade is pending. A CDK credential save verifies the selected provider and current device key in the account write transaction. Read legacy credential fields without changing storage. On explicit save, encrypt the three supported CDK fields together in `extra_config.ccr_cdk_encrypted_v1` and preserve unrelated configuration. Keep device paths out of key errors and plaintext credentials out of retained management results and diagnostics.
- These checks prevent initialization for an already missing key; they are not key rotation or a cross-process atomic guarantee against a key being removed after validation. Never silently delete, regenerate or replace an existing account's original key.
- Regression fixtures must prove missing/malformed keys leave ciphertext and key bytes unchanged, block requests/export/import backup, preserve metadata-only edits and import revision conflicts, and still permit first initialization in empty captured storage. Use owned temporary roots and controlled loopback only; retain the Windows 1 MiB/poisoned-lock editor guard.
