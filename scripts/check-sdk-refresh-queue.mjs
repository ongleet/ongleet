import assert from 'node:assert/strict';
import { createRefreshQueue } from '../src/sdk/refresh-queue.ts';

// Control only the scheduling boundary; reads and invalidation run real production logic.
const originalSetTimeout = globalThis.setTimeout;
const originalClearTimeout = globalThis.clearTimeout;
const timers = new Map();
let nextTimer = 0;
globalThis.setTimeout = (callback) => {
  timers.set(++nextTimer, callback);
  return nextTimer;
};
globalThis.clearTimeout = (id) => timers.delete(id);
const tick = () => new Promise(setImmediate);
function flushTimers() {
  const pending = [...timers.values()];
  timers.clear();
  pending.forEach((callback) => callback());
}
const values = [];
const errors = [];
let reads = 0;
let resolveRead;
let rejectRead;
const queue = createRefreshQueue(
  () => {
    reads++;
    return new Promise((resolve, reject) => {
      resolveRead = resolve;
      rejectRead = reject;
    });
  },
  (value) => values.push(value),
  (error) => errors.push(error.message),
);
try {
  const initial = queue.refresh();
  assert.equal(reads, 1, 'Initial loading is immediate');
  for (let i = 0; i < 100; i++) queue.schedule();
  assert.equal(reads, 1, 'Events cannot overlap a pending read');
  resolveRead('stale');
  await initial;
  assert.deepEqual(values, [], 'An invalidated response must not be published');
  assert.equal(timers.size, 1, 'A burst requires one trailing read');
  flushTimers();
  assert.equal(reads, 2);
  resolveRead('latest');
  await tick();
  assert.deepEqual(values, ['latest']);
  assert.equal(timers.size, 0, 'Settled readers must not poll');
  for (let i = 0; i < 100; i++) queue.schedule();
  assert.equal(timers.size, 1, 'Idle bursts share a fixed batching window');
  flushTimers();
  rejectRead(new Error('Unavailable'));
  await tick();
  assert.deepEqual(errors, ['Unavailable']);
  queue.schedule();
  flushTimers();
  resolveRead('recovered');
  await tick();
  assert.deepEqual(values, ['latest', 'recovered']);
  queue.schedule();
  queue.dispose();
  assert.equal(timers.size, 0, 'Disposal cancels pending reloads');
  await queue.refresh();
  assert.equal(reads, 4, 'Disposed readers cannot start new work');

  let finish;
  const late = createRefreshQueue(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
    () => assert.fail('Disposed response published'),
    () => assert.fail('Disposed failure published'),
  );
  const pending = late.refresh();
  late.dispose();
  finish('late');
  await pending;
  console.log('PASS: batched refreshes, bounded reads, stale suppression, recovery and disposal');
} finally {
  queue.dispose();
  globalThis.setTimeout = originalSetTimeout;
  globalThis.clearTimeout = originalClearTimeout;
}
