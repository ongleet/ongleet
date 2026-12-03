import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import vm from 'node:vm';
import ts from 'typescript';

const timers = new Map();
const messages = [];
let nextTimer = 0;
const exports = {};
vm.runInNewContext(
  ts.transpileModule(await readFile('src/render-diagnostics.ts', 'utf8'), {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  }).outputText,
  {
    exports,
    require: () => ({}),
    performance: { now: () => 10 },
    console: { info: (_, message) => messages.push(JSON.parse(message)) },
    setTimeout: (callback) => {
      timers.set(++nextTimer, callback);
      return nextTimer;
    },
    clearTimeout: (id) => timers.delete(id),
  },
);
const { renderDiagnostic, setRenderDiagnosticsEnabled } = exports;
const flush = () => {
  const pending = [...timers.values()];
  timers.clear();
  pending.forEach((callback) => callback());
};
renderDiagnostic('disabled');
assert.equal(timers.size, 0);
setRenderDiagnosticsEnabled(true);
setRenderDiagnosticsEnabled(true);
renderDiagnostic('before-disable');
assert.equal(timers.size, 1, 'Enabling twice must not duplicate scheduling');
setRenderDiagnosticsEnabled(false);
assert.equal(timers.size, 0, 'Disabling must cancel the pending console batch');
flush();
assert.equal(messages.length, 0);
setRenderDiagnosticsEnabled(true);
renderDiagnostic('after-enable');
flush();
assert.deepEqual(
  messages[0].map((event) => event.event),
  ['enabled', 'after-enable'],
);
for (let i = 0; i < 200; i++) renderDiagnostic('bounded');
flush();
assert.equal(messages[1].length, 128);
setRenderDiagnosticsEnabled(false);
renderDiagnostic('disabled-again');
assert.equal(timers.size, 0);
console.log(
  'PASS: runtime render diagnostics toggle, pending cancellation, bounded batches and reactivation',
);
