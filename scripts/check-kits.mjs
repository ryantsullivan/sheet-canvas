#!/usr/bin/env node
// Checks that sheet-canvas finds brand kits where Claude Code really installs them: installs a
// made-up kit beside the plugin with the `claude` command, in a throwaway config folder, and asks the
// engine for `list_kits` over MCP. Then does the same with a kit named only by its path.
//
//   node scripts/check-kits.mjs <plugin tree with its engine>
import { execFileSync, spawn } from 'node:child_process';
import { cpSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';

const tree = process.argv[2];
if (!tree) {
  console.error(
    'Give the assembled plugin tree, for example: node scripts/check-kits.mjs out/plugin',
  );
  process.exit(1);
}

const lab = mkdtempSync(path.join(tmpdir(), 'kits-'));
const project = path.join(lab, 'project');
const market = path.join(lab, 'market');
const kit = path.join(market, 'acme-brand');
/** @type {NodeJS.ProcessEnv} */
const env = { ...process.env, CLAUDE_CONFIG_DIR: path.join(lab, 'config') };
for (const name of ['CLAUDE_PLUGIN_ROOT', 'CANVAS_KIT_PATH', 'SHEET_CANVAS_KIT_PATH']) {
  delete env[name];
}

/** @param {string} file @param {unknown} json */
const write = (file, json) => {
  mkdirSync(path.dirname(file), { recursive: true });
  writeFileSync(file, JSON.stringify(json));
};

/** @param {string[]} args */
const plugin = (...args) =>
  execFileSync('claude', ['plugin', ...args], { cwd: project, env, encoding: 'utf8' });

/**
 * The kits the engine lists, started as the plugin starts it.
 * @param {string} root @param {NodeJS.ProcessEnv} [extra] @returns {Promise<string[]>}
 */
const kits = (root, extra = {}) =>
  new Promise((resolve, reject) => {
    const engine = spawn(path.join(root, 'scripts/sheet-canvas-engine'), {
      cwd: project,
      env: { ...env, CLAUDE_PLUGIN_ROOT: root, SHEET_CANVAS_ROOT: project, ...extra },
      stdio: ['pipe', 'pipe', 'inherit'],
      timeout: 30_000,
    });
    let out = '';
    engine.stdout.setEncoding('utf8').on('data', (text) => {
      out += text;
      if (out.includes('\n')) engine.stdin.end();
    });
    engine.on('error', reject).on('close', () => {
      try {
        const { result } = JSON.parse(out.split('\n')[0] ?? '');
        const found = result.structuredContent ?? JSON.parse(result.content[0].text);
        if (found.problems) throw new Error(JSON.stringify(found.problems));
        resolve(found.kits.map((/** @type {any} */ k) => `${k.id} ${k.version} (${k.from})`));
      } catch (error) {
        reject(new Error(`The engine did not list its kits: ${error}\n${out}`));
      }
    });
    const params = { name: 'list_kits', arguments: {} };
    const call = { jsonrpc: '2.0', id: 1, method: 'tools/call', params };
    engine.stdin.write(`${JSON.stringify(call)}\n`);
  });

/** @param {string} step @param {string[]} found @param {string[]} expected */
const expect = (step, found, expected) => {
  if (found.join() !== expected.join()) {
    throw new Error(`${step}: expected ${expected.join(', ')}, found ${found.join(', ')}`);
  }
  console.log(`ok  ${step}: ${found.join(', ')}`);
};

try {
  mkdirSync(project, { recursive: true });
  cpSync(tree, path.join(market, 'sheet-canvas'), { recursive: true });
  write(path.join(kit, '.claude-plugin/plugin.json'), {
    name: 'acme-brand',
    version: '1.2.0',
    description: 'A kit',
  });
  write(path.join(kit, 'kit/kit.json'), {
    canvasKit: 1,
    id: 'acme-brand',
    label: 'Acme',
    version: '1.2.0',
    tokens: {},
    canvases: { sheet: 'sheet' },
  });
  write(path.join(kit, 'kit/sheet/sheet.json'), { version: 1 });
  write(path.join(market, '.claude-plugin/marketplace.json'), {
    name: 'lab',
    owner: { name: 'Lab' },
    plugins: ['sheet-canvas', 'acme-brand'].map((name) => ({ name, source: `./${name}` })),
  });

  plugin('marketplace', 'add', market);
  plugin('install', 'sheet-canvas@lab');
  /** @type {{ id: string, installPath: string }[]} */
  const installed = JSON.parse(plugin('list', '--json'));
  const root = installed.find((p) => p.id === 'sheet-canvas@lab')?.installPath ?? '';
  const [neutral = ''] = await kits(root);
  expect('no kit installed', await kits(root), [neutral]);
  expect('named by path', await kits(root, { SHEET_CANVAS_KIT_PATH: kit }), [
    neutral,
    'acme-brand 1.2.0 (path)',
  ]);
  plugin('install', 'acme-brand@lab');
  expect('installed', await kits(root), [neutral, 'acme-brand 1.2.0 (plugin)']);
  plugin('disable', 'acme-brand@lab');
  expect('switched off', await kits(root), [neutral]);
} finally {
  rmSync(lab, { recursive: true, force: true });
}
