"""Linux standalone server and WebKitGTK acceptance. Run under xvfb-run -a."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import shlex
import socket
import subprocess
import sys
import tempfile
import time

spec = importlib.util.spec_from_file_location("native", Path(__file__).with_name("check-native.py"))
native = importlib.util.module_from_spec(spec)
spec.loader.exec_module(native)
wait = native.wait_for


def profile(directory):
    env = dict(os.environ, XDG_CONFIG_HOME=str(directory / "config"),
               XDG_DATA_HOME=str(directory / "data"), XDG_CACHE_HOME=str(directory / "cache"))
    for name in ("ONGLEET_SERVER", "DISPLAY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS"):
        env.pop(name, None)
    return env


def tunnel(directory, endpoint, processes):
    # Direct stdio transport between two OpenSSH processes. No TCP listener,
    # user keys, agent, or changes to the machine's SSH configuration.
    for name in ("host", "client"):
        subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", directory / name], check=True)
    (directory / "known").write_text("fixture " + (directory / "host.pub").read_text())
    config = directory / "sshd.conf"
    config.write_text(f"""HostKey {directory}/host
AuthorizedKeysFile {directory}/client.pub
PasswordAuthentication no
KbdInteractiveAuthentication no
DisableForwarding yes
ForceCommand /usr/bin/socat STDIO UNIX-CONNECT:{endpoint}
PermitTTY no
""")
    local = directory / "tunnel.sock"
    # Non-root sshd can reject direct-streamlocal. Restrict its only command
    # to relaying the test socket over an authenticated SSH session.
    command = [
        "ssh", "-F", "/dev/null", "-T", "-i", str(directory / "client"),
        "-o", "BatchMode=yes", "-o", "IdentitiesOnly=yes", "-o", "IdentityAgent=none",
        "-o", "StrictHostKeyChecking=yes", "-o", f"UserKnownHostsFile={directory}/known",
        "-o", f"ProxyCommand=/usr/sbin/sshd -i -e -f {config}", "fixture", "relay"]
    relay = directory / "relay"
    relay.write_text("#!/bin/sh\nexec " + shlex.join(command) + "\n")
    relay.chmod(0o700)
    processes.append(subprocess.Popen(["socat", f"UNIX-LISTEN:{local},mode=600,fork", f"EXEC:/bin/sh {relay}"]))
    wait(local.exists, "isolated SSH forwarding socket")
    return local


def benchmark(browser, directory, cli, native_vt, rtt, predictive=False):
    # Synthetic keys are unique within each run. Ignore redraws of old cells.
    import statistics
    sample = "abcdefghijklmnopqrstuvwxyz0123"
    tab = cli("session", "list")["sessions"][0]["tabs"][0]["id"]
    def ready():
        try:
            return "READY0" in str(cli("tab", "state", str(tab)))
        except subprocess.CalledProcessError:
            return False
    wait(ready, "echo program", timeout=30)
    if predictive:
        selector = ".terminal-echo-setting select"
        mode = lambda: browser.js("return document.querySelector(arguments[0]+':enabled')?.value", selector)
        wait(lambda: mode() == 'off', "default echo off")
        def prompt():
            browser.js("""
              const field = document.querySelector(arguments[0]);
              field.value = 'adaptive';
              field.dispatchEvent(new Event('change', {bubbles:true}));
            """, selector)
            wait(lambda: browser.js("return !!document.querySelector('dialog[open] .primary')"), "warning")
        prompt()
        browser.click("dialog[open] button[type=submit]")
        assert mode() == 'off'
        prompt()
        browser.click("dialog[open] .primary")
        wait(lambda: mode() == 'adaptive', "save tab preference")
        browser.js("location.reload()")
        wait(lambda: mode() == 'adaptive', "restore tab preference")
        wait(ready, "replayed terminal")
    time.sleep(.15)
    browser.js("""
        const input = document.querySelector('[id^="tab-panel-"] textarea');
        input.focus();
        const canvas = input.closest('[id^="tab-panel-"]').querySelector('canvas');
        const proto = CanvasRenderingContext2D.prototype;
        const draw = proto.fillText;
        const pending = new Map();
        window.times = [];
        window.firstDraw = [];
        window.previews = [];
        const seen = new Set();
        window.starts = [];
        window.addEventListener('keydown', e => {
            if (e.target !== input || e.key.length !== 1) return;
            window.starts.push(performance.now());
            pending.set(e.key, performance.now());
            seen.delete(e.key);
        }, true);
        proto.fillText = function(text, ...args) {
            const result = draw.call(this, text, ...args);
            const preview = this.canvas.classList.contains('terminal-echo');
            if ((this.canvas === canvas || preview) && pending.has(text) && !seen.has(text)) {
                seen.add(text);
                const elapsed = performance.now() - pending.get(text);
                window.firstDraw.push(elapsed);
                if (preview) window.previews.push(elapsed);
            }
            if (this.canvas === canvas && pending.has(text)) {
                window.times.push(performance.now() - pending.get(text));
                pending.delete(text);
            }
            return result;
        };
    """)
    results = []
    for trial in range(3):
        start = time.monotonic()
        for i, key in enumerate(sample):
            time.sleep(max(0, start + i/30 - time.monotonic()))
            browser.keys(key)
        wait(lambda: browser.js("return times.length") == len(sample), "canvas echoes", timeout=8)
        times, starts = browser.js("const a=[times,starts]; window.times=[]; window.starts=[]; return a")
        assert len(starts) == len(times) == len(sample)
        assert (directory / "typed").read_text() == sample * (trial+1)
        results.extend(times)
        print(f"trial={trial} rate={(len(sample)-1)*1000/(starts[-1]-starts[0]):.1f}/s "
              f"median={statistics.median(times):.1f} last={times[-1]:.1f}", flush=True)
        if trial < 2:
            (directory / f"next{trial}").touch()
            wait(lambda: f"READY{trial+1}" in str(cli("tab","state",str(tab))), "screen clear")
            time.sleep(.15)
    first, predicted = browser.js("return [firstDraw,previews]")
    assert len(first) == len(results)
    if not predictive:
        assert not predicted
    elif rtt and rtt >= 50:
        assert len(predicted) >= 50, len(predicted)
    for name, values in [('first',first),('predicted',predicted)]:
        if values:
            print(f"{name} n={len(values)} median={statistics.median(values):.1f} "
                  f"p95={sorted(values)[int(.95*len(values))]:.1f}")
    print(f"engine={'server' if native_vt else 'legacy'} rtt={rtt} n={len(results)} "
          f"median={statistics.median(results):.1f} p95={sorted(results)[int(.95*len(results))]:.1f}", flush=True)

    if predictive and rtt >= 50:
        # Hold back PTY output so only the overlay can show the erasure.
        (directory / "next2").touch()
        browser.keys("\ue003" * 12)
        wait(lambda: (directory / "erased").exists(), "ordered Backspace burst")
        assert browser.js("return !!document.querySelector('.terminal-echo')")
        assert sample in str(cli("tab", "state", str(tab)))
        (directory / "confirm").touch()
        wait(lambda: not browser.js("return !!document.querySelector('.terminal-echo')"), "confirmed erase")
        lines = cli("tab", "state", str(tab))["state"]["data"]["lines"]
        assert sample[:-12] in str(lines) and sample[:-11] not in str(lines)
        # Keep a mismatch pending long enough to inspect the official screen.
        browser.keys("Z")
        wait(lambda: browser.js("return !!document.querySelector('.terminal-echo')"), "visible prediction")
        assert "Z" not in "\n".join(cli("tab", "state", str(tab))["state"]["data"]["lines"])
        (directory / "correct").touch()
        wait(lambda: "CORRECTED" in str(cli("tab","state",str(tab))), "correction")
        assert browser.js("return !document.querySelector('.terminal-echo')")
        browser.js("window.previews = []")
        for i,key in enumerate("abcdefghij"):
            browser.keys(key)
            time.sleep(.06)
            (directory / f"show{i}").touch()
            time.sleep(rtt/1000+.05)
        wait(lambda: (directory / "checked").exists(), "no-echo fixture")
        time.sleep(.3)
        assert not browser.js("return previews.length"), "canonical no-echo input was predicted"
        print("PASS: provisional text excluded from CLI, mismatch removed and no-echo protected")


def check(directory, binaries, use_ssh, processes, native_vt, rtt, compare, predictive, fragmented, ssh_profile):
    server = binaries / "ongleet-server"
    gui = binaries / "ongleet-gui"
    env = profile(directory / "workspace")
    endpoint = Path(subprocess.check_output([server, "--print-socket"], env=env, text=True).strip())
    host = subprocess.Popen([server], env=dict(env, ONGLEET_TERMINAL_ENGINE="server" if native_vt else "legacy"))
    processes.append(host)
    wait(endpoint.exists, "headless endpoint")

    def cli(*args):
        return json.loads(subprocess.check_output([binaries / "ongleet", "--json", *args], env=env))["data"]

    assert cli("app", "status")["pid"] == host.pid
    assert subprocess.run([server], env=env, timeout=10).returncode != 0
    forwarded = use_ssh or ssh_profile or bool(rtt)
    desktop = profile(directory / "desktop") if forwarded else env.copy()
    desktop.update(DISPLAY=os.environ["DISPLAY"], GDK_BACKEND="x11")
    config = Path(desktop["XDG_CONFIG_HOME"]) / "ongleet/client.yaml"
    config.parent.mkdir(parents=True, exist_ok=True)
    target = tunnel(directory, endpoint, processes) if use_ssh else endpoint
    if rtt:
        relay = directory / "delay.sock"
        processes.append(subprocess.Popen([sys.executable, Path(__file__).with_name("terminal-delay.py"),
                                           relay, target, str(rtt)]))
        wait(relay.exists, "latency relay")
        target = relay
    config.write_text("server: " + (str(target) if forwarded else "local") + "\n")
    profile_args = []
    if ssh_profile:
        # Stand in for OpenSSH's -L listener. Use the actual server handshake
        # and WebView, with no external hosts, keys or host configuration.
        profile_args = ["--profile", "fixture"]
        profiles = config.parent / "profiles"
        profiles.mkdir()
        (profiles / "fixture.yaml").write_text(f"ssh: fixture\nsocket: {target}\n")
        config.write_text("server: /unavailable.sock\n")
        ledger = directory / "listeners"
        shim = directory / "ssh"
        shim.write_text(r"""#!/usr/bin/env python3
