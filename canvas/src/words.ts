// Words that are typed but in no document yet: what is in an open cell, and a comment that was not sent.
// And edits that the engine did not get, because it was away until the page closed.
// The browser keeps them for each workbook, so that they are there again when the page opens the next time.
import { createContext, use } from 'react';
import type { Draft } from './review/ReviewPanel';
import type { Walked } from './walk';

/** What is typed in a cell that is still open. */
export interface OpenCell {
  sheet: string;
  row: number;
  col: number;
  text: string;
}

export interface Words {
  cell?: OpenCell;
  /** Which comment is being written. Its words are in `written`, under `new`. */
  draft?: Draft;
  /** Whether the ways to begin were closed. */
  begun?: boolean;
  /** How far the last walkthrough of Claude's was followed. */
  walked?: Walked;
  /** The words of comments, by the thread they answer. */
  written?: Record<string, string>;
}

const SAVED = 'sheet-canvas:words:';

export class Keeper {
  private readonly key: string;
  private words: Words;

  constructor(workbook: string) {
    this.key = SAVED + workbook;
    this.words = this.read();
  }

  private read(): Words {
    try {
      const saved: unknown = JSON.parse(localStorage.getItem(this.key) ?? '{}');
      return saved && typeof saved === 'object' ? saved : {};
    } catch {
      // Without storage, words last as long as the page.
      return {};
    }
  }

  get<K extends keyof Words>(what: K): Words[K] {
    return this.words[what];
  }

  /** Without a value it is forgotten. */
  set<K extends keyof Words>(what: K, value: Words[K]): void {
    const { [what]: _, ...others } = this.words;
    this.words = value === undefined ? others : { ...others, [what]: value };
    try {
      if (Object.keys(this.words).length)
        localStorage.setItem(this.key, JSON.stringify(this.words));
      else localStorage.removeItem(this.key);
    } catch {
      // As above.
    }
  }

  written(where: string): string {
    return this.words.written?.[where] ?? '';
  }

  write(where: string, text: string): void {
    const { [where]: _, ...others } = this.words.written ?? {};
    const written = text.trim() ? { ...others, [where]: text } : others;
    this.set('written', Object.keys(written).length ? written : undefined);
  }
}

const UNSENT = 'sheet-canvas:unsent:';

/** The edits that the engine does not have, each page's its own. */
export class Unsent {
  private readonly prefix: string;
  private readonly own: string;

  constructor(workbook: string) {
    this.prefix = `${UNSENT}${workbook}:`;
    this.own = this.prefix + crypto.randomUUID();
  }

  /** Without edits, nothing is kept. `time` is how long they count, in milliseconds. */
  keep(edits: unknown[], time?: number): void {
    try {
      // Edits that the storage has no room for must not leave older ones in their place.
      localStorage.removeItem(this.own);
      const until = time && Date.now() + time;
      if (edits.length) localStorage.setItem(this.own, JSON.stringify({ edits, until }));
    } catch {
      // The browser asks before the page closes, as it does anyway.
    }
  }

  /** What pages kept that are closed by now, or that do it again themselves, which does no harm. */
  others(): { edits: unknown[]; forget: () => void }[] {
    try {
      return Object.keys(localStorage)
        .filter((key) => key.startsWith(this.prefix) && key !== this.own)
        .map((key) => {
          const { edits, until } = JSON.parse(localStorage.getItem(key) ?? '{}') as {
            edits?: unknown;
            until?: number;
          };
          return {
            edits: Array.isArray(edits) && Date.now() < (until ?? Infinity) ? edits : [],
            forget: () => localStorage.removeItem(key),
          };
        });
    } catch {
      return [];
    }
  }
}

export const KeeperContext = createContext<Keeper | undefined>(undefined);
export const useKeeper = (): Keeper | undefined => use(KeeperContext);
