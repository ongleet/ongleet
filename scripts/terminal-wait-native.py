"""Exercise tab wait/keys through the CLI, native WebKitGTK and real PTYs."""
from collections.abc import Callable
from typing import Any
import json
import os
from pathlib import Path
import subprocess
import sys
import time


def fixture() -> None:
    """A fake agent: OSC 7501 status around a slow turn, raw input logging."""
    import tty
    tty.setraw(0)
    # DEC cursor key mode: arrows must arrive as SS3 sequences.
    os.write(1, b'\x1b[?1h\x1b]7501;state=idle:app=fixture\x07fixture-ready\r\n')
    pending = b''
    while True:
        data = os.read(0, 8192)
        if not data:
            return
        with Path('wait-input').open('ab') as file:
            file.write(data)
        pending += data
        while b'\r' in pending:
            line, pending = pending.split(b'\r', 1)
            command = line.decode(errors='replace').strip()
            if command.startswith('go'):
                os.write(1, b'\x1b]7501;state=working:app=fixture\x07working\r\n')
                time.sleep(.8)
                os.write(1, f'result: {len(command)} passed\r\n'.encode())
                os.write(1, b'\x1b]7501;state=idle:app=fixture\x07')
            elif command == 'fast':
                # Working and idle within one PTY read: still a new idle episode.
                os.write(1, b'\x1b]7501;state=working\x07\x1b]7501;state=idle\x07fast-done\r\n')
            elif command == 'ask':
                os.write(1, b'\x1b]7501;state=blocked:kind=permission:app=fixture\x07Approve? \r\n')
            elif command == 'quit':
                sys.exit(3)


