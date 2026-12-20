# Ongleet

**An agent-first IDE. A workspace you and your agent can both drive.**

Ongleet combines terminals, files, diffs, notes and pull request status in a native
Linux workspace. Use the GUI, let an agent drive through the CLI, or use both.

Agents use the CLI to organize projects and sessions, configure tabs, inspect state
and run plugin actions. Agents can also build and [install trusted local tab plugins](docs/PLUGINS.md#install-an-external-tab-without-restarting-ongleet) without rebuilding or restarting Ongleet. GUI and CLI control the same workspace.

[Get started](#get-started) · [CLI workflow](#let-your-agent-drive) ·
[Architecture](#built-for-continuity-and-control) · [User guide with screenshots](docs/USER_GUIDE.md)

The interface supports English (default) and French. Choose **Application →
Configure… → Appearance → Language**, then save the configuration. Preferences
are stored in the global YAML;
terminal output, user content, and backend diagnostics keep their original language.

## One workspace for the whole task

Organize work as **projects → sessions → tabs**. Keep agents, shells, files and
reviews in one session. Switching tasks preserves running terminals and screens.

Right-click a tab and choose **Split Right** or **Split Down**, or drag it to the
right or bottom edge of the content area. Each session supports two tab groups,
with a draggable divider and a saved layout. Move tabs between groups using drag
and drop or the tab context menu. Empty groups merge automatically. The context
menu also changes orientation or joins both groups without closing their tabs.
Splitting requires at least two open tabs.

The CLI can update the same layout with `ongleet session layout SESSION_ID
--direction right --secondary '[TAB_ID]' --ratio 0.5`; use `below` for stacked
groups, or `--direction none --secondary '[]'` to join them. `--selected TAB_ID`
sets the inactive group's selection; `tab select` activates the target's group.

| Tab              | What it brings to your workflow                                                                                                                                                                              |
| ---------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| **Terminal**     | Run your shell, Codex, Claude Code or another terminal tool with Ghostty terminal emulation. Hidden terminals keep consuming output.                                                                         |
| **Files**        | Browse a folder tree and edit with syntax highlighting, recoverable local drafts and conflict-aware saves.                                                                                                   |
| **Search**       | Find text recursively, filter paths and open matching files beside the results.                                                                                                                              |
| **Diff**         | Review branch, commit and local changes in a continuous view, with file navigation, viewed markers and discussions you can send to an agent.                                                                 |
| **Note**         | Keep autosaved Markdown notes, TODOs and agent memory in a session notebook. Tables render with aligned columns; click a cell to edit their Markdown. Agents can read and update notes with revision checks. |
| **Pull request** | Follow an explicitly linked GitHub PR, its checks and reviews alongside your work. Optionally queue a custom correction prompt to a selected agent when new reviews contain comments.                        |
| **Meeting room** | Let several agent tabs talk in one shared channel. Subscribed agents receive every message except their own, typed into their terminal once idle. Post with `ongleet room post`.                             |

Select code in Files or Diff, add a question, and **send it to an agent tab** with
its path, line range and surrounding context. Files can send unsaved buffer text,
so you can discuss a change before saving it.

Session descriptions record context for people and agents; edit them in session settings
or with `ongleet session configure ID --description "Context"`. Read them with
`ongleet session list --json` or `ongleet session config ID --json`.

Opening a tab from the interface selects it immediately. CLI tab and session creation preserves your current selection. Adding a tab to an inactive session adds an unread badge.

Tools that publish [OSC 7501 program status](docs/USAGE.md#common-program-status-osc-7501)
appear in the sidebar's Tools group and notify you when blocked, completed or failed.
Codex and Claude hooks expose the same status model while retaining their existing
input and conversation guarantees.

Session tags surface activity and review status in the sidebar. Unread notification
badges appear on tabs and show their total on each session. Codex and Claude Code responses completed
while a tab is hidden or the application is unfocused add a notification, as do
agent questions and approval requests (including OpenCode). Viewing
the tab in the focused window clears its unread count. Counts reset on app restart. Reorder sessions
and tabs, fold projects, and choose from six appearance presets shared by the app,
editor and diff viewer. New terminals use the selected palette; existing terminal
cells retain their launch colors.

![Reviewing checkout changes in Ongleet, with project navigation and tool tabs](docs/images/diff.png)

See the [illustrated user guide](docs/USER_GUIDE.md) for a walkthrough of each tool.

The default Claude action uses `ong-claude` for per-tab conversation restoration,
automatic restart and activity indicators. See the [usage guide](docs/USAGE.md#claude-code-conversation-restoration).

The [OpenCode action](docs/USAGE.md#opencode-conversation-restoration) provides
the same features through `ong-opencode` and the OpenCode v2 terminal plugin API.

## Let your agent drive

Agents discover available tools through the CLI.

```bash
# Discover the workspace and available tab configurations.
ongleet project list --json
ongleet session list --json
ongleet tab types --json

# Inside an Ongleet terminal, these use the current session automatically.
ongleet tab actions --json
ongleet tab create --action bash --name 'Test runner' --json
ongleet tab list --json

# Replace 42 with a tab ID returned by the application.
ongleet tab capabilities 42 --json
ongleet tab state 42 --json

# Send a command to a running terminal, even while it is hidden.
ongleet tab input 42 --text 'git status --short' --enter

# Prompt an agent tab, wait until its turn ends, then read the screen.
token=$(ongleet --json tab input 42 --text 'Review the diff' --enter | jq -r .data.token)
ongleet tab wait 42 --after "$token" --until settled --timeout 900
ongleet tab keys 42 escape   # Interrupt with named keys.
```

The CLI also manages project configuration, session directories, tab selection,
ordering, tags, archives and app lifecycle. Plugins declare structured
state and actions: an agent can open a file in Files, read a terminal buffer,
update a notebook, or mark reviewed files in Diff. Discover the target first:

```bash
# Use the ID of an open Files tab.
ongleet tab capabilities 43 --json
ongleet tab invoke 43 open-path --args '{"path":"/absolute/project/src/main.tsx"}' --json
```

Commands use JSON, stable IDs, validated arguments and explicit errors. GUI and
CLI share core operations, so the interface follows agent changes. Terminals
receive project, session and tab IDs through environment variables. The CLI never
guesses context from the selected tab.

Choose which agents to launch and what to delegate. Shells and manual editing
use the same workspace.

See [CLI usage](docs/USAGE.md#cli), `ongleet automation --help` and
[discoverable plugin interactions](docs/PLUGINS.md#discoverable-tab-interactions).
State and actions depend on each plugin's declared capabilities and an attached
open tab. Terminal input acknowledges a write, not command completion; `tab wait` waits
for an agent state, process exit or matching output. Inspect
state before retrying an action after a timeout.

### Predictive echo for remote typing

In a terminal’s status bar, choose **Predictive echo → Adaptive** and confirm
the warning. Each tab starts with **Off** and remembers your choice. After three
matching characters with a median response above 30 ms, Ongleet can show faint
text or preview Backspace and Delete while waiting for the program.
Moving the cursor, pressing Enter or a mismatch
restarts observation. Paste and CLI input never trigger a preview.

Keep this off when typing secrets. Some programs hide input without telling
the terminal. A preview could briefly reveal sensitive text on screen.

## Built for continuity and control

Ongleet uses **Tauri 2, React, TypeScript, Rust, SQLite and Ghostty WASM** through
pinned `ghostty-web` 0.4.0. Each layer has one role:

| Design                                                     | Benefit                                                                                                                           |
| ---------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------- |
| **Rust owns PTYs and process lifetimes.**                  | Changing tabs does not restart commands. A WebView reload reattaches to existing terminals.                                       |
| **Ghostty owns terminal parsing and screen state.**        | Shells and interactive terminal agents share a real terminal engine. Hidden tabs process output without painting.                 |
| **Bounded transport with backpressure.**                   | Terminal output moves through explicit queue and replay limits, keeping buffering bounded during heavy output.                    |
| **GUI and CLI use separate private local connections.**    | People and agents manipulate the same application state, with current-user access checks and no direct CLI database writes.       |
| **SQLite persists workspace metadata and plugin data.**    | Stable identities, layout and notes survive restart. Archives retain session and tab definitions for 30 days.                     |
| **Linux cgroups contain managed terminal processes.**      | Confirmed closure cleans up terminal descendants, including ordinary detached children.                                           |
| **Bundled plugins use a scoped SDK and shared manifests.** | Configuration schemas and declared interactions are discoverable by agents; plugins share native services and lifecycle handling. |

The desktop uses WebKitGTK rather than shipping Electron. There is no tmux layer
or persistent daemon. Installed builds bundle their frontend and terminal assets,
with no Node or Vite runtime requirement.

For a persistent workspace, use the [standalone server](docs/SERVER.md).
Open it in [Firefox over SSH](docs/SERVER.md#firefox-over-ssh) from a computer with OpenSSH and no Ongleet installation.
Start a [named SSH profile](docs/SERVER.md#ssh-profiles) with
`ongleet-gui --profile work`. The desktop opens and closes its own SSH
tunnel. Local launch and existing forwarded sockets remain available.

By default, Ongleet starts its local server automatically. If the desktop client crashes,
reopen Ongleet within two minutes to reconnect to the same processes. The server
continues reading output during that interval. If a terminal exceeds its 4 MiB
replay budget, Ongleet warns that the previous screen is unavailable and shows
new output. Commands waiting for a terminal reply may pause until reconnection.
After two minutes without a client the server cleans up and exits.

Linux users can try the [experimental native VT build](docs/SERVER.md#experimental-linux-native-vt-build)
in a separate workspace. Set `ONGLEET_TERMINAL_ENGINE=server` when starting
that build to keep a Ghostty screen on the server. While the desktop is
disconnected, use `ongleet tab state 42` or `ongleet tab wait 42 --output ready`
with your terminal tab ID. After replay overflow, the desktop can recover
the active screen and up to 2,000 history lines from a bounded snapshot.
The default build continues to use the replay behavior described above.

Restart can relaunch eligible commands as **new processes**. Ongleet starts
the selected session first and then restores one background session at a time.
Selecting another session starts it immediately and leaves running terminals
alone. Ongleet waits up to ten seconds per session for terminal startup and
Codex or Claude readiness so a prompt cannot block the rest of the queue.
Reconnecting to existing processes bypasses this queue.

Archives keep session and tab definitions for 30 days, without live processes
or terminal checkpoints.
The window close button and **Application → Quit** both save state and exit
immediately after confirmation, terminating managed terminal processes. Session
metadata operations never create, move or delete working directories.

Read the [architecture guide](docs/STACK.md) and
[engineering contracts](docs/ENGINEERING.md) for the boundaries and recovery model.

## Get started

Windows x64 executable deployment, WebView2 requirements and the separate
Windows 11 desktop checklist are documented in [the Windows guide](docs/WINDOWS.md).

Ongleet is a **Linux preview**, validated on the Ubuntu host documented
in the [native validation guide](docs/VALIDATION.md). It requires a graphical
desktop, systemd cgroup v2 delegation, `cgroup.kill` and pidfds. Other Linux setups
are not all validated. A [macOS 14+ Apple Silicon port](docs/MACOS.md) is
prepared for review; the complete Mac build and native acceptance are unverified.

Install the Ubuntu build prerequisites:

```bash
sudo apt update
sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev \
  libgtk-3-dev libssl-dev libxdo-dev libayatana-appindicator3-dev librsvg2-dev
```

Install the toolchains with [mise](https://mise.jdx.dev/) and run from source:

```bash
mise install
mise exec -- npm install
mise exec -- npm run check:host
mise run dev
```

`mise run dev` keeps persistent preview data, configuration and cache under
`~/.local/share/ongleet-dev`, `~/.config/ongleet-dev` and `~/.cache/ongleet-dev`.
It can run alongside the installed app with separate sessions and settings.
Project files, Codex configuration and desktop credentials remain shared.
Development instances still share Vite port 1420.

Create a project pointing to an existing directory, then add a session. Each new
session launches its first configured terminal action. Use the tab menu to add
more tools; **Custom tab…** lets you choose a plugin and its configuration.
Project actions are editable through a form or YAML.

Install Codex, Git and GitHub tooling separately when you need them. Ongleet does
not change your shell or Codex configuration. The bundled `ong-codex` helper adds
conversation tracking and restart/resume behavior for Codex sessions.

Complete Codex's first-use directory trust and other startup screens manually.
Until Codex reports that its prompt is ready, queued agent messages wait and
`tab input` / `send-text` reject writes without sending input. Retry rejected CLI
writes after setup. To submit previously injected text, use
`ongleet tab input ID --text '' --enter`; Enter is separated from paste processing.

To build and install a local Ubuntu package:

```bash
mise exec -- npm run package:deb
sudo apt install ./src-tauri/target/release/bundle/deb/Ongleet_0.1.0_amd64.deb
```

Use the filename emitted by the build. Launch **Ongleet** from the desktop menu or
run `ongleet-gui`; the package also installs `ongleet`, `ong-codex`, `ong-claude` and `ong-opencode` on PATH.
The package uses regular application data, separate from `mise run dev`.
Packages depend on the build host's system libraries; see
[packaging details](docs/USAGE.md#install-a-local-ubuntu-package).

## Go further

- [Illustrated user guide](docs/USER_GUIDE.md): first workspace, every main tool, settings and recovery.
- [Usage reference](docs/USAGE.md): project actions, YAML, archives, CLI, shortcuts and troubleshooting.
- [Plugin development](docs/PLUGINS.md): bundled and installable plugins, SDK, schemas and agent interactions.
- [Architecture](docs/STACK.md): runtime boundaries, persistence and bounded transport.
- [Engineering](docs/ENGINEERING.md): code map, invariants and check commands.
- [Native validation](docs/VALIDATION.md): tested behavior, reproduction steps and remaining limitations. Engine tests and builds alone do not certify desktop behavior.
- [Appearance](docs/APPEARANCE.md): presets and terminal palette behavior.

## License

[MIT](LICENSE). Third-party dependencies retain their respective licenses.

## Keyboard shortcuts

- `Ctrl+Alt+Up` / `Ctrl+Alt+Down`: previous / next session in project order, including folded projects.
- `Ctrl+Alt+Left` / `Ctrl+Alt+Right`: previous / next open tab, including split groups.
- `F6` / `Shift+F6`: next / previous region in the selected plugin; use `Tab` and `Shift+Tab` within a region.
- `Ctrl+Alt+/`: open keyboard shortcut help (also available in the Application menu); `Escape` closes it.
- Diff, outside text fields: `Alt+Down` / `Alt+Up` selects the next / previous file matching the filename filter; `V` toggles viewed (and collapses viewed files); `Enter` expands / collapses the selected file; `/` focuses the filename filter. Buttons retain their normal Enter action. Unavailable patches cannot be marked viewed, and review shortcuts pause during refresh.

Session and tab navigation wraps around. Global navigation works from editors and terminals; modal dialogs keep their own keyboard handling.
