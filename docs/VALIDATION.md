# Validation guide

The terminal compatibility gate remains open. Builds and engine tests do not
certify WebKitGTK behavior. Record skipped checks and unavailable desktop access
as limitations, never passes. One passing check does not complete a stage.

## Standalone server checks (2026-12-18)

Build the release GUI with bundled assets and the [headless binaries](SERVER.md).
Run these commands from the repository root.

```sh
mise exec -- cargo test --manifest-path src-tauri/Cargo.toml --no-default-features --features server
xvfb-run -a python3 scripts/check-server-native.py
xvfb-run -a python3 scripts/check-server-native.py --ssh
```

Linux checks passed for exclusive ownership, second-instance activation,
client detach, same-PID PTY recovery, CLI shutdown and failed connections
without fallback. The SSH fixture uses ephemeral keys, an unprivileged
OpenSSH server on standard input and output, and a forced socat relay.
It requires OpenSSH, socat, Xvfb and WebKitWebDriver. The unprivileged
fixture denied direct stream-local forwarding.

A separate two-machine test on 2026-12-18 passed with native OpenSSH `-L`
Unix socket forwarding from Linux to a remote Ubuntu host. Tauri opened a
remote shell and recovered its PID after disconnect and reattachment. After
closing the test session and tunnel, a fresh SSH connection confirmed the
same systemd user service PID, zero restarts and no remaining test data in
sessions or archives. Reboot recovery was not tested.

### Desktop-managed SSH profiles (2026-12-18)

`xvfb-run -a python3 scripts/check-server-native.py --ssh-profile --native-vt --fragmented`
uses a local socat stand-in for the OpenSSH listener. It verifies profile
listing, missing-profile failure, precedence over client.yaml, activation,
socket cleanup, same-PID reattachment and failure without local fallback.

An additional Linux WebKitGTK test launched a named profile with real
OpenSSH against an isolated OVH workspace. A second invocation with
`--show` left only the original tunnel. Closing the window removed the
SSH process and socket, preserved the remote server PID and created no
local workspace database. macOS remains untested. Windows named pipes
do not support this forwarding mode.

## Local server checks (2026-12-18)

On Linux with a bundled frontend, run the following variants on private X11.

```sh
for mode in '' --burst --reconnect --server-crash; do
  python3 scripts/check-window-close.py $mode \
    --application "$PWD/src-tauri/target/release/ongleet-gui" \
    --cli "$PWD/src-tauri/target/release/ongleet" \
    --driver /usr/bin/WebKitWebDriver --xvfb /usr/bin/Xvfb || exit 1
done
```

The close suite exercised cancellation and confirmation. The burst check pauses
the isolated server for half a second and verifies all 256 concurrent snapshot
requests complete after it resumes. Reconnection preserved
the PTY PID and alternate-screen text, drained 5 MiB offline and displayed the
overflow warning. The final client loss triggered cleanup after 120.1 seconds.
Killing the server exercised watchdog cleanup of the terminal and a detached
child. The dialog appearance after server loss, Wayland and native macOS and
Windows behavior still need verification.

## Recorded evidence

On 2026-12-10, external trusted tab packages passed the frontend catalog checks,
plugin/SDK boundaries, SDK settings checks, i18n and frontend builds. The Rust suite
passed 296 tests across all targets, including package limits, source symlinks,
invalid schemas/versions, bundled ID collisions, interrupted publication/recovery,
instance separation, concurrent open/remove ordering, saved configuration checks
and data retention. Three existing tests remain ignored; the known legacy archive
fixture remains excluded
(`restores_legacy_codex_archive_with_new_wrapper_and_original_association`).

The independently compiled `examples/tab-plugin` passed three grouped acceptance
checks on private Xvfb/WebKitGTK, both with embedded assets/custom protocol
(`/tmp/ongleet-diff-native-1tp1dg1s/report.json`) and Vite development assets
(`/tmp/ongleet-diff-native-9m6_26cy/report.json`). These runs verify installation
from an actual Ongleet PTY, CLI discovery and direct creation, shared React/SDK
hooks, CSS, storage and hidden-session interactions; `busy` protection, replacement,
CSS removal, data recovery after reinstall, full process restart, and contained
import/factory/render errors. Unrelated terminal DOM remains mounted, and both
runs reported zero surviving owned processes. The initial development attempt
was interrupted by Vite's first dependency optimization reload; the warmed run
passed. A fixture also needed to wait for actual tab visibility before clicking.

This is Linux embedded-resource and development evidence, not an installed Debian
package test. Physical Wayland input, macOS and Windows protocol/CSP behavior are
unverified. Builds do not establish those platforms' compatibility. Power-loss
and disk hardware failures have not been simulated; interrupted revisions/index
publication are covered with filesystem fixtures.

Reproduce the external package checks after building the example and a
native-validation GUI as described below:

```bash
mise exec -- npm run check:external-plugins
mise exec -- npm --prefix examples/tab-plugin run build
python3 scripts/check-diff-native.py --application /path/to/ongleet-gui \
  --cli /path/to/ongleet --driver /usr/bin/WebKitWebDriver --external-plugins-only
```

On 2026-12-11, `tab wait`, `tab keys` and input tokens passed 219 GUI-binary Rust
tests (three ignored; the known legacy archive fixture failed as before), including
real-PTY watch ordering, exit and closure wake-ups, slice/token logic and CLI
parsing. Terminal input checks now include named-key encoding. Frontend build,
plugin/system boundary, selection-send, i18n and formatting checks passed.

The private Xvfb/WebKitGTK wait suite (`check-diff-native.py --wait-only`) passed
five checks with a fake OSC 7501 agent: a token ordered `settled` after 0.8 s of
work and matched new output; working and idle within one PTY read still counted;
hidden tabs reported blocked kinds and served output waits; timeouts exited 9;
keys followed DEC cursor key mode and an invalid batch wrote nothing; exit, closure
and restart ended waits with code 10. Report:
`/tmp/ongleet-diff-native-8znsojya/report.json`, with no surviving owned processes.
The OSC suite still passed all four checks (`/tmp/ongleet-diff-native-i6a9v68u`).
The interactions suite fails at its SDK `tabs` capability step on both this change
and unmodified HEAD binaries, so it did not exercise `send-text` here.

Waits with authenticated Codex/Claude hooks, physical Wayland, macOS and Windows
were not tested.

On 2026-12-10, common OSC 7501 program status passed 287 Rust tests across all
targets, including real-PTY capability negotiation, fragmented reports and replay
without duplicated unread counts. Three existing tests remained ignored; the known
legacy archive fixture was excluded
(`restores_legacy_codex_archive_with_new_wrapper_and_original_association`).
Six parser/model tests also passed after hardening malformed-id rejection.
Terminal input/OSC/Ghostty, history/reuse, selection-send/FIFO and i18n checks passed,
as did frontend/native builds and boundary checks.

The private Xvfb/WebKitGTK OSC suite passed all four checks: exact capability/color
replies, hidden terminal processing, tool sidebar/unread state, duplicate/progress
suppression, replay, focus acknowledgement and clear. Report:
`/tmp/ongleet-diff-native-ueq4r2mn/report.json`. Both wrapper activity suites passed
four checks each, now also checking normalized hook records and rejecting unrelated
OSC overrides during startup and active questions. Reports:
`/tmp/ong-codex-activity-fap713ht/report.json` (Claude),
`/tmp/ong-codex-activity-3svlmx93/report.json` (Codex).
All three runs reported no surviving owned processes. The initial OSC fixture
needed explicit session/tab selection for the current CLI behavior; another
attempt loaded a development binary while Cargo rebuilt it, so completed runs
used a separate bundled binary copy.

