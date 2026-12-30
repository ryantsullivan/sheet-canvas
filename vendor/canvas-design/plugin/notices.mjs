// @ts-check
/**
 * Writes THIRD-PARTY-NOTICES.txt, which ships with the plugin: the licence of every library that is built
 * into its engines and its page.
 *
 *   node scripts/plugin.mjs notices           write the file
 *   node scripts/plugin.mjs notices --check   fail when the file is out of date (CI)
 *
 * Rust crates come from `cargo metadata` and npm packages from node_modules, so run `pnpm install` first. The
 * fonts and the built scripts that a crate of canvas-design carries come from canvas-design's own
 * THIRD-PARTY-NOTICES.txt, which `scripts/notices.mjs` there writes.
 * What a toolchain itself links in is in `notices/` beside this file, kept by hand.
 */
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync, readdirSync, realpathSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';

/** @import { Canvas } from './canvas.mjs' */

/** Where Vite's licence goes on to list what the tool itself contains, which is not in the page. */
const BUILD_TOOL_PARTS = '# Licenses of bundled dependencies';
const LICENCE_FILE = /^(licen[cs]e|copying|copyright|notice|unlicense)/i;
/** Files that name other people's work inside a package. They are kept whichever licence is taken. */
const OTHERS = /notice|copyright|third.?party/i;
export const RULE = '-'.repeat(96);
/** What each toolchain links into a program for a target, beside the Rust standard library. */
const LINKED = [
  { target: /-linux-musl$/, file: 'musl.txt' },
  { target: /^wasm32-wasi/, file: 'wasi-libc.txt' },
  { target: /-windows-gnu$/, file: 'mingw.txt' },
];

/** @typedef {{ name: string, version: string, licence: string, authors: string[], dir: string }} Package */

/**
 * Everything that a build links in, as `cargo metadata` has it, this repository's own crates too. Those that only build scripts and tests need are left out.
 * @param {string} repo
 * @param {string} root the crate that is built
 * @param {string} target
 * @returns {any[]}
 */
function linked(repo, root, target) {
  const json = execFileSync(
    'cargo',
    ['metadata', '--locked', '--format-version', '1', '--filter-platform', target],
    { cwd: repo, encoding: 'utf8', maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'inherit'] },
  );
  const { packages, resolve: graph } = JSON.parse(json);
  const byId = new Map(packages.map((/** @type {any} */ p) => [p.id, p]));
  const nodes = new Map(graph.nodes.map((/** @type {any} */ n) => [n.id, n]));
  const seen = new Set();
  const todo = [packages.find((/** @type {any} */ p) => p.name === root).id];
  while (todo.length > 0) {
    const id = todo.pop();
    if (seen.has(id)) continue;
    seen.add(id);
    for (const dep of nodes.get(id).deps) {
      if (dep.dep_kinds.some((/** @type {any} */ k) => k.kind === null)) todo.push(dep.pkg);
    }
  }
  return [...seen].map((id) => byId.get(id));
}

/**
 * Other people's crates that a build links in.
 * @param {string} repo
 * @param {string} root the crate that is built
 * @param {string} target
 * @returns {Package[]}
 */
export const crates = (repo, root, target) => others(linked(repo, root, target));

/** @param {any[]} packages @returns {Package[]} */
const others = (packages) =>
  packages
    .filter((p) => p.source !== null || isCopy(dirname(p.manifest_path)))
    .map((p) => ({
      name: p.name,
      version: p.version,
      licence: p.license ?? 'see below',
      authors: p.authors,
      dir: dirname(p.manifest_path),
    }));

/** Before the crates that carry a part, at the end of its line in canvas-design's own notices. */
export const CARRIED = ', in ';

/**
 * What the crates of canvas-design carry in their own files, such as fonts and built scripts: each text with the
 * parts that have it. A part that is in none of the crates is left out.
 * @param {string} text canvas-design's THIRD-PARTY-NOTICES.txt
 * @param {Set<string>} names of the crates that are built in
 * @returns {{ names: string[], body: string }[]}
 */
export function carried(text, names) {
  return text
    .split(`\n\n${RULE}\n\n`)
    .slice(1)
    .map((entry) => {
      const end = entry.indexOf('\n\n');
      const parts = entry
        .slice(0, end)
        .split('\n')
        .flatMap((line) => {
          const at = line.lastIndexOf(CARRIED);
          const has = line
            .slice(at + CARRIED.length)
            .split(' and ')
            .some((name) => names.has(name));
          return at > 0 && has ? [line.slice(0, at)] : [];
        });
      return { names: parts, body: entry.slice(end + 2).trimEnd() };
    })
    .filter((entry) => entry.names.length > 0);
}

/**
 * Whether a crate in the repository is someone else's with changes of ours, which comes with its licence.
 * @param {string} dir
 */
const isCopy = (dir) =>
  /[\\/]patches[\\/]/.test(dir) && readdirSync(dir).some((file) => LICENCE_FILE.test(file));

/**
 * The npm packages the page can bundle: the dependencies, all the way down, of the page and of the
 * design system. A package that is only types has nothing in the page.
 * @param {string} page the folder of the page's package
 * @returns {Package[]}
 */
