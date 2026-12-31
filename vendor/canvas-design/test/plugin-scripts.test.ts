import { execFileSync, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { compare, noticesFor } from '../plugin/advisories.mjs';
import type { Canvas } from '../plugin/canvas.mjs';
import { sync } from '../plugin/design-sync.mjs';
import { Engine, settingsOf } from '../plugin/engine-client.mjs';
import { checkNames, findLines, readNames } from '../plugin/names.mjs';
import { isNewer, publish } from '../plugin/publish.mjs';
import { assemble, catalogOf, check } from '../plugin/tree.mjs';

let work = '';
beforeEach(() => {
  work = mkdtempSync(join(tmpdir(), 'plugin scripts '));
});
afterEach(() => rmSync(work, { recursive: true, force: true }));

function write(path: string, text: string, mode = 0o644) {
  mkdirSync(dirname(join(work, path)), { recursive: true });
  writeFileSync(join(work, path), text, { mode });
}
const read = (path: string) => readFileSync(join(work, path), 'utf8');
const git = (folder: string, ...args: string[]) =>
  execFileSync('git', ['-c', 'user.name=Test', '-c', 'user.email=test@canvas.example', ...args], {
    cwd: join(work, folder),
    encoding: 'utf8',
  }).trim();

/** The repository of a small canvas, in `repo`. */
function fleet(): Canvas {
  const run = '${CLAUDE_PLUGIN_ROOT}/scripts/fleet-canvas-engine';
  const plugin = { name: 'fleet-canvas', version: '0.1.0', icon: './assets/icon.png' };
  write('repo/.claude-plugin/plugin.json', JSON.stringify({ ...plugin, network: { hosts: [] } }));
  const source = { source: 'url', url: 'https://git.example/fleet.git', ref: 'release' };
  write('repo/.claude-plugin/marketplace.json', JSON.stringify({ plugins: [{ source }] }));
  write('repo/.mcp.json', JSON.stringify({ mcpServers: { engine: { command: run } } }));
  write('repo/assets/icon.png', 'icon');
  write('repo/routes/one.json', '{}');
  write('repo/evals/results/last.json', '{}');
  write('repo/THIRD-PARTY-NOTICES.txt', 'None.');
  write(
    'repo/README.md',
    '# Fleet\n\n[Routes](routes/one.json)\n\n<!-- source-only -->\n\n[Plan](docs/PLAN.md)\n\n<!-- /source-only -->\n\n## Use it\n',
  );
  write('repo/docs/PLAN.md', 'Later.');
  write('built/engine', '#!/bin/sh\n');
  write('built/web/index.html', '<!doctype html>');
  const use = async () => {};
  return {
    repo: join(work, 'repo'),
    name: 'fleet-canvas',
    ships: ['routes'],
    builds: [],
    check: { use },
  };
}
const built = () => ({
  engine: join(work, 'built/engine'),
  windowsEngine: join(work, 'built/engine'),
  web: join(work, 'built/web'),
});

test('puts a plugin together, and again over itself', () => {
  const canvas = fleet();
  const out = join(work, 'plugin');
  expect(assemble(canvas, out)).toEqual([]);
  expect(assemble(canvas, out, { ...built(), requireBuilt: true, build: '7' })).toEqual([]);
  expect(JSON.parse(read('plugin/.claude-plugin/plugin.json')).version).toBe('0.1.7');
  // It is a marketplace of itself, so a copy of the folder installs with no network.
  expect(JSON.parse(read('plugin/.claude-plugin/marketplace.json')).plugins[0].source).toBe('./');
  expect(read('plugin/README.md')).toBe('# Fleet\n\n[Routes](routes/one.json)\n\n## Use it\n');
  expect(read('plugin/scripts/fleet-canvas-engine')).toBe(
    readFileSync(join(import.meta.dirname, '../plugin/engine.sh'), 'utf8'),
  );
  expect(existsSync(join(out, 'evals/results'))).toBe(false);
});

test('needs no marketplace of its own', () => {
  const canvas = fleet();
  const out = join(work, 'plugin');
  const url = 'file:///published';
  const source = { source: 'url', url, ref: 'release' };
  write(
    'repo/.claude-plugin/marketplace.json',
    JSON.stringify({ name: 'fleet-canvas', plugins: [{ name: 'fleet-canvas', source: './' }] }),
  );
  assemble(canvas, out);
  expect(catalogOf(canvas.name, out, url)).toEqual({
    catalog: { name: 'fleet-canvas', plugins: [{ name: 'fleet-canvas', source }] },
    own: true,
  });

  rmSync(join(canvas.repo, '.claude-plugin/marketplace.json'));
  expect(assemble(canvas, out, { ...built(), requireBuilt: true, forWindows: true })).toEqual([]);
  expect(existsSync(join(out, '.claude-plugin/marketplace.json'))).toBe(false);
  const { catalog, own } = catalogOf(canvas.name, out, url);
  expect(own).toBe(false);
  expect(catalog).toMatchObject({
    name: 'canvas-suite',
    plugins: [{ name: 'fleet-canvas', source }],
  });

  write('plugin/.claude-plugin/marketplace.json', '{');
  expect(() => catalogOf(canvas.name, out, url)).toThrow('not valid JSON');
});

test('says what a plugin lacks', () => {
  const canvas = { ...fleet(), pages: ['offline.html'] };
  const out = join(work, 'plugin');
  expect(assemble(canvas, out, { requireBuilt: true })).toEqual([
    'web/index.html: the page is missing',
    'web/offline.html: the page is missing',
    'scripts/fleet-canvas-engine-linux: the engine is missing',
  ]);
  const noWindows = ['scripts/fleet-canvas-engine.exe: the engine is missing'];
  expect(check(canvas, out, { forWindows: true })).toEqual(noWindows);
  const forLinux = { ...built(), windowsEngine: undefined, requireBuilt: true };
  write('built/web/offline.html', '<!doctype html>');
  expect(assemble(canvas, out, forLinux)).toEqual([]);
  expect(assemble(canvas, out, { ...forLinux, forWindows: true })).toEqual(noWindows);
  expect(check({ ...canvas, needs: ['LICENSE'] }, out)).toEqual(['LICENSE: missing']);

  rmSync(join(out, 'assets/icon.png'));
  write('plugin/.mcp.json', '{');
  write('plugin/hooks/run.sh', '');
  const hook = (command: string) => ({ hooks: [{ type: 'command', command }] });
  const Stop = [
    hook('"${CLAUDE_PLUGIN_ROOT}/hooks/run.sh" --quiet'),
    hook('"${CLAUDE_PLUGIN_ROOT}"/hooks/run.sh'),
    hook('node ${CLAUDE_PLUGIN_ROOT}/hooks/gone.mjs now'),
    hook('"${CLAUDE_PLUGIN_ROOT}"/hooks/left.sh'),
  ];
  write('plugin/hooks/hooks.json', JSON.stringify({ hooks: { Stop } }));
  write('plugin/bin/tool', '');
  write(
    'plugin/README.md',
    '<!-- source-only -->\n\n## Good to know\n\n[a](#good-to-know) [b](#gone) [c](docs/PLAN.md)\n',
  );
  symlinkSync('run.sh', join(out, 'hooks/link.sh'));
  expect(check(canvas, out)).toEqual([
    'hooks/link.sh: symbolic links do not survive install',
    'README.md: a source-only mark has no pair',
    'README.md: links to #gone, which is not shipped',
    'README.md: links to docs/PLAN.md, which is not shipped',
    'bin/: a top-level bin/ folder is not allowed',
    './assets/icon.png: the icon the manifest names is not shipped',
    '.mcp.json: missing, not valid JSON, or without a server',
    'hooks/gone.mjs: run by the plugin but not shipped',
    'hooks/left.sh: run by the plugin but not shipped',
  ]);
});

test('never empties a folder of something else', () => {
  const canvas = fleet();
  write('papers/letter.txt', 'Dear Sam');
  expect(() => assemble(canvas, join(work, 'papers'))).toThrow('Refusing to empty');
  for (const out of [work, canvas.repo, join(canvas.repo, 'docs')]) {
    expect(() => assemble(canvas, out)).toThrow('Refusing to assemble');
  }
  expect(read('papers/letter.txt') + read('repo/docs/PLAN.md')).toBe('Dear SamLater.');
});

test('publishes a whole and newer plugin to the release branch, and nothing else', () => {
  const canvas = fleet();
  mkdirSync(join(work, 'origin'));
  git('origin', 'init', '-q', '--bare');
  git('repo', 'init', '-q', '-b', 'main');
  git('repo', 'add', '-A');
  git('repo', 'commit', '-qm', 'Start');
  git('repo', 'remote', 'add', 'origin', join(work, 'origin'));
  const out = join(work, 'plugin');
  const build = (n: string) => assemble(canvas, out, { ...built(), build: n });

  build('9');
  rmSync(join(out, 'scripts/fleet-canvas-engine.exe'));
  expect(() => publish(canvas, out)).toThrow('fleet-canvas-engine.exe: the engine is missing');
  build('9');
  chmodSync(join(out, 'scripts/fleet-canvas-engine-linux'), 0o644);
  expect(() => publish(canvas, out)).toThrow('fleet-canvas-engine-linux: cannot be run');
  build('9');
  publish(canvas, out, { dryRun: true });
  expect(git('origin', 'branch', '--list')).toBe('');

  expect(publish(canvas, out)).toBe('0.1.9');
  expect(() => publish(canvas, out)).toThrow('0.1.9 is not newer than 0.1.9');
  rmSync(join(work, 'repo/routes'), { recursive: true });
  write('repo/README.md', '# Fleet\n');
  build('10');
  expect(publish(canvas, out)).toBe('0.1.10');
  const files = git('origin', 'ls-tree', '-r', '--name-only', 'release').split('\n');
  expect(files).toContain('web/index.html');
  expect(files.filter((file) => /routes|docs/.test(file))).toEqual([]);
  // The first release has none of the repository's own history under it.
  const subjects = git('origin', 'log', '--format=%s', 'release').replace(/ from \w+/g, '');
  expect(subjects.split('\n')).toEqual(['Release 0.1.10', 'Release 0.1.9']);
  expect(git('repo', 'status', '--porcelain', '--untracked-files=no')).not.toContain('scripts');
  expect(git('repo', 'worktree', 'list').split('\n')).toHaveLength(1);
});

test('takes 0.1.10 for newer than 0.1.9', () => {
  expect(isNewer('0.1.10', '0.1.9')).toBe(true);
  expect(isNewer('0.1.9', '0.1.10') || isNewer('0.1.9', '0.1.9')).toBe(false);
  expect(isNewer('0.2.0', '0.1.10')).toBe(true);
});

test('vendors a commit whole, or leaves what is there', () => {
  write('design/src/a.ts', 'new');
  write('design/CLAUDE.md', 'For here.');
  git('design', 'init', '-q', '-b', 'main');
  git('design', 'add', '-A');
  git('design', 'commit', '-qm', 'Start');
  const commit = git('design', 'rev-parse', 'HEAD');
  write('repo/vendor/canvas-design/old.ts', 'old');
  const from = join(work, 'design');
  const vendor = (ref?: string) => sync(join(work, 'repo'), { ref, from });
  expect(() => vendor(commit.slice(0, 7))).toThrow('full name of 40 characters');
  expect(() => vendor('--upload-pack=x')).toThrow('Give the tag or commit');
  expect(() => vendor('v9.9.9')).toThrow();
  expect(read('repo/vendor/canvas-design/old.ts')).toBe('old');
  vendor(commit);
  expect(read('repo/vendor/canvas-design/src/a.ts')).toBe('new');
  expect(JSON.parse(read('repo/vendor/canvas-design/VENDORED.json')).commit).toBe(commit);
  for (const gone of ['old.ts', 'CLAUDE.md']) {
    expect(existsSync(join(work, 'repo/vendor/canvas-design', gone))).toBe(false);
  }
});

test('finds a name however its words are joined, and only as whole words', () => {
  const plain = readNames('Larkspur Mutual\r\n\n  zq9 \n')!;
  // The SHA-256 of `larkspur mutual` and of `zq9`.
  const hash = (text: string) =>
    execFileSync('sha256sum', { input: text, encoding: 'utf8' }).split(' ')[0];
  const hashes = [
    hash('larkspur mutual'),
    hash('larkspurmutual')?.toUpperCase(),
    '# Short',
    hash('zq9'),
  ];
  const hashed = readNames('', hashes.join('\n'))!;
  for (const names of [plain, hashed]) {
    for (const text of [
      'larkspur mutual',
      'LARKSPUR_MUTUAL',
      'larkspur-mutual',
      'LarkspurMutual',
      'larkspurmutual',
      'getLarkspurMutualClient',
      'x = "\\nlarkspur mutual"',
      'C:\\larkspur\\mutual',
      'zq9Client',
    ]) {
      expect(findLines(text, names), text).toEqual([1]);
    }
    expect(findLines('one\nthe larkspur\nmutual\n(ZQ9)', names)).toEqual([2, 4]);
    expect(findLines('larkspur flowers, mutual, zq99, azq9, z q9', names)).toEqual([]);
  }
  expect(findLines('larkspur-mutual', readNames('LarkspurMutual')!)).toEqual([1]);
  expect(readNames(' \n', '# None yet\n')).toBeUndefined();
  const long = 'larkspur mutual of the lower valley';
  expect(findLines(`To ${long}.`, readNames('', hash(long))!)).toEqual([1]);
  // A list that is not one must not pass for one that finds nothing.
  expect(() => readNames('', `\n${hash(long)}  -`)).toThrow('Line 2 of the hashed names');
});

test('reads names and hashes from the same list, and refuses a line that would find nothing', () => {
  const hash = createHash('sha256').update('larkspur mutual').digest('hex');
  const names = readNames(`# Made up\r\n${hash.toUpperCase()}\r\n\r\nzq9\r\n`)!;
  for (const text of ['LarkspurMutual', 'larkspur\nmutual', 'ZQ9']) {
    expect(findLines(text, names), text).toEqual([1]);
  }
  expect(findLines('made up, larkspur', names)).toEqual([]);
  expect(readNames(' \n# None yet\n')).toBeUndefined();
  for (const line of [
    `${hash}  -`,
    `${hash} ${hash}`,
    hash.slice(1),
    'larkspur, zq9',
    'larkspur\\nzq9',
    'one two three four five six seven eight nine',
    '---',
  ]) {
    const read = () => readNames(`zq9\n${line}`);
    expect(read, line).toThrow('Line 2 of the list of names');
    expect(read, line).not.toThrow(line);
  }
});

test('finds a short name with a capital inside, and one beside capitals or digits', () => {
  const names = readNames('zorb')!;
  for (const text of ['ZoRb', 'ZORB', 'myZorb', 'ZORBButton', 'zorb2', '2zorb']) {
    expect(findLines(text, names), text).toEqual([1]);
  }
  for (const text of ['zorbs', 'zo rb', 'zorbed2'])
    expect(findLines(text, names), text).toEqual([]);
});

test('finds no name by chance in minified code', () => {
  const names = readNames('larks\nzq9\nab')!;
  const code = { code: true };
  expect(findLines('l.ark(s)', names)).toEqual([1]);
  expect(findLines('l.ark(s);xAb=1;ab2', names, code)).toEqual([]);
  for (const text of ['l ark s', 'l-ark_s', 'getLarksNow', '"zq9"', 'x.ab(1)']) {
    expect(findLines(text, names, code), text).toEqual([1]);
  }
});

/** The names check on a repository with these files, and what it logs. */
function namesCheck(files: Record<string, string>, env: Record<string, string> = {}) {
  for (const name of ['FORBIDDEN_TERMS', 'GITHUB_ACTIONS', 'GITHUB_EVENT_PATH']) {
    vi.stubEnv(name, env[name] ?? '');
  }
  const log = vi.spyOn(console, 'log').mockImplementation(() => {});
  try {
    mkdirSync(join(work, 'repo'), { recursive: true });
    for (const [path, text] of Object.entries(files)) write(`repo/${path}`, text);
    execFileSync('git', ['init', '-q'], { cwd: join(work, 'repo') });
    execFileSync('git', ['add', '-A'], { cwd: join(work, 'repo') });
    const run = (...args: string[]) => checkNames(join(work, 'repo'), args);
    return { ok: run(), said: log.mock.calls.join('\n'), run };
  } finally {
    log.mockRestore();
    vi.unstubAllEnvs();
  }
}

test('does not pass for want of a list of names, where one is expected', () => {
  const none = namesCheck({ 'a.md': 'a' });
  expect(none.ok).toBe(true);
  expect(none.said).toContain('names were not checked');
  expect(() => none.run('--require-list')).toThrow('There is no list of names');

  // On GitHub only a pull request from a fork goes without.
  const event = (head: string | null) => {
    const repo = head && { full_name: head };
    const request = { head: { repo }, base: { repo: { full_name: 'tide/canvas' } } };
    write('event.json', JSON.stringify(head === '' ? {} : { pull_request: request }));
    return { GITHUB_ACTIONS: 'true', GITHUB_EVENT_PATH: join(work, 'event.json') };
  };
  for (const head of ['', 'tide/canvas']) {
    expect(() => namesCheck({}, event(head)), head).toThrow('Set the secret FORBIDDEN_TERMS');
  }
  for (const head of ['someone/canvas', null]) {
    const fork = namesCheck({}, event(head));
    expect(fork.ok).toBe(true);
    expect(fork.said).toContain('::warning title=Names::There is no list');
    expect(() => namesCheck({}, { ...event(head), FORBIDDEN_TERMS: '# None' })).toThrow('no name');
  }
  expect(() => namesCheck({}, { FORBIDDEN_TERMS: '# None yet' })).toThrow('holds no name');
  expect(() => namesCheck({ 'scripts/names.sha256': '# None yet\n' })).toThrow('holds no name');
});

test('says where a name is, but not in a log that anyone may read', () => {
  const files = { 'docs/plan.md': 'one\nthe Larkspur mutual', 'larkspur-mutual.md': 'a' };
  const hash = createHash('sha256').update('larkspur mutual').digest('hex');
  for (const FORBIDDEN_TERMS of ['Larkspur Mutual', hash]) {
    const here = namesCheck(files, { FORBIDDEN_TERMS });
    expect(here.ok).toBe(false);
    expect(here.said).toContain('docs/plan.md:2 uses a name');
    expect(here.said).toContain('tracked file 2: its path');
    expect(here.said).not.toMatch(/larkspur/i);
    const open = namesCheck(files, { FORBIDDEN_TERMS, GITHUB_ACTIONS: 'true' });
    expect(open.ok).toBe(false);
    expect(open.said).toContain('A name that must stay out of this repo is in it');
    expect(open.said).not.toMatch(/larkspur|plan\.md|\d/i);
  }
  // A license keeps the people it names.
  write('repo/THIRD-PARTY-NOTICES.txt', 'barge (MIT)\n\nCopyright 2020 Zq9 Barge\n');
  const clean = namesCheck(files, { FORBIDDEN_TERMS: 'zq9', GITHUB_ACTIONS: 'true' });
  expect(clean.ok).toBe(true);
  expect(clean.said).toContain('The list of names was read');
});

test('checks a repository that has none of the shared scripts', () => {
  namesCheck({ 'a.md': 'zq9' });
  const run = (...args: string[]) =>
    spawnSync(process.execPath, [resolve('plugin/names.mjs'), join(work, 'repo'), ...args], {
      env: { ...process.env, GITHUB_ACTIONS: '', FORBIDDEN_TERMS: 'zq9' },
      input: 'nothing here',
      encoding: 'utf8',
    });
  expect(run()).toMatchObject({ status: 1, stderr: '' });
  expect(run('--stdin')).toMatchObject({ status: 0, stderr: '' });
});

test('knows which versions a security notice is about', () => {
  const notice = (events: object[], informational?: string) => ({
    id: 'RUSTSEC-1',
    summary: 'It breaks.',
    affected: [
      {
        package: { name: 'barge' },
        ranges: [{ type: 'SEMVER', events }],
        database_specific: { informational },
      },
    ],
  });
  const events = [
    { introduced: '0.0.0-0' },
    { fixed: '1.2.3' },
    { introduced: '2.0.0' },
    { fixed: '2.0.10' },
  ];
  const is = (version: string) =>
    noticesFor(notice(events), [
      { name: 'barge', version },
      { name: 'canoe', version },
    ]).length === 1;
  expect(['0.1.0', '1.2.2', '1.2.3-rc.1', '2.0.0', '2.0.9'].filter(is)).toHaveLength(5);
  expect(['1.2.3', '1.2.3+build', '1.9.0', '2.0.10', '3.0.0'].filter(is)).toEqual([]);
  const [note] = noticesFor(notice([{ introduced: '0' }], 'unmaintained'), [
    { name: 'barge', version: '1.0.0' },
  ]);
  expect(note).toMatchObject({ what: 'barge 1.0.0', isNote: true });
  expect(compare('1.0.0-alpha.10', '1.0.0-alpha.9')).toBeGreaterThan(0);
});

/** A program that answers as an engine does. */
function engine(script: string) {
  write('project/notes.txt', '');
  write(
    'fleet-canvas-engine',
    `#!${process.execPath}
    const say = (message) => console.log(JSON.stringify(message));
    require('node:readline').createInterface({ input: process.stdin }).on('line', (line) => {
      const { id, method, params } = JSON.parse(line);
      ${script}
    });
    `,
    0o755,
  );
  return join(work, 'fleet-canvas-engine');
}

test('talks to an engine as Claude Code does', async () => {
  const program = engine(`
    say({ method: 'notifications/tools/list_changed' });
    say({ id, method: 'roots/list' });
    if (method === 'tools/list') return say({ id, result: { tools: [{ name: 'look' }] } });
    if (method !== 'tools/call') return say({ id, error: { message: 'no ' + method } });
    if (params.name === 'never') return;
    if (params.name === 'end') { console.error('Out of paper.'); process.exit(3); }
    const { FLEET_CANVAS_ROOT: root, FLEET_CANVAS_PORT: port } = process.env;
    if (params.name === 'look') return say({ id, result: { structuredContent: { root, port } } });
    say({ id, result: { isError: true, content: [{ text: 'There is no such tool.' }] } });
  `);
  const root = join(work, 'project');
  const running = new Engine(program, root, { timeout: 2000 });
  expect(await running.tools()).toEqual([{ name: 'look' }]);
  expect(await running.call('look')).toEqual({ root, port: '0' });
  await expect(running.call('paint')).rejects.toThrow('paint failed: There is no such tool.');
  await expect(running.start()).rejects.toThrow('no initialize');
  await running.stop();
  await expect(running.call('look')).rejects.toThrow('The engine stopped (0).');

  const slow = new Engine(program, root, { timeout: 50 });
  await expect(slow.call('never')).rejects.toThrow('did not answer tools/call in time');
  await slow.crash();
  const ending = new Engine(program, root);
  const both = [ending.call('never'), ending.call('end')].map((call) =>
    expect(call).rejects.toThrow('The engine stopped (3).\nOut of paper.'),
  );
  await Promise.all(both);
  await expect(new Engine(join(work, 'gone'), root).tools()).rejects.toThrow('could not start');
  const deaf = new Engine(engine(`setInterval(() => {}, 1000); say({ id, result: {} });`), root);
  await deaf.start();
  await expect(deaf.stop(100)).rejects.toThrow('did not end after its input was closed');
});

test('knows the settings of an engine by its name', () => {
  for (const name of [
    'fleet-canvas-engine',
    'fleet-canvas-engine-linux',
    'fleet-canvas-engine.exe',
    'fleet-canvas',
    'fleet-engine',
  ]) {
    expect(settingsOf(`/opt/${name}`), name).toBe('FLEET_CANVAS');
  }
});
