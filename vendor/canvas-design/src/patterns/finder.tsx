// Finding a file of the project from any page of a canvas: by its title, by what is written in it, and
// those that were opened last. The engine that has the project's address answers.
import { useEffect, useRef, useState, type ReactNode } from 'react';
import { Clapperboard, Files, FileText, Frame, Presentation, StickyNote, Table } from '../icons';
import { matching } from '../matching';
import { keyOf, type FileKind, type HomeFile } from './homeFiles';
import { filesOf, kindsOf, type Listing } from './listed';

/** By the id of a kind. One that is not here has the icon of any file. */
export const KIND_ICONS: Record<string, ReactNode> = {
  doc: <FileText aria-hidden="true" />,
  deck: <Presentation aria-hidden="true" />,
  sheet: <Table aria-hidden="true" />,
  design: <Frame aria-hidden="true" />,
  board: <StickyNote aria-hidden="true" />,
  motion: <Clapperboard aria-hidden="true" />,
  file: <Files aria-hidden="true" />,
};

/** A place in a file where the words are. */
export interface FoundPlace {
  /** What people call it: "slide 4". Empty for the start of the file. */
  words: string;
  /** The text around the words. Every second part, from the second on, is one of the words. */
  parts: string[];
  href: string;
}

export interface FoundFile {
  kind: string;
  path: string;
  title: string;
  places: FoundPlace[];
  /** How many more places of it have the words. */
  more: number;
}

/** `GET /api/home/find`. */
export interface Found {
  /** The nearest first. */
  files: FoundFile[];
  /** How many more files have the words. */
  more: number;
  /** Some files are still being read, so asking again soon finds more. */
  unfinished: boolean;
  /** How many files were not looked into, as the project has too much text. */
  leftOut: number;
  /** The kinds whose files were not looked into, as their canvas does not answer. */
  without: string[];
}

/** Looks for words inside the files, of one kind where that is given. */
export type FindInside = (typed: string, kind: string, signal: AbortSignal) => Promise<Found>;

/** What can find the files of a project. */
export interface FileFinder {
  /** Every file, with the kinds there are. */
  list: () => Promise<{
    files: HomeFile[];
    kinds: FileKind[];
    /** Some have the name on disk as their title until they are read, so asking again soon says more. */
    unfinished?: boolean;
  }>;
  inside: FindInside;
  /** Goes to a file, where that takes more than following its address. */
  open?: (href: string) => void;
}

async function ask<T>(where: string, signal?: AbortSignal): Promise<T> {
  const response = await fetch(`/api/home/${where}`, { signal });
  // An older engine answers with its page.
  const json = response.headers.get('content-type')?.startsWith('application/json');
  if (!response.ok || !json) throw new Error('The files of the project cannot be listed here.');
  return (await response.json()) as T;
}

/** The files of the project that a page of a canvas belongs to. */
export const projectFiles: FileFinder = {
  list: async () => {
    const listing = await ask<Listing>('files');
    return {
      files: filesOf(listing, Date.now()),
      kinds: kindsOf(listing, KIND_ICONS),
      unfinished: listing.unfinished,
    };
  },
  inside: async (typed, kind, signal) => {
    const query = new URLSearchParams({ q: typed, ...(kind && { kind }) });
    const found = await ask<Found>(`find?${query}`, signal);
    const words = `words=${encodeURIComponent(typed)}`;
    // The page that opens can then go to the words themselves.
    const at = (place: FoundPlace) => ({ ...place, href: `${place.href}&${words}` });
    return { ...found, files: found.files.map((f) => ({ ...f, places: f.places.map(at) })) };
  },
};

/** The files opened last, the last first. */
export const openedLast = (files: HomeFile[], most: number): HomeFile[] =>
  files
    .filter((f) => f.opened && f.href && !f.problem)
    .sort((a, b) => b.opened! - a.opened!)
    .slice(0, most);

