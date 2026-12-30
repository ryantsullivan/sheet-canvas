// @ts-check
/**
 * The free check of a plugin's eval suite, without a model. It checks that every case would load: prompt.md and
 * case.yaml frontmatter parse and use only known keys, each case has at least one grader with a known type and
 * its required options, regex patterns compile, every tool of the plugin named anywhere exists in
 * `evals/mocks/<server>/_tools.json`, every mock file answers a listed tool, and every skill a
 * `tool_used: Skill` grader names exists under `skills/`.
 *
 * It also keeps the skills and agents honest: every tool and `/<plugin>:` command they name must exist, so
 * nothing is offered to a person before it works. So must every file of the plugin they point at with
 * `${CLAUDE_PLUGIN_ROOT}`.
 *
 * A canvas runs it as `node scripts/plugin.mjs evals [plugin-root]`, and says in `evals` of its
 * `scripts/plugin.mjs` what differs. It exits 1 with a list of problems, or prints a line that sums up.
 */

import fs from 'node:fs';
import path from 'node:path';

// ---------------------------------------------------------------------------------------------------
// YAML subset: block maps by indentation, block lists with "- ", inline [..] and {..}, plain, single-
// and double-quoted scalars, numbers, booleans, null, `|` and `>` block scalars, `#` comments.
// ---------------------------------------------------------------------------------------------------

export class YamlError extends Error {}

const KEY_RE =
  /^("(?:[^"\\]|\\.)*"|'(?:[^']|'')*'|[^\s"'#\-[\]{},:][^:#]*?|-[^\s:#][^:#]*?)\s*:(?=\s|$)/;

/**
 * Parse the YAML subset this suite uses.
 * @param {string} src
 * @returns {unknown}
 */
