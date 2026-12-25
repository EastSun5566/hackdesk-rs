// Builds the page that shows a note's slides into one file, assets/slides.html, which the app
// has built in. Run `npm ci && npm run build` here after a change; the built file is checked in, so
// building the app needs no Node.
import { build } from 'esbuild';
import { createHash } from 'node:crypto';
import { readFile, writeFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import path from 'node:path';

const here = import.meta.dirname;
const { resolve } = createRequire(import.meta.url);
// Every web view reads woff2, so the other copies of each font stay out.
const loader = { '.woff2': 'dataurl', '.woff': 'empty', '.ttf': 'empty' };

/**
 * `import css from 'some.css?inline'`: the stylesheet as text, with its fonts in it. A font that
 * several themes share is a module of its own, so the page has it once.
 */
const fonts = new Map();
const inlineStyles = {
  name: 'inline-styles',
  setup({ onResolve, onLoad }) {
    onResolve({ filter: /\.css\?inline$/ }, ({ path: name }) => ({ path: resolve(name.replace('?inline', '')), namespace: 'style' }));
    onLoad({ filter: /.*/, namespace: 'style' }, async ({ path: file }) => {
      const { outputFiles } = await build({ entryPoints: [file], bundle: true, minify: true, write: false, loader, external: ['https:*'] });
      const used = new Set();
      const css = outputFiles[0].text.replace(/data:font[^)"']{10000,}/g, (font) => {
        const id = createHash('sha256').update(font).digest('hex').slice(0, 12);
        fonts.set(id, font);
        used.add(id);
        return `font_${id}`;
      });
      const imports = [...used].map(id => `import font_${id} from 'font:${id}';`);
      const parts = css.split(/(font_[0-9a-f]{12})/).map((part, index) => (index % 2 ? part : JSON.stringify(part)));
      return { contents: `${imports.join('\n')}\nexport default ${parts.join(' + ')};`, loader: 'js' };
    });
    onResolve({ filter: /^font:/ }, ({ path: name }) => ({ path: name.slice('font:'.length), namespace: 'font' }));
    onLoad({ filter: /.*/, namespace: 'font' }, ({ path: id }) => ({ contents: fonts.get(id), loader: 'text' }));
  },
};

const { outputFiles } = await build({
  entryPoints: [path.join(here, 'src/main.ts')],
  bundle: true,
  minify: true,
  write: false,
  format: 'iife',
  target: 'safari15',
  // The page is one file, so what is imported later is in it, too.
  supported: { 'dynamic-import': true },
  plugins: [inlineStyles],
});
const script = outputFiles[0].text.replaceAll('</script', '<\\/script');
const page = await readFile(path.join(here, 'src/page.html'), 'utf8');
await writeFile(path.join(here, '../../assets/slides.html'), page.replace('/* script */', () => script));
