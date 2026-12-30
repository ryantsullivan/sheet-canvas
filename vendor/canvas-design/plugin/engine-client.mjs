// @ts-check
/**
 * A canvas's engine as Claude Code starts it, for tests and scripts: a program that is spoken to over MCP on
 * its standard input and output.
 */
import { spawn } from 'node:child_process';
import { basename } from 'node:path';

/**
 * What the names of an engine's settings start with: `deck-canvas-engine` reads `DECK_CANVAS_ROOT`, and so on.
 * @param {string} binary
 */
export function settingsOf(binary) {
  const name = basename(binary).replace(/(-canvas)?(-engine)?(-linux|\.exe)?$/, '-canvas');
  return name.toUpperCase().replaceAll('-', '_');
}

/**
 * @typedef {object} Options
 * @property {NodeJS.ProcessEnv} [env] what the engine sees in place of this process's variables. An engine keeps its
 *   notes in the state folder that these name, which is the person's own unless something else is given
 * @property {string} [web] the folder with the built page
 * @property {number} [timeout] how many milliseconds an answer may take. Without it, as long as it wants
 */

/** How many milliseconds an engine may take to save and end. */
const TO_END = 30_000;

/** An engine on a project folder. When it stops, for whatever reason, everything that waits for it fails. */
export class Engine {
  /**
   * @param {string} binary
   * @param {string} root the project folder
   * @param {Options} [options]
   */
  constructor(binary, root, { env = process.env, web, timeout } = {}) {
    this.root = root;
    this.timeout = timeout;
    const settings = settingsOf(binary);
    this.child = spawn(binary, [], {
      cwd: root,
      env: {
        ...env,
        [`${settings}_ROOT`]: root,
        [`${settings}_PORT`]: '0',
        ...(web && { [`${settings}_WEB`]: web }),
      },
    });
    /** @type {Map<number, { resolve: (value: any) => void, reject: (error: Error) => void }>} */
    this.waiting = new Map();
    this.asked = 0;
    /** The last of what it wrote for people. */
    this.said = '';
    /** @type {Error | undefined} */
    this.stopped = undefined;

    this.child.stderr.setEncoding('utf8').on('data', (text) => {
      this.said = (this.said + text).slice(-4000);
    });
    let left = '';
    this.child.stdout.setEncoding('utf8').on('data', (text) => {
      left += text;
      for (let end; (end = left.indexOf('\n')) >= 0; left = left.slice(end + 1)) {
        this.#hear(left.slice(0, end));
      }
    });
    // Writing to an engine that has stopped is told by `gone`, not here.
    this.child.stdin.on('error', () => {});
    /** Done once the engine has ended and all it wrote was read. */
    this.gone = new Promise((/** @type {(_?: void) => void} */ done) => {
      const stop = (/** @type {string} */ why) => {
        this.stopped ??= new Error([why, this.said.trim()].filter(Boolean).join('\n'));
        for (const { reject } of this.waiting.values()) reject(this.stopped);
        this.waiting.clear();
        done();
      };
      this.child.on('close', (code, signal) => stop(`The engine stopped (${signal ?? code}).`));
      this.child.on('error', (error) => stop(`The engine could not start: ${error.message}`));
    });
  }

  /** @param {string} line */
  #hear(line) {
    const { id, method, result, error } = JSON.parse(line);
    // Something that it tells or asks of its own.
    if (method !== undefined) return;
    const waiting = this.waiting.get(id);
    this.waiting.delete(id);
    if (error) waiting?.reject(new Error(error.message));
    else waiting?.resolve(result);
  }

  /**
   * Asks it anything that MCP has.
   * @param {string} method
   * @param {object} [params]
   * @returns {Promise<any>}
   */
  ask(method, params = {}) {
    if (this.stopped) return Promise.reject(this.stopped);
    const id = ++this.asked;
    return new Promise((resolve, reject) => {
      /** @type {NodeJS.Timeout | undefined} */
      let timer;
      const settle = (/** @type {(value: any) => void} */ by) => (/** @type {any} */ value) => {
        clearTimeout(timer);
        by(value);
      };
      this.waiting.set(id, { resolve: settle(resolve), reject: settle(reject) });
      if (this.timeout) {
        const late = () => {
          this.waiting.delete(id);
          reject(new Error(`The engine did not answer ${method} in time.`));
        };
        timer = setTimeout(late, this.timeout);
      }
      this.child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id, method, params })}\n`);
    });
  }

  /**
   * Says hello, as an MCP client does first.
   * @param {object} [capabilities] what this client can do
   * @returns {Promise<any>} what the engine says about itself
   */
  start(capabilities = {}) {
    return this.ask('initialize', {
      protocolVersion: '2025-06-18',
      capabilities,
      clientInfo: { name: 'canvas-tests', version: '0' },
    });
  }

  /** The tools that it has. @returns {Promise<any[]>} */
  async tools() {
    return (await this.ask('tools/list')).tools;
  }

  /**
   * Calls one tool. Fails with what the tool says when it refuses.
   * @param {string} name
   * @param {object} [args]
   * @returns {Promise<any>} its structured result
   */
  async call(name, args = {}) {
    const result = await this.ask('tools/call', { name, arguments: args });
    if (result.isError) throw new Error(`${name} failed: ${result.content?.[0]?.text}`);
    return result.structuredContent;
  }

  /**
   * Closes its input, as Claude Code does, and waits until it has saved everything and is gone. One that does
   * not end in time is killed, and this fails.
   * @param {number} [within] milliseconds
   */
  async stop(within = TO_END) {
    this.child.stdin.end();
    let late = false;
    const timer = setTimeout(() => {
      late = true;
      this.child.kill('SIGKILL');
    }, within);
    await this.gone;
    clearTimeout(timer);
    if (late) throw new Error('The engine did not end after its input was closed.');
  }

  /** Ends it as a crash does, with nothing saved, and waits until it is gone. */
  async crash() {
    this.child.kill('SIGKILL');
    await this.gone;
  }
}
