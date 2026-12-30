#!/usr/bin/env node
// @ts-check
/**
 * Starts Claude Code with an assembled canvas plugin, as a person's session does, and checks that its
 * engine connects and that its hooks for the start of a session answer. It runs on Linux and on Windows.
 * It needs no account and reaches no model: the session ends as soon as it would ask one.
 *
 *   node plugin/start-check.mjs <plugin folder> <claude program>
 *
 * The program is `node_modules/@anthropic-ai/claude-code/bin/claude.exe` of the npm package, on both
 * systems. The `claude` that npm puts on the PATH on Windows is a script, which this cannot start.
 */
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

const [plugin, claude] = process.argv.slice(2);
if (!plugin || !claude) {
  console.error('Usage: node plugin/start-check.mjs <plugin folder> <claude program>');
  process.exit(1);
}

/** @param {string} file */
const json = (file) => JSON.parse(readFileSync(join(plugin, file), 'utf8'));
const { name } = json('.claude-plugin/plugin.json');
const wanted = Object.keys(json('.mcp.json').mcpServers).map((key) => `plugin:${name}:${key}`);

// With a space, as in the home folders of many people.
const work = mkdtempSync(join(tmpdir(), 'canvas start '));
const project = join(work, 'project');
mkdirSync(project);
const run = spawnSync(
  resolve(claude),
  [
    ...['--plugin-dir', resolve(plugin), '-p', 'hello'],
    ...['--output-format', 'stream-json', '--verbose', '--include-hook-events'],
  ],
  {
    cwd: project,
    encoding: 'utf8',
    input: '',
    timeout: 90_000,
    env: {
      ...process.env,
      CLAUDE_CONFIG_DIR: join(work, 'config'),
      ANTHROPIC_API_KEY: 'none',
      // Nothing listens there.
      ANTHROPIC_BASE_URL: 'http://127.0.0.1:9',
      CLAUDE_CODE_MAX_RETRIES: '0',
    },
  },
);

const events = (run.stdout ?? '').split('\n').flatMap((line) => {
  try {
    return [JSON.parse(line)];
  } catch {
    return [];
  }
});
/** @type {{ name: string, status: string }[]} */
const servers = events.find((e) => e.subtype === 'init')?.mcp_servers ?? [];
const hooks = events.filter(
  (e) => e.subtype === 'hook_response' && e.hook_event === 'SessionStart',
);

/** @type {string[]} */
const problems = [];
for (const server of wanted) {
  const status = servers.find((s) => s.name === server)?.status ?? 'not listed';
  if (status !== 'connected') problems.push(`${server} did not connect: ${status}.`);
}
if (hooks.length === 0) problems.push('No hook ran at the start of the session.');
/** @type {string[]} */
const said = [];
for (const { stdout, stderr, exit_code: code, outcome } of hooks) {
  if (outcome !== 'success') {
    problems.push(`A hook failed: ${outcome} ${code ?? ''} ${stderr ?? ''}`);
  }
  // One that finds nothing to say is quiet.
  if (!stdout?.trim()) continue;
  try {
    const answer = JSON.parse(stdout);
    if (answer.systemMessage) problems.push(`A hook tells the person: ${answer.systemMessage}`);
    if (answer.hookSpecificOutput) said.push(answer.hookSpecificOutput.additionalContext);
  } catch {
    problems.push(`A hook gave an answer that is not JSON: ${stdout}`);
  }
}

try {
  // The engine can hold its folder a moment longer on Windows.
  rmSync(work, { recursive: true, force: true, maxRetries: 5 });
} catch {
  console.error(`Could not remove ${work}.`);
}
if (problems.length > 0) {
  for (const problem of problems) console.error(problem);
  console.error(run.error ?? '', run.stderr, run.stdout);
  process.exit(1);
}
process.stdout.write(
  `${['The engine connected, and the hooks ran and said:', ...said].join('\n')}\n`,
);
