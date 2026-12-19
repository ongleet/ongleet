# Bundled frontend plugins and SDK

Plugins are trusted bundled React/TypeScript, HTML and CSS. Rust owns PTYs,
containment, metadata and native services. Each open tab has one SDK attachment;
hiding retains it. Closing, archiving, reloading or quitting cancels subprocess
and HTTP jobs and waits for cleanup. Reload reattaches existing PTYs.

Each plugin lives under `src/plugins/<plugin-id>/`, with `manifest.json` at its
root, TypeScript/TSX files in `src/`, and styles and images in `assets/` when
needed. Add `src/entrypoint.tsx` and point the manifest at it. Vite discovers both;
Rust discovers the same manifest without running JavaScript. No Rust provider or
registration edit is required. Keep IDs and configuration versions stable.
Unsupported plugins keep opaque configuration and data.

A manifest declares `id`, `label`, `icon` (`assets/icon.svg`, required), `configVersion`, `sdkVersion` (currently `1`), `entrypoint` (`src/entrypoint.tsx`, relative to the manifest), `defaults`, `configSchema`, `capabilities` and discovery `examples`. Include a short `description` for the plugin and each configuration field so agents can understand their purpose through `ongleet --json tab types`. Configuration schemas support objects, arrays, scalar types, nullable type lists, unknown-field rejection, nested property schemas, `absolutePath` and `maxBytes`.

Provide a distinct 24×24 SVG pictogram using `currentColor` in `assets/icon.svg`. The host shows it in tabs and the add-tab menu; the build rejects missing icons.

Declare `contextDefaults: {"folder":"session.directory"}` for a folder initialized from the session directory. PTY plugins declare `runtime: "pty"`; core launch validation still applies. Configuration, runtime compatibility and plugin data have separate versions.

The entrypoint exports `Content`, `ConfigurationEditor`, `toDraft`, `fromDraft` and optionally `beforeQuit`. Content receives its tab/session and visibility through host props. Call `useSdk()` from `src/sdk`; pass that SDK to retained non-React controllers. Importing Tauri packages or SDK transport internals from plugins is rejected by `npm run check:plugins`.

The bundled [SDK example](../src/plugins/sdk-example/src/entrypoint.tsx) lists a directory, runs an executable with literal arguments and increments a persisted tab counter. Add an action with `kind: sdk-example` and `config: {}` to try it. The example needs no plugin-specific Rust code.

## Public SDK services

### Session tags

`session.listTags()`, `session.addTag(tag)`, `session.removeTag(name)`: independent session tag operations, returning the calling session’s visible tags in descending priority order. `SessionTag` has `{name: string, background?: string, dot?: string, priority?: number, indicators?: {label: string, color: string, count: number, members: string[]}[]}`. Requires `storage`. Up to 16 tags; unique case-insensitive trimmed names of 1–40 characters without controls.

Indicators display counted color dots after the name; their labels and member names appear on hover. Up to 16 indicators per tag, positive counts, labels of 1–80 characters without controls, and up to 64 member names of at most 1024 bytes each. Indicator colors use `#RRGGBB`. The reserved `Codex` display is calculated from open tabs and cannot be overridden by manual tags.

Background and dot are independently optional `#RRGGBB` colors. Priority defaults to 0, accepts signed 32-bit integers, and sorts higher values first with stable ties. Adding an existing name replaces its style/priority while preserving siblings; removing an absent name succeeds. All mutations are atomic in Rust and share CLI validation/persistence.

Use `storage.subscribe` to observe changes. Tags persist in `ongleet.session-tags` and survive archival/restoration; legacy `color` values load as dots. The `Codex` activity tag is an ordinary member of this list, managed through the same operations. Bulk replacement is not exposed.

### Tab-owned tags

`tab.setTag(key, tag)` and `tab.removeTag(key)` manage tags owned by the calling open tab;
`tag` uses the same `SessionTag` format and validation. Keys contain 1–128 bytes without
controls. A stable key replaces the previous tag even when its display name changes.
Each tab allows 16 tags; names may coincide with tags from other owners. Both methods
require `storage` and return the combined visible session tags, sorted by priority.

The host stores these tags in the tab's `ongleet.tab-tags` namespace and includes them
in sidebar snapshots alongside independent session tags. Closing through the UI or CLI
clears the tab's tags in Rust and rejects late attachment writes. Hiding, detaching or
reloading the frontend does not clear them. Independent session tag operations never
modify tab-owned tags. Existing tags remain independent; ownership is never inferred
from a display name. Diff publishes its file count with the `diff-status` key.

### Tab title

`tab.setTitle(title: string | null)`: updates only the calling tab’s display title synchronously. Titles allow at most 256 UTF-16 code units, trimmed, and stripped of control characters. `null` or blank text restores the configured name. The host caches the last title of each open tab in browser localStorage, scoped by session and tab ID. Titles survive hiding, detachment and app restarts, including before lazy plugin attachment. A plugin can replace or explicitly clear its cached title when it attaches. Closing a tab clears its cached title; saved action/tab names remain unchanged. If browser storage is unavailable, live titles still work in memory.