def check(client: Any, native: Any, directory: Path, env: dict[str, str],
          session: dict[str, Any], mark: Callable[[str], None], cli: Path) -> None:
    folder = directory / 'repository'

    def run(*args: object, timeout: float = 40) -> tuple[int, dict[str, Any], float]:
        started = time.monotonic()
        result = subprocess.run([str(cli), '--json', *map(str, args)], env=env,
                                capture_output=True, text=True, timeout=timeout)
        return result.returncode, json.loads(result.stdout or result.stderr), time.monotonic() - started

    def command(*args: object) -> Any:
        code, response, _ = run(*args)
        assert code == 0 and response['ok'], response
        return response['data']

    def background(*args: object) -> subprocess.Popen[str]:
        return subprocess.Popen([str(cli), '--json', *map(str, args)], env=env,
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)

    def screen(tab: int) -> list[str]:
        code, response, _ = run('tab', 'state', tab)
        # The interaction provider registers after attachment and replay.
        if code != 0 and response['error']['code'] == 'unavailable':
            return []
        assert code == 0, response
        return response['data']['state']['data']['lines']

    def open_fixture() -> int:
        created = command('tab', 'create', '--session', session['id'], '--action', 'wait')
        tabs = next(s for s in created['sessions'] if s['id'] == session['id'])['tabs']
        tab = max(t['id'] for t in tabs if t['config'].get('args', [None])[-1:] == [str(Path(__file__).resolve())])
        command('tab', 'select', tab)
        native.wait_for(lambda: any('fixture-ready' in line for line in screen(tab)), 'fixture ready')
        return tab

    inputs = folder / 'wait-input'
    tab = open_fixture()
    reached = command('tab', 'wait', tab, '--until', 'idle', '--timeout', '10')
    assert reached['reached'] == 'idle' and reached['state'] == 'idle', reached

    sent = command('tab', 'input', tab, '--text', 'go', '--enter')
    token = sent['token']
    code, response, elapsed = run('tab', 'wait', tab, '--after', token, '--until', 'settled', '--timeout', '30')
    assert code == 0 and response['data']['reached'] == 'idle', response
    # The fixture works for 0.8 s after Enter's 0.5 s submission delay.
    assert elapsed > .6, f'wait returned early on the pre-input idle state: {elapsed:.2f}s'
    after = response['data']['token']
    output = command('tab', 'wait', tab, '--after', token, '--output', r'result: \d+ passed', '--timeout', '10')
    assert output['reached'] == 'output' and output['match'] == 'result: 2 passed', output
    mark(f'A token from tab input orders the wait after its work: settled after {elapsed:.2f}s and new output matched')

    fast = command('tab', 'input', tab, '--text', 'fast', '--enter')['token']
    reached = command('tab', 'wait', tab, '--after', fast, '--until', 'idle', '--timeout', '15')
    assert reached['reached'] == 'idle', reached
    mark('Working and idle reports within one PTY read still satisfy an idle wait after the token')

    code, response, elapsed = run('tab', 'wait', tab, '--after', after, '--until', 'blocked', '--timeout', '2')
    assert code == 9 and response['error']['code'] == 'wait_timeout', response
    assert 2 <= elapsed < 8, elapsed

    foreground = command('session', 'create', '--name', 'Foreground', '--directory', folder,
                         '--project', session['projectId'])
    command('session', 'select', foreground['id'])
    native.wait_for(lambda: client.js('return document.getElementById(arguments[0])?.hidden', f'tab-panel-{tab}'),
                    'hidden terminal')
    waiting = background('tab', 'wait', tab, '--after', command('tab', 'input', tab, '--text', 'ask', '--enter')['token'],
                         '--until', 'idle,blocked', '--timeout', '20')
    stdout, stderr = waiting.communicate(timeout=30)
    response = json.loads(stdout or stderr)
    assert waiting.returncode == 0 and response['data']['reached'] == 'blocked', response
    assert response['data']['kind'] == 'permission', response
    hidden = command('tab', 'input', tab, '--text', 'go again', '--enter')['token']
    output = command('tab', 'wait', tab, '--after', hidden, '--output', r'result: 8 passed', '--timeout', '15')
    assert output['reached'] == 'output', output
    mark('Hidden terminals report blocked kinds and serve output waits; timeouts exit with code 9')

    before = inputs.read_bytes()
    keys = command('tab', 'keys', tab, 'up', 'escape', 'ctrl+c', 'shift+tab', 'y')
    assert Token(keys['token']), keys
    expected = b'\x1bOA\x1b\x03\x1b[Zy'
    native.wait_for(lambda: inputs.read_bytes()[len(before):] == expected, 'encoded keys')
    code, response, _ = run('tab', 'keys', tab, 'enter', 'nonsense')
    assert code != 0 and 'nonsense' in response['error']['message'], response
    time.sleep(.2)
    assert inputs.read_bytes()[len(before):] == expected, 'a rejected batch must write nothing'
    mark('Named keys follow DEC cursor key mode in hidden tabs; an invalid name rejects the whole batch')

    waiting = background('tab', 'wait', tab, '--until', 'blocked', '--after', command('tab', 'input', tab, '--text', 'x', '--enter')['token'],
                         '--timeout', '30')
    time.sleep(.5)
    exit_wait = background('tab', 'wait', tab, '--until', 'exited', '--timeout', '30')
    command('tab', 'input', tab, '--text', 'quit', '--enter')
    stdout, stderr = waiting.communicate(timeout=15)
    response = json.loads(stdout or stderr)
    assert waiting.returncode == 10 and response['error']['code'] == 'terminal_ended', response
    assert 'code 3' in response['error']['message'], response
    stdout, stderr = exit_wait.communicate(timeout=15)
    response = json.loads(stdout or stderr)
    assert exit_wait.returncode == 0 and response['data']['exited'] == 3, response
    stale = response['data']['token']

    second = open_fixture()
    command('session', 'select', foreground['id'])
    waiting = background('tab', 'wait', second, '--until', 'blocked', '--timeout', '60')
    time.sleep(.5)
    started = time.monotonic()
    command('tab', 'close', second, '--confirm')
    stdout, stderr = waiting.communicate(timeout=15)
    response = json.loads(stdout or stderr)
    assert waiting.returncode == 10 and response['error']['code'] == 'terminal_ended', response
    assert time.monotonic() - started < 5
    command('tab', 'close', tab, '--confirm')
    command('tab', 'open', tab)
    # Reopened terminals launch when their frontend attaches.
    command('session', 'select', session['id'])
    command('tab', 'select', tab)
    native.wait_for(lambda: any('fixture-ready' in line for line in screen(tab)), 'restarted fixture')
    code, response, _ = run('tab', 'wait', tab, '--after', stale, '--until', 'idle', '--timeout', '5')
    assert code == 10 and 'restarted' in response['error']['message'], response
    mark('Process exit ends waits with code 10 unless exited is requested; closure releases waits promptly; restarted tabs reject old tokens')


def Token(text: str) -> bool:
    parts = text.split('.')
    return len(parts) == 3 and all(part.isdigit() for part in parts)


if __name__ == '__main__':
    fixture()
