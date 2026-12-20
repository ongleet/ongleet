# Engineering guide

Read the sections relevant to your change. See [stack](STACK.md), [validation](VALIDATION.md) and [full contracts](reference/ENGINEERING.md) for detail.

## Desktop and local server

`src/backend.ts` defines the frontend request, event and stream interface.
`client.rs` forwards commands and delivers channel output by request ID.
Window operations, clipboard, dialogs, link opening and UI diagnostics stay local.
`server.rs` owns the registry and runs `operations.rs` without Tauri handles.
`instance.rs` serves the unchanged public CLI protocol. The existing metadata
writer lock must be held before binding either endpoint.

`wire.rs` frames JSON with a big-endian u32 length capped at 32 MiB. Both
peers check OS identity before the version handshake. Each connection has
monotonically increasing request IDs, up to 64 concurrent calls and a dedicated
reader. The desktop admits 44 ordinary calls, four PTY input calls and eight control calls, leaving
eight slots for synchronous assets and reload. Bursts wait asynchronously before
taking a worker. Admission is bounded at 1024 ordinary, 128 input and 256 control requests
including active calls. Reload invalidates queued calls from the previous page.
Replies may arrive out of order. Output callbacks retain their original
peer. Disconnect invalidates attachments, cancels plugin jobs and wakes PTY
readers. Pending operations drain before a new client can attach.

While detached, PTYs keep recording bytes and sizes without waiting for ACKs.
Reattachment restores normal backpressure and replays through Ghostty with
input replies suppressed. Adjacent journal writes share a record up to
16 KiB, preserving every resize boundary and the 4 MiB budget. Ghostty parses
and acknowledges these records without painting. The ready event schedules
a full redraw for the visible viewport. Hidden views redraw on return.
Detached CLI screen operations require the native VT worker.
In managed mode, only unexpected connection loss starts the 120-second grace period. A WebView
reload resets attachments on the existing connection. Confirmed Quit performs
cleanup immediately. A managed server awaiting its first client exits after 20 seconds.

The [standalone server](SERVER.md) has no client expiry timer. Its desktop
Quit action disconnects the client. CLI Quit and termination signals stop
the host. Keep Tauri commands in the desktop feature. Verify the separate
build with `--no-default-features --features server` because Cargo features
are additive. The desktop endpoint accepts explicit attachment only in
standalone mode. SSH forwarding preserves OS peer checks at each local hop.

## Workspace and runtime ownership

`session::SessionRegistry` is the shared facade. It owns three distinct parts:
`workspace::WorkspaceState` holds projects, session/tab definitions, archives,
selection and durable sequence counters; `WorkspacePersistence` owns SQLite and
its last committed rollback baseline; `runtime::RuntimeState` owns terminals,
SDK attachments, watches, interactions, jobs, notifications and cleanup claims.

Persistence accepts only durable state. Full-save failure restores that state;
it cannot replace live resources or roll back process effects. Targeted commits
update durable memory and the rollback baseline only after SQLite succeeds.
Snapshots project runtime presentation onto a durable clone; never feed that
projection back into persistence. Wire models remain shared for compatibility.

`application/lifecycle.rs` coordinates confirmation, stop-intent persistence,
resource reservations, off-lock worker/native cleanup and final metadata commit.
Runtime owns identity-bound claims, job admission limits, cancellation, stale
completion protection, terminal removal and final shutdown. The application
service releases claims on error/timeout; durable stop intent remains committed
after cleanup/finalization failure, allowing explicit retry. Keep the existing
single registry mutex; this split does not make SQLite or launch work lock-free.

## Native service boundary

Each GUI, server, CLI and helper entry point constructs `system::SystemServices` once.
The registry receives it through `SessionRegistry::open_with`; storage and
standalone operations receive the service they use. Tauri commands obtain the
same services from application state. Production features must never call the
factory. Test-only fixture constructors may compose real Linux services.

`src-tauri/src/system/mod.rs` defines the object-safe contracts: `SystemPaths`,
`TerminalService`, `ProcessService`, `ControlTransport`, `SystemFiles`,
`SecretStore` and `DesktopService`. Async methods return `SystemFuture`; errors
remain strings. Connections, listeners, locks and file watches are opaque owned
resources. Control endpoint representation is private to the backend. Desktop
contracts accept Tauri window/application handles, never GTK or WebKit objects.

The private `system/linux/` backend owns descriptors, PTYs, process groups,
cgroups, pidfds, watchdog registration, Unix sockets and peer credentials,
private permissions, inotify, Secret Service and GTK/WebKit integration. Native
resources remain lazy: composing services starts neither a watchdog nor a
credential connection. Linux dependencies are target-conditional; other targets
fail compilation explicitly unless they are macOS Apple Silicon or Windows x64.
The private `system/macos/` backend supplies Darwin mechanisms; see [macOS preparation](MACOS.md).
The private `system/windows/` backend owns ConPTY, Jobs, named pipes, ACLs, DPAPI
and WebView2-facing desktop integration; see [Windows](WINDOWS.md).
Linux retains its required confinement, with no fallback.

