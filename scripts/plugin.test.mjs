// What the shared scripts make of this repository. Their own tests are in canvas-design.
import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, test } from 'node:test';
import { assemble } from '../vendor/canvas-design/plugin/tree.mjs';
import { canvas } from './plugin.mjs';

const work = mkdtempSync(join(tmpdir(), 'sheet-canvas-'));
after(() => rmSync(work, { recursive: true, force: true }));

test('the plugin is whole, and its README links lead somewhere', () => {
  const out = join(work, 'plugin');
  assert.deepEqual(assemble(canvas, out, { build: '7' }), []);
  const read = (/** @type {string} */ file) => readFileSync(join(out, file), 'utf8');
  assert.match(JSON.parse(read('.claude-plugin/plugin.json')).version, /^\d+\.\d+\.7$/);
  // What only developers need stays behind.
  assert.doesNotMatch(read('README.md'), /source-only|\]\(docs\/|## Develop/);
  assert.match(read('README.md'), /\n## License\n/);
});
