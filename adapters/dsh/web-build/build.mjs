import { build } from 'esbuild';
import { copyFile, mkdir, readdir } from 'node:fs/promises';
import { resolve, join } from 'node:path';

const outdir = resolve(process.argv[2]);
const genui = join(import.meta.dirname, 'node_modules/@changfenhuang/dsh-genui/lib/assets');
await mkdir(join(outdir, 'genui'), { recursive: true });
await copyFile(join(import.meta.dirname, 'index.html'), join(outdir, 'index.html'));
for (const file of await readdir(genui)) {
  if (file.endsWith('.js')) await copyFile(join(genui, file), join(outdir, 'genui', file));
}
await build({
  absWorkingDir: import.meta.dirname,
  entryPoints: { panel: 'panel.jsx' },
  bundle: true,
  minify: true,
  jsx: 'automatic',
  platform: 'browser',
  target: 'chrome109',
  format: 'esm',
  splitting: true,
  outdir,
  loader: { '.woff': 'file', '.woff2': 'file', '.ttf': 'file' },
  assetNames: 'fonts/[name]-[hash]',
  chunkNames: 'chunks/[name]-[hash]',
});
