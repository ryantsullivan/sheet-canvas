// An open workbook: the page's own copy, calculated here, and its WebSocket to the engine
// (`/ws?doc=sheet:<path>`, the y-websocket protocol).
//
// The module holds the workbook. The Y.Doc here only carries updates between it and the server.
// After a lost connection both start again from the server's document: a restarted engine builds it
// from disk with new client ids, so merging the page's old history could bring back what is gone. That
// goes for a document that had arrived only in part as well.
import { THE_AI, THE_AI_FIRST } from '@canvas/design';
import * as Y from 'yjs';
import { WebsocketProvider } from 'y-websocket';
import { NEUTRAL_LOOK, cellName, rangeName, type Range, type SheetEdit } from '@sheet-canvas/grid';
import type { SheetLook, SheetSource } from '@sheet-canvas/grid';
import type {
  Answers,
  Outcome,
  ScenarioSource,
  ScenarioTable,
  TableRow,
} from '../scenarios/source';
import type {
  Impact,
  Pick as Picked,
  Pin,
  ReviewSource,
  ReviewState,
  Settled,
  SuggestedCell,
  Thread,
} from '../review/source';
import type { CheckSource } from '../check';
import type {
  ClaudeAtWork,
  ClaudeUndone,
  Place,
  SheetsEdit,
  WorkbookSource,
  WorkbookState,
} from '../workbook';
import type { ExplainSource, Explanation } from '../explain';
import { askForDraft, expectDraft, type DraftAsk } from './drafts';
import { describe, exportFile, leftBehind, mistake, repair } from './books';
import { LiveDashboard, answerOf, chartsOf, type Book } from './LiveDashboard';
import { LiveSheet } from './LiveSheet';
import { DECIMAL_COMMA } from '../numbers';
import { many } from '../review/words';
import { NO_WALKS } from '../walk';
import { Keeper, Unsent } from '../words';
import { Mine } from './me';
import {
  Refused,
  Stopped,
  start,
  type BookAnswer,
  type OpenRequest,
  type Spares,
  type Workbook,
  type LeftOut,
} from './module';

/** The longest wait before the page tries to connect again. */
const MAX_WAIT = 4000;

/** Whether a document has any change, even one that waits for others before it. */
const hasAny = (doc: Y.Doc): boolean =>
  Y.encodeStateAsUpdate(doc).length > Y.encodeStateAsUpdate(new Y.Doc()).length;

/** How often the module may stop before the page gives up on it. */
const MOST_STOPS = 5;
const NOT_DONE = 'That stopped the calculation in this page, so it was not done.';

const LEFT = {
  some: `Part of ${THE_AI}’s change was changed since, so that part was left as it is.`,
  all: `${THE_AI_FIRST}’s change was changed since, so it was left as it is.`,
};

/** How often `NOW` and `TODAY` move on. */
const CLOCK = 30_000;
/** How long the page says why an edit was refused. */
const REFUSED = 10_000;

/** A kit as `crates/sheet-kit` writes it, as far as the page reads it. */
interface Kit extends SheetLook {
  formats: Record<string, string>;
}

/** Whether a date is typed with its day before its month, as the person's own settings have it. */
export function dayFirst(locale?: string): boolean {
  const parts = new Intl.DateTimeFormat(locale).formatToParts(new Date(2027, 10, 22));
  const at = (type: string) => parts.findIndex((part) => part.type === type);
  return at('day') < at('month');
}

/** What a suggestion does that the calculation cannot get through. It can still be rejected. */
const TOO_MUCH: Impact = {
  watched: [],
  of: 0,
  outputs: [],
  results: { first: [], count: 0 },
  checks: { first: [], count: 0 },
  errors: { first: [], count: 0 },
  problem: 'The calculation stops with this suggestion.',
  takes: 0,
  stay: [],
};

/** How long after an edit without a connection the browser keeps it. */
const KEEP = 500;
/** How long an edit is kept that the engine may have saved. Later, someone can have taken it back since. */
const UNSURE = 24 * 60 * 60 * 1_000;
/** How long after a copy could not be made the next one is tried. */
const LATER = 1_000;
/** How long what stopped a copy is left alone. */
const AGAIN = 60_000;

const timezone = () => Intl.DateTimeFormat().resolvedOptions().timeZone;

/** How long it says what was left out, which the person did a while ago. */
const READ = 20_000;
const DROPPED =
  'What you did while the canvas was stopped could not be kept. The workbook is as it was before.';

