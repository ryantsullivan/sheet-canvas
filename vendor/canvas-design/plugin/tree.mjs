// @ts-check
/**
 * Puts the installable plugin together: the plugin's files from the canvas's repository, the built engines,
 * the shared file that starts the right one, and the built page. What only a developer needs stays behind.
 *
 *   node scripts/plugin.mjs assemble [--out out/plugin] [--engine <program>] [--windows-engine <program>]
 *                                    [--web <folder>] [--require-built] [--for-windows] [--build <n>]
 *
 * `--require-built` fails without the page and the engine for Linux, and `--for-windows` without the one for
 * Windows. A release gives both. `--build` makes the number of a release build the last part of the version (`0.1.0` becomes `0.1.57`), so
 * that each release is newer than the one before.
 */
import {
  chmodSync,
  cpSync,
  existsSync,
  lstatSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { dirname, isAbsolute, join, relative } from 'node:path';

/** @import { Canvas } from './canvas.mjs' */

/** What every plugin ships of what its repository has. Folders are taken whole, without {@link LEFT}. */
const SHIPPED = [
  '.claude-plugin',
  '.mcp.json',
  'assets',
  'skills',
  'agents',
  'hooks',
  'evals',
  'README.md',
  'LICENSE',
  'THIRD-PARTY-NOTICES.txt',
];
const LEFT = [/^hooks\/test(\/|$)/, /^evals\/(results|scores)(\/|$)/, /(^|\/)\.DS_Store$/];
/** One file larger than this is a mistake. An engine has some tens of MB at most. */
const MOST_BYTES = 100 * 1024 * 1024;

export const MANIFEST = '.claude-plugin/plugin.json';
export const CATALOG = '.claude-plugin/marketplace.json';
/** The marketplace that lists every canvas: https://github.com/ryantsullivan/canvas-suite. */
const SUITE = 'canvas-suite';
/** Where the built page goes. */
export const WEB = 'web';

/**
 * The files of a plugin that start its engine. Its configuration and hooks name `start`: on Linux that is a
 * few lines of shell which start `linux`, and Windows takes `windows` for that name.
 * @param {string} name
 */
export function enginesOf(name) {
  const start = `scripts/${name}-engine`;
  return { start, linux: `${start}-linux`, windows: `${start}.exe` };
}

/**
 * @typedef {object} Built
 * @property {string} [engine] the program for Linux
 * @property {string} [windowsEngine]
 * @property {string} [web] the folder with the built page
 * @property {string} [build]
 * @property {boolean} [requireBuilt]
 * @property {boolean} [forWindows]
 */

/**
 * Puts the plugin into `out`, and says what is wrong with it.
 * @param {Canvas} canvas
 * @param {string} out
 * @param {Built} [built]
 * @returns {string[]}
 */
export function assemble(canvas, out, built = {}) {
  const { repo, name } = canvas;
  mayEmpty(canvas, out);
  rmSync(out, { recursive: true, force: true });
  mkdirSync(out, { recursive: true });
  const left = [...LEFT, ...(canvas.leaves ?? [])];
  for (const entry of [...SHIPPED, ...(canvas.ships ?? [])]) {
    if (!existsSync(join(repo, entry))) continue;
    cpSync(join(repo, entry), join(out, entry), {
      recursive: true,
      filter: (from) => !left.some((pattern) => pattern.test(slashes(relative(repo, from)))),
    });
  }
  const engines = enginesOf(name);
  for (const [from, to] of [
    [join(import.meta.dirname, 'engine.sh'), engines.start],
    [built.engine, engines.linux],
    [built.windowsEngine, engines.windows],
  ]) {
    if (!from || !to) continue;
    mkdirSync(dirname(join(out, to)), { recursive: true });
    cpSync(from, join(out, to));
    chmodSync(join(out, to), 0o755);
  }
  if (built.web) cpSync(built.web, join(out, WEB), { recursive: true });
  // Git for Windows would otherwise change the ends of lines in every text file as it installs this.
  writeFileSync(join(out, '.gitattributes'), '* -text\n');
  if (built.build) {
    if (!/^\d+$/.test(built.build)) throw new Error(`"${built.build}" is no build number`);
    change(join(out, MANIFEST), (manifest) => {
      const [major = '0', minor = '0'] = String(manifest.version ?? '0.0.0').split(/[.+-]/);
      manifest.version = `${major}.${minor}.${built.build}`;
    });
  }
  // A plugin that is a marketplace of its own: the catalog in the repository leads to the release branch. The one
  // here leads to this folder, so a copy of it, or a zip, installs without a network.
  change(join(out, CATALOG), (catalog) => {
    catalog.plugins[0].source = './';
  });
  const readme = join(out, 'README.md');
  if (existsSync(readme)) writeFileSync(readme, forReaders(readFileSync(readme, 'utf8')));
  return check(canvas, out, built);
}

/**
 * The folder is emptied first, so it may only be one of the repository's `out/`, or an earlier plugin.
 * @param {Canvas} canvas
 * @param {string} out
 */
function mayEmpty({ repo, name }, out) {
  const inside = (/** @type {string} */ way) => !way.startsWith('..') && !isAbsolute(way);
  const [fromRepo, fromOut] = [relative(repo, out), relative(out, repo)];
  if (inside(fromOut) || (inside(fromRepo) && !/^out([\\/]|$)/.test(fromRepo))) {
    throw new Error(
      `Refusing to assemble into ${out}: use a folder under out/ or outside the repo.`,
    );
  }
  if (inside(fromRepo) || !existsSync(out) || readdirSync(out).length === 0) return;
  if (existsSync(join(out, '.git')) || json(join(out, MANIFEST))?.name !== name) {
    throw new Error(`Refusing to empty ${out}: it is not a plugin tree this script made.`);
  }
}

/**
 * The marketplace that a plugin is installed from: its own when it ships one, and otherwise a stand-in for the one
 * that lists all canvases, with only this plugin.
 * @param {string} name
 * @param {string} root the assembled plugin
 * @param {string} url of the repository with the `release` branch
 */
export function catalogOf(name, root, url) {
  const own = json(join(root, CATALOG));
  if (!own && existsSync(join(root, CATALOG))) throw new Error(`${CATALOG}: not valid JSON`);
  const catalog = own ?? { name: SUITE, owner: { name: SUITE }, plugins: [{ name }] };
  catalog.plugins[0].source = { source: 'url', url, ref: 'release' };
  return { catalog, own: Boolean(own) };
}

/** Without what is between the marks for developers, who read it beside the source. @param {string} readme */
const forReaders = (readme) =>
  readme.replace(/<!-- source-only -->.*?<!-- \/source-only -->(\r?\n)*/gs, '');

/**
 * Says what is wrong with an assembled plugin.
 * @param {Canvas} canvas
 * @param {string} root
 * @param {{ requireBuilt?: boolean, forWindows?: boolean }} [options]
 * @returns {string[]}
 */
export function check({ name, pages = [], needs = [] }, root, { requireBuilt, forWindows } = {}) {
  /** @type {string[]} */
  const problems = [];
  const has = (/** @type {string} */ file) => existsSync(join(root, file));
  for (const file of walk(root)) {
    const path = slashes(relative(root, file));
    const about = lstatSync(file);
    if (path.split('/').includes('node_modules')) {
      problems.push(`${path}: node_modules must not ship`);
    } else if (about.isSymbolicLink()) {
      problems.push(`${path}: symbolic links do not survive install`);
    } else if (about.size > MOST_BYTES) {
      problems.push(`${path}: ${about.size} bytes is too large`);
    }
  }
  problems.push(...readmeProblems(root));
  for (const file of ['THIRD-PARTY-NOTICES.txt', ...needs]) {
    if (!has(file)) problems.push(`${file}: missing`);
  }
  if (has('bin')) problems.push('bin/: a top-level bin/ folder is not allowed');

  const engines = enginesOf(name);
  if (requireBuilt) {
    for (const page of ['index.html', ...pages]) {
      if (!has(`${WEB}/${page}`)) problems.push(`${WEB}/${page}: the page is missing`);
    }
    if (!has(engines.linux)) problems.push(`${engines.linux}: the engine is missing`);
  }
  if (forWindows && !has(engines.windows))
    problems.push(`${engines.windows}: the engine is missing`);

  const manifest = json(join(root, MANIFEST));
  if (!manifest) problems.push(`${MANIFEST}: missing or not valid JSON`);
  else if (!Array.isArray(manifest.network?.hosts) || manifest.network.hosts.length > 0) {
    problems.push(`${MANIFEST}: network.hosts must be an empty list`);
  }
  if (manifest?.icon && !has(manifest.icon)) {
    problems.push(`${manifest.icon}: the icon the manifest names is not shipped`);
  }

  /** @type {unknown[]} */
  const runs = [];
  /** @type {any[]} */
  const servers = Object.values(json(join(root, '.mcp.json'))?.mcpServers ?? {});
  if (servers.length === 0) {
    problems.push('.mcp.json: missing, not valid JSON, or without a server');
  }
  for (const server of servers) runs.push(server.command, ...(server.args ?? []));
  const hooks = json(join(root, 'hooks/hooks.json'));
  if (!hooks && has('hooks/hooks.json')) problems.push('hooks/hooks.json: not valid JSON');
  for (const group of Object.values(hooks?.hooks ?? {}).flat()) {
    for (const hook of group.hooks ?? []) runs.push(hook.command, ...(hook.args ?? []));
  }
  for (const run of runs) {
    // A path ends at the closing quote when it is quoted, and otherwise at a space.
    const path = /"\$\{CLAUDE_PLUGIN_ROOT\}\/([^"]+)"|\$\{CLAUDE_PLUGIN_ROOT\}"?\/?([^\s"]*)/.exec(
      String(run),
    );
    const file = path?.[1] ?? path?.[2];
    if (file === undefined || (!requireBuilt && `${file}/`.startsWith(`${WEB}/`))) continue;
    if (!has(file)) problems.push(`${file}: run by the plugin but not shipped`);
  }
  return problems;
}

