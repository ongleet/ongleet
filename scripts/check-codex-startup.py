"""Check real Codex trust and split prompt submission in private WebKitGTK.

Requires file-based Codex authentication. Uses a temporary credential copy and
blocks model requests with UserPromptSubmit; no model response is tested.
Run under a private display with a native-validation frontend build.
"""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location('native', ROOT / 'scripts/check-native.py')
native = importlib.util.module_from_spec(spec)
spec.loader.exec_module(native)


def run(args):
    directory = Path(tempfile.mkdtemp(prefix='ongleet-codex-startup-'))
    directory.chmod(0o700)
    workspace = directory / 'workspace'
    workspace.mkdir()
    subprocess.run(['git', 'init', '-q', str(workspace)], check=True)
    home = directory / 'codex-home'
    home.mkdir(mode=0o700)
    (home / 'config.toml').write_text('cli_auth_credentials_store = "file"\n')
    hook = directory / 'prompt-hook.py'
    hook.write_text('''import json, os, pathlib, subprocess, sys
payload = sys.stdin.read()
event = json.loads(payload)
pathlib.Path(__file__).with_name('received.json').write_text(json.dumps(event['prompt']))
subprocess.run([os.environ['ONGLEET_CODEX_HOOK_EXE'], '--internal-codex-record'], input=payload, text=True, check=True, capture_output=True)
print(json.dumps({'continue': False}))
''')
    command = '/usr/bin/python3 ' + str(hook)
    config_override = 'hooks.UserPromptSubmit=[{hooks=[{type="command",command=' + json.dumps(command) + '}]}]'
    config = directory / 'config/ongleet/projects/1/actions.yaml'
    config.parent.mkdir(parents=True)
    config.write_text(json.dumps({'actions': [{'id': 'codex', 'name': 'Codex startup', 'kind': 'terminal', 'config': {
        'executable': str(Path(args.application).resolve().with_name('ong-codex')),
        'args': ['--no-alt-screen', '-c', config_override],
        'env': {'CODEX_HOME': str(home)},
    }}]}))
    env = dict(os.environ, XDG_DATA_HOME=str(directory / 'data'), XDG_CONFIG_HOME=str(directory / 'config'),
               XDG_CACHE_HOME=str(directory / 'cache'), XDG_RUNTIME_DIR=f'/run/user/{os.getuid()}',
               GDK_BACKEND='x11', TAURI_WEBVIEW_AUTOMATION='true', TERMINAL_VALIDATION_RUN=str(directory))
    with socket.socket() as listener:
        listener.bind(('127.0.0.1', 0))
        port = listener.getsockname()[1]
    client = native.WebDriver(f'http://127.0.0.1:{port}')
    checks = []
    def cli(*arguments, success=True):
        result = subprocess.run([args.cli, '--json', *map(str, arguments)], env=env,
                                capture_output=True, text=True, timeout=15)
        assert (result.returncode == 0) == success, result.stdout + result.stderr
        return json.loads(result.stdout or result.stderr)
    def mark(description):
        checks.append(description)
        print('PASS:', description, flush=True)
    with (directory / 'driver.log').open('w') as log:
        driver = subprocess.Popen([args.driver, '--host=127.0.0.1', f'--port={port}'], env=env,
                                  stdout=log, stderr=log, start_new_session=True)
        try:
            shutil.copy2(Path(args.auth_home) / 'auth.json', home / 'auth.json')
            native.wait_for(lambda: client.request('GET', '/status', session=False), 'driver')
            session = client.request('POST', '/session', {'capabilities': {'alwaysMatch': {
                'webkitgtk:browserOptions': {'binary': str(Path(args.application).resolve())}}}}, session=False)
            client.session = session['sessionId']
            native.wait_for(lambda: client.find('[aria-label="Create session"]'), 'app ready')
            created = cli('session', 'create', '--project', '1', '--name', 'Startup check', '--directory', workspace)
            session_id = created['data']['id']
            tab = native.wait_for(lambda: client.js("return Number(document.querySelector('[role=tab][aria-selected=true]')?.id.slice(4)) || null"), 'Codex tab')
            native.wait_for(lambda: 'Trust this folder?' in client.screen(tab), 'directory trust', timeout=60)
            (directory / 'trust-screen.txt').write_text(client.screen(tab))
            def activity():
                tabs = cli('tab', 'list', '--session', session_id)['data']['tabs']
                return next(item['codexActivity'] for item in tabs if item['id'] == tab)
            assert activity() == 'starting'
            blocked = cli('tab', 'input', tab, '--text', 'Never consume trust', '--enter', success=False)
            assert 'No input was written' in json.dumps(blocked)
            blocked = cli('tab', 'invoke', tab, 'send-text', '--args', json.dumps({'text': 'Never consume trust', 'enter': True}), success=False)
            assert 'No input was written' in json.dumps(blocked)
            assert 'Trust this folder?' in client.screen(tab)
            assert not (directory / 'received.json').exists()
            mark('Real directory trust blocks CLI and SDK injection without consuming input')
            client.js("document.querySelector('#tab-panel-'+arguments[0]+' textarea').focus()", tab)
            client.keys('\n')
            native.wait_for(lambda: activity() == 'idle', 'Codex input ready after manual consent', timeout=60)
            assert not (directory / 'received.json').exists(), 'Readiness cannot require a first prompt'
            mark('Manual trust enables input through OSC readiness before the first prompt hook')
            prompt = 'Submission fixture: café 日本語🙂\n' + 'preserve this context line\n' * 250 + 'END_OF_PROMPT'
            cli('tab', 'input', tab, '--text', prompt)
            cli('tab', 'input', tab, '--text', '', '--enter')
            native.wait_for(lambda: (directory / 'received.json').exists(), 'split Enter submitted', timeout=30)
            assert json.loads((directory / 'received.json').read_text()) == prompt
            mark('Separate CLI text and empty Enter submit the complete multiline Unicode prompt')
            (directory / 'submitted-screen.txt').write_text(client.screen(tab))
            cli('tab', 'close', tab, '--confirm')
        except Exception:
            if client.session:
                try:
                    if 'tab' in locals():
                        (directory / 'failure-screen.txt').write_text(client.screen(tab))
                    (directory / 'failure.json').write_text(json.dumps(client.js('return {body:document.body.innerText,ids:window.__terminalValidation?.ids?.()}')))
                except Exception:
                    pass
            raise
        finally:
            if client.session:
                try:
                    client.request('DELETE', '', {})
                except Exception:
                    pass
            try:
                driver.terminate()
                driver.wait(timeout=5)
            finally:
                shutil.rmtree(home)
            survivors = []
            for process in Path('/proc').glob('[0-9]*'):
                try:
                    if (process / 'cwd').resolve().is_relative_to(directory):
                        survivors.append(int(process.name))
                except OSError:
                    pass
            (directory / 'report.json').write_text(json.dumps({'checks': checks, 'survivors': survivors, 'limitation': 'UserPromptSubmit blocks model requests; no response is tested.'}, indent=2))
            print('Artifacts:', directory, flush=True)
            assert not survivors, f'Fixture survivors: {survivors}'


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--application', required=True)
    parser.add_argument('--cli', required=True)
    parser.add_argument('--driver', default='/usr/bin/WebKitWebDriver')
    parser.add_argument('--auth-home', default=os.environ.get('CODEX_HOME', str(Path.home() / '.codex')))
    run(parser.parse_args())