/** How well a file fits what was typed, by its title, its path, its kind and its other words. */
export const fitOf = (file: HomeFile, typed: string, kind?: FileKind): number =>
  matching(file.title, typed, [
    file.path,
    ...(kind ? [kind.one, kind.many] : []),
    ...(file.words ?? []),
  ]);

/** Whether an address is of the file that this page shows. */
export function isHere(href: string): boolean {
  const to = new URL(href, location.href);
  const here = new URL(location.href);
  // Some canvases write `doc:plan.md` as `plan.md` in their address.
  const path = (value: string | null) => value?.replace(/^[a-z]+:/, '');
  // A canvas with two kinds of file shows both at either address, and then the name says which kind.
  const names = [...to.searchParams].filter(([name]) => name !== 'at' && name !== 'words');
  const named = names.some(
    ([name, value]) => /^[a-z]+:/.test(value) && here.searchParams.get(name) === value,
  );
  return (
    (to.pathname === here.pathname || named) &&
    names.length > 0 &&
    names.every(([name, value]) => path(here.searchParams.get(name)) === path(value))
  );
}

/** What changes when a search inside these files can find something else. */
export const versionOf = (files: HomeFile[]): string =>
  files.map((f) => `${keyOf(f)} ${f.changed ?? ''} ${f.href ? '' : '-'}${f.title}`).join('\n');

/** How long to wait for the next letter, and before asking again where files are still being read. */
const PAUSE = 150;
const AGAIN = 400;
/** How long before a search that failed is tried again. */
const RETRY = 5000;

/** One letter is too little to look for, but not where a word can be one sign (`Words::of` in the engine). */
const isShort = (text: string) =>
  (text.match(/[\p{L}\p{N}%]/gu)?.length ?? 0) < 2 &&
  !/[\u0e00-\u0eff\u3040-\u30ff\u3400-\u9fff\uf900-\ufaff]/.test(text);

/**
 * What is inside the files for what was typed. `found` stays that of the letters before while the next
 * answer is on its way, which `stale` says. `busy` says that more can come, also for the same words.
 * Without anything to look for it is null, and `short` says that it takes another letter. When `version`
 * changes it looks again.
 */
export function useInside(
  find: FindInside | undefined,
  typed: string,
  kind = '',
  version = '',
): { found: Found | null; stale: boolean; busy: boolean; failed: boolean; short: boolean } {
  const [state, setState] = useState<{ found: Found | null; of: string; failed: boolean }>({
    found: null,
    of: '',
    failed: false,
  });
  const latest = useRef(find);
  latest.current = find;
  const text = typed.trim();
  const short = !!find && text !== '' && isShort(text);
  const on = !!find && text !== '' && !short;
  const wanted = `${kind}:${text}`;
  useEffect(() => {
    if (!on) return setState({ found: null, of: '', failed: false });
    const stop = new AbortController();
    let timer: ReturnType<typeof setTimeout>;
    const look = async () => {
      try {
        const found = await latest.current!(text, kind, stop.signal);
        if (stop.signal.aborted) return;
        setState({ found, of: wanted, failed: false });
        if (found.unfinished) timer = setTimeout(() => void look(), AGAIN);
      } catch {
        if (stop.signal.aborted) return;
        setState({ found: null, of: wanted, failed: true });
        timer = setTimeout(() => void look(), RETRY);
      }
    };
    timer = setTimeout(() => void look(), PAUSE);
    return () => {
      stop.abort();
      clearTimeout(timer);
    };
  }, [on, text, kind, wanted, version]);
  return {
    found: on ? state.found : null,
    stale: on && state.of !== wanted,
    busy: on && (state.of !== wanted || !!state.found?.unfinished),
    failed: on && state.failed,
    short,
  };
}

/** Text with the words that were looked for marked. */
export function Marked({ parts }: { parts: string[] }) {
  return parts.map((part, i) => (i % 2 ? <mark key={i}>{part}</mark> : part));
}
