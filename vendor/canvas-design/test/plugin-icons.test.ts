import { existsSync, readFileSync } from 'node:fs';
import { basename } from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

const file = (path: string) => fileURLToPath(new URL(`../${path}`, import.meta.url));
const { consumers } = JSON.parse(readFileSync(file('consumers.json'), 'utf8')) as {
  consumers: { repo: string }[];
};

describe('plugin icons', () => {
  it.each(consumers.map(({ repo }) => basename(repo)))('has both files for %s', (plugin) => {
    expect(readFileSync(file(`plugin-icons/${plugin}.svg`), 'utf8')).toContain(
      'viewBox="0 0 512 512"',
    );
    expect(existsSync(file(`plugin-icons/${plugin}.png`))).toBe(true);
  });
});