/** What of the person's work without a connection was not done again. */
function leftOut({ cells, others, unplaced }: LeftOut): string {
  const first = cells.slice(0, 3).join(', ');
  const more = cells.length - 3;
  const what = [
    ...(first ? [more > 0 ? `${first} and ${many(more, 'more cell')}` : first] : []),
    ...(others ? [first ? 'something else' : 'something'] : []),
  ].join(', and ');
  const gone = `${many(unplaced, 'cell')} that you typed in rows or columns you added`;
  if (!what) return `Someone changed the rows or columns of a sheet while the canvas was stopped. ${gone} had no place any more.`; // prettier-ignore
  const also = unplaced ? ` So ${unplaced === 1 ? 'was' : 'were'} ${gone}.` : '';
  return `Someone changed ${what} while the canvas was stopped. Their change stays, and yours was left out.${also}`;
}

interface Said {
  thread: string;
  /** The new comment, when there is one. */
  comment: string | null;
}

/** Who writes a comment, and when: the module has no clock that a file could go by. */
const person = (name: string) => ({
  name,
  now: new Date().toISOString().replace(/\.\d+Z$/, 'Z'),
  chance: crypto.getRandomValues(new Uint32Array(1))[0]!,
});

/** What the engine says of Claude's place, or null when it does not read. */
export function claudeIn(states: Iterable<Record<string, unknown>>): ClaudeAtWork | null {
  for (const { claude } of states) {
    if (!claude || typeof claude !== 'object') continue;
    const { status, sheet, range } = claude as Record<string, unknown>;
    const { top, left, bottom, right } = (range ?? {}) as Record<keyof Range, unknown>;
    const whole = [top, left, bottom, right].every(Number.isInteger);
    return {
      ...(typeof status === 'string' && { status }),
      ...(typeof sheet === 'string' && { sheet }),
      ...(whole && { range: { top, left, bottom, right } as Range }),
    };
  }
  return null;
}

/** Whether Claude hears what is asked on the page, and the threads that it has read. */
function hearingIn(
  states: Iterable<Record<string, unknown>>,
): Pick<WorkbookState, 'hears' | 'seen'> {
  for (const { hears, seen } of states)
    if (typeof hears === 'boolean')
      return {
        hears,
        seen: Array.isArray(seen) ? seen.filter((id) => typeof id === 'string') : [],
      };
  return { hears: undefined, seen: undefined };
}

export class LiveWorkbook implements WorkbookSource {
  private readonly mine = new Mine();
  private book: Workbook;
  private doc!: Y.Doc;
  private provider!: WebsocketProvider;
  /** Whether `doc` holds what the server has. Until it does, `last` is what the server had. */
  private synced = false;
  private last: Uint8Array | null = null;
  /** What the person did since the connection went. */
  private unsent: Uint8Array[] = [];
  /** Keeps it in the browser too, for when the page closes before the engine is back. */
  private readonly kept: Unsent;
  private keeping: ReturnType<typeof setTimeout> | undefined;
  /** Whether some of that went with a module that stopped. */
  private dropped = false;
  readonly words: Keeper;
  readonly leftBehind = {
    read: () => leftBehind.read(this.path),
    forget: () => leftBehind.forget(this.path),
  };
  private readonly sheets = new Map<string, LiveSheet>();
  private readonly dashboards = new Map<string, LiveDashboard>();
  private readonly listeners = new Set<() => void>();
  private state: WorkbookState = {
    connection: 'connecting',
    ready: false,
    name: '',
    sheets: [],
    look: NEUTRAL_LOOK,
    notice: null,
    claude: null,
    canUndo: false,
    canRedo: false,
  };
  private kit: Kit | null = null;
  /** The name and version that `kit` was fetched for. */
  private kitFor: string | null = null;
  private kitNote: string | null = null;
  private place: (Place & { at: number }) | null = null;
  private calculate = true;
  /** How often the module has stopped, and whether even a new one does. */
  private stops = 0;
  /** A copy to try suggestions on. One that stops there takes nothing of the person's with it. */
  private trial: { book: Workbook; doc: Y.Doc; kit: Kit | null; has: Uint8Array } | null = null;
  private later: ReturnType<typeof setTimeout> | undefined;
  /** What stopped the copy, and when: that is not calculated again at each change. */
  private readonly stopping = new Map<string, number>();
  private dead = false;
  /** Connections in a row that broke before the whole workbook came. */
  private broken = 0;
  private again: ReturnType<typeof setTimeout> | undefined;
  private closed = false;
  private refusal: ReturnType<typeof setTimeout> | undefined;
  private readonly clock: ReturnType<typeof setInterval>;

