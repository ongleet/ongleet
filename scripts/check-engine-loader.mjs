import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createEngineLoader } from '../src/engine-loader.ts';

const wasm = await readFile(
  new URL('../node_modules/ghostty-web/ghostty-vt.wasm', import.meta.url),
);
let requests = 0;
globalThis.fetch = async () => {
  if (++requests === 1) throw new TypeError('Load failed');
  return new Response(wasm);
};
const load = createEngineLoader('/ghostty-vt.wasm');
const failed = await Promise.allSettled([load(), load()]);
for (const result of failed) assert.match(result.reason.message, /Load failed/);
assert.equal(requests, 1);

const [first, second] = await Promise.all([load(), load()]);
const third = await load();
assert.equal(requests, 2, 'Retry once and reuse the compiled module');
assert.ok(first.memory instanceof WebAssembly.Memory);
assert.equal(new Set([first.memory, second.memory, third.memory]).size, 3);
console.log('PASS: concurrent loads retry together and each terminal owns separate WASM memory');