export function parseYaml(src) {
  const lines = src.replace(/\r\n?/g, '\n').split('\n');
  let i = 0;
  /** @param {number} k */
  const at = (k) => lines[k] ?? '';

  /** @param {string} msg @returns {never} */
  const fail = (msg) => {
    throw new YamlError(`line ${i + 1}: ${msg}`);
  };
  /** @param {string} line */
  const indentOf = (line) => /** @type {RegExpMatchArray} */ (line.match(/^ */))[0].length;
  const skipBlank = () => {
    while (i < lines.length && /^\s*(#.*)?$/.test(at(i))) i++;
  };
  /** @param {string} body */
  const isSeqItem = (body) => body === '-' || body.startsWith('- ');

  /** @param {number} minIndent @returns {unknown} */
  function parseNode(minIndent) {
    skipBlank();
    if (i >= lines.length) return null;
    const line = at(i);
    if (/^ *\t/.test(line)) fail('tabs are not allowed for indentation');
    const ind = indentOf(line);
    if (ind < minIndent) return null;
    const body = line.slice(ind);
    if (isSeqItem(body)) return parseSeq(ind);
    if (KEY_RE.test(body)) return parseMap(ind);
    i++;
    return parseInline(joinFlow(body));
  }

  /** @param {number} ind */
  function parseSeq(ind) {
    /** @type {unknown[]} */
    const out = [];
    for (;;) {
      skipBlank();
      if (i >= lines.length) break;
      const line = at(i);
      const li = indentOf(line);
      if (li < ind) break;
      if (li > ind) fail('unexpected indentation in list');
      const body = line.slice(li);
      if (!isSeqItem(body)) break;
      const rest = body.slice(1).trimStart();
      if (rest === '' || rest.startsWith('#')) {
        i++;
        out.push(parseNode(ind + 1));
      } else if (KEY_RE.test(rest)) {
        // "- key: value" starts a map indented to where the key sits.
        const keyIndent = li + (body.length - rest.length);
        lines[i] = ' '.repeat(keyIndent) + rest;
        out.push(parseMap(keyIndent));
      } else {
        i++;
        out.push(parseInline(joinFlow(rest)));
      }
    }
    return out;
  }

  /** @param {number} ind */
  function parseMap(ind) {
    /** @type {Record<string, unknown>} */
    const out = {};
    for (;;) {
      skipBlank();
      if (i >= lines.length) break;
      const line = at(i);
      const li = indentOf(line);
      if (li < ind) break;
      if (li > ind) fail('unexpected indentation');
      const body = line.slice(li);
      if (isSeqItem(body)) break;
      const m = KEY_RE.exec(body);
      if (!m) fail(`expected "key: value", got "${body}"`);
      const key = unquoteKey((m[1] ?? '').trim());
      if (Object.hasOwn(out, key)) fail(`duplicate key "${key}"`);
      const rest = stripComment(body.slice(m[0].length).trim());
      i++;
      if (rest === '') {
        skipBlank();
        if (i < lines.length) {
          const next = at(i);
          const ni = indentOf(next);
          if (ni > ind) out[key] = parseNode(ni);
          else if (ni === ind && isSeqItem(next.slice(ni))) out[key] = parseSeq(ind);
          else out[key] = null;
        } else out[key] = null;
      } else if (/^[|>][+-]?$/.test(rest)) {
        out[key] = parseBlockScalar(ind, rest);
      } else {
        out[key] = parseInline(joinFlow(rest));
      }
    }
    return out;
  }

  /**
   * A flow collection may continue over the following lines (Prettier wraps long ones); join them.
   * @param {string} first
   */
  function joinFlow(first) {
    if (!/^[[{]/.test(first)) return first;
    let text = first;
    while (flowDepth(text) > 0 && i < lines.length) text += ` ${(lines[i++] ?? '').trim()}`;
    return text;
  }

  /** @param {number} ind @param {string} header */
  function parseBlockScalar(ind, header) {
    /** @type {string[]} */
    const taken = [];
    let blockIndent = -1;
    while (i < lines.length) {
      const line = at(i);
      if (/^\s*$/.test(line)) {
        taken.push('');
        i++;
        continue;
      }
      const li = indentOf(line);
      if (li <= ind) break;
      if (blockIndent < 0) blockIndent = li;
      if (li < blockIndent) fail('block scalar line is indented less than its first line');
      taken.push(line.slice(blockIndent));
      i++;
    }
    while (taken.length && taken[taken.length - 1] === '') taken.pop();
    const text = header.startsWith('|')
      ? taken.join('\n')
      : taken.reduce((acc, l) => (acc === '' ? l : l === '' ? `${acc}\n` : `${acc} ${l}`), '');
    if (header.endsWith('-')) return text;
    return text === '' ? '' : `${text}\n`;
  }

  /** @param {string} raw */
  function unquoteKey(raw) {
    if (raw.startsWith('"') || raw.startsWith("'")) {
      const r = readFlow(raw, 0);
      return String(r.value);
    }
    return raw;
  }

  /** @param {string} text */
  function parseInline(text) {
    const r = readFlow(text, 0, true);
    const tail = stripComment(text.slice(r.end).trim());
    if (tail !== '') fail(`unexpected text after value: "${tail}"`);
    return r.value;
  }

  /**
   * Read one flow value starting at `pos`.
   * @param {string} s @param {number} pos @param {boolean} [top] top level: plain scalars run to the end
   * @returns {{ value: unknown, end: number }}
   */
  function readFlow(s, pos, top = false) {
    while (s[pos] === ' ') pos++;
    const c = s[pos];
    if (c === '"') {
      let j = pos + 1;
      while (j < s.length && s[j] !== '"') j += s[j] === '\\' ? 2 : 1;
      if (j >= s.length) fail('unclosed double-quoted string');
      try {
        return { value: JSON.parse(s.slice(pos, j + 1)), end: j + 1 };
      } catch {
        fail(`unsupported escape in ${s.slice(pos, j + 1)} (use single quotes for regex patterns)`);
      }
    }
    if (c === "'") {
      let j = pos + 1;
      let out = '';
      for (;;) {
        if (j >= s.length) fail('unclosed single-quoted string');
        if (s[j] === "'") {
          if (s[j + 1] === "'") {
            out += "'";
            j += 2;
            continue;
          }
          return { value: out, end: j + 1 };
        }
        out += s[j++];
      }
    }
    if (c === '[') {
      /** @type {unknown[]} */
      const arr = [];
      let j = pos + 1;
      for (;;) {
        while (s[j] === ' ') j++;
        if (j >= s.length) fail('unclosed [');
        if (s[j] === ']') return { value: arr, end: j + 1 };
        const r = readFlow(s, j);
        arr.push(r.value);
        j = r.end;
        while (s[j] === ' ') j++;
        if (s[j] === ',') j++;
        else if (s[j] !== ']') fail(`expected , or ] in "${s}"`);
      }
    }
    if (c === '{') {
      /** @type {Record<string, unknown>} */
      const obj = {};
      let j = pos + 1;
      for (;;) {
        while (s[j] === ' ') j++;
        if (j >= s.length) fail('unclosed {');
        if (s[j] === '}') return { value: obj, end: j + 1 };
        let key;
        if (s[j] === '"' || s[j] === "'") {
          const r = readFlow(s, j);
          key = String(r.value);
          j = r.end;
        } else {
          const k = /^[^:,{}[\]]+/.exec(s.slice(j));
          if (!k) fail(`expected a key in "${s}"`);
          key = k[0].trim();
          j += k[0].length;
        }
        while (s[j] === ' ') j++;
        if (s[j] !== ':') fail(`expected : after "${key}"`);
        const r = readFlow(s, j + 1);
        obj[key] = r.value;
        j = r.end;
        while (s[j] === ' ') j++;
        if (s[j] === ',') j++;
        else if (s[j] !== '}') fail(`expected , or } in "${s}"`);
      }
    }
    // Plain scalar.
    const rest = s.slice(pos);
    const m = top ? /^.*$/.exec(rest) : /^[^,\]}]*/.exec(rest);
    const raw = stripComment(/** @type {RegExpExecArray} */ (m)[0]).trim();
    if (top && /^[[{]/.test(raw)) fail('unclosed flow collection');
    if (/:(\s|$)/.test(raw)) fail(`plain value "${raw}" contains ": "; quote it`);
    return { value: scalar(raw), end: pos + /** @type {RegExpExecArray} */ (m)[0].length };
  }

  const value = parseNode(0);
  skipBlank();
  if (i < lines.length) fail(`unexpected content "${at(i).trim()}"`);
  return value;
}

/**
 * Bracket depth at the end of a flow text, ignoring brackets inside quotes.
 * @param {string} s
 */
function flowDepth(s) {
  let depth = 0;
  /** @type {string | null} */
  let quote = null;
  for (let k = 0; k < s.length; k++) {
    const c = s[k];
    if (quote) {
      if (c === '\\' && quote === '"') k++;
      else if (c === quote) quote = null;
    } else if (c === '"' || c === "'") quote = c;
    else if (c === '[' || c === '{') depth++;
    else if (c === ']' || c === '}') depth--;
  }
  return depth;
}

/**
 * Cuts a trailing `# comment`, leaving any `#` inside a quoted string alone.
 * @param {string} s
 */
function stripComment(s) {
  /** @type {string} */
  let quote = '';
  for (let k = 0; k < s.length; k++) {
    const c = s[k];
    if (quote === '"') {
      if (c === '\\') k++;
      else if (c === '"') quote = '';
    } else if (quote === "'") {
      if (c === "'" && s[k + 1] === "'") k++;
      else if (c === "'") quote = '';
    } else if (c === '"' || c === "'") quote = c;
    else if (c === '#' && (k === 0 || /\s/.test(s[k - 1] ?? ''))) return s.slice(0, k).trimEnd();
  }
  return s;
}

/** @param {string} raw */
function scalar(raw) {
  if (raw === '' || raw === '~' || raw === 'null') return null;
  if (raw === 'true') return true;
  if (raw === 'false') return false;
  if (/^-?\d+$/.test(raw)) return Number.parseInt(raw, 10);
  if (/^-?\d+\.\d+$/.test(raw)) return Number.parseFloat(raw);
  return raw;
}

/**
 * Split a Markdown file into YAML frontmatter and body.
 * @param {string} text
 * @returns {{ data: Record<string, unknown>, body: string }}
 */
export function parseFrontmatter(text) {
  const src = text.replace(/^\uFEFF/, '').replace(/\r\n?/g, '\n');
  if (!src.startsWith('---\n') && src !== '---') return { data: {}, body: src };
  const end = src.indexOf('\n---', 3);
  if (end < 0) throw new YamlError('frontmatter has no closing ---');
  const after = src.indexOf('\n', end + 4);
  const closing = src.slice(end + 1, after < 0 ? undefined : after);
  if (closing.trim() !== '---') throw new YamlError('frontmatter has no closing ---');
  const yaml = src.slice(4, end + 1);
  const data = yaml.trim() === '' ? {} : parseYaml(yaml);
  if (!isMap(data)) throw new YamlError('frontmatter must be a map of keys');
  return { data, body: after < 0 ? '' : src.slice(after + 1) };
}

/** @param {unknown} v @returns {v is Record<string, unknown>} */
function isMap(v) {
  return typeof v === 'object' && v !== null && !Array.isArray(v);
}

// ---------------------------------------------------------------------------------------------------
// The eval format: known keys and grader options (from the `claude plugin eval` reference).
// ---------------------------------------------------------------------------------------------------

const PROMPT_KEYS = new Set([
  'schema_version',
  'name',
  'description',
  'tags',
  'plugins',
  'runs',
  'expected_outcome',
  'model',
  'max_turns',
  'timeout_seconds',
  'allowed_tools',
  'disallowed_tools',
  'append_system_prompt',
  'env',
]);
const CASE_TOP_KEYS = new Set([
  'schema_version',
  'name',
  'description',
  'tags',
  'plugins',
  'runs',
  'expected_outcome',
  'execution',
  'context',
  'graders',
]);
const EXECUTION_KEYS = new Set([
  'model',
  'max_turns',
  'timeout_seconds',
  'allowed_tools',
  'disallowed_tools',
  'append_system_prompt',
  'env',
  'prompt',
]);
const CONTEXT_KEYS = new Set(['scaffold_script', 'history_file', 'add_dirs']);
const GRADER_COMMON = ['type', 'weight', 'arm'];
/** @type {Record<string, { options: string[], required: string[] }>} */
export const GRADER_TYPES = {
  regex: { options: ['pattern', 'flags', 'match', 'target'], required: ['pattern'] },
  tool_used: { options: ['tool', 'input_match', 'min', 'max'], required: ['tool'] },
  tool_order: { options: ['before', 'after'], required: ['before', 'after'] },
  file_exists: { options: ['path', 'exists'], required: ['path'] },
  llm: { options: ['criteria', 'focus'], required: [] },
  baseline: { options: ['baseline_file', 'criteria'], required: ['baseline_file'] },
};
const TARGETS = new Set(['last_message', 'trace', 'files', 'mock_calls']);
const MOCK_KEYS = new Set(['type', 'expect', 'error', 'abort_when']);
const SERVER_MOCK_KEYS = new Set(['type', 'tools', 'expect', 'abort_when']);
const EXPECT_TYPES = new Set(['string', 'number', 'boolean', 'array', 'object']);
/** Built-in Claude Code tools a case may name. */
const BUILTIN_TOOLS = new Set([
  'Read',
  'Write',
  'Edit',
  'MultiEdit',
  'Glob',
  'Grep',
  'Bash',
  'PowerShell',
  'Skill',
  'Agent',
  'Task',
  'TodoWrite',
  'WebFetch',
  'WebSearch',
  'NotebookEdit',
  'TaskCreate',
  'TaskGet',
  'TaskList',
  'TaskUpdate',
  'TaskStop',
  'TaskOutput',
  'ToolSearch',
]);

// ---------------------------------------------------------------------------------------------------
// The check
// ---------------------------------------------------------------------------------------------------

/**
 * @typedef {object} EvalOptions
 * @property {string} [evalDir] where the suite is, `evals` unless the manifest or this says otherwise
 * @property {string} [server] the plugin's own server in `.mcp.json`, `engine` unless given
 * @property {string[]} [notTools] names with an underscore that skills put in code and that are no tools of this
 *   plugin: arguments, fields of an answer, and tools of another canvas
 */

/**
 * @typedef {object} CheckResult
 * @property {string[]} problems Each one stops the suite from loading or makes a grader meaningless.
 * @property {string[]} warnings Worth a look; they do not fail the dry run.
 * @property {{ cases: number, tags: Record<string, number>, graders: number, mocks: number, tools: number }} stats
 */

/**
 * Check the eval suite of the plugin at `root`.
 * @param {string} root plugin root
 * @param {EvalOptions} [options]
 * @returns {CheckResult}
 */
export function checkEvals(root, options = {}) {
  const own = options.server ?? 'engine';
  const notTools = new Set(options.notTools);
  /** @type {string[]} */
  const problems = [];
  /** @type {string[]} */
  const warnings = [];
  const stats = {
    cases: 0,
    tags: /** @type {Record<string, number>} */ ({}),
    graders: 0,
    mocks: 0,
    tools: 0,
  };
  /** @param {string} p */
  const rel = (p) => path.relative(root, p).split(path.sep).join('/') || '.';
  /** @param {string} file @param {string} msg */
  const problem = (file, msg) => problems.push(`${rel(file)}: ${msg}`);
  /** @param {string} file @param {string} msg */
  const warn = (file, msg) => warnings.push(`${rel(file)}: ${msg}`);

  /**
   * Read a Markdown file's frontmatter, or record why it does not parse.
   * @param {string} file
   * @returns {{ data: Record<string, unknown>, body: string } | null}
   */
  const readFrontmatter = (file) => {
    try {
      return parseFrontmatter(fs.readFileSync(file, 'utf8'));
    } catch (e) {
      problem(file, `frontmatter does not parse (${errorText(e)})`);
      return null;
    }
  };

  // Plugin name and eval directory.
  let pluginName = path.basename(root);
  let evalDirName = options.evalDir ?? 'evals';
  const manifestPath = path.join(root, '.claude-plugin', 'plugin.json');
  if (fs.existsSync(manifestPath)) {
    try {
      const manifest = JSON.parse(fs.readFileSync(manifestPath, 'utf8'));
      if (typeof manifest.name === 'string') pluginName = manifest.name;
      const configured = manifest.experimental?.evals;
      if (!options.evalDir && typeof configured === 'string') evalDirName = configured;
    } catch (e) {
      problem(manifestPath, `does not parse as JSON (${errorText(e)})`);
    }
  } else {
    warn(manifestPath, `not found; assuming the plugin is named ${pluginName}`);
  }
  const evalDir = path.join(root, evalDirName);
  if (!fs.statSync(evalDir, { throwIfNoEntry: false })?.isDirectory()) {
    problem(evalDir, 'eval directory not found');
    return { problems, warnings, stats };
  }

  // Servers the plugin declares, if .mcp.json is there.
  /** @type {Set<string> | null} */
  let declaredServers = null;
  const mcpPath = path.join(root, '.mcp.json');
  if (fs.existsSync(mcpPath)) {
    try {
      const mcp = JSON.parse(fs.readFileSync(mcpPath, 'utf8'));
      declaredServers = new Set(Object.keys(isMap(mcp.mcpServers) ? mcp.mcpServers : mcp));
    } catch (e) {
      problem(mcpPath, `does not parse as JSON (${errorText(e)})`);
    }
  }

  // Tool lists per server, from evals/mocks/<server>/_tools.json.
  /** @type {Map<string, Map<string, Record<string, unknown>>>} */
  const toolLists = new Map();
  const suiteMocks = path.join(evalDir, 'mocks');
  for (const server of listDirs(suiteMocks)) {
    const file = path.join(suiteMocks, server, '_tools.json');
    if (!fs.existsSync(file)) continue;
    try {
      const doc = JSON.parse(fs.readFileSync(file, 'utf8'));
      const tools = doc?.tools ?? doc?.result?.tools;
      if (!Array.isArray(tools)) throw new Error('expected { "tools": [...] }');
      /** @type {Map<string, Record<string, unknown>>} */
      const byName = new Map();
      for (const t of tools) {
        if (!isMap(t) || typeof t.name !== 'string') {
          problem(file, 'every tool needs a string "name"');
          continue;
        }
        if (byName.has(t.name)) problem(file, `tool "${t.name}" is listed twice`);
        if (typeof t.description !== 'string' || t.description === '')
          problem(file, `tool "${t.name}" has no description`);
        if (!isMap(t.inputSchema) || t.inputSchema.type !== 'object')
          problem(file, `tool "${t.name}" needs an inputSchema of type object`);
        byName.set(t.name, t);
      }
      toolLists.set(server, byName);
      stats.tools += byName.size;
    } catch (e) {
      problem(file, `cannot read the tool list (${errorText(e)})`);
    }
  }
  if (!toolLists.has(own)) problem(path.join(suiteMocks, own, '_tools.json'), 'missing');

  const toolPrefix = `mcp__plugin_${pluginName}_`;
  const toolRefRe = new RegExp(`${escapeRe(toolPrefix)}([A-Za-z0-9-]+?)__([A-Za-z0-9_]*)`, 'g');

  /**
   * Check a tool name used in a grader or allowed_tools.
   * @param {string} file @param {string} where @param {unknown} name @param {boolean} [allowPattern]
   */
  const checkToolName = (file, where, name, allowPattern = false) => {
    if (typeof name !== 'string' || name === '') {
      problem(file, `${where} must be a tool name`);
      return;
    }
    if (name.startsWith('mcp__')) {
      if (!name.startsWith(toolPrefix)) {
        warn(file, `${where} "${name}" is not a tool of this plugin`);
        return;
      }
      const m = /^([A-Za-z0-9-]+?)__(.*)$/.exec(name.slice(toolPrefix.length));
      if (!m) {
        problem(file, `${where} "${name}" is not of the form ${toolPrefix}<server>__<tool>`);
        return;
      }
      const [, server = '', tool = ''] = m;
      if (declaredServers && !declaredServers.has(server))
        problem(file, `${where} "${name}": server "${server}" is not in .mcp.json`);
      if (allowPattern && tool === '*') return;
      const list = toolLists.get(server);
      if (list && !list.has(tool))
        problem(file, `${where} "${name}": no tool "${tool}" in mocks/${server}/_tools.json`);
      return;
    }
    const base = allowPattern ? name.replace(/\(.*\)$/, '') : name;
    if (BUILTIN_TOOLS.has(base)) return;
    if (toolLists.get(own)?.has(name))
      problem(file, `${where} "${name}" needs its full name, ${toolPrefix}${own}__${name}`);
    else problem(file, `${where} "${name}" is not a known tool`);
  };

  /** Every `mcp__plugin_<name>_<server>__<tool>` mention in a file's raw text must exist. */
  /** @param {string} file @param {string} text */
  const scanToolRefs = (file, text) => {
    for (const m of text.matchAll(toolRefRe)) {
      const [, server = '', tool = ''] = m;
      if (tool === '') continue; // a pattern such as engine__(?:a|b) or engine__*
      const list = toolLists.get(server);
      if (!list) {
        if (!(declaredServers?.has(server) ?? false))
          problem(
            file,
            `names ${m[0]}, but server "${server}" has no _tools.json and is not declared`,
          );
        continue;
      }
      if (!list.has(tool))
        problem(file, `names ${m[0]}, which is not in mocks/${server}/_tools.json`);
    }
  };

  // Suite-wide mocks.
  stats.mocks += checkMockDirs(suiteMocks, true);

  /**
   * Check every <server>/<tool>.md under a mocks directory. Returns the number of mock files.
   * @param {string} dir @param {boolean} suite
   */
  function checkMockDirs(dir, suite) {
    let count = 0;
    for (const server of listDirs(dir)) {
      if (server.startsWith('.')) continue; // .replay recordings
      const serverDir = path.join(dir, server);
      if (declaredServers && !declaredServers.has(server))
        problem(serverDir, `server "${server}" is not declared in .mcp.json`);
      const list = toolLists.get(server);
      if (!list)
        warn(
          serverDir,
          `no _tools.json for "${server}" in the suite mocks; tool names are not checked`,
        );
      for (const entry of fs.readdirSync(serverDir, { withFileTypes: true })) {
        const file = path.join(serverDir, entry.name);
        if (entry.isDirectory()) {
          if (entry.name !== 'fixtures') warn(file, 'unexpected directory in a mock server folder');
          continue;
        }
        if (entry.name === '_tools.json') {
          if (!suite) warn(file, 'a case-level _tools.json is not read by this check');
          continue;
        }
        if (!entry.name.endsWith('.md')) {
          warn(file, 'not a mock file (.md)');
          continue;
        }
        count++;
        checkMockFile(file, server, list, entry.name === '_server.md');
      }
    }
    return count;
  }

  /**
   * @param {string} file @param {string} server
   * @param {Map<string, Record<string, unknown>> | undefined} list @param {boolean} isServerMock
   */
  function checkMockFile(file, server, list, isServerMock) {
    const parsed = readFrontmatter(file);
    if (!parsed) return;
    const { data, body } = parsed;
    const keys = isServerMock ? SERVER_MOCK_KEYS : MOCK_KEYS;
    for (const k of Object.keys(data)) if (!keys.has(k)) problem(file, `unknown mock key "${k}"`);
    const type = data.type ?? (isServerMock ? 'agent' : 'fixed');
    if (type !== 'fixed' && type !== 'agent')
      problem(file, `mock type must be fixed or agent, not "${type}"`);
    if (isServerMock && type !== 'agent') problem(file, '_server.md must be type: agent');
    if (data.error !== undefined && (typeof data.error !== 'boolean' || type !== 'fixed'))
      problem(file, 'error: must be true or false, and only on a fixed mock');
    if (data.abort_when !== undefined && type !== 'agent')
      problem(file, 'abort_when is only for type: agent');
    if (body.trim() === '')
      problem(file, 'the body (the tool result or agent instructions) is empty');

    /** @type {string[]} */
    let tools;
    if (isServerMock) {
      tools = Array.isArray(data.tools) ? data.tools.map(String) : [];
      if (tools.length === 0) problem(file, '_server.md needs a tools: list');
      if (data.expect !== undefined && tools.length !== 1)
        problem(file, 'expect: in _server.md needs a tools: list with exactly one tool');
    } else {
      tools = [path.basename(file, '.md')];
    }
    for (const tool of tools) {
      if (list && !list.has(tool)) {
        problem(file, `mocks a tool "${tool}" that is not in mocks/${server}/_tools.json`);
        continue;
      }
      const schema = list?.get(tool)?.inputSchema;
      const props = isMap(schema) && isMap(schema.properties) ? schema.properties : null;
      // A schema with no required list makes every argument optional.
      const required = !isMap(schema)
        ? null
        : Array.isArray(schema.required)
          ? schema.required.map(String)
          : [];
      if (data.expect !== undefined) checkExpect(file, tool, data.expect, props, required);
      if (props && !isServerMock) {
        for (const m of body.matchAll(/\{\{\s*input\.([A-Za-z0-9_]+)[^}]*\}\}/g))
          if (!Object.hasOwn(props, m[1] ?? ''))
            problem(file, `{{input.${m[1]}}} is not an argument of ${tool}`);
      }
    }
    for (const m of body.matchAll(/\{\{\s*file:([^}]+)\}\}/g)) {
      const ref = (m[1] ?? '').trim();
      if (!ref.includes('{') && !fs.existsSync(path.join(path.dirname(file), ref)))
        problem(file, `{{file:${ref}}} does not exist`);
    }
  }

  /**
   * @param {string} file @param {string} tool @param {unknown} expect
   * @param {Record<string, unknown> | null} props
   * @param {string[] | null} [required] the tool's required arguments, when its schema is known
   */
  function checkExpect(file, tool, expect, props, required = null) {
    if (!isMap(expect)) {
      problem(file, 'expect: must be a map from input paths to rules');
      return;
    }
    for (const [key, rule] of Object.entries(expect)) {
      const head = key.split('.')[0] ?? '';
      if (props && !Object.hasOwn(props, head))
        problem(file, `expect key "${key}" is not an argument of ${tool}`);
      else if (required && !required.includes(head))
        problem(
          file,
          `expect key "${key}" is optional for ${tool}, so a valid call without it would abort the run`,
        );
      const allowed = props && isMap(props[head]) ? props[head].enum : undefined;
      if (Array.isArray(rule) && Array.isArray(allowed) && !key.includes('.')) {
        const missing = allowed.filter((value) => !rule.includes(value));
        if (missing.length > 0)
          problem(file, `expect ${key} leaves out values ${tool} accepts: ${missing.join(', ')}`);
      }
      if (typeof rule === 'string' && rule.startsWith('/')) {
        const err = checkExpectPattern(rule);
        if (err) problem(file, `expect ${key}: ${err}`);
      } else if (typeof rule === 'string' && /^[a-z]+$/.test(rule) && !EXPECT_TYPES.has(rule)) {
        warn(file, `expect ${key}: "${rule}" is not a type name, so it is matched as a literal`);
      } else if (isMap(rule)) {
        problem(file, `expect ${key}: use a dotted path ("${key}.field") instead of a nested map`);
      }
    }
  }

  // Cases.
  /** @type {Map<string, string>} */
  const caseNames = new Map();
  /** @type {Set<string>} */
  const skillsNamed = new Set();
  /** @type {string[]} */
  const skillRefFiles = [];
  walk(evalDir);

  /** @param {string} dir */
  function walk(dir) {
    for (const name of listDirs(dir)) {
      if (dir === evalDir && (name === 'mocks' || name === 'results')) continue;
      if (name.startsWith('.') || name === 'node_modules') continue;
      const sub = path.join(dir, name);
      if (fs.existsSync(path.join(sub, 'prompt.md')) || fs.existsSync(path.join(sub, 'case.yaml')))
        checkCase(sub);
      else walk(sub);
    }
  }

  /** @param {string} dir */
  function checkCase(dir) {
    stats.cases++;
    const promptPath = path.join(dir, 'prompt.md');
    const casePath = path.join(dir, 'case.yaml');
    /** @type {Record<string, unknown>} */
    let fm = {};
    let body = '';
    /** @type {Record<string, unknown>} */
    let cy = {};
    let promptUnreadable = false;
    if (fs.existsSync(promptPath)) {
      const parsed = readFrontmatter(promptPath);
      promptUnreadable = parsed === null;
      if (parsed) {
        fm = parsed.data;
        body = parsed.body;
        for (const k of Object.keys(fm))
          if (!PROMPT_KEYS.has(k)) problem(promptPath, `unknown key "${k}"`);
        checkRunFields(promptPath, fm);
        scanToolRefs(promptPath, fs.readFileSync(promptPath, 'utf8'));
      }
    }
    if (fs.existsSync(casePath)) {
      const text = fs.readFileSync(casePath, 'utf8');
      try {
        const doc = parseYaml(text);
        if (!isMap(doc)) throw new YamlError('case.yaml must be a map');
        cy = doc;
      } catch (e) {
        problem(casePath, `does not parse (${errorText(e)})`);
      }
      for (const k of Object.keys(cy))
        if (!CASE_TOP_KEYS.has(k)) problem(casePath, `unknown key "${k}"`);
      if (cy.schema_version !== '1.1')
        problem(casePath, 'needs schema_version: "1.1" (a quoted string)');
      if (typeof cy.name !== 'string' || cy.name === '') problem(casePath, 'needs a name');
      checkRunFields(casePath, cy);
      if (cy.execution !== undefined) {
        if (!isMap(cy.execution)) problem(casePath, 'execution must be a map');
        else {
          for (const k of Object.keys(cy.execution))
            if (!EXECUTION_KEYS.has(k)) problem(casePath, `unknown key "execution.${k}"`);
          checkRunFields(casePath, cy.execution);
        }
      }
      if (cy.context !== undefined) {
        if (!isMap(cy.context)) problem(casePath, 'context must be a map');
        else {
          for (const [k, v] of Object.entries(cy.context)) {
            if (!CONTEXT_KEYS.has(k)) {
              problem(casePath, `unknown key "context.${k}"`);
              continue;
            }
            const paths = k === 'add_dirs' ? (Array.isArray(v) ? v : [v]) : [v];
            for (const p of paths) {
              if (
                typeof p !== 'string' ||
                p === '' ||
                path.isAbsolute(p) ||
                p.split(/[\\/]/).includes('..')
              ) {
                problem(casePath, `context.${k} must be a path inside the case directory`);
                continue;
              }
              if (!fs.existsSync(path.join(dir, p)))
                problem(casePath, `context.${k} "${p}" does not exist`);
              else if (k === 'history_file' && !p.endsWith('.jsonl'))
                problem(casePath, `context.history_file must be a .jsonl transcript`);
            }
          }
        }
      }
      scanToolRefs(casePath, text);
    }

    const name =
      typeof fm.name === 'string'
        ? fm.name
        : typeof cy.name === 'string'
          ? cy.name
          : path.basename(dir);
    if (caseNames.has(name))
      problem(dir, `case name "${name}" is also used by ${caseNames.get(name)}`);
    else caseNames.set(name, rel(dir));

    const prompt =
      body.trim() ||
      (isMap(cy.execution) && typeof cy.execution.prompt === 'string' ? cy.execution.prompt : '');
    if (prompt.trim() === '' && !promptUnreadable)
      problem(dir, 'has no prompt (prompt.md body or execution.prompt)');

    const tags = fm.tags ?? cy.tags ?? [];
    if (Array.isArray(tags))
      for (const t of tags) stats.tags[String(t)] = (stats.tags[String(t)] ?? 0) + 1;

    // Graders.
    let graderCount = 0;
    if (cy.graders !== undefined) {
      if (!Array.isArray(cy.graders)) problem(casePath, 'graders must be a list');
      else
        cy.graders.forEach((g, n) => {
          graderCount++;
          if (!isMap(g)) {
            problem(casePath, `graders[${n}] must be a map`);
            return;
          }
          if (typeof g.name !== 'string' || g.name === '')
            problem(casePath, `graders[${n}] needs a name`);
          checkGrader(casePath, `grader "${g.name ?? n}"`, g, '', dir, true);
        });
    }
    const graderDir = path.join(dir, 'graders');
    if (fs.existsSync(graderDir)) {
      for (const entry of fs.readdirSync(graderDir, { withFileTypes: true })) {
        const file = path.join(graderDir, entry.name);
        if (!entry.isFile() || !entry.name.endsWith('.md')) {
          warn(file, 'only .md files in graders/ are read');
          continue;
        }
        graderCount++;
        const parsed = readFrontmatter(file);
        if (!parsed) continue;
        checkGrader(file, 'grader', parsed.data, parsed.body, dir, false);
        scanToolRefs(file, fs.readFileSync(file, 'utf8'));
      }
    }
    if (graderCount === 0) problem(dir, 'has no graders (add graders/<name>.md)');
    stats.graders += graderCount;

    // Case-level mocks override suite mocks file by file.
    const caseMocks = path.join(dir, 'mocks');
    if (fs.existsSync(caseMocks)) stats.mocks += checkMockDirs(caseMocks, false);
  }

  /** @param {string} file @param {Record<string, unknown>} f */
  function checkRunFields(file, f) {
    if (
      f.runs !== undefined &&
      !(Number.isInteger(f.runs) && Number(f.runs) >= 1 && Number(f.runs) <= 50)
    )
      problem(file, 'runs must be a whole number from 1 to 50');
    if (
      f.max_turns !== undefined &&
      !(Number.isInteger(f.max_turns) && Number(f.max_turns) >= 1 && Number(f.max_turns) <= 200)
    )
      problem(file, 'max_turns must be a whole number from 1 to 200');
    if (
      f.timeout_seconds !== undefined &&
      !(
        Number.isInteger(f.timeout_seconds) &&
        Number(f.timeout_seconds) >= 1 &&
        Number(f.timeout_seconds) <= 3600
      )
    )
      problem(file, 'timeout_seconds must be a whole number from 1 to 3600');
    for (const key of ['tags', 'plugins', 'allowed_tools', 'disallowed_tools']) {
      if (
        f[key] !== undefined &&
        !(Array.isArray(f[key]) && f[key].every((x) => typeof x === 'string'))
      )
        problem(file, `${key} must be a list of strings`);
    }
    if (Array.isArray(f.allowed_tools))
      for (const t of f.allowed_tools) checkToolName(file, 'allowed_tools entry', t, true);
    if (Array.isArray(f.disallowed_tools))
      for (const t of f.disallowed_tools)
        if (!BUILTIN_TOOLS.has(String(t)))
          problem(file, `disallowed_tools "${t}" is not a built-in tool name`);
    if (f.env !== undefined) {
      if (!isMap(f.env)) problem(file, 'env must be a map');
      else
        for (const k of Object.keys(f.env))
          if (!/^EVAL_[A-Z0-9_]*$/.test(k))
            problem(file, `env key "${k}" must match EVAL_[A-Z0-9_]*`);
    }
  }

  /**
   * @param {string} file @param {string} label @param {Record<string, unknown>} g @param {string} body
   * @param {string} caseDir @param {boolean} inline
   */
  function checkGrader(file, label, g, body, caseDir, inline) {
    const type = g.type;
    if (typeof type !== 'string') {
      problem(file, `${label} needs a type (${Object.keys(GRADER_TYPES).join(', ')})`);
      return;
    }
    const spec = GRADER_TYPES[type];
    if (!spec) {
      problem(
        file,
        `${label} has unknown type "${type}" (known: ${Object.keys(GRADER_TYPES).join(', ')})`,
      );
      return;
    }
    const allowed = new Set([...GRADER_COMMON, ...spec.options, ...(inline ? ['name'] : [])]);
    for (const k of Object.keys(g))
      if (!allowed.has(k)) problem(file, `${label} (${type}) has unknown key "${k}"`);
    for (const k of spec.required)
      if (g[k] === undefined || g[k] === null || g[k] === '')
        problem(file, `${label} (${type}) needs ${k}`);
    if (g.weight !== undefined && !(typeof g.weight === 'number' && g.weight > 0))
      problem(file, `${label} weight must be a positive number`);
    if (g.arm !== undefined && g.arm !== 'with-only' && g.arm !== 'both')
      problem(file, `${label} arm must be with-only or both`);

    /** @param {unknown} t @param {string} key */
    const checkTarget = (t, key) => {
      if (t === undefined) return;
      if (typeof t === 'string') {
        if (!TARGETS.has(t))
          problem(
            file,
            `${label} ${key} "${t}" is not one of ${[...TARGETS].join(', ')} or { source: file, path }`,
          );
      } else if (isMap(t)) {
        const extra = Object.keys(t).filter((k) => k !== 'source' && k !== 'path');
        if (t.source !== 'file' || typeof t.path !== 'string' || t.path === '' || extra.length)
          problem(file, `${label} ${key} as a map must be { source: file, path: <path> }`);
      } else problem(file, `${label} ${key} must be a string or { source: file, path }`);
    };

    if (type === 'regex') {
      const flags = g.flags === undefined ? '' : String(g.flags);
      if (/[^dgimsuvy]/.test(flags) || new Set(flags).size !== flags.length)
        problem(file, `${label} flags "${flags}" are not valid JavaScript regex flags`);
      else if (typeof g.pattern === 'string') {
        const err = compileError(g.pattern, flags);
        if (/\(\?[imsx]+\)/.test(g.pattern))
          problem(
            file,
            `${label} pattern uses an inline flag group such as (?i); put flags in flags:`,
          );
        else if (err) problem(file, `${label} pattern does not compile: ${err}`);
      } else if (g.pattern !== undefined) problem(file, `${label} pattern must be a string`);
      if (
        g.match !== undefined &&
        !(
          g.match === 'contains' ||
          g.match === 'not_contains' ||
          /^count:\d+$/.test(String(g.match))
        )
      )
        problem(file, `${label} match must be contains, not_contains or count:N`);
      checkTarget(g.target, 'target');
    } else if (type === 'tool_used') {
      checkToolName(file, `${label} tool`, g.tool);
      checkInputMatch(file, label, g.input_match);
      for (const k of ['min', 'max'])
        if (g[k] !== undefined && !(Number.isInteger(g[k]) && Number(g[k]) >= 0))
          problem(file, `${label} ${k} must be a whole number, 0 or more`);
      const min = g.min ?? 1;
      if (typeof g.max === 'number' && typeof min === 'number' && min > g.max)
        problem(file, `${label} min (${min}) is above max (${g.max})`);
      if (g.tool === 'Skill' && typeof g.input_match === 'string') {
        const names = skillNamesFrom(g.input_match);
        if (names.length === 0)
          warn(file, `${label} input_match names no skill this check can read`);
        for (const n of names) skillsNamed.add(n);
        skillRefFiles.push(file);
      }
    } else if (type === 'tool_order') {
      for (const k of ['before', 'after']) {
        const v = g[k];
        if (v === undefined) continue;
        if (typeof v === 'string') checkToolName(file, `${label} ${k}`, v);
        else if (isMap(v)) {
          for (const kk of Object.keys(v))
            if (kk !== 'tool' && kk !== 'input_match')
              problem(file, `${label} ${k} has unknown key "${kk}"`);
          checkToolName(file, `${label} ${k}.tool`, v.tool);
          checkInputMatch(file, `${label} ${k}`, v.input_match);
        } else problem(file, `${label} ${k} must be a tool name or { tool, input_match }`);
      }
    } else if (type === 'file_exists') {
      if (g.path !== undefined && typeof g.path !== 'string')
        problem(file, `${label} path must be a glob string`);
      if (g.exists !== undefined && typeof g.exists !== 'boolean')
        problem(file, `${label} exists must be true or false`);
    } else if (type === 'llm') {
      const criteria = typeof g.criteria === 'string' ? g.criteria : body;
      if (criteria.trim() === '')
        problem(file, `${label} (llm) needs criteria (the file body, or criteria:)`);
      else if (!/PASS/.test(criteria) || !/FAIL/.test(criteria))
        warn(file, `${label} (llm) criteria should state concrete PASS and FAIL conditions`);
      checkTarget(g.focus, 'focus');
    } else if (type === 'baseline') {
      const criteria = typeof g.criteria === 'string' ? g.criteria : body;
      if (criteria.trim() === '')
        problem(file, `${label} (baseline) needs criteria (the file body, or criteria:)`);
      if (typeof g.baseline_file === 'string') {
        if (!g.baseline_file.endsWith('.jsonl'))
          problem(file, `${label} baseline_file must be a .jsonl transcript`);
        else if (!fs.existsSync(path.join(caseDir, g.baseline_file)))
          problem(file, `${label} baseline_file "${g.baseline_file}" does not exist`);
      }
    }
  }

  /** @param {string} file @param {string} label @param {unknown} v */
  function checkInputMatch(file, label, v) {
    if (v === undefined) return;
    if (typeof v !== 'string') {
      problem(file, `${label} input_match must be a string`);
      return;
    }
    const err = compileError(v, '');
    if (err) problem(file, `${label} input_match does not compile: ${err}`);
  }

  // Skills named by tool_used: Skill graders.
  const skillsDir = path.join(root, 'skills');
  if (skillsNamed.size > 0) {
    if (!fs.statSync(skillsDir, { throwIfNoEntry: false })?.isDirectory()) {
      warn(
        skillsDir,
        `not found; cannot check the skills graders name (${[...skillsNamed].sort().join(', ')})`,
      );
    } else {
      for (const n of [...skillsNamed].sort()) {
        if (!fs.existsSync(path.join(skillsDir, n, 'SKILL.md')))
          problems.push(
            `skills/${n}/SKILL.md: named by a Skill grader but missing (${skillRefFiles
              .filter((f) => fs.readFileSync(f, 'utf8').includes(n))
              .map(rel)
              .join(', ')})`,
          );
      }
    }
  }

  checkInstructions();
  return { problems, warnings, stats };

  /** Tools and commands named in `skills/` and `agents/` must exist. */
  function checkInstructions() {
    const tools = toolLists.get(own);
    for (const dir of [skillsDir, path.join(root, 'agents')]) {
      if (!fs.existsSync(dir)) continue;
      for (const name of fs.readdirSync(dir, { recursive: true, encoding: 'utf8' }).sort()) {
        if (!name.endsWith('.md')) continue;
        const file = path.join(dir, name);
        const text = fs.readFileSync(file, 'utf8');
        scanToolRefs(file, text);
        // A tool by its short name, in code: `look` is a plain word, so only names with an
        // underscore, or any name followed by its arguments, are taken for a tool.
        for (const m of text.matchAll(
          /`([a-z]+(?:_[a-z]+)+)(?: \{[^`]*\})?`|`([a-z]+) \{[^`]*\}`/g,
        )) {
          const tool = m[1] ?? m[2] ?? '';
          if (tools && !tools.has(tool) && !notTools.has(tool))
            problem(file, `names the tool "${tool}", which the engine does not have`);
        }
        for (const m of text.matchAll(/\$\{CLAUDE_PLUGIN_ROOT\}\/([\w./-]*\w\/?)/g)) {
          if (!fs.existsSync(path.join(root, m[1] ?? '')))
            problem(file, `points at ${m[1]}, which the plugin does not have`);
        }
        for (const m of text.matchAll(new RegExp(`/${escapeRe(pluginName)}:([a-z][a-z-]*)`, 'g'))) {
          if (!fs.existsSync(path.join(skillsDir, m[1] ?? '', 'SKILL.md')))
            problem(file, `offers ${m[0]}, which is not a skill`);
        }
      }
    }
  }
}

/**
 * Skill names a `tool_used: Skill` input_match accepts, for the usual form
 * `"skill"\s*:\s*"(?:[\w-]+:)?name"` or `...(?:a|b)"`.
 * @param {string} pattern
 * @returns {string[]}
 */
export function skillNamesFrom(pattern) {
  const afterPrefix = pattern
    .replace(/^.*?"skill"\\s\*:\\s\*"/, '')
    .replace(/^\(\?:\[\\w-\]\+:\)\?/, '');
  const group = /^\(\?:([^()]*)\)/.exec(afterPrefix);
  const names = group
    ? (group[1] ?? '').split('|')
    : [(/^[A-Za-z0-9-]+/.exec(afterPrefix) ?? [''])[0]];
  return names.filter((n) => /^[A-Za-z0-9][A-Za-z0-9-]*$/.test(n));
}

/**
 * The small regex dialect `expect:` accepts: literals, `.`, escapes, classes, single-atom quantifiers,
 * optional `^` and `$`, flags i and s. Returns an error message or null.
 * @param {string} rule
 */
export function checkExpectPattern(rule) {
  const m = /^\/(.*)\/([a-z]*)$/s.exec(rule);
  if (!m) return `"${rule}" is not of the form /pattern/flags`;
  const [, src = '', flags = ''] = m;
  if (/[^is]/.test(flags)) return `only the flags i and s are allowed in "${rule}"`;
  const err = compileError(src, flags);
  if (err) return `"${rule}" does not compile: ${err}`;
  // Strip escapes and classes, then look for what the dialect leaves out.
  const bare = src.replace(/\\./g, 'x').replace(/\[(?:\\.|[^\]])*\]/g, 'x');
  if (/[()|]/.test(bare))
    return `"${rule}" uses a group or alternation; write a list of literals instead`;
  if (/\^/.test(bare.slice(1)) || /\$./.test(bare))
    return `"${rule}" may use ^ only at the start and $ only at the end`;
  return null;
}

/** @param {string} source @param {string} flags */
function compileError(source, flags) {
  try {
    new RegExp(source, flags);
    return null;
  } catch (e) {
    return errorText(e);
  }
}

/** @param {unknown} e */
function errorText(e) {
  return e instanceof Error ? e.message : String(e);
}

/** @param {string} s */
function escapeRe(s) {
  return s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

/** @param {string} dir */
function listDirs(dir) {
  if (!fs.existsSync(dir)) return [];
  return fs
    .readdirSync(dir, { withFileTypes: true })
    .filter((e) => e.isDirectory())
    .map((e) => e.name)
    .sort();
}

/**
 * Checks the suite and says what it found.
 * @param {string} root plugin root
 * @param {EvalOptions} [options]
 * @returns {boolean} whether it is right
 */
export function runEvalCheck(root, options) {
  const { problems, warnings, stats } = checkEvals(root, options);
  for (const w of warnings) console.warn(`warning: ${w}`);
  if (problems.length > 0) {
    console.error(
      `evals dry run found ${problems.length} problem${problems.length === 1 ? '' : 's'}:`,
    );
    for (const p of problems) console.error(`  - ${p}`);
    return false;
  }
  const tags = Object.entries(stats.tags)
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([t, n]) => `${n} ${t}`)
    .join(', ');
  console.log(
    `evals dry run passed: ${stats.cases} cases (${tags || 'no tags'}), ${stats.graders} graders, ${stats.mocks} mocks, ${stats.tools} tools listed${warnings.length ? `, ${warnings.length} warning${warnings.length === 1 ? '' : 's'}` : ''}.`,
  );
  return true;
}