  /** `path` is the workbook's folder in the project. */
  constructor(
    readonly path: string,
    private readonly spares: Spares,
    /** The person's name for others who read their comments. */
    private readonly name = 'Someone',
    /** Tells workbooks at the same path in other projects apart. */
    project = '',
  ) {
    this.words = new Keeper(path);
    this.kept = new Unsent(`${project}:${path}`);
    addEventListener('pagehide', this.keep);
    this.book = this.open();
    this.connect();
    this.clock = setInterval(() => {
      if (this.state.ready && this.ask('refresh', {}, false)) this.changed();
    }, CLOCK);
  }

  private open(): Workbook {
    const request: OpenRequest = {
      timezone: timezone(),
      year: new Date().getFullYear(),
      dayFirst: dayFirst(),
      decimalComma: DECIMAL_COMMA,
      chance: crypto.getRandomValues(new Uint32Array(1))[0]!,
      calculate: this.calculate,
    };
    return start(this.spares.take(), this.kit ? { ...request, kit: this.kit } : request);
  }

  private connect(): void {
    const doc = new Y.Doc();
    const base = `${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}`;
    // y-websocket builds `${server}/${room}?params`, so the room is the route.
    const provider = new WebsocketProvider(base, 'ws', doc, {
      params: { doc: `sheet:${this.path}` },
      maxBackoffTime: MAX_WAIT,
      disableBc: true,
      // The provider takes 30 seconds of silence for a lost connection, and an engine with nothing new
      // to say is silent. This asks it something.
      resyncInterval: 10_000,
    });
    this.doc = doc;
    this.provider = provider;
    const { awareness } = provider;
    awareness.setLocalState({ user: { name: 'You', kind: 'person' }, timezone: timezone() });
    this.sharePlace();
    awareness.on('change', () => {
      if (this.provider !== provider) return;
      const claude = claudeIn(awareness.getStates().values());
      const now = { claude, ...hearingIn(awareness.getStates().values()) };
      if (this.state.connection === 'offline') now.hears = false;
      const { hears, seen } = this.state;
      if (JSON.stringify(now) !== JSON.stringify({ claude: this.state.claude, hears, seen }))
        this.set(now);
    });
    let synced = false;
    provider.on('connection-close', () => {
      if (!synced && !this.state.ready && this.provider === provider) void this.explain();
    });
    provider.on('status', ({ status }: { status: string }) => {
      if (this.provider !== provider || status === 'connected') return;
      // Without anything of the server's in it, the same document can go on trying.
      if (!synced && !hasAny(doc)) return;
      // Show what there was, and start again on a fresh document.
      if (synced) {
        this.set({ connection: 'offline', claude: null, hears: false });
        this.last = Y.encodeStateAsUpdate(doc);
        this.synced = false;
        this.ask('lost', {}, null);
        this.keep();
      }
      provider.destroy();
      doc.destroy();
      if (this.closed) return;
      if (synced) return this.connect();
      // An engine that keeps breaking off is asked less and less often.
      this.broken++;
      this.again = setTimeout(() => this.connect(), Math.min(100 * 2 ** this.broken, MAX_WAIT));
    });
    provider.on('sync', (now: boolean) => {
      if (!now || synced || this.provider !== provider) return;
      synced = true;
      this.synced = true;
      this.broken = 0;
      this.last = null;
      const left = this.run((book) => book.restart(Y.encodeStateAsUpdate(doc)), null);
      for (const { edits, forget } of this.kept.others()) {
        const also = this.ask<LeftOut | null>('redoKept', { kept: edits }, null);
        // Work that stops the module would stop it each time the workbook opens, so it goes, and is said to.
        forget();
        if (!also) this.dropped = true;
        if (!left || !also) continue;
        left.cells.push(...also.cells.filter((cell) => !left.cells.includes(cell)));
        left.others ||= also.others;
        left.unplaced += also.unplaced;
      }
      this.flush();
      // Not before: when the module stops on the way, what it did not do again is lost, and is said so.
      this.unsent = [];
      clearTimeout(this.keeping);
      this.kept.keep([]);
      this.changed({ connection: 'connected', ready: true, problem: null, unsent: false });
      if (this.dropped) this.refuse(DROPPED, READ);
      else if (left && (left.cells.length || left.others || left.unplaced))
        this.refuse(leftOut(left), READ);
      this.dropped = false;
    });
    doc.on('update', (update: Uint8Array, origin: unknown) => {
      if (!synced || origin === this || this.provider !== provider) return;
      if (this.run((book) => book.receive(update), false)) this.changed();
      this.flush();
    });
  }