Terminal reads standard OSC 0/2 shell titles from the bounded byte stream, including fragmented UTF-8 and BEL/ST terminators; shells must emit these sequences to advertise their current directory or command. No shell startup files are changed; Files uses the open file’s basename.

### Filesystem

`fs.searchFiles({folder, query, showHidden})` recursively matches case-insensitive literal substrings anywhere in relative file paths. It requires `fs`, skips symlinks, and returns `{matches: [{path, relativePath}], truncated, skipped}`. Searches cap at 500 results, 128 KiB of result paths, 100,000 scanned entries, depth 64 and two seconds between filesystem calls. Hidden entries follow `showHidden`; file contents are never read. Searches run outside the registry lock and participate in attachment job cancellation. Inaccessible entries are counted in `skipped`; limits set `truncated`.

`fs.deleteFile(path)` permanently removes an absolute file path (or the named symbolic link), rejects directories, and requires the `fs` capability. The Files UI confirms deletion, discards the current draft, closes the file and refreshes the explorer.

`fs.readImage(path)` returns regular-file bytes with an 8 MiB limit for image previews.

`fs.list`, `fs.readText`, `fs.saveText`, `fs.watchText`: bounded scans/text and revision-checked atomic saves. Unsupported text returns `null`, allowing a plugin to choose an external opener. Plugin configuration updates are explicit. `watchText(path, changed)` returns an unsubscribe function and watches the parent directory with Linux inotify, filtering the basename so atomic replacements remain observable.

One watch per attachment/tab, 128 globally; events coalesce until `readText` acknowledges before reading. Queue overflow requests a fresh read. Detach, close, session removal and Quit stop and join watchers; subscribers may stop sooner. Network filesystem remote writes and mmap writes are outside inotify coverage; moving/deleting the parent directory invalidates the watch and requires reopening the editor.

### Launch environment

`env.get(name)`: read-only access to the native app’s launch environment; requires `env`. Returns a UTF-8 string (including empty strings), or `null` for an unset variable. All variable names are available to declaring trusted plugins; no variable whitelist is enforced yet. Names are bounded to 1–1024 bytes without NUL or `=`, and values to 64 KiB.

Non-UTF-8 values fail explicitly. Values are returned to JavaScript without logging or persistence. This reads the app process environment, not a tab’s shell environment.

### Credentials

`credentials.get(key)`, `set(key, value)`, `delete(key)`: Linux Secret Service records scoped to the plugin ID derived from the calling tab; requires `credentials`. Keys are 1–128 bytes without controls; values are UTF-8 strings up to 64 KiB. Missing keys return `null`. Each operation opens a fresh encrypted Secret Service session; locked/unavailable storage fails without unlocking prompts or a plaintext fallback.

Records belong to the plugin across tabs/projects/restarts and are excluded from SQLite, namespaces, configuration and archives. Tokens are returned to trusted JavaScript; this is not a plugin sandbox.

### HTTP

`http.request({url, method, headers?, body?, signal?})`: generic Rust reqwest transport; requires `http`. Returns `{status, headers, body}` with lowercase header names and UTF-8 text. HTTPS with normal certificate validation only; no redirects or URL credentials. Twenty-second total timeout, 64 KiB body, 64 KiB headers, 8 KiB URL, 512 KiB response, four concurrent requests per attachment/tab and 32 globally.

Abort, detach, close and Quit cancel active transport. Native I/O runs outside registry locks. Credentials, HTTP headers and bodies are never logged. HTTP status errors remain responses for plugin-specific handling.

### Subprocesses

`process.run`, `process.cancel`: literal executable/arguments, explicit environment overrides, optional absolute cwd, exit code/stdout/stderr. One active job per tab, 32 globally; callers may lower the 20-second timeout and 512 KiB per-stream output ceilings. Requests are bounded to 64 KiB. Cancellation completes after child cleanup. Detached external application actions remain separate.

### PTYs

`pty.connect`, `acknowledge`, `input`, `sendText`, `resize`, `status`, `history`, `saveHistory`, `close`: native ownership and raw bytes with replay and backpressure. `sendText(runtimeId, text, { enter?: boolean })` encodes literal UTF-8 and optionally appends CR; the default sends no Enter. Both input methods allow at most 8 KiB per call, including Enter.

Embedded newlines/control characters are sent verbatim and can execute commands. Calls acknowledge writes, not command completion; avoid automatic retries after ambiguous errors. The SDK targets only the calling tab’s runtime. `connect` also delivers an `exit` control event with the exit code, independently of data ACKs and EOF; reattachment repeats the exited state.

Query `status` at connection and exit to reconcile restart eligibility and session tags, rather than polling. Always acknowledge after the terminal engine consumes output. Receipt alone never ACKs. Native adapters validate tab, frontend attachment and runtime ownership.

### Storage

`storage.read`, `replace`, `configure`, `subscribe`: versioned session/tab JSON namespaces scoped to the calling plugin ID, explicit configuration patches and change notifications. A missing namespace has revision zero. Replacement supplies the expected revision and an application-defined data version; conflicts require reloading and merging. Combined namespace data per session or tab allows at most 64 KiB, including envelopes. The host disposes subscriptions on detachment; callers may unsubscribe sooner. Mutable data stays separate from action configuration.

