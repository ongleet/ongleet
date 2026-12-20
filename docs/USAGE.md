# Ongleet usage guide

Configuration and technical usage reference. For a task-oriented introduction, read the
[illustrated user guide](USER_GUIDE.md). Start with the [README](../README.md) for installation.

Ongleet is a native Linux workspace: **projects contain sessions; sessions contain
plugin tabs**. Create, edit, reorder, select and close sessions using a name and
existing directory. A native picker helps choose directories. Terminal tabs also
support creation, renaming, ordering, selection and closure.

Switching tabs or sessions preserves processes and emulator state. SQLite saves
metadata, order and selection transactionally. Window close confirms, saves state, terminates managed terminals and exits.

The Unix-socket CLI controls projects, sessions, tabs and app lifecycle. Discover
plugin state and actions with `ongleet tab capabilities ID --json`, `tab state ID`
and `tab invoke ID ACTION`; see [plugin interactions](PLUGINS.md#discoverable-tab-interactions).
The CLI also sends terminal text. Local Ubuntu packages are described below.

Session/tab metadata, ordering and selection are saved transactionally. Changing a session's base directory affects future launches for tabs without a directory override; it never changes a running process's directory. Session operations never create, move, or delete the directory. Missing saved directories remain in metadata and produce a clear launch error until corrected.

Use a session's **⋮** menu to edit or archive it. Drag its grip to reorder;
the drop indicator marks insertion. With the grip focused, use Alt+Up/Down.
Archiving confirms before stopping terminals, removes the sidebar entry and
keeps metadata for 30 days. It leaves the directory untouched.

The stack is Tauri 2, React + TypeScript, Rust, portable-pty, and pinned `ghostty-web` 0.4.0. There is no Electron, xterm.js runtime, tmux, Git worktree management, automatic Git discovery, or agent orchestration. Explicit session-linked GitHub PR status is supported.

Drag the themed title bar to move the window; double-click to maximize or
restore. It also has minimize, maximize/restore and close controls. Close and **Application → Quit** both confirm, save state, terminate managed
terminal processes and exit immediately.

Window size and maximized state save on close/Quit and restore at startup.
Position restores where supported; Wayland controls placement. Minimized windows
reopen visible. State lives in `window-state.json` in the app data directory.
Missing or invalid state uses the default size.

## Archives

Ongleet manages archives centrally in SQLite for every plugin. Use **Session → Archives** in the top bar to restore sessions/tabs or permanently delete an archive after confirmation. Use **Tab → Configure…** to edit the active tab’s saved plugin configuration. Terminal changes apply to future launches and preserve running processes. Use **Tab → Archive tab** for the active tab, or its close cross, to archive its definition; the session menu offers **Archive session**. The CLI’s `tab close` remains a non-archiving operation that only closes an opening.

Archives expire **30 days after archival**, regardless of when a session was last used. Cleanup runs at startup and at each session/tab archival; if the app is closed, expired data is cleaned next time it starts. **Purge expired** or `archive prune --confirm` runs the same maintenance explicitly. An active session is never purged for being old or idle.

Restoration preserves stable IDs, names, working directories, plugin versions/configuration, openings, selections, Files editor paths and the session PR association. Restore an archived parent session before its separately archived tabs. Removed projects are recreated from their saved metadata when needed. Previously running terminal commands can launch in **new processes** when restored; confirmation in the GUI identifies those commands.

Stopped/exited terminals do not become restart-eligible. Unsaved editor buffers and live terminal/process state are not archived; GUI guards still require confirmation before discarding edits. Missing working files/directories are never recreated.

Permanent deletion removes the archive, its Ongleet terminal text history and its Ongleet Codex mappings/lock files. It never deletes project/session directories, edited files, Codex’s own conversations or manual database backups. A durable deletion marker is committed before artifact cleanup; interrupted/failed deletion remains non-restorable and is retried at startup or the next cleanup. Failures appear in Archives, without blocking startup. Archives created before this feature existed cannot recover already deleted metadata.

```bash
ongleet session archive 12 --confirm
ongleet tab archive 7 --confirm
ongleet archive list
ongleet archive restore 3
ongleet archive purge 3 --confirm
ongleet archive prune --confirm
```

## Run

Use mise for Node and Rust:

```bash
mise install
mise exec -- npm install
mise exec -- npm run check:host
mise exec -- npm run tauri -- dev
```

Ubuntu native prerequisites (system libraries are installed with apt, not mise):

```bash
sudo apt update
sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev \
  libgtk-3-dev libssl-dev libxdo-dev libayatana-appindicator3-dev librsvg2-dev
```

Terminal launch also requires Linux cgroup v2, a writable systemd user delegation at `/sys/fs/cgroup/user.slice/user-<uid>.slice/user@<uid>.service`, `cgroup.kill`, and pidfds. Unsupported systems report a clear launch error; there is no weaker fallback. This was tested on the Ubuntu host recorded in `docs/VALIDATION.md`, not all Linux distributions. macOS support and an optional basic cleanup mode are future work.

See [Tauri's prerequisites](https://v2.tauri.app/start/prerequisites/). A graphical desktop session is required. The prototype does not change shell or Codex configuration. Codex must already be installed, available on PATH, and configured by the user.

Open the **Session** menu in the top bar to launch the default shell, **Codex**, **Claude**, **Files**, **Search**, **Pull request**, **Diff**, **Note**, **Meeting room**, or **SDK example**. The same menu lists configured external actions. **Custom tab…** opens a name, plugin type and configuration form for a single new tab without editing project actions. Each opening keeps its own launch configuration and runtime state. Launch settings are edited under Edit project → Actions, or in its YAML tab. To replace an exited or legacy stopped tab, close it and open a new tab.

## Install a local Ubuntu package

Build a release package on the computer you want to test, after installing the
build prerequisites above:

```bash
mise exec -- npm run package:deb
sudo apt install ./src-tauri/target/release/bundle/deb/Ongleet_0.1.0_amd64.deb
```

Use the filename emitted by the build. Launch **Ongleet** from the desktop application menu or run
`ongleet-gui`. The package installs `ongleet` and `ong-codex` on PATH. Bundled frontend assets require neither Node nor Vite at runtime.
Use **Application → Quit** to stop an existing development instance before testing
the installed build. Both builds use the same saved application data.

This is a local preview build, not a cross-distribution release. Packages built on
newer Ubuntu versions may require newer system libraries and will not necessarily
run on older Ubuntu/Debian releases. Terminal launches still require the systemd
cgroup support described above. Codex and `gh`, when used, must be installed and
available in the desktop app's environment.

Tauri also supports AppImage for running without package installation, but that
format is unvalidated for Ongleet's process containment requirements.
Distribution to other machines also requires the applicable third-party notices
and Ghostty WASM source/build provenance described in [the stack guide](STACK.md).

## Projects and actions (YAML)

A project has a name and an existing root directory. Use the sidebar's top **+** to create one, its **⋮** menu to edit it, and its own **+** to create a session inside it. New session paths default to that group's root; you can override the directory.

Creating a session immediately opens and starts the first terminal action listed in its project YAML, using the action name for the tab. Put your preferred default first (Bash in the shipped configuration). Invalid YAML prevents creation instead of leaving an empty placeholder terminal. The session editor also lets you move an existing session to another project.

Group root changes affect the default for future sessions, while existing session paths and running processes stay unchanged.

Click the group's chevron/name to fold or unfold its session list. Folding is persisted and only hides sidebar entries: it does not close sessions, change the active terminal, or interrupt output. Reorder sessions inside their group with their existing drag grips/keyboard shortcuts. A group can be deleted only after its sessions have been moved or closed. Session/root directories and group configuration files are never deleted by these operations.

Each project has one YAML file at `$XDG_CONFIG_HOME/ongleet/projects/<id>/actions.yaml`, normally under `~/.config/`. Open **Edit project** to see its exact path. The file is initialized on first Edit/New tab access from your default actions. Each file is independent. The top bar **Application** menu provides **New project…**, **Configure…** for default actions, and **Quit**.

Default actions are edited as a form or YAML and stored at `$XDG_CONFIG_HOME/ongleet/actions.yaml`. They are copied when a project actions file is first initialized; existing project files keep their settings. The first terminal action starts in each new session. Invalid defaults prevent initialization and can be repaired in the default YAML editor.

For the migrated Default group, for example: `vim ~/.config/ongleet/projects/1/actions.yaml`.

The Edit project modal has **General**, **Actions**, and **YAML** tabs. General edits the name/root. Actions provides a form for adding, removing, and reordering actions, with executable/arguments or explicit shell-command mode, optional directory and explicit environment overrides. The **Common environment variables** section provides shared name/value pairs for all actions in the project.

Arguments use a JSON array of strings; environment overrides use a JSON object of strings. YAML edits the same list directly. Switching views transfers unsaved action edits between them; **Save actions** validates and atomically replaces that group's file. General settings use **Save project** separately. Existing openings keep their copied launch settings.

An invalid YAML file opens in the YAML editor so it can be repaired.

Actions are the tab choices under **New tab**, which uses only the active session's project configuration. The action list uses `actions`, alongside optional common `env` values (older action-list names are rejected):

```yaml
env:
  PROJECT_MODE: development
actions:
  - id: bash
    name: Bash
    kind: terminal
    config:
      executable: bash
      args: []
      env: {}
  - id: codex
    name: Codex
    kind: terminal
    config:
      executable: ong-codex
      args: []
      env: {}
```

Environment precedence is the inherited process environment, then the project’s common `env`, then each action’s `config.env`. Values are literal strings. Common variables are reloaded for each new process; editing them never changes an already running process. They live in the same project YAML file and are not merged into saved tab metadata.

IDs must be unique; names are shown in the picker. Tab actions support `kind: terminal`, `kind: files` and `kind: pull-request`; `kind: command` launches an external application without a tab. Terminal `config` also accepts `cwdOverride` and explicit `shellCommand`; shell-command mode cannot include `executable` or arguments. Executable mode passes arguments literally.

The normal environment is inherited with only `env` overrides applied. Blank/omitted `cwdOverride` uses the session base directory. The file supports up to 100 types and 64 KiB. Commands must already be installed. Changes affect new tabs only; existing tabs keep their saved configuration. No session setup scripts or shell/Codex configuration changes are performed.

Use the arrow keys, Home, and End while focused on the tab bar to select tabs. Drag a tab to reorder it, or use Alt+Left/Right while it is focused. Each tab has a cross to close and archive its definition for 30 days; renaming controls are temporarily hidden.

Archiving a tab with a running process requires confirmation. The configured-tab reopening selector has been removed; New tab creates a fresh opening from YAML. Copy the terminal selection with Ctrl+Shift+C and paste with Ctrl+Shift+V. Archiving a session retains its definitions in Archives and confirms termination of all its terminals.

Hidden initialized tabs continue consuming output with painting suppressed.

Terminal **Tab → Configure…** includes **Load on demand** (off by default).
When enabled, a saved terminal waits until first shown or requested through
`tab state` / `tab invoke` (or the equivalent SDK interaction API). API wake-up
does not select the tab. Capabilities/listing do not start it. Once initialized,
it stays attached and runs while hidden. Existing running PTYs reconnect after a
WebView reload so their output remains consumed. A full application restart again
defers unselected tabs; their servers/watchers/Codex processes do not restart
until needed. Explicitly stopped or closed terminals are not restarted by wake-up.
The YAML/plugin configuration field is `loadOnDemand: true`. Startup counts toward
the existing five-second interaction deadline; timed-out actions are not retried.
Changing the checkbox does not stop an already running terminal.

## Built-in tab plugins

**Note** provides autosaved Markdown notes for session TODOs and agent memory.
Open it through **Custom tab…** with type **Note**. A left sidebar selects or adds
notes; the Name field renames them. Each tab starts with a first note. Notes are
stored locally in SQLite and survive restart and session archive/restore. Permanent deletion
removes its contents; the normal 30-day archive retention applies. Agents can read
its notes and revision with `tab state` and use revision-checked `set-text`,
`create-note`, `rename-note`, `select-note` and `delete-note` actions. Each note has a delete button with confirmation. See [Note interactions](PLUGINS.md#note) for examples.

Tabs use trusted plugins bundled into the app. Adding a plugin requires rebuilding Ongleet; there is no runtime installer or public SDK. The app owns navigation, stable IDs, ordering, selection and openings. Plugins own their configuration, content and resources. Terminal tabs keep the existing PTY, containment, replay, history and Codex behavior. Process status and restart eligibility apply only to terminals.

New project configurations include **Files** and **Pull request** by default. Existing project files keep their custom actions; add these entries through Edit project → Actions when absent, choose the action type and save. The same configuration can be added to the project's YAML `actions` list:

```yaml
- id: files
  name: Files
  kind: files
  config: {}
- id: pr
  name: Pull request
  kind: pull-request
  config: {}
```

`configVersion` defaults to 1. Action changes affect newly created definitions; existing definitions keep their copied configuration. New sessions still require and start their first configured terminal action. Closing a tab retains its definition; the CLI can reopen it with `ongleet tab open ID`. See `ongleet tab --help` for generic list/create/configure/rename/select/order/close operations. Terminal input uses `tab input`; bounded terminal buffer reads use `tab state` (see [plugin interactions](PLUGINS.md#discoverable-tab-interactions)).

In the **Files editor** or **Diff** viewer, select code and click **Send selection…**.
Add an optional comment or question, then send it with the file path, line range,
revision and nearby code. A single available receiving tab gets a direct
**Send to [name]** button; with several tabs, choose one by name. Recipients must
be open in the same session and support `send-text`. Files includes unsaved buffer
text without saving it. Diff selections stay within one file and identify old/new
lines. Sends include Enter and fit within 8 KiB; oversized selections/questions
are rejected, while nearby context may be shortened. Write acknowledgment does
not mean an agent has processed the message, and failed sends are never retried
automatically.

**Files** starts in the session directory unless `config.folder` supplies an absolute path. Search finds files recursively as you type, matching a case-insensitive literal substring anywhere in the filename or relative path (for example, `components/button`). Results show relative paths and open through the same draft-preserving editor safeguards. Clear the search to return to the folder tree. Search skips symlinks and does not read file contents; it reports partial results when scan, depth, time or result limits are reached. Dotfiles and dotfolders are hidden by default; Ctrl+H changes their visibility for the session, or just this tab when its local browser override is enabled, and reloads the list. It supports an editable root folder path, expandable subfolders, refresh and an integrated plain-text editor (CodeMirror). Directory symlinks are followed, and browsing may leave the session directory. Successful navigation persists the current folder for restart. Each Files tab also remembers its open editor file in SQLite and reopens it from disk after restart or WebView reload. Closing the file clears the remembered editor file while keeping the tree. Missing or unsupported saved files recover their local draft when available; otherwise they show an error and offer Keep browsing, without recreating or externally launching them. Listings default to case-insensitive name A–Z with folders first; the sorting dropdown offers name, modification date and file size (bytes) in both directions, always with folders first. Unavailable modification dates or sizes sort before known values in ascending order. Sorting scans at most 100,000 entries and 16 MiB of names/paths, reporting an explicit error above either limit. Infinite scrolling appends sorted results in bounded batches of up to 200 entries and 128 KiB, with an offset limit of one million; concurrent directory changes can shift batch boundaries. Refresh reloads the list. Missing/inaccessible paths report errors without creating them. Non-UTF-8 filenames report an explicit error. Click a UTF-8 text file (up to 1 MiB) to open it beside the tree; Close file closes the editor while retaining the tree. The editor’s Actions menu contains Close file, Save (Ctrl+S), Reload, undo/redo and find/replace (Ctrl+F). It also provides automatic syntax highlighting based on the filename (including JavaScript/TypeScript, Python, Rust, HTML/CSS, JSON, YAML, Markdown and shell scripts), line numbers, Tab/Shift+Tab indentation and native clipboard shortcuts. Language parsers load on demand; unrecognized filenames remain plain text. Settings → Wrap long lines in the same menu applies to all editors and is remembered across restarts. Unmodified visible editors use Linux inotify notifications and reread on window focus; external changes refresh automatically without replacing local edits. Saving over external changes offers Cancel, Force save, or Merge into editor. The three-way merge applies local edits to the latest disk contents without writing the file, inserts conflict markers for overlapping edits, and updates the draft baseline so you can review, resolve and save. Further disk changes require confirmation again. Reload rereads the file; closing the file asks before discarding unsaved edits; GUI tab/session closure and GUI Quit ask before closing modified editors, retaining their local drafts. Navigation to other tabs retains the editor. The Files tab keeps an expandable folder tree on the left and the selected editor on the right. Opening another file retains unsaved edits as local drafts; reopening it restores the draft. Folders load on expansion, with pagination for large directories. Unsupported files show a details pane with their name, path and extension. Open in default application explicitly launches the OS-associated application; selecting a file never launches it automatically. Uniform LF/CRLF and UTF-8 BOM are preserved; mixed/legacy line endings are rejected. Save checks the loaded revision and replaces the file atomically in its directory, preserving ordinary access permissions and group. It requires a writable, single-link file owned by you; symlinks resolve to their targets at opening. Extended attributes/ACLs are not copied to the replacement. External writers are checked again immediately before replacement, but there is no filesystem-wide compare-and-swap guarantee. Edits are backed up synchronously in WebView localStorage, keyed by tab ID and canonical file path, with the original file contents/revision for conflict detection after reload or restart. The detail bar shows a highlighted unsaved-changes label and whether the draft is stored locally. Saving, undoing all changes, or explicitly discarding via Reload/Close file removes the draft. Local storage failures (including quota exhaustion) show an error while keeping edits in memory. Clearing application WebView storage removes drafts. File deletion is available with confirmation; file creation, copy and move operations are not provided.

Files shares hidden-file visibility and sort order through **⋮ → Shared session
settings → Files**. Choose **All projects** or **This session**; Ctrl+H and the
browser sort control update the session setting unless that tab has a local
browser preference override. Enable that override in **Tab → Configure…**.
Folders, selected files and drafts remain independent per tab.

**Pull request** uses a session-wide GitHub PR association by default. Configure shared accounts and refresh defaults through **⋮ → Shared session settings → Pull request**: choose **All projects** for the global account/default interval, or **This session** for a separate account and session interval. Manually connected tokens are saved in the native credential store; Ongleet never adds them to settings or terminal environments. Global account authentication still checks nonblank `GH_TOKEN`, then `GITHUB_TOKEN`, before the saved global token; session and tab accounts ignore those variables. Invalid environment tokens report an error without falling back. **Tab → Configure…** can override the account, PR association and refresh interval for one tab. Missing/null local values inherit the session/global setting. Existing tab intervals remain explicit overrides; new tabs inherit the shared interval (120 seconds initially). Reset shared settings to restore inheritance. Disconnect removes the selected saved credential. Locked or unavailable credential storage reports an error without plaintext fallback. There is no `gh` dependency or fallback.

The masked token field supports **Connect**, **Replace token** and **Disconnect**. Failed replacement preserves the old connection. For manually saved connections, Disconnect deletes the stored credential. For environment connections, Disconnect pauses the connection until Reconnect, tab reopening or app restart, preserving any saved token and the process environment.

Both modes abort requests and clear displayed PR data and unread indicators across PR tabs; associations, account-specific review cursors and last-known PR state tags remain. It does not revoke the token at GitHub. Closing the last PR tab releases the in-memory account. Expired/revoked tokens pause polling until replaced; permission errors retain the account and explain the access problem.

Refresh runs on connection, opening, manually and every 120 seconds by default while a PR tab is open, including hidden tabs and sessions. Configure `refreshIntervalSeconds` (30–86400) inside the tab or in its action configuration. Successful refreshes show state, reviews, review decision, latest-commit check runs/commit statuses and a browser link; colored `PR: Open`, `PR: Closed` or `PR: Merged` session tags preserve sibling tags.

The tab also shows linked closing issues (repository, number, title, state and browser link) and an overall latest-commit pipeline state. Failed, cancelled, timed-out or action-required checks add a red **PR: Pipeline failed** session tag; successful refreshes clear it when failures disappear, and clearing the PR association removes it.

Refresh errors retain the last-known tag. Fine-grained tokens also need **Issues: read** to display linked issues. Reviews, linked issues and checks paginate independently, retaining GraphQL review IDs; either collection exceeding 10,000 entries rejects the whole refresh. Network/permission failures retain the last successful snapshot and refresh time.

Rate limits defer requests according to GitHub retry/reset headers.

New submitted reviews by other accounts show **PR: New review** and reviewer details. The first successful fetch establishes a baseline. **Mark reviews read** persists progress locally per session, PR and GitHub account, shared by PR tabs. Pending reviews, deleted authors, standalone comments and edits to existing reviews do not create notifications.

Clearing the association removes PR state/unread tags; closing the last PR tab stops polling while retaining the last-known state tag. Authentication is GitHub.com only, token-only and read-only; automatic branch discovery, OAuth and PR mutations remain deferred.

For a fine-grained token, select the repository owner and repositories, with **Pull requests: read**, **Contents: read**, **Commit statuses: read**, and **Checks: read** where available (metadata read is included). These permissions correspond to PR/reviews, commit and check/status fields queried by the plugin. Fine-grained PAT access to GraphQL check runs can still be restricted; if the token settings do not offer Checks or GitHub denies these fields, use a permitted classic-token alternative.

A classic token uses `public_repo` for public repositories or `repo` for private repositories; these scopes are broader than this plugin's read-only operations. Repository visibility follows token grants, organization approval/SSO and organization policies. See [GitHub GraphQL authentication](https://docs.github.com/en/graphql/guides/forming-calls-with-graphql), [token permissions](https://docs.github.com/en/rest/authentication/permissions-required-for-fine-grained-personal-access-tokens), and the [GitHub CLI report on fine-grained check access](https://github.com/cli/cli/issues/12597).

Live public/private repository acceptance remains separate from fixture validation.

Schema version 4 wraps existing `config_json` values with a configuration version. Schema version 5 adds the session PR association transactionally and also handles intermediate schema-4 databases that lack that column. Existing IDs, tab openings, ordering, selections, terminal settings and restart flags are preserved. Missing plugins or unsupported plugin versions display an unavailable panel while retaining their opaque configuration; they do not block metadata restoration. All open plugin tabs restore independently of terminal process restart policy.

## Terminal mouse, clipboard and links

Drag to select terminal text; releasing the mouse copies the selection to the native clipboard and the desktop primary selection. Ctrl+Shift+C copies it explicitly. Middle-click pastes the primary selection. A click without a drag preserves existing clipboard contents. When a program requests mouse reporting, clicks, drags and wheel events go to that program; hold Shift while dragging to select text locally instead.

Ctrl+Shift+V pastes native clipboard text with bracketed-paste framing, or quoted local paths when files were copied from a file manager (up to 32 files and the terminal input limit). It does not copy file contents into the terminal. Image clipboard contents forward Ctrl+V to the running program. In Codex, Ctrl+V also reaches its own image-paste handler directly; image decoding and attachment remain Codex's responsibility. In shells, Ctrl+V retains its conventional literal-next-character behavior. File drag-and-drop is not implemented.

Ctrl+click opens terminal HTTP(S) links in the default browser and local `file://` links in their associated application. This includes labeled OSC 8 links emitted by Codex. File-line navigation depends on the associated application; missing files report an error. Only these URL schemes are accepted. The frontend retains bounded OSC 8 URL metadata because ghostty-web 0.4.0 exposes hyperlink cell IDs but its URL lookup is a stub.

Older link metadata can become unavailable after its 4,096-entry / 4 Mi-code-unit budget is exceeded; there is no second terminal emulator.

## Common program status (OSC 7501)

Any terminal program can publish `idle`, `working`, `done`, `blocked` or `error`
through [OSC 7501](https://www.superlogical.com/rex/docs/build/program-status).
Ongleet answers capability queries and reads reports from live PTY output,
including hidden tabs. No wrapper or global shell configuration is required.

```bash
printf '\033]7501;state=working:app=my-tool\033\\'
printf '\033]7501;state=blocked:kind=permission:app=my-tool\033\\'
printf '\033]7501;state=done:app=my-tool\033\\'
# Remove this terminal's reports when they are no longer relevant.
printf '\033]7501;state=clear\033\\'
```

The sidebar's **Tools** group counts each reporting tab once, prioritizing blocked,
failed, completed, working and idle states. New blocked, completed and failed
reports add unread notifications while the tab is not viewed in the focused
window. Identical reports and progress-only changes do not add unread counts.
Focusing the tab acknowledges notifications; it does not rewrite program state.

Reports may include `id`, `app`, `kind`, `progress`, and base64 UTF-8 `title`/`msg`.
The current normalized records are available as `programStatus` in CLI tab/session
snapshots and SDK `tabs.list` results, with `source: "osc"` or `"hooks"`.
Records are runtime-only: WebView reload retains them without replaying status
changes or capability replies; application restart starts with no records.

`ong-codex`, `ong-claude` and `ong-opencode` expose their validated activity through
the same record shape. Hooks remain authoritative for those tabs; OSC cannot
replace hook activity or duplicate their response notifications. Hook output may
be captured by an agent, so wrappers retain their existing private control channel
rather than relying on printing OSC from hook subprocesses.

OSC reports are informational and never enable startup input or automatic message
queue delivery. Tools without hooks can still receive explicit sends. Status does
not provide conversation restoration or prove that a command completed correctly.

## WebView reload

Reloading the interface reconnects to existing PTYs instead of launching duplicate processes. This also reconnects exited sessions so their retained output can be inspected. Rust retains a bounded in-memory byte/resize journal and replays it into the new Ghostty frontend with the same ACK backpressure used for live output. Terminal-generated responses and user input are suppressed during replay so old terminal queries cannot send duplicate replies into the process.

The journal has a 4 MiB accounting budget per session; replay temporarily holds another bounded copy. If the budget is exceeded, the journal is discarded and reload explicitly warns that the previous screen is unavailable. Only subsequent output is shown, and terminal modes may need the running program to redraw/reinitialize.

Selection and scroll position are not restored. This journal is never saved to SQLite or disk and disappears when its session is closed or the app exits. It does not restore processes after a crash or an restart.

## Persistence and command restart

At the user's request, only tabs that were running when the app last closed automatically launch again. These are **new processes**, not recovered live sessions; previous terminal text is restored as history, without restoring process or emulator state. Tabs explicitly stopped/closed and processes observed to have exited do not auto-start. Stopped open tabs restore as stopped. A crash uses the last committed running set. Startup waits for connected terminal frontends; failed launches report errors without an automatic retry loop.

### Persistent terminal history

Every terminal tab automatically saves a plain-text snapshot of its current Ghostty buffer, including available scrollback. No wrapper or shell configuration is required. After Quit, reboot or a crash, the saved text appears above a `Previous terminal history; new process below` separator. Idle restarts containing only the same standalone path prompt are compacted, so empty shell launches do not accumulate duplicate prompts and separators. Commands and program output remain intact. Eligible tabs then launch a fresh process; stopped tabs display their saved history without launching. Live WebView reloads retain the original history prefix and replay the current process without duplicating that prefix.

Snapshots retain up to 2,000 lines and about 60,000 UTF-16 code units (at most 240 KiB UTF-8). They are updated at most once per five seconds while output arrives, after observed EOF, and just before the GUI Quit action. A crash, abrupt shutdown or CLI Quit can lose recent output since the last snapshot.

This is a snapshot of retained terminal text, not a complete command log: cleared/discarded output is unavailable, and full-screen programs save their active screen. Colors, terminal modes, selection and process state are not saved. New programs may clear the restored display using their normal terminal controls.

Files live under `terminal-history/<session-id>/<tab-id>.txt` in application data, keyed by stable IDs, with mode 0600 and atomic replacement. They contain displayed terminal text, which can include sensitive output. Files are bounded per tab and remain after closure, like Codex conversation mappings. No terminal output is added to SQLite. Previously existing tabs begin recording after this version runs; earlier output cannot be recovered from disk.

### Codex conversation restoration

The shipped Codex action uses `executable: ong-codex`. This opt-in wrapper starts Codex normally on first launch and uses `codex resume <conversation-id>` on subsequent launches of the same stable session/tab definition. New tabs have independent conversations. Existing project YAML and saved tab configurations are not rewritten: change the Codex action's executable from `codex` to `ong-codex` in Edit project → Actions, then open a new Codex tab. Existing plain `codex` tabs retain their original behavior.

The app supplies session/tab IDs and its actual data directory, then runs the wrapper through `/proc/<app-pid>/exe`. It does not require a separately built helper. Command-line `SessionStart` and `UserPromptSubmit` hooks record Codex's reported ID, including changes after switching/forking sessions, into `codex-sessions/<session-id>/<tab-id>.json` under application data. Writes are atomic and mode 0600, with a per-launch generation rejecting older hooks.

Files contain conversation/launch/turn/tool-call identifiers and bounded hook activity metadata, never prompt text, transcripts, credentials, or inherited environment. They remain after tab/session closure; IDs are not reused. Codex stores its own conversation history separately under its configured `CODEX_HOME`.

Use a Codex version supporting `SessionStart` command hooks, inline hook configuration, `--dangerously-bypass-hook-trust`, and `--no-daemon` (0.163.0 was exercised locally). The wrapper enables hooks for its invocation and adds recording hooks alongside existing hook sources. Like Agent Orchestrator, it passes **`--dangerously-bypass-hook-trust` for that invocation** because session-flag hooks lack a durable source trust hash.

This permits **all enabled hooks**, including other user/project/plugin hooks, to run without the usual hook review. Choose this action only when those hook sources are acceptable; use plain `codex` to retain the normal trust flow. It does not edit global/project Codex configuration. The wrapper uses `--no-daemon` to keep the process within terminal containment.

Live work stops on app Quit/crash; the next launch resumes the saved conversation in a new process.

`ong-codex` uses an ordinary session tag named **Codex**. Only its dot changes: blue (`#60a5fa`) for Working, amber (`#f59e0b`) for a pending hooked question, orange (`#f97316`) for Approval, green (`#22c55e`) for Idle, and grey (`#94a3b8`) for Stopped. It tracks each open tab independently and prioritizes Question, Approval, Working, Idle, then Stopped across the session.

The tag is added/updated through the same tag operations as CLI/SDK tags and is included in their lists; there is no separate sidebar badge. Its default priority is 100; later updates preserve its configured priority and background. Closing the last tracked opening removes it. Hooks overwrite the dot of a tag named Codex, so use another name for unrelated tags.

Updates use the private application socket and validate the current launch generation. Failures do not block Codex; `ONGLEET_DEBUG=1` reports them. Hook updates ignore subagents and stale turn completions, and retain pending questions/approvals across unrelated tool completions. Hooks are injected only for this invocation. Disabling/replacing these hooks prevents tracking.

Actual `request_user_input` hook delivery remains to be verified in live Codex; a question written as ordinary final text appears as Idle, and permission hooks can run even when another hook resolves approval automatically. Stop hooks that continue a turn may briefly show Idle before the continuation prompt.

Like other tags, the last dot is saved; a fresh wrapper launch updates it to Idle.

`ong-codex` supplies brief developer instructions describing Ongleet, its CLI and the launch-session environment variables, including the distinction between a Ongleet session and a Codex conversation. These instructions leave the user's first prompt untouched. They override the configured `developer_instructions` value for this invocation; an explicit forwarded `-c developer_instructions=...` can replace them. No global Codex configuration is changed.

While the tab stays open, `ong-codex` supervises Codex and automatically resumes its latest recorded conversation two seconds after any exit, including `/quit`, Ctrl+D, errors and signals. Close the tab or Quit Ongleet to stop it. `--no-restart` runs Codex once and preserves its exit code. `--fresh` applies only to the initial launch within this wrapper invocation; automatic retries resume when an ID is saved, otherwise they start a new conversation.

Five consecutive runs lasting less than ten seconds stop the restart loop with an error. An executable launch failure also stops it. Exiting before a conversation ID is recorded (for example during startup or an update) no longer prevents restarting. This does not recover unsent drafts or in-flight work, and cannot restart a killed wrapper or a stopped application.

Failed terminal launches and nonzero `ong-codex` exits retain their existing startup eligibility. The next application launch retries eligible open tabs with their saved commands and conversation mappings; no timed retry loop is added for a missing executable. Explicit Stop, closing a tab, and successful wrapper exits clear startup eligibility. Tabs already marked stopped by an older version must be reopened once to become eligible again.

Arguments are optional: use `args: ["--", "--model", "MODEL"]` to forward Codex options. To deliberately replace a conversation, run the standalone helper with the same session/tab IDs and `--fresh` while that tab is stopped. A configured `args: ["--fresh"]` deliberately starts a fresh conversation on every launch. A missing/unavailable Codex conversation reports Codex's error instead of silently starting a new one. Malformed mapping files also fail without resetting the file; move the damaged file aside explicitly to recover.

For use outside a configured tab, build the standalone helper with `mise exec -- cargo build --manifest-path src-tauri/Cargo.toml --offline --bin ong-codex`, then run `src-tauri/target/debug/ong-codex --session-id 12 --tab-id 34`. It uses the standard app data directory and current working directory. Use the same XDG data and Codex home settings to find the same mapping/history. This standalone command does not start the GUI or automatically restore app process containment.

To diagnose a generic Codex “Hook failed” message, launch the rebuilt application or helper with `ONGLEET_DEBUG=1`. Recording-hook errors are saved before exit in private, mode-0600 `$TMPDIR/ongleet-codex-hook-error-*.log` files (`/tmp` by default). Find recent failures with `ls -t /tmp/ongleet-codex-hook-error-*.log`; Codex does not need to display the helper's stderr.

Each file contains a timestamp, PID, executable path and error text capped at 4,096 characters; hook stdin and inherited environment are not copied. These files are created only on failure and remain until removed or the temporary directory is cleaned. Errors that prevent the helper from starting, external termination, and other hooks are not captured.

Existing sessions must be relaunched to use a rebuilt helper.

Schema version 2 originally migrated workspaces into a **Default** workgroup without changing session/tab IDs, paths, settings, selection or resume flags. Its initial root is the first saved session directory (your home directory on a fresh installation). Project IDs, names, roots, ordering, fold state and session membership are saved with the rest of the metadata. A failed migration rolls back rather than resetting data.

Schema version 3 renames workgroups to **projects** and workspaces to **sessions**, preserving IDs, directories, ordering, selection, tab definitions/openings and restart flags. Startup migrates the schema automatically while holding the writer lock and moves the configuration tree from `workgroups/` to `projects/`. Conflicting configuration trees are reported without merging or overwriting.

Existing YAML is preserved verbatim: legacy `{{workspace.*}}` / `{{workgroup.*}}` placeholders and `WORKSPACE_*` / `WORKGROUP_*` context variables remain supported alongside the new names. `ong-codex --workspace-id` remains an alias for `--session-id`. The database filename and `codex-sessions/` mapping paths stay unchanged to preserve existing data and conversation associations.

The renamed control protocol uses version 2; rebuild the GUI and CLI together.

To migrate without launching terminals, quit Ongleet and run `ongleet-gui --migrate`. Migration refuses an active metadata writer. Database migrations are transactional and failures never reset metadata.

The database is `workspaces.sqlite3` in Ongleet's app data directory, normally `$XDG_DATA_HOME/ongleet/` or `~/.local/share/ongleet/`. Versioned migrations are in `src-tauri/migrations/`. Definitions (including their kind/configuration) and open tabs are stored separately. Only explicit environment overrides are saved, never the inherited environment or terminal output in SQLite. Terminal text snapshots are stored separately as described above. New tabs persist a copy of their YAML launch configuration.

Ongleet stores configuration in `$XDG_CONFIG_HOME/ongleet/` (normally `~/.config/ongleet/`) and data in `$XDG_DATA_HOME/ongleet/` (normally `~/.local/share/ongleet/`). On first startup it moves the previous `devcenter` directories (or older `io.local.terminal-stack-prototype` directories) to these paths, preserving project YAML, database sidecars, IDs and Codex conversation mappings. Quit the previous application first. Migration refuses a live legacy writer or an existing destination rather than merging or overwriting files.

You can run `ongleet-gui --migrate` to migrate without opening a window. It is safe to repeat after a successful move. The WebKit profile moves from `io.local.devcenter` to `io.local.ongleet` before opening the window; browser storage keys migrate before editor and PR preferences load. SQLite schema 8 migrates session tag namespaces and archived configurations transactionally.

YAML executable updates preserve comments and create `.yaml.before-ongleet` backups. Custom paths, shell commands and arguments are retained and reported for manual review. Secret Service credentials copy to application `ongleet` before legacy entries are removed; conflicts fail explicitly, while a locked service retains old entries for retry.

Directory renames, SQLite version, browser keys and remaining legacy credentials independently track completion.

The short commands are `ongleet` for session/application control and `ong-codex` for Codex conversation restoration. There are no old command or environment-variable aliases. Migration updates exact bare executable names in saved terminal definitions and archives. These commands are in application terminals after rebuilding/restarting; the Ubuntu package also installs them in `/usr/bin`.

Database failures are reported rather than resetting data. An exclusive owner-only lock prevents a second app from overwriting metadata or relaunching commands twice; a second launch focuses the first window through a private activation socket. Metadata is saved as changes occur, so this version does not require a manual Save action for session/tab operations. Earlier in-memory versions did not write a database; they have no saved data to migrate automatically.

Bundled `ongleet-gui` launches from a terminal detach once startup succeeds, returning the shell prompt while the GUI runs. Launching it again activates the existing window. Use `ongleet-gui --foreground` to keep the process and native logs attached for diagnostics; redirected output is preserved when detaching. Development-server launches stay attached.

Ordinary React renders do not recreate the terminal. The window close button, native window-manager close and Application menu **Quit** share the same confirmation, plugin save and immediate shutdown path. Cancelling keeps the window and terminals running. Confirming terminates managed processes and exits; restarting launches eligible commands as fresh processes under the restart policy above. Launching the same binary again or using `src-tauri/target/debug/ongleet-gui --show` activates an existing instance. `--show` fails if the app is unavailable and never starts it.

Each terminal joins a private cgroup before the requested executable runs. Confirmed tab/session closure and explicit Quit use immediate SIGKILL for the whole cgroup, including ordinary detached/setsid descendants, and wait for cleanup. Window closure uses the same immediate cleanup. Once cleanup starts, there is no graceful shutdown interval: save application work before confirming.

One shared watchdog per Ongleet instance cleans up each terminal's cgroup after command-leader exit, or all terminal groups after application death. It starts with the first terminal and ends with the application; there is no persistent daemon. If the watchdog dies unexpectedly, Ongleet stops its terminal groups and requires an application restart before launching more terminals. This is lifecycle containment, not a security sandbox against same-user programs deliberately moving into another cgroup or delegating work to external services.

The control socket is mode 0600 under `/run/user/<uid>` (required owner-only), validates peer UID on both ends, and accepts versioned bounded JSON requests. Ubuntu packaging provides the desktop launcher; launching the same executable already performs activation.

## Claude Code conversation restoration

Install Claude Code so `claude` is on PATH. The shipped **Claude** action uses this configuration. For existing projects, add the entry to the actions list.

```yaml
actions:
  - id: claude
    name: Claude
    kind: terminal
    config:
      agentReceiver: true
      executable: ong-claude
      args: []
```

`ong-claude` is the Claude Code counterpart of `ong-codex`. It records the
conversation ID through invocation-local hooks and resumes that exact conversation
with `--resume` when the tab starts again. Separate tabs keep separate mappings in
`claude-sessions/`, including across archives. It appends Ongleet CLI/context
instructions using `--append-system-prompt`, preserving the user's initial prompt.
The wrapper does not edit Claude settings files or bypass Claude permissions.
Hook behavior follows the [Claude Code hooks reference](https://code.claude.com/docs/en/hooks).

The shared supervisor restarts Claude two seconds after exit, resuming the saved
conversation. Five rapid exits stop retries. Close the tab to stop the supervisor;
`--no-restart` runs once and preserves the exit code. Use `--fresh` to start a new
conversation on the first attempt, and `--` before forwarded Claude options.
Explicit `--session-id ID --tab-id ID` also permits standalone use.

The **Claude** sidebar indicator tracks Working, Question (`AskUserQuestion`),
Approval, Idle and Stopped independently of Codex. `SessionStart` enables queued
input after setup; until then CLI/SDK submissions are rejected without writing.
Failed tools release their matching waits. API failures and idle notifications
clear activity without incrementing completed-response notifications. Claude does
not provide Codex's interrupt hook: an interrupted turn may remain Working until
an idle notification or the next lifecycle event. Disabling hooks in Claude also
disables restoration/activity recording. Native tests with a fixture CLI verify
the integration; real Claude model requests need separate acceptance.

Build the standalone helper with
`mise exec -- cargo build --manifest-path src-tauri/Cargo.toml --offline --bin ong-claude`.
Like `ong-codex`, it needs a running Ongleet instance for application CLI operations.

## OpenCode conversation restoration

Install OpenCode v2 on the machine running the Ongleet server (tested with
2.6.6). Choose **OpenCode** from **New tab**. Existing project actions are
preserved; add this entry under `actions:` if needed:

```yaml
- id: opencode
  name: OpenCode
  kind: terminal
  config:
    agentReceiver: true
    executable: ong-opencode
    args: []
    env: {}
```

`ong-opencode` runs `opencode --standalone` so each tab's tools inherit its
Ongleet environment. A [TUI plugin](https://opencode.ai/docs/build/plugins/cli)
loaded via `OPENCODE_CLI_CONFIG_CONTENT` tracks the selected root conversation,
work, questions, permissions and successful responses. No OpenCode configuration
files are edited. The wrapper stores the conversation ID and activity under
`opencode-sessions/` in Ongleet data. OpenCode owns the transcript.

The wrapper restarts after two seconds, stopping after five rapid exits.
Use `--no-restart` for a single run, `--fresh` to discard the saved ID on the
first launch, and `--` before extra TUI options. Session, server and initial
prompt options conflict with automatic restoration. From a shell, supply
`ong-opencode --session-id ID --tab-id ID` using Ongleet's numeric IDs.

## External actions

In **Edit project → Actions**, choose **External command** as the action type. Use the **Actions** button beside **New tab** to launch it. New tab lists terminal actions only, and new sessions automatically start the first terminal action even when external actions precede it. A project needs a terminal action to create a session.

External commands launch without a PTY or application tab. They inherit the desktop app's environment, apply common project variables and then action-specific overrides, and default to the session directory. Launch errors and nonzero exits are reported while the frontend is connected; stdout/stderr are discarded. Launch acceptance does not ensure a visible window, particularly for applications that delegate to an already-running instance. Install/configure the external application yourself; actions never modify shell configuration.

Example entries in a project's `actions` list:

```yaml
- id: vscode
  name: Open in VS Code
  kind: command
  config:
    executable: code
    args: ['--new-window', '{{session.path}}']
- id: desktop-terminal
  name: Open external terminal
  kind: command
  config:
    executable: gnome-terminal
    args: ['--working-directory={{session.path}}']
```

Use an installed executable with supported arguments. These examples require opt-in; the shipped terminal actions are the platform shell, Codex, Claude and OpenCode. Direct executable mode passes argument arrays without shell evaluation. External action executable, arguments, directory override and environment values support `{{session.path}}`, `{{session.name}}`, `{{session.id}}`, `{{project.path}}`, `{{project.name}}`, and `{{project.id}}`. Values come from current session metadata at launch, not a shell's current directory.

Substitution is a single literal pass, preserving spaces, Unicode, braces and shell metacharacters inside argument values. Unknown or unclosed placeholders fail the launch. Tilde and arbitrary environment-variable expansion are not supported. Placeholder expansion is for external actions only.

Shell-command mode instead exposes `SESSION_PATH`, `SESSION_NAME`, `PROJECT_PATH`, and `PROJECT_NAME` as reserved environment variables; for example `code --new-window "$SESSION_PATH"`. Placeholder syntax is rejected inside `shellCommand` to avoid interpolating a path into executable shell syntax. Arguments containing shell programs are still your responsibility; prefer direct executable mode. The reserved context variables take precedence over configured values of the same names. Common environment values are also interpolated when used by an external action; terminal actions keep their existing literal environment behavior.

External applications are independent of managed terminal sessions. The app does not terminate them on session close or Quit, and never restores them. Their ultimate lifetime also depends on the desktop/session manager or the launched application. The app reaps directly launched children while running and permits at most 64 outstanding direct children; launcher applications may delegate to desktop services. External processes are excluded from terminal running counts and close/Quit confirmations. These actions are explicit launches and are never run automatically on session creation or restoration.

## CLI

Build the frontend with `mise exec -- npm run build`, then the GUI and command-line executables with `mise exec -- cargo build --manifest-path src-tauri/Cargo.toml --features tauri/custom-protocol --offline`. Restart the GUI after updating it to load the control protocol. App-launched terminals prepend the executable directory to PATH, so `ongleet` is available there when built alongside the GUI.

This does not change your personal PATH or shell configuration. Explicit project/action PATH overrides take precedence, and shell startup files may replace PATH. Existing terminals retain their environment; open a new tab after restarting the updated app.

The CLI is `src-tauri/target/debug/ongleet`. Use `--help` for a short resource index, `session --help` for its command list, or `session create --help` for that command’s usage, effects and relevant defaults (`-h` also works). The separate `automation --help` topic documents JSON responses, ID discovery, exit codes and timeout/retry behavior. Help runs without connecting to the app. Outside app terminals, substitute that path for `ongleet` unless the Ubuntu package is installed:

```bash
ongleet project list
ongleet session list
ongleet session create --project 1 --name Example --directory /existing/project
ongleet session tags 2
ongleet session tag-add 2 --name Ready --dot '#22c55e' --priority 10
ongleet session tag-add 2 --name Backend --background '#1e3a5f' --dot '#60a5fa' --priority 5
ongleet session tag-remove 2 --name Ready
ongleet session rename 2 --name Backend
ongleet session directory 2 --directory /existing/other-project
ongleet session reorder 2 --position 0
ongleet session select 2
ongleet session close 2 --confirm
ongleet tab types
ongleet tab actions --session 3
ongleet tab list --session 3
ongleet tab create --session 3 --action bash --name 'Agent shell' --config '{"executable":"/bin/bash","args":[],"env":{}}'
ongleet tab rename 7 --name Backend
ongleet tab configure 7 --config '{"executable":"/bin/bash","args":[],"env":{}}'
ongleet tab close 7 --confirm
ongleet tab open 7
ongleet tab delete 7 --confirm
ongleet app show
ongleet app status
ongleet app quit --confirm
```

Every newly launched terminal receives reserved `ONGLEET_SESSION_ID`, `ONGLEET_PROJECT_ID` and `ONGLEET_TAB_ID` variables. Inside it, `ongleet tab actions`, `tab list` and `tab create --action ACTION_ID` default to that session; `session create --name NAME` defaults to that project. Explicit `--session`/`--project` takes precedence. Outside a terminal, supply the option or set the variable explicitly.

Missing/invalid context fails; the CLI never guesses from the GUI selection. Destructive commands still require explicit IDs. Context reflects launch time: project moves do not update running environments, and terminals already running before this change need relaunching.

Session tags appear in the sidebar and in `session list` / `session config`. The tag API only lists, adds/updates one name, or removes one name: `session tags ID`, `session tag-add ID --name NAME [--background COLOR] [--dot COLOR] [--priority NUMBER]`, and `session tag-remove ID --name NAME`.

Names are unique case-insensitively, trimmed and limited to 1–40 characters without controls. Adding an existing name replaces its style and priority without creating a duplicate or changing other tags. Removing a missing name succeeds without changes. Background and dot are independent optional `#RRGGBB` colors; omitted colors are absent.

Sidebar tags use plain text and a colored dot, without a border or background. The dot color takes precedence; when absent, the background color supplies the dot instead. Priority defaults to 0 (signed 32-bit integer); larger values come first, preserving existing order among ties. Up to 16 tags persist across restarts and archival/restoration. Bulk replacement is not exposed by the CLI or SDK.

IDs are stable positive integers returned by list/create, not names or list indexes. Reorder positions are zero-based within the session's project. Omitting `--directory` on creation uses the group's root; relative paths resolve from the CLI's current directory. Creating a session selects it and opens its first configured terminal action through the connected frontend, including when the window is hidden.

The response may report `starting` before that frontend launches the process; a disconnected/reloading frontend delays launch. Poll `session list` for observed process status. Directory changes affect future launches and never change an existing process's cwd or create/move/delete directories.

Project commands support `create --name NAME --root PATH`, `list`, `rename ID --name NAME`, `directory ID --directory PATH`, `fold ID`, `unfold ID`, and `close ID` (empty groups only). `session move ID --project ID` changes membership while preserving running processes. UI and CLI call the same Rust registry methods; successful CLI changes refresh the sidebar automatically.

Commands print readable text by default; errors go to stderr. For scripts, pass `--json` before the resource or after command arguments: successes are JSON on stdout (`{"ok":true,"data":...}`) and failures are JSON on stderr (`{"ok":false,"error":{"code":"...","message":"..."}}`). For example, `ongleet --json tab list`. Help remains plain text. Exit codes: 0 success, 2 invalid arguments/request, 3 application unavailable, 4 missing ID, 5 confirmation required, 6 operation failed, 7 permission denied, 8 protocol/size/timeout, 9 `tab wait` timeout, 10 terminal exited, closed or restarted during `tab wait`.

Running-session closure and Quit require `--confirm`; without it no process is terminated. A timeout can occur after a mutation was committed: check state before retrying a creation.

Project and session configuration uses the same private socket:

```bash
actions_file=$(mktemp /tmp/ongleet-actions.XXXXXX.yaml)
ongleet --json project config 2 | jq -r '.data.yaml' > "$actions_file"
vim "$actions_file"
ongleet project configure 2 --file "$actions_file"
ongleet session config 12
ongleet session configure 12 --name "Feature work" --directory /path/to/existing/directory --project 2
ongleet session pull-request 12 --target https://github.com/owner/repository/pull/123
ongleet session pull-request 12 --target owner/repository --number 123
ongleet session pull-request 12 --target none
```

Use IDs from `project list` and `session list`. Configuration commands require explicit IDs and do not follow GUI selection. `project config` returns metadata and verbatim actions YAML (including common `env`); `project configure` replaces the complete document after validation, using the same atomic save as the GUI.

The file limit is 64 KiB; the encoded socket request limit is 128 KiB. Use `project rename` and `project directory` to change the name or root. `session configure` updates the supplied description (`--description TEXT`), name, directory and/or project together, preserving omitted properties, tab definitions and running processes. Directory changes apply to future launches. `session config` includes the linked pull request; association changes neither contact GitHub nor open a PR tab.

Existing `tab actions` / `tab create` calls reload saved project actions.

Ordinary commands never start the app. Only `ongleet app start` starts the sibling GUI executable, or use `app start --executable /path/to/ongleet-gui`. Existing instances are reused. It needs the same desktop session, user and XDG data directory as the GUI. The CLI itself runs without a display and never opens SQLite.

Tab IDs and action IDs above are examples: use the IDs returned by your app and `tab actions --session ID`. This command returns the project's available tab action IDs, names, plugin kinds, versions and copied configurations, excluding external commands and unavailable plugins. `tab types` returns each built-in plugin's configuration schema, defaults, constraints and valid JSON examples. `tab create` copies a configured plugin action and opens a fresh tab.

Optional `--name` and `--config JSON` override its name and complete configuration before the first launch. Configuration is a replacement object, not a patch; omitted fields use plugin defaults. Both creation and later configuration use the same plugin validators. The complete encoded CLI request must fit below 128 KiB. `tab rename` changes its name; `tab configure --config JSON` replaces its plugin configuration (terminal changes apply to future launches). `tab list --session ID` includes open and closed definitions, configuration, selection, restart eligibility and observed status. `tab close` keeps the active definition for `tab open`; `tab delete` / `tab archive` moves it into Archives for 30 days.

Both require `--confirm` when a terminal is running and preserve working files. `session close` / `session archive` archives the entire session. Tab reorder/select are also available. Session list includes open tab IDs/names/statuses; terminal text input uses `tab input`; bounded terminal buffer reads use `tab state` on attached open tabs.

## Checks

Use `mise exec -- npm run format` to format supported source and documentation
files with Prettier, and `mise exec -- npm run format:check` to check formatting
without changing files. Rust formatting remains managed by `cargo fmt`.

```bash
mise exec -- npm run format:check
mise exec -- npm run build
mise exec -- npm run check:wasm
mise exec -- npm run check:terminal-reuse
mise exec -- npm run check:rendering
mise exec -- npm run check:engine-loader
mise exec -- cargo check --manifest-path src-tauri/Cargo.toml --offline
mise exec -- cargo test --manifest-path src-tauri/Cargo.toml --offline
```

Offline Rust commands require a populated Cargo cache; omit `--offline` for the initial fetch. `check:wasm` uses the exact installed WASM and production byte adapter. It checks split UTF-8 and escape sequences, alternate-screen restoration, mouse/paste modes, terminal replies, oversized-chunk rejection, 100,000 output lines with bounded scrollback, and resizing. It does **not** certify browser rendering, keyboard input, clipboard behavior, or interactive Codex.

The Rust checks use actual Linux PTYs and a Tauri channel callback to exercise byte transport, explicit environment overrides, exit status, ACK backpressure, resizing, input, launch failures, and termination of a child in a separate job-control group. Session/tab checks cover identities, ordering/selection, directory non-mutation, independent sibling PTYs, literal arguments versus explicit shell syntax, directory inheritance/overrides, and confirmation before closure.

A login-shell integration test may require running outside a restrictive sandbox if the user's shell startup files need desktop access. The rendering check uses real independent Ghostty engines and an instrumented drawing boundary to verify hidden output updates without drawing and redraw on return; native visual behavior still needs manual checks.

Use [the native validation checklist](VALIDATION.md) before proceeding to the full application. Findings and design boundaries are in [the stack evaluation](STACK.md).

## Development server unavailable

The development WebView loads terminal WASM lazily when a terminal frontend connects. If Vite has stopped, an already-open window can still display its interface but cannot fetch the terminal engine. Start the app with `mise exec -- npm run tauri -- dev`, which starts both Vite and the Rust app.

After a temporary asset-load failure, a new tab retries instead of retaining the failed engine request. If restarting the whole development app, close the previous window using its confirmation flow first. Installed builds load their bundled assets and do not require Vite.

## Native stability checks

The repeatable [native validation procedure](VALIDATION.md#reproduce-native-terminal-checks) runs an isolated bundled Tauri application through WebKitGTK WebDriver, using temporary metadata instead of your saved sessions. It covers reload/reconnection, hidden output, native clipboard shortcuts, actual PTY resizing, repeated tab creation and unsent Codex prompt editing. A special frontend build exposes bounded diagnostics only for that test mode; normal builds contain no validation bridge.

The browser mouse adapter forwards reports to terminal applications; the isolated Wayland curses check passes. Native pointer selection/copy, image/file clipboard detection and OSC 8 link activation also pass on this host. Actual Codex image attachment and remaining manual/X11 checks are still open; the full terminal validation gate is not complete. Closed-tab cell reuse was reproduced and the app resets new emulators after their initial fit before attaching output. No terminal engine was replaced.

## Frontend plugin SDK

Terminal, Files and Pull request use the scoped JavaScript SDK backed by reusable Rust core services. Bundled JSON manifests drive frontend registration, configuration validation and CLI discovery. The SDK example demonstrates filesystem, literal subprocess arguments and versioned storage without a Rust provider. See [plugin development](PLUGINS.md) for the API, persistence/migration contract and adding capabilities.

### Sending terminal text

```bash
ongleet tab input 42 --text 'echo hello'
ongleet tab input 42 --text 'echo hello' --enter
```

Use a running terminal tab ID from `tab list --session ID`. Input works while hidden and does not require a connected frontend. Text is sent verbatim as UTF-8; `--enter` appends a carriage return. Embedded newlines/control characters retain their terminal meaning, so multiline text may execute commands even without `--enter`.

Each request accepts at most 8 KiB including Enter and uses the existing bounded PTY input queue. Errors report oversized input, unavailable terminals or a busy queue. Success acknowledges the PTY write, not command completion. After a timeout or write failure, input may have partially or fully arrived; inspect the terminal before retrying.

The response includes `data.token`, captured before the write. Use it with
[`tab wait`](#waiting-for-terminals-and-agents) to wait for work that this input started.

### Sending keys

```bash
ongleet tab keys 42 escape
ongleet tab keys 42 ctrl+c
ongleet tab keys 42 down down enter
```

Key names: `enter`, `tab`, `shift+tab`, `escape`, `backspace`, `delete`, `insert`,
`home`, `end`, `pageup`, `pagedown`, `up`, `down`, `left`, `right`, `f1`–`f12`,
`space`, `ctrl+LETTER` (and `ctrl+[ \ ] ^ _ ? @`), `alt+KEY`, modifier
combinations on cursor, navigation and function keys (`ctrl+right`,
`shift+pageup`), or one literal character such as `y`. At most 32 keys per
request; an unknown name rejects the whole request before anything is written.

Keys use xterm legacy encodings. Arrows, Home and End follow the terminal's DEC
cursor key mode, read from the live Ghostty emulator; Kitty keyboard protocol
encodings are not produced. Each key is a separate write, 50 ms apart, so a lone
Escape is not merged with the following key. Unlike `tab input`, keys bypass
agent startup gating, so `escape` or `ctrl+c` can interrupt an agent at any
time. Keys require an open terminal tab (hidden tabs work, and on-demand tabs are
attached); success acknowledges writes, not their effect. The response includes
`data.token`.

### Waiting for terminals and agents

```bash
token=$(ongleet --json tab input 42 --text 'Review the diff' --enter | jq -r .data.token)
ongleet --json tab wait 42 --after "$token" --until settled --timeout 900
ongleet tab state 42 --args '{"lines":200}' --json

ongleet tab input 43 --text 'npm test' --enter
ongleet tab wait 43 --until exited --output 'Tests: .* passed'
```

`tab wait` blocks until one condition holds, without polling:

- `--until STATES`: a comma list of `idle`, `working`, `done`, `blocked`, `error`,
  `settled` (any of idle, done, blocked or error) and `exited`. States come from
  `ong-codex`/`ong-claude`/`ong-opencode` hooks or from [OSC 7501](#common-program-status-osc-7501)
  reports, ranked like the sidebar (blocked, error, done, working, idle). Agent
  wrappers report idle when a turn ends. Programs without
  status reports only support `exited` and `--output`.
- `--output REGEX`: a multi-line regular expression (1 KiB maximum) matched against
  the last `--lines` lines (default 50, maximum 500) of the terminal screen, read at
  most four times per second after the frontend consumes new output.

With `--after TOKEN` (from `tab input`, `tab keys` or a previous `tab wait`), a
state only counts when it began after the token, and `--output` is checked only
once output arrived after it. This prevents an agent that is still idle from
satisfying the wait before it starts working. A quick working-then-idle turn still
counts: OSC transitions are counted as they are parsed, and wrapper hooks count a
newly completed response. Without a token, the current state or screen can match
immediately. A matching screen line may still be older than the token, so prefer
patterns that only new output produces.

The result contains `reached` (the state name, `exited` or `output`), the current
`state`, blocked `kind` (`permission`, `question` or `auth`), `exited` code, the
`match` (at most 1 KiB) and a new `token`. `--timeout` defaults to 600 seconds
(maximum 86,400) and exits with code 9 (`wait_timeout`). Process exit ends the wait
with code 10 (`terminal_ended`) unless `exited` was requested; closing the tab,
restarting it or quitting the application also ends it with code 10. A token is
bound to one terminal runtime: after a restart it can no longer be used.

The CLI waits in server slices of at most 20 seconds, so a wait never holds a
control worker for long; at most four waits run at once and others fail with `busy`.
`idle` means the agent finished its turn, not that the task succeeded: read the
screen or the agent's output to decide what to do next.

Bundled JavaScript plugins can use `sdk.pty.sendText(runtimeId, 'echo hello', { enter: true })` for their own attached terminal. `sdk.pty.input(runtimeId, bytes)` stays available for raw bytes. This SDK is scoped to the calling tab; it is not a standalone Node.js client.

### Investigating native crashes

Launch a rebuilt GUI with `ONGLEET_DEBUG=1 ongleet-gui --foreground` (development: `ONGLEET_DEBUG=1 mise exec -- npm run tauri -- dev`). Quit any existing instance first: launching again only shows the running process and cannot enable its diagnostics.

Debug mode writes timestamps, WebKit resource/load and process-termination events, window/app lifecycle events, SDK operation names and durations, and a 30-second GUI heartbeat with resident memory/thread counts. On Linux, each heartbeat also includes GUI peak resident memory, virtual memory, swap usage, system total/available memory, total/free swap and kernel memory pressure counters when available. GUI counters exclude WebKit and terminal child processes; these snapshots can reveal trends but do not establish a crash cause. Logs live in `$XDG_DATA_HOME/ongleet/` (default `~/.local/share/ongleet/`): `debug.log` and `debug.previous.log`, each capped at about 4 MiB. Startup preserves the preceding log; rotation replaces the older backup. Writes are unbuffered so completed breadcrumbs survive a process abort. Logging is best effort and may skip concurrent events. SDK completion records indicate that an operation returned or unwound, not whether it succeeded.

These files exclude SDK payloads, URLs, credentials and terminal contents. To retain native allocator/GTK messages as well, launch with `ONGLEET_DEBUG=1 ongleet-gui --foreground 2>ongleet-native.log`; this separate stderr capture is not rotated. After a crash, preserve both debug files, stderr capture if used, and Ubuntu's `/var/crash/_usr_bin_ongleet-gui.1000.crash` before restarting repeatedly. Breadcrumbs help correlate activity; heap corruption still requires a core dump or instrumented reproduction to identify the original invalid access.

## License

Ongleet source code is licensed under the [MIT License](../LICENSE). Third-party
dependencies retain their respective licenses.

## Appearance

**Application → Configure… → Appearance** offers six bundled presets for the app, Files editor,
Diff viewer and new terminals, plus an optional terminal override and interface language. Save the configuration
to apply changes; the global YAML also accepts these settings. Ongleet Original remains the default. Existing terminal cell colors
retain their launch palette because Ghostty 0.4.0 lacks live recoloring; cursor,
selection and canvas background update immediately. See [appearance details and
validation](APPEARANCE.md).

### Agent recipients

Enable **Receive agent messages** in a terminal's configuration to offer it as an
agent recipient. Ordinary terminals are excluded even when they accept `send-text`.
The bundled Codex, Claude and OpenCode actions enable this setting; existing tabs and custom actions
can enable it explicitly.

Files, Notes and Diff use the same agent selector. A single available agent is
selected automatically. Acknowledged sends remember the recipient for the session
in local WebView preferences, including across application restarts. Each Diff
discussion also remembers its own recipient. With several agents, a missing
remembered recipient requires another choice. The recipient remains visible and
can be changed before sending. Failed or ambiguous sends are never retried automatically.

After an acknowledged send, Files, Notes and Diff display the recipient's live
activity: working, awaiting a reply or approval, idle, stopped or unavailable.
The bundled wrappers supply these states through hooks. Agents without activity
reporting show “Agent activity unavailable”. Updates follow metadata events,
without polling or reading terminal output. “Idle” describes the agent's current
state; it does not certify completion of the particular message sent.

### Agent message queues

Files, Notes and Diff discussions share one FIFO per recipient agent in a session.
When the agent is known to be idle, **Send** submits the message; otherwise the
button reads **Add to queue**. The queue saves the prepared text and context at
that moment. Later source edits do not rewrite queued messages.

After each acknowledged send, automatic delivery waits to observe work (including
a question or approval wait) and then a return to idle before sending the next
message. Repeated idle reports cannot release a second message. Agent activity is
checked again just before an automatic write. This is observed activity, not a
request-specific completion guarantee; a missed work/idle transition leaves the
next message waiting. No timer guesses that the agent has finished.

Expand **Queue (N)** under the agent selector to inspect messages, edit, remove,
pause/resume or explicitly **Send now**, which bypasses the activity wait. Editing
pauses the queue; resume when ready. A message already being sent cannot be edited
or removed. Different agents have independent queues. Closing a source tab leaves
its captured messages intact; another attached sender in the same session can
continue the queue. Missing or stopped agents and unknown activity pause delivery.
Agents without activity hooks can use the explicit **Send now** action.

Queues are stored in local WebView preferences, limited to 20 messages per agent,
64 messages overall, and 8 KiB per message including Enter. They run only while
Ongleet is open and a sending tab is attached. After reload/restart, saved messages
remain paused until **Resume queue**. An interrupted or ambiguous write is marked
uncertain and blocks the queue: check the agent, remove that record, then resume.
There is no automatic retry. Unavailable agents with pending messages remain in
the recipient selector so their queues can still be inspected or cleared.

The GUI queue does not change the direct CLI/SDK `send-text` and Diff
`send-comment` interactions: those still acknowledge immediate writes.

## Session lifecycle scripts

In **Edit project → Actions → Session hooks**, configure scripts before session
archiving and permanent deletion. Global settings provide templates copied to newly
initialized projects; existing projects keep their own settings. YAML equivalent:

```yaml
hooks:
  beforeArchive: './scripts/stop-session.sh'
  beforeDelete: './scripts/cleanup-session.sh'
```

Scripts use the platform shell, inherit the application environment and project
common environment, and run in the session directory. Reserved variables override
project values: `SESSION_ID`, `SESSION_NAME`, `SESSION_PATH`, `PROJECT_ID`,
`PROJECT_NAME`, `PROJECT_PATH`, and `ONGLEET_SESSION_EVENT` (`beforeArchive` or
`beforeDelete`). Quote variable expansions in scripts.

Archiving runs the script before stopping terminals. Permanent deletion runs its
script before removing application artifacts, including automatic expiry after
30 days. Individual tab operations, terminal stops and application Quit do not run
these scripts. Hooks use the project's current configuration, even for archived
sessions. Missing project configuration means no hook.

Failure, timeout (20 seconds), or excessive output (64 KiB per stream) blocks the
operation and reports an error. Failed expiry cleanup stays available for retry.
Scripts must be safe to retry: a crash or failed operation can lead to another
execution. Output is captured; nonzero exit errors include stderr. A successful
script does not change Ongleet's rule that metadata cleanup itself never deletes
session working directories; any directory removal must be explicit in your script.