  /** Says why the engine does not open the workbook. The provider goes on trying. */
  private async explain(): Promise<void> {
    let problem: WorkbookState['problem'] = null;
    try {
      const book = await describe(this.path);
      if (!book) problem = { why: `There is no workbook at ${this.path} any more.` };
      else
        problem = {
          why: book.problem ? mistake(book.problem) : 'The canvas cannot tell why.',
          ask: repair(book),
        };
    } catch {
      // The engine does not answer at all.
    }
    if (!this.state.ready) this.set({ connection: 'offline', problem });
  }

  /** Gives the person's changes to the server. Without a connection the module does them again after it. */
  private flush(): void {
    for (;;) {
      const update = this.run((book) => book.send(), null);
      if (!update) return;
      if (this.synced) Y.applyUpdate(this.doc, update, this);
      else {
        this.unsent.push(update);
        clearTimeout(this.keeping);
        this.keeping = setTimeout(this.keep, KEEP);
        if (!this.state.unsent) this.set({ unsent: true });
      }
    }
  }

  /** Keeps what the engine does not have, for the next page. */
  private readonly keep = (): void => {
    if (this.synced) return;
    const isSure = this.unsent.length > 0;
    // Also what was sent just before the engine stopped, which it may not have saved.
    const edits = this.ask<unknown[]>(isSure ? 'unsent' : 'unsaved', {}, []);
    // A module that started again knows of none, and what is kept is all there is then.
    if (edits.length) this.kept.keep(edits, isSure ? undefined : UNSURE);
  };

  /** Asks the module. When it stops, a new one takes over with what the server knows. */
  private run<T>(work: (book: Workbook) => T, otherwise: T): T {
    if (this.dead) return otherwise;
    try {
      return work(this.book);
    } catch (e) {
      if (!(e instanceof Stopped)) throw e;
      this.recover();
      return otherwise;
    }
  }

  /**
   * The first time, the new module calculates too. After that it does not, so that a workbook that
   * breaks the calculation can still be read. A module that goes on stopping is left alone.
   */
  private recover(): void {
    this.stops++;
    this.dead = !this.restarted();
    // Whoever asked got no answer, so everything is read again, once they are done.
    queueMicrotask(() => {
      if (this.closed) return;
      if (this.dead) this.set({ notice: 'This page stopped. Reload it to go on.' });
      else this.changed();
    });
  }

  private restarted(): boolean {
    if (this.stops > MOST_STOPS) return false;
    const known = this.synced ? Y.encodeStateAsUpdate(this.doc) : this.last;
    // A new module shows what the server had, and can't tell what the person did since.
    this.dropped ||= this.unsent.length > 0;
    this.unsent = [];
    for (const calculate of this.calculate && this.stops === 1 ? [true, false] : [false]) {
      this.calculate = calculate;
      try {
        this.book = this.open();
        if (known) this.book.restart(known);
        // It has to know that nothing arrives, or it does only the last of the work again.
        if (known && !this.synced) this.book.ask('lost');
        return true;
      } catch (e) {
        if (!(e instanceof Stopped)) throw e;
      }
    }
    return false;
  }

  /** The copy to try things on, with what this workbook has now. Null when there is none yet. */
  private tried(): Workbook | null {
    // Without a connection the document may not be whole.
    if (!this.synced || this.dead) return null;
    const { doc, kit } = this;
    try {
      if (this.trial?.doc !== doc || this.trial.kit !== kit) {
        this.trial = null;
        if (!this.spares.hasExtra) return this.tryLater();
        const book = this.open();
        book.restart(Y.encodeStateAsUpdate(doc));
        this.trial = { book, doc, kit, has: Y.encodeStateVector(doc) };
      } else {
        this.trial.book.receive(Y.encodeStateAsUpdate(doc, this.trial.has));
        this.trial.has = Y.encodeStateVector(doc);
      }
      return this.trial.book;
    } catch (e) {
      if (!(e instanceof Stopped)) throw e;
      this.trial = null;
      return this.tryLater();
    }
  }