import os, sys
args = sys.argv[1:]
assert args[-1] == "fixture" and "-N" in args
assert "-oStrictHostKeyChecking=yes" in args and "-oBatchMode=yes" in args
local, remote = args[args.index("-L")+1].split(":")
with open(os.environ["SSH_FIXTURE_LOG"],"a") as log:
    print(local, file=log)
os.execlp("socat","socat",f"UNIX-LISTEN:{local},mode=600,fork",f"UNIX-CONNECT:{remote}")
""")
        shim.chmod(0o700)
        desktop.update(PATH=f"{directory}:{desktop['PATH']}", SSH_FIXTURE_LOG=str(ledger))
        assert subprocess.check_output([gui, "--list-profiles"], env=desktop, text=True).strip() == "fixture"
        assert subprocess.run([gui, "--profile", "missing"], env=desktop, timeout=5).returncode != 0
        assert not ledger.exists()
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    driver = subprocess.Popen(["WebKitWebDriver", "--host=127.0.0.1", f"--port={port}"],
                              env=dict(desktop, TAURI_WEBVIEW_AUTOMATION="true"))
    processes.append(driver)
    browser = native.WebDriver(f"http://127.0.0.1:{port}")
    wait(lambda: browser.request("GET", "/status", session=False), "driver")

    def attach():
        result = browser.request("POST", "/session", {"capabilities": {"alwaysMatch": {
            "webkitgtk:browserOptions": {"binary": str(gui), "args": profile_args}}}}, session=False)
        browser.session = result["sessionId"]
        wait(lambda: browser.js("return !!document.querySelector('[aria-label=\"Create session\"]:not(:disabled)')"), "desktop")
        assert browser.invoke("application_status")["standalone"]
        assert browser.invoke("forwarded_server") == forwarded
        subprocess.run([gui, "--show", *profile_args], env=desktop, check=True, timeout=10)

    attach()
    project = browser.invoke("create_project", {"name": "Server", "rootDirectory": str(directory)})["projects"][-1]["id"]
    actions = Path(env["XDG_CONFIG_HOME"]) / "ongleet/projects" / str(project) / "actions.yaml"
    actions.parent.mkdir(parents=True, exist_ok=True)
    actions.write_text("""actions:
  - id: shell
    name: Shell
    kind: terminal
    config:
      executable: /bin/sh
      args: ['-c', 'echo $$ > terminal.pid; yes 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcd | head -c 262144; echo headless-ready; read word; echo "$word" > received; exec sleep 600']
