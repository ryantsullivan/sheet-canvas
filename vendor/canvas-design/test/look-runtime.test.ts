import { readFile } from 'node:fs/promises';
import { expect, test } from 'vitest';
import { RUNTIMES, runtime } from '../scripts/look-runtime.mjs';

test.each(Object.keys(RUNTIMES))('%s is built from its sources', async (name) => {
  const file = new URL(`../engine/crates/${name}`, import.meta.url);
  const committed = await readFile(file, 'utf8');
  const same = (await runtime(name)) === committed;
  expect(same, 'Run pnpm look:runtime and commit the result.').toBe(true);
});
