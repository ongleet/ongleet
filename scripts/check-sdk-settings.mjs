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
    return globalThis.sdkSettingsCheck.respond?.(command, args) ?? null;
  }
  export const stream = () => ({});
  export const themeAccess = {};
  export const sendPtyText = () => {};
  export const browser = false;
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
// Two components sharing an attachment must use one combined native read.
let release;
globalThis.sdkSettingsCheck.respond = (command, args) => {
  if (args?.request?.operation === 'readSettings')
    return new Promise((resolve) => {
      release = resolve;
    });
};
const before = calls.length;
const first = sdk.storage.readSettings();
const second = sdk.storage.readSettings();
await new Promise(setImmediate);
assert.equal(calls.length - before, 1);
const record = {
  settings: { revision: 1, version: 1, value: { enabled: true } },
  globalSettings: null,
};
release(record);
assert.deepEqual(await first, record);
assert.deepEqual(await second, record);
const fresh = sdk.storage.readSettings();
await new Promise(setImmediate);
assert.equal(calls.length - before, 2, 'Finished reads must not become a stale cache');
release({ ...record, settings: null });
assert.equal((await fresh).settings, null);
globalThis.sdkSettingsCheck.respond = (command, args) => {
  if (args?.request?.operation === 'readSettings') throw new Error('Read failed');
};
await assert.rejects(sdk.storage.readSettings(), /Read failed/);
globalThis.sdkSettingsCheck.respond = () => record;
assert.deepEqual(await sdk.storage.readSettings(), record, 'Failed reads must permit retries');

const focusCalls = () =>
  calls.filter((call) => call.args?.request?.operation === 'setTabNotificationFocus');
await Promise.all(Array.from({ length: 89 }, () => sdk.tab.setNotificationFocus(false)));
assert.equal(focusCalls().length, 1, 'Duplicate focus states must share one request');
await sdk.tab.setNotificationFocus(true);
await sdk.tab.setNotificationFocus(false);
assert.deepEqual(
  focusCalls().map((call) => call.args.request.focused),
  [false, true, false],
);
globalThis.sdkSettingsCheck.respond = (command, args) => {
  if (args?.request?.operation === 'setTabNotificationFocus') throw new Error('Focus failed');
};
await assert.rejects(sdk.tab.setNotificationFocus(true), /Focus failed/);
globalThis.sdkSettingsCheck.respond = () => null;
await sdk.tab.setNotificationFocus(true);
assert.equal(focusCalls().length, 5, 'Failed focus updates must permit retries');
await sdk.dispose();
assert.equal(listeners.size, 0, 'Disposal must release event listeners');
delete globalThis.sdkSettingsCheck;
console.log('PASS: event routing, shared combined reads, focus deduplication, retries and cleanup');