export function npm(page) {
  /** @type {Map<string, Package>} */
  const found = new Map();
  /** @param {string} dir */
  const add = (dir) => {
    const manifest = JSON.parse(readFileSync(join(dir, 'package.json'), 'utf8'));
    const own = !dir.includes('node_modules');
    found.set(dir, {
      name: manifest.name,
      version: manifest.version,
      licence: own ? '' : (manifest.license ?? 'see below'),
      authors: [manifest.author?.name ?? manifest.author].filter(Boolean),
      dir,
    });
    return manifest;
  };
  /** @param {string} dir */
  const visit = (dir) => {
    if (found.has(dir)) return;
    const manifest = add(dir);
    const optional = Object.keys(manifest.peerDependenciesMeta ?? {});
    const names = [
      ...Object.keys(manifest.dependencies ?? {}),
      ...Object.keys(manifest.peerDependencies ?? {}).filter((n) => !optional.includes(n)),
    ];
    for (const name of names) {
      if (!name.startsWith('@types/')) visit(find(name, dir));
    }
  };
  visit(page);
  // The build tools write helpers of their own into the page. What they depend on stays out of it.
  const vite = find('vite', page);
  add(vite);
  add(find('rolldown', vite));
  return [...found.values()].filter((p) => p.licence !== '');
}

/**
 * Where Node finds a package from a folder.
 * @param {string} name
 * @param {string} from
 */
function find(name, from) {
  for (let dir = from; ; dir = dirname(dir)) {
    const at = join(dir, 'node_modules', name);
    if (existsSync(at)) return realpathSync(at);
    if (dir === dirname(dir)) throw new Error(`${name}, used by ${from}, is not installed`);
  }
}

/**
 * The licence text to show. Where a package may be used under MIT or another licence, MIT is taken.
 * @param {Package} p
 */
export function text(p) {
  let files = readdirSync(p.dir)
    .filter((f) => LICENCE_FILE.test(f) && !/\.(html|rs|js)$/i.test(f))
    .sort();
  const choice = !/ AND /.test(p.licence) && /(^|[\s/(])MIT($|[\s/)])/.test(p.licence);
  if (choice && files.some((f) => /mit/i.test(f))) {
    files = files.filter((f) => /mit/i.test(f) || OTHERS.test(f));
  }
  const texts = files
    .map((f) => tidy(readFileSync(join(p.dir, f), 'utf8').split(BUILD_TOOL_PARTS)[0] ?? ''))
    .filter(Boolean);
  if (texts.length > 0) return texts.join('\n\n');
  if (!choice) throw new Error(`${p.name} ${p.version} (${p.licence}) has no licence file`);
  const by = p.authors.map((a) => a.replace(/\s*<[^>]*>/, '')).join(', ');
  return `Copyright (c) ${by || `the ${p.name} authors`}\n\n${MIT}`;
}

/** @param {string} s */
export const tidy = (s) =>
  s
    .replace(/^\uFEFF/, '')
    .replace(/\r\n?/g, '\n')
    .replace(/[ \t]+$/gm, '')
    .replace(/^\n+|\n+$/g, '');

const MIT = `Permission is hereby granted, free of charge, to any person obtaining a copy of this software and
associated documentation files (the "Software"), to deal in the Software without restriction,
including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense,
and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so,
subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial
portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT
LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN
NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.`;

/** One entry for each licence text, naming every package that has it. @param {Canvas} canvas */
export function notices({ repo, name, page = 'canvas', builds, licenceOf = {}, noticesSay }) {
  const built = builds.flatMap(([crate, target]) => linked(repo, crate, target));
  const packages = [...others(built), ...npm(join(repo, page))];
  for (const p of packages) {
    const other = packages.find((one) => one.name === licenceOf[p.name]);
    if (other) p.dir = other.dir;
  }
  /** @type {Map<string, Set<string>>} */
  const byText = new Map();
  for (const p of packages) {
    const body = text(p);
    if (!byText.has(body)) byText.set(body, new Set());
    byText.get(body)?.add(`${p.name} ${p.version} (${p.licence})`);
  }
  const shared = join(repo, 'vendor/canvas-design/THIRD-PARTY-NOTICES.txt');
  if (existsSync(shared)) {
    const own = new Set(built.filter((p) => p.source === null).map((p) => p.name));
    for (const { names, body } of carried(readFileSync(shared, 'utf8'), own)) {
      if (!byText.has(body)) byText.set(body, new Set());
      for (const each of names) byText.get(body)?.add(each);
    }
  }
  const entries = [...byText]
    .map(([body, names]) => ({ names: [...names].sort(), body }))
    .sort((a, b) => ((a.names[0] ?? '') < (b.names[0] ?? '') ? -1 : 1));
  const intro = `Third-party notices

${name} includes the open-source software below, each part under its own licence. This file is
written by scripts/plugin.mjs.${noticesSay ? ` ${noticesSay}` : ''}`;
  const toolchains = LINKED.filter(({ target }) => builds.some((build) => target.test(build[1])));
  const toolchain = ['rust.txt', ...toolchains.map(({ file }) => file)].map((file) =>
    tidy(readFileSync(join(import.meta.dirname, 'notices', file), 'utf8')),
  );
  const parts = [intro, ...entries.map((e) => `${e.names.join('\n')}\n\n${e.body}`), ...toolchain];
  return parts.join(`\n\n${RULE}\n\n`) + '\n';
}

/**
 * @param {Canvas} canvas
 * @param {{ check?: boolean }} [options]
 * @returns {boolean} whether the file is as it should be
 */
export function writeNotices(canvas, { check = false } = {}) {
  const file = join(canvas.repo, 'THIRD-PARTY-NOTICES.txt');
  const now = notices(canvas);
  if (!check) {
    writeFileSync(file, now);
    console.log(`Wrote THIRD-PARTY-NOTICES.txt (${Math.round(now.length / 1024)} KB)`);
    return true;
  }
  const same = existsSync(file) && readFileSync(file, 'utf8') === now;
  if (same) console.log('THIRD-PARTY-NOTICES.txt is up to date');
  else {
    console.error('THIRD-PARTY-NOTICES.txt is out of date. Run: node scripts/plugin.mjs notices');
  }
  return same;
}
