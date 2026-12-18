import assert from 'node:assert/strict';
import {
  Prediction,
  echoScreen,
  EchoOverlay,
} from '../src/plugins/terminal/src/predictive-echo.ts';

const row = (text, mode = 0) => ({ x: text.length, y: 2, mode, line: text.padEnd(180) });
function warmed(delay = 60) {
  const echo = new Prediction();
  let text = '';
  for (const key of 'abc') {
    echo.input(key, row(text), 100 * text.length);
    assert.equal(echo.preview, undefined);
    echo.observe(row(text + key), 100 * text.length + delay);
    text += key;
  }
  return echo;
}
const local = warmed(30);
local.input('d', row('abc'), 300);
assert.equal(local.preview, undefined);
const p = warmed();
p.input('d', row('abc'), 300);
p.input('é', row('abc'), 305);
assert.deepEqual(p.preview, { x: 3, y: 2, text: 'dé' });
p.observe(row('abc'), 320);
assert.equal(p.preview.text, 'dé');
p.observe(row('abcd'), 345);
assert.deepEqual(p.preview, { x: 4, y: 2, text: 'é' });
p.observe(row('abcdé'), 360);
assert.equal(p.preview, undefined);
p.input('x', row('abcdé'), 400);
p.observe(row('abcdé!'), 440);
assert.equal(p.tracking, false);
p.input('x', row('abcdé!'), 500);
assert.equal(p.preview, undefined);
for (const invalid of [
  undefined,
  row('abc', 1),
  row('a'),
  row('abd'),
  row('abc!'),
  { ...row('abc'), y: 3 },
]) {
  const echo = warmed();
  echo.input('d', row('abc'), 300);
  echo.observe(invalid, 350);
  assert.equal(echo.tracking, false);
}
for (const key of ['\r', '\x1b', '\t', '中', '🙂', 'abc', '\x1b[200~text']) {
  const echo = warmed();
  echo.input(key, row('abc'), 300);
  assert.equal(echo.tracking, false);
}
for (const text of ['Password: ', 'Mot de passe : ', 'Enter PIN: ', 'Passphrase: ']) {
  const echo = warmed();
  echo.input('x', row(text), 300);
  assert.equal(echo.tracking, false);
}
const expired = warmed();
expired.input('d', row('abc'), 300);
expired.input('e', row('abc'), 800);
assert.equal(expired.deadline, 1300);
expired.observe(row('abc'), 1300);
assert.equal(expired.tracking, false);
const bounded = warmed();
for (let i = 0; i < 128; i++) bounded.input('x', row('abc'), 300 + i);
assert.equal(bounded.preview.text.length, 128);
bounded.input('x', row('abc'), 500);
assert.equal(bounded.tracking, false);
console.log(
  'PASS: confidence, RTT, partial confirmation, correction, sensitive prompts, expiry and bounds',
);

const fullScreen = {
  hasSelection: () => false,
  hasMouseTracking: () => true,
  getMode: () => false,
  wasmTerm: {
    isAlternateScreen: () => true,
    getCursor: () => ({ x: 2, y: 1, visible: true }),
    getLine: () => [...'›    '].map((c) => ({ codepoint: c.codePointAt(0), width: 1 })),
  },
};
for (const program of [undefined, 'vim', 'nano', 'notcodex', '/usr/bin/bash'])
  assert.equal(echoScreen(fullScreen, program), undefined);
assert.equal(echoScreen(fullScreen, '/bin/codex').x, 2);
assert.equal(echoScreen(fullScreen, 'ong-codex').mode, 12);
const composer = new Prediction();
const codexLine = (text, x) => {
  fullScreen.wasmTerm.getLine = () =>
    [...('› ' + text).padEnd(50)].map((c) => ({ width: 1, codepoint: c.codePointAt(0) }));
  fullScreen.wasmTerm.getCursor = () => ({ x, y: 1, visible: true });
  return echoScreen(fullScreen, 'codex');
};
assert.equal(codexLine('Password:', 2), undefined);
composer.input('a', codexLine('Try a prompt', 2), 0);
composer.input('b', codexLine('Try a prompt', 2), 32);
composer.observe(codexLine('a', 3), 50);
composer.input('c', codexLine('a', 3), 64);
composer.observe(codexLine('abc', 5), 120);
composer.input('d', codexLine('abc', 5), 130);
assert.equal(composer.preview.text, 'd');
fullScreen.wasmTerm.getLine = () => [];
assert.equal(echoScreen(fullScreen, 'codex'), undefined);

// A split TUI redraw must never paint at a hidden cursor.
let nextFrame;
globalThis.requestAnimationFrame = (cb) => {
  nextFrame = cb;
  return 1;
};
globalThis.cancelAnimationFrame = () => {
  nextFrame = undefined;
};
const overlay = new EchoOverlay(fullScreen, {}, 'codex');
codexLine('Try a prompt', 2);
overlay.keydown({ key: 'a' });
overlay.input('a');
fullScreen.wasmTerm.getCursor = () => ({ visible: false });
overlay.output();
assert.ok(nextFrame);
codexLine('a', 3);
overlay.output();
assert.equal(nextFrame, undefined);
assert.equal(overlay.prediction.tracking, true);
fullScreen.wasmTerm.getCursor = () => ({ visible: false });
overlay.output();
nextFrame();
assert.equal(overlay.prediction.tracking, false);
overlay.reset();

const bs = '\x7f';
const del = '\x1b[3~';
const erase = warmed();
erase.input('d', row('abc'), 300);
erase.input(bs, row('abc'), 310);
erase.input(bs, row('abc'), 320);
assert.deepEqual(erase.preview, { x: 2, y: 2, text: '' });
assert.equal(erase.eraseRegion.end, 4);
erase.observe(row('abcd'), 370);
assert.equal(erase.eraseRegion.end, 5);
erase.observe(row('ab'), 405);
assert.equal(erase.preview, undefined);
erase.input('é', row('ab'), 415);
assert.equal(erase.preview.text, 'é');
erase.observe(row('ab!'), 460);
assert.equal(erase.tracking, false);

const replace = warmed();
for (const key of [bs, bs, 'x', 'c']) replace.input(key, row('abc'), 300);
assert.deepEqual(replace.preview, { x: 1, y: 2, text: 'xc' });
replace.observe(row('axc'), 360);
assert.equal(replace.preview, undefined);

const forward = new Prediction();
const middle = (text) => ({ ...row('>' + text), x: 1 });
for (const [i, text] of ['abcde', 'bcde', 'cde'].entries()) {
  forward.input(del, middle(text), i * 100);
  forward.observe(middle(text.slice(1)), i * 100 + 60);
}
forward.input(del, middle('de'), 300);
assert.deepEqual(forward.preview, { x: 1, y: 2, text: '' });
assert.deepEqual(forward.eraseRegion, { end: 3, source: 2, remaining: 1 });
forward.observe(middle('e'), 360);
assert.equal(forward.preview, undefined);
for (const [key, screen] of [
  [bs, row('')],
  [bs, row('\uFFFD')],
  [del, middle('')],
  [del, middle('\uFFFD')],
  [bs, row('› ', 12)],
]) {
  const echo = new Prediction();
  echo.input(key, screen, 0);
  assert.equal(echo.tracking, false);
}
console.log('PASS: pending and confirmed erasure, mixed edits, forward delete and complex cells');

const prompt = new Prediction();
prompt.input('a', row('$ '), 0);
prompt.input(bs, row('$ '), 5);
prompt.input(bs, row('$ '), 10);
assert.equal(prompt.tracking, false);
