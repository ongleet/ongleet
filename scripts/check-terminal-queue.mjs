import assert from 'node:assert/strict';
import { TerminalInputQueue } from '../src/plugins/terminal/src/input-queue.ts';

const encoder = new TextEncoder();
const errors = [];
const sent = [];
const pending = [];
const queue = new TerminalInputQueue(
  (bytes) => {
    sent.push(bytes);
    return new Promise((resolve, reject) => pending.push({ resolve, reject }));
  },
  (error) => errors.push(error),
);
const release = async () => {
  pending.shift().resolve();
  await Promise.resolve();
};
const push = (text) => queue.push(encoder.encode(text));
const decoded = () => sent.map((bytes) => new TextDecoder().decode(new Uint8Array(bytes)));
for (const char of 'héllo 世界!') push(char);
push('\r');
assert.deepEqual(decoded(), ['h']);
await release();
assert.deepEqual(decoded(), ['h', 'éllo 世界!']);
await release();
assert.equal(decoded().at(-1), '\r');
await release();
queue.push(new Uint8Array(65536));
push('overflow');
assert.equal(errors.length, 1);
for (let i = 0; i < 8; i++) {
  assert.equal(sent.at(-1).length, 8192);
  await release();
}
push('fail');
push('\r');
pending.shift().reject(new Error('offline'));
await Promise.resolve();
assert.equal(errors.length, 2);
assert.equal(pending.length, 0);
push('last');
push('stale');
queue.dispose();
await release();
assert.equal(decoded().at(-1), 'last');
console.log('PASS: batched Unicode, separate Enter, bounded paste, failure and disposal');
