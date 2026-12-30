// The README keeps up with the repo: its pictures are there, every picture is used, its links lead
// somewhere, and it names every command of the plugin.
import assert from 'node:assert/strict';
import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const repo = join(dirname(fileURLToPath(import.meta.url)), '..');
const readme = readFileSync(join(repo, 'README.md'), 'utf8');

test('every picture and link of the README leads to a file', () => {
  const found = [...readme.matchAll(/(?:\]\(|src(?:set)?=")([^)"#\s]+)/g)].map((m) => m[1] ?? '');
  const files = found.filter((to) => !/^https?:/.test(to));
  assert.ok(files.length > 0);
  assert.deepEqual(
    files.filter((to) => !existsSync(join(repo, to))),
    [],
  );
});

test('every screenshot is in the README', () => {
  const taken = readdirSync(join(repo, 'assets/readme'));
  assert.ok(taken.length > 0);
  assert.deepEqual(
    taken.filter((file) => !readme.includes(`assets/readme/${file}`)),
    [],
  );
});

test('the README names every command, and no other', () => {
  // The core skill has the plugin's own name, and Claude loads it without being asked.
  const skills = readdirSync(join(repo, 'skills')).filter((name) => name !== 'sheet-canvas');
  const named = [...readme.matchAll(/\/sheet-canvas:([a-z-]+)/g)].map((m) => m[1] ?? '');
  assert.deepEqual([...new Set(named)].sort(), skills.sort());
});