Features retain launch decisions, process deadlines/output bounds, Codex arguments
and restart policy, secret identities/migration policy, editor conflict checks,
window persistence, confirmations, delayed closure and diagnostic formatting.
Shell argument construction and Codex hook commands belong to `SystemPaths`;
feature code passes scripts or literal arguments without choosing native quoting.
`SystemFiles::atomic_replace` commits a flushed temporary file on the same volume;
`sync_directory` owns platform-specific directory durability. Existing-file updates
for YAML, Codex mappings, history, editor saves, geometry and log rotation use
these contracts. Migration renames to absent destinations remain ordinary moves.
Native diagnostics cross the boundary as typed events and counters. Terminal workers retain
bounded queues, ACK/replay/history and separate paste/Enter delivery. The backend
returns independent reader/writer cancellations, shared resize/stop control and
a consumed wait handle. The terminal service advertises strict or best-effort cleanup
and an independent optional post-exit drain timeout. Darwin uses a two-second
cancellation deadline and reports truncation; Linux keeps its existing drainage. Natural exit drains final output; explicit closure wakes
both I/O workers and waits for cleanup.

`npm run check:system-boundaries` rejects native APIs and Linux system paths in
production code outside the three private backends, backend selection outside `system/mod.rs`
and feature calls to the factory. The frontend build runs this check. Test-only
Rust items and fixture modules are excluded; native integration tests keep real
PTYs, sockets, files and cgroups.

## Terminal contracts

Share the compiled Ghostty module only. Each emulator owns a separate WASM
instance so recycled viewport allocations cannot cross terminal boundaries.

Rust owns PTYs. Keep controllers across renders and navigation. Preserve raw
bytes, bounded queues and ACK backpressure until frontend consumption. Hidden
terminals must consume output without animation frames. Idle terminals must not
run recurring render frames or frontend status polls. Sustained output paints at most
30 times per second. Selection, hover, scroll and visibility changes bypass the
delay. Each short input allows one small response (up to 512 bytes within
250 ms) to use the next frame, retaining dirty-row rendering. Keep up to
eight timestamps and clear them on bulk output or visibility changes.
Parsing and ACK backpressure remain synchronous.

Forwarded clients request a sliding window of eight PTY records. Each record
still requires its own ACK after parsing. Only contiguous ACKs release capacity.
Reattachment resets outstanding receipts and preserves monotonic sequence IDs.
Local clients keep one output record in flight. On attach the optional
`inputGeneration` field enables up to eight concurrent keyboard requests.
Older clients and servers retain one outstanding write. The frontend
limits pending and queued bytes together to 64 KiB, with up to 8 KiB per
request. Text, Backspace (BS or DEL), Delete (CSI 3 ~), unmodified arrows,
Home and End share this window.
Enter, paste delimiters and other escape sequences wait for earlier edits.

Each numbered request waits outside the registry lock for its turn in
`terminal_session/input.rs`. Only the next sequence may enter the PTY writer.
Its completion acknowledges all writes through that sequence. Duplicates,
old generations and sequences outside the window are rejected. A write
failure or five seconds waiting for a predecessor invalidates the input
stream. Reattach to start a new generation. Input is never retransmitted.
CLI and agent writes retain their existing paths.

The optional predictive echo canvas observes matching keyboard and data
events. Only parsed Ghostty cells and cursor position confirm edits. A redraw can
confirm a prefix of queued insertions and deletions together.
Three consecutive matches with a median above 30 ms enable previews for
appends and simple single-cell deletions. The overlay shifts existing
pixels for a visible suffix and skips wide or combined cells. At most
128 unconfirmed single-cell edits are tracked
for one second from the oldest pending key. Divergence, mode or cursor
changes, scrolling, focus loss and replay clear the overlay. The terminal
plugin saves only the mode in its tab namespace. The preview never enters
the parser, selection, history, CLI or tab storage.

On supported Unix PTYs, opted-in clients receive live canonical no-echo
changes. Prompt heuristics add a second guard. Raw applications can hide
input without any unambiguous signal. Full-screen and mouse-tracking modes
are excluded except for the recognized input line in a configured Codex tab.

Pinned Ghostty adapters replace private `startRenderLoop` and detach
`SelectionManager.boundClickHandler` to preserve selections after outside clicks.
On upgrades, revalidate writes, cursor notifications, hover, selection, scrolling,
visibility and listener cleanup. Resize only visible, nonzero containers.
Dispose resources on explicit closure.
The mouse adapter blocks Ghostty's alternate-screen wheel-to-arrow fallback;
normal scrollback and application-requested mouse reports remain available.
Local history uses a finite 120 ms time-based animation that accumulates wheel
bursts and reverses from the displayed position. Hidden terminals and external
viewport changes stop it. Ghostty still renders history at whole-line boundaries.