  /** Another instance takes a moment. Reading everything again then asks once more. */
  private tryLater(): null {
    this.later ??= setTimeout(() => {
      this.later = undefined;
      if (this.closed) return;
      if (this.spares.hasExtra) this.changed();
      else this.tryLater();
    }, LATER);
    return null;
  }

  /** What tells whether the same is asked again: what is picked, and what that changes. */
  private sameAs(picks: Picked[]): string {
    const open = this.state.review?.suggestions ?? [];
    const changes = open
      .filter((s) => picks.some((pick) => pick.id === s.id))
      .map((s) => s.changes);
    return JSON.stringify([picks, changes]);
  }

  private ask<T>(op: string, request: object, otherwise: T): T {
    return this.run((book) => book.ask<T>(op, request), otherwise);
  }

  /** Reads the workbook again after a change to it. */
  private changed(also: Partial<WorkbookState> = {}): void {
    const book = this.ask<BookAnswer | null>('workbook', {}, null);
    if (!book) return this.set(also);
    void this.fetchKit(book.kit);
    this.set({
      name: book.name || this.path.replace(/^.*\/|\.sheet$/g, ''),
      sheets: same(this.state.sheets, book.sheets),
      formats: same(this.state.formats, { ...this.kit?.formats, ...book.formats }),
      names: same(this.state.names ?? [], book.names),
      canUndo: book.canUndo,
      canRedo: book.canRedo,
      canUndoClaude: book.canUndoClaude,
      notice: this.notice(book.problem),
      review: this.reviewNow(),
      walks: same(this.state.walks ?? NO_WALKS, this.ask('walks', {}, NO_WALKS)),
      ...also,
    });
    this.at++;
    for (const listener of [...this.readers]) listener();
    const known = new Set(book.sheets.map((sheet) => sheet.id));
    for (const [id, sheet] of [...this.sheets]) {
      sheet.changed();
      if (!known.has(id)) this.sheets.delete(id);
    }
    for (const [id, dashboard] of [...this.dashboards]) {
      dashboard.changed();
      if (!known.has(id)) this.dashboards.delete(id);
    }
  }

  /** Shows the person's own comments as theirs. */
  private mark = (thread: Thread): Thread => ({
    ...thread,
    comments: thread.comments.map((said) =>
      this.mine.has(said.id) ? { ...said, author: { ...said.author, name: 'You' } } : said,
    ),
  });

  /** Numbers depend on the whole workbook, so its version is another one after every change. */
  private reviewNow(): ReviewState | undefined {
    const now = this.ask<Omit<ReviewState, 'version'> | null>('review', {}, null);
    if (!now) return this.state.review;
    const was = this.state.review;
    if (!now.suggestions.length) this.trial = null;
    return {
      version: (was?.version ?? 0) + 1,
      mode: now.mode,
      suggestions: same(was?.suggestions ?? [], now.suggestions),
      threads: same(was?.threads ?? [], now.threads.map(this.mark)),
    };
  }

  private notice(problem: string | null): string | null {
    if (!this.calculate)
      return 'This workbook cannot be calculated in this page, so its formulas show errors.';
    return problem ?? this.kitNote;
  }

  /** The kit is on the server's disk; the module and the grid draw with it. */
  private async fetchKit(kit: BookAnswer['kit']): Promise<void> {
    const asked = new URLSearchParams();
    if (kit?.name) asked.set('name', kit.name);
    if (kit?.version) asked.set('version', kit.version);
    const key = asked.toString();
    if (key === this.kitFor) return;
    this.kitFor = key;
    try {
      const response = await fetch(`/api/sheet/kit?${key}`, { cache: 'no-store' });
      if (!response.ok) throw new Error(String(response.status));
      const found = (await response.json()) as { kit: Kit; note: string | null };
      if (this.closed || key !== this.kitFor) return;
      this.kit = found.kit;
      this.kitNote = found.note;
      this.ask('kit', { kit: found.kit }, null);
      const { roles, failedCheck, font, colors } = found.kit;
      this.changed({
        look: { roles, ...(failedCheck && { failedCheck }), ...(font && { font }), ...(colors && { colors }) }, // prettier-ignore
      });
    } catch {
      // The neutral look stays, and the next change asks again.
      if (key === this.kitFor) this.kitFor = null;
    }
  }

