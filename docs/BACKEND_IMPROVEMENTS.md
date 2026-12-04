# Backend architecture improvements

Recorded on 2026-12-04 from the backend review performed on 2026-12-03.
This document records proposed work, not completed implementation or validation.

The existing architecture provides useful foundations: Rust owns PTYs, IPC is
bounded, process containment is explicit, and native mechanisms are injected
through `SystemServices`. Preserve those contracts throughout the changes below.

## 1. Make lifecycle failures consistent — high priority

**Implemented on 2026-12-04:** explicit Stop, tab close/removal and session archive
now check confirmation and commit `resume_on_start = false` before runtime
cleanup. The existing opening and restart fields represent the intermediate
state; no schema migration is required. If this commit fails, live resources are
untouched. If cleanup or final persistence fails, definitions remain available
for explicit retry, with automatic restart disabled. Startup retains that state
rather than automatically finishing an interrupted close. Normal application
shutdown still preserves eligible running commands for restart.

Real Linux PTY tests cover rejected confirmation, rejected intent writes, rejected
final writes, retry after reopening metadata, and interruption at the plugin
cleanup boundary. These checks do not certify native desktop interactions or
macOS/Windows cleanup behavior. The remaining items below are still proposals.

**Finding:** `close_terminal_session` in
[`core/pty/lifecycle.rs`](../src-tauri/src/core/pty/lifecycle.rs) stops and removes
the process before persisting `resume_on_start = false`. If SQLite rejects the
write, `SessionRegistry::persist` restores previous metadata without restoring
the stopped process. Tab close and deletion similarly perform runtime cleanup
before saving metadata.

**Impact:** a failed close can leave a stopped process with metadata that still
marks the tab as open and eligible for restart. This follows from code inspection;
the review did not reproduce it with a live PTY.

**Proposed approach:** define explicit lifecycle transitions. Persist the intended
transition before irreversible effects, then finalize it after cleanup. Specify
how incomplete transitions are reconciled on startup and how cleanup failures are
reported. SQLite rollback must not imply that process effects were rolled back.
Choose the smallest representation that preserves these guarantees.

**Acceptance criteria:**

- Exercise a live terminal close with an injected metadata-write failure.
- Cover failures before cleanup, during cleanup, and during final persistence.
- Verify restart behavior after interruption at each transition boundary.
- Preserve explicit confirmation, immediate contained-process cleanup, and the
  existing distinction between explicit stop and application shutdown.

## 2. Move blocking work outside the registry lock — high priority

**Cleanup paths implemented on 2026-12-04:** the shared service in
[`session/cleanup.rs`](../src-tauri/src/session/cleanup.rs) reserves affected
tabs/sessions, releases the registry mutex while waiting for plugin jobs, PTY
workers and the session archive hook, then revalidates ownership and finalizes
under the mutex. GUI and CLI closure/shutdown, SDK attach/detach, explicit Cancel,
and session namespace replacement use this coordination. Conflicting operations
return `busy`; unrelated tabs remain usable. Timeout/error releases reservations
and preserves the durable stop-intent policy from item 1. Archive IDs are assigned
at finalization so concurrent archives cannot reuse an ID.

The control endpoint now admits at most eight concurrent workers, retains their
ownership through shutdown, and returns `busy` at capacity. This prevents a slow
CLI close from serializing all other CLI connections. HTTP completion also checks
job identity before removing a registered token.

Deterministic tests cover reservations, timeout/retry, stale detach, both job
types, shutdown ownership and bounded control workers. Real Linux PTY tests
cover a blocked archive hook, concurrent archival and restart eligibility. Native
Xvfb GUI/CLI lifecycle and a separate simultaneous-CLI scenario passed.

**Remaining lock-held work:** SQLite commits, terminal launch preparation/spawn,
SDK filesystem operations and archive expiry/purge maintenance still use the
registry mutex. Item 3 addresses the full-snapshot persistence cost; further
extraction should use the ownership protocol established here. This change does
not establish an end-to-end UI latency guarantee or complete all lock extraction.

**Finding:** `AppRegistry` in [`main.rs`](../src-tauri/src/main.rs) wraps one
`Mutex<SessionRegistry>`. At review time, registry operations included persistence,
terminal lifecycle work, and `cancel_plugin_jobs`, which could wait for up to two
seconds while holding the mutex.

**Impact:** unrelated commands share this wait, including settings reads,
notifications, CLI requests, and operations on other sessions. The review did not
measure native latency or establish that this causes reported UI slowness.