`src/terminal-osc.ts` supplies the pinned engine's missing OSC 10/11 default-color
query replies from the current terminal theme, preserving BEL/ST terminators.
Replies use the bounded input queue and its replay/disposal guards. The adapter
consumes unsupported VTE shell (OSC 666) and program-status (OSC 7501)
notifications before Ghostty, leaving other bytes and warnings intact. Pending
OSC capture is capped at 8 KiB; oversized sequences pass through unchanged.
This is a narrow compatibility boundary, not a second terminal emulator.

`terminal_session/program_status.rs` observes live PTY output in Rust before
transport without modifying screen bytes. It handles OSC 7501 and its fixed
BEL/ST capability replies, OSC 133 prompt expiry and RIS clearing. Reports are
bounded to 4 KiB and 64 records per terminal, with bounded base64 single-line
UTF-8 metadata and hierarchical clear/app inheritance. Working/blocked (and idle)
records expire at PTY EOF or a shell prompt; done/error records survive until
replaced, cleared or the runtime closes. Closing/restarting the PTY drops its
store. No periodic polling or status persistence is introduced.

Status changes use non-journaled control events; frontend refresh IPC is coalesced
and validates attachment/runtime identity. Output replay cannot apply reports,
resend capability replies or increment notifications. Capability replies use the
bounded writer and may be dropped under input saturation rather than block the
reader. A read containing multiple queries receives at most one reply.

Runtime snapshots expose `programStatus` records to the GUI, CLI and SDK. Wrapper
hooks normalize to this model and take precedence over OSC; their launch and
conversation checks, readiness and response counts stay unchanged. Generic OSC
status never populates `codexActivity` or drives the agent message FIFO. The Tools
sidebar aggregate counts one representative state per reporting tab. Unread counts
are native runtime state, deduplicate identical/progress-only reports and clear
through the existing notification-focus path.

`terminal_session/watch.rs` gives each terminal runtime an observer for bounded
CLI waits. The reader thread reports the OSC representative state with the
parser's transition count, so changes superseded within one read still start a new
state episode; wrapper tabs use hook activity only, and a newly counted completed
response does the same. The reaper records exit; closure and application exit
release waiters. Output generations advance on frontend ACK, after synchronous
Ghostty parsing, so screen reads include the signalled bytes. Tokens
(`runtime.status.output`) bind waits to one runtime. `control/wait.rs` runs one
condition-variable wait per slice (at most 20 s, four concurrent) and rate-limits
`--output` screen reads to four per second through the `state` interaction,
outside the registry lock. There is no polling thread or second emulator.
`tab keys` encodes names in the terminal frontend (`keys.ts`) from Ghostty's DEC
cursor key mode and writes them through the shared input FIFO.

Restored plugin content attaches lazily on first visibility or configuration
opening, then remains mounted while hidden. Terminal and PR entrypoints opt into
immediate background attachment to preserve PTY consumption and status polling.
Terminal `loadOnDemand` configuration overrides eager attachment until first
visibility or a validated state/action interaction. Wake requests use bounded
broker reservations before emitting `tab-wake`, bind the registered attachment,
and revalidate caller/target identities before dispatch. Startup shares the
five-second request deadline. Terminal handlers register after startup/replay;
input actions serialize and check cancellation before dispatch. Once attached,
hidden terminals keep consuming output. Snapshot-only `runtimePresent` forces
reattachment of live PTYs on WebView reload, without persisting runtime state.
Closed/stopped definitions keep their existing start eligibility.

On Linux, wait on PTY readiness and an eventfd cancellation signal without polling.
Windows uses overlapped pipes and cancellation events; Darwin uses kqueue.
Use a blocking reaper for child exit. Separate input and reader cancellation: natural
exit drains final output; explicit closure wakes both workers. ACK waits use
condition-variable notifications without periodic timeouts.

Write through a plain duplicated PTY descriptor. The portable-pty writer
destructor injects newline/EOF bytes during cleanup.

Terminal history snapshots run only after output or resize, with a five-second interval during continuous activity. Clean flushes skip scanning, and unchanged text skips persistence. Explicit lifecycle flushes bypass the interval; output arriving during an in-flight save stays dirty. Keep the existing 2,000-line/60,000-code-unit bounds and replay guards.

Use literal executable/argument arrays; shell syntax requires explicit shell mode. Re-exec `/proc/<app-pid>/exe`, never a replaced pathname. Join delegated cgroup v2 before user exec; require pidfds and `cgroup.kill`. Confirmed close immediately kills the leaf and waits; keep the death watchdog outside it. Deliberate cgroup migration/external services are outside containment.

