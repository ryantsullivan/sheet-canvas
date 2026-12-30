// @ts-check
/**
 * Makes an assembled plugin the next commit of the repository's `release` branch, from which people install
 * it. Only the release workflow of a canvas runs this, after all its checks:
 *
 *   node scripts/plugin.mjs publish <folder> [--dry-run]
 *
 * It refuses a plugin that is not whole on both systems, and one that is not newer than what is there: to run
 * an old build again must not take anyone back.
 */
import { execFileSync } from 'node:child_process';
import { cpSync, mkdtempSync, rmSync, statSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { MANIFEST, check, enginesOf, json } from './tree.mjs';

/** @import { Canvas } from './canvas.mjs' */

const BRANCH = 'release';

/**
 * @param {Canvas} canvas
 * @param {string} plugin
 * @param {{ dryRun?: boolean }} [options]
 * @returns {string} the version
 */
export function publish(canvas, plugin, { dryRun = false } = {}) {
  const problems = check(canvas, plugin, { requireBuilt: true, forWindows: true });
  const { start, linux } = enginesOf(canvas.name);
  for (const file of problems.length ? [] : [start, linux]) {
    if (!(statSync(join(plugin, file)).mode & 0o100)) problems.push(`${file}: cannot be run`);
  }
  if (problems.length > 0) throw new Error(`Not published:\n${problems.join('\n')}`);

  const work = mkdtempSync(join(tmpdir(), 'canvas-publish-'));
  const tree = join(work, 'tree');
  /** @param {string[]} args */
  const git = (...args) => execFileSync('git', args, { cwd: canvas.repo, encoding: 'utf8' }).trim();
  /** @param {string[]} args */
  const there = (...args) => git('-C', tree, ...args);
  try {
    // An empty answer means that there is no such branch yet, and an error that nobody could say.
    const isThere = git('ls-remote', '--heads', 'origin', `refs/heads/${BRANCH}`) !== '';
    if (isThere) git('fetch', '-q', '--depth', '1', 'origin', `refs/heads/${BRANCH}`);
    git('worktree', 'add', '-q', '--detach', tree, isThere ? 'FETCH_HEAD' : 'HEAD');
    const was = isThere ? json(join(tree, MANIFEST))?.version : undefined;
    const { version } = json(join(plugin, MANIFEST));
    if (was !== undefined && !isNewer(version, was)) {
      throw new Error(`Not published: ${version} is not newer than ${was}. Start a new build.`);
    }
    there('rm', '-rfq', '--ignore-unmatch', '.');
    cpSync(plugin, tree, { recursive: true });
    there('add', '--all', '--force');
    const by = ['-c', 'user.name=github-actions[bot]'];
    by.push('-c', 'user.email=41898282+github-actions[bot]@users.noreply.github.com');
    const from = git('rev-parse', '--short=12', 'HEAD');
    // No branch is made here for it, so nothing is left behind when the push fails.
    const commit = there(
      ...[...by, 'commit-tree', there('write-tree'), '-m', `Release ${version} from ${from}`],
      ...(isThere ? ['-p', 'HEAD'] : []),
    );
    const to = `${commit}:refs/heads/${BRANCH}`;
    there('push', '-q', ...(dryRun ? ['--dry-run'] : []), 'origin', to);
    console.log(`${dryRun ? 'Would publish' : 'Published'} ${version}, after ${was ?? 'nothing'}.`);
    return version;
  } finally {
    rmSync(work, { recursive: true, force: true });
    git('worktree', 'prune');
  }
}

/** @param {string} version @param {string} than */
export function isNewer(version, than) {
  const [a, b] = [version, than].map((v) => v.split('.').map(Number));
  const at = [0, 1, 2].find((i) => a?.[i] !== b?.[i]);
  return at !== undefined && (a?.[at] ?? 0) > (b?.[at] ?? 0);
}
