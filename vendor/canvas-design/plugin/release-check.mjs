// @ts-check
/**
 * Installs an assembled plugin the way a person does and proves that the installed copy works:
 *
 *   node scripts/plugin.mjs check [out/plugin]
 *
 * With the Claude Code CLI and an empty home folder it installs the plugin from the `release` branch of a
 * throwaway repository, starts a session, uses the installed engine as the canvas's `check` says, publishes a
 * newer version there, updates to it, and installs from a copy of the folder. The marketplace is the plugin's own
 * when it ships one, and otherwise one like canvas-suite. It publishes nothing for real and needs no account, model
 * or network. It runs on Linux and on Windows.
 */
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import {
  accessSync,
  constants,
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { Engine } from './engine-client.mjs';
import { CATALOG, MANIFEST, catalogOf, change, check, enginesOf, json } from './tree.mjs';

/** @import { Canvas } from './canvas.mjs' */

const windows = process.platform === 'win32';

/** @param {number} ms */
const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

/** Says what is all right, and stops at the first thing that is not. @param {unknown} ok @param {string} what @param {string} [why] */
export function expect(ok, what, why = '') {
  if (!ok) throw new Error(`Not ready to release: ${what}. ${why}`);
  console.log(`✓ ${what}`);
}

/**
 * @param {Canvas} canvas
 * @param {string} plugin
 */
export async function checkRelease(canvas, plugin) {
  const { name } = canvas;
  const engines = enginesOf(name);
  // With a space, as in the home folders of many people.
  const lab = mkdtempSync(join(tmpdir(), 'canvas release '));
  const [home, project, published, market] = /** @type {[string, string, string, string]} */ (
    ['home', 'project', 'published', 'market'].map((folder) => join(lab, folder))
  );
  const { catalog, own } = catalogOf(name, plugin, pathToFileURL(published).href);
  const id = `${name}@${catalog.name}`;
  const env = cleanEnv(home);
  /** @param {string[]} args */
  const git = (...args) =>
    execFileSync(
      'git',
      ['-c', 'user.name=Check', '-c', 'user.email=check@canvas.example', ...args],
      { cwd: published, env },
    );
  /** Commits what is in the published folder, as a release does. */
  const publish = () => {
    git('add', '--all', '--force');
    git('commit', '-qm', 'Release');
  };
  /** @param {string[]} args */
  const claude = (...args) => {
    const done = startClaude(['plugin', ...args], project, env);
    if (done.error || done.status !== 0) {
      const why = done.error ?? done.stdout + done.stderr;
      throw new Error(`claude plugin ${args.join(' ')}: ${why}`);
    }
    return done.stdout;
  };
  /** The installed copy, and its version. */
  const installed = (from = id) => {
    /** @type {{ id: string, installPath: string }[]} */
    const plugins = JSON.parse(claude('list', '--json'));
    const root = plugins.find((one) => one.id === from)?.installPath ?? '';
    return { root, version: root && json(join(root, MANIFEST)).version };
  };

  try {
    for (const folder of [home, project, market]) mkdirSync(folder);
    const { version } = json(join(plugin, MANIFEST));

    cpSync(plugin, published, { recursive: true });
    git('init', '-q', '-b', 'release');
    publish();
    mkdirSync(join(market, '.claude-plugin'));
    writeFileSync(join(market, CATALOG), JSON.stringify(catalog));

    claude('marketplace', 'add', market);
    claude('install', id);
    const first = installed();
    expect(first.version === version, `version ${version} installs from the release branch`);
    const problems = check(canvas, first.root, { requireBuilt: true, forWindows: windows });
    expect(problems.length === 0, 'the installed copy is whole', problems.join('; '));
    if (!windows) {
      for (const file of [engines.start, engines.linux]) {
        accessSync(join(first.root, file), constants.X_OK);
      }
      const kind = execFileSync('file', ['-b', join(first.root, engines.linux)], {
        encoding: 'utf8',
      });
      expect(/static/.test(kind), 'the engine is executable and static');
    }

    session(canvas, project, env);
    const settings = { env, timeout: 30_000 };
    const engine = new Engine(join(first.root, engines.start), project, settings);
    try {
      await engine.start();
      await canvas.check.use({ engine, project, home, expect });
      await engine.stop();
    } finally {
      await engine.crash();
    }
    if (canvas.check.listeners) {
      await wakes(name, () => canvas.check.listeners?.(home) ?? [], project, env);
    }

    /** @type {string} */
    let next = '';
    change(join(published, MANIFEST), (manifest) => {
      next = version.replace(/\d+$/, (/** @type {string} */ n) => `${Number(n) + 1}`);
      manifest.version = next;
    });
    publish();
    claude('marketplace', 'update', catalog.name);
    claude('update', id);
    expect(installed().version === next, `it updates to ${next}`);

    claude('uninstall', id);
    claude('marketplace', 'remove', catalog.name);
    if (own) {
      claude('marketplace', 'add', plugin);
      claude('install', id);
    } else {
      cpSync(plugin, join(home, '.claude/skills', name), { recursive: true });
    }
    const copy = installed(own ? id : `${name}@skills-dir`);
    expect(copy.version === version, 'a copy of the folder installs as well');
  } finally {
    // Windows keeps a program that has just ended for a moment.
    rmSync(lab, { recursive: true, force: true, maxRetries: 20, retryDelay: 200 });
  }
}

/** Nothing that signs in or leads to another home. @param {string} home @returns {NodeJS.ProcessEnv} */
function cleanEnv(home) {
  if (!windows) return { PATH: process.env.PATH, HOME: home };
  // Windows programs need more of what is set.
  const kept = Object.entries(process.env).filter(
    ([name]) => !/^(claude|anthropic|home$)/i.test(name),
  );
  return {
    ...Object.fromEntries(kept),
    HOME: home,
    USERPROFILE: home,
    CLAUDE_CONFIG_DIR: join(home, '.claude'),
    LOCALAPPDATA: join(home, 'state'),
  };
}

/** @param {string[]} args @param {string} cwd @param {NodeJS.ProcessEnv} env */
function startClaude(args, cwd, env) {
  // On Windows npm installs the command as a script for the shell.
  const given = windows ? args.map((arg) => `"${arg}"`) : args;
  return spawnSync('claude', given, {
    cwd,
    env,
    encoding: 'utf8',
    shell: windows,
    stdio: ['ignore', 'pipe', 'pipe'],
    timeout: 120_000,
  });
}

/**
 * Starts Claude Code in the project and looks at what it started. Nobody is signed in, so no model is asked,
 * and the session ends with an error once everything has started.
 * @param {Canvas} canvas
 * @param {string} project
 * @param {NodeJS.ProcessEnv} env
 */
function session({ name, check: { prepare, says } }, project, env) {
  prepare?.(project);
  const args = ['-p', 'hello', '--verbose', '--output-format', 'stream-json'];
  const said = startClaude(args, project, env).stdout;
  const events = said.split('\n').flatMap((line) => (line.startsWith('{') ? JSON.parse(line) : []));
  const hooks = events.filter((event) => event.subtype === 'hook_response');
  const heard = hooks.map((hook) => `${hook.stdout}${hook.stderr}`).join('\n');
  if (says) {
    const ok = hooks.some((hook) => says.test(hook.stdout));
    expect(ok, 'its hook tells Claude Code what waits', heard || 'No hook said anything.');
  }
  const started = events.find((event) => event.subtype === 'init');
  /** @type {{ name: string, status: string }[]} */
  const servers = started?.mcp_servers ?? [];
  const status = servers.find((server) => server.name.includes(name))?.status;
  expect(status === 'connected', 'Claude Code connects to its engine', status);
}

/**
 * A request in the canvas wakes the Claude that started the engine. The hook that listens for one keeps notes
 * under the number of its Claude's process, so that has to be the process that started an engine.
 * @param {string} name
 * @param {() => number[]} listeners
 * @param {string} project
 * @param {NodeJS.ProcessEnv} env
 */
async function wakes(name, listeners, project, env) {
  // Open for as long as more may come, as a session of a person is.
  const args = ['-p', '--input-format', 'stream-json', '--output-format', 'stream-json'];
  const open = spawn('claude', [...args, '--verbose'], {
    cwd: project,
    env,
    shell: windows,
    stdio: ['pipe', 'ignore', 'ignore'],
  });
  let over = false;
  const ended = new Promise((done) => open.on('exit', done).on('error', done)).then(() => {
    over = true;
  });
  open.stdin.on('error', () => {});
  try {
    /** @type {number[]} */
    let claudes = [];
    const same = () => claudes.some((claude) => listeners().includes(claude));
    for (let tries = 0; tries < 60 && !same() && !over; tries++) {
      await sleep(500);
      claudes = startersOf(enginesOf(name).start);
    }
    const why = `The engine is of ${claudes}, and the listener of ${listeners()}.`;
    expect(same(), 'its listener and its engine are of the same Claude', why);
  } finally {
    open.stdin.end();
    const timer = setTimeout(() => {
      // On Windows this is the shell around Claude Code, which goes with all that it started.
      if (windows) spawnSync('taskkill', ['/pid', `${open.pid}`, '/t', '/f']);
      else open.kill('SIGKILL');
    }, 20_000);
    await ended;
    clearTimeout(timer);
  }
}

/** Which processes started the engines that run now, hooks left out. @param {string} engine */
function startersOf(engine) {
  const every =
    'Get-CimInstance Win32_Process | ForEach-Object { "$($_.ParentProcessId) $($_.CommandLine)" }';
  const list = windows
    ? spawnSync('powershell', ['-NoProfile', '-Command', every], { encoding: 'utf8' })
    : spawnSync('ps', ['-eo', 'ppid,args'], { encoding: 'utf8' });
  const name = engine.split('/').at(-1);
  // A hook has more words after the name. Windows can put the name in quotes.
  const own = new RegExp(`${name}[^\\s"]*"?$`);
  const lines = list.stdout.split('\n').map((line) => line.trim());
  return lines.filter((line) => own.test(line)).map((line) => Number(line.split(' ')[0]));
}

/** Waits until something is there, for some seconds at most. @param {string} path */
export async function appears(path) {
  for (let tries = 0; tries < 50 && !existsSync(path); tries++) await sleep(200);
  return existsSync(path);
}
