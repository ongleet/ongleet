import { build } from 'vite';
import { copyFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
const root = fileURLToPath(new URL('.', import.meta.url));
await build({
  root,
  configFile: false,
  publicDir: false,
  build: {
    lib: { entry: `${root}src.js`, formats: ['es'], fileName: () => 'module.js' },
    minify: false,
  },
});
for (const name of ['manifest.json', 'icon.svg', 'style.css']) {
  await copyFile(`${root}${name}`, `${root}dist/${name}`);
}
