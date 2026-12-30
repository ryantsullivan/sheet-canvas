// What docs/UX-STANDARD.md says of a plain look (C10, L8, L10, L12 and X11), as far as the sources can show it.
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

const root = join(import.meta.dirname, '..');
const read = (folder: string, ending: string) =>
  readdirSync(join(root, folder), { recursive: true, encoding: 'utf8' })
    .filter((name) => name.endsWith(ending))
    .map((name) => ({ name, text: readFileSync(join(root, folder, name), 'utf8') }));
/** The files in which `pattern` is found, with the line. */
const found = (files: { name: string; text: string }[], pattern: RegExp) =>
  files.flatMap(({ name, text }) =>
    text
      .split('\n')
      .filter((line) => pattern.test(line))
      .map((line) => `${name}: ${line.trim()}`),
  );

describe('the plain look', () => {
  const css = read('src', '.css');
  const pages = [...read('src', '.tsx'), ...read('home', '.tsx')];

  it('has nothing that goes on moving', () => {
    expect(found(css, /\binfinite\b/)).toEqual([]);
  });

  it('has no words in capitals only', () => {
    expect(found(css, /text-transform:\s*uppercase|letter-spacing:/)).toEqual([]);
  });

  it('has no colored stripe along a card', () => {
    // The caret of someone else in the text is a line, and no stripe.
    const stripes = found(css, /border-(left|right|top|inline-start)(-width)?:\s*[2-9]px/);
    expect(stripes.filter((line) => !/--color-border|--caret-color/.test(line))).toEqual([]);
  });

  it('has no dots between words', () => {
    expect(found([...pages, ...css], /^(?!\s*(\/\/|\*|\/\*)).*·/)).toEqual([]);
  });

  it('has the sparkle only where the AI is asked', () => {
    const where = new Set(
      pages.filter(({ text }) => /<Sparkles|\(Sparkles\)/.test(text)).map((p) => p.name),
    );
    expect([...where].map((name) => name.split(/[\\/]/).at(-1)).sort()).toEqual([
      'AskClaude.tsx',
      'CanvasBar.tsx',
      'FileCard.tsx',
      'FilesHome.tsx',
      'comments.tsx',
    ]);
  });
});
