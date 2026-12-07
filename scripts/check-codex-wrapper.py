#!/usr/bin/env python3
"""Exercise Codex or Claude wrapper subprocesses without an API call."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


binary = Path(sys.argv[1] if len(sys.argv) > 1 else
              "src-tauri/target/debug/ong-codex").resolve()
claude = "--claude" in sys.argv
provider = "Claude Code" if claude else "Codex"
resume_flag = "--resume" if claude else "resume"
namespace = "claude-sessions" if claude else "codex-sessions"
with tempfile.TemporaryDirectory(prefix="codex-wrapper-'quoted-") as temp:
    root = Path(temp)
    wrapper = root / "wrapper with spaces'"
    shutil.copy2(binary, wrapper)
    fake = root / ("claude" if claude else "codex")
    fake.write_text('''#!/usr/bin/python3
import json, os, subprocess, sys, tomllib
from pathlib import Path
args = sys.argv[1:]
settings = {}
for index, arg in enumerate(args):
    if arg == "-c":
        layer = tomllib.loads(args[index + 1])
        if "hooks" in layer:
            settings.setdefault("hooks", {}).update(layer["hooks"])
if "--settings" in args:
    settings = json.loads(args[args.index("--settings") + 1])
command = settings["hooks"]["SessionStart"][0]["hooks"][0]["command"]
mode = os.environ.get("TEST_RESTART")
if mode:
    with open("attempts.jsonl", "a+") as log:
        log.seek(0)
        attempt = len(log.readlines())
        log.write(json.dumps(args) + "\\n")
    os.environ["TEST_CONVERSATION"] = "restart-" + str(attempt)
event = {"session_id": os.environ["TEST_CONVERSATION"], "hook_event_name": "SessionStart"}
if mode != "missing" and not (mode == "missing-first" and attempt == 0):
    subprocess.run(command, shell=True, input=json.dumps(event), text=True, check=True)
    if not mode:
        mapping = Path(os.environ["ONGLEET_CODEX_DATA"]) / os.environ["TEST_NAMESPACE"] / os.environ["ONGLEET_SESSION_ID"] / (os.environ["ONGLEET_TAB_ID"] + ".json")
        def emit(name, session, **fields):
            payload = dict(session_id=session, hook_event_name=name, **fields)
            cmd = settings["hooks"][name][0]["hooks"][0]["command"]
            subprocess.run(cmd, shell=True, input=json.dumps(payload), text=True, check=True)
        main = event["session_id"]
        emit("UserPromptSubmit", main, turn_id="main-turn")
        emit("PermissionRequest", main, turn_id="main-turn", tool_name="Bash")
        waiting = mapping.read_bytes()
        assert json.loads(waiting)["activity"] == "approval"
        for name, fields in [("SessionStart", {"source":"fork"}),
                             ("UserPromptSubmit", {"turn_id":"side-turn"}),
                             ("Stop", {"turn_id":"side-turn"}),
                             ("Interrupt", {"turn_id":"side-turn"}),
                             ("SessionEnd", {})]:
            if name == "Interrupt" and "Interrupt" not in settings["hooks"]:
                name = "StopFailure"
            emit(name, "side-conversation", **fields)
            assert mapping.read_bytes() == waiting, name
        emit("Stop", main, turn_id="main-turn")
        assert json.loads(mapping.read_bytes())["completed_turns"] == 1
if mode and attempt == 1:
    os.kill(os.getpid(), 9)
if mode and attempt == 2:
    os.killpg(os.getpgrp(), 2)
print(json.dumps({"args": args, "cwd": os.getcwd(), "env": os.environ["TEST_INHERITED"]}))
sys.exit(23)
''')
    fake.chmod(0o700)
    env = dict(os.environ, PATH=str(root) + os.pathsep + os.environ["PATH"],
               ONGLEET_CODEX_DATA=str(root / "data"), TEST_INHERITED="literal $value", TEST_NAMESPACE=namespace)

    def launch(session: int, tab: int, conversation: str, *options: str) -> list[str]:
        """Run once and return the actual forwarded arguments after successful hooks."""
        result = subprocess.run([str(wrapper), "--session-id", str(session),
                                 "--tab-id", str(tab), "--no-restart", *options],
                                env=dict(env, TEST_CONVERSATION=conversation),
                                cwd=root, text=True, capture_output=True, timeout=10)
        assert result.returncode == 23, result.stderr
        output = json.loads(result.stdout)
        assert output["cwd"] == str(root)
        assert output["env"] == "literal $value"
        return output["args"]

    first = launch(12, 34, "first-id")
    assert resume_flag not in first
    if claude:
        assert "--dangerously-skip-permissions" not in first
        assert "--append-system-prompt" in first
        assert "ong-claude" in first[first.index("--append-system-prompt") + 1]
    else:
        assert "--no-daemon" in first and "--dangerously-bypass-hook-trust" in first
    resumed = launch(12, 34, "changed-id", "--", "--model", "example")
    assert resumed[-4:] == [resume_flag, "first-id", "--model", "example"], resumed
    assert "changed-id" in launch(12, 34, "changed-id")
    assert resume_flag not in launch(12, 35, "sibling-id")
    assert resume_flag not in launch(13, 34, "other-session-id")
    assert resume_flag not in launch(12, 34, "fresh-id", "--fresh")
    path = root / "data" / namespace / "12/34.json"
    assert json.loads(path.read_text())["conversation"] == "fresh-id"
    assert path.stat().st_mode & 0o777 == 0o600
    # Exercise the supervisor itself: fresh only once, latest hook ID on each
    # retry, signal death as well as normal exit, and a bounded failure loop.
    restarted = subprocess.run(
        [str(wrapper), "--session-id", "20", "--tab-id", "1", "--fresh",
         "--", "--model", "literal $model"],
        env=dict(env, TEST_RESTART="yes"), cwd=root,
        text=True, capture_output=True, timeout=15, start_new_session=True)
    assert restarted.returncode == 1 and "five times" in restarted.stderr, restarted.stderr
    attempts = [json.loads(line) for line in (root / "attempts.jsonl").read_text().splitlines()]
    assert len(attempts) == 5, attempts
    assert resume_flag not in attempts[0]
    for index, args in enumerate(attempts[1:], 1):
        assert args[-4:] == [resume_flag, f"restart-{index - 1}", "--model", "literal $model"], args
    (root / "attempts.jsonl").unlink()
    missing = subprocess.run(
        [str(wrapper), "--session-id", "21", "--tab-id", "1"],
        env=dict(env, TEST_RESTART="missing"), cwd=root,
        text=True, capture_output=True, timeout=15, start_new_session=True)
    assert missing.returncode == 1 and "five times" in missing.stderr, missing.stderr
    assert "starting a new conversation" in missing.stderr
    attempts = [json.loads(line) for line in (root / "attempts.jsonl").read_text().splitlines()]
    assert len(attempts) == 5
    assert all(resume_flag not in args for args in attempts)
    (root / "attempts.jsonl").unlink()
    recovered = subprocess.run(
        [str(wrapper), "--session-id", "22", "--tab-id", "1"],
        env=dict(env, TEST_RESTART="missing-first"), cwd=root,
        text=True, capture_output=True, timeout=15, start_new_session=True)
    assert recovered.returncode == 1 and "five times" in recovered.stderr, recovered.stderr
    attempts = [json.loads(line) for line in (root / "attempts.jsonl").read_text().splitlines()]
    assert len(attempts) == 5
    assert resume_flag not in attempts[0] and resume_flag not in attempts[1]
    for index, args in enumerate(attempts[2:], 2):
        assert args[-2:] == [resume_flag, f"restart-{index - 1}"], args
    path.write_text("invalid state")
    rejected = subprocess.run([str(wrapper), "--session-id", "12", "--tab-id", "34"],
                              env=env, text=True, capture_output=True, timeout=10)
    assert rejected.returncode == 1 and f"Invalid {provider} session file" in rejected.stderr
    assert path.read_text() == "invalid state"
print(f"{provider} wrapper subprocess checks passed (stand-in CLI; no API call).")
