// @ts-check
/**
 * The tests of what differs on Windows, built on Linux, where minutes in CI cost half, and only run there:
 *
 *   node scripts/plugin.mjs windows-tests build <folder>    on Linux, with gcc-mingw-w64-x86-64
 *   node scripts/plugin.mjs windows-tests run <folder>      on Windows
 */
import { execFileSync, spawnSync } from 'node:child_process';
import { cpSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { basename, dirname, join, relative, resolve } from 'node:path';

/** A test program, and the folder of its crate, from which cargo starts it. @typedef {{ file: string, crate: string }} Test */

/**
 * @param {string} repo
 * @param {string[]} crates
 * @param {string} folder
 */
export function build(repo, crates, folder) {
  const args = ['test', '--locked', '--no-run', '--message-format', 'json'];
  const of = ['--target', 'x86_64-pc-windows-gnu', ...crates.flatMap((crate) => ['-p', crate])];
  const said = execFileSync('cargo', [...args, ...of], {
    cwd: repo,
    encoding: 'utf8',
    maxBuffer: 1 << 30,
    // Without what a debugger needs they are a tenth of the size.
    env: { ...process.env, CARGO_PROFILE_DEV_DEBUG: '0', CARGO_PROFILE_DEV_STRIP: 'symbols' },
    stdio: ['ignore', 'pipe', 'inherit'],
  });
  const made = said.split('\n').flatMap((line) => (line.startsWith('{') ? JSON.parse(line) : []));
  mkdirSync(folder, { recursive: true });
  /** @type {Test[]} */
  const tests = [];
  for (const { executable, profile, manifest_path: manifest } of made) {
    if (!executable || !profile.test) continue;
    const file = basename(executable);
    cpSync(executable, join(folder, file));
    tests.push({ file, crate: relative(repo, dirname(manifest)) });
  }
  if (tests.length === 0) throw new Error('No tests were built.');
  writeFileSync(join(folder, 'tests.json'), JSON.stringify(tests));
  console.log(`${tests.length} test programs are in ${folder}`);
}

/**
 * @param {string} repo
 * @param {string} folder
 * @returns {boolean} whether all passed
 */
export function run(repo, folder) {
  /** @type {Test[]} */
  const tests = JSON.parse(readFileSync(join(folder, 'tests.json'), 'utf8'));
  const failed = tests.filter(({ file, crate }) => {
    const done = spawnSync(resolve(folder, file), [], { cwd: join(repo, crate), stdio: 'inherit' });
    if (done.status === 0) return false;
    console.error(`${crate}: ${file} failed (${done.error ?? done.status ?? done.signal}).`);
    return true;
  });
  return failed.length === 0;
}