### Desktop

`desktop.readText`, `writeText`, `clipboard`, `selectPath`, `openFile`, `openUrl`: native clipboard, file selection and external opening. Terminal clipboard distinguishes images from text for Codex paste behavior. `clipboard(selection)` and `writeText(text, selection)` accept an optional `"clipboard" | "primary"` selection, defaulting to `"clipboard"`. Primary reads are text-only; primary writes and terminal text reads allow at most 65,500 UTF-8 bytes and GTK requests time out after three seconds.

Errors are `SdkError` objects with readable messages and stable `code` values: `revision_conflict`, `busy`, `cancelled`, `timeout`, `limit_exceeded`, `unavailable`, `capability_unavailable`, or `operation_failed`. Feature-specific parsing, arguments, polling and messages belong in JavaScript. A failed refresh can retain its last successful result.

For a new native capability, implement a reusable service under `src-tauri/src/core/`, add a typed native adapter and public SDK method, and validate ownership/capability/limits there. Extend manifest capabilities and test the actual native serialization and disposal path. Do not expose raw invocation, native command names, shell interpolation or another Rust plugin provider.

Schema 7 adds session/tab namespace JSON and transactionally migrates the legacy PR association into the `pull-request` session namespace. CLI PR input validation and `pullRequest` response fields remain compatibility adapters. Archive version 2 includes namespaces; the version-1 decoder migrates legacy associations while retaining IDs, selections and opaque plugin data. Archives keep their existing 30-day policy.

Run `mise exec -- npm run check:plugins`, the frontend build and Rust suite. Native validation mode also exposes an SDK probe bridge used by the mixed-plugin harness; production bundles omit it. See [native validation](VALIDATION.md) for isolated WebKitGTK commands and remaining manual acceptance.

## Note

Add a **Note** through **Custom tab…** or an action with `kind: note` and
`config: {}`. Each tab contains a notebook for session TODOs or agent memory,
saved automatically to the local SQLite plugin namespace. A first note named
**Note 1** is created automatically. Select notes or choose **Add note** in the
left sidebar. Edit **Name**, then press Enter or leave the field to rename a note.
Names, contents and the selected note survive restart. Existing single-note tabs
migrate automatically, preserving their text as the first note.
Notes do not create project Markdown files. Notes survive tab closure, restart and session archive/restore; permanently deleting the archive removes
them. The existing 30-day archive retention policy applies.

The editor displays save failures and retains pending text for retry. **Discard
edits and reload** explicitly abandons pending edits and loads the saved version. Each note allows at most 24 KiB UTF-8; the entire notebook allows at most 100 notes
and 48 KiB encoded JSON.

Names are nonblank, at most 128 UTF-8 bytes, without
control characters. State includes note IDs and names, `selectedNoteId`, current
text, notebook revision, loading/saving status, dirty flag and errors. Pass
`--args '{"noteId":"NOTE_ID"}'` to read another note without selecting it. Read state and wait until it is not stale before replacing text:

```bash
ongleet tab state 42 --json
ongleet tab invoke 42 set-text --args '{"revision":1,"text":"# TODO\n\n- [ ] Review changes\n"}' --json
```

`set-text` replaces the selected note, or an explicit `noteId`, and acknowledges
persistence with `{revision, noteId}`. The revision belongs to the whole notebook.
`create-note` takes `{revision, name}` and selects the new empty note;
`rename-note` takes `{revision, noteId, name}`; `select-note` takes
`{revision, noteId}`. All actions persist before returning and use the same UI
mutations. `delete-note` takes `{revision, noteId}` and returns the deleted
note ID. Deleting the selected note selects a neighbor; deleting the last note
leaves an empty notebook (`selectedNoteId` and text are empty). The sidebar's
cross button asks for confirmation before deleting.

```bash
ongleet tab invoke 42 delete-note --args '{"revision":2,"noteId":"NOTE_ID"}' --json
```

```ts
await sdk.tabs.invoke(42, 'delete-note', { revision: 2, noteId: 'NOTE_ID' });
```

They reject stale revisions and pending UI edits. Hidden open tabs remain
callable; closed or archived tabs must be reopened first. Actions follow the
standard cancellation and ambiguous-timeout contract; never retry automatically. Run `mise exec -- npm run check:note` for autosave and concurrency checks.

The Note toolbar can send the current selection, or the entire note when no text
is selected, to a receiving tab in the same session. The dialog accepts a comment
or question. Sending first saves the notebook and rejects changed note content
since capture. Messages include stable tab/note IDs and instructions to read the
current state and use revision-checked `set-text`. Large excerpts are truncated
within the terminal input limit; the agent can read the complete note by ID.

## Meeting room

Add a **Meeting room** through **Custom tab…** or `ongleet tab create --kind
meeting-room --name Design`. The room is a shared channel for agent tabs in its
session; its tab ID identifies it. Participants are open terminals configured
with `agentReceiver: true`. Add them in the room toolbar, or let an agent join:

