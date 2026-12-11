import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import ts from 'typescript';
const url = (source) =>
  `data:text/javascript;base64,${Buffer.from(ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 } }).outputText).toString('base64')}`;
const types = url(await readFile('src/sdk/types.ts', 'utf8'));
const { encodeKey, encodeKeys, MAX_KEYS } = await import(
  url(
    (await readFile('src/plugins/terminal/src/keys.ts', 'utf8')).replace(
      "'../../../sdk'",
      JSON.stringify(types),
    ),
  )
);
const normal = { applicationCursor: false };
const application = { applicationCursor: true };
const cases = [
  ['enter', '\r'],
  ['Return', '\r'],
  ['tab', '\t'],
  ['shift+tab', '\x1b[Z'],
  ['backtab', '\x1b[Z'],
  ['escape', '\x1b'],
  ['esc', '\x1b'],
  ['backspace', '\x7f'],
  ['ctrl+backspace', '\x08'],
  ['space', ' '],
  ['ctrl+space', '\x00'],
  ['ctrl+c', '\x03'],
  ['Ctrl+Shift+C', '\x03'],
  ['ctrl+[', '\x1b'],
  ['ctrl+\\', '\x1c'],
  ['ctrl+?', '\x7f'],
  ['alt+b', '\x1bb'],
  ['alt+enter', '\x1b\r'],
  ['shift+a', 'A'],
  ['y', 'y'],
  ['+', '+'],
  ['é', 'é'],
  ['up', '\x1b[A'],
  ['left', '\x1b[D'],
  ['home', '\x1b[H'],
  ['end', '\x1b[F'],
  ['ctrl+right', '\x1b[1;5C'],
  ['shift+alt+up', '\x1b[1;4A'],
  ['delete', '\x1b[3~'],
  ['pgdn', '\x1b[6~'],
  ['shift+pageup', '\x1b[5;2~'],
  ['f1', '\x1bOP'],
  ['ctrl+f4', '\x1b[1;5S'],
  ['f5', '\x1b[15~'],
  ['f12', '\x1b[24~'],
];
for (const [name, expected] of cases) assert.equal(encodeKey(name, normal), expected, name);
// DEC cursor key mode switches unmodified cursor keys to SS3 only.
assert.equal(encodeKey('up', application), '\x1bOA');
assert.equal(encodeKey('home', application), '\x1bOH');
assert.equal(encodeKey('ctrl+up', application), '\x1b[1;5A');
assert.equal(encodeKey('pageup', application), '\x1b[5~');

for (const name of [
  '',
  'x'.repeat(33),
  'hyper+a',
  'ctrl+ctrl+a',
  'ctrl+1',
  'shift+enter',
  'ctrl+escape',
  'f13',
  'unknown',
  '\x03',
  '\n',
]) {
  assert.throws(
    () => encodeKey(name, normal),
    (error) => error.code === 'invalid_arguments',
    JSON.stringify(name),
  );
}
// Validation precedes any write: one bad key rejects the whole batch.
assert.throws(() => encodeKeys(['enter', 'nope'], normal), /nope/);
assert.throws(() => encodeKeys([], normal));
assert.throws(() => encodeKeys(Array(MAX_KEYS + 1).fill('a'), normal));
assert.throws(() => encodeKeys('enter', normal));
assert.deepEqual(encodeKeys(['down', 'down', 'enter'], application), ['\x1bOB', '\x1bOB', '\r']);
console.log('Terminal key encoding checks passed.');
