import assert from 'node:assert/strict';
import { mkdtemp, mkdir, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import ts from 'typescript';

// Exercise the real catalog publisher with native/module/DOM boundaries replaced.
// React mounting and the actual shared context are covered by WebKitGTK acceptance.
const directory = await mkdtemp(join(tmpdir(), 'ongleet-catalog-'));
const bundled = { id: 'terminal', Content: () => null };
const links = new Set();
const observers = new Set();
let updates = 0;
let records = [];
const host = { React: { host: true }, sdk: { sharedContext: true } };
globalThis.externalCatalogCheck = {
  bundled,
  React: host.React,
  publicSdk: host.sdk,
  invoke: async () => records,
  convertFileSrc: (revision) => pathToFileURL(join(directory, revision)).href,
  useSyncExternalStore: (subscribe) => observers.add(subscribe(() => updates++)),
  document: {
    createElement: () => ({
      remove() {
        links.delete(this);
      },
    }),
    head: { append: (node) => links.add(node) },
  },
};
try {
  const source = await readFile('src/plugins/index.tsx', 'utf8');
  const service = source.slice(
    source.indexOf('type InstalledPackage ='),
    source.indexOf('export async function flushPlugins'),
  );
  const compiled = ts.transpileModule(
    `
    const { React, publicSdk, invoke, convertFileSrc, useSyncExternalStore, document } = globalThis.externalCatalogCheck;
    const window = {};
    class Component {}
    export const plugins = [globalThis.externalCatalogCheck.bundled];
    ${service}
  `,
    {
      compilerOptions: {
        module: ts.ModuleKind.ESNext,
        target: ts.ScriptTarget.ES2022,
        jsx: ts.JsxEmit.React,
      },
    },
  ).outputText;
  const catalog = await import(
    `data:text/javascript;base64,${Buffer.from(compiled).toString('base64')}`
  );
  catalog.usePluginCatalog();
  async function revision(
    id,
    version,
    module = `export default (host) => {
    if (host.React !== globalThis.externalCatalogCheck.React || host.sdk !== globalThis.externalCatalogCheck.publicSdk) throw new Error('duplicated host');
    return { Content() {}, ConfigurationEditor() {}, toDraft: JSON.stringify, fromDraft: JSON.parse };
  }`,
  ) {
    await mkdir(join(directory, version));
    await writeFile(join(directory, version, 'module.js'), module);
    // Ensure Node treats the fixture module as ESM, independent of /tmp defaults.
    await writeFile(join(directory, version, 'package.json'), '{"type":"module"}');
    return {
      revision: version,
      manifest: {
        id,
        label: id,
        configVersion: 1,
        entrypoint: 'module.js',
        icon: 'icon.svg',
        stylesheet: 'style.css',
      },
    };
  }
  const first = await revision('first', 'r1');
  records = [first];
  await catalog.refreshInstalledPlugins();
  const preserved = catalog.plugins[1];
  assert.equal(links.size, 1);
  assert.equal(updates, 1);
  assert.equal(catalog.plugins[0], bundled);
  assert.equal(typeof preserved.Content, 'function');
  records = [first, await revision('second', 'r2')];
  await catalog.refreshInstalledPlugins();
  assert.equal(catalog.plugins[1], preserved, 'unrelated tabs retain their component identity');
  const oldStyle = [...links].find((style) => style.href.includes('/r2/'));
  records = [first, await revision('second', 'r3')];
  await catalog.refreshInstalledPlugins();
  assert.equal(catalog.plugins[1], preserved);
  assert.equal(links.size, 2);
  assert(!links.has(oldStyle), 'replacement removes only the old revision CSS');
  records = [first, await revision('broken', 'r4', 'invalid JavaScript !!!')];
  await catalog.refreshInstalledPlugins();
  assert.throws(() => catalog.plugins[2].Content(), /SyntaxError/);
  assert.equal(catalog.plugins[1], preserved, 'failed imports do not replace unrelated tabs');
  records = [
    first,
    await revision('broken', 'r5', 'export default () => { throw new Error("factory failure") }'),
  ];
  await catalog.refreshInstalledPlugins();
  assert.throws(() => catalog.plugins[2].Content(), /factory failure/);
  records = [];
  await catalog.refreshInstalledPlugins();
  assert.equal(links.size, 0);
  assert.deepEqual(catalog.plugins, [bundled]);
  assert.equal(updates, 6);
  console.log(
    'External catalog publication, host injection, import errors, revision cleanup and stable sibling identities passed.',
  );
} finally {
  for (const unsubscribe of observers) unsubscribe();
  delete globalThis.externalCatalogCheck;
  await rm(directory, { recursive: true, force: true });
}
