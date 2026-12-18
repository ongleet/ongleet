# Web access feasibility

This proposal predates the [local server](ENGINEERING.md#desktop-and-local-server).
The shipped desktop now separates PTY ownership and WebView lifetime. Browser
access and remote authentication remain future work.

## Recommendation

Build a second host for the existing React interface and Rust application services.
Start with one trusted user controlling one Linux machine from Firefox. Run
the web host as a single user service on that machine and reach it through SSH
port forwarding. The same Rust process serves the UI, owns the workspace and
keeps PTYs alive. Keep the existing watchdog for containment. Desktop installs
continue to run independently without a service.

The browser displays Ongleet. Shells, project paths, files, Git, gh, agent
executables and SQLite all belong to the remote account. The host must stay alive
when the browser disconnects, including when the SSH tunnel closes. Launch it
independently of the tunnel. Stopping the host still cleans up contained processes.
Restarting a command creates a new process. Multiple users, shared editing and
a gateway controlling a fleet are separate projects.

## Why one service

The original desktop design kept terminals active by hiding the window
(`34ed956`). The hidden WebView continued consuming output. A later change
added a two-minute timeout (`01c7f9a`), then closing the window became an
immediate confirmed shutdown (`583630d`). The maintainer wanted to avoid
managing an extra server. The web edition already needs a server, so it can
own terminal lifetime without introducing a separate terminal service.

Run the foreground binary under a systemd user unit with cgroup delegation.
Verify that the user manager survives the last logout on the target host
(for example, with lingering enabled). Test closing Firefox and ending the
last SSH session for longer than two minutes, then reconnect and check that
the shell PID and running job are unchanged. No client-count timeout applies.

This design couples PTY lifetime to web host upgrades and failures. Schedule
restarts around active jobs. Consider a separate PTY owner only if jobs must
survive web host restarts. A service alone cannot replace the hidden WebView's
output processing, so the disconnected-reader work below remains necessary.

## Reuse and required changes

| Area                | Current evidence                                                                                                                                                | Proposed change                                                                                                                                                                 |
| ------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| UI                  | [App startup](../src/main.tsx) checks isTauri() and stops initialization outside Tauri.                                                                         | Serve the Vite build, workers and local Ghostty WASM from one origin. Inject a host interface for commands, events and capabilities.                                            |
| Plugins             | [SDK transport](../src/sdk/transport.ts) uses invoke, events and PTY channels. [Plugin discovery](../src/plugins/index.tsx) uses native asset URLs.             | Keep plugin APIs. Add a web transport. Start with bundled plugins only. Audit direct native imports in the rest of the UI too.                                                  |
| Rust                | [SessionRegistry](../src-tauri/src/session.rs) separates workspace, persistence and runtime. [GUI commands](../src-tauri/src/main.rs) bind operations to Tauri. | Share application operations and typed payloads. Split desktop bindings, events and startup from a headless entry point. Keep one registry and one SQLite writer per workspace. |
| Native dependencies | [System services](../src-tauri/src/system/mod.rs) expose desktop handles. [Cargo](../src-tauri/Cargo.toml) includes GTK, WebKit and Tauri.                      | Isolate desktop dependencies and build steps. Preserve helper dispatch, watchdog, pidfds and delegated systemd cgroup v2. Test without a display or unlocked desktop keyring.   |
| Local CLI           | [Control protocol](STACK.md#control-and-distribution) assumes same-user local access.                                                                           | Keep the socket private on the server. Route web requests through explicit application operations. Mark browser-dependent interactions unavailable while disconnected.          |

For the first version, accept a server directory path instead of opening a local
folder picker. Hide window controls, use browser clipboard actions with a manual
fallback, and review shortcuts reserved by Firefox. Distinguish disconnect from
explicit host shutdown. Explain that unsaved editor drafts live in the browser.

## Terminal continuity is the main risk

[The PTY reader](../src-tauri/src/terminal_session.rs) waits for the frontend to
acknowledge the previous output before reading again. Ghostty parses the bytes
in the frontend. A dropped connection or suspended browser can therefore fill
the PTY buffer and block a running program. Even when connected, one 16 KiB
chunk per 80 ms round trip gives a theoretical ceiling of about 200 KiB/s per
terminal. Small writes can be slower. This is an estimate, not a measurement.

Use a same-origin WebSocket with request IDs, events and binary output frames
carrying terminal identity and sequence. Keep bounded input and output queues.
Allow several chunks in flight within a byte budget and acknowledge contiguous
parsed output. Reject stale input, resize and acknowledgements after reconnect.
Never retry an uncertain keystroke or command automatically.

Separate PTY consumption from network delivery. On disconnect or prolonged
backpressure, detach the slow consumer and keep draining into bounded recovery
storage. Allow one controlling client, with explicit takeover. Reattach to the
same process and replay bytes and resizes with input and query replies suppressed.

The current 4 MiB journal discards replay on overflow. A byte suffix cannot
reconstruct arbitrary terminal modes or a full-screen editor. For a prototype,
report lost screen state explicitly. Test programs that wait for terminal query
replies while offline. Draining alone cannot answer those queries. If exact
offline continuity is required, investigate moving authoritative Ghostty state
to the server, including replies and screen synchronization. That would change
the [terminal contracts](ENGINEERING.md#terminal-contracts) and needs a separate
design and native regression testing. Avoid two independent terminal authorities.

## Access model

Treat a connected client as having shell access with the host account's rights.
Bind only to loopback for the SSH prototype. Require application authentication
even on loopback. Exchange a short-lived single-use code for a session, keep
secrets out of URLs and logs, validate Host and Origin against explicit allowed
values, and expire sessions and their sockets together. Authorize operations
and resource ownership, validate payloads and bound sizes, rates and connections.
Serve project files as data and exclude external plugin scripts initially.
Require HTTPS and WSS for direct network access and review authentication and
isolation before any public deployment. See the [OWASP WebSocket guidance](https://cheatsheetseries.owasp.org/cheatsheets/WebSocket_Security_Cheat_Sheet.html).

## Prototype acceptance and rough effort

Planning ranges assume one engineer familiar with the codebase. Each row is
additional work. Re-estimate after the first experiment.

| Stage                   | Acceptance criteria                                                                                                                           | Effort           |
| ----------------------- | --------------------------------------------------------------------------------------------------------------------------------------------- | ---------------- |
| Vertical slice          | On headless Linux, serve the existing UI, open one real contained shell, type, resize and reconnect in Firefox. Verify cleanup on host exit.  | 3–7 working days |
| Private single-user MVP | Restore projects, sessions, tabs, splits and Files. Verify authentication, bounded streaming, takeover, CLI behavior and disconnect recovery. | 2–4 weeks        |
| Broader desktop parity  | Exercise Diff, PR, agents, plugin interactions, secrets, shortcuts and packaging. Run desktop regression checks.                              | 3–6 weeks        |

These ranges exclude public hosting, multi-user isolation and a change of
terminal authority. The biggest uncertainty is the required fidelity after
long disconnections.

Before expanding plugin coverage, run a verbose job that writes well over
4 MiB and records completion in a server file. Disconnect mid-stream and verify
completion independently before reconnecting. Check bounded memory, the same
PTY identity, honest overflow reporting and absence of duplicate input. Repeat
with a full-screen editor, a suspended tab, simulated latency and a second
browser. Reject unauthenticated, wrong-origin and stale-session requests.

## Evidence collected

The production frontend build and `mise exec -- npm run check:wasm` passed.
The latter exercises real Ghostty WASM, including replay, resize and bounded
scrollback. No web host was implemented. Firefox rendering, real network
recovery, headless containment and authentication remain untested.