```bash
ongleet room join 42                 # --tab defaults to ONGLEET_TAB_ID
ongleet room post 42 --text 'Parser done; who reviews it?'
ongleet room read 42 --after 7 --json
ongleet room leave 42
```

The chat displays Markdown, including tables and fenced code blocks. It displays
image descriptions without fetching images. History and agent deliveries retain
the original Markdown.

Below the conversation, each participant shows its current tab activity and
any pending delivery from this room. A working agent may be busy with another
task. The activity indicator cannot confirm that a reply is being written.

Each post is saved first, then one copy is queued for every participant except
the sender (`fromTabId`). The shared agent queue types it into the recipient
terminal with Enter once that agent is idle, so delivery follows the same
work/idle gates, pause, uncertainty and restart rules as other queued sends.
`room post` fills `fromTabId` from `ONGLEET_TAB_ID`; outside a terminal or with
`--from none`, the message comes from the user, as do messages typed in the room.
The sender is self-declared, not verified. Delivered text names the room, message
ID and author, and tells the recipient how to reply, read history and leave.
Each copy lists the names and tab IDs of subscribed agents open in the session
with receiving enabled when the message was queued.

`room` commands are shortcuts for the room's interactions: `post`
(`{text, fromTabId?}` → `{id, deliveredTo, skipped}`), `subscribe`/`unsubscribe`
(`{tabId}`), `set-paused` (`{paused}`) and state (`{after?, limit?}`). State
returns participants, messages oldest first, `lastMessageId` and `paused`.
Without `after`, it returns the latest `limit` messages (default 20, maximum 100).
Use `lastMessageId` as the next `after`.

Recipients that are closed, in another session or no longer agent receivers are
reported in `skipped`; full agent queues (20 per recipient) are also skipped. Messages
already queued remain after unsubscribing; manage them from any agent picker's
queue panel. **Pause delivery** keeps saving posts without queueing them, which
stops a runaway conversation; agents can catch up with `room read`.

Messages allow at most 4096 UTF-8 bytes; a room has at most 16 participants.
History keeps at most 200 messages within 48 KiB, dropping the oldest first;
IDs keep increasing. History and participants live in the tab namespace and
survive restart and archive/restore. The room attaches at startup (`background`)
so CLI posts are delivered before it is first viewed. Run `mise exec -- npm run
check:meeting-room` for the model checks.

## Diff

The bundled **Diff** tab requires `git` on the app's PATH. Add it through
**Custom tab…**, action configuration, or the shipped Diff action (existing user
and project action files are preserved). Comparisons resolve the enclosing
repository only on request by this tab and include its entire tracked tree,
even when the configured folder is a subdirectory or linked worktree.

- **Branch changes** (default) compares the branch divergence point with `HEAD`.
  The base is detected from `origin/HEAD`, then `main` or `master`, without fetching.
  The comparison status displays the detected base. On the base branch itself,
  the divergence point is `HEAD`. If no base can be detected, select a commit or
  use **Between two refs**.
- **Compare from** offers **Branch divergence (default)**, **Latest commit**, and
  the latest 200 commits reachable from `HEAD`. A selected commit is the starting
  snapshot; its own changes are excluded. Saved selections outside the list stay available.
- **Include uncommitted changes** adds staged, unstaged, and untracked files.
  With **Latest commit**, this shows only local changes. Ignored files are excluded.
  Changes that cancel against the starting snapshot disappear.
- **Between two refs** compares two committed snapshots directly. Both fields accept
  branches, tags, hashes, and revision expressions.

Branches, annotated tags, hashes and revision expressions are supported. Missing
refs remain editable errors. Bare repositories support committed comparisons
only. Refs are fixed to object IDs for each refresh; working contents can change
while being read. Refresh when working contents change during loading.
Editing, staging, reverting and fetching are excluded.

The tab title shows the number of changed files after each successful comparison. A session tag (`Diff #<tab ID>: N files`) carries the same count, including zero. Each Diff tab updates only its own tag; hidden/closed tabs retain their last
successful count. Counts follow the selected comparison and do not poll in the
background.

Each file header has a **Viewed** checkbox that folds its patch and a separate
expand/collapse button. Viewed marks survive unchanged refreshes within the open
tab; changed patches clear their marks and return to their default expansion.
Patches over 500 lines or 64 KiB of UTF-8 patch text start collapsed. They remain
available through the header expand button; manually expanded unviewed files stay
open through refreshes. Small files start expanded. Changing comparison settings
or reloading the app resets review state; marks and patch contents are
never stored on disk.

The filename filter runs locally on a collapsible folder tree. Clicking a file
jumps to its patch in a continuous page. File headers stay visible while their
patches scroll, and the tree highlights and reveals the current file, opening
collapsed folders when needed. Highlighting follows the current file immediately;
automatic sidebar scrolling waits until diff scrolling has been idle for 180 ms.
Sidebar paint containment isolates that scroll from the diff page. The diff panels follow the tree's folder-first
order. Each file has paint containment so the browser can skip offscreen file
contents during editing without replacing their measured layout with placeholders.

