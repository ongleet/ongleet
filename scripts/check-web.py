"""Isolated Linux web acceptance. Requires Python websockets >= 15."""
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time

from websockets.sync.client import unix_connect
from websockets.exceptions import ConnectionClosed, InvalidStatus

SERVER = Path("src-tauri/target/release/ongleet-server").resolve()
HOST = "127.0.0.1:18765"
ORIGIN = "http://" + HOST


def check(root, env, gateway):
    for line in gateway.stdout:
        if "#access=" in line:
            token = line.strip().split("#access=")[1]
            break
    else:
        raise RuntimeError("Missing web link")
    endpoint = subprocess.check_output([SERVER, "--print-web-socket"], env=env, text=True).strip()
    assert os.stat(endpoint).st_mode & 0o777 == 0o600
    assert subprocess.run([SERVER, "--web-session"], env=env, stdin=subprocess.DEVNULL,
                          stdout=subprocess.DEVNULL, stderr=subprocess.PIPE).returncode

    def http(path, body="", origin=ORIGIN, host=HOST):
        with socket.socket(socket.AF_UNIX) as stream:
            stream.settimeout(5)
            stream.connect(endpoint)
            method = "POST" if path == "/access" else "GET"
            stream.sendall((f"{method} {path} HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin}\r\n"
                            f"Content-Length: {len(body)}\r\nConnection: close\r\n\r\n{body}").encode())
            return stream.makefile("rb").read()

    assert b"<title>Ongleet" in http("/")
    assert b"404 Not Found" in http("/etc/passwd")
    assert b"403 Forbidden" in http("/", host="evil.example")
    assert b"403 Forbidden" in http("/access", token, origin="https://evil.example")
    for invalid in ("", "0"*64):
        assert b"401 Unauthorized" in http("/access", invalid)
    grant = http("/access", token).split(b"\r\n\r\n")[1].decode()
    assert len(grant) == 64
    assert b"401 Unauthorized" in http("/access", token)

    def ws(key=grant, origin=ORIGIN):
        return unix_connect(endpoint, uri="ws://"+HOST+"/ws", origin=origin,
                            subprotocols=["ongleet-v1", key], proxy=None)

    for args in [("invalid",), (grant, "https://evil.example")]:
        try:
            ws(*args)
            raise AssertionError("Unexpected upgrade")
        except InvalidStatus:
            pass
    with ws() as client:
        assert json.loads(client.recv(5)) == {"Accepted": 1}
        with ws() as busy:
            assert json.loads(busy.recv(5)) == "Busy"

        def call(seq, command, **args):
            client.send(json.dumps({"Call": [seq, command, args]}))
            while True:
                data = client.recv(10)
                if isinstance(data, bytes):
                    assert data[:4] == b"\0VT2"
                    output.extend(data[20:])
                    continue
                if json.loads(data) == "Show":
                    continue
                reply = json.loads(data).get("Reply")
                if reply:
                    assert reply[0] == seq and "Ok" in reply[1], reply
                    return reply[1]["Ok"]

        project = call(1, "create_project", name="Web", rootDirectory=str(root))
        project_id = project["projects"][-1]["id"]
        config = root / "config/ongleet/projects" / str(project_id) / "actions.yaml"
        config.parent.mkdir(parents=True, exist_ok=True)
        config.write_text("""actions:
  - id: shell
    name: Shell
    kind: terminal
    config:
      executable: /bin/sh
      args: ['-c', 'echo $$ > pid; echo ready; read word; echo "$word" > received; exec sleep 60']
""")
        session = call(2, "create_session", name="Web", directory=str(root), projectId=project_id)
        tab = session["sessions"][0]["tabs"][0]["id"]
        attachment = dict(id=tab, attachment="test")
        output = bytearray()
        call(3, "sdk_attach", **attachment)
        runtime = call(4, "sdk_pty_connect", **attachment, cols=80, rows=24, startIfStopped=True,
                       terminalProtocol=2, windowed=True)
        call(5, "sdk_pty", **attachment,
             request=dict(operation="input", runtimeId=runtime["id"], bytes=list(b"hello\r")))
        for i in range(100):
            if (root/"received").exists() and b"ready" in output:
                break
            time.sleep(.02)
            call(6+i, "sessions")
        assert b"ready" in output and (root/"received").read_text().strip() == "hello"
        pid = int((root/"pid").read_text())
    time.sleep(.3)
    with ws() as client:
        assert json.loads(client.recv(5)) == {"Accepted": 1}
        client.send('{"Call":[1,"shutdown",{}]}')
        try:
            client.recv(5)
            raise AssertionError("Shutdown accepted")
        except ConnectionClosed:
            pass
    if os.environ.get("CHECK_FIREFOX"):
        from web_firefox import firefox
        proxy = subprocess.Popen(["socat", "TCP-LISTEN:18765,bind=127.0.0.1,reuseaddr,fork",
                                  "UNIX-CONNECT:" + endpoint])
        try:
            gateway.stdin.write("\n")
            gateway.stdin.flush()
            link = next(line.strip() for line in gateway.stdout if "#access=" in line)
            firefox(link)
        finally:
            proxy.terminate()
            proxy.wait(timeout=5)
    gateway.stdin.close()
    assert gateway.wait(timeout=5) == 0 and not Path(endpoint).exists()
    os.kill(pid, 0)


with tempfile.TemporaryDirectory() as directory:
    root = Path(directory)
    env = dict(os.environ, XDG_DATA_HOME=directory+"/data", XDG_CONFIG_HOME=directory+"/config",
               XDG_CACHE_HOME=directory+"/cache", ONGLEET_TERMINAL_ENGINE="server")
    server = subprocess.Popen([SERVER], env=env)
    try:
        endpoint = subprocess.check_output([SERVER, "--print-socket"], env=env, text=True).strip()
        for _ in range(200):
            if Path(endpoint).exists():
                break
            time.sleep(.025)
        with subprocess.Popen([SERVER, "--web-session", "--port", "18765"], env=env,
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as gateway:
            check(root, env, gateway)
            assert server.poll() is None
    finally:
        server.terminate()
        server.wait(timeout=10)
print("Web gateway and native PTY passed")
