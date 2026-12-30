// @ts-check
/**
 * Asks whether a security notice is out for anything that is built into the plugin:
 *
 *   node scripts/plugin.mjs advisories
 *
 * Crates are looked up in the RustSec notices, as the OSV project publishes them, and npm packages in the npm
 * registry. This is the one script that needs a network. It sends the registry the names and versions of the
 * packages and nothing else. A canvas that has looked at a notice, and ships all the same, says why in
 * `accepted`.
 */
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { crates, npm } from './notices.mjs';

/** @import { Canvas } from './canvas.mjs' */

const RUSTSEC = 'https://storage.googleapis.com/osv-vulnerabilities/crates.io/all.zip';
const NPM = 'https://registry.npmjs.org/-/npm/v1/security/advisories/bulk';

/** @typedef {{ id: string, what: string, about: string, isNote?: boolean }} Notice */

/** @param {Canvas} canvas @returns {Promise<boolean>} whether nothing is in the way of a release */
export async function checkAdvisories(canvas) {
  const { repo, builds, page = 'canvas', accepted = {} } = canvas;
  const rust = unique(builds.flatMap(([crate, target]) => crates(repo, crate, target)));
  const js = unique(npm(join(repo, page)));
  const [ofRust, ofJs] = await Promise.all([rustNotices(rust), npmNotices(js)]);
  const all = [...ofRust, ...ofJs];
  for (const id of Object.keys(accepted)) {
    if (!all.some((one) => one.id === id)) console.log(`${id} is accepted, and no longer applies.`);
  }
  for (const { id, what, about } of all.filter((one) => one.isNote || accepted[one.id])) {
    console.log(
      `Note: ${what}: ${about} (${id})${accepted[id] ? ` Accepted: ${accepted[id]}` : ''}`,
    );
  }
  const open = all.filter((one) => !one.isNote && !accepted[one.id]);
  for (const { id, what, about } of open) console.error(`${what}: ${about} (${id})`);
  const counted = `${rust.length} crates and ${js.length} npm packages`;
  if (open.length === 0) console.log(`No security notice stands in the way, for ${counted}.`);
  return open.length === 0;
}

/** @param {{ name: string, version: string }[]} packages */
const unique = (packages) => [
  ...new Map(packages.map((p) => [`${p.name} ${p.version}`, p])).values(),
];

/** @param {string} url @param {RequestInit} [init] */
async function get(url, init) {
  const answer = await fetch(url, { ...init, signal: AbortSignal.timeout(60_000) });
  if (!answer.ok) throw new Error(`${url} answered ${answer.status}.`);
  return answer;
}

/** @param {{ name: string, version: string }[]} packages @returns {Promise<Notice[]>} */
async function rustNotices(packages) {
  const work = mkdtempSync(join(tmpdir(), 'canvas-advisories-'));
  try {
    const answer = await get(RUSTSEC);
    writeFileSync(join(work, 'all.zip'), Buffer.from(await answer.arrayBuffer()));
    execFileSync('unzip', ['-q', join(work, 'all.zip'), 'RUSTSEC-*', '-d', join(work, 'all')]);
    const files = readdirSync(join(work, 'all'));
    if (files.length === 0) throw new Error('There are no RustSec notices to compare with.');
    return files.flatMap((file) =>
      noticesFor(JSON.parse(readFileSync(join(work, 'all', file), 'utf8')), packages),
    );
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
}

/**
 * What one notice, in the form of OSV, says about these crates.
 * @param {any} notice
 * @param {{ name: string, version: string }[]} packages
 * @returns {Notice[]}
 */
export function noticesFor(notice, packages) {
  if (notice.withdrawn) return [];
  return (notice.affected ?? []).flatMap((/** @type {any} */ affected) => {
    const events = (affected.ranges ?? [])
      .filter((/** @type {any} */ range) => range.type === 'SEMVER')
      .map((/** @type {any} */ range) => range.events);
    return packages
      .filter(({ name, version }) => name === affected.package.name && events.some(isIn(version)))
      .map(({ name, version }) => ({
        id: notice.id,
        what: `${name} ${version}`,
        about: notice.summary,
        // That nobody looks after a crate any more is worth knowing, and no hole in itself.
        isNote: ['unmaintained', 'notice'].includes(affected.database_specific?.informational),
      }));
  });
}

/** Whether a version is in a range: after the last event that is not newer than it. @param {string} version */
const isIn = (version) => (/** @type {{ introduced?: string, fixed?: string }[]} */ events) => {
  let is = false;
  for (const { introduced, fixed } of events) {
    if (introduced !== undefined && compare(version, introduced) >= 0) is = true;
    if (fixed !== undefined && compare(version, fixed) >= 0) is = false;
  }
  return is;
};

/**
 * Compares two versions as semver does. One with a `-` comes before the same one without.
 * @param {string} a
 * @param {string} b
 */
export function compare(a, b) {
  const [left, right] = [a, b].map((version) => {
    const [numbers = '', ...before] = (version.split('+')[0] ?? '').split('-');
    const [major = 0, minor = 0, patch = 0] = numbers.split('.').map(Number);
    return { numbers: [major, minor, patch], before: before.join('-') };
  });
  if (!left || !right) return 0;
  for (const [i, n] of left.numbers.entries()) {
    if (n !== right.numbers[i]) return n - (right.numbers[i] ?? 0);
  }
  if (!left.before || !right.before) return Number(!left.before) - Number(!right.before);
  return left.before.localeCompare(right.before, 'en', { numeric: true });
}

/** @param {{ name: string, version: string }[]} packages @returns {Promise<Notice[]>} */
async function npmNotices(packages) {
  /** @type {Record<string, string[]>} */
  const asked = {};
  for (const { name, version } of packages) (asked[name] ??= []).push(version);
  const answer = await get(NPM, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(asked),
  });
  /** @type {Record<string, { url: string, title: string, severity: string, vulnerable_versions: string }[]>} */
  const found = await answer.json();
  return Object.entries(found).flatMap(([name, list]) =>
    list.map(({ url, title, severity, vulnerable_versions: versions }) => ({
      id: url.split('/').at(-1) ?? url,
      what: `${name} ${asked[name]?.join(', ')}`,
      about: `${title}, ${severity}, in ${versions}`,
    })),
  );
}
