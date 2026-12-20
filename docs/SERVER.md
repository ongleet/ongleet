# Standalone Ongleet server

The standard desktop package still starts and stops its own local server.
Use the separate foreground executable to keep terminals alive between desktop
sessions, or to run the workspace on a Linux host without a graphical session.
Use matching client and server builds. One desktop can attach at a time.

## Build and run

Build the Linux web package from a clean checkout. Node and Zig are build
dependencies. The deployed executables require neither Node nor a graphical
runtime. Vite empties and rebuilds `dist` before Cargo embeds it. For a minimal
headless build skip npm, use `--features server` and omit Zig and the web steps.

```sh
mise exec -- npm ci
mise exec -- npm run build
mise exec zig@0.17.1 -- cargo build --manifest-path src-tauri/Cargo.toml --release --locked \
  --no-default-features --features web,native-vt \
  --bin ongleet-server --bin ongleet --bin ong-codex --bin ong-claude --bin ong-opencode
cd src-tauri/target/release
tar -czf ongleet-server-linux-x86_64.tar.gz ongleet-server ongleet ong-codex ong-claude ong-opencode -C ../../.. licenses/ghostty
```

Copy the archive to a compatible Linux x86-64 host. Extract the four binaries
together. Run as the workspace user in a session with a private runtime
directory and delegated systemd cgroup v2. The existing Linux watchdog and
PTY confinement requirements still apply. Plugin credentials require an
unlocked Secret Service on the server. An unavailable keyring leaves legacy
credentials untouched.

```sh
tar -xzf ongleet-server-linux-x86_64.tar.gz
./ongleet-server
```

The foreground process prints its private socket address. Keep that process
running independently of the desktop and any temporary tunnel. From a second
shell on the server, use `./ongleet-server --print-socket` to print the expected
address without starting a second instance. Run `./ongleet app status` to
check the live server and `./ongleet app quit --confirm` to stop it and its PTYs.
The CLI always targets the workspace on the machine where the CLI runs.

## Firefox over SSH

Start the standalone service independently. For native screen restoration set
`ONGLEET_TERMINAL_ENGINE=server` on that service. The browser gateway runs
only for the lifetime of the foreground SSH command. Check the socket path once
for the target account and workspace.

```sh
ssh ovh2 '~/.local/bin/ongleet-server --print-web-socket'
```

With UID 1001 and the default data directory, run the following locally.

```sh
ssh -T -o ExitOnForwardFailure=yes \
  -L 127.0.0.1:8765:/run/user/1001/ongleet-web.sock \
  ovh2 '~/.local/bin/ongleet-server --web-session'
```

Use the printed link in Firefox. Keep the terminal open. Enter prints a fresh
two-minute, single-use link. Reload the existing tab to reuse its session.
A successful new exchange replaces the previous reload credential. Close the
other client before retrying a busy workspace. Ctrl+C ends the tunnel and
invalidates browser access. PTYs continue on the standalone service.

Use the exact loopback address. For another local port change both the forward
and the remote command, e.g. `--web-session --port 9876`. SSH must allow Unix
socket forwarding. Keep stdin open and avoid SSH multiplexing that could leave
a forward behind. An optional local shell alias using an existing SSH host is

```sh
alias ongleet-web='ssh -T -o ExitOnForwardFailure=yes -L 127.0.0.1:8765:/run/user/1001/ongleet-web.sock ovh2 "~/.local/bin/ongleet-server --web-session"'
```

Treat links as secrets. Use a trusted browser profile and a dedicated local
port. The page removes the fragment and exchanges it for an in-memory server
grant stored in the tab's sessionStorage. The gateway checks Host and Origin,
restricts HTTP assets to the bundled page and assets, and requires the grant
during WebSocket upgrade. Only bundled plugins load. Native window actions,
external applications and local file opening are unavailable. Use the remote
picker and browser clipboard. Click **SSH · Web** to request notifications.

If the tab stops sending messages for 60 seconds the gateway detaches it.
Inspect the terminal before repeating any input. The client never resends
unconfirmed keystrokes. Unsaved editor content stays in the open page during
a disconnect. Copy drafts before reloading or replacing the tab.

### Web validation

After building the package, run these checks on Linux. The integration test
uses an isolated workspace with Python websockets 15 or newer. The optional
browser step uses Firefox, geckodriver and socat on loopback ports 18444 and 18765. Run it in the user's delegated cgroup.

```sh
mise exec -- node scripts/check-web-transport.mjs
mise exec -- cargo test --locked --manifest-path src-tauri/Cargo.toml --no-default-features --features web --lib web::tests
CHECK_FIREFOX=1 systemd-run --user --scope -p Delegate=yes python3 scripts/check-web.py
```

## SSH profiles

On Linux or macOS, the desktop can open a dedicated OpenSSH tunnel to an
already running standalone server. Use an SSH alias with a verified host key
and noninteractive authentication, such as a key loaded in your SSH agent.
The desktop must have access to the agent. Test the alias and get the
remote socket address using the actual location of the server binary.

```sh
ssh my-host '~/.local/bin/ongleet-server --print-socket'
```

Create `profiles/work.yaml` in the desktop's Ongleet configuration directory
(on Linux, usually `~/.config/ongleet/profiles/work.yaml`). Replace the
example socket with the exact path printed above.

```yaml
ssh: my-host
socket: /run/user/1001/ongleet-0123456789abcdef.sock
```