One watchdog process is started lazily per application instance. The terminal
bootstrap passes its own pidfd over a private socket and waits for watchdog
registration before joining its cgroup and executing user code. The watchdog
blocks on the application and terminal pidfds; it owns no PTY descriptors.
Application death kills all registered groups. If the watchdog dies first, the
application kills its tracked groups and rejects further launches until restart.

Apply RIS only to new emulators after initial fit/redraw, before output attachment. Reload reattaches rather than relaunching. Suppress input/query replies/resizing during replay; report journal overflow. Ghostty frontend state is authoritative for snapshots: no second emulator or ANSI stripping.

Use native clipboard and Ghostty paste APIs. Validate selection mutations only on a private display; clipboard formats alone do not prove safe restoration on Wayland. A running Vite server can hot-reload a live development instance when source files change, even when test metadata/display are isolated. Await the in-app destructive confirmation; synchronous `window.confirm` is unsafe under Tauri.

## Metadata and actions

- Projects contain sessions and plugin tabs. Root changes affect future sessions; session directory changes affect future launches. Never mutate session directories during metadata operations.
- Validate YAML before creating metadata. A new session launches the first configured terminal action, never a stopped placeholder.
- Manual UI tab creation selects the new tab in the active split group. CLI/SDK new and reopened tabs retain the active tab and both visible split selections; the first tab in an empty session becomes active. CLI session creation preserves the selected session and project folding. New tabs in inactive sessions receive an unread notification, acknowledged when viewed. Brief sidebar/tab highlights respect reduced motion and skip the initial restored snapshot.
- Keep definitions separate from openings. CLI closure retains definitions; GUI removal archives them. Persist plugin ID/version/payload and selection. Runtime supplies process status.
- Explicit terminal Stop, tab close/removal and session archive validate all
  required confirmations, then persist `resume_on_start = false` for affected
  tabs before cancelling work, running the archive hook or stopping processes.
  A failed intent write leaves runtime resources untouched. Cleanup or final
  metadata-write failure retains definitions for explicit retry and keeps restart
  eligibility disabled. An interrupted close does not automatically finish on
  startup. Archive payloads capture restart flags before the stop-intent commit.
  Application shutdown keeps its separate policy of preserving the running set.
- Shared cleanup uses `application/lifecycle.rs`: reserve affected tabs/session under
  the registry mutex, cancel jobs and wait outside it, run captured archive hooks
  and PTY close tasks outside it, then revalidate ownership and finalize under
  the mutex. Mutating reserved targets returns `busy`; unrelated tabs can still
  read/update state. Reserve even an empty session. Shutdown rejects competing
  cleanup, reserves runtime ownership globally and prevents new runtime owners
  after successful cleanup. Errors/timeouts release reservations for explicit
  retry. Never wait for unfinished plugin jobs from a registry method.
- Capture archive payloads before stop intent, but allocate archive IDs at
  finalization. HTTP/process completions remove registrations only when the
  current job identity matches. SDK attachment replacement/detachment revalidates
  ownership after cancellation. Control socket work is capped at eight concurrent
  workers; excess requests return `busy` and shutdown joins all admitted workers.
- Use Diesel models and queries in `storage/models.rs` and `storage/schema.rs` for metadata reads/writes. Keep raw SQL confined to historical migrations and SQLite pragmas.
- Selection and rename/detail updates use `storage/updates.rs` to change one
  owner row in an immediate transaction. Tab selection commits its split layout
  and active tab together. Apply the same committed fields to live metadata and
  `last_saved` only after successful commit; a later full-save rollback must not
  undo these updates. No-op selections/renames skip writes. These paths preserve
  unrelated namespaces, openings, archives and sequence counters.
- Plugin configuration and tab/session namespace replacements also update one
  owner row. Session namespace data and the derived legacy PR association commit
  together. Revision/version/size checks happen before the write and are repeated
  after cancellation where needed. Equal namespace values still advance revisions;
  unchanged valid configurations skip writes. Commit helpers patch live metadata
  and `last_saved` without constructing a whole-workspace snapshot for namespace
  replies. SDK authorization and cancellation discovery borrow the owning session.
  Global defaults remain in YAML; structural operations retain full-snapshot
  persistence.
- Reopening/ordinary closing writes the opening, session selection/layout and
  close-time tab tag removal in one targeted transaction, preserving definitions
  and unrelated namespaces. Restart flags commit as one batch of changed rows.
  If none change, a no-op `app_state` update still verifies a writable transaction
  before cleanup, including an empty opening set. Start/Stop, natural exit and
  Quit must not fall back to a full save. Retain the distinct explicit-stop and
  Quit restart policies, Codex retry rules and failed-start PTY cleanup. Archive
  finalization still uses the structural snapshot path.
