"""External package acceptance in the isolated WebKitGTK harness."""
import json
from pathlib import Path
import shlex
import shutil
import subprocess
from collections.abc import Callable
from typing import Any


def check(client: Any, native: Any, directory: Path, env: dict[str, str],
          session: dict[str, Any], mark: Callable[[str], None], cli: Path,
          restart: Callable[[], None]) -> None:
    """Install compiled ESM through a real PTY and exercise its complete lifecycle."""
    package = directory / 'package'
    shutil.copytree(Path('examples/tab-plugin/dist'), package)

    def command(*args: object, error: str | None = None) -> Any:
        result = subprocess.run([str(cli), '--json', *map(str, args)], env=env,
                                text=True, capture_output=True, timeout=20)
        response = json.loads(result.stdout or result.stderr)
        if error:
            assert not response['ok'] and response['error']['code'] == error, response
            return None
        assert response['ok'], response
        return response['data']

    def create(kind: str, config: dict[str, Any] | None = None) -> int:
        before = {tab['id'] for tab in command('tab', 'list', '--session', session['id'])['tabs']}
        result = command('tab', 'create', '--session', session['id'], '--kind', kind,
                         '--config', json.dumps(config or {}))
        owner = next(row for row in result['sessions'] if row['id'] == session['id'])
        return next(tab['id'] for tab in owner['tabs'] if tab['id'] not in before)

    marker = directory / 'installed-from-terminal.json'
    script = f'{shlex.quote(str(cli))} plugin install {shlex.quote(str(package))} --json > {shlex.quote(str(marker))}; exec /bin/sleep 600'
    installer = create('terminal', {'executable': '/bin/sh', 'args': ['-c', script]})
    command('tab', 'select', installer)
    native.wait_for(lambda: marker.exists() and marker.stat().st_size, 'PTY installation')
    assert json.loads(marker.read_text())['ok']
    assert any(row['kind'] == 'local-counter' for row in command('tab', 'types')['types'])
    initial = command('plugin', 'inspect', 'local-counter')
    assert len(command('plugin', 'list')['plugins']) == 1
    command('plugin', 'install', package, error='invalid_argument')
    # The terminal DOM must survive catalog updates without a global reload.
    client.js('window.__pluginSibling = document.querySelector(".terminal"); window.__pluginPage = 123')
    counter = create('local-counter')
    command('tab', 'select', counter)
    client.click(f'#tab-{counter}')
    native.wait_for(lambda: client.js('return !document.querySelector(".local-counter")?.hidden && document.querySelector(".local-counter button")?.textContent === "Count: 0"'), 'shared React/SDK and ESM import')
    assert client.js('return window.__pluginPage === 123')
    native.wait_for(lambda: client.js('return parseFloat(getComputedStyle(document.querySelector(".local-counter")).paddingTop) === parseFloat(getComputedStyle(document.documentElement).fontSize)'), 'plugin stylesheet')
    client.click('.local-counter button')
    native.wait_for(lambda: client.js('return document.querySelector(".local-counter button").textContent === "Count: 1"'), 'SDK storage write')
    mark('Compiled ESM installs from an Ongleet PTY; CLI discovers it and shared React/SDK hooks, CSS and storage work without reload')

    hidden_session = command('session', 'create', '--project', session['projectId'], '--name', 'Hide plugin owner', '--directory', directory)
    command('session', 'select', hidden_session['id'])
    command('plugin', 'remove', 'local-counter', error='busy')
    command('plugin', 'install', package, '--replace', error='busy')
    state = native.wait_for(lambda: command('tab', 'state', counter)['state'], 'hidden interactions')
    assert state['data']['count'] == 1
    assert client.js('return !!window.__pluginSibling && window.__pluginSibling.isConnected')
    command('session', 'select', session['id'])
    command('tab', 'close', counter)
    command('plugin', 'install', package, '--replace')
    replaced = command('plugin', 'inspect', 'local-counter')
    assert replaced['revision'] != initial['revision']
    native.wait_for(lambda: client.js('return Array.from(document.querySelectorAll("link[rel=stylesheet]")).filter(e=>e.href.includes("ongleet-plugin")).length === 1'), 'CSS replacement')
    command('plugin', 'remove', 'local-counter')
    native.wait_for(lambda: client.js('return !Array.from(document.querySelectorAll("link[rel=stylesheet]")).some(e=>e.href.includes("ongleet-plugin"))'), 'CSS disposal')
    assert any(tab['id'] == counter for tab in command('tab', 'list', '--session', session['id'])['tabs'])
    command('plugin', 'install', package)
    command('tab', 'open', counter)
    command('tab', 'select', counter)
    native.wait_for(lambda: client.js('return document.querySelector(".local-counter button")?.textContent === "Count: 1"'), 'retained storage after reinstall')
    mark('Hidden interactions work; busy rejects mutations; replacement swaps CSS and removal/reinstall preserves tab data')

    # Keep an open plugin tab across a full process restart.
    restart()
    command('tab', 'select', counter)
    native.wait_for(lambda: client.js('return document.querySelector(".local-counter button")?.textContent === "Count: 1"'), 'installed package after restart')
    command('tab', 'close', counter)
    (package / 'module.js').write_text('this is deliberately invalid JavaScript !!!')
    command('plugin', 'install', package, '--replace')
    command('tab', 'open', counter)
    command('tab', 'select', counter)
    native.wait_for(lambda: client.js('return !!document.querySelector("[role=alert]")?.textContent'), 'module import error containment')
    assert command('app', 'status')
    command('tab', 'close', counter)
    (package / 'module.js').write_text('export default () => { throw new Error("factory fixture failure"); };')
    command('plugin', 'install', package, '--replace')
    command('tab', 'open', counter)
    command('tab', 'select', counter)
    native.wait_for(lambda: client.js('return document.querySelector("[role=alert]")?.textContent.includes("factory fixture failure")'), 'factory error containment')
    assert command('app', 'status')
    command('tab', 'close', counter)
    (package / 'module.js').write_text('export default () => ({ Content(){ throw new Error("render fixture failure") }, ConfigurationEditor(){return null},toDraft:JSON.stringify,fromDraft:JSON.parse });')
    command('plugin', 'install', package, '--replace')
    command('tab', 'open', counter)
    command('tab', 'select', counter)
    native.wait_for(lambda: client.js('return document.querySelector("[role=alert]")?.textContent.includes("render fixture failure")'), 'render error containment')
    assert command('app', 'status')
    mark('Restart reloads installed resources and saved storage; factory and render errors remain confined to their tab')
