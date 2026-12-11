"""Validate Diff in bundled WebKitGTK on private Xvfb or caller-owned Wayland."""
import argparse
import base64
import importlib.util
import json
import os
from pathlib import Path
import select
import signal
import socket
import subprocess
import tempfile
import time

spec = importlib.util.spec_from_file_location('native', Path(__file__).with_name('check-native.py'))
native = importlib.util.module_from_spec(spec)
spec.loader.exec_module(native)


def run(args):
    directory = Path(tempfile.mkdtemp(prefix='ongleet-diff-native-'))
    folder = directory / 'repository'
    folder.mkdir()
    def git(*argv):
        return subprocess.check_output(['git', '-C', str(folder), *argv])
    git('init', '-b', 'main')
    git('config', 'user.email', 'fixture@example.test')
    git('config', 'user.name', 'Fixture')
    file = folder / 'hello.txt'
    file.write_text('before\n')
    if args.syntax_only:
        (folder/'syntax.ts').write_text('/* comment\n * continued */\nconst value = "old";\nconsole.log("<tag>&");\n')
    nested = folder/'nested'/'long-directory-name-for-ellipsis-validation'
    nested.mkdir(parents=True)
    second = nested/('z-second.txt-' + 'long-filename-' * 6)
    second.write_text('second original\n')
    if args.rendering_only:
        for i in range(40):
            (folder/f'zz-render-{i:02}.txt').write_text('before\n' * 60)
    if args.comment_index_only:
        for i in range(40):
            (folder/f'zz-comments-{i:02}.txt').write_text(''.join(f'before row {line}\n' for line in range(1,61)))
    git('add', '.')
    git('commit', '-m', 'base')
    file.write_text('original\n')
    git('add', '.')
    git('commit', '-m', 'next')
    # Discussion hover checks need a single visual row; general Diff checks exercise wrapping.
    file.write_text('changed\n' if args.comments_only else 'changed ' + 'long line ' * 80 + 'x' * 400 + '\n')
    second.write_text('second changed\n')
    if args.syntax_only:
        (folder/'syntax.ts').write_text('/* comment\n * continued */\nconst value = 42;\nconsole.log("<tag>&");\n')
    if args.rendering_only:
        for i in range(40):
            (folder/f'zz-render-{i:02}.txt').write_text('changed\n' * 60)
    if args.comment_index_only:
        for i in range(40):
            path=folder/f'zz-comments-{i:02}.txt'
            path.write_text(''.join(f'changed row {line}\n' for line in range(1,61)))
    original_index = (folder / '.git/index').read_bytes()
    actions = directory / 'config/ongleet/projects/1/actions.yaml'
    actions.parent.mkdir(parents=True)
    actions.write_text(json.dumps({'actions': [
        {'id': 'shell', 'name': 'Shell', 'kind': 'terminal', 'config': {'executable': '/bin/sleep', 'args': ['600']}},
        {'id': 'comment-recipient', 'name': 'Comment recipient', 'kind': 'terminal', 'config': {'executable': '/usr/bin/python3', 'args': ['-u', '-c', "import os,tty\nfrom pathlib import Path\ntty.setraw(0)\nPath('recipient-ready').touch()\ndata=b''\nwhile b'\\r' not in data: data+=os.read(0,8192)\nPath('recipient-input').write_bytes(data)"]}},
        {'id': 'note', 'name': 'Note', 'kind': 'note', 'config': {}},
        {'id': 'diff', 'name': 'Diff', 'kind': 'diff', 'config': {}},
        {'id': 'sdk', 'name': 'SDK', 'kind': 'sdk-example', 'config': {}},
        {'id': 'files', 'name': 'Files', 'kind': 'files', 'config': {}},
        {'id': 'pr', 'name': 'PR', 'kind': 'pull-request', 'config': {}},
        {'id': 'probe', 'name': 'Probe', 'kind': 'terminal', 'config': {'executable': '/usr/bin/python3', 'args': ['-u', '-c', "import sys\nfor n in range(600): print(f'row {n} café 日本語 🙂')\nfor line in sys.stdin:\n if line.strip() == 'alternate': print('\x1b[?1049hALT 日本語 🙂', flush=True)\n elif line.strip() == 'budget':\n  for n in range(150): print('日'*1000, flush=True)\n elif line.strip() == 'normal': print('\x1b[?1049l', flush=True)"]}}
    ]}, ensure_ascii=False))
    if args.osc_only:
        configuration = json.loads(actions.read_text())
        configuration['actions'].append({'id': 'osc', 'name': 'OSC', 'kind': 'terminal', 'config': {'executable': '/usr/bin/python3', 'args': ['-u', str(Path(__file__).with_name('terminal-osc-native.py').resolve())]}})
        actions.write_text(json.dumps(configuration, ensure_ascii=False))
    if args.wait_only:
        configuration = json.loads(actions.read_text())
        configuration['actions'].append({'id': 'wait', 'name': 'Wait', 'kind': 'terminal', 'config': {'executable': '/usr/bin/python3', 'args': ['-u', str(Path(__file__).with_name('terminal-wait-native.py').resolve())]}})
        actions.write_text(json.dumps(configuration, ensure_ascii=False))
    if args.demand_only:
        configuration = json.loads(actions.read_text())
        configuration['actions'].append({'id': 'demand', 'name': 'Demand', 'kind': 'terminal', 'config': {
            'loadOnDemand': True, 'executable': '/usr/bin/python3', 'args': ['-u', '-c',
            "\n".join(["import os,sys", "from pathlib import Path", "with Path('demand-starts').open('a') as f: f.write(str(os.getpid())+chr(10))", "print('demand-ready',flush=True)", "for line in sys.stdin:", " with Path('demand-input').open('a') as f: f.write(line)", " print('received',flush=True)"])]}})
        actions.write_text(json.dumps(configuration, ensure_ascii=False))
    report = {'artifacts': str(directory), 'backend': args.backend, 'checks': []}
    def mark(text):
        report['checks'].append(text)
        print(text, flush=True)
    env = dict(os.environ, XDG_DATA_HOME=str(directory/'data'), XDG_CONFIG_HOME=str(directory/'config'), XDG_CACHE_HOME=str(directory/'cache'), GDK_BACKEND=args.backend, TAURI_WEBVIEW_AUTOMATION='true', TERMINAL_VALIDATION_RUN=str(directory))
    if args.render_logs_only:
        env['ONGLEET_DEBUG'] = '1'
    if args.backend == 'x11':
        env.pop('WAYLAND_DISPLAY', None)
    elif not env.get('WAYLAND_DISPLAY'):
        raise RuntimeError('Wayland requires a caller-owned private display; use with-private-display.py')
    tools = directory/'bin'
    tools.mkdir()
    slow = directory/'slow-git'
    active = directory/'active-git'
    wrapper = tools/'git'
    wrapper.write_text("#!/usr/bin/python3\nimport os,time,pathlib\nroot=pathlib.Path(" + repr(str(directory)) + ")\nif (root/'slow-git').exists():\n (root/'active-git').write_text(str(os.getpid()))\n time.sleep(30)\nos.execv('/usr/bin/git',['git',*__import__('sys').argv[1:]])\n")
    wrapper.chmod(0o755)
    env['PATH'] = str(tools) + ':' + env['PATH']
    client = None
    display = driver = None
    with (directory/'native.log').open('w') as log:
        try:
            if args.backend == 'x11':
                read_fd, write_fd = os.pipe()
                display = subprocess.Popen([args.xvfb, '-displayfd', str(write_fd), '-screen', '0', '1280x900x24', '-nolisten', 'tcp'], pass_fds=(write_fd,), stdout=log, stderr=log)
                os.close(write_fd)
                assert select.select([read_fd], [], [], 10)[0]
                env['DISPLAY'] = ':' + os.read(read_fd, 64).decode().strip()
                os.close(read_fd)
            with socket.socket() as listener:
                listener.bind(('127.0.0.1', 0))
                port = listener.getsockname()[1]
            driver = subprocess.Popen([args.driver, '--host=127.0.0.1', f'--port={port}'], env=env, stdout=log, stderr=log)
            client = native.WebDriver(f'http://127.0.0.1:{port}')
            native.wait_for(lambda: client.request('GET','/status',session=False), 'driver')
            def start():
                result = client.request('POST','/session',{'capabilities':{'alwaysMatch':{'webkitgtk:browserOptions':{'binary':str(Path(args.application).resolve())}}}},session=False)
                client.session = result['sessionId']
                native.wait_for(lambda: client.js('return !!document.querySelector(\'[aria-label="Create session"]:not(:disabled)\')'), 'application')
            start()
            client.click('[aria-label="Create session"]')
            client.fill('#session-name','Diff test')
            client.fill('#session-directory',str(folder))
            client.click("//button[normalize-space()='Save session']",'xpath')
            snapshot = native.wait_for(lambda: (s if s['sessions'] else None) if (s := client.invoke('sessions')) else None,'session')
            session = snapshot['sessions'][0]
            if args.external_plugins_only:
                spec = importlib.util.spec_from_file_location('external_plugins', Path(__file__).with_name('external-plugin-native.py'))
                external_plugins = importlib.util.module_from_spec(spec)
                spec.loader.exec_module(external_plugins)
                def restart_external():
                    client.js("setTimeout(()=>window.__TAURI_INTERNALS__.invoke('quit',{confirmed:true}),0)")
                    client.request('DELETE', '')
                    native.wait_for(lambda: not [p for p in native.owned_processes(directory) if p['name'] != 'WebKitWebDriver'], 'restart cleanup')
                    start()
                external_plugins.check(client, native, directory, env, session, mark, Path(args.cli).resolve(), restart_external)
                return
            if args.osc_only:
                spec = importlib.util.spec_from_file_location('osc', Path(__file__).with_name('terminal-osc-native.py'))
                osc = importlib.util.module_from_spec(spec)
                spec.loader.exec_module(osc)
                osc.check(client, native, directory, env, session, mark, Path(args.cli).resolve())
                return
            if args.wait_only:
                spec = importlib.util.spec_from_file_location('wait', Path(__file__).with_name('terminal-wait-native.py'))
                waits = importlib.util.module_from_spec(spec)
                spec.loader.exec_module(waits)
                waits.check(client, native, directory, env, session, mark, Path(args.cli).resolve())
                return
            if args.notes_only:
                spec = importlib.util.spec_from_file_location('notes', Path(__file__).with_name('note-native.py'))
                notes = importlib.util.module_from_spec(spec)
                spec.loader.exec_module(notes)
                notes.check(client, native, directory, env, session, mark, Path(args.cli).resolve())
                return
            if args.demand_only:
                spec = importlib.util.spec_from_file_location('demand', Path(__file__).with_name('on-demand-native.py'))
                demand = importlib.util.module_from_spec(spec)
                spec.loader.exec_module(demand)
                demand.check(client, native, directory, env, session, mark, Path(args.cli).resolve())
                return
            if args.render_logs_only:
                spec = importlib.util.spec_from_file_location('render_logs', Path(__file__).with_name('render-logs-native.py'))
                render_logs = importlib.util.module_from_spec(spec)
                spec.loader.exec_module(render_logs)
                render_logs.check(client, native, env, session, mark, Path(args.cli).resolve())
                return
            created = client.invoke('create_tab',{'sessionId':session['id'],'actionId':'diff'})
            tab = created['sessions'][0]['selectedTabId']
            client.request('POST','/refresh',{})
            if args.syntax_only:
                native.wait_for(lambda: client.js("return !!document.querySelector('.diff-toolbar select')"), 'diff toolbar')
                # Hold worker messages so plain rendering is observable without timing races.
                def hold_syntax():
                    client.js("""
                        window.syntaxPosts=[];
                        window.syntaxPost=Worker.prototype.postMessage;
                        Worker.prototype.postMessage=function(...args) {
                            const worker=this;
                            window.syntaxPosts.push(()=>window.syntaxPost.apply(worker,args));
                        };
                    """)
                def release_syntax():
                    client.js("""
                        Worker.prototype.postMessage=window.syntaxPost;
                        for(const send of window.syntaxPosts.splice(0)) send();
                    """)
                hold_syntax()
                client.js("document.querySelector('.diff-uncommitted-field input').click()")
                client.click("//button[normalize-space()='Compare']", 'xpath')
                native.wait_for(lambda: client.js("return Array.from(document.querySelectorAll('.diff-code-insert')).some(el=>el.textContent.includes('const value = 42')) && window.syntaxPosts.length>0"), 'plain patch before worker delivery')
                assert client.js("return !document.querySelector('.diff-syntax-number')"), 'Patch must render before syntax work completes'
                mark('Plain patch renders while syntax worker requests are pending')
                release_syntax()
                native.wait_for(lambda: client.js("return !!document.querySelector('.diff-syntax-number')"), 'lazy syntax spans')
                def probe():
                    return client.js("""
                        const number=document.querySelector('.diff-syntax-number');
                        const keyword=number.closest('table').querySelector('.diff-syntax-keyword');
                        const color=el=>getComputedStyle(el).color;
                        return {
                            number:number.textContent, numberColor:color(number), keywordColor:color(keyword),
                            plainColor:color(number.closest('td')), background:getComputedStyle(number.closest('td')).backgroundColor,
                            oldString:Array.from(document.querySelectorAll('.diff-code-delete .diff-syntax-string')).map(el=>el.textContent).join(''),
                            comment:Array.from(document.querySelectorAll('.diff-syntax-comment')).some(el=>el.textContent.includes('continued')),
                            literal:Array.from(document.querySelectorAll('.diff-code')).some(el=>el.textContent==='console.log("<tag>&");')
                        };
                    """)
                first=probe()
                assert first['number']=='42' and first['oldString']=='"old"' and first['comment'] and first['literal'], first
                assert first['numberColor'] != first['plainColor'] and first['keywordColor'] != first['plainColor'], first
                assert first['background'] != 'rgba(0, 0, 0, 0)', first
                mark('Native lazy parser renders old/new syntax, multiline comments, literal text and preserved diff background')
                (directory/'syntax-dark.png').write_bytes(base64.b64decode(client.request('GET','/screenshot')))
                client.click('.titlebar-menu > summary')
                client.click("//button[normalize-space()='Configure…']", 'xpath')
                client.click('#settings-appearance')
                client.js("const el=document.querySelectorAll('.appearance-settings select')[1];el.value='light-plus';el.dispatchEvent(new Event('change',{bubbles:true}));")
                assert probe()['numberColor'] == first['numberColor'], 'Unsaved theme draft changed rendered syntax'
                client.click("//button[normalize-space()='Save configuration']", 'xpath')
                native.wait_for(lambda: probe()['numberColor'] != first['numberColor'], 'saved syntax theme update')
                client.click("//dialog[@open]//button[normalize-space()='Close']", 'xpath')
                second_probe=probe()
                assert second_probe['keywordColor'] != first['keywordColor'], second_probe
                (directory/'syntax-light.png').write_bytes(base64.b64decode(client.request('GET','/screenshot')))
                mark('Changing appearance updates rendered syntax colors live in WebKitGTK')
                hold_syntax()
                syntax_file=folder/'syntax.ts'
                syntax_source=syntax_file.read_text()
                for value in [43,44]:
                    syntax_file.write_text(syntax_source.replace('42',str(value)))
                    client.click("//button[normalize-space()='Refresh']", 'xpath')
                    native.wait_for(lambda: client.js("return Array.from(document.querySelectorAll('.diff-code-insert')).some(el=>el.textContent.includes(arguments[0])) && !document.querySelector('.diff-syntax-number')", f'const value = {value}'), f'plain updated patch {value}')
                release_syntax()
                native.wait_for(lambda: client.js("return document.querySelector('.diff-syntax-number')?.textContent==='44'"), 'latest worker result')
                assert client.js("return !Array.from(document.querySelectorAll('.diff-code-insert')).some(el=>el.textContent.includes('const value = 43'))")
                mark('Refresh during pending syntax work cancels stale results and colors only the latest patch')
                syntax_file.write_text(syntax_source)
                client.request('POST','/refresh',{})
                native.wait_for(lambda: client.js("return document.querySelector('.diff-syntax-number')?.textContent==='42'"), 'syntax after reload')
                assert probe()['numberColor']==second_probe['numberColor']
                mark('Reload restores comparison and selected syntax theme')
                assert (folder/'.git/index').read_bytes()==original_index
                mark('Syntax rendering leaves Git index unchanged')
                return
            native.wait_for(lambda: client.js("return document.querySelector('.diff-summary')?.textContent.includes('Base: main') && document.querySelector('.diff-toolbar select')?.value==='branch'"),'branch default and detected base')
            assert client.js("return !Array.from(document.querySelectorAll('.diff-toolbar label')).some(el=>el.textContent.includes('Repository folder'))")
            mark('Branch default displays detected base; repository settings absent from toolbar')
            initial_width = client.js("return Number(document.querySelector('[aria-label=\"Resize diff files sidebar\"]').getAttribute('aria-valuenow'))")
            point = client.js("const r=document.querySelector('.diff-sidebar .file-sidebar-resizer').getBoundingClientRect(); return {x:Math.round(r.x+r.width/2),y:Math.round(r.y+40)}")
            client.request('POST','/actions',{'actions':[{'type':'pointer','id':'resize-mouse','parameters':{'pointerType':'mouse'},'actions':[
                {'type':'pointerMove','duration':0,'x':point['x'],'y':point['y']},
                {'type':'pointerDown','button':0},
                {'type':'pointerMove','duration':150,'x':point['x']+50,'y':point['y']},
                {'type':'pointerUp','button':0}
            ]}]})
            native.wait_for(lambda: client.js("return Number(localStorage.getItem('ongleet.diff.sidebarWidth'))") == initial_width+50, 'saved drag width')
            assert client.js("return !document.querySelector('.file-sidebar-resize-overlay')")
            client.request('POST','/refresh',{})
            native.wait_for(lambda: client.js("return Number(document.querySelector('.diff-sidebar .file-sidebar-resizer')?.getAttribute('aria-valuenow'))") == initial_width+50, 'restored sidebar width')
            mark('Native pointer drag resizes Diff sidebar; localStorage restores width after reload')

            def mode(value):
                client.js("const el=document.querySelector('.diff-toolbar select'); Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype,'value').set.call(el,arguments[0]);el.dispatchEvent(new Event('change',{bubbles:true}));", value)
            mode('branch')
            client.js("const el=document.querySelector('.diff-uncommitted-field input');if(!el.checked)el.click()")
            client.click("//button[normalize-space()='Compare']",'xpath')
            native.wait_for(lambda: client.js("return document.querySelector('.diff-code-insert')?.textContent.includes('changed')"),'unified patch')
            mark('Manifest discovery, native SDK Git execution, unified rendering')
            if args.rendering_only:
                native.wait_for(lambda: client.js("return document.querySelectorAll('.diff-file-content table').length===42"), 'all patches remain expanded')
                assert client.js("return CSS.supports('content-visibility','auto') && CSS.supports('contain-intrinsic-block-size','auto 800px')"), 'WebKit must support offscreen rendering containment'
                native.wait_for(lambda: client.js("return Array.from(document.querySelectorAll('.diff-file-content')).filter(content=>!content.querySelector('table').checkVisibility({contentVisibilityAuto:true})).length>20"), 'offscreen patches skipped by WebKit')
                mark('All 42 patches stay expanded while WebKit skips more than 20 offscreen contents')
                client.click('.diff-layout nav button[title="zz-render-39.txt"]')
                native.wait_for(lambda: client.js("""
                    const file=document.querySelector('[data-diff-path="zz-render-39.txt"]');
                    const content=file.querySelector('.diff-file-content');
                    const viewer=document.querySelector('.diff-viewer').getBoundingClientRect();
                    const rect=file.getBoundingClientRect();
                    return content.querySelector('table').checkVisibility({contentVisibilityAuto:true}) && rect.top>=viewer.top-2 && rect.top<viewer.bottom;
                """), 'distant sidebar target becomes rendered')
                assert client.js("""
                    const node=document.querySelector('[data-diff-path="zz-render-39.txt"] .diff-code-insert');
                    const range=document.createRange();range.selectNodeContents(node);
                    getSelection().removeAllRanges();getSelection().addRange(range);
                    return getSelection().toString().includes('changed');
                """)
                mark('Sidebar navigation beyond twenty files reveals selectable patch text')
                (directory/'rendering.png').write_bytes(base64.b64decode(client.request('GET','/screenshot')))
                return
            if args.comment_index_only:
                spec = importlib.util.spec_from_file_location('index_check', Path(__file__).with_name('discussion-index-native.py'))
                index_check = importlib.util.module_from_spec(spec)
                spec.loader.exec_module(index_check)
                index_check.check(client, native, directory, env, session, tab, mark, Path(args.cli).resolve())
                return
            if args.checkboxes_only:
                spec = importlib.util.spec_from_file_location('checkboxes', Path(__file__).with_name('checkboxes-native.py'))
                checkboxes = importlib.util.module_from_spec(spec)
                spec.loader.exec_module(checkboxes)
                checkboxes.check(client, native, directory, tab, mark)
                return
            if args.selection_only:
                spec = importlib.util.spec_from_file_location('selection', Path(__file__).with_name('selection-send-native.py'))
                selection = importlib.util.module_from_spec(spec)
                spec.loader.exec_module(selection)
                selection.check(client, native, directory, env, session, tab, mark, Path(args.cli).resolve())
                return
            if args.comments_only:
                spec = importlib.util.spec_from_file_location('comments', Path(__file__).with_name('diff-comments-native.py'))
                comments = importlib.util.module_from_spec(spec)
                spec.loader.exec_module(comments)
                comments.check(client, native, directory, env, session, tab, mark, Path(args.cli).resolve())
                return
            if args.interactions_only:
                spec = importlib.util.spec_from_file_location('interactions', Path(__file__).with_name('tab-interactions-native.py'))
                interactions = importlib.util.module_from_spec(spec)
                spec.loader.exec_module(interactions)
                interactions.check(client, native, directory, env, session, tab, mark, Path(args.cli).resolve())
                return
            filter_layout = client.js("""
                const aside=document.querySelector('.diff-sidebar aside');
                const input=aside.querySelector('input');
                const nav=aside.querySelector('nav');
                const filler=document.createElement('div');
                filler.style.minHeight='3000px';
                nav.append(filler);
                const before=input.getBoundingClientRect();
                nav.scrollTop=500;
                const after=input.getBoundingClientRect();
                const fits=after.right < aside.getBoundingClientRect().right;
                const fixed=before.top===after.top && nav.scrollTop===500 && aside.scrollTop===0;
                filler.remove();
                nav.scrollTop=0;
                return {fixed, fits, before:before.top, after:after.top, right:after.right, asideRight:aside.getBoundingClientRect().right};
            """)
            assert filter_layout['fixed'] and filter_layout['fits'], filter_layout
            mark('Filename filter stays fixed while tree scrolls; input right border fits inside sidebar')

            native.wait_for(lambda: client.js("return !document.querySelector('.diff-panel [role=status]')"), 'patches loaded')
            assert client.js("""
                const node=document.querySelector('.diff-file[data-diff-path=\"hello.txt\"] .diff-code-insert');
                const range=document.createRange();
                range.selectNodeContents(node);
                return range.getBoundingClientRect().height > parseFloat(getComputedStyle(node).lineHeight)*2 &&
                    Array.from(document.querySelectorAll('.diff-file-content')).every(v=>v.scrollWidth<=v.clientWidth);
            """)
            assert client.js("const node=document.querySelector('.diff-file[data-diff-path=\"hello.txt\"] .diff-code-insert'); const range=document.createRange(); range.selectNodeContents(node); const s=getSelection();s.removeAllRanges();s.addRange(range);return s.toString().includes('changed')")
            assert client.js("const file=document.querySelector('.diff-file');const viewer=document.querySelector('.diff-viewer');const r=file.getBoundingClientRect();const v=viewer.getBoundingClientRect();return r.right < v.right && viewer.scrollWidth===viewer.clientWidth")
            mark('Long lines and unbroken words wrap with DOM text selection; right card border stays inside viewer')
            assert client.js("""
                const tree=Array.from(document.querySelectorAll('.diff-layout nav button')).map(row=>row.title);
                const panels=Array.from(document.querySelectorAll('.diff-file > header .diff-file-name')).map(row=>Array.from(row.childNodes).filter(node=>node.nodeType===Node.TEXT_NODE).map(node=>node.textContent).join('').trim());
                return tree.length===2 && tree[0].includes('z-second.txt') && tree[1]==='hello.txt' &&
                    panels.length===2 && panels.every((path,index)=>path===tree[index]);
            """)
            mark('Diff panels match folder-first tree order, including root-level files')
            client.js("""
                const viewer=document.querySelector('.diff-viewer');
                for (const content of viewer.querySelectorAll('.diff-file-content')) content.style.minHeight='1200px';
                viewer.scrollTop=100;
            """)
            native.wait_for(lambda: client.js("""
                const viewer=document.querySelector('.diff-viewer');
                const header=viewer.querySelector('.diff-file > header');
                return Math.abs(header.getBoundingClientRect().top-viewer.getBoundingClientRect().top)<2 &&
                    document.querySelector('.diff-layout nav button[aria-current=true]')?.title.includes('z-second.txt');
            """), 'sticky first file header')
            client.js("""
                const viewer=document.querySelector('.diff-viewer');
                const second=viewer.querySelectorAll('.diff-file')[1];
                const nav=document.querySelector('.diff-layout nav');
                nav.firstElementChild.style.paddingTop='1200px';
                for (const folder of nav.querySelectorAll('details')) folder.open=false;
                viewer.scrollTop+=second.getBoundingClientRect().top-viewer.getBoundingClientRect().top+100;
                window.diffExpectedScroll=viewer.scrollTop;
                nav.scrollTop=100;
            """)
            native.wait_for(lambda: client.js("""
                const viewer=document.querySelector('.diff-viewer');
                const header=viewer.querySelectorAll('.diff-file > header')[1];
                return Math.abs(header.getBoundingClientRect().top-viewer.getBoundingClientRect().top)<2 &&
                    document.querySelector('.diff-layout nav button[aria-current=true]')?.title==='hello.txt';
            """), 'scroll highlights next file and sticks its header')
            native.wait_for(lambda: client.js("""
                const nav=document.querySelector('.diff-layout nav');
                const row=nav.querySelector('button[aria-current=true]');
                const r=row.getBoundingClientRect(), n=nav.getBoundingClientRect();
                return nav.scrollTop>0 && r.top>=n.top-1 && r.bottom<=n.bottom+1 &&
                    document.querySelector('.diff-viewer').scrollTop===window.diffExpectedScroll;
            """), 'current tree row revealed without moving diff viewer')
            def assert_navigation_position():
                time.sleep(0.5)  # Allow the visibility-triggered refresh debounce to fire.
                native.wait_for(lambda: client.js("return !document.querySelector('.diff-panel [role=status]')"), 'navigation refresh complete')
                assert client.js("return document.querySelector('.diff-layout nav button[aria-current=true]')?.title==='hello.txt' && Math.abs(document.querySelector('.diff-viewer').scrollTop-window.diffExpectedScroll)<2"), 'Navigation lost selected file or scroll position'

            client.click(f"#tab-{session['tabs'][0]['id']}")
            client.click(f'#tab-{tab}')
            assert_navigation_position()
            mark('Tab navigation retains current file and exact nonzero scroll after refresh')
            client.click('[aria-label="Create session"]')
            client.fill('#session-name','Navigation sibling')
            client.fill('#session-directory',str(folder))
            client.click("//button[normalize-space()='Save session']",'xpath')
            client.click("//button[contains(@class,'session-choice')][.//span[normalize-space()='Diff test']]",'xpath')
            assert_navigation_position()
            mark('Session navigation retains current file and exact nonzero scroll after refresh')
            client.js("window.retainedArticle=document.querySelectorAll('.diff-file')[1]; window.retainedCode=window.retainedArticle.querySelector('.diff'); window.anchorOffset=window.retainedArticle.getBoundingClientRect().top-document.querySelector('.diff-viewer').getBoundingClientRect().top")
            second.write_text(''.join(f'new line {i}\n' for i in range(200)))
            client.click("//section[contains(@class,'diff-panel')]//button[normalize-space()='Refresh']",'xpath')
            time.sleep(0.5)
            native.wait_for(lambda: client.js("return !document.querySelector('.diff-panel [role=status]')"), 'changed patch refresh')
            assert client.js("return document.querySelectorAll('.diff-file')[1]===window.retainedArticle && window.retainedArticle.querySelector('.diff')===window.retainedCode && document.querySelector('.diff-layout nav button[aria-current=true]')?.title==='hello.txt' && Math.abs(window.retainedArticle.getBoundingClientRect().top-document.querySelector('.diff-viewer').getBoundingClientRect().top-window.anchorOffset)<2"), 'Changed earlier file displaced reading position or replaced unchanged DOM'
            second.write_text('second changed\n')
            client.click("//section[contains(@class,'diff-panel')]//button[normalize-space()='Refresh']",'xpath')
            time.sleep(0.5)
            native.wait_for(lambda: client.js("return !document.querySelector('.diff-panel [role=status]')"), 'restore fixture patch')
            mark('Growing an earlier patch retains current file, viewport offset and unchanged diff DOM')
            client.js("""
                const viewer=document.querySelector('.diff-viewer');
                for (const content of viewer.querySelectorAll('.diff-file-content')) content.style.minHeight='';
                for (const folder of document.querySelectorAll('.diff-layout nav details')) folder.open=false;
                viewer.scrollTop=0;
            """)
            native.wait_for(lambda: client.js("""
                const nav=document.querySelector('.diff-layout nav');
                const row=nav.querySelector('button[aria-current=true]');
                const r=row.getBoundingClientRect(), n=nav.getBoundingClientRect();
                return row.title.includes('z-second.txt') && r.top>=n.top-1 && r.bottom<=n.bottom+1 &&
                    Array.from(nav.querySelectorAll('details')).every(folder=>folder.open) &&
                    document.querySelector('.diff-viewer').scrollTop===0;
            """), 'tree follows scrolling back to first file')
            client.js("document.querySelector('.diff-layout nav > ul').style.paddingTop=''")
            mark('Scrolling keeps current filename header visible and updates the highlighted tree file')
            mark('Tree reveals current row in both directions, opens ancestors and preserves diff scroll position')
            if args.navigation_only:
                return

            assert client.js(f"return document.querySelector('#tab-{tab} .tab-name').textContent==='Diff (2)'")
            tags = client.invoke('sessions')['sessions'][0]['tags']
            assert any(tag['name'] == f'Diff #{tab}: 2 files' for tag in tags), tags
            client.click('.diff-file .diff-viewed input')
            assert client.js("const file=document.querySelector('.diff-file'); return file.querySelector('input').checked && !file.querySelector('.diff-file-content')")
            client.click('.diff-file .diff-fold')
            assert client.js("const file=document.querySelector('.diff-file'); return file.querySelector('input').checked && !!file.querySelector('.diff-file-content')")
            client.click('.diff-file .diff-fold')
            native.wait_for(lambda: client.js("return !document.querySelector('.diff-file:first-child .diff-file-content')"), 'collapsed viewed file')
            client.click("//button[normalize-space()='Refresh']",'xpath')
            native.wait_for(lambda: client.js("return !document.querySelector('.diff-panel [role=status]') && document.querySelector('.diff-file input')?.checked"), 'viewed marker retained')
            assert client.js("return !document.querySelector('.diff-file:first-child .diff-file-content')")
            mark('Viewed folds patch; independent expansion and unchanged refresh retain review state')

            file.write_text('refreshed\n')
            second.write_text('second changed refreshed\n')
            client.click("//section[contains(@class,'diff-panel')]//button[normalize-space()='Refresh']",'xpath')
            native.wait_for(lambda: client.js("return Array.from(document.querySelectorAll('.diff-code-insert')).some(el=>el.textContent.includes('refreshed'))"),'refresh')
            assert client.js("return !document.querySelector('.diff-file input').checked && !!document.querySelector('.diff-file:first-child .diff-file-content')")
            mark('Changed patch clears viewed marker, expands file and displays fresh contents')
            # The scroll scenario leaves folders closed; start the collapse check open.
            client.js("for (const folder of document.querySelectorAll('.diff-layout nav details')) folder.open=true")
            client.click('.diff-layout nav summary')
            assert client.js("return !document.querySelector('.diff-layout nav details').open")
            client.click('.diff-layout nav summary')
            client.click("//nav[@aria-label='Changed files']//button[contains(.,'z-second.txt')]",'xpath')
            assert client.js("return document.querySelector('.diff-layout nav button[aria-pressed=true]').textContent.includes('z-second.txt')")
            assert client.js("""
                const nav=document.querySelector('.diff-layout nav');
                const button=nav.querySelector('button[aria-pressed=true]');
                const label=button.querySelector('.diff-tree-label');
                const style=getComputedStyle(label);
                const border=getComputedStyle(button);
                return style.whiteSpace==='nowrap' && style.textOverflow==='ellipsis' && label.scrollWidth>label.clientWidth &&
                    button.getBoundingClientRect().right<=nav.getBoundingClientRect().right && nav.scrollWidth===nav.clientWidth &&
                    border.outlineStyle==='none' && border.borderRightWidth==='1px' && button.title.includes('long-filename-');
            """)
            mark('Nested long filenames truncate with ellipses; selected border stays inside row and full path remains in tooltip')

            native.wait_for(lambda: client.js("return document.querySelectorAll('.diff-file').length===2 && document.querySelectorAll('.diff-code-insert')[0]?.textContent.includes('second changed')"),'second file')
            client.click("//button[normalize-space()='Refresh']",'xpath')
            native.wait_for(lambda: client.js("return !document.querySelector('.diff-panel [role=status]') && document.querySelectorAll('.diff-code-insert')[0]?.textContent.includes('second changed')"),'retained selection')
            second.write_text('second original\n')
            client.click("//button[normalize-space()='Refresh']",'xpath')
            native.wait_for(lambda: client.js("return !document.querySelector('.diff-panel [role=status]') && Array.from(document.querySelectorAll('.diff-code-insert')).some(el=>el.textContent.includes('refreshed'))"),'removed selection fallback')
            assert client.js(f"return document.querySelector('#tab-{tab} .tab-name').textContent==='Diff (1)'")
            tags = client.invoke('sessions')['sessions'][0]['tags']
            assert any(tag['name'] == f'Diff #{tab}: 1 file' for tag in tags), tags
            assert not any(tag['name'] == f'Diff #{tab}: 2 files' for tag in tags), tags
            mark('Continuous page and tree navigation; tab and session changed-file counts update from two to one')

            def mode(value):
                client.js("const el=document.querySelector('.diff-toolbar select'); Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype,'value').set.call(el,arguments[0]);el.dispatchEvent(new Event('change',{bubbles:true}));", value)
            mode('refs')
            client.click("//button[normalize-space()='Compare']",'xpath')
            native.wait_for(lambda: client.js("return document.querySelector('.diff-code-insert')?.textContent.includes('original') && document.querySelector('.diff-summary').textContent.includes('Between two refs')"),'two refs')
            mark('Inline two-ref comparison renders committed changes')
            mode('branch')
            client.js("const el=document.querySelector('.diff-uncommitted-field input');if(!el.checked)el.click()")
            client.click("//button[normalize-space()='Compare']",'xpath')
            native.wait_for(lambda: client.js("return Array.from(document.querySelectorAll('.diff-code-insert')).some(el=>el.textContent.includes('refreshed'))"),'working directory restored')
            shell = session['tabs'][0]['id']
            client.click(f'#tab-{shell}')
            file.write_text('activation refreshed\n')
            client.click(f'#tab-{tab}')
            native.wait_for(lambda: client.js("return document.querySelector('.diff-code-insert')?.textContent.includes('activation refreshed')"),'activation refresh')
            file.write_text('refreshed\n')
            client.js("window.dispatchEvent(new Event('focus'))")
            native.wait_for(lambda: client.js("return Array.from(document.querySelectorAll('.diff-code-insert')).some(el=>el.textContent.includes('refreshed'))"),'focus refresh')
            mark('Tab activation and focus event refresh visible comparison')

            # Revision text fields are available in refs mode, not branch mode.
            mode('refs')
            client.fill('.diff-toolbar input[list]', 'missing')
            client.click("//button[normalize-space()='Compare']",'xpath')
            native.wait_for(lambda: client.js("return !!document.querySelector('.diff-panel [role=alert]')"),'invalid ref')
            assert client.js("return document.querySelector('.diff-code-insert').textContent.includes('refreshed') && document.querySelector('.diff-summary').textContent.includes('Stale')")
            mark('Failed comparison retains successful patch and marks stale')
            client.js("setTimeout(()=>window.__TAURI_INTERNALS__.invoke('quit',{confirmed:true}),0)")
            native.wait_for(lambda: not [p for p in native.owned_processes(directory) if p['name'] != 'WebKitWebDriver'],'quit',timeout=15)
            client.request('DELETE','')
            client.session=None
            start()
            native.wait_for(lambda: client.js("return Array.from(document.querySelectorAll('.diff-code-insert')).some(el=>el.textContent.includes('refreshed'))"),'restart comparison')
            assert client.js("return document.querySelector('.diff-mode-field select').value==='branch' && document.querySelectorAll('.diff-toolbar select')[1].value==='divergence' && document.querySelector('.diff-uncommitted-field input').checked"), 'Failed comparison overwrote the last successful branch configuration'
            mark('Restart restores successful settings and fetches fresh patch')
            assert client.js("return Number(document.querySelector('.diff-sidebar .file-sidebar-resizer').getAttribute('aria-valuenow'))") == initial_width+50
            client.click('.diff-sidebar .file-sidebar-resizer')
            client.request('POST','/actions',{'actions':[{'type':'key','id':'resize-keyboard','actions':[
                {'type':'keyDown','value':'\ue012'}, {'type':'keyUp','value':'\ue012'}
            ]}]})
            native.wait_for(lambda: client.js("return Number(localStorage.getItem('ongleet.diff.sidebarWidth'))") == initial_width+40, 'keyboard resize')
            mark('Sidebar width survives application restart and supports keyboard resizing')

            assert (folder/'.git/index').read_bytes()==original_index
            assert file.read_text()=='refreshed\n'
            mark('Git index and tracked contents remain unchanged by viewer')
            (directory/'screen.png').write_bytes(base64.b64decode(client.request('GET','/screenshot')))
            siblings = [p['pid'] for p in native.owned_processes(directory) if p['name']=='sleep']
            assert siblings, 'Expected a live sibling terminal process'
            def gone(pid):
                return not Path(f'/proc/{pid}').exists()
            slow.touch()
            client.click("//section[contains(@class,'diff-panel')]//button[normalize-space()='Refresh']",'xpath')
            native.wait_for(lambda: active.exists(), 'slow Git running')
            pid=int(active.read_text())
            client.click(f'#tab-{shell}')
            native.wait_for(lambda: gone(pid),'hidden Git cancellation')
            slow.unlink()
            active.unlink()
            client.click(f'#tab-{tab}')
            native.wait_for(lambda: client.js("return !document.querySelector('.diff-panel [role=status]') && Array.from(document.querySelectorAll('.diff-code-insert')).some(el=>el.textContent.includes('refreshed'))"),'visible comparison')
            mark('Hiding cancels and reaps active Git work; returning restores comparison')
            slow.touch()
            client.click("//section[contains(@class,'diff-panel')]//button[normalize-space()='Refresh']",'xpath')
            native.wait_for(lambda: active.exists(), 'Git running before WebView reload')
            reload_pid=int(active.read_text())
            client.request('POST','/refresh',{})
            native.wait_for(lambda: gone(reload_pid),'reloaded Git cleanup')
            native.wait_for(lambda: active.exists() and int(active.read_text()) != reload_pid,'fresh comparison after reload')
            replacement_pid=int(active.read_text())
            client.click(f'#tab-{shell}')
            native.wait_for(lambda: gone(replacement_pid),'replacement Git cancellation')
            slow.unlink()
            active.unlink()
            client.click(f'#tab-{tab}')
            native.wait_for(lambda: client.js("return !document.querySelector('.diff-panel [role=status]') && Array.from(document.querySelectorAll('.diff-code-insert')).some(el=>el.textContent.includes('refreshed'))"),'comparison after active reload')
            assert all(Path(f'/proc/{pid}').exists() for pid in siblings)
            mark('Reload during active Git reaps the old process, starts a fresh comparison and preserves sibling PTYs')

            slow.touch()
            client.click("//section[contains(@class,'diff-panel')]//button[normalize-space()='Refresh']",'xpath')
            native.wait_for(lambda: active.exists(), 'Git running before session switch')
            switch_pid=int(active.read_text())
            client.click('[aria-label="Create session"]')
            client.fill('#session-name','Sibling session')
            client.fill('#session-directory',str(folder))
            client.click("//button[normalize-space()='Save session']",'xpath')
            native.wait_for(lambda: gone(switch_pid),'session switch Git cleanup')
            slow.unlink()
            active.unlink()
            client.click("//button[contains(@class,'session-choice')][.//span[normalize-space()='Diff test']]",'xpath')
            native.wait_for(lambda: client.js("return !document.querySelector('.diff-panel [role=status]') && Array.from(document.querySelectorAll('.diff-code-insert')).some(el=>el.textContent.includes('refreshed'))"),'comparison after session switch')
            assert all(Path(f'/proc/{pid}').exists() for pid in siblings)
            mark('Session switching cancels active Git and restores comparison without restarting sibling PTYs')

            slow.touch()
            client.click("//section[contains(@class,'diff-panel')]//button[normalize-space()='Refresh']",'xpath')
            native.wait_for(lambda: active.exists(), 'closing Git running')
            pid=int(active.read_text())
            client.click(f'#tab-{tab} + .tab-close')
            native.wait_for(lambda: gone(pid),'closed Git cleanup')
            assert all(Path(f'/proc/{pid}').exists() for pid in siblings)
            assert any(entry['kind']=='tab' and entry['name']=='Diff' for entry in client.invoke('archives')['entries'])
            assert not any(t['id']==tab for row in client.invoke('sessions')['sessions'] for t in row['tabs'])
            mark('Archiving during active Git work reaps child, retains an archive and preserves sibling PTY')
        except Exception as error:
            report['error']=str(error)
            if client and client.session:
                try: (directory/'failure.txt').write_text(client.js('return document.body.innerText'))
                except Exception: pass
            raise
        finally:
            if client and client.session:
                try:
                    client.js("setTimeout(()=>window.__TAURI_INTERNALS__.invoke('quit',{confirmed:true}),0)")
                    client.request('DELETE','')
                except Exception: pass
            try: native.wait_for(lambda: not [p for p in native.owned_processes(directory) if p['name'] != 'WebKitWebDriver'],'cleanup',timeout=10)
            except AssertionError: pass
            report['cleanupSurvivors']=[p for p in native.owned_processes(directory) if p['name'] != 'WebKitWebDriver']
            for process in report['cleanupSurvivors']:
                try: os.kill(process['pid'],signal.SIGKILL)
                except ProcessLookupError: pass
            for process in [driver,display]:
                if process:
                    process.terminate()
                    process.wait(timeout=5)
            (directory/'report.json').write_text(json.dumps(report,indent=2))
            print(directory,flush=True)


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    for name in ['application','driver']: parser.add_argument('--'+name,required=True)
    parser.add_argument('--checkboxes-only', action='store_true')
    parser.add_argument('--notes-only', action='store_true')
    parser.add_argument('--selection-only', action='store_true')
    parser.add_argument('--comment-index-only', action='store_true')
    parser.add_argument('--comments-only', action='store_true')
    parser.add_argument('--rendering-only', action='store_true')
    parser.add_argument('--syntax-only', action='store_true')
    parser.add_argument('--interactions-only', action='store_true')
    parser.add_argument('--demand-only', action='store_true')
    parser.add_argument('--navigation-only', action='store_true')
    parser.add_argument('--render-logs-only', action='store_true')
    parser.add_argument('--osc-only', action='store_true')
    parser.add_argument('--wait-only', action='store_true')
    parser.add_argument('--external-plugins-only', action='store_true')
    parser.add_argument('--cli', default='src-tauri/target/debug/ongleet')
    parser.add_argument('--xvfb',default='/usr/bin/Xvfb')
    parser.add_argument('--backend',choices=['x11','wayland'],default='x11')
    run(parser.parse_args())