  getState = (): WorkbookState => this.state;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => void this.listeners.delete(listener);
  };

  private set(change: Partial<WorkbookState>): void {
    this.state = {
      ...this.state,
      ...change,
      ...(this.dead && { connection: 'offline', stopped: true }),
    };
    for (const listener of [...this.listeners]) listener();
  }

  sheet = (id: string): SheetSource => {
    let sheet = this.sheets.get(id);
    if (!sheet) {
      sheet = new LiveSheet(id, {
        ask: (op, request, otherwise) => this.ask(op, request, otherwise),
        edit: (sheet, edits: SheetEdit[]) => !!this.act('apply', { sheet, edits }),
        undo: () => void this.undo(),
        redo: () => void this.redo(),
      });
      this.sheets.set(id, sheet);
    }
    return sheet;
  };

  private readonly asker: Pick<Book, 'ask'> = {
    ask: (op, request) => this.ask(op, request, null),
  };
  readonly charts = chartsOf(this.asker);

  private at = 0;
  private readonly readers = new Set<() => void>();
  /** What was explained since the last change, since each answer reads the whole workbook. */
  private explained = { at: 0, answers: new Map<string, Explanation>() };
  private readonly versions = {
    version: () => this.at,
    subscribe: (listener: () => void) => {
      this.readers.add(listener);
      return () => void this.readers.delete(listener);
    },
  };
  readonly checker: CheckSource = {
    ...this.versions,
    check: () => answerOf(this.asker, 'audit', {}),
  };
  readonly explainer: ExplainSource = {
    ...this.versions,
    explain: (cell, spot) => {
      if (this.explained.at !== this.at) this.explained = { at: this.at, answers: new Map() };
      const { answers } = this.explained;
      const key = JSON.stringify([cell, spot]);
      let answer = answers.get(key);
      if (!answer) {
        answer = answerOf<Explanation>(this.asker, 'explain', { cell, spot });
        answers.set(key, answer);
      }
      return answer;
    },
    typedOver: () => answerOf(this.asker, 'typedover', {}),
    figures: (sheet, tile, asked) => answerOf(this.asker, 'figures', { sheet, tile, asked }),
  };

  dashboard = (id: string): LiveDashboard => {
    let dashboard = this.dashboards.get(id);
    if (!dashboard) {
      dashboard = new LiveDashboard(id, {
        ask: (op, request) => this.ask(op, request, null),
        choose: (values, more) => void this.done('filter', { sheet: id, values, more }),
      });
      this.dashboards.set(id, dashboard);
    }
    return dashboard;
  };

  apply = (edit: SheetsEdit): boolean => !!this.act('arrange', { edit });
  applyTogether: WorkbookSource['applyTogether'] = (changes) =>
    void this.act('together', { changes });

  readonly scenarios: ScenarioSource = {
    table: (also) => this.ask<ScenarioTable | null>('scenarios', { also }, null),
    outcome: (id) => {
      try {
        return this.ask<Outcome | null>('outcome', { id }, null);
      } catch (e) {
        // It went away in the meantime, and the next change reads the table again.
        if (e instanceof Refused) return null;
        throw e;
      }
    },
    inputsIn: (sheet, ranges) =>
      this.orWhy(() => ({ keys: this.ask<string[]>('inputs', { sheet, ranges }, []) })),
    figure: (sheet, range) =>
      this.orWhy(() => {
        const row = this.ask<TableRow | null>('figure', { sheet, range }, null);
        return row ? { row } : { why: NOT_DONE };
      }),
    begin: (kind, job) => this.orWhy(() => this.ask<null>(kind, job, null)),
    step: <K extends keyof Answers>(kind: K) =>
      this.orWhy(() => {
        // Null says that there is more to do, so what stops has to say something else.
        const answer = this.ask<Answers[K] | null | undefined>('step', { job: kind }, undefined);
        if (answer === undefined) return { why: 'This could not be worked out.' };
        return answer && { answer };
      }),
    edit: (edit) => this.act('scenario', { edit }) !== null,
  };

  readonly review: ReviewSource = {
    at: (sheet, at) => this.ask<SuggestedCell[]>('suggested', { sheet, at }, []),
    impact: (picks) => {
      try {
        // A page that does not calculate says so, and has nothing that could stop.
        if (!this.calculate) return this.ask<Impact | null>('impact', { picks }, null);
        if (Date.now() - (this.stopping.get(this.sameAs(picks)) ?? 0) < AGAIN) return TOO_MUCH;
        const book = this.tried();
        if (!book) return null;
        return book.ask<Impact>('impact', { picks });
      } catch (e) {
        // One of them was settled in the meantime, and the next change asks again.
        if (e instanceof Refused) return null;
        if (!(e instanceof Stopped)) throw e;
        this.trial = null;
        this.stopping.set(this.sameAs(picks), Date.now());
        return TOO_MUCH;
      }
    },
    settle: (picks, take) => this.act<Settled>('settle', { picks, take })?.answer ?? null,
    pin: (on) => this.act<Pin[]>('pin', { on })?.answer ?? null,
    say: (say) => {
      const done = this.act<Said>('say', { say, by: person(this.name) })?.answer;
      if (done?.comment) {
        this.mine.add(done.comment);
        this.changed();
      }
      return done?.thread ?? null;
    },
    setMode: (mode) => void this.act('mode', { mode }),
  };

  private orWhy<T>(ask: () => T): T | { why: string } {
    try {
      return ask();
    } catch (e) {
      if (e instanceof Refused) return { why: e.message };
      throw e;
    }
  }

  /** Does one thing for the person. Null when it was not done, which the state then says. */
  private act<T>(op: string, request: object): { answer: T } | null {
    try {
      return { answer: this.done<T>(op, request) };
    } catch (e) {
      if (!(e instanceof Refused)) throw e;
      this.refuse(e.message);
      return null;
    }
  }

  /** As `act`, for what says itself why it was refused. */
  private done<T>(op: string, request: object): T {
    const { stops } = this;
    const answer = this.ask<T>(op, request, null as T);
    if (this.stops !== stops) throw new Refused(NOT_DONE);
    this.flush();
    this.changed({ refused: null });
    return answer;
  }

  private refuse(why: string, time = REFUSED): void {
    clearTimeout(this.refusal);
    this.set({ refused: why });
    this.refusal = setTimeout(() => this.set({ refused: null }), time);
  }

  private back(way: 'undo' | 'redo'): string | undefined {
    return this.turn<string>(way) ?? undefined;
  }
  /** What came of a step back or forth, or null when nothing did. */
  private turn<T>(way: string): T | null {
    const { stops } = this;
    const done = this.ask<T | null>(way, {}, null);
    if (this.stops !== stops) {
      this.refuse(NOT_DONE);
      return null;
    }
    this.flush();
    this.changed({ refused: null });
    return done;
  }
  undo = (): string | undefined => this.back('undo');
  redo = (): string | undefined => this.back('redo');
  undoClaude = (): ClaudeUndone | null => {
    const done = this.turn<ClaudeUndone>('undoclaude');
    if (done && done.left !== 'none') this.refuse(LEFT[done.left]);
    return done;
  };

  askForDraft = (ask: DraftAsk, say: (doing: string) => void) =>
    askForDraft({ path: this.path, title: this.state.name }, ask, say);

  expectDraft = () => expectDraft(this.path);

  exportFile = (stop: AbortSignal, dashboard?: string) =>
    exportFile(this.path, Y.encodeSnapshot(Y.snapshot(this.doc)), stop, dashboard);

  share = (place: Place): void => {
    this.place = { ...place, at: Date.now() };
    this.sharePlace();
  };

  /** For Claude's get_selection; the last range is the one that was selected last. */
  private sharePlace(): void {
    if (!this.place) return;
    const { sheet, at } = this.place;
    if ('tile' in this.place) {
      const { tile } = this.place;
      this.provider.awareness.setLocalStateField('selection', { sheet, tile, at });
      return;
    }
    const range = this.place.ranges.at(-1);
    if (!range) return;
    this.provider.awareness.setLocalStateField('selection', {
      sheet,
      // Whole columns too are written with both corners.
      range: rangeName(range, Infinity, Infinity),
      cell: cellName(this.place.cell),
      at,
    });
  }

  destroy(): void {
    this.closed = true;
    clearInterval(this.clock);
    clearTimeout(this.later);
    clearTimeout(this.again);
    clearTimeout(this.refusal);
    clearTimeout(this.keeping);
    removeEventListener('pagehide', this.keep);
    this.provider.destroy();
    this.doc.destroy();
  }
}

/** The value there was, when the new one says the same, so that what depends on it stays as it is. */
function same<T>(was: T, now: T): T {
  return JSON.stringify(was) === JSON.stringify(now) ? was : now;
}