""")
    if compare:
        (directory / "echo.py").write_text(r"""
import os, tty, time, termios
saved = termios.tcgetattr(0)
tty.setraw(0)
with open("typed","wb",buffering=0) as received:
    for trial in range(3):
        os.write(1, f"\x1b[2J\x1b[HREADY{trial}\r\n".encode())
        for _ in range(30):
            data = os.read(0, 1)
            os.write(1, data)
            received.write(data)
        while not os.path.exists(f"next{trial}"):
            time.sleep(.01)
for _ in range(12):
    assert os.read(0,1) in (b'\x7f', b'\x08')
open("erased","w").close()
while not os.path.exists("confirm"):
    time.sleep(.01)
os.write(1,b"\b \b"*12)
assert os.read(0,1)==b'Z'
while not os.path.exists("correct"):
    time.sleep(.01)
saved[3] = (saved[3] | termios.ICANON) & ~termios.ECHO
termios.tcsetattr(0,termios.TCSANOW,saved)
os.write(1,b"\r\nCORRECTED\r\n")
# Deliberately echo each character in canonical no-echo mode, so screen
# matching alone would incorrectly trust this prompt.
for i in range(10):
    while not os.path.exists(f"show{i}"):
        time.sleep(.01)
    os.write(1,bytes([97+i]))
