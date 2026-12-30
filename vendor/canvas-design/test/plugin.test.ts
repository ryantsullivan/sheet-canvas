import { execFileSync, spawnSync } from 'node:child_process';
import { chmodSync, copyFileSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, beforeEach, expect, test } from 'vitest';

let dir = '';
let start = '';
beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), 'plugin start '));
  start = join(dir, 'fleet-canvas-engine');
  copyFileSync(join(import.meta.dirname, '../plugin/engine.sh'), start);
  chmodSync(start, 0o755);
});
afterEach(() => rmSync(dir, { recursive: true, force: true }));

/** Make a program in the test's folder. */
function program(name: string, script: string) {
  writeFileSync(join(dir, name), `#!/bin/sh\n${script}\n`, { mode: 0o755 });
}

test('starts the engine beside it with the same arguments', () => {
  program('fleet-canvas-engine-linux', '[ "$1" = --version ] && exit; echo "$# $2"; exit 3');
  const run = spawnSync(start, ['hook', 'a b'], { encoding: 'utf8' });
  expect([run.stdout, run.status]).toEqual(['2 a b\n', 3]);
});

test('says once that an engine cannot run, and no hook fails for it', () => {
  writeFileSync(join(dir, 'fleet-canvas-engine-linux'), 'not a program', { mode: 0o755 });
  const hook = (event: string) => spawnSync(start, ['hook', event], { encoding: 'utf8' });
  expect(hook('session-start').stdout).toContain('is there but cannot run on this machine');
  const { status, stdout, stderr } = hook('post-tool-use');
  expect([status, stdout, stderr]).toEqual([0, '', '']);
});

test('says once why it cannot start', () => {
  const hook = (event: string) => execFileSync(start, ['hook', event], { encoding: 'utf8' });
  const said = JSON.parse(hook('session-start')) as { systemMessage: string };
  expect(said.systemMessage).toMatch(/^fleet-canvas cannot start: the engine binary is missing\./);
  expect(hook('post-tool-use')).toBe('');
  const run = spawnSync(start, { encoding: 'utf8' });
  expect(run.status).toBe(1);
  expect(run.stderr).toContain('the engine binary is missing');
});

test('says which machines have an engine', () => {
  program('uname', 'echo Darwin');
  const env = { ...process.env, PATH: `${dir}:${process.env.PATH}` };
  const said = execFileSync(start, ['hook', 'session-start'], { encoding: 'utf8', env });
  expect(said).toContain('64-bit x86 with Linux or Windows');
});
