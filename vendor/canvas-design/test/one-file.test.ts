import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, expect, it } from 'vitest';
import { build, parseAst } from 'vite';
import { inlined, ONE_FILE_BUILD, oneFile } from '../src/view/one-file';

const root = mkdtempSync(join(tmpdir(), 'one-file-'));
afterEach(() => rmSync(root, { recursive: true, force: true }));

it('puts a page with a part that loads later into one file', async () => {
  const files = {
    'index.html':
      '<!doctype html><html><head></head><body><script type="module" src="./main.js"></script></body></html>',
    'main.js': "import './main.css'; void import('./later.js').then(({ say }) => say());",
    'main.css': 'body { color: red; }',
    'later.js': "export const say = () => console.log('later', '</script>');",
  };
  for (const [name, text] of Object.entries(files)) writeFileSync(join(root, name), text);
  await build({
    root,
    configFile: false,
    logLevel: 'silent',
    plugins: [oneFile({ name: 'page.html' })],
    build: { outDir: 'out', ...ONE_FILE_BUILD },
  });
  const page = readFileSync(join(root, 'out/page.html'), 'utf8');
  expect(page.match(/<\/script>/g)).toHaveLength(1);
  expect(page).toContain('later');
  expect(page).toContain('<style>');
  expect(page).not.toMatch(/import\s*\(|src=/);
});

it('keeps a script what it was', () => {
  const script = [
    'const comment = /<!--[^]*?-->/u;',
    "const tags = ['<script>', '</script>', '</SCRIPT >'];",
    'for (let i = 0, scripts = []; i<scripts.length; i++);',
  ].join('\n');
  const safe = inlined(script);
  expect(safe).not.toMatch(/<\/?script[\s/>]/i);
  expect(safe).toContain('i<scripts.length');
  expect(() => parseAst(safe)).not.toThrow();
  const tags = new Function(`${safe}\nreturn tags;`) as () => string[];
  expect(tags()).toEqual(['<script>', '</script>', '</SCRIPT >']);
});