Physical Wayland input, macOS/Windows and authenticated live-agent OSC/hook
interoperability were not tested. OSC remains presentation-only and cannot drive
automatic queued delivery; the full terminal compatibility gate remains open.

On 2026-12-09, manual tab creation and background CLI creation passed 84
session/terminal Rust tests (one benchmark ignored; known legacy archive fixture
excluded). New tests cover active split selection, inactive-session unread counts,
acknowledgement, failed creation and durable session selection/project folding.
The private Xvfb/WebKitGTK lifecycle suite passed sixteen checks, including
manual tab selection, CLI session/tab selection preservation, the visible sidebar
unread badge, split interactions, restart and cleanup without survivors.
Report: `/tmp/terminal-lifecycle-validation-vf7_wsvq/report.json`.
Physical Wayland input, custom-tab dialog focus, macOS and Windows were not tested.

On 2026-12-09, Note deletion passed the model persistence/concurrency suite,
i18n checks, formatting and frontend/native builds. A private Xvfb/WebKitGTK
run verified the cross button's confirmation and cancellation, CLI deletion,
stale-revision and unknown-ID rejection, preservation of neighboring notes,
and deletion of the last note. The empty notebook survived reload and allowed
creating a new note. Existing create/rename/select and archive/restore checks
also passed. Report: `/tmp/ongleet-diff-native-crfjn3jc/report.json`.
Physical Wayland input, macOS and Windows were not tested.

On 2026-12-07, `ong-claude` passed the shared wrapper subprocess suite for
per-tab resume/fresh isolation, changed IDs, stale side hooks, literal arguments,
exit codes, signal exits and bounded retries. The Codex subprocess suite passed
unchanged behavior. All Rust targets passed outside the restricted sandbox with
three existing ignored tests and the known legacy archive fixture excluded
(`restores_legacy_codex_archive_with_new_wrapper_and_original_association`).
The sandbox run failed PTY tests with `Operation not permitted`; those failures
were resolved by running the same suite with the required native permissions.

Four isolated Xvfb/WebKitGTK activity checks passed for each provider, using
fixture CLIs and actual contained PTYs, hooks and control sockets. They cover
startup input rejection/readiness, simultaneous question/work/approval counts,
automatic restart, stale-hook rejection, reload and close/exit cleanup. Reports:
`/tmp/ong-codex-activity-j_rqm8rj/report.json` (Claude),
`/tmp/ong-codex-activity-rw5nqz4a/report.json` (Codex); neither left survivors.
The first native attempt used normal assets and stopped at the missing SDK test
bridge; both complete runs used the required `native-validation` assets.

Installed Claude Code 2.1.337 accepted the wrapper's flags and started in a real
PTY with isolated configuration, without a submitted prompt. Startup then failed
to reach `api.anthropic.com` (`EAI_AGAIN`) in the sandbox. Authenticated real-model
hook delivery, persisted Claude transcript resume, interruption timing and
macOS/Windows remain unverified. The implementation uses invocation-local hooks;
no user/project Claude configuration files were changed.

On 2026-12-04, targeted opening/closing and restart-flag persistence passed 238
Rust tests across all targets. Two credential tests and the manual benchmark
remained ignored; the known legacy archive fixture was excluded (`duplicate
column name: description`). New SQLite audit tests verify opening-only
insert/delete, affected session/layout and tab-tag rows, and changed restart flags
without workspace replacement. Tests cover deferred COMMIT failure, a rejected
second flag in a batch, reopening, rollback baselines and read-only empty opening
sets. Real PTYs exercise start, explicit Stop, natural exit and Quit, including
release of a newly spawned PTY after a failed startup commit with restart both
disabled and already enabled.

The native Xvfb/WebKitGTK lifecycle run passed all fifteen selected CLI/GUI and
split checks with no cleanup survivors:
`/tmp/terminal-lifecycle-validation-j45o59hj/report.json`. Coverage includes
background openings, selection/group preservation, confirmed closure, Quit
cancellation, fresh-process restoration and history after restart. System
boundaries, terminal history/reuse checks, formatting and frontend/native builds
passed. No new end-to-end latency measurements, physical Wayland input checks or
macOS/Windows acceptance were performed for this change.

On 2026-12-04, targeted plugin configuration and tab/session namespace writes
passed 232 Rust tests across all targets. Two credential tests and the manual
benchmark remained ignored in that suite; the known legacy archive fixture was
excluded (`duplicate column name: description`). The benchmark passed separately.
Independent SQLite audit triggers verify owner-only updates, with no workspace
inserts/deletes. Tests cover equal-value revision increments, stale concurrent
writers, failed writes/COMMIT, PR legacy-field consistency, reopening and retention
of committed values after a later failed full-snapshot save.

The extended development-build benchmark includes equivalent configuration
validation and namespace revision/size checks on both paths. At 200 sessions and
2,000 tabs, twenty-operation means were 128.697 → 6.168 ms for configuration,
129.163 → 0.081 ms for tab namespaces and 127.227 → 0.097 ms for session namespaces.
Namespace replies no longer clone a complete workspace snapshot. These temporary
SQLite measurements exclude IPC, rendering and subsequent subscriber refreshes;
they do not establish end-to-end UI or autosave latency.

Three native Xvfb/WebKitGTK notebook checks passed autosave, stale CLI-write
rejection, reload and archive/restore with no cleanup survivors:
`/tmp/ongleet-diff-native-grp0tdlv/report.json`. Four private Wayland checks passed
Files inheritance across projects/session/local settings, settings UI, scoped PR
accounts and Quit/restart persistence, with fixture HTTP and an isolated temporary
Secret Service. Report: `/tmp/ongleet-settings-native-jvx1ath5/report.json`; no
cleanup survivors. The fixtures explicitly activate background/lazy tabs and the
first PR tab hosting shared session settings, and wait for modal closure. Earlier
fixture failures involved inactive attachments or hidden dialogs and were not
counted as passes. Opening shared settings while its host tab remains hidden is
still a separate UI issue. Physical Wayland input and macOS/Windows remain
unverified. Boundary/settings/note checks, formatting and frontend/native builds
passed.

On 2026-12-04, targeted session/tab selection and tab/session/project rename/detail
updates passed 228 Rust tests across all targets. Two credential tests and the
manual benchmark were ignored in that suite; the known legacy archive fixture
was excluded (`duplicate column name: description`). Independent SQLite triggers
verify that each operation updates one owner row without inserting/deleting
workspace data. Failure injection covers read-only writes, deferred COMMIT
failure, both split selections, reopening and preservation of targeted commits
after a later failed full-snapshot save. Boundary/settings and formatting checks
and frontend/native builds passed.

