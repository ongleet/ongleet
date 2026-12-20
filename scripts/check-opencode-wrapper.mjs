import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { registerHooks } from 'node:module';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { setTimeout as delay } from 'node:timers/promises';

const wrapper = resolve('src-tauri/target/debug/ong-opencode');
const id = 'ses_fixture';

// Stand in for the TUI host, exercising the embedded plugin and actual record helper.
async function tui() {
  const config = JSON.parse(process.env.OPENCODE_CLI_CONFIG_CONTENT);
  assert.equal(config.plugins[0], 'existing-plugin');
  const plugin = join(config.plugins.at(-1), 'tui.ts');
  registerHooks({
    resolve(specifier, context, next) {
      const source = {
        '@opencode/plugin/tui': 'export const Plugin = { define: value => value }',
        'solid-js': 'export const createEffect = fn => { globalThis.update = fn; fn() }',
      }[specifier];
      if (source) return { url: `data:text/javascript,${source}`, shortCircuit: true };
      return next(specifier, context);
    },
  });
  const { default: activity } = await import(plugin);
  const mapping = join(process.env.ONGLEET_CODEX_DATA, 'opencode-sessions/1/2.json');
  const read = () => JSON.parse(readFileSync(mapping));
  async function expect(state, completed = 0) {
    for (let i = 0; i < 200; i++) {
      const current = read();
      if (current.activity === state && current.completed_turns === completed) return current;
      await delay(10);
    }
    assert.fail(`Expected ${state}, ${completed} completions, got ${JSON.stringify(read())}`);
  }
  const resume = process.env.EXPECT_RESUME === 'yes';
  assert.deepEqual(
    process.argv.slice(3),
    resume ? ['--standalone', '--session', id] : ['--standalone'],
  );
  let route = { type: 'home' };
  let status = 'idle';
  let questions = [];
  let permissions = [];
  let succeeded;
  activity.setup({
    ui: { router: { current: () => route }, slot: ({ render }) => render() },
    data: {
      on(type, callback) {
        assert.equal(type, 'session.execution.succeeded');
        succeeded = callback;
      },
      session: {
        root: (key) => key,
        family: (key) => [key],
        get: (key) => ({ id: key }),
        status: () => status,
        form: { list: () => questions },
        permission: { list: () => permissions },
      },
    },
  });
  if (!resume) assert.equal((await expect('idle')).conversation, null);
  route = { type: 'session', sessionID: id };
  status = 'running';
  globalThis.update();
  assert.equal((await expect('working')).conversation, id);
  permissions = [{}];
  globalThis.update();
  await expect('approval');
  questions = [{}];
  globalThis.update();
  await expect('question');
  questions = permissions = [];
  status = 'idle';
  succeeded({ data: { sessionID: 'ses_other' } });
  succeeded({ data: { sessionID: id } });
  await expect('idle', 1);
}

if (process.argv[2] === 'fixture') {
  await tui();
} else {
  const root = mkdtempSync(join(tmpdir(), 'ong-opencode-'));
  try {
    writeFileSync(join(root, 'opencode'), '#!/bin/sh\nexec node "$FIXTURE" fixture "$@"\n', {
      mode: 0o700,
    });
    const env = {
      ...process.env,
      PATH: `${root}:${process.env.PATH}`,
      FIXTURE: fileURLToPath(import.meta.url),
      ONGLEET_CODEX_DATA: root,
      OPENCODE_CLI_CONFIG_CONTENT: '{"plugins":["existing-plugin"]}',
    };
    const args = ['--session-id', '1', '--tab-id', '2', '--no-restart'];
    for (const mode of ['new', 'resume', 'fresh']) {
      const result = spawnSync(wrapper, mode === 'fresh' ? [...args, '--fresh'] : args, {
        env: { ...env, EXPECT_RESUME: mode === 'resume' ? 'yes' : 'no' },
        timeout: 15000,
        encoding: 'utf8',
      });
      assert.equal(result.status, 0, result.stderr || String(result.error));
    }
    const conflict = spawnSync(wrapper, [...args, '--', '--prompt', 'do not replay'], { env });
    assert.match(conflict.stderr.toString(), /conflicts with managed OpenCode/);
    console.log('OpenCode activity, resume, fresh start and prompt replay protection passed');
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}
