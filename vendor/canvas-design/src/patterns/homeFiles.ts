// What the page of all files is told about: the files, their kinds, and those that were deleted.
import type { ReactNode } from 'react';

/** What can be done with a file, of which `place` is to place a live block of it in another file. */
export type FileAct = 'rename' | 'copy' | 'delete' | 'place';

/** A kind of file, with the words people use for it. */
export interface FileKind {
  /** What names it in `HomeFile.kind` and in the page's address, such as `deck`. */
  id: string;
  /** The word for one: "deck". */
  one: string;
  /** The word for several: "decks". */
  many: string;
  /** Its picture, 16 to 24px: in the list of kinds, and on a file that has no picture of its own. */
  icon?: ReactNode;
  /** All of its picture shows on a card, as of a film, and not the beginning, as of a page. */
  whole?: boolean;
  /** Whether a new one can be made now. */
  make?: boolean;
  /** Whether one can hold live blocks of other files. */
  holds?: boolean;
  /** The files of another program that one can be made of. */
  brings?: Brings;
}

/** Files of another program that a canvas opens as its own. */
export interface Brings {
  /** What one is called, with its article: "an Excel file". */
  one: string;
  /** What their names end in, in lower case: ".xlsx". */
  endings: string[];
  /** The most bytes of one. */
  largest?: number;
}

export interface HomeFile {
  /** Its path in the project. With its kind it names the file, as one folder can hold two kinds. */
  path: string;
  title: string;
  /** It has no title of its own, and `title` is its name on disk. */
  untitled?: boolean;
  /** Its size in the content's own words and when it changed: "7 slides, changed 5 min ago". */
  about: string;
  /** When it changed, in milliseconds since 1970. A search inside files is done again after that. */
  changed?: number;
  /** Where it opens. Without one it is listed by name, with what to say to Claude to open it. */
  href?: string;
  /** The address of its picture, a new one each time the file changes. */
  picture?: string;
  /** The address of its picture in the dark theme, where that is another one. */
  darkPicture?: string;
  /** The `id` of its kind, where the page has several. */
  kind?: string;
  /** Other words it can be searched by, beside its title and path. */
  words?: string[];
  /** When a person last opened it, in milliseconds since 1970. Those are offered first in a search. */
  opened?: number;
  /** What in it waits for the person: suggestions of Claude's, and threads where it had the last word. */
  waiting?: { suggestions?: number; answers?: number };
  /** Why it cannot be opened, in plain sentences. */
  problem?: string;
  /** What to say to Claude, who can repair it, or open it where it has no `href`. */
  ask?: string;
  /** What can be done with it. Left out, it is everything that the page can do. */
  can?: FileAct[];
  /**
   * The line it is behind, for files that would only be in the way: "Other Markdown files". All with the
   * same line are together, and a search finds them too.
   */
  aside?: string;
  /** Nobody made it to be read here, and it cannot be opened here either. A project with only such files is new. */
  unmade?: boolean;
}

/** Why something failed where the canvas does not answer. It is no longer said once that answers again. */
export class Away extends Error {}

/** Brings a deleted file back, and can answer with the path it has then. */
export type Back = () => Promise<string | void>;

/** A file that was deleted and can be put back. */
export interface DeletedFile {
  id: string;
  path: string;
  title: string;
  kind?: string;
  /** When it was deleted: "5 min ago". */
  when: string;
  /** It was never committed, so nothing but this list has it. */
  uncommitted?: boolean;
}

/** Which kind a file of another program is opened as, or why it is not. */
export function takerOf(
  { name, size }: { name: string; size: number },
  kinds: FileKind[],
): { kind: FileKind } | { why: string } {
  const takers = kinds.filter((k) => k.brings);
  const kind = takers.find((k) =>
    k.brings!.endings.some((end) => name.toLowerCase().endsWith(end)),
  );
  if (!kind) {
    const all = takers.map(({ brings }) => `${brings!.one} (${brings!.endings.join(', ')})`);
    return { why: `“${name}” was not opened. This page opens ${all.join(' or ')}.` };
  }
  const { largest } = kind.brings!;
  return largest && size > largest
    ? { why: `“${name}” was not opened. It is larger than ${Math.floor(largest / 2 ** 20)} MB.` }
    : { kind };
}

/** What names a file on the page. */
export const keyOf = ({ kind = '', path }: { kind?: string; path: string }) => `${kind}:${path}`;

export const capital = (word: string) => word.charAt(0).toUpperCase() + word.slice(1);

/** The most letters of a title in a sentence. */
const LONG = 48;

/** What to call a file in a sentence. */
export const called = ({ title, path }: { title: string; path: string }) => {
  const letters = [...(title || path)];
  const cut = letters.length > LONG;
  return `“${cut ? `${letters.slice(0, LONG).join('').trimEnd()}…` : letters.join('')}”`;
};

const count = (n: number | undefined, one: string) =>
  n ? `${n.toLocaleString('en')} ${one}${n === 1 ? '' : 's'}` : '';

/** "2 suggestions and 1 answer", or nothing. */
export const waitingWords = ({ suggestions, answers }: NonNullable<HomeFile['waiting']>) =>
  [count(suggestions, 'suggestion'), count(answers, 'answer')].filter(Boolean).join(' and ');
