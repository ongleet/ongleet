import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import ts from 'typescript';
import vm from 'node:vm';

const require = createRequire(import.meta.url);
// Load the real event handler and review models; replace only UI/SDK boundaries.
function load(path, imports = {}) {
  const exports = {};
  const code = ts.transpileModule(readFileSync(path, 'utf8'), {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      jsx: ts.JsxEmit.ReactJSX,
      target: ts.ScriptTarget.ES2022,
    },
  }).outputText;
  vm.runInNewContext(code, {
    exports,
    require: (id) => (id in imports ? imports[id] : require(id)),
    Element: Target,
    crypto,
    TextEncoder,
  });
  return exports;
}
class Target {
  constructor(typing = false, button = false) {
    this.typing = typing;
    this.button = button;
  }
  closest(selector) {
    return selector.includes('contenteditable') ? this.typing : this.button;
  }
}
const keyboard = load('src/keyboard.ts');
const { ReviewStore } = load('src/plugins/diff/src/review-state.ts', {
  '../../../sdk': { SdkError: Error },
});
const { DiffSelection } = load('src/plugins/diff/src/selection-state.ts');
const files = ['a.ts', 'b.txt', 'c.ts'].map((path) => ({ path, key: path, oldPath: '' }));
const reviews = { current: new ReviewStore() };
reviews.current.reconcile(
  'fixture',
  files.map((file) => ({ ...file, patch: 'changed', failed: false })),
);
const selection = new DiffSelection();
selection.set('a.ts');
const controller = {
  comparison: { files },
  comments: { threads: [] },
  filter: '.ts',
  loading: false,
  reviews,
  selection,
  patches: Object.fromEntries(files.map((file) => [file.key, { text: 'changed' }])),
  select: (file) => selection.set(file.key),
  setReview: (...args) => reviews.current.set(...args),
};
const imports = {
  '../../../keyboard': keyboard,
  '../../../i18n': { t: (value) => value },
  '../../../components/Controls': { TabPanel: 'section' },
  './hooks/useDiffController': { useDiffController: () => controller },
  './hooks/useDiffInteractions': { useDiffInteractions: () => {} },
};
for (const name of ['DiffToolbar', 'DiffComparison', 'DiffStatusBar'])
  imports[`./components/${name}`] = { [name]: name };
for (const path of [
  'react-diff-view/style/index.css',
  '../assets/diff.css',
  '../../../components/file-tree.css',
])
  imports[path] = {};
const { DiffContent } = load('src/plugins/diff/src/Content.tsx', imports);
function key(key, overrides = {}) {
  let prevented = false;
  const handler = DiffContent({ tab: { id: 1 }, session: { id: 1 }, visible: true }).props
    .onKeyDown;
  handler({
    key,
    target: new Target(),
    nativeEvent: {},
    preventDefault: () => {
      prevented = true;
    },
    ...overrides,
  });
  return prevented;
}
assert.equal(key('ArrowDown', { altKey: true }), true);
assert.equal(selection.getSnapshot(), 'c.ts', 'filtered navigation skips b.txt');
key('ArrowDown', { altKey: true });
assert.equal(selection.getSnapshot(), 'a.ts', 'navigation wraps');
key('ArrowUp', { altKey: true });
assert.equal(selection.getSnapshot(), 'c.ts');
key('v');
assert.deepEqual({ ...reviews.current.get('c.ts') }, { viewed: true, expanded: false });
key('v');
assert.deepEqual({ ...reviews.current.get('c.ts') }, { viewed: false, expanded: true });
key('Enter');
assert.equal(reviews.current.get('c.ts').expanded, false);
assert.equal(key('Enter', { target: new Target(false, true) }), false, 'buttons retain Enter');
for (const overrides of [
  { target: new Target(true) },
  { ctrlKey: true },
  { shiftKey: true },
  { metaKey: true },
  { nativeEvent: { isComposing: true } },
  { defaultPrevented: true },
]) {
  assert.equal(key('ArrowDown', { altKey: true, ...overrides }), false);
  assert.equal(selection.getSnapshot(), 'c.ts');
}
for (const plain of ['j', 'k', 'ArrowDown', 'ArrowUp']) {
  assert.equal(key(plain), false, 'plain letters and arrows remain available');
}
assert.equal(key('v', { altKey: true }), false);
controller.loading = true;
assert.equal(key('v'), false);
controller.loading = false;
controller.patches['c.ts'] = { error: 'unavailable' };
key('v');
assert.equal(reviews.current.get('c.ts').viewed, false);
controller.filter = 'missing';
assert.equal(key('ArrowDown', { altKey: true }), false);
assert.equal(key('v'), false);
assert.equal(keyboard.adjacent([], -1, 1), undefined);
assert.equal(keyboard.adjacent([10, 20], -1, -1), 20);
console.log('Keyboard navigation, filtered review actions and input guards passed.');