- Use transactional migrations in standard user-data SQLite; never reset a failed database. Store explicit overrides only, never inherited environment or credentials.
- Merge inherited environment, project root `env`, then action overrides. Existing processes/configurations stay independent. Action definitions use the `actions` YAML schema; inherited plugin defaults use `plugin-settings.yaml`. Configuration lives outside project roots.
- External commands launch explicitly, independently of tabs/PTYs. Reap bounded children, discard output and report failures. Preserve literal placeholders; shell context uses quoted reserved environment variables.
- Files folder updates preserve `editorFile`; Back clears only that field. Restore disk contents without silently discarding live edits. Drafts persist in WebView localStorage with their original revision, scoped by tab/path; missing files recover drafts without recreation. Explicit discard clears drafts; close/Quit retain them. Conflicting saves offer cancel, revision-checked force save, or a bounded worker-based three-way merge into the editor, rebasing onto current disk contents without writing.
- Window close and Quit share confirmation, plugin flush and immediate cleanup/exit; repeated launch/`--show` activates an existing instance. `--show` never starts an unavailable app. Bundled terminal launches detach after startup; `--foreground` retains diagnostic output. Restart the last recorded running set and eligible failed launches/nonzero `ong-codex` exits. Explicitly stopped/closed tabs and other exited commands never auto-start.
- UI/CLI share Rust operations. Keep sockets current-user-only, stable IDs, structured errors and meaningful exit codes. Never silently start the app.

## Diff rendering

Small Diff patches remain expanded regardless of file count. Patches above
500 lines or 64 KiB show a size-limit explanation and a Load diff button instead
of mounting the patch renderer immediately; manual review choices are retained.
Viewed marks are tied to the exact patch text in memory. When that text changes,
the mark clears and the file reopens regardless of size, staying open on refresh
until the reader changes its expansion state. Unchanged patches retain their marks.
Expanded file contents use `content-visibility: auto` with a remembered intrinsic
block size, allowing the browser to skip offscreen layout and paint while keeping
DOM selections and discussions mounted. Headers remain outside size containment
for sidebar navigation and sticky positioning. Unsupported engines render normally.
React mounting and patch parsing still run on the UI thread. Syntax highlighting
runs through one lazy shared module worker (`syntax-client.ts`, `syntax-worker.ts`),
with one request in flight, queued requests shared by patch/path, and a ten-second
request deadline. Plain patches render before tokens arrive. Unmounts and patch
changes cancel their subscriptions; the last cancellation terminates active work.
Results are applied only to matching path/patch/hunks. Errors retain plain text.
The worker stops after ten idle seconds. A sixteen-entry LRU caches only patch keys
up to 32K UTF-16 code units (64 KiB); theme changes reuse tokens and update CSS.
Vite's ES worker format preserves lazy language-parser imports.

Discussion snapshots remain immutable after publication. `CommentStore.reconcile`
retains unchanged thread references and skips no-op persistence. `DiscussionIndex`
indexes each new snapshot once by path, separating file, line and orphan threads;
unchanged buckets retain their identities as scoped render revisions. Patch widgets
and handlers remain stable across unrelated updates without serializing comments
inside React renders. `LineDiscussionIndex` looks up widgets by side/line and merges
both sides in source order on context rows. Thread IDs key widgets so removing one
thread does not discard another thread's reply draft on the same line.

## Agent message queues

`src/components/agent-queue.ts` owns the bounded per-session/recipient FIFO and
work/idle gate. The shared service binds queue observers and writes to host-owned
SDK attachments declaring `tabs`; composer unmounting does not own pending work.
It forwards captured user messages only, with no agent creation or task planning.

Persist a `sending` marker before the bounded `send-text` interaction. Interrupted
writes restore as uncertain; no automatic retries or restart resumption. Each
successful write requires a subsequent observed work/idle cycle before another
automatic write. Recheck idle after capability discovery and immediately before
invoking the target. Unknown/stopped/unavailable activity pauses delivery. Pending
text is a capture, not a live source reference. A same-session sender can take over
observation after source closure; an in-flight write is never replayed on handoff.
Quit pauses queues and settles current writes before plugin history flush; ordinary
archive/close flushes do not pause unrelated queues. UI subscriptions are scoped to
the recipient; selector updates depend on pending recipient membership and names.

Run `npm run check:selection-send` for payload, activity and FIFO behavior.
These checks do not establish native WebKitGTK interactions or live-agent timing.

## UI localization

