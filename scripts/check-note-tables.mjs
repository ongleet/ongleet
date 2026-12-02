import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import ts from 'typescript';
import { EditorState } from '@codemirror/state';
import { EditorView } from '@codemirror/view';
import { markdown, markdownLanguage } from '@codemirror/lang-markdown';

const source = (await readFile('src/plugins/note/src/markdown-tables.ts', 'utf8')).replace(
  /from '(@codemirror\/[^']+)'/g,
  (_match, name) => `from '${import.meta.resolve(name)}'`,
);
const { markdownTables } = await import(
  `data:text/javascript;base64,${Buffer.from(ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 } }).outputText).toString('base64')}`
);
const doc = '| Name | Value |\n| :--- | ---: |\n| A\\|B | 42 |';
const create = (text) =>
  EditorState.create({
    doc: text,
    extensions: [markdown({ base: markdownLanguage }), markdownTables],
  });
const decorations = (state) =>
  state.facet(EditorView.decorations).flatMap((set) => {
    const values = [];
    set.between(0, state.doc.length, (from, to, decoration) =>
      values.push({ from, to, decoration }),
    );
    return values;
  });
let state = create(doc);
assert.equal(decorations(state).length, 1);
assert.equal(decorations(state)[0].decoration.spec.widget.source, doc);
state = state.update({
  changes: { from: doc.indexOf('42'), to: doc.indexOf('42') + 2, insert: '100' },
}).state;
assert.equal(decorations(state)[0].decoration.spec.widget.source, doc.replace('42', '100'));
assert.equal(state.doc.toString(), doc.replace('42', '100'));
assert.equal(decorations(create('```md\n' + doc + '\n```')).length, 0);
assert.equal(decorations(create('ordinary | text\nwithout separator')).length, 0);
assert.equal(decorations(create(doc + '\n\n' + doc)).length, 2);
console.log('Markdown table previews preserve source, update edits and exclude fenced code.');
