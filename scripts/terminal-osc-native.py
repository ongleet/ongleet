"""Exercise OSC status, query replies and replay through native WebKitGTK/PTys."""
from collections.abc import Callable
from typing import Any
import json
import os
from pathlib import Path
import select
import subprocess
import sys
import time


def fixture() -> None:
    import tty
    tty.setraw(0)
    def query() -> None:
        data = (b'\x1b]7501;?\x1b\\'
                b'\x1b]666;vte.shell.precmd!\x1b\\'
                b'\x1b]7501;state=working:app=codex\x07'
                b'\x1b]10;?\x07\x1b]11;?\x1b\\')
        for byte in data:
            os.write(1, bytes([byte]))
            time.sleep(.001)
    query()
    while True:
        if Path('osc-query-again').exists():
            Path('osc-query-again').unlink()
            query()
        status_file = Path('osc-status.json')
        if status_file.exists():
            reports = json.loads(status_file.read_text())
            status_file.unlink()
            for report in reports:
                os.write(1, b'\x1b]7501;' + report.encode() + b'\x07')
        if select.select([0], [], [], .05)[0]:
            data = os.read(0, 8192)
            if not data:
                return
            with Path('osc-replies').open('ab') as file:
                file.write(data)


def check(client: Any, native: Any, directory: Path, env: dict[str, str],
          session: dict[str, Any], mark: Callable[[str], None], cli: Path) -> None:
    """Use actual terminal output and inspect native snapshots and sidebar state."""
    folder = directory / 'repository'
    def command(*args: object) -> Any:
        result = subprocess.run([str(cli), '--json', *map(str, args)], env=env,
                                capture_output=True, text=True, timeout=12)
        response = json.loads(result.stdout or result.stderr)
        assert response['ok'], response
        return response['data']
    client.js("""
        window.oscWarnings=[];
        const log=console.log.bind(console);
        console.log=(...args)=>{
            if(args[0]==='[ghostty-vt]')window.oscWarnings.push(String(args[1]));
            log(...args);
        };
    """)
    created = command('tab', 'create', '--session', session['id'], '--action', 'osc')
    created_session = next(s for s in created['sessions'] if s['id'] == session['id'])
    tab = next(t['id'] for t in created_session['tabs'] if t['config'].get('executable') == '/usr/bin/python3')
    command('tab', 'select', tab)
    expected = b'\x1b]7501;?\x1b\\\x1b]10;rgb:dcdc/e3e3/ecec\x07\x1b]11;rgb:1212/1616/1d1d\x1b\\'
    replies = folder / 'osc-replies'
    native.wait_for(lambda: replies.exists() and len(replies.read_bytes()) >= len(expected), 'real PTY color replies')
    assert replies.read_bytes() == expected, replies.read_bytes()
    assert not client.js('return window.oscWarnings'), client.js('return window.oscWarnings')
    mark('Fragmented OSC color queries receive exact theme-color replies through a real PTY without known warnings')
    foreground = command('session', 'create', '--name', 'Foreground', '--directory', folder, '--project', session['projectId'])
    command('session', 'select', foreground['id'])
    native.wait_for(lambda: client.js('return document.getElementById(arguments[0])?.hidden', f'tab-panel-{tab}'), 'hidden terminal')
    (folder / 'osc-query-again').touch()
    native.wait_for(lambda: len(replies.read_bytes()) >= len(expected) * 2, 'hidden terminal replies')
    assert replies.read_bytes() == expected * 2
    mark('Hidden terminals answer queries without requiring focus or animation frames')
    def current_tab() -> dict[str, Any]:
        snapshot = client.invoke('sessions')
        return next(t for s in snapshot['sessions'] for t in s['tabs'] if t['id'] == tab)

    def request_reports(reports: list[str]) -> None:
        temporary = folder / 'osc-status.tmp'
        temporary.write_text(json.dumps(reports))
        temporary.replace(folder / 'osc-status.json')

    def emit_status(payload: str, state: str) -> dict[str, Any]:
        request_reports([payload])
        return native.wait_for(lambda: (t if any(r['state'] == state for r in t.get('programStatus', [])) else None)
                               if (t := current_tab()) else None, 'program status ' + state)

    current = current_tab()
    assert current['programStatus'][0]['state'] == 'working', current
    assert not current.get('codexActivity'), 'OSC must not enable agent input delivery'
    current = emit_status('state=blocked:kind=permission:app=fixture:msg=QXBwcm92ZT8', 'blocked')
    assert current['programStatus'][0]['message'] == 'Approve?'
    assert current['notifications']['program-status'] == 1, current
    request_reports([
        'state=blocked:kind=permission:app=fixture:msg=QXBwcm92ZT8',
        'state=blocked:kind=permission:app=fixture:msg=QXBwcm92ZT8:progress=50'])
    native.wait_for(lambda: current_tab().get('programStatus', [{}])[0].get('progress') == 50, 'updated progress')
    assert current_tab()['notifications']['program-status'] == 1
    current = emit_status('state=done:app=fixture', 'done')
    assert current['notifications']['program-status'] == 2, current
    native.wait_for(lambda: client.js("return !!document.querySelector('[aria-label=\"Completed: 1\"]')"), 'tool status sidebar')
    mark('Generic tools publish working, approval and done status; repeated reports and progress do not duplicate unread counts or grant agent input authority')

    client.request('POST', '/refresh', {})
    native.wait_for(lambda: (s := client.state(tab)) and s['sessionId'] and not s['replaying'], 'reattachment replay complete')
    time.sleep(.3)
    assert replies.read_bytes() == expected * 2, 'Replayed queries must not send duplicate input'
    assert current_tab()['notifications']['program-status'] == 2
    assert current_tab()['programStatus'][0]['state'] == 'done'
    command('session', 'select', session['id'])
    command('tab', 'select', tab)
    native.wait_for(lambda: not current_tab()['notifications'], 'focused status acknowledgement')
    emit_status('state=error:app=fixture', 'error')
    assert not current_tab()['notifications'], 'focused terminal suppresses unread counts'
    request_reports(['state=clear'])
    native.wait_for(lambda: not current_tab().get('programStatus'), 'status clear')
    mark('WebView replay preserves current status and unread counts without resending historical queries; focus acknowledges and clear removes status')


if __name__ == '__main__':
    fixture()