/**
 * A mark for developers without its pair, or a link to a file or a heading that is not there.
 * @param {string} root
 * @returns {string[]}
 */
function readmeProblems(root) {
  const path = join(root, 'README.md');
  if (!existsSync(path)) return ['README.md: missing'];
  const text = readFileSync(path, 'utf8');
  const problems = [];
  if (text.includes('source-only')) problems.push('README.md: a source-only mark has no pair');
  const headings = [...text.matchAll(/^#+ (.+)$/gm)].map(
    ([, title = '']) =>
      '#' +
      title
        .toLowerCase()
        .replace(/[^\p{L}\p{N} -]/gu, '')
        .replaceAll(' ', '-'),
  );
  for (const [, link = ''] of text.matchAll(/\]\(([^)\s]+)\)/g)) {
    if (/^https?:/.test(link) || headings.includes(link)) continue;
    if (!link.startsWith('#') && existsSync(join(root, link))) continue;
    problems.push(`README.md: links to ${link}, which is not shipped`);
  }
  return problems;
}

/** @param {string} path */
const slashes = (path) => path.replaceAll('\\', '/');

/** @param {string} folder @returns {Generator<string>} */
function* walk(folder) {
  for (const entry of readdirSync(folder, { withFileTypes: true })) {
    if (entry.name === '.git') continue;
    yield join(folder, entry.name);
    if (entry.isDirectory()) yield* walk(join(folder, entry.name));
  }
}

/** What a JSON file holds, if it is there and reads. @param {string} path @returns {any} */
export function json(path) {
  try {
    return JSON.parse(readFileSync(path, 'utf8'));
  } catch {
    return undefined;
  }
}

/** @param {string} path @param {(value: any) => void} edit */
export function change(path, edit) {
  const value = json(path);
  if (!value) return;
  edit(value);
  writeFileSync(path, `${JSON.stringify(value, null, 2)}\n`);
}