open("checked","w").close()
time.sleep(60)
""")
        actions.write_text(actions.read_text().split("      args:")[0] +
                           "      args: ['-c', 'exec python3 echo.py']\n")
    elif fragmented:
        (directory / "fragments.py").write_text("""
import time
for i in range(400):
    print("line", i, flush=True)
    time.sleep(.005)
""")
        actions.write_text(actions.read_text().split("yes ")[0] +
                           "while [ ! -f detached ]; do sleep 0.05; done; python3 fragments.py; "
                           "echo headless-ready; read word; echo \"$word\" > received; exec sleep 600']\n")
    elif native_vt:
        # Require an actual DSR reply while the desktop is absent.
        (directory / "query.py").write_text(r"""
import os, re, select, termios, tty
saved = termios.tcgetattr(0)
try:
    tty.setraw(0)
    os.write(1, b'\x1b[6n')
    reply = b''
    while len(reply) < 32 and not reply.endswith(b'R') and select.select([0], [], [], 2)[0]:
        reply += os.read(0, 32)
    assert re.fullmatch(rb'\x1b\[[0-9]+;[0-9]+R', reply)
    assert not select.select([0], [], [], 0.05)[0]
finally:
    termios.tcsetattr(0, termios.TCSANOW, saved)
""")
        actions.write_text(actions.read_text().replace(
            "yes ", "while [ ! -f detached ]; do sleep 0.05; done; python3 query.py || exit 1; yes "
        ).replace("262144", "104857600"))
    browser.invoke("create_session", {"name": "Server", "directory": str(directory), "projectId": project})
    browser.js("location.reload()")
    if compare:
        wait(lambda: browser.js("return !!document.querySelector('canvas')"), "terminal ready")
        benchmark(browser,directory,cli,native_vt,rtt,predictive)
        cli("app","quit","--confirm")
        assert host.wait(timeout=10) == 0
        return
    pid_file = directory / "terminal.pid"
    wait(pid_file.exists, "server PTY")
    pid = int(pid_file.read_text())
    browser.js("setTimeout(()=>window.__TAURI_INTERNALS__.invoke('quit',{confirmed:false}),0)")
    wait(lambda: not cli("app", "status")["visible"], "client detach")
    assert host.poll() is None
    os.kill(pid, 0)
    try:
        browser.request("DELETE", "")
    except RuntimeError:
        pass
    if ssh_profile:
        sockets = ledger.read_text().splitlines()
        assert len(set(sockets)) == 2
        wait(lambda: all(not Path(s).exists() for s in sockets), "profile socket cleanup")
    if native_vt:
        tab = cli("session", "list")["sessions"][0]["tabs"][0]["id"]
        started = time.monotonic()
        (directory / "detached").touch()
        cli("tab", "wait", str(tab), "--output", "headless-ready", "--timeout", "30")
        state = cli("tab", "state", str(tab))["state"]["data"]
        assert "headless-ready" in "\n".join(state["lines"])
        assert state["totalLines"] <= state["rows"] + 2000
        if fragmented:
            assert "line 399" in str(state["lines"])
        else:
            print(f"Detached PTY through CLI {100/(time.monotonic()-started):.1f} MiB/s")
    reconnect = time.monotonic()
    attach()
    wait(lambda: browser.js("return !!document.querySelector('canvas')"), "reattached terminal")
    assert int(pid_file.read_text()) == pid
    os.kill(pid, 0)
    wait(lambda: browser.js("""
        const input = document.querySelector('[id^="tab-panel-"] textarea');
        input?.focus();
        return !!input && document.activeElement === input;
    """), "terminal input focus")
    # Wait until replay is complete before sending real WebKit keystrokes.
    tab = cli("session", "list")["sessions"][0]["tabs"][0]["id"]
    def restored():
        result = subprocess.run([binaries / "ongleet", "--json", "tab", "state", str(tab)],
                                env=env, capture_output=True, text=True)
        return result.returncode == 0 and "headless-ready" in result.stdout
    wait(restored, "replayed terminal marker", timeout=30)
    wait(lambda: browser.js("""return !!document.querySelector('.tab-terminal[aria-busy="false"] canvas')"""),
         "restored WebView", timeout=30)
    restored_at = time.monotonic()
    browser.keys("orderedkeyboardburst1234567890\n")
    received = directory / "received"
    wait(lambda: received.exists() and received.read_text().strip() == "orderedkeyboardburst1234567890", "ordered PTY input")
    print(f"Reconnect through CLI marker and WebView {(restored_at - reconnect)*1000:.1f} ms, "
          f"keyboard burst through PTY file {(time.monotonic()-restored_at)*1000:.1f} ms")
    if forwarded:
        assert not (Path(desktop["XDG_DATA_HOME"]) / "ongleet/workspaces.sqlite3").exists()
    cli("app", "quit", "--confirm")
    assert host.wait(timeout=10) == 0
    wait(lambda: not Path(f"/proc/{pid}").exists(), "terminal cleanup")
    assert subprocess.run([gui, *profile_args], env=desktop, timeout=10).returncode != 0
    if ssh_profile:
        assert all(not Path(s).exists() for s in ledger.read_text().splitlines())
    print("PASS: standalone server, exclusive writer, detach, same PTY, CLI shutdown, no fallback")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fragmented", action="store_true", help="Replay 400 small PTY writes instead of 100 MiB")
    parser.add_argument("--predictive", action="store_true")
    parser.add_argument("--compare", action="store_true")
    parser.add_argument("--rtt", type=int, choices=[20, 50, 100, 200], default=0)
    parser.add_argument("--native-vt", action="store_true")
    parser.add_argument("--ssh", action="store_true")
    parser.add_argument("--ssh-profile", action="store_true", help="Test profile lifecycle with a local SSH stand-in")
    parser.add_argument("--bin", type=Path, default=Path("src-tauri/target/release"))
    args = parser.parse_args()
    if args.fragmented and (not args.native_vt or args.compare or args.predictive):
        parser.error("--fragmented requires --native-vt without benchmarking input")
    processes = []
    with tempfile.TemporaryDirectory(prefix=".ongleet-standalone-", dir=Path("/run/user") / str(os.getuid())) as root:
        try:
            check(Path(root), args.bin.resolve(), args.ssh, processes, args.native_vt, args.rtt, args.compare or args.predictive, args.predictive, args.fragmented, args.ssh_profile)
        finally:
            for process in reversed(processes):
                if process.poll() is None:
                    process.terminate()
                    process.wait(timeout=10)
