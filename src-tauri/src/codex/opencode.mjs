import { execFile } from 'node:child_process';
import { Plugin } from '@opencode/plugin/tui';
import { createEffect } from 'solid-js';

export default Plugin.define({
  id: 'ongleet.activity',
  setup(context) {
    const { session } = context.data;
    let restoring = process.env.ONGLEET_OPENCODE_RESUME;
    let completed = 0;
    let previous;
    let pending;
    let writing = false;

    // Keep at most one helper and one newer snapshot, without blocking the TUI.
    function flush() {
      if (writing || !pending) return;
      const input = pending;
      pending = undefined;
      writing = true;
      const child = execFile(
        process.env.ONGLEET_CODEX_HOOK_EXE,
        ['--internal-opencode-record'],
        { timeout: 3000, maxBuffer: 8192 },
        (error) => {
          writing = false;
          if (error && process.env.ONGLEET_DEBUG === '1') console.error(error.message);
          flush();
        },
      );
      child.stdin.on('error', () => {});
      child.stdin.end(input);
    }

    function report() {
      const route = context.ui.router.current();
      if (route.type !== 'session' && route.type !== 'home') return;
      // OpenCode initially renders home even when resuming an existing session.
      if (restoring && route.type === 'home') return;
      const id = route.type === 'session' ? session.root(route.sessionID) : null;
      if (id && !session.get(id)) return;
      restoring = undefined;
      let activity = 'idle';
      if (id) {
        const family = session.family(id);
        if (family.some((key) => session.form.list(key, context.location)?.length)) {
          activity = 'question';
        } else if (family.some((key) => session.permission.list(key)?.length)) {
          activity = 'approval';
        } else if (session.status(id) === 'running') {
          activity = 'working';
        }
      }
      const snapshot = JSON.stringify({ session: id, activity, completed });
      if (previous === snapshot) return;
      previous = pending = snapshot;
      flush();
    }

    const stop = context.data.on('session.execution.succeeded', (event) => {
      const route = context.ui.router.current();
      if (route.type === 'session' && session.root(route.sessionID) === event.data.sessionID) {
        completed++;
        report();
      }
    });
    const remove = context.ui.slot({
      append: 'app',
      render() {
        createEffect(report);
        return null;
      },
    });
    return () => {
      stop();
      remove();
    };
  },
});
