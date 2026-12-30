// What the engine answers about the files of the project, and how the page says it.
import type { Ask } from './AskClaude';
import type { Brings, DeletedFile, FileAct, FileKind, HomeFile } from './homeFiles';
import { capital } from './homeFiles';

/** `GET /api/home/files`. */
export interface Listing {
  kinds: ListedKind[];
  /** The last changed first. */
  files: ListedFile[];
  deleted: ListedDeleted[];
  /** What was asked of Claude here, the last first. */
  asks?: Ask[];
  /** Some titles are still being read. */
  unfinished?: boolean;
}

export interface ListedKind {
  kind: string;
  one: string;
  many: string;
  /** The plugin that opens it, such as `deck-canvas`. */
  canvas: string;
  /**
   * Whether that runs at this address (`here`), does so but cannot rename, copy or delete (`older`), runs
   * at an address of its own (`elsewhere`), or does not run.
   */
  state: 'here' | 'older' | 'elsewhere' | 'stopped';
  canBegin?: boolean;
  canHold?: boolean;
  brings?: Brings;
}

export interface ListedFile {
  kind: string;
  path: string;
  title: string;
  /** The title is its name on disk, as it has none. */
  untitled?: boolean;
  /** "7 slides". */
  size?: string;
  /** In milliseconds since 1970, as every time here. */
  changed: number;
  href?: string;
  cover?: string;
  coverDark?: string;
  problem?: string;
  ask?: string;
  can?: FileAct[];
  /** Markdown that nobody opened in its canvas. */
  unopened?: boolean;
  words?: string[];
  /** When a person last opened it. */
  opened?: number;
  waiting?: HomeFile['waiting'];
}

export interface ListedDeleted {
  id: string;
  kind: string;
  path: string;
  title: string;
  at: number;
  uncommitted?: boolean;
}

/** "just now", "5 min ago", "3 h ago", or the date, with the year where it is another one. */
export function ago(then: number, now: number): string {
  const min = Math.floor((now - then) / 60_000);
  if (min < 1) return 'just now';
  if (min < 60) return `${min} min ago`;
  if (min < 24 * 60) return `${Math.floor(min / 60)} h ago`;
  const year = new Date(then).getFullYear() === new Date(now).getFullYear() ? undefined : 'numeric';
  return new Date(then).toLocaleDateString(undefined, { month: 'short', day: 'numeric', year });
}

export const kindsOf = ({ kinds }: Listing, icons: Record<string, FileKind['icon']>): FileKind[] =>
  kinds.map(({ kind, one, many, canBegin, canHold, brings }) => ({
    id: kind,
    one,
    many,
    icon: icons[kind] ?? icons.file,
    whole: kind === 'motion',
    make: !!canBegin,
    holds: !!canHold,
    brings,
  }));

/** The line that a file is behind, or none where it has a card. */
function asideOf(file: ListedFile, kind: ListedKind | undefined): string | undefined {
  const stopped = kind?.state === 'stopped';
  if (file.unopened) return `Other Markdown files${stopped ? `, which need ${kind.canvas}` : ''}`;
  if (stopped) return `${capital(kind.many)} that need ${kind.canvas}`;
  return undefined;
}

export function filesOf({ files, kinds }: Listing, now: number): HomeFile[] {
  const byId = new Map(kinds.map((k) => [k.kind, k]));
  return files.map((file) => {
    const { kind, path, size, changed, cover, coverDark, href, problem, words, opened, waiting } =
      file;
    const of = byId.get(kind);
    const needs = of?.state === 'stopped' && `needs ${of.canvas}`;
    const open = `Please open the ${of?.one ?? 'file'} \`${path}\`.`;
    const ask =
      file.ask ??
      (href || problem
        ? undefined
        : // Its plugin may not be here at all.
          of?.state === 'stopped'
          ? `${open} It needs the ${of.canvas} plugin, so tell me how to add that if it is not here.`
          : open);
    return {
      kind,
      path,
      title: file.title.trim() || path,
      untitled: file.untitled || !file.title.trim() || undefined,
      changed,
      about: [size, needs || `changed ${ago(changed, now)}`].filter(Boolean).join(', '),
      href,
      picture: cover,
      darkPicture: coverDark,
      problem,
      ask,
      can: file.can ?? [],
      words,
      opened,
      waiting,
      aside: asideOf(file, of),
      unmade: (file.unopened && of?.state === 'stopped') || undefined,
    };
  });
}

export const deletedOf = ({ deleted }: Listing, now: number): DeletedFile[] =>
  deleted.map(({ at, title, ...rest }) => ({
    ...rest,
    title: title.trim() || rest.path,
    when: ago(at, now),
  }));

/** Whether something is to be heard from Claude soon, and the page is worth reading again. */
export const awaits = ({ asks = [] }: Listing) =>
  asks.some(({ state, there }) => state === 'waiting' || (state === 'seen' && !there));