The manually run development-build benchmark passed separately. For 200 sessions
and 2,000 tabs carrying 1 KiB namespace payloads, twenty-change means were
127–130 ms through the former full-save path versus 4.2 ms through targeted
registry operations. Small-workspace means and reproduction instructions are in
[backend improvements](BACKEND_IMPROVEMENTS.md#3-persist-local-changes-with-targeted-transactions--medium-priority).
These temporary SQLite measurements include snapshot creation, exclude IPC and
rendering, and are not native UI latency guarantees.

Native Xvfb/WebKitGTK lifecycle with CLI and split checks passed fifteen selected
scenarios with no cleanup survivors:
`/tmp/terminal-lifecycle-validation-lm769ym2/report.json`. The split fixture now
discovers background openings and explicitly selects the new tab, matching the
documented focus-preservation behavior. Its prior automatic-selection assumption
caused the initial run to fail before split checks; that harness cleaned up its
test-owned processes. Split drag coverage dispatches WebKitGTK events; physical
dragging, Wayland interaction and macOS/Windows remain unverified for this change.

On 2026-12-04, shared cleanup reservations and bounded concurrent control workers
passed 224 Rust tests across all targets. Two credential tests remained ignored
and the known legacy archive fixture was excluded (`duplicate column name:
description`). Tests cover unrelated updates during cancellation, conflicting
reattach/detach/close, timeout/retry, shutdown ownership, control worker bounds,
real PTY closure with a blocked archive hook, concurrent archive IDs and retained
restart eligibility after Quit. System/plugin boundary, SDK settings, formatting
and frontend/native builds passed.

The final native Xvfb lifecycle run passed all ten selected GUI/CLI scenarios,
including confirmed cleanup, cancellation, restart/history, and CLI errors.
Report: `/tmp/terminal-lifecycle-validation-5j_3go4c/report.json`; no cleanup
survivors were reported. A separate isolated native run held an archive hook
open while another CLI connection read status and renamed an unrelated session;
both calls completed before the hook was released (66 ms combined in that run).
Report: `/tmp/ongleet-cleanup-cli-mp50lx8s/report.json`. That check verified orderly
application exit, without independently enumerating descendant survivors.
These finite checks do not certify Wayland interaction, macOS/Windows cleanup,
general UI latency or elimination of all registry-held filesystem work.

On 2026-12-04, explicit closure consistency was verified with real Linux PTYs
and SQLite failure injection. Stop, tab close/removal and session archive reject
unconfirmed live-process termination and leave runtime resources intact if the
stop-intent commit fails. Failed finalization retains stopped definitions across
metadata reopening and allows explicit retry. A held plugin completion boundary
verifies cleanup timeout and durable suppression of automatic restart after
owner cleanup and reopening. This is not an abrupt-process-death test.

The Rust suite passed 217 tests with two credential tests ignored and the existing
`restores_legacy_codex_archive_with_new_wrapper_and_original_association` fixture
excluded (`duplicate column name: description`). System boundary, Rust formatting
and changed-document formatting checks passed. Native GUI/WebKitGTK interactions
and macOS/Windows cleanup were not exercised for this change.

On 2026-12-01, Diff sidebar automatic reveal was restored with its 180 ms
scroll-idle debounce, ancestor expansion and viewport-bounded scrolling. Diff
behavior checks, frontend build and formatting passed. The updated native
navigation fixture could not reach application readiness on private Xvfb,
including with software rendering; both attempts timed out before Diff checks.
Reports: `/tmp/ongleet-diff-native-8qnle_bt/report.json` and
`/tmp/ongleet-diff-native-glxnw9gg/report.json`; no cleanup survivors.
Native navigation and desktop performance remain unverified for this change.

On 2026-11-30, `scripts/check-codex-startup.py` passed in private
Xvfb/WebKitGTK with Codex 0.167.0 and an initially untrusted Git repository.
CLI and SDK injections were rejected before writing at the directory trust
screen. Manual consent enabled input through OSC readiness before any prompt
hook. Separate CLI text and empty Enter commands submitted the complete
multiline Unicode fixture (over 6 KiB). A temporary `UserPromptSubmit` hook
recorded the input and blocked model requests; model responses were not tested.
The temporary credential copy was removed. Artifacts:
`/tmp/ongleet-codex-startup-0wxgx0p1/report.json`.

The fixture-based `scripts/check-codex-activity.py` also passed startup gating,
two-tab waits, counters, supervisor restart, stale hooks, reload and close with
zero fixture survivors (`/tmp/ong-codex-activity-6vks4wdu/report.json`).
Rust tests passed with the existing archive fixture failure excluded
(`duplicate column name: description`); two credential tests remain ignored.
These runs do not certify other Codex versions or physical Wayland input.

Reproduce the live startup check using a native-validation build on a private
display, with file-based Codex authentication:

```bash
mise exec -- xvfb-run -a python3 scripts/check-codex-startup.py \
  --application "$PWD/src-tauri/target/debug/ongleet-gui" \
  --cli "$PWD/src-tauri/target/debug/ongleet"
```

Observed host: Ubuntu 26.04.1, GTK 3.24.52, WebKitGTK 2.52.6 and ghostty-web 0.4.0.
Interactive Wayland Codex version: 0.163.0. X11 evidence uses XWayland, not a
separate Xorg session. Results below describe individual runs, not current coverage
of every subsequent change.

| Area             | Evidence and limits                                                                                                                                                                                                                                                                                |
| ---------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Terminal         | Wayland/XWayland typing, UTF-8, mouse/curses, clipboard, alternate-screen resize/replay, reload, hidden output and reuse passed (`nbj7b88j`, `odspnvg9`). Hidden floods reached 350,000 lines with bounded scrollback and replay-overflow warnings. Finite runs do not prove global memory bounds. |
| PTY ownership    | Real PTYs passed ACK backpressure, blocked-input cancellation, exact bytes, exit notifications, replay, detached descendants and owner-death cleanup. Event-driven waits passed 146 Rust tests on 2026-11-05; desktop CPU impact remains unmeasured.                                               |
| Idle and history | Five-terminal sampling found zero frames/draws/status polls over three seconds (`8fohim6s`). Later five-second snapshot throttling passed model/build checks; native lifecycle/restart and CPU comparisons remain untested. Abrupt death can lose the latest history.                              |
| Lifecycle        | Close and Quit now share immediate confirmed shutdown. Eight private X11 checks passed, including PTY/detached-child cleanup and cancellation (`i363vr68`). Earlier delayed-close evidence is superseded. Broader mixed-plugin lifecycle acceptance remains incomplete.                            |
| Files/editor     | Refresh, drafts, conflict/merge, restoration and archives passed 23 checks (`6p264nv5`). Hidden-tab CLI/SDK `open-path` safeguards passed (`ld39o4eu`). Physical shortcuts and external-writer races remain limits.                                                                                |
| Diff             | General checks passed (`f8p_k8zr`); syntax/theme/reload passed on both backends (`3_590aof`, `9aq64pbc`). Navigation and refresh retained file/viewport/unchanged DOM (`o6k1uyxg`, `57rr9kk8`). New line wrapping has build evidence only.                                                         |
| Interactions     | CLI/SDK discovery, hidden targets, ownership, bounds, cancellation and ambiguous errors passed (`nne3so8x`). Discussions/UI and exact PTY delivery passed (`vt2w5hyf`); selected code and unsaved-buffer delivery passed (`thq9n1ru`). Delivery does not prove agent processing.                   |
| Notes            | Multiple notes, revision checks, autosave, reload and archive/restore passed (`vcm59k8w`). Immediate agent access after restore without reload remains unverified.                                                                                                                                 |
| Appearance       | Visual/state checks passed on private Wayland/XWayland displays. Shared checkboxes passed six presets (`ydsxeylq`). Headless native keyboard focus was unavailable. Ghostty 0.4.0 does not support live cell recoloring.                                                                           |
| Agent submission | On 2026-11-05, negotiated bracketed paste plus separate Enter submitted a 7,275-byte fixture to live Codex. A Diff comment also triggered a reply without manual Enter. Other agent TUIs/backends were not exercised.                                                                              |

Report IDs refer to temporary harness artifacts and may no longer exist.
[Historical acceptance records](reference/VALIDATION.md) describe earlier states;
current evidence above supersedes older pending or failing claims.

On 2026-11-07, 153 Rust tests passed across all targets (two credential tests
remained ignored). Recovery coverage includes missing-Codex recovery across
registry restart with the original conversation ID, explicit-stop suppression,
failed-spawn eligibility and normal-exit suppression. Shared-watchdog coverage
includes concurrent terminal registration with exactly one watchdog, independent
terminal closure, application death with three terminals and detached descendants,
and watchdog death with cleanup and rejection of further launches.

The rebuilt production binary also passed a private Weston Wayland check with
three live terminals and one watchdog: no watchdog PTY descriptors, no CPU ticks
during a 500 ms idle sample, independent terminal closure, and SIGKILL cleanup of
remaining leaders, detached descendants, cgroups and the watchdog. The same checks
passed with the executable extracted from the rebuilt Debian package. Artifacts:
`/tmp/ongleet-shared-watchdog-native-syag0h_x/report.json` (release binary) and
`/tmp/ongleet-shared-watchdog-native-ssp47n54/report.json` (Debian executable).
This does not certify physical desktop interaction, long-running resource
stability, or installation/upgrade behavior on the user's desktop.

## System service extraction (2026-11-07)

After extracting the seven injected services, the Rust suite passed 164 active
tests across all targets; two native credential tests were skipped by default.
Those two tests also passed separately on private D-Bus sessions with temporary,
unlocked Secret Service keyrings. Credential policy tests cover migration
preflight before any mutation, locked-store retention and deletion without
reading secret bytes. Real file tests retain revision/permission checks,
replacement/recreation notifications and explicit lock release despite an
inherited descriptor. Native PTY tests retain simultaneous registration,
independent close, crash cleanup, blocked I/O cancellation and replay coverage.

The rebuilt Debian executable passed eight service scenarios on private Weston
Wayland and XWayland displays: three live PTYs with one idle watchdog and no
watchdog PTY descriptors, exact Unicode CLI input, repeated-instance activation,
independent terminal closure, normal Quit with geometry persistence, selective
fresh-process restoration, SIGKILL cleanup of leaders, detached descendants
and cgroups, and typed native diagnostic delivery under `ONGLEET_DEBUG=1`.
Reports: `/tmp/ongleet-system-native-dcx643ig/report.json` (Wayland)
and `/tmp/ongleet-system-native-yqynyo7b/report.json` (XWayland). These checks observe
activation requests and successful existing-instance reuse, not physical focus.

Fifteen clipboard/selection/input checks passed with the rebuilt native-validation
binary on private Xvfb, including file URI quoting, image forwarding, size limits,
primary selection and exact CLI input. Both selections were restored and no
cleanup survivors remained. Report:
`/tmp/ongleet-clipboard-validation-dj6mk_kv/report.json`.

These finite runs do not certify physical desktop interaction, other compositors,
long-running stability or installation/upgrade behavior. Production frontend
assets are restored after native-validation checks.

Reproduce the packaged service checks without the diagnostic frontend bridge:

```bash
mise exec -- /usr/bin/python3 scripts/check-system-native.py --backend wayland \
  --application /absolute/extracted/usr/bin/ongleet-gui \
  --cli /absolute/extracted/usr/bin/ongleet
mise exec -- /usr/bin/python3 scripts/check-system-native.py --backend xwayland \
  --application /absolute/extracted/usr/bin/ongleet-gui \
  --cli /absolute/extracted/usr/bin/ongleet
```

## Remaining acceptance

- Physical keyboard focus, modal navigation, clipboard/selection and Japanese/Chinese
  candidate-selection IMEs. Separate Xorg and other compositors remain untested.
- Codex image attachment, independent resume/fork/hooks, missing history, crash
  recovery and closure during retry delay. Live GitHub authentication/polling is
  not certified by fixture responses.
- Unattended packaged heap corruption and the earlier live WebKit busy loop.
  The crash root cause remains unresolved; saved evidence is under
  `.validation/crash-2026-10-26/`.
- Mixed-plugin Quit timeout/cleanup, sustained resource bounds and sudden power
  loss. Builds do not prove memory stability or clean shutdown.
- Clean-system Ubuntu installation, upgrade behavior, WASM provenance and notices.
- Native acceptance for recursive Files filename/path search, including rapid
  query changes, hidden files, draft-safe result opening and partial-result messages.
- Native acceptance after event-driven PTY waits, history throttling and Diff
  wrapping. Current builds do not validate already-running executables.

Files saves cannot eliminate unrelated external-writer races or preserve
ACLs/xattrs. Draft persistence does not establish power-loss durability. Terminal
text snapshots do not restore processes, modes or a complete transcript.

## Reproduce native terminal checks

Use isolated metadata, private displays and test-owned processes. Never target the
user's live instance. Record OS, display backend, WebKitGTK, Ghostty and Codex
versions. A running Vite server can hot-reload other development instances.

```bash
mise exec -- npm run build -- --mode native-validation
mise exec -- cargo build --manifest-path src-tauri/Cargo.toml --features tauri/custom-protocol --offline
mise exec -- /usr/bin/python3 scripts/check-native.py --backend wayland
mise exec -- /usr/bin/python3 scripts/check-native.py --backend x11 --skip-mouse --skip-codex
```

Use Ubuntu `webkitgtk-webdriver` or `--driver /path/to/WebKitWebDriver`.
Desktop and writable delegated user cgroup access are required. Offline Cargo
needs a populated cache. Preserve `MISE_DATA_DIR` and `MISE_CACHE_DIR` when
isolating XDG directories to avoid fresh toolchain installation.

Copy bundled GUI/CLI executables before later Cargo builds can replace them.
Keep the CLI named `ongleet` beside the copied GUI. The diagnostic bridge exists
only in `native-validation` bundles. Clipboard mutation requires a private
display; skip unsafe desktop clipboard checks. Never change personal shell or
Codex configuration.

Harness reports live under their printed `/tmp/` paths. Exit codes: 0 selected
checks passed, 1 failure, 2 unresolved blockers. Harness cleanup alone does not
prove general containment. Restore production frontend assets afterward:

```bash
mise exec -- npm run build
```

## Lifecycle, plugins, startup and editor

After building the native-validation frontend and bundled GUI:

```bash
mise exec -- /usr/bin/python3 scripts/check-lifecycle.py --driver /path/to/WebKitWebDriver
mise exec -- /usr/bin/python3 scripts/check-terminal-startup.py --application /path/to/native-validation-app --driver /path/to/WebKitWebDriver
mise exec -- /usr/bin/python3 scripts/check-file-editor.py \
  --driver /path/to/WebKitWebDriver \
  --application /path/to/native-validation-app
```

Lifecycle requires X11/XWayland and libX11. Add
`--plugins --application /absolute/copied/ongleet-gui` for mixed plugins; optionally
add `--projects --actions-editor --cli /absolute/copied/ongleet`.
Editor archive/socket checks accept `--cli /absolute/copied/ongleet`.

PR fixtures use dummy responses and require a private D-Bus session with an
unlocked temporary Secret Service. They refuse the desktop bus. Fixture success
does not certify live GitHub access.

## Diff, notes and appearance

Use the native-validation frontend and bundled GUI for interaction and Note
checks:

```bash
mise exec -- /usr/bin/python3 scripts/check-diff-native.py --interactions-only \
  --application /path/to/native-validation-app \
  --cli /path/to/ongleet --driver /usr/bin/WebKitWebDriver
mise exec -- /usr/bin/python3 scripts/check-diff-native.py --notes-only \
  --application /path/to/native-validation-app \
  --cli /path/to/ongleet --driver /usr/bin/WebKitWebDriver
```

For general Diff checks, build the normal production frontend and bundled GUI:

```bash
mise exec -- npm run build
mise exec -- cargo build --manifest-path src-tauri/Cargo.toml --features tauri/custom-protocol --offline
mise exec -- /usr/bin/python3 scripts/check-diff-native.py \
  --application src-tauri/target/debug/ongleet-gui --driver /usr/bin/WebKitWebDriver
```

Use `--comment-index-only` to seed 160 file/old/new-line discussions across forty
patches and repeat eight filename-filter updates. The isolated WebKitGTK baseline
(`wvreq39p`, before indexing) serialized 336 per-file discussion snapshots; the
indexed build (`tlpquzxx`) serialized zero. Both recorded approximately 32 ms per
interaction using two animation frames, so this scenario demonstrates removed
serialization work, not a measured input-latency gain. Profiles are saved as
`discussion-profile.json` in the reported artifact directory. The same fixture
checks replies, edits, deletion and retained drafts across files and threads on
one line. The general Diff suite (`7pt_cst1`, 25 checks) and discussion suite
(`5c1atojg`, ten checks) also passed. All three acceptance runs left no cleanup
survivors. Behavioral tests cover stable revisions, renames, orphan transitions,
side-specific lookups and merged context-row order.

Use `--rendering-only` for a 42-file expanded comparison: it checks native
offscreen rendering skips, distant sidebar navigation and selectable patch text.
On 2026-11-16 this scenario and the general Diff suite passed on private X11
WebKitGTK (`9yctl2kl`, `giw1p9hk`), with no cleanup survivors. This establishes
rendering behavior, not a measured latency or CPU improvement. Native discussion
checks also passed (`kf53i86v`) with no cleanup survivors.

On 2026-11-16, `--syntax-only` passed six native WebKitGTK checks (`bibwgzwg`):
plain rendering before worker delivery, old/new syntax, live themes, cancellation
across two pending refreshes, reload and unchanged Git index. No cleanup survivors.

`mise exec -- node scripts/profile-diff-syntax.mjs` compares synchronous parsing
against the production worker using Node threads and a 5 ms timer. For twenty
400-line TypeScript patches, one run measured a maximum timer gap of 176 ms
synchronously versus 7 ms with the worker; completion took 171 ms versus 296 ms.
This isolates parser/transport work, including cold worker startup, and does not
measure WebKit rendering, input latency or total application CPU. The worker
client tests cover real-thread tokens, shared requests, cancellation, stale
replies, cache eviction, startup/crash fallback and timeout cleanup. General Diff (25 checks,
`9zgevz7z`) and 42-file rendering (five checks, `y0poza03`) also passed without
cleanup survivors.

Use `--syntax-only`, `--comments-only`, `--selection-only` or `--checkboxes-only`
for focused Diff scenarios. Appearance uses the native-validation build:

```bash
mise exec -- python scripts/check-appearance-native.py --backend wayland --surfaces
mise exec -- python scripts/check-appearance-native.py --backend xwayland --surfaces
```

Appearance fixtures use dummy authentication. Headless focus can return exit 2;
do not count unavailable focus checks as passes. Restore production frontend
assets after native-validation builds.

On 2026-11-08, global configuration appearance/language acceptance passed on a
private Wayland display (`wxhaphuj`): all six presets, retained terminal runtime/PID,
hidden output, editor draft/undo/redo, computed Files/Diff surfaces, YAML/form
roundtrips, live saved language changes and fresh-process YAML precedence over a
stale WebView cache. Cleanup reported zero survivors. Physical focus, long French
labels and localized CodeMirror search remain unverified.

## Manual checklist

1. Test shell controls, Unicode, multiline selection/paste and
   `scripts/terminal-probe.py` modes `unicode`, `flood`, `screen`. Exercise Codex
   editing, approvals, interrupts and resize without submitting unintended tasks.
2. Navigate, fold and reorder during output. Verify stable PIDs/screens/selection,
   immediate input focus and nonzero dimensions. Check literal arguments, explicit
   shell mode, environment and directory overrides separately.
3. Cancel, then confirm destructive closure. Verify sibling survival, cgroup
   cleanup and untouched working directories. Test missing executables/directories
   without recreating paths.
4. Reload during live, hidden and exited output. Check reply suppression, no live
   process relaunch, continuing output and overflow warnings. Reload does not
   restore terminal selection or scroll position.
5. Hide/reopen must retain PIDs. Quit/restart must create fresh PIDs only for
   previously running tabs. Check writer/socket ownership and saved configuration.
6. Test YAML errors atomically, editor draft/conflict guards, archive restore/purge,
   Note revisions and Diff selection/discussions. Metadata stores explicit
   environment overrides; terminal history remains separate from SQLite.

## Diagnostics

```bash
ONGLEET_DEBUG=1 mise exec -- npm run tauri -- dev
```

Enable diagnostics before launching; reopening an existing instance cannot change
its environment. See [crash investigation](USAGE.md#investigating-native-crashes)
for bounded log files and crash evidence.

## macOS port preparation (2026-11-07)

Linux frontend production build, system-boundary tests and 165 active Rust tests
passed (two Linux credential tests remain ignored by default). The Debian package
was rebuilt; its metadata and bundled executables were inspected, and its
extracted CLI/GUI help commands passed. These results
protect the common/Linux adaptations, not macOS desktop behavior.

A complete `cargo check --target aarch64-apple-darwin` was attempted on this Linux
host and stopped in `objc2-exception-helper`: the Apple compiler/SDK is missing.
An isolated ARM64 metadata-only harness at `/tmp/ongleet-darwin-typecheck` checked
the production Darwin paths, files, process, transport, kqueue, containment, PTY,
Security.framework, clipboard and input-monitor modules plus their native tests.
Its Tauri contract types/runtime signatures are placeholders and its URL type is
re-exported from `url`; it excludes `desktop.rs`, the actual application composition
and the common worker tests. It is not a complete application compilation, link,
execution or desktop validation.

All macOS execution, isolated keychain tests, Finder/Terminal acceptance,
WKWebView/Ghostty checks, full ARM64 build, signing verification and DMG production
are **not executed**. Follow [the macOS guide](MACOS.md) before qualification.

Rust formatting and formatting checks on changed frontend/documentation files
passed. The repository-wide Prettier check still reports four untouched files:
`.playwright-mcp/page-2026-10-27T20-35-19-474Z.yml`, `docs/PLUGINS.md`,
`src-tauri/linux/Ongleet.desktop.hbs` and `src/native-validation.ts`.

## Windows backend validation (2026-11-08)

The shared contracts now delegate explicit shell commands, Codex hook quoting,
atomic replacement and directory synchronization to native services. Containment
strength and post-exit output-drain deadlines are independent capabilities.
The boundary checker recognizes Windows native imports and the reserved private
Windows backend directory.

On Linux, the production frontend build, boundary checker tests and 174 active
Rust tests across all targets passed. Two native credential tests remained
ignored. New real-file checks cover first installation, replacement and failed
commit retention; real shell checks cover literal Unicode and metacharacters.
A real-PTY worker test confirms strict containment can coexist with bounded
post-exit drainage. An initial sandbox run rejected socket credentials; a native
rerun passed. One native run observed an existing watch-test startup race; the
subsequent complete run passed without changing the watcher.

The complete Tauri backend compiles on the hosted Windows x64 runner. At
`b1746c3`, all 187 Windows Rust tests passed. Native scenarios cover ConPTY
Unicode/resize, blocked I/O cancellation and saturated-output teardown, assignment
refusal before execution, owner-death descendant cleanup, detached applications,
executable/shim argument quoting and image-replacement guards, authenticated pipe
half-close/deadlines/bounds, file replacement/watches and DPAPI persistence,
attribute isolation, replacement/deletion, corruption and the 64 KiB limit.
Editor revision/format checks and legacy directory migrations also passed. The
metadata writer lease follows directory identity without holding a child file open.

The native Windows Codex subprocess fixture passed with Unicode/quoted deployment
paths, literal shell metacharacters, a 3 MiB hook event, conversation recording,
resume, fresh launch and bounded restart. Linux and macOS jobs passed in that run.
The workflow additionally requires a bundled release build, staged executable
smoke checks and ZIP upload; inspect the completed [Tests workflow](https://github.com/ongleet/ongleet/actions/workflows/tests.yml)
for the result at the deployed commit. Windows 11 physical desktop behavior is
untested; see [the acceptance checklist](WINDOWS.md).

## Inherited plugin settings (2026-11-09)

The production frontend/backend builds, 178 active Rust tests (two native
credential tests ignored), 22 PR behavior tests, plugin boundaries and i18n
checks passed. New Rust checks cover real-file global settings persistence,
sibling retention, stale/oversized-write rejection, corrupt-file preservation,
and nullable local configuration reset. The full Rust suite needed execution
outside the sandbox because its Unix socket peer-identity fixture is restricted
inside it.

Private Weston Wayland/WebKitGTK acceptance passed in
`/tmp/ongleet-settings-native-nnslsn3o/report.json`, using two projects, multiple
Files/PR tabs, fixture GitHub HTTP and a real temporary Secret Service on a
private D-Bus session. It verified global/session/tab inheritance, sorting,
hidden files, stale revisions, reset to inheritance, scoped account isolation,
local account selection, return from a local PR without altering the session
association, and Quit/restart persistence. The final run had no cleanup survivors.
Screenshots confirm shared settings and local PR controls, including 16-pixel
checkboxes. Production frontend assets and the bundled debug GUI were restored.

Reproduce after building native-validation assets and copying the GUI/CLI as
above:

```bash
dbus-run-session -- python3 scripts/check-plugin-settings-native.py \
  --application /path/to/copied/ongleet-gui
```

This does not validate live GitHub permissions/rate limits, physical keyboard
focus, XWayland, macOS or Windows behavior for these new settings.

## Diff sidebar reveal (2026-11-10)

A private Xvfb/WebKitGTK run of `check-diff-native.py` passed sidebar row reveal
in both directions, collapsed-ancestor expansion, unchanged viewer scroll,
sticky headers, tab/session navigation and refresh anchoring. The long-line
fixture now explicitly selects `hello.txt` rather than the first folder-sorted
file. The run later timed out waiting for the invalid-reference alert; the
complete native suite did not pass. Production build and Diff engine checks
passed. The 180 ms sidebar auto-scroll debounce and paint containment still need
a desktop scrolling/profile comparison; navigation checks do not establish
performance improvement.

## On-demand terminals (2026-11-10)

With the production frontend embedded in the debug GUI, a private Xvfb/WebKitGTK
run passed six on-demand checks: no initial emulator/process for a hidden lazy
tab; discovery/invalid arguments do not wake it; concurrent API input starts one
PTY without selecting it or interleaving messages; WebView reload reattaches a
live hidden PTY; closed tabs reject wake-up; first visibility starts a deferred
terminal; immediate API calls after tab creation survive listener installation
races. The fixture reported zero cleanup survivors at
`/tmp/ongleet-diff-native-d4q2ufrr/report.json`.

```bash
mise exec -- /usr/bin/python3 scripts/check-diff-native.py --demand-only \
  --application src-tauri/target/debug/ongleet-gui \
  --cli src-tauri/target/debug/ongleet --driver /usr/bin/WebKitWebDriver
```

Rust checks cover wake reservation limits, attachment binding, close/reload
cancellation, schema validation and persistence without restoring runtime state.
The full Rust suite passed with two existing ignored tests; the added
on-demand persistence check also passed separately. Frontend build, i18n,
terminal reuse/history/input checks passed. This does not certify physical
Wayland input, macOS/Windows startup or performance across many deferred tabs.

## Diff sidebar automatic reveal disabled (2026-11-10)

Profile `localhost-recording-10.json` still sampled the native sidebar `scrollTo`
operation heavily despite the debounce. Automatic reveal is now disabled;
selection highlighting and explicit filename navigation remain. A private
Xvfb/WebKitGTK `check-diff-native.py --navigation-only` run passed 11 checks,
including highlighting in both directions without moving the sidebar or opening
folders, sticky headers, tab/session navigation, refresh anchoring and wrapping.
Artifact: `/tmp/ongleet-diff-native-zrmdt41l/report.json`; zero cleanup survivors.
Frontend build and Diff checks passed. Desktop scrolling performance remains to
be confirmed; this focused run does not certify the entire Diff suite.

## Unified close and Quit (2026-11-10)

The title-bar cross, application Quit and native window-manager close use the
same confirmation, plugin flush and immediate shutdown path. The hidden-window
timer and `close_after_delay` command have been removed. Cancelling preserves the
window and running terminals; confirming cleans up the contained process tree
before exiting. Geometry and restart eligibility retain the existing Quit path.

A private Xvfb/WebKitGTK run of `check-window-close.py` passed eight checks,
including equal confirmation text, cancellation, fresh-process restoration,
immediate exit through all three entry points, detached-child cleanup and shell
launcher detachment. Report: `/tmp/ongleet-window-close-i363vr68/report.json`;
no forced cleanup and no surviving PIDs. The full Rust suite passed with two
existing ignored tests; frontend build and i18n checks passed. Mixed-plugin
lifecycle and branding harnesses were updated but not rerun in full. Physical
Wayland and macOS/Windows close behavior remain untested for this change.

Build the bundled GUI after Rust tests and before native checks: a test build
can replace the target executable with one expecting a development server.

## Render diagnostic activation (2026-11-11)

The installed GUI had `ONGLEET_DEBUG=1`, but Diff lacked the SDK `env` capability,
so its environment read was rejected and a swallowed error disabled logging.
That declaration is now present; initialization errors warn, and committed-render
tracking includes App and SessionPane. Profile 12 contains scrolling, no keyboard
or input events; its remaining React/terminal work does not establish the cause
of textarea latency.

A private WebKitGTK `check-diff-native.py --render-logs-only` run verified the
actual SDK gate, enabled marker, textarea input events, Composer/Diff/parent
render records and absence of typed marker text/prop values in the output.
Report: `/tmp/ongleet-diff-native-8a_brpq1/report.json`. Build and Diff checks
passed. These logs provide attribution data; they do not certify a performance
fix or native typing latency.

## OSC compatibility (2026-11-11)

The pinned Ghostty engine rejected OSC 10/11 color queries without replies and
logged unsupported VTE shell (666) and Codex program-status (7501) notifications.
A bounded frontend adapter now answers the exact `10;?` and `11;?` queries,
consumes those notifications, and preserves other terminal bytes and warnings.
Engine checks cover every two-chunk split, byte-wise UTF-8/control input, BEL/ST,
current colors, cancellation, string isolation, unknown warnings and overflow.

Three private X11 WebKitGTK checks passed via `scripts/check-diff-native.py
--osc-only`: exact replies through a real PTY without known warnings, hidden-tab
replies, and WebView reattachment without duplicate historical replies. Report:
`/tmp/ongleet-diff-native-orj9ool_/report.json`; no cleanup survivors. The frontend
build, terminal-input suite and WASM suite passed. These checks do not measure
Diff typing performance or certify other OSC color operations/physical Wayland.

## Diff component split (2026-11-16)

The Diff tab now composes UI from `components/` and retains its comparison,
discussion, scroll and interaction state in `hooks/`. Production frontend/native
builds, Prettier, Diff model checks and localization checks pass.

Private Xvfb/WebKitGTK navigation passed 11 checks, including sidebar resizing,
tab/session navigation, refresh anchoring and retained unchanged patch DOM.
Discussion acceptance passed 10 checks, including inline UI creation, CLI replies,
stale revision rejection, acknowledged PTY delivery, persistence and cleanup.
Reports: `/tmp/ongleet-diff-native-_ctvaam6/report.json` and
`/tmp/ongleet-diff-native-d1prvsz9/report.json`; both report zero cleanup survivors.
The harness now explicitly opens folders before testing collapse and uses a
short-line fixture for compact discussion-row checks; general checks retain
the long-line wrapping fixture.

Follow-up fixture repairs select refs mode before entering an invalid revision,
verify that restart restores the last successful branch configuration, and open
Appearance through Configure before saving a theme draft. An unsaved theme must
leave the rendered syntax unchanged; saving updates colors and survives reload.
The general Diff run now passes all 25 checks, including stale-result retention,
restart, native Git cancellation/reaping and sibling PTY preservation. Syntax
acceptance passes all four checks, including theme persistence and unchanged Git
index contents. Reports: `/tmp/ongleet-diff-native-8_ilsb9n/report.json` and
`/tmp/ongleet-diff-native-s2dxs85f/report.json`; both report zero cleanup survivors.
These results resolve the earlier invalid-reference and Appearance-selector
failures. They do not establish live desktop performance, physical input
acceptance, or a pass of every optional native scenario.

## Codex counted activity summary (2026-11-19)

An isolated Xvfb/WebKitGTK run of `scripts/check-codex-activity.py` passed
with real wrapper processes, hook commands and the private control socket.
It covers simultaneous question/work states, two working then two idle tabs,
restart rejection of stale hooks, reload, closing one tab, stopped counts and
removing the summary after the last tab closes. The Codex executable is a local
fixture; this does not certify live Codex hook delivery or physical Wayland hover.
Rendered counters and the mixed-state screenshot were also checked.
Artifacts: `/tmp/ong-codex-activity-1bt7qwlg`.

Frontend build, i18n and all 15 session/project/tag Rust tests passed. The broader
GUI Rust suite had 138 passing tests, two ignored and one existing archive
fixture failure (`duplicate column name: description`).

## Agent queue validation (2026-11-19)

`npm run check:selection-send` covers captured payload bounds, the last idle
preflight, FIFO ordering, one work/idle cycle per acknowledged write, independent
agents/sessions, editing/removal, explicit sends, uncertain writes, persisted
restart pauses, storage failures/limits and sender handoff. Diff and Notes model
checks also pass.

An isolated Chromium fixture exercised the shared selector and panel: Files and
Notes displayed the same two-message queue, editing paused delivery and propagated
the changed payload to both views, resuming sent the edited first message, repeated
idle notifications held the second, and a work/idle cycle sent the second. The
other recipient remained independent. This used fake activity and write adapters;
it does not validate native WebKitGTK controls, live Codex hook timing, or native
restart/closure behavior. Those acceptance checks remain open.

## Two tab groups (2026-11-19)

The isolated Xvfb/WebKitGTK lifecycle run with `--split` passed twelve checks:
`/tmp/terminal-lifecycle-validation-8mtyfm_0/report.json`. Split-specific evidence
covers context-menu division, two visible terminal panels, retained panel identity,
orientation changes, moving the last group tab, explicit joining, keyboard divider
resizing, right-edge drag-event creation, bottom-edge preview and cancelled drag.
These are browser-dispatched drag events, not physical pointer dragging. The run
also checks Quit, cancellation, native close, single-instance activation, history
and restart. Cleanup reported no surviving processes.

Rust tests cover selection independence, SQLite layout restoration, invalid
layout rejection and new tabs following the active group without durable storage.
The full host run passed 193 tests with two ignored and one excluded pre-existing
archive fixture failure: `restores_legacy_codex_archive_with_new_wrapper_and_original_association`
reports `duplicate column name: description`. Frontend build, formatting, i18n,
terminal reuse and rendering checks passed. Physical Wayland dragging, pointer
resizing and editor draft preservation during group moves remain unverified.

Reproduce with native-validation assets and a bundled GUI, then run:

```bash
mise exec -- xvfb-run -a python3 scripts/check-lifecycle.py --split --driver /usr/bin/WebKitWebDriver --application "$PWD/src-tauri/target/debug/ongleet-gui"
```

Run the bundled GUI build after Cargo tests: tests can replace the GUI executable
with a development binary that expects a Vite server.

## Workspace/runtime separation (2026-12-04)

The item 4 ownership refactor passed 243 Rust tests with `--test-threads=1`,
including real PTY rollback/cleanup tests and five new boundary tests. Three
existing ignored tests remain ignored; the known legacy archive fixture failure
(`duplicate column name: description`) remains excluded. Parallel runs exposed
an intermittent extra-event assertion in
`watches_replacements_and_recreation_without_reporting_siblings`; its isolated
retry and the full sequential suite passed.

Native WebKitGTK lifecycle validation passed all 15 scenarios with `--split`:
`/tmp/terminal-lifecycle-validation-h01uoohj/report.json`. Private Wayland settings,
scoped PR credentials and Quit/restart validation passed all four scenarios:
`/tmp/ongleet-settings-native-29n_pric/report.json`. Both report no surviving test
processes. Frontend build, SDK settings/refresh queue and terminal history/reuse
checks passed. This evidence covers the refactor's exercised paths; the wider
platform and physical-input gates remain open.

## Terminal migration baseline (2026-12-18)

Local annotated tag `pre-server-terminal-emulation` points to c39ea56.
The standalone fixture starts a new WebKitGTK session under Xvfb, waits
for a marker after 256 KiB via CLI, then types a 30-character burst and
Enter. Times include WebDriver, process startup and polling. These are
single runs with existing release binaries, without embedded revision
verification. CPU and maximum RSS come from separate GNU time runs of
the entire fixture.

| Transport          | Reconnect to marker | Burst to file | User/system seconds | Max RSS KiB |
| ------------------ | ------------------: | ------------: | ------------------: | ----------: |
| Unix socket        |             2244 ms |         58 ms |           1.89/0.64 |      193368 |
| Isolated SSH relay |             1820 ms |         59 ms |           1.74/0.57 |      193796 |

These measurements cannot establish key-to-paint latency or a regression
threshold. Repeat with controlled RTT and matching builds before rollout.

With the optional native VT build, append `--native-vt` to each standalone
Xvfb command above. The fixture gates 100 MiB on detach, checks the marker
through headless CLI wait and state, then checks the reattached WebKit
buffer and ordered keyboard burst. Initial Linux runs reached the marker
at 94.7 and 96.8 MiB/s and reconnected in 710 and 699 ms (local and
isolated SSH respectively). Output ran on the server while disconnected.
The workload differs from the baseline.

Append `--rtt 20`, `--rtt 50`, `--rtt 100` or `--rtt 200` to the
standalone fixture for a private full-duplex Unix relay with half the
requested delay in each direction. Requires Python 3.11+. The relay
bounds its queues and preserves pipelining. It does not simulate loss.
Single concurrent Linux runs with binary output and native VT produced
the following observations. The burst includes Enter and file polling.

| Added RTT (ms) | Reconnect (ms) | Keyboard burst (ms) |
| -------------: | -------------: | ------------------: |
|              0 |            613 |                  59 |
|             20 |            903 |                 111 |
|             50 |           1187 |                 160 |
|            100 |           1813 |                 309 |
|            200 |           3100 |                 565 |

A separate Linux host test used a temporary user systemd scope, an
isolated workspace and native OpenSSH Unix socket forwarding. An
ordinary SSH session failed to launch the confined PTY. In the user
scope the server preserved the PID across a 100 MiB detached stream,
returned the marker through CLI wait and state, restored the connected
WebKitGTK buffer and accepted the ordered burst. The 8.0 s reconnect
measurement includes several independent SSH logins for assertions.
The existing live service was left running.

## Keyboard to Canvas comparison (2026-12-18)

Run `xvfb-run -a python3 scripts/check-server-native.py --compare --native-vt --rtt 50`.
Omit `--native-vt` for the legacy engine or `--rtt 50` for local Unix IPC.
The disposable PTY program echoes one byte at a time in raw mode. WebDriver
sends three series of 30 distinct characters at 30/s. The fixture checks
the bytes received after every series. In the isolated WebView it times
each keydown through the first matching Canvas fillText call. This excludes
compositor presentation and keyboard hardware. No predictive text is used.

Median / p95 in milliseconds, 90 samples per cell. The baseline uses
c91f153. Both versions use binary PTY output and the WASM renderer.
The final version pipelines input and schedules a frame for each of up
to eight outstanding short echoes. The OVH run used separate disposable
workspaces on one server via OpenSSH Unix forwarding and the same echo
program. The two versions ran sequentially, so network variation remains
a source of uncertainty.

| Path       | Legacy before | Legacy after | Native before | Native after |
| ---------- | ------------: | -----------: | ------------: | -----------: |
| Local      |     11.5 / 19 |      12 / 19 |       13 / 20 |      11 / 18 |
| 20 ms RTT  |       32 / 41 |      31 / 40 |       33 / 41 |      30 / 40 |
| 50 ms RTT  |    87.5 / 115 |      62 / 70 |      88 / 117 |      62 / 71 |
| 100 ms RTT |   160.5 / 208 |    113 / 120 |   161.5 / 214 |    114 / 121 |
| 200 ms RTT |   307.5 / 402 |    212 / 220 |   309.5 / 405 |    212 / 220 |
| OVH        |             — |            — |      82 / 107 |      55 / 64 |

With only the input change, native p95 at 200 ms was 242 ms. Scheduling
the remaining responses independently brought it to 220 ms. Both mixed
client/server version pairs passed the isolated SSH recovery fixture with
100 MiB of detached output. The real OVH timing test covers simple echo.
Interactive agent redraws, alternate screens and macOS/Windows remain
separate validation targets.

### Adaptive predictive echo (Linux, 2026-12-18)

Run `xvfb-run -a python3 scripts/check-server-native.py --native-vt --predictive --rtt 50`
with release binaries. The isolated WebKitGTK fixture checks default-off,
cancellation, opt-in and reload, then types three series of 30 keys at 30/s.
It times keydown to the first Canvas text draw and the confirmed draw
within the same run. This excludes hardware input and compositor latency.
The OVH trial used a separate instance through SSH with no simulated delay.

| Connection | First draw median / p95 (ms) | Confirmed median / p95 (ms) | Previews | Preview median / p95 (ms) |
| ---------- | ---------------------------: | --------------------------: | -------: | ------------------------: |
| Local      |                      12 / 19 |                     12 / 19 |        0 |                         — |
| 50 ms RTT  |                       8 / 65 |                     62 / 70 |       78 |                    8 / 14 |
| 100 ms RTT |                     11 / 118 |                   114 / 120 |       81 |                   10 / 53 |
| 200 ms RTT |                     11 / 212 |                   212 / 221 |       81 |                  10 / 144 |
| OVH        |                     9.5 / 61 |                     56 / 64 |       81 |                    9 / 17 |

Observation delays the first characters of each series. Keys already in
flight when confidence reaches three can miss the 33 ms preview p95 goal
at high RTT. At 50 and 100 ms the fixture also held an unconfirmed key,
verified its absence from CLI state, displayed different output and checked
that the overlay cleared. A canonical no-echo fixture suppressed previews
even when the test application painted matching characters itself.

Separate isolated WebKitGTK trials with 50 ms simulated RTT typed 20
lowercase characters without submitting them. Bash previewed 17 and a
directly launched Codex composer previewed 16 on its alternate screen.
Both final input lines matched. This does not cover multiline editing,
agent suggestions or agent restoration. Claude did not reach a verified
input prompt. Zsh, macOS and Windows still need interactive validation.

### Deletion under latency (Linux, 2026-12-18)

With 100 ms simulated RTT, an isolated Bash trial typed 20 letters, sent
12 Backspaces in one WebDriver action and checked the eight remaining
letters with the CLI before typing two replacements. The previous client
took 1,472 ms to observe the shortened line. The first run with pipelined
edits took 571 ms, with a provisional Canvas erase at 18 ms. A separate
Codex trial showed the full provisional erase at 19 ms and the shortened
line at 574 ms. CLI polling includes its own scheduling overhead. These
are single trials, not percentiles or measurements on OVH.

The automated predictive fixture also withholds the PTY response to 12
Backspaces. It checks the overlay while the CLI still sees the original
line, then confirms all edits in one redraw. Passed at 100 and 200 ms RTT.

With navigation also pipelined, the Bash trial appended two replacement
letters, moved left eight times and issued six forward Deletes. The final
line matched and the last three Deletes were previewed after observation.

### Reattachment with fragmented output (Linux, 2026-12-18)

Run `xvfb-run -a python3 scripts/check-server-native.py --native-vt --fragmented --rtt 100`.
The PTY writes 400 lines at 5 ms intervals while detached. With 100 ms
simulated RTT, reconnecting from desktop launch through the CLI marker and
WebView readiness took 7,043 ms before journal batching and 1,847 ms after
in individual trials. The separate `--native-vt --ssh` test recovered the
same process after 100 MiB of detached output and accepted new input.
The pinned renderer test verifies no intermediate paints across 400 writes
and a complete redraw on release. These checks do not time the compositor
or establish performance on OVH, Windows or macOS.

## Firefox over SSH, 2026-12-18

The [web acceptance test](SERVER.md#web-validation) uses a separate Linux
workspace. It checks Host, Origin, a reused link, an invalid WebSocket grant,
a competing attachment, binary output, PTY input, refusal of shutdown, and
socket cleanup with a surviving process. Firefox 161 headless opened the
visible local terminal in 594 ms and reloaded it in 636 ms.

For the remote sample, an isolated OVH service wrote 100 MiB while detached
and opened Bash. Firefox used an OpenSSH loopback forward to the web socket.
Tauri under Xvfb forwarded the private desktop socket to the same PTY. With
adaptive echo enabled, WebDriver delivered 30 distinct printable keys to each
client. The server screen contained the exact sample after each run. The
instrumentation in `scripts/web_firefox.py` times the first matching Canvas
draw call and the first matching draw on the main terminal canvas.

| Client      | Keys/s | Previewed | First draw median | First draw p95 | Main canvas median |
| ----------- | -----: | --------: | ----------------: | -------------: | -----------------: |
| Firefox 161 |   30.3 |     25/30 |           13.5 ms |       32.75 ms |            73.5 ms |
| Tauri       |   30.0 |     28/30 |           10.0 ms |       15.55 ms |            73.0 ms |

Firefox navigation took 2.256 s including selecting the session and 1.490 s
on reload. Timing ends at a visible ready canvas. The 0.5 ms difference in
main canvas medians includes scheduling and rendering. This sample cannot
isolate transport overhead or certify sustained throughput, Codex behavior,
or physical display latency. The production smoke test only started and
closed the gateway, leaving the active server and workspace untouched.
