import assert from 'node:assert/strict';
import { Terminal } from 'ghostty-web';
import { attachTerminalScroll } from '../src/terminal-scroll.ts';

let now = 0;
let nextId = 0;
const frames = new Map();
Object.defineProperty(globalThis, 'performance', { value: { now: () => now } });
globalThis.requestAnimationFrame = (callback) => {
  frames.set(++nextId, callback);
  return nextId;
};
globalThis.cancelAnimationFrame = (id) => frames.delete(id);
function advance(ms) {
  now += ms;
  const pending = [...frames.values()];
  frames.clear();
  pending.forEach((callback) => callback(now));
}
let visible = true;
let alternate = false;
let tracking = false;
// Exercise the pinned terminal's real viewport and custom-handler APIs.
const term = Object.assign(Object.create(Terminal.prototype), {
  viewportY: 0,
  rows: 24,
  wasmTerm: { isAlternateScreen: () => alternate },
  renderer: { getMetrics: () => ({ height: 20 }) },
  getScrollbackLength: () => 200,
  hasMouseTracking: () => tracking,
  scrollEmitter: { fire() {} },
  showScrollbar() {},
});
const scroll = attachTerminalScroll(term, () => visible);
const wheel = (deltaY, deltaMode = 0) => term.customWheelEventHandler({ deltaY, deltaMode });
try {
  wheel(-120);
  assert.equal(term.viewportY, 0, 'Wheel starts an animation without an immediate jump');
  advance(30);
  assert.ok(term.viewportY > 0 && term.viewportY < 6);
  wheel(-120);
  advance(120);
  assert.equal(term.viewportY, 12, 'Rapid wheel events accumulate their full distance');
  assert.equal(frames.size, 0, 'Settled scrolling schedules no idle frames');
  wheel(-120);
  advance(30);
  const reversal = term.viewportY;
  wheel(40);
  advance(120);
  assert.equal(
    term.viewportY,
    reversal - 2,
    'Direction reversal responds from the displayed position',
  );
  wheel(-120);
  term.viewportY = 0;
  advance(16);
  assert.equal(term.viewportY, 0, 'External navigation cancels pending motion');
  wheel(-120);
  visible = false;
  advance(16);
  assert.equal(frames.size, 0, 'Hidden terminals stop animating');
  visible = true;
  alternate = true;
  wheel(-120);
  assert.equal(frames.size, 0, 'Alternate screens never scroll local history');
  alternate = false;
  tracking = true;
  wheel(-120);
  assert.equal(frames.size, 0, 'Application mouse tracking bypasses local scrolling');
  tracking = false;
  wheel(-500, 2);
  advance(120);
  assert.equal(term.viewportY, 200, 'Page scrolling clamps to available history');
  wheel(2, 1);
  advance(120);
  assert.equal(term.viewportY, 198, 'Line scrolling respects deltaMode');
  wheel(40);
  scroll.dispose();
  assert.equal(frames.size, 0);
  assert.equal(term.customWheelEventHandler, undefined);
  console.log(
    'PASS: timed history scrolling, accumulation, reversal, cancellation, modes and cleanup',
  );
} finally {
  scroll.dispose();
}