**Proposed approach:** reserve the operation under the lock, perform blocking
work outside it, then revalidate resource identity before committing the result.
Keep attachment replacement, tab closure, and shutdown races explicit. Define
ownership and lock ordering before introducing additional locks.

**Acceptance criteria:**

- Unrelated reads and updates remain responsive during slow cleanup.
- Close, detach, reattach, and shutdown cannot apply stale completions.
- Cancellation still waits for actual resource cleanup before application exit.
- Measure lock wait and hold times with bounded diagnostics gated by
  `ONGLEET_DEBUG=1` if instrumentation is needed.

## 3. Persist local changes with targeted transactions — medium priority

**Finding:** `MetadataStore::save` in [`storage.rs`](../src-tauri/src/storage.rs)
deletes and reinserts projects, sessions, tab definitions, openings, and archives
for each saved snapshot. Even selecting a tab invokes persistence.

**Impact:** the cost of a local change grows with total metadata volume, while
the registry lock remains occupied. The full replacement is transactional;
the concern is unnecessary work rather than a demonstrated loss of atomicity.

**Proposed approach:** introduce targeted operations for selection, rename,
configuration, opening state, and namespace replacement. Keep multi-entity
changes transactional and preserve revision checks, stable IDs, ordering,
writer exclusion, and database compatibility.

**Acceptance criteria:**

- A local change updates only the necessary rows.
- Failure injection verifies atomicity for multi-entity changes.
- Benchmark representative small and large workspaces before and after the change.
- Preserve durability requirements; avoid weakening SQLite settings as a shortcut.

## 4. Separate durable state from runtime ownership — medium priority

**Finding:** [`SessionRegistry`](../src-tauri/src/session.rs) owns metadata,
storage, terminals, Codex activity, notifications, SDK attachments, file watches,
interaction state, and HTTP/process jobs. Splitting its methods across files does
not separate their ownership or dependencies.

**Proposed approach:** extract responsibilities incrementally:

- A durable workspace model for projects, sessions, and tab definitions.
- Runtime ownership for terminals, attachments, watches, and jobs.
- Application services coordinating validation, persistence, and runtime effects.

Begin with a concrete lifecycle operation from items 1 and 2. Keep GUI and CLI
operations shared. Avoid introducing a daemon, product agent orchestration, or
an abstraction without a demonstrated responsibility.

**Acceptance criteria:** durable state can be exercised independently of live
resources; runtime ownership and cleanup are explicit; coordination has a defined
failure policy. Moving methods alone does not complete this work.

## 5. Use typed application errors — medium priority

**Finding:** `SdkError::from` in
[`core/commands.rs`](../src-tauri/src/core/commands.rs) derives machine-readable
codes from message prefixes and substrings such as `limit` and `capability`.
CLI dispatch also reuses this conversion.

**Impact:** editing a human-readable message can change the SDK or CLI error
classification.

**Proposed approach:** introduce a small application error enum with explicit
variants such as `NotFound`, `Busy`, `RevisionConflict`, and `Timeout`. Convert
those variants to SDK and CLI responses at their transport boundaries, retaining
context and underlying causes in the explanatory message.

**Acceptance criteria:** message changes do not change error codes; equivalent
GUI/SDK and CLI operations receive consistent classifications; existing public
codes remain compatible.

## Suggested implementation order

1. Reproduce and specify lifecycle behavior under persistence failure.
2. Fix lifecycle transitions and remove blocking waits from the registry lock.
3. Measure and replace frequent full-snapshot writes with targeted transactions.
4. Extract ownership boundaries as those operations become explicit.
5. Introduce typed errors incrementally, preserving protocol compatibility.

## Review evidence and limits

The review inspected the Rust registry, persistence, terminal lifecycle, SDK and
CLI adapters, and native service contracts. The following checks passed:

- `mise exec -- npm run check:system-boundaries`
- `mise exec -- cargo test --manifest-path src-tauri/Cargo.toml --offline --bin ongleet-gui sqlite_failed_writes_preserve_previous_state_and_exclusive_lock_prevents_second_writer`
- `mise exec -- cargo test --manifest-path src-tauri/Cargo.toml --offline --bin ongleet-gui archive_transaction_failure_rolls_back_active_metadata_and_cleanup_is_retryable`

These tests establish existing metadata rollback behavior, not consistency after
stopping a live terminal. No native performance measurements, WebKitGTK acceptance,
or complete cross-platform validation were performed for this review.
