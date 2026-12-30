// @ts-check
import { readFileSync, readdirSync, existsSync } from 'node:fs';
import { createServer } from 'node:http';
import { join } from 'node:path';

const MCP = 'mcp__plugin_sheet-canvas_engine__';

/** @typedef {{ name: string, prompt: string, steps: [string, unknown][], reply: string }} Part */

/**
 * What the stand-in does in each case: the skills and agents its graders want, then its
 * `solution.json`, then its `reply.md`.
 * @param {string} evals
 * @returns {Part[]}
 */
export function parts(evals) {
  return readdirSync(evals)
    .filter((name) => existsSync(join(evals, name, 'prompt.md')))
    .map((name) => {
      /** @param {string} file */
      const read = (file) => readFileSync(join(evals, name, file), 'utf8');
      /** @type {[string, unknown][]} */
      const steps = [];
      for (const file of readdirSync(join(evals, name, 'graders'))) {
        const text = read(`graders/${file}`);
        const wanted = /^input_match: '(.*)'$/m.exec(text)?.[1];
        if (!wanted || /^max: 0$/m.test(text)) continue;
        if (/^tool: Skill$/m.test(text)) steps.push(['Skill', { skill: wanted }]);
        if (/^tool: Agent$/m.test(text)) {
          const agent = `sheet-canvas:${wanted}`;
          steps.push(['Agent', { description: 'Go', subagent_type: agent, prompt: 'Go.' }]);
        }
      }
      for (const [tool, input] of JSON.parse(read('solution.json'))) {
        steps.push([MCP + tool, input]);
      }
      const prompt = read('prompt.md').replace(/^---\n[\s\S]*?\n---\n/, '');
      const reply = existsSync(join(evals, name, 'reply.md')) ? read('reply.md') : 'Done.';
      return { name, prompt: prompt.trim(), steps, reply };
    });
}

/** @param {any} content @returns {string} */
const words = (content) =>
  typeof content === 'string'
    ? content
    : (content ?? [])
        .map((/** @type {any} */ b) => b.text ?? (b.content ? words(b.content) : ''))
        .join('\n');

/**
 * What the stand-in answers to one request.
 * @param {any} request
 * @param {Part[]} all
 * @param {boolean} idle whether it says that it is done without doing anything
 * @returns {any} a content block
 */
export function answer(request, all, idle) {
  // A judge has no tools, and wants one word.
  if (!request.tools?.length) return { type: 'text', text: idle ? 'FAIL' : 'PASS' };
  /** @param {string} role */
  const said = (role) => request.messages.filter((/** @type {any} */ m) => m.role === role);
  const heard = said('user')
    .map((/** @type {any} */ m) => words(m.content))
    .join('\n');
  const part = all.find((p) => heard.includes(p.prompt));
  if (!part || idle) return { type: 'text', text: 'Done.' };
  const done = said('assistant')
    .flatMap((/** @type {any} */ m) => (Array.isArray(m.content) ? m.content : []))
    .filter((/** @type {any} */ b) => b.type === 'tool_use').length;
  const step = part.steps[done];
  if (!step) return { type: 'text', text: part.reply };
  const versions = [...heard.matchAll(/"version\\?":\s*\\?"([0-9a-f]+-\d+)/g)];
  const input = JSON.stringify(step[1]).replaceAll('$version', versions.at(-1)?.[1] ?? '');
  return { type: 'tool_use', id: `toolu_${done}`, name: step[0], input: JSON.parse(input) };
}

/**
 * Stands in for the model on this computer, so that `claude plugin eval` can be run whole without
 * one: nothing leaves the computer and nothing is billed.
 * @param {string} evals
 * @param {boolean} idle
 * @returns {Promise<{ url: string, close: () => void }>}
 */
export async function standIn(evals, idle) {
  const all = parts(evals);
  const server = createServer(async (request, response) => {
    let body = '';
    for await (const chunk of request.setEncoding('utf8')) body += chunk;
    /** @param {number} status @param {unknown} value */
    const json = (status, value) =>
      response.writeHead(status, { 'content-type': 'application/json' }).end(JSON.stringify(value));
    const path = request.url?.split('?')[0];
    if (path === '/v1/messages/count_tokens') return json(200, { input_tokens: 1 });
    if (path !== '/v1/messages') {
      return json(404, { type: 'error', error: { type: 'not_found_error', message: 'Not here' } });
    }
    const asked = JSON.parse(body);
    const block = answer(asked, all, idle);
    const reason = block.type === 'tool_use' ? 'tool_use' : 'end_turn';
    const message = {
      id: 'msg_1',
      type: 'message',
      role: 'assistant',
      model: asked.model,
      content: [block],
      stop_reason: reason,
      stop_sequence: null,
      usage: { input_tokens: 1, output_tokens: 1 },
    };
    if (!asked.stream) return json(200, message);
    response.writeHead(200, { 'content-type': 'text/event-stream' });
    /** @param {string} type @param {object} more */
    const send = (type, more) =>
      response.write(`event: ${type}\ndata: ${JSON.stringify({ type, ...more })}\n\n`);
    const text = block.type === 'text';
    send('message_start', { message: { ...message, content: [], stop_reason: null } });
    send('content_block_start', {
      index: 0,
      content_block: text ? { type: 'text', text: '' } : { ...block, input: {} },
    });
    send('content_block_delta', {
      index: 0,
      delta: text
        ? { type: 'text_delta', text: block.text }
        : { type: 'input_json_delta', partial_json: JSON.stringify(block.input) },
    });
    send('content_block_stop', { index: 0 });
    send('message_delta', {
      delta: { stop_reason: reason, stop_sequence: null },
      usage: { output_tokens: 1 },
    });
    send('message_stop', {});
    response.end();
  });
  await new Promise((ready) => server.listen(0, '127.0.0.1', () => ready(undefined)));
  const { port } = /** @type {import('node:net').AddressInfo} */ (server.address());
  return {
    url: `http://127.0.0.1:${port}`,
    close: () => {
      server.close();
      server.closeAllConnections();
    },
  };
}
