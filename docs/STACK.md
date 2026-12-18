# Stack summary

Ongleet uses Tauri 2, React/TypeScript, Rust, portable-pty, SQLite and Ghostty WASM
through pinned `ghostty-web` 0.4.0. It is a Linux desktop app with no alternate
terminal engine or daemon.

## Runtime boundaries

The default desktop executable runs in two modes. Tauri owns the window, native desktop
interactions and Ghostty WebView. The automatically launched `--server` mode
skips WebView initialization and serves a single desktop client per data directory.
It owns SQLite, the registry, PTYs, watchdog and the public CLI endpoint.
The [standalone build](SERVER.md) runs the same server without compiling the
desktop dependencies. It stays in the foreground across client disconnections.
Both protocols use user-private Unix sockets on Linux and macOS and named pipes
on Windows. No TCP listener, login service or separate installation is required.

Feature code depends on the seven injected contracts in `system/mod.rs`.
The private `system/linux/`, `system/macos/` and `system/windows/` implementations
own native mechanisms and resources;
GUI, CLI and helper entry points share the same composition factory. No native
backend types appear in feature code. See [engineering](ENGINEERING.md#native-service-boundary)
for ownership, async contracts and the build-time boundary check.

- Rust owns PTYs, process containment, metadata and shared UI/CLI operations. React retains one Ghostty controller per stable tab ID; navigation changes visibility, not process ownership.
- Ghostty parses raw bytes and owns screen state. TypeScript supplies rendering/input/selection. Validate browser behavior in WebKitGTK; engine tests alone are insufficient.
- Vite bundles local WASM through `?url`; no runtime CDN. `write(Uint8Array)` parses synchronously in 0.4.0, so ACK follows parsing rather than waiting for an animation frame. Recheck on upgrade.
- On Linux, require delegated systemd cgroup v2, `cgroup.kill` and pidfds. Bootstrap through `/proc/<app-pid>/exe`. There is no process-group fallback for non-systemd Linux or restricted containers. macOS and Windows use their private native backends.
- One separate watchdog process per application instance monitors all terminals using pidfds. Each terminal retains its own cgroup; registration completes before user exec. Watchdog failure stops the terminal groups and prevents further launches until application restart.

## Bounds and recovery

- Output: 16 KiB reads, one unacknowledged IPC envelope locally or up to eight over SSH, 4 MiB byte/resize replay journal. Overflow discards replay and reports unavailable history. Exit draining permits another 1 MiB; excess is reported/discarded.
- Input: 64 KiB frontend budget, 8 KiB native writes, one queued native request. A dedicated writer avoids blocking registry/WebView threads.
- Scrollback: 2,000 lines. Hidden terminals parse/ACK without painting. A pinned-version adapter replaces the upstream perpetual frame loop with coalesced invalidation on output, selection, hover, scrolling and visibility changes; finite scroll/scrollbar animations remain. Process exit notifications replace per-terminal status polling.
- Reload reattaches to existing live/exited PTYs. Replay suppresses input/query replies/resizing until ready; selection and scroll position are not restored.
- New Ghostty handles receive RIS after initial fit, then immediate redraw before output attachment. Never reset live handles during navigation.
- Frontend screen snapshots: visible screen, 65,536 JavaScript code units. Persistent history: 2,000 lines/~60,000 UTF-16 units, 256 KiB wire/storage bound. History is text, not a process checkpoint or complete transcript.

## Persistence and plugins

Diesel handles typed Rust queries over bundled SQLite. Historical SQL migrations
keep `PRAGMA user_version` and use immediate transactions. The ORM leaves the
schema unchanged. `rusqlite` is used only by tests as an independent SQLite reader.

Session/tab selection and tab/session/project rename/detail updates write their
owner row through typed Diesel updates. Active tab and split layout commit
together; live metadata and the rollback baseline are patched after commit.
No-op selections/renames skip writes. Tab configuration and tab/session namespace
replacements also update their owner row; session namespaces and the legacy PR
column commit together. Namespace replies avoid full snapshot construction and
retain revision/version/size checks. Opening/ordinary closing commits opening
rows, session selection/layout and tab-owned tag cleanup atomically. Start/Stop,
natural exit and Quit batch changed restart flags; an unchanged/empty batch still
checks a writable transaction before cleanup. Creation, archival/deletion and
ordering retain the full transactional snapshot path. SQLite durability and the
single-writer lock remain unchanged.

SQLite stores stable IDs, definitions, openings, selections, order, explicit
launch overrides and restart eligibility. Only previously running commands
restart, as new processes. Window close and Quit share confirmation, plugin
flush and immediate cleanup of contained processes before application exit.

Built-in terminal, Files and PR plugins own versioned configuration. Unknown plugins remain opaque/unavailable. Schema 4 wraps plugin payloads; schema 5 repairs either schema-4 PR-column variant; schema 6 adds archives; schema 7 adds bounded versioned plugin namespaces and migrates PR associations. Schema 8 migrates branding namespaces and saved executables, including archives. Archive version 2 preserves namespaces and reads version-1 payloads. Archives retain metadata for 30 days, restore stable IDs and use retryable two-phase artifact purge. They retain neither live processes nor unsaved edits.

Files uses bounded scans/batches and a 1 MiB UTF-8 CodeMirror editor. Saves check revisions and atomically replace eligible files. BOM, uniform LF/CRLF, ordinary permissions and group survive; ACLs/xattrs do not. External-writer races remain. Drafts are memory-only.

PR status uses explicit session associations and authenticated `gh`, with 20-second timeouts, at most 32 jobs and 60-second visible-only polling. Cancellation waits for child cleanup. Results are not persisted; no Git discovery or credential storage.

External command actions have no PTY/tab, discard output and outlive Ongleet. At most 64 direct-child waiters reap/report exits. Literal argument placeholders and explicit shell mode remain separate.

`ong-codex` records conversation IDs through invocation hooks and resumes after a two-second delay, stopping after five rapid exits. Missing history never starts a fresh conversation implicitly. Hook trust bypass also permits other enabled hooks without review. No global Codex configuration changes occur.

## Control and distribution

The CLI uses shared Rust operations over a private same-UID socket, never SQLite. Protocol 2 allows 128 KiB requests/1 MiB responses; requests use EOF framing. Server read/write limits are two seconds; CLI response reads allow 30 seconds. Mutations are not retried automatically.

The control listener admits at most eight concurrent request workers and returns
`busy` at capacity. Shutdown joins admitted workers. Shared cleanup reserves its
targets, waits for plugin jobs, PTY closure and session archive hooks outside the
registry mutex, then revalidates ownership before finalizing. Conflicting target
operations return `busy`; metadata persistence and filesystem operations still
include synchronous work under the mutex.

Names: `ongleet-gui`, `ongleet`, `ong-codex`; desktop ID `io.local.ongleet`; shared XDG directories `ongleet`. Legacy migration preserves data/configuration and rejects destination conflicts/live writers.

`ghostty-web` declares MIT and ships patched Ghostty WASM. Distribution still requires applicable notices and WASM source/build provenance.

See [engineering contracts](ENGINEERING.md), [validation](VALIDATION.md) and [full stack reference](reference/STACK.md) for API lists, adapters, migration details and design references. The reference records historical implementation states; current behavior is described here and in README.

Bundled frontend plugins call the scoped SDK in `src/sdk/`; native implementations live under `src-tauri/src/core/`. Shared manifests drive Vite/Rust registration and configuration discovery. The Rust PR parser remains only for CLI compatibility. See [plugin development](PLUGINS.md).

The [macOS Apple Silicon backend](MACOS.md) is prepared but unvalidated. It uses
WKWebView/AppKit, kqueue, Security.framework and best-effort session cleanup;
Linux retains its strict cgroup requirements. Native acceptance requires a Mac.

The [Windows x64 backend](WINDOWS.md) uses ConPTY, strict Job Object containment,
local named pipes, DPAPI and opaque WebView2. Windows CI includes native backend
and executable packaging checks; Windows 11 physical desktop acceptance remains
separate. Linux retains its cgroup requirements.