Use `t` from `src/i18n.ts` for UI copy. English source messages are catalog keys;
French translations live in `src/locales/fr.ts`. Use named placeholders for dynamic
values and keep user content and protocol identifiers outside translation calls.
English is the default and fallback. The global configuration Appearance tab stores themes and language in
`actions.yaml`; localStorage provides a legacy fallback and startup cache.
Project configurations never inherit global appearance settings. `useLocale` subscribes React surfaces;
CodeMirror uses locale subscriptions to reconfigure existing editors without
recreating documents or undo history. Run `mise exec -- npm run check:i18n` for
preference, fallback, interpolation and static catalog checks.

## Shared form controls

Use `src/components/Controls.tsx` for app and plugin buttons, inputs, selects, textareas, dialogs,
disclosures and tabs. Primitives forward native props and React 19 refs without
DOM wrappers. Shared styles live in `src/style.css`; contextual classes handle
compact toolbars, icon buttons and layout variants.

`Tab`, `TabList` and `TabPanel` own accessibility roles. Callers supply labels,
selection, relationships and navigation. `Tab` defaults to a non-submitting
button; `aria-selected` sets focus order. Regular `Button` keeps native submit
behavior. Keep native `option`, `label` and `form` elements. Menus keep their roles,
popover/disclosure behavior and shared buttons. Libraries own editor/terminal DOM.

Use `src/components/Checkbox.tsx` for app checkbox inputs. Shared styles cover
unchecked, checked, disabled and keyboard-focus states, including CodeMirror's
generated search checkboxes. Exclude checkboxes from text-input sizing rules.
Checkbox-style menu items keep menu roles and button behavior.

## Code map

- UI/plugins: `src/main.tsx`, `src/plugins/`, `src/ProjectEditor.tsx`, `src/SessionSidebar.tsx`.
- Terminal frontend: `src/plugins/terminal/src/frontend.ts`, `src/byte-transport.ts`, `src/terminal-rendering.ts`, `src/render-visibility.ts`.
- Rust PTY/containment: `src-tauri/src/terminal_session.rs`, `src-tauri/src/system/linux/terminal.rs`, `src-tauri/src/system/linux/containment.rs`.
- Diff plugin: `src/plugins/diff/src/Content.tsx` composes the tab; `components/` owns UI,
  `hooks/` owns comparison/discussion/scroll lifecycle and SDK interactions, and root modules
  contain Git, review, comment and syntax models.
- External tab packages: `src-tauri/src/plugins/external.rs`, instance-owned `SessionRegistry.plugins`, CLI `plugin` commands and the observable frontend catalog in `src/plugins/index.tsx`. Package publication/removal holds the registry lock across busy checks and atomic index replacement; native SDK/action/discovery validation uses that same catalog.
- Plugin SDK/core services: `src/sdk/`, `src/plugins/*/manifest.json`, `src-tauri/src/core/`; see [plugin development](PLUGINS.md).
- Registry/storage/actions: `src-tauri/src/session/`, `plugins/`, `storage.rs`, `migrations/`, `actions.rs`.
- Lifecycle/control: Rust `main.rs`, `lib.rs`, `server.rs`, `client.rs`, `instance.rs`, `control/`, `cli/`, `bin/`. Codex: `codex.rs`, `bin/ong-codex.rs`.
- Shipped defaults: `config/actions.yaml`; user template: `$XDG_CONFIG_HOME/ongleet/actions.yaml` (copied on project initialization); project overrides: `projects/<id>/actions.yaml`.
- Validation: `scripts/check-*.py`, `scripts/check-*.mjs`, `scripts/terminal-probe.py`.

Preserve database sidecars/Codex mappings during branding migration; reject live writers/conflicts. Grant only required frontend capabilities.

## Checks

Format JavaScript, TypeScript, CSS, JSON, YAML and Markdown with
`mise exec -- npm run format`. Prettier uses `.prettierrc.json`; generated files,
local notes, browser captures and profiling recordings are excluded through
`.prettierignore`. CI runs `mise exec -- npm run format:check`. Rust formatting
uses `cargo fmt` separately.

Run checks appropriate to the change through mise:

```bash
mise exec -- npm run check:host
mise exec -- npm run build
mise exec -- npm run check:plugins
mise exec -- npm run check:external-plugins
mise exec -- npm run check:system-boundaries
mise exec -- npm run check:editor-merge
mise exec -- npm run check:wasm
mise exec -- npm run check:tab-titles
mise exec -- npm run check:terminal-history
mise exec -- npm run check:terminal-reuse
mise exec -- npm run check:terminal-selection
mise exec -- npm run check:rendering
mise exec -- cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
mise exec -- cargo check --manifest-path src-tauri/Cargo.toml --offline
mise exec -- cargo test --manifest-path src-tauri/Cargo.toml --offline
```

Offline Cargo needs a populated cache. Launch development with `mise exec -- npm run tauri -- dev`. Native evidence, not build success, establishes WebKitGTK behavior.

## Linux CPU sampling

Find the GUI PID with `pgrep -a ongleet-gui`, then run:

