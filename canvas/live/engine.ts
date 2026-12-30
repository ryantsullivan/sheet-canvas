// A real sheet-canvas engine for end-to-end tests: started over stdio the way Claude Code starts it,
// on a copy of a workbook in a fresh project folder, serving the built page from canvas/dist.
import { spawn, type ChildProcess } from 'node:child_process';
import { cpSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { Engine as Program } from '../../vendor/canvas-design/plugin/engine-client.mjs';

export const repo = join(dirname(fileURLToPath(import.meta.url)), '../..');

/** `cargo build -p sheet-canvas` builds this binary (`[[bin]]` in crates/sheet-canvas). */
export const binary =
  process.env.SHEET_CANVAS_ENGINE ?? join(repo, 'target/debug/sheet-canvas-engine');

/** A fresh project folder with a copy of `book` (a folder under the repo). */
export function project(book: string, as = book.split('/').at(-1)!): string {
  const root = mkdtempSync(join(tmpdir(), 'sheet-live-'));
  cpSync(join(repo, book), join(root, as), { recursive: true });
  return root;
}

export class Engine extends Program {
  /** Start an engine on a project holding a copy of `book` (a folder under the repo). */
  static async start(book: string, as = book.split('/').at(-1)!): Promise<Engine> {
    return Engine.join(project(book, as));
  }

  /** Start an engine on a project that is already there. */
  static async join(root: string, capabilities: object = {}): Promise<Engine> {
    const web = process.env.SHEET_CANVAS_WEB ?? join(repo, 'canvas/dist');
    return Engine.open(root, binary, web, capabilities);
  }

  /**
   * Start another canvas's engine on a project: the shared engine's smallest canvas, with a page
   * that only has a title. `cargo build -p sheet-canvas --example notes-engine` builds it. Name the
   * engine of a real canvas in `NEIGHBOUR_ENGINE`, and its built page in `NEIGHBOUR_WEB`, to test
   * beside that one.
   */
  static async neighbour(root: string): Promise<Engine> {
    let web = process.env.NEIGHBOUR_WEB;
    if (!web) {
      web = join(root, '.neighbour');
      mkdirSync(web);
      writeFileSync(join(web, 'index.html'), '<!doctype html><title>Another canvas</title>');
    }
    const binary = process.env.NEIGHBOUR_ENGINE ?? join(repo, 'target/debug/examples/notes-engine');
    return Engine.open(root, binary, web);
  }

  private static async open(
    root: string,
    binary: string,
    web: string,
    capabilities: object = {},
  ): Promise<Engine> {
    const engine = new Engine(binary, root, { web });
    await engine.start(capabilities);
    return engine;
  }

  /** Call one tool and return its structured result. */
  tool<T = Record<string, unknown>>(name: string, args: object): Promise<T> {
    return this.call(name, args) as Promise<T>;
  }

  /** The hooks that were started for it. */
  readonly hooks = new Set<ChildProcess>();

  /**
   * Stop the engine, and take its project away once it has written what it had. A listener waits for as
   * long as its Claude runs, which is this process here, so it would be heard by the tests after this one.
   */
  override async stop() {
    const ended = [...this.hooks].map((run) => new Promise((done) => run.once('close', done)));
    for (const run of this.hooks) run.kill();
    await Promise.all(ended);
    this.child.kill();
    await this.gone;
    rmSync(this.root, { recursive: true, force: true });
  }
}

/** Start a hook. This process stands for Claude, since it started the engine too. */
export const hook = (engine: Engine, event: string, input: object = {}) => {
  const env: NodeJS.ProcessEnv = {
    ...process.env,
    SHEET_CANVAS_ROOT: engine.root,
    CLAUDE_CODE_ENTRYPOINT: 'cli',
  };
  delete env.CLAUDE_PID;
  const run = spawn(binary, ['hook', event], { env });
  engine.hooks.add(run);
  run.once('close', () => engine.hooks.delete(run));
  let text = '';
  run.stderr.on('data', (more) => (text += String(more)));
  run.stdout.on('data', (more) => (text += String(more)));
  run.stdin.end(JSON.stringify({ session_id: 'one', ...input }));
  const ended = new Promise<{ code: number | null; text: string }>((done) =>
    run.on('close', (code) => done({ code, text })),
  );
  return ended;
};
