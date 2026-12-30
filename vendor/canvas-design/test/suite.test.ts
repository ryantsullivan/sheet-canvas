import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { suite } from '../plugin/suite.mjs';

let root = '';
const put = (file: string, content: string | Buffer) => {
  const path = join(root, file);
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, content);
};
const canvas = (name: string, title: string) => {
  const png = Buffer.alloc(24);
  png.writeUInt32BE(1600, 16);
  png.writeUInt32BE(1000, 20);
  put(`${name}/assets/readme/canvas.png`, png);
  put(`${name}/site/site.json`, JSON.stringify({ title, hero: 'canvas', pictures: {} }));
  put(
    `${name}/README.md`,
    `# ${name}\n\nWrites with AI. More.\n\n![The page](assets/readme/canvas.png)\n`,
  );
};

describe('the site of the suite', () => {
  beforeEach(() => {
    root = mkdtempSync(join(tmpdir(), 'suite-'));
    put('suite/.claude-plugin/marketplace.json', '{"plugins":[{"name":"doc-canvas"}]}');
    put(
      'suite/site/site.json',
      JSON.stringify({
        title: 'Canvases',
        text: 'Make {things}.',
        search: 'All',
        together: [],
        soon: [
          { name: 'flow-canvas', title: 'Flows', text: 'Later.' },
          { name: 'deck-canvas', title: 'Decks to come', text: 'Later.' },
        ],
      }),
    );
    put(
      'suite/README.md',
      '# canvas-suite\n\n## Install\n\nRun it.\n\n### Update\n\nAgain.\n\n## Good to know\n\nOne.\n\n## When something is wrong\n\nSee [Update](#update).\n',
    );
    canvas('doc-canvas', 'Documents');
    canvas('deck-canvas', 'Slides');
  });
  afterEach(() => rmSync(root, { recursive: true, force: true }));

  it('shows the canvases that have a site, and says which are not released', () => {
    const { files, copies } = suite(join(root, 'suite'), root);
    const page = files['index.html'] ?? '';
    expect(page).toContain('Make documents and slides.');
    expect(page.match(/class="canvas"/g)).toHaveLength(2);
    expect(page.split('id="deck"')[0]).not.toContain('Not released yet');
    expect(page.split('id="deck"')[1]).toContain('Not released yet');
    expect(page).not.toContain('sheet-canvas');
    expect(Object.keys(copies)).toContain('pictures/doc-canvas.png');
  });

  it('says what is coming, until it has a site', () => {
    const { files, copies } = suite(join(root, 'suite'), root);
    expect(files['index.html']).toContain('<h3>Flows</h3><p>Later.</p>');
    expect(files['index.html']).not.toContain('Decks to come');
    expect(Object.keys(copies)).toContain('icons/flow-canvas.svg');
  });

  it('takes the steps from the README, and keeps the words of a link within it', () => {
    const page = suite(join(root, 'suite'), root).files['index.html'] ?? '';
    expect(page).toContain('<details><summary>Update</summary><p>Again.</p></details>');
    expect(page).toContain('See &quot;Update&quot;.');
  });
});
