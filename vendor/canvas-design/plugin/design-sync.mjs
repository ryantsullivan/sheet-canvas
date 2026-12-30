// @ts-check
/**
 * Vendors this repository into `vendor/canvas-design` of a canvas, at a tag or commit, so that its builds and
 * CI never need a second repository. A canvas has `scripts/design-sync.mjs`, which only calls this:
 *
 *   import { sync } from '../vendor/canvas-design/plugin/design-sync.mjs';
 *   sync(new URL('..', import.meta.url));
 *
 * The copy is the tracked files without CI and agent files, plus VENDORED.json with the exact commit. Never
 * edit it by hand: change this repository and sync again.
 */
import { execFileSync } from 'node:child_process';
import { cpSync, mkdirSync, mkdtempSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const REPOSITORY = 'https://github.com/ryantsullivan/canvas-design-system';

/** Its lockfile and workspace file would fight those of the canvas, whose own cover it. */
const LEFT = new Set([
  '.github',
  'CLAUDE.md',
  'AGENTS.md',
  '.claude',
  'pnpm-lock.yaml',
  'pnpm-workspace.yaml',
]);

/**
 * @param {string | URL} repo the canvas's folder
 * @param {{ ref?: string, from?: string }} [options] `from` is the repository, for tests
 */
export function sync(repo, { ref = process.argv[2], from = REPOSITORY } = {}) {
  if (!ref || !/^[\w.][\w./-]*$/.test(ref)) {
    throw new Error('Give the tag or commit to vendor: node scripts/design-sync.mjs v0.2.0');
  }
  if (/^[0-9a-f]{7,39}$/.test(ref)) {
    throw new Error(`GitHub finds a commit only by its full name of 40 characters, not by ${ref}.`);
  }
  const root = typeof repo === 'string' ? repo : fileURLToPath(repo);
  const to = join(root, 'vendor/canvas-design');
  const work = mkdtempSync(join(tmpdir(), 'canvas-design-'));
  /** @param {string[]} args */
  const git = (...args) => execFileSync('git', args, { cwd: work, encoding: 'utf8' }).trim();
  try {
    git('init', '-q');
    git('fetch', '-q', '--depth', '1', from, '--', ref);
    git('checkout', '-q', 'FETCH_HEAD');
    const commit = git('rev-parse', 'HEAD');
    const files = git('ls-files', '-z')
      .split('\0')
      .filter((file) => file && !LEFT.has(file.split('/')[0] ?? ''));

    // Beside its place, and there only once it is whole, so that a copy that fails changes nothing.
    const whole = `${to}.new`;
    rmSync(whole, { recursive: true, force: true });
    for (const file of files) {
      mkdirSync(dirname(join(whole, file)), { recursive: true });
      cpSync(join(work, file), join(whole, file), { recursive: true });
    }
    const about = { repository: REPOSITORY, ref, commit };
    writeFileSync(join(whole, 'VENDORED.json'), `${JSON.stringify(about, null, 2)}\n`);
    rmSync(to, { recursive: true, force: true });
    renameSync(whole, to);
    console.log(`Vendored canvas-design ${ref} (${commit.slice(0, 12)}): ${files.length} files.`);
    console.log('Run pnpm install and the checks, and look at the changes before you commit them.');
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
}