```bash
python3 scripts/profile-cpu.py <PID> --duration 30
```

The tool samples `/proc` without privileges or dependencies and prints the busiest
20 threads each interval, followed by accumulated CPU seconds. One full core is
100%. The explicit process tree includes WebKit and terminal children while they
remain descendants. Command arguments and terminal contents are never collected.
Sampling is read-only and stops if the root exits or its PID is reused.
Short-lived threads between samples, CPU before a thread's first observation,
and reparented processes are not measured. This identifies busy threads, not
function call stacks; it does not establish the cause of a WebKit busy loop.

## Profiling the installed Linux package

Build an optimized diagnostic Debian package with WebKit Inspector and JavaScript
source maps:

```bash
mise exec -- npm run package:deb:profile
sudo apt install --reinstall ./src-tauri/target/release/bundle/deb/Ongleet_0.1.0_amd64.deb
```

Quit the previous instance using Application > Quit or the window close button. Then launch the installed binary from a separate desktop terminal:

```bash
ONGLEET_DEBUG=1 /usr/bin/ongleet-gui --foreground
```

Diagnostics can be toggled while running through **Application → Enable diagnostics**
or **Ctrl+Alt+D**, and disabled using the same shortcut/menu. `ONGLEET_DEBUG=1`
sets the initial state only. The runtime switch controls native logging and render
batches without modifying the environment or restarting terminals. Native hooks
install once on first activation; disabled logging skips writes and periodic
resource reads. Re-enabling retains the current log. Disabling closes Inspector.
The profiling feature opens WebKit Inspector when debug diagnostics are enabled.
In Inspector, select Timelines, enable JavaScript & Events recording, start a
recording, reproduce the slow Diff/comment interaction, and stop recording.
Inspect the JavaScript call tree and layout/rendering records. Export the timeline
recording using Inspector's export control for analysis. Available labels depend
on the installed WebKit version. Source maps accompany the optimized assets.
This profiles the installed WebView; the proc sampler above only measures thread
CPU. The normal `package:deb` build does not enable the profiling feature.

## Diff render diagnostics

With `ONGLEET_DEBUG=1`, Diff logs bounded console batches prefixed
`[diff-diagnostics]`. In the profiling package's WebKit Inspector Console, filter
by that prefix, reproduce the slowdown, then copy the output. These are frontend
console messages, not entries in the native `debug.log`.

The first batch includes an `enabled` event. Select Info or All message levels
in Inspector Console. These messages are not embedded in exported timeline JSON;
copy Console output separately. The application synchronizes render diagnostics
with the native runtime switch; initialization failures appear in the UI.
Disabling cancels pending console batches. Run `mise exec -- npm run check:diagnostics`
for the console batching and runtime toggle checks.

`render-committed` records the component, instance number, render count and names
of changed tracked inputs. `App` and `SessionPane` are tracked alongside Diff
components to distinguish parent updates from local state changes. `parent-or-untracked-input` means none of those tracked
inputs changed; it does not establish the exact scheduling cause. The hook logs
commits, not aborted render attempts or DOM paint duration. Initial commits before
the native diagnostic state is synchronized are omitted. Instance numbers are local to the current WebView.

`textarea-input`, `refresh-scheduled`, `refresh-start`, `highlight-request` and `highlight-ready`
provide timestamped correlation. Comment text, paths and prop/state values are
never printed. Batches flush after 500 ms when the event loop permits; at most
128 events are retained per batch and overflow is dropped. Console diagnostics
add overhead and cannot alone establish that input caused a concurrent render.

Codex sidebar summaries are derived from open tabs' runtime activity, never written
by individual hooks as a shared tag. The reserved `Codex` display replaces legacy
tags of that name. Counted indicators show questions/approvals in orange, work
(including tool calls) in blue, idle in green and stopped in gray; hover details
list member tabs. Empty groups and summaries without participating tabs are hidden.

The wrapper follows the primary Codex conversation. `SessionStart` with
`source: "fork"` or `"compact"` cannot replace its saved ID; hooks from other conversation IDs
cannot change activity, pending waits or completion counts. This isolates `/btw`
and `/side` forks, which inherit hooks without being subagents. A startup, resume
or clear `SessionStart` may switch the primary conversation (for example `/new`),
clearing the previous turn and waits. Same-conversation starts preserve them.

Each wrapper launch starts in `starting` and emits an OSC 7501 marker containing
its launch token. The existing OSC adapter associates Codex's first
`state=idle:app=codex` with that marker and reports readiness through the scoped
PTY SDK. Historical output is acknowledged only after replay finishes; stale
launch tokens cannot enable a newer launch or clear an active turn. Hooks remain
authoritative for subsequent activity and completed-response counts.

