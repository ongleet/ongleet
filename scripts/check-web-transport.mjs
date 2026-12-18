import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import ts from 'typescript';

const source = ts.transpileModule(await readFile('src/web.ts', 'utf8'), {
  compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
}).outputText;
const { web, connectWeb } = await import(
  'data:text/javascript;base64,' + Buffer.from(source).toString('base64')
);
const sent = [];
let socket;
globalThis.WebSocket = class {
  static OPEN = 1;
  readyState = 1;
  constructor() {
    socket = this;
  }
  send(text) {
    sent.push(JSON.parse(text).Call);
  }
};
globalThis.window = { addEventListener() {} };
globalThis.document = { getElementById: () => ({ append() {} }), createElement: () => ({}) };
globalThis.history = { replaceState() {} };
globalThis.location = { host: '127.0.0.1:8765', hash: '' };
globalThis.sessionStorage = { getItem: () => 'grant' };
await connectWeb(() => {});
const receive = (value) => socket.onmessage({ data: JSON.stringify(value) });
receive({ Accepted: 1 });
const values = [];
const output = { onmessage: (event) => values.push(event) };
const attached = web.invoke('sdk_pty_connect', { attachment: 'tab', output });
assert.equal(sent[0][2].windowed, true);
receive({ Reply: [1, { Ok: { id: 5 } }] });
await attached;
const packet = new DataView(new ArrayBuffer(21));
packet.setUint32(0, 0x00565432);
packet.setBigUint64(4, 1n);
packet.setBigUint64(12, 12n);
packet.setUint8(20, 255);
socket.onmessage({ data: packet.buffer });
assert.deepEqual(values, [{ type: 'data', seq: 12, bytes: [255] }]);
const pending = Array.from({ length: 10 }, (_, seq) =>
  web.invoke('sdk_pty', { request: { operation: 'input', seq } }),
);
assert.equal(sent.length, 9);
const ack = web.invoke('sdk_pty', { request: { operation: 'acknowledge' } });
assert.equal(sent.length, 10);
receive({ Reply: [10, { Ok: null }] });
await ack;
receive({ Reply: [4, { Ok: 2 }] });
assert.equal(await pending[2], 2);
assert.deepEqual(
  sent.filter((row) => row[2].request?.operation === 'input').map((row) => row[2].request.seq),
  [0, 1, 2, 3, 4, 5, 6, 7, 8],
);
socket.onclose();
assert.equal((await Promise.allSettled(pending)).filter((r) => r.status === 'rejected').length, 9);
assert.equal(sent.length, 11);
console.log('Web binary routing, input window, independent acknowledgements and disconnect passed');
