#!/usr/bin/env node
// Releases canvas-design and moves every plugin onto it at once.
//
//   node scripts/release.mjs            tag main's version and open a pull request in each plugin
//   node scripts/release.mjs --dry-run  say what would happen, change nothing
//
// First merge a pull request that sets the new `version` in package.json (and, when the engine
// changed, in engine/crates/canvas-engine/Cargo.toml). This script then checks that main is clean
// and current, tags it `v<version>`, pushes the tag, and for every repository in consumers.json that
// exists: clones it, runs its sync script for the tag, and opens a pull request with the update. Each
// plugin's own CI and review merge it. A plugin whose repository does not exist yet is skipped.
//
// Engines share one hub per project only within the same minor version (see engine/ARCHITECTURE.md),
// so releasing every plugin together keeps them on one page and one port.
import { execFileSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const dryRun = process.argv.includes('--dry-run');
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

/** @param {string} cmd @param {string[]} args @param {string} [cwd] */
const run = (cmd, args, cwd = root) =>
  execFileSync(cmd, args, { cwd, encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'] }).trim();
/** @param {string} message */
const say = (message) => process.stdout.write(`${message}\n`);

const version = JSON.parse(readFileSync(path.join(root, 'package.json'), 'utf8')).version;
const cargo = readFileSync(path.join(root, 'engine/crates/canvas-engine/Cargo.toml'), 'utf8');
const engineVersion = /^version = "([^"]+)"/m.exec(cargo)?.[1] ?? 'unknown';
const tag = `v${version}`;

if (run('git', ['status', '--porcelain'])) throw new Error('Commit or stash your changes first.');
run('git', ['fetch', '-q', 'origin', 'main', '--tags']);
if (run('git', ['rev-parse', 'HEAD']) !== run('git', ['rev-parse', 'origin/main'])) {
  throw new Error('Check out the newest main first: the release tags main as it is on GitHub.');
}
const existing = run('git', ['tag', '--list', tag]);
if (existing && run('git', ['rev-list', '-n', '1', tag]) !== run('git', ['rev-parse', 'HEAD'])) {
  throw new Error(`${tag} already names another commit. Bump the version in a pull request first.`);
}

say(`Releasing canvas-design ${tag} (engine ${engineVersion}).`);
// Push the tag whenever GitHub lacks it, so a rerun after a failed push still publishes it.
const onOrigin = run('git', ['ls-remote', '--tags', 'origin', `refs/tags/${tag}`]);
if (!dryRun) {
  if (!existing) {
    run('git', ['tag', '-a', tag, '-m', `canvas-design ${tag} (engine ${engineVersion})`]);
  }
  if (!onOrigin) run('git', ['push', 'origin', tag]);
}

/** @type {{ consumers: { repo: string, sync: string }[] }} */
const { consumers } = JSON.parse(readFileSync(path.join(root, 'consumers.json'), 'utf8'));
const branch = `canvas-design-${tag}`;
/** @type {string[]} */
const failed = [];
for (const { repo, sync } of consumers) {
  try {
    run('gh', ['api', `repos/${repo}`, '--jq', '.full_name']);
  } catch {
    say(`- ${repo}: no repository yet, skipped.`);
    continue;
  }
  if (dryRun) {
    say(`- ${repo}: would open a pull request from ${branch}.`);
    continue;
  }
  const work = mkdtempSync(path.join(tmpdir(), 'canvas-release-'));
  try {
    const owner = repo.split('/')[0];
    const open = run('gh', [
      'api',
      `repos/${repo}/pulls?state=open&head=${owner}:${branch}`,
      '--jq',
      '.[0].html_url // ""',
    ]);
    run('git', ['clone', '-q', '--depth', '1', `https://github.com/${repo}`, work]);
    if (!existsSync(path.join(work, sync))) {
      say(`- ${repo}: has no ${sync}, skipped.`);
      continue;
    }
    run('git', ['checkout', '-q', '-b', branch], work);
    run('node', [sync, tag], work);
    if (!run('git', ['status', '--porcelain'], work)) {
      say(`- ${repo}: already on ${tag}.`);
      continue;
    }
    run('git', ['add', '-A'], work);
    run(
      'git',
      ['commit', '-q', '-m', `Update canvas-design to ${tag} (engine ${engineVersion})`],
      work,
    );
    // A rerun replaces the branch an earlier run pushed; the branch is this script's own.
    run('git', ['push', '-q', '--force', '-u', 'origin', branch], work);
    if (open) {
      say(`- ${repo}: updated ${open}`);
      continue;
    }
    const body = [
      `Vendors canvas-design ${tag}, with engine ${engineVersion}.`,
      '',
      'Opened by the canvas-design release script, which updates every canvas plugin at once so their engines stay compatible and keep sharing one page per project. Run the install and checks, and merge once CI passes.',
    ].join('\n');
    const url = run('gh', [
      'api',
      `repos/${repo}/pulls`,
      '-f',
      `title=Update canvas-design to ${tag}`,
      '-f',
      `head=${branch}`,
      '-f',
      'base=main',
      '-f',
      `body=${body}`,
      '--jq',
      '.html_url',
    ]);
    say(`- ${repo}: ${url}`);
  } catch (error) {
    // Carry on with the other plugins; a rerun picks this one up.
    failed.push(repo);
    say(`- ${repo}: failed (${error instanceof Error ? error.message : String(error)}).`);
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
}
if (failed.length) {
  say(`Not updated: ${failed.join(', ')}. Fix the cause and run the script again.`);
  process.exitCode = 1;
}