`tab input` and SDK `send-text` reject writes while Codex is starting, before
writing any bytes. Manual terminal keys still reach setup/trust screens. Queued
agent messages wait for idle and then deliver automatically; rejected CLI writes
require an explicit retry after setup. No trust configuration is changed.
CLI prompt text for Codex uses the frontend's negotiated bracketed-paste path;
control-key sequences retain raw delivery. Shell tabs retain raw CLI text input.
Codex versions without the idle status remain gated until a manual first prompt
fires their lifecycle hooks. Generic shell input is unaffected.

Both native `tab input --enter` and SDK submissions delay Enter 500 ms, including
empty-text submissions following a separate text write. Ordinary terminal key
input has no added delay. Acknowledgement still certifies only the PTY write.

## Tab notifications

SDK notification, focus and tag changes, plus native Codex activity updates, emit `session-changed` with
`settingsChanged: false`. Settings subscriptions skip these runtime events;
agent observers and the host still receive them. Configuration/storage writes
emit `settingsChanged: true`; unclassified native/CLI events still refresh settings.
Run `mise exec -- npm run check:sdk-settings` for event routing and cleanup checks.

Settings hooks fetch session and global defaults in one `readSettings` request.
Concurrent readers on one attachment share the pending request without caching
its result. Refreshes batch events over 25 ms, allow one read at a time and discard
responses invalidated during the read; disposal cancels scheduled work.
Namespace reads serialize only the requested data instead of cloning all sessions.
Repeated notification focus values share the frontend update; native no-op focus
updates do not broadcast `session-changed`, including hidden tabs at startup.

Plugins own keyed unread counts through `sdk.tab.setNotification(key, count = 1)`
and `sdk.tab.removeNotification(key)`. Setting a key replaces its count, preserving
other keys and tabs. Each tab accepts up to 16 keys of at most 80 bytes. Counts are
runtime state, cleared on close or app restart. Session badges sum open tabs.
The host reports visibility and window focus; focusing a visible tab acknowledges
all its notifications and suppresses further unread counts while it remains viewed.
Both visible panes in a split layout are considered viewed.

Codex hooks persist a per-launch completed-response sequence. Only `Stop` during
an active matching turn increments it; interrupts, exits, subagents and duplicate
stops do not. The registry tracks the last observed sequence per launch, so
coalesced activity updates preserve counts without repeated delivery duplicates.
No transcript parsing, desktop notification permission or polling is required.

Entering `question` or `approval` on an unviewed wrapper tab sets the
`agent-question` key. Leaving both states, or exiting, removes it; repeated events
in the same state do not restore an acknowledged badge.

## Claude Code wrapper

`codex.rs` shares bounded mapping writes, locks, generation tokens, notifications
and supervision across `Provider::Codex` and `Provider::Claude`. The latter uses
`claude-sessions/` and invocation-local JSON hooks via `--settings`, with Ongleet
context appended via `--append-system-prompt`. The existing `CodexActivity` wire
command/field and internal `ONGLEET_CODEX_*` environment keys remain shared for
compatibility. The tab executable selects the provider when reading activity;
sidebar summaries group Claude separately. `SessionStart` releases Claude's
startup gate, including same-conversation resumes; Codex retains its OSC gate.
Claude questions use `AskUserQuestion`; `PostToolUseFailure` clears tool waits,
while `StopFailure` and `Notification: idle_prompt` clear work without completion
counts. Claude has no equivalent interrupt hook; idle notifications can lag.

## OpenCode wrapper

`Provider::OpenCode` shares the supervisor and launch validation. `--standalone`
keeps tool environments scoped to the tab. `codex/opencode.mjs` runs in the v2
TUI and sends only root session ID, activity and cumulative successful responses
to the record helper. The plugin serializes writes and coalesces pending updates.
During resume the initial home screen cannot clear a saved ID or release the
input gate. The terminal's own OSC reports remain secondary to wrapper activity.
Run `mise exec -- node scripts/check-opencode-wrapper.mjs` after building the
debug binaries to exercise the plugin with a local TUI fixture.

## Experimental terminal migration

The client advertises `terminalProtocol: 2` on each private PTY connect.
A supporting server sends binary data records with the regular big-endian
length, four bytes `00 56 54 32`, the connection-local attach request ID
and output sequence (both big-endian u64), then 1–16384 raw bytes.
The stream and attach ID scope each channel. Reload removes its route.
Control events and ACKs still use JSON. Older peers use JSON throughout.
This transports VT bytes, including bounded restore fragments, and does
not implement a cell delta protocol.

The optional native worker described in [SERVER.md](SERVER.md) follows
the same read and resize order as the replay journal under the flow lock.
It owns all Ghostty handles on one thread. The disconnected path advances
the watch after emulation. The attached path retains the frontend ACK
barrier. Screen formatting for CLI calls runs outside the registry lock.