The bottom status bar shows comparison refs, refresh time and file counts. Drag the divider beside the file tree
to resize it; its preferred width is saved in localStorage across tabs and restarts. The divider also supports arrow keys, Home/End, and double-click to reset. Tracked patches first load in one request for the whole comparison when they
share a context size. Oversized or failed requests split into smaller batches,
with bounded argument lists and per-file error isolation. Untracked files load
individually.
Unchanged committed comparisons reuse their bounded in-memory patch snapshot;
working-tree comparisons always read fresh patches. Patches use
[react-diff-view](https://github.com/otakustay/react-diff-view) in unified mode,
with three context lines and diff coloring. Long lines wrap to the panel width,
preserving indentation and breaking long words when needed.

Binary and metadata-only changes show
notices. Non-UTF-8 filenames fail explicitly. Git runs with literal arguments,
optional locking disabled, no external diff/text conversion or recursive
submodule diffs, and the SDK's 20-second/512-KiB-per-stream bounds. Oversized
files show an explicit error; retained patch text is capped at 8 MiB per comparison.

Inline **Compare** saves comparison settings only after success. Reference inputs
suggest up to 1,000 local branches, remote refs and tags, and also accept revision
expressions. **Tab → Configure…** contains only the repository folder. Tab activation and window focus refresh visible tabs without polling. Focus
refreshes are debounced by 100 ms, ignore focus on individual form controls, and
skip a comparison already in progress. **Compare** explicitly refreshes and may
replace an in-progress comparison. Hidden tabs cancel work and retain their display; failures
mark the previous comparison stale. Restart restores settings and reads fresh
results; patches and repository contents are never persisted.

```yaml
actions:
  - id: diff
    name: Diff
    kind: diff
    config:
      folder: /absolute/repository # omitted/null initializes from session.directory
      mode: branch # branch | refs
      compareFrom: divergence # or HEAD or a commit revision
      includeUncommitted: false
```

Discover configuration with `ongleet --json tab types`, then use an action ID:

```bash
ongleet tab create --session SESSION_ID --action diff --config '{"mode":"refs","baseRef":"HEAD~3","targetRef":"HEAD"}'
ongleet tab configure TAB_ID --config '{"folder":"/absolute/repository","mode":"workingDirectory","baseRef":"HEAD","targetRef":"HEAD"}'
```

Run `mise exec -- npm run check:diff` for temporary-repository behavior checks.
`scripts/check-diff-native.py` exercises bundled WebKitGTK on a private Xvfb
server; see the validation guide for recorded evidence and remaining acceptance.

Plugins can read `sdk.theme.getSnapshot()` for the app and resolved terminal
preset and use `sdk.theme.subscribe(listener)` for changes. Call the returned
unsubscribe function during cleanup. Snapshots and palettes are read-only; global
appearance preferences are updated by the host's Appearance dialog.

## Discoverable tab interactions

Plugins may opt into `interactions: { version: 1, state?, actions: {} }` in their
manifest. Each operation declares `description`, `inputSchema`, `outputSchema`
and `examples` (objects containing `args` and optionally `result`). Actions also
declare `readOnly`; this describes their semantics and does not grant access.
Schemas use the configuration validator's types, properties, items,
`additionalProperties`, `maxBytes` and `absolutePath`, plus `required`, `enum`,
`minimum` and `maximum`. This is a documented subset, not full JSON Schema.
Reserved action names are `state`, `capabilities` and `list`.

Register only declared handlers on the current attachment:

```tsx
const sdk = useSdk();
useEffect(
  () =>
    sdk.tab.registerInteractions({
      state: async (args, { signal }) => ({
        summary: 'Ready',
        data: { loading: false },
        observedAt: new Date().toISOString(),
        stale: false,
      }),
      actions: {
        'set-enabled': async ({ enabled }, { signal }) => {
          signal.throwIfAborted();
          setEnabled(enabled as boolean);
          return { enabled };
        },
      },
    }),
  [sdk],
);
```

The state output schema must describe `{ summary, data, observedAt, stale }`.
`observedAt` is an ISO timestamp or `null` when there is no observation. Providers
must bound metadata themselves and describe loading/stale/unavailable information. The host wraps state as `{ tab: { id, sessionId, kind, name }, state, responseMs }`.

Actions return their declared output directly. `useTabInteractions(handlers)` is
a convenience hook retaining registration while handlers observe the latest
committed React state. The set of handler names must stay fixed for that hook. Direct registration returns an unregister function; only one registration may
exist per SDK attachment.

Registration failures are reported to the console.

Consumers declare the `tabs` core capability and use:

```ts
const { tabs } = await sdk.tabs.list({ sessionId: 12 }); // omit filter for all sessions
const capabilities = await sdk.tabs.capabilities(tabs[0].id);
const state = await sdk.tabs.state(tabs[0].id, { lines: 100 });
await sdk.tabs.invoke(tabs[0].id, 'send-text', { text: 'hello', enter: false });
```

The same routing and validation serve the CLI:

```bash
ongleet tab types --json
ongleet tab capabilities 42 --json
ongleet tab state 42 --args '{"lines":100}' --json
ongleet tab invoke 42 set-files-expanded \
  --args '{"paths":["package-lock.json"],"expanded":false}' --json
```

Capabilities include the manifest descriptor, `available`, `stateAvailable` and
`availableActions`. Plugins without declarations keep working and return a null
descriptor with unsupported state/actions. Explicit IDs can cross session
boundaries. Requests never open or select tabs. Restored plugin content attaches
on first visibility or configuration opening, then remains attached while hidden.
Entrypoints may set `background: true` to attach immediately; Terminal and PR do
so for output consumption and background status polling. Terminal configuration
may opt out with `loadOnDemand: true` (default false). Validated state/action
requests wake those terminals without selecting them; capabilities advertise the
declared callable operations without waking them. Concurrent wake callers share
one frontend initialization, and all pending callers count against the existing
interaction limits. Input actions execute sequentially after readiness; state
reads do not queue behind them. Startup waits for initial terminal replay before
registering handlers. Already running PTYs reconnect immediately after WebView
reload; the snapshot's transient `runtimePresent` field is never restored from
storage. Hidden initialized providers remain callable. Other never-visited lazy
tabs, closed, detached or unregistered providers return `unavailable`.

Rust validates arguments before dispatch and results before delivery, binds
unique request IDs and replies to the target attachment, and rejects late or
duplicate replies. Each request has a five-second deadline including on-demand startup, 64 KiB encoded
argument/result limits, four pending requests per target and 32 globally. Unregister, caller/target detach, reload and shutdown cancel pending requests;
providers receive an abort signal.

Cancellation is cooperative: it cannot undo
an action. A timeout explicitly warns that an action may have executed. Never
automatically retry actions. Errors include `unsupported_operation` and
`invalid_arguments`, alongside the existing stable SDK codes.

Terminal state defaults to 100 physical buffer lines (maximum 500), bounded to
48 KiB of text/encoded lines. It reads the active Ghostty buffer without changing
selection or viewport; alternate screen is active-screen content, not history.
`send-text` preserves the 8 KiB write-acknowledgment contract, including Enter. The existing native `tab input` path stays available independently of a provider.
`send-keys` accepts `{"keys": [...]}` with 1 to 32 key names (see
[sending keys](USAGE.md#sending-keys)); it shares the input queue with `send-text`
and bypasses agent startup gating. `ongleet tab keys` and `ongleet tab wait --output`
use these terminal interactions.

Diff state defaults to 50 file records (maximum 200), has a bounded page budget,
and returns `totalFiles`, `nextOffset` and an opaque `revision`. It never includes
patches. `set-files-expanded` and `set-files-viewed` use the UI's memory-only
review state. Viewed actions require the returned revision and loaded successful
patches; a changed comparison yields `revision_conflict`.

Every path in a batch
is checked before any update. Changed patches clear their viewed/expanded state. PR state returns summary counts and status from the last refresh; Files returns
folder, selected path and editor status. State reads trigger no Git/network
refresh and return no file contents, credentials or review bodies.

### Files open-path action

Files state exposes the currently open file as `state.data.selectedFile` (an
absolute path, or `null`), alongside folder, dirty, conflict and loading status.
Use `open-path` to open an existing absolute file path in that Files tab:

```bash
ongleet tab state 42 --json
ongleet tab invoke 42 open-path --args '{"path":"/tmp/example.txt"}' --json
```

```ts
await sdk.tabs.invoke(42, 'open-path', { path: '/tmp/example.txt' });
const { state } = await sdk.tabs.state(42);
console.log(state.data); // includes selectedFile, without file contents
```

The action returns `{ path, view: "editor" | "details" }`. It shares the UI's
file-opening flow: unsupported text displays file details, and saved local drafts
restore when reopening a file. Switching preserves unsaved drafts; an editor
that is saving, awaiting confirmation, or unable to preserve edits returns `busy`.

Opening/restoration already in progress also returns `busy`. Missing, inaccessible
or directory paths fail without replacing the current file. Relative paths are
invalid. The action never creates files, writes file contents, launches external
applications, selects tabs or changes the explorer folder. Hidden Files tabs
remain callable.

The standard interaction cancellation/ambiguous timeout contract
also applies to this action.

Diff discussions are plain text and belong to one Diff tab. User/Agent labels
indicate origin, not verified identity. Read comments independently of file
pagination; `comments` contains individual entries with thread IDs, original and
current locations, and orphan status. Follow `nextCommentOffset` until null.
Creation requires a fresh comparison revision and a loaded patch; supply both
`side` (`old` or `new`) and `line` for a line thread, or neither for a file thread.
Replies work on orphan threads too.

```bash
ongleet tab state 42 --args '{"commentOffset":0,"commentLimit":20}' --json
ongleet tab invoke 42 add-comment --args '{"revision":"REVISION_FROM_STATE","path":"src/main.tsx","side":"new","line":12,"text":"Why is this needed?"}' --json
ongleet tab invoke 42 reply-comment --args '{"threadId":"THREAD_ID","text":"This preserves the selected tab."}' --json
```

The UI's **Send to…** lists open, available tabs in the same session that support
`send-text`. `send-comment` accepts `threadId`, `commentId`, and `targetTabId`;
it submits a bounded discussion and reply instructions with Enter. Acknowledgment
means the terminal write succeeded, not that an agent processed it. Failed sends
may have delivered input; they are never retried automatically.

Comments allow at most 4 KiB each and 1 MiB per Diff tab. LocalStorage records
survive navigation, reload, application exit, and individual tab closure. Session
closure/archive clears records, including CLI changes; startup removes stale
session records. Storage failures appear in the UI. A changed comparison retains
original anchors and code context; only unambiguous context matches reattach line
threads. Unmatched discussions appear under **Orphan comments**.

## Inherited plugin settings

`storage.read/replace('globalSettings', ...)` stores application defaults for the
calling plugin in `$XDG_CONFIG_HOME/ongleet/plugin-settings.yaml`.
`storage.read/replace('settings', ...)` stores overrides for the same plugin type
and calling session in its `<plugin>.settings` namespace. Both retain namespace
versions, optimistic revisions and a 64 KiB owner bound. Global writes use an
exclusive file lock and flushed atomic replacement. Session overrides survive
archival/restoration with the session. Existing `'session'` and `'tab'` data
remain independent, including the PR association namespace.

`storage.readSettings<T>()` returns `{ settings, globalSettings }` in one native
request. Concurrent calls on the same attachment share the pending read; completed
results are not cached. `storage.subscribe(callback, { settingsOnly: true })`
skips classified notification, focus and Codex activity events. Subscriptions
without this option still receive all metadata events for agent observation.
`useSessionSettings` batches refresh events over 25 ms and serializes reloads,
discarding responses superseded by a newer event.

`useSessionSettings(sdk, defaults)` subscribes to metadata changes and resolves
built-in defaults → global overrides → session overrides. Its `patch` method
stores explicit fields; `patch({}, scope, true)` removes the overrides at that
scope. Plugins apply optional local tab configuration last. Entrypoints may
export `SessionConfiguration({ sessionId, scope })`; the host renders this editor
under **⋮ → Shared session settings**, with **All projects** and **This session**
scopes. Local replacements remain in **Tab → Configure…**.

Current settings audit:

| Plugin       | Shared settings                                                                                                             | Local tab state/configuration                                                                                  |
| ------------ | --------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------- |
| Pull request | Global account, optional session account, inherited refresh interval; explicit session PR association                       | Optional account and PR association overrides, optional refresh interval                                       |
| Files        | Hidden-file visibility and sorting                                                                                          | Optional browser preference override; current folder, selected file and drafts remain independent              |
| Diff         | Uses the session directory as the initial folder; no additional shared comparison settings                                  | Repository, comparison refs/mode, viewed state and discussions remain independent                              |
| Terminal     | Existing global/project actions provide command/environment templates; session directory supplies default working directory | Executable, arguments, environment and directory overrides remain independent; running processes are unchanged |
| Note         | No common configurable field in the current plugin                                                                          | Notebooks, selection and content belong to each tab                                                            |
| Meeting room | No shared setting                                                                                                           | Participants, history and the paused flag belong to each room tab                                              |
| SDK example  | No user preference to share                                                                                                 | Example counter belongs to each tab                                                                            |

GitHub credentials never enter settings or terminal environment overrides. The
existing global `github-account` credential remains compatible. Session and local
accounts use `github-session-<sessionId>` and `github-tab-<tabId>` in the plugin's
native credential store; their scope/selection is the only saved configuration.
Session/local credentials ignore `GH_TOKEN` and `GITHUB_TOKEN`. Resetting settings
restores inheritance without deleting a separately saved token; Disconnect deletes
the selected saved credential. Environment authentication retains its existing
priority for the global default account.

## Search

Add **Search** through **Custom tab…** with the session directory as the default
folder. Type literal text to search recursively through UTF-8 file contents.
Results show one entry per matching line, with the relative path, line number and
an excerpt of up to 500 characters. Select a result to inspect its excerpt; **Open
file** launches the associated external application. **Match case**, **Show hidden
files** and **Refresh** control subsequent searches. Searches do not apply Git ignore
rules. Binary, non-UTF-8, inaccessible and files larger than 1 MiB are skipped.

The SDK `fs.searchFiles` accepts optional `content` and `caseSensitive` booleans.
Content results add `line` (one-based) and `text`; filename searches retain their
existing behavior. Content search uses the same attachment ownership, cancellation,
entry/depth/time limits and 500-result/128 KiB response bounds as path search.
Limits and skipped entries are reported in the UI. Filesystem calls themselves
cannot be interrupted; the two-second deadline is checked between calls.

Search also provides **Files to include** (an empty value includes every file)
and **Files to exclude** (exclusions take priority). Separate patterns with commas:
`*.ts, *.tsx` includes those extensions at any depth, `src/**` restricts paths to
the root's `src` tree, and `**/node_modules/**, *.min.js` excludes dependency trees
and minified JavaScript. Patterns without `/` match basenames at any depth; other
patterns match paths relative to the search folder, using `/` on every platform.
`*` matches within one path segment, `**` matches directories recursively, `?`
matches one character, and `[abc]` matches a character class. Matching is case
sensitive, independently of the content's **Match case** option. Brace expansion
and comma-containing filenames are unsupported. Excluded directories are pruned;
inclusion patterns only filter files so nested matches remain reachable.

SDK callers pass optional `include` and `exclude` strings to `fs.searchFiles`.
Each filter allows at most 32 comma-separated patterns and 4096 UTF-8 bytes;
invalid patterns fail explicitly before traversal. Omitted filters preserve the
previous search behavior.

`tabs.list` includes `agentReceiver`, reflecting the target tab's explicit
`agentReceiver: true` configuration. Agent send controls require this opt-in as
well as an available `send-text` action. Direct SDK/CLI interaction actions retain
their existing behavior.

`tabs.list` also exposes nullable `codexActivity` (`working`, `question`,
`approval`, `idle`, `stopped`) from the runtime snapshot. It is observational
agent activity, not request completion. `storage.subscribe` metadata events
allow consumers to refresh it without polling.

## Install an external tab without restarting Ongleet

External plugins are trusted local JavaScript with the same SDK as bundled tabs.
They are available to every project in the running instance. They can access any
native service declared in their capabilities. Capability and attachment checks
are retained, but do not sandbox JavaScript. Install code you trust. No installer
script, download, dependency installation or compilation runs inside Ongleet.

The independently buildable [local counter example](../examples/tab-plugin/)
uses the host's React and SDK context, persistent storage and a discoverable state
interaction. Build it with Node on your development machine:

```bash
cd examples/tab-plugin
mise exec -- npm install
mise exec -- npm run build
ongleet plugin install "$(realpath dist)"
ongleet plugin list --json
ongleet plugin inspect local-counter --json
ongleet tab types --json
ongleet tab create --kind local-counter --config '{"caption":"My counter"}'
```

Run the CLI inside an Ongleet terminal to target that instance and inherit the
session ID. Outside Ongleet, use the same instance data environment and pass
`--session SESSION_ID` to `tab create`. Creation preserves your current selection;
use `ongleet tab select TAB_ID` to reveal the new tab. **Custom tab…** and action
editors discover installed types automatically, without a WebView reload. Existing
unrelated tabs remain mounted.

A package directory contains `manifest.json`, one standalone ESM `.js` entrypoint,
a required SVG icon and an optional CSS file named by `stylesheet`. Bundle all
runtime dependencies into that module; it must not bundle React or the Ongleet
SDK. Ongleet needs no Node installation to execute the result. Resource paths
contain only ASCII letters, digits, `/`, `.`, `_` and `-`; absolute paths, `..`,
symlinks and missing files are rejected. Only the declared files are copied and
served. The manifest is limited to 64 KiB, declared files together to 16 MiB,
and the installed catalog to 512 KiB. Prefix CSS selectors as the example does;
styles share the host document.

Reuse the bundled manifest contract and add `packageVersion: 1`. This package
format version is independent of `sdkVersion: 1` and your positive
`configVersion`. External packages support tabs only; `runtime` declarations
are rejected. Schemas use the documented SDK subset; unsupported schema keywords
are rejected. The default export is a synchronous factory:

```js
export default function createPlugin({ React, sdk }) {
  // Use React.createElement or compile JSX against this injected React instance.
  // sdk contains the host's public exports, including useSdk and useTabInteractions.
  return { Content, ConfigurationEditor, toDraft, fromDraft };
}
```

The returned contract also supports the existing optional lifecycle/settings
exports. `Content` receives the same props as a bundled tab and must respect
`visible`; use `background: true` in the manifest for work that starts before
first visibility. SDK attachments, cancellation and close cleanup are unchanged.
Import/factory/render errors display inside the affected tab. Configuration
editor rendering also has an error boundary. ESM modules must be autonomous:
remote scripts and `eval` are not enabled.

To update or remove a plugin, close **all** its tabs, including those in hidden
sessions. CLI `tab close` retains the saved definition. Then run:

```bash
ongleet plugin install /absolute/path/to/dist --replace
ongleet plugin remove local-counter
```

Replacement requires `--replace`, preserves `configVersion` and validates all
active saved tab configurations against the new schema. Configuration migration
is not provided. Concurrent opening and replacement/removal serialize through the
instance registry; an open tab returns `busy`. Removal retains definitions,
configuration, namespaces and archives. Reinstall a compatible package and use
`tab open TAB_ID` to recover them. Archives are not rewritten or migrated.

Packages are copied beneath the instance's private data directory in `plugins/`.
Versioned `ongleet-plugin` URLs serve only resources listed by a validated active
revision. The app writes and flushes a staged revision before atomically replacing
`active.json`; staging directories and unpublished revisions are ignored after an
interruption. Old revision directories may remain on disk and are never served
once inactive. Source edits have no effect until another install. `mise run dev`
uses separate development data directories, so its installs do not affect the
normal app.

For diagnostics, inspect the manifest/revision with `plugin inspect`, then check
the affected tab's error. Enable the existing diagnostics with `ONGLEET_DEBUG=1`
when launching the GUI. A failed import commonly indicates an unbundled dependency,
invalid ESM, a duplicated React import, or an incompatible factory contract.
Native Linux development and bundled-resource acceptance evidence, plus platform
limitations, belong in [validation](VALIDATION.md).
