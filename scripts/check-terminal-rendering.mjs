import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { CanvasRenderer, Ghostty } from 'ghostty-web';
import { prepareTerminalRendering } from '../src/terminal-rendering.ts';

const bytes = await readFile(
  new URL('../node_modules/ghostty-web/ghostty-vt.wasm', import.meta.url),
);
const ghostty = await Ghostty.load(`data:application/wasm;base64,${bytes.toString('base64')}`);
const buffer = ghostty.createTerminal(80, 24);
const frames = new Map();
let nextFrame = 0;
let now = 0;
Object.defineProperty(globalThis, 'performance', { value: { now: () => now } });
const timers = new Map();
globalThis.setTimeout = (callback, delay) => {
  timers.set(++nextFrame, { callback, due: now + delay });
  return nextFrame;
};
globalThis.clearTimeout = (id) => timers.delete(id);
function advance(ms) {
  now += ms;
  for (const [id, timer] of timers) {
    if (timer.due <= now) {
      timers.delete(id);
      timer.callback();
    }
  }
}
globalThis.requestAnimationFrame = (callback) => {
  frames.set(++nextFrame, callback);
  return nextFrame;
};
globalThis.cancelAnimationFrame = (id) => frames.delete(id);
function flush() {
  const pending = [...frames.values()];
  frames.clear();
  pending.forEach((callback) => callback(0));
}
let visible = true;
let paints = 0;
let rows = 0;
const listeners = new Set();
const subscribe = (callback) => {
  listeners.add(callback);
  return { dispose: () => listeners.delete(callback) };
};
// Real pinned renderer and WASM; replace only DOM/canvas drawing and the clock.
const renderer = Object.assign(Object.create(CanvasRenderer.prototype), {
  canvas: { width: 80, height: 24 },
  metrics: { width: 1, height: 1 },
  devicePixelRatio: 1,
  lastCursorPosition: { x: 0, y: 0 },
  lastViewportY: 0,
  cursorVisible: true,
  cursorBlink: false,
  hoveredHyperlinkId: 0,
  previousHoveredHyperlinkId: 0,
  hoveredLinkRange: null,
  previousHoveredLinkRange: null,
  renderLine() {
    rows++;
  },
  renderCursor() {},
  renderScrollbar() {},
});
const draw = renderer.render.bind(renderer);
renderer.render = (...args) => {
  paints++;
  draw(...args);
};
const term = {
  renderer,
  wasmTerm: buffer,
  viewportY: 0,
  startRenderLoop() {
    throw new Error('Idle render loop started');
  },
  lastCursorY: 0,
  cursorMoveEmitter: { fire() {} },
  scrollbarOpacity: 0,
  write: (data) => buffer.write(data),
  getScrollbackLength: () => buffer.getScrollbackLength(),
  getScrollbackLine: (i) => buffer.getScrollbackLine(i),
  onSelectionChange: subscribe,
  onScroll: subscribe,
};
let replaying = false;
const rendering = prepareTerminalRendering(
  term,
  () => visible,
  () => replaying,
);
try {
  term.startRenderLoop();
  rendering.opened();
  term.write(new TextEncoder().encode('history line\r\n'.repeat(100)));
  term.write(new TextEncoder().encode('final marker'));
  assert.equal(frames.size, 1, 'Burst writes must coalesce');
  flush();
  assert.equal(paints, 1);
  assert.equal(frames.size, 0, 'Settled output must leave no frame scheduled');
  term.viewportY = 10;
  listeners.forEach((callback) => callback());
  flush();
  assert.equal(rows, 48, 'Returning to history must paint all visible rows');
  const settled = paints;
  for (let i = 0; i < 60; i++) flush();
  assert.equal(paints, settled, 'Unchanged scrollback must not repaint');
  renderer.setHoveredHyperlinkId(3);
  assert.equal(frames.size, 1, 'Hover still invalidates without the upstream loop');
  visible = false;
  rendering.visibilityChanged();
  assert.equal(frames.size, 0, 'Hiding cancels pending drawing');
  term.write(new TextEncoder().encode(' hidden update'));
  assert.equal(frames.size, 0, 'Hidden output must parse without scheduling a frame');
  assert.match(
    buffer
      .getLine(23)
      .map((c) => String.fromCodePoint(c.codepoint || 32))
      .join(''),
    /hidden update/,
  );
  visible = true;
  rendering.visibilityChanged();
  flush();
  assert.equal(paints, settled + 1, 'Returning must redraw hidden changes');
  term.viewportY = 0;
  listeners.forEach((callback) => callback());
  flush();
  rows = 0;
  term.write(new TextEncoder().encode('!'));
  flush();
  assert.equal(rows, 0, 'Output waits for the refresh interval');
  advance(20);
  term.write(new TextEncoder().encode('?'));
  flush();
  assert.equal(rows, 0, 'Continuous output cannot bypass the cap');
  advance(14);
  flush();
  assert.equal(timers.size, 0, 'Settled output leaves no timer');
  assert.ok(rows > 0 && rows < 24, 'Small output must retain dirty-row painting');
  term.write(new TextEncoder().encode('!'));
  assert.equal(timers.size, 1);
  rendering.expectEcho();
  term.write(new TextEncoder().encode('a'));
  assert.equal(timers.size, 0, 'Echo cancels a pending output delay');
  rows = 0;
  flush();
  assert.ok(rows > 0 && rows < 24, 'Echo paints dirty rows on the next frame');
  term.write(new TextEncoder().encode('b'));
  assert.equal(timers.size, 1, 'Only the first response bypasses the cap');
  renderer.setHoveredLinkRange(null);
  assert.equal(timers.size, 0, 'Interactions bypass the output delay');
  flush();
  for (let i = 0; i < 9; i++) rendering.expectEcho();
  for (let i = 0; i < 8; i++) {
    term.write(new TextEncoder().encode('x'));
    assert.equal(frames.size, 1, 'Each outstanding echo gets the next frame');
    flush();
  }
  term.write(new TextEncoder().encode('x'));
  assert.equal(timers.size, 1, 'Echo allowance stops at the window boundary');
  rendering.expectEcho();
  advance(251);
  flush();
  term.write(new TextEncoder().encode('x'));
  assert.equal(timers.size, 1, 'Unused echo expires');
  rendering.expectEcho();
  term.write(new TextEncoder().encode('x'.repeat(513)));
  assert.equal(timers.size, 1, 'Bulk output keeps its normal refresh interval');
  term.write(new TextEncoder().encode('x'));
  assert.equal(timers.size, 1, 'Bulk output clears the echo window');
  const beforeReplay = paints;
  replaying = true;
  advance(100);
  flush();
  for (let i = 0; i < 400; i++) {
    term.write(new TextEncoder().encode('restoring ' + i + '\r\n'));
    renderer.render(buffer, true, 0, term);
    advance(40);
    flush();
  }
  assert.equal(paints, beforeReplay, 'No intermediate replay frames');
  assert.equal(frames.size, 0);
  assert.equal(timers.size, 0);
  replaying = false;
  rows = 0;
  rendering.invalidate(true);
  flush();
  assert.equal(paints, beforeReplay + 1);
  assert.equal(rows, 24, 'Replay completion must redraw the entire viewport');
  assert.match(
    buffer
      .getLine(22)
      .map((c) => String.fromCodePoint(c.codepoint || 32))
      .join(''),
    /restoring 399/,
  );
  term.write(new TextEncoder().encode('live'));
  rendering.dispose();
  assert.equal(frames.size, 0, 'Disposal cancels pending drawing');
  assert.equal(listeners.size, 0);
  console.log(
    'PASS: coalesced output, no idle/scrollback frames, hidden parsing, hover, visibility and disposal',
  );
} finally {
  rendering.dispose();
  buffer.free();
}
