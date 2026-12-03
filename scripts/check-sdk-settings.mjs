import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import ts from 'typescript';

const moduleUrl = (source) =>
  `data:text/javascript;base64,${Buffer.from(source).toString('base64')}`;
const transpile = (source) =>
  ts.transpileModule(source, {
    compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
  }).outputText;
const listeners = new Set();
const calls = [];
globalThis.sdkSettingsCheck = { listeners, calls };
const boundary = moduleUrl(`
  export async function listen(event, callback) {
    if (event !== 'session-changed') throw new Error('Unexpected event');
    globalThis.sdkSettingsCheck.listeners.add(callback);
    return () => globalThis.sdkSettingsCheck.listeners.delete(callback);
  }
  export async function invoke(command, args) {
    globalThis.sdkSettingsCheck.calls.push({ command, args });
    return null;
  }
  export class Channel {}
  export const themeAccess = {};
  export const sendPtyText = () => {};
  export const readText = () => {};
  export const writeText = () => {};
  export const open = () => {};
`);
const types = moduleUrl(transpile(await readFile('src/sdk/types.ts', 'utf8')));
let source = transpile(await readFile('src/sdk/transport.ts', 'utf8'));
source = source.replace(
  /from (['"])([^'"]+)\1/g,
  (_, quote, path) => `from ${JSON.stringify(path === './types' ? types : boundary)}`,
);
const { createSdk } = await import(moduleUrl(source));
const sdk = createSdk(42, () => {});
const pending = [];
let runtimeUpdates = 0;
const stopSettings = await sdk.storage.subscribe(
  () => {
    pending.push(sdk.storage.read('settings'), sdk.storage.read('globalSettings'));
  },
  { settingsOnly: true },
);
await sdk.storage.subscribe(() => runtimeUpdates++);
const emit = (payload) => listeners.forEach((listener) => listener({ payload }));
for (let i = 0; i < 142; i++) emit({ settingsChanged: false });
await Promise.all(pending);
assert.equal(runtimeUpdates, 142, 'Agent observers must retain runtime events');
assert.equal(
  calls.filter((call) => call.command === 'sdk_request').length,
  0,
  'Focus/notification bursts must not cause settings reads',
);
emit({ settingsChanged: true });
emit(null); // Legacy/native/CLI events must still invalidate settings.
await Promise.all(pending);
assert.deepEqual(
  calls.filter((call) => call.command === 'sdk_request').map((call) => call.args.request.scope),
  ['settings', 'globalSettings', 'settings', 'globalSettings'],
);
stopSettings();
emit({ settingsChanged: true });
assert.equal(pending.length, 4, 'Unsubscribed settings readers must remain inactive');
await sdk.dispose();
assert.equal(listeners.size, 0, 'Disposal must release event listeners');
delete globalThis.sdkSettingsCheck;
console.log(
  'PASS: notification bursts skip settings reads; runtime, settings, legacy events and cleanup preserved',
);
