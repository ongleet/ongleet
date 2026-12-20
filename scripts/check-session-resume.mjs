import assert from 'node:assert/strict';
import { advanceQueue, initialQueue } from '../src/session-resume.ts';

function tab(id, executable = 'sh') {
  return { id, kind: 'terminal', isOpen: true, resumeOnStart: true, config: { executable } };
}
const codex = tab(21, '/usr/bin/ong-codex');
const claude = tab(22, 'ong-claude');
const opencode = tab(23, 'ong-opencode.exe');
const workspace = {
  selectedId: 2,
  sessions: [
    { id: 1, tabs: [tab(11), tab(12)] },
    { id: 2, tabs: [codex, claude, opencode] },
    { id: 3, tabs: [tab(31)] },
    { id: 4, tabs: [tab(41)] },
    {
      id: 5,
      tabs: [
        { ...tab(51), isOpen: false },
        { ...tab(52), runtimePresent: true },
        { ...tab(53), resumeOnStart: false },
        { ...tab(54), config: { loadOnDemand: true } },
        { ...tab(55), kind: 'note' },
      ],
    },
  ],
};
let queue = initialQueue(workspace);
assert.deepEqual(
  queue.map((b) => b.session),
  [1, 2, 3, 4],
);
const statuses = {};
const running = { state: 'running' };
function step(now, expected) {
  queue = advanceQueue(queue, workspace, statuses, now);
  assert.deepEqual(
    queue.filter((b) => b.until !== undefined).map((b) => b.session),
    expected,
  );
  assert.equal(advanceQueue(queue, workspace, statuses, now), queue);
}
step(0, [2]);
statuses[21] = statuses[22] = statuses[23] = running;
step(50, [2]);
codex.codexActivity = 'starting';
claude.codexActivity = 'idle';
step(100, [2]);
workspace.selectedId = 4;
step(200, [2, 4]);
statuses[41] = running;
step(250, [2]);
workspace.selectedId = 2;
step(300, [2]);
codex.codexActivity = 'question';
step(325, [2]);
opencode.codexActivity = 'idle';
step(350, [1]);
statuses[11] = running;
step(400, [1]);
statuses[12] = null;
step(410, [3]);
statuses[31] = { state: 'exited', code: 1 };
step(420, []);
assert.equal(queue.length, 0);
workspace.sessions[0].tabs.push(tab(13));
step(430, []);

// No selection, removal while queued, and a consent prompt that never resolves.
workspace.selectedId = null;
for (const id of Object.keys(statuses)) delete statuses[id];
workspace.sessions[0].tabs = [];
codex.codexActivity = 'starting';
queue = initialQueue(workspace);
step(1000, [2]);
workspace.sessions[2].tabs[0].isOpen = false;
step(10999, [2]);
step(11000, [4]);
statuses[41] = running;
step(11001, []);
console.log('Session priority, agent readiness, failure, closure and timeout passed');
