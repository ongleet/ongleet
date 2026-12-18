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

const writes = [];
const failures = [];
const ordered = new TerminalInputQueue(
  (bytes, seq) => new Promise((resolve, reject) => writes.push({ bytes, seq, resolve, reject })),
  (error) => failures.push(error),
  true,
);
for (const char of 'abcdefghij\r') ordered.push(encoder.encode(char));
assert.deepEqual(
  writes.map((w) => w.seq),
  [1, 2, 3, 4, 5, 6, 7, 8],
);
writes[6].resolve();
await Promise.resolve();
assert.equal(writes.length, 9);
assert.equal(Buffer.from(writes[8].bytes).toString(), 'ij');
writes[1].resolve();
await Promise.resolve();
assert.equal(writes.length, 9);
writes[8].resolve();
await Promise.resolve();
assert.deepEqual(writes[9].bytes, [13]);
writes[9].resolve();
await Promise.resolve();
ordered.push(new Uint8Array(65536).fill(65));
assert.equal(writes.length, 18);
ordered.push(encoder.encode('x'));
assert.equal(failures.length, 1);
writes[10].reject(new Error('offline'));
await Promise.resolve();
ordered.push(encoder.encode('\r'));
assert.equal(failures.length, 2);
assert.equal(writes.length, 18);
console.log('PASS: eight writes, cumulative completion, bounded bytes and cancellation');