Use a separate file for each host or workspace. Names start with a letter
or digit and may contain dots, underscores or hyphens. The SSH field takes
an alias or `user@host`. Configure ports, identities and jump hosts in
OpenSSH. Keep credentials out of these files.

```sh
ongleet-gui --list-profiles
ongleet-gui --profile work
ongleet-gui --profile work --show
```

Use `ongleet-gui --profile work` as a desktop shortcut command. Explicit
profiles take precedence over `ONGLEET_SERVER` and `client.yaml` for that
launch. Running without a profile keeps the usual connection settings.
A failed profile exits without starting a local workspace. For diagnostics,
run the same command in a terminal. Unknown host keys and password prompts
require setting up the SSH connection outside Ongleet first.

Ongleet uses a fresh Unix socket in the private runtime directory and
starts OpenSSH without a remote command or agent forwarding. Closing the
desktop stops its SSH process and removes the socket. Other tunnels and
the standalone server continue running. If the connection drops, reopen
the profile. The public CLI still addresses the local machine.

## Choose a desktop connection

Set `server` in the desktop's `client.yaml` in the Ongleet configuration directory.
On Linux this defaults to `~/.config/ongleet/client.yaml`. Restart Tauri to
apply changes. The `ONGLEET_SERVER` environment variable overrides the file.

| Value                           | Behavior                                                                        |
| ------------------------------- | ------------------------------------------------------------------------------- |
| `auto` or no configuration file | Reuse the local instance or launch a managed server.                            |
| `local`                         | Require an already running standalone server for the same local data directory. |
| Absolute Unix socket path       | Connect to an existing forwarded socket on Linux or macOS.                      |

For a local standalone server, the entire file can be one line.

```yaml
server: local
```

For a remote host, use the local end of your existing SSH tunnel.

```yaml
server: /run/user/1000/ongleet-remote.sock
```

Replace the example path with the actual local socket. Use a private directory
owned by the desktop user. The tunnel must forward a Unix socket to the
desktop endpoint printed by the server, separate from the public CLI endpoint.
For example, where OpenSSH permits Unix socket forwarding, run this on Linux
in a separate shell with a fresh local socket name.

```sh
remote_socket=$(ssh my-host '~/bin/ongleet-server --print-socket') &&
ssh -N -o ExitOnForwardFailure=yes \
  -L "$XDG_RUNTIME_DIR/ongleet-remote.sock:$remote_socket" my-host
```

Adjust the remote binary location and host alias. For a one-off client launch
in another shell, run `ONGLEET_SERVER="$XDG_RUNTIME_DIR/ongleet-remote.sock" ongleet-gui`.
An explicit connection failure exits without launching a local workspace.

## Ownership and trust

Only connect to a trusted account and trusted plugins. The desktop runs code
from the server's installed plugin catalog. SSH authenticates the remote host
and account. Ongleet checks the local OS peer at each end of the tunnel.
The protocol has no network listener or independent remote authentication.

Through a forwarded socket, project, session and plugin pickers browse the
server filesystem. Enter an absolute path or navigate from the server home
folder. **New folder** creates and opens one subfolder in the current directory.
Canceling the picker leaves the new folder on the server. Selecting a file returns its server path without downloading it.
Opening server files in local applications remains unavailable. The editor, terminals, Git, plugin services, configuration
and secrets use the server's environment. Clipboard and window geometry stay
on the desktop.

Closing Tauri saves pending edits and disconnects from a standalone server.
The server continues reading PTYs indefinitely, with the same 4 MiB replay
budget per terminal. Reopening the desktop restores the screen in the
background and displays it in one update. The desktop does not send old
keystrokes to the running process. If a tunnel breaks, restore it and reopen
the desktop.
A managed server retains the usual confirmation and two-minute crash grace
period. No login service is installed in either mode.

## Experimental Linux native VT build

Build with `mise exec zig@0.17.1 -- cargo build --locked --release --manifest-path src-tauri/Cargo.toml --no-default-features --features server,native-vt`.
This optional feature links libghostty-vt statically. The Rust bindings
(ghostty-vt and ghostty-vt-sys 0.9.0, Apache-2.0) pin Ghostty vt-1.0.1
(MIT, 108cacb17ed8990840cd14abfce43d8ed8503ca1). Their GHOSTTY.lock
checks SHA-256 for the source and dependency archives. For offline builds,
cache Cargo dependencies and set GHOSTTY_RELEASE_DIR to a directory with
libghostty-vt-1.0.1.tar.gz and libghostty-vt-1.0.1-deps.tar.gz from
https://release.files.ghostty.org/libghostty-vt/1.0.1/ . No runtime download
is required. Preserve the notices in licenses/ghostty when distributing.

For a disposable test profile, launch the feature-enabled server with
`ONGLEET_TERMINAL_ENGINE=server`. Leaving it unset uses the legacy path.
The setting applies at PTY creation. The native worker follows PTY reads
and resizes. When detached, it handles terminal queries and serves
`tab state` and `tab wait --output`. The connected desktop still uses
Ghostty WASM and supplies replies. After journal overflow it receives
a bounded VT export of the active screen and up to 2,000 history lines.
An export cannot preserve both screen buffers or all partial escape sequences.
Keep the legacy default until the grid transport and renderer are validated.

For the Linux desktop build with native support and license notices, run
`mise exec zig@0.17.1 -- npm run package:deb -- --features native-vt --config src-tauri/tauri.native-vt.conf.json`.
For a standalone archive add `native-vt` to the server feature list and
include `licenses/ghostty` alongside the four executables.
