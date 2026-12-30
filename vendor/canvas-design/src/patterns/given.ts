// The files that a person gives Claude to work from as a new file begins.
import { THE_AI_FIRST } from '../ai';
import { called } from './homeFiles';

/** One of them: dropped or chosen, which has its bytes, or named, which is in the project already. */
export interface GivenFile {
  id: string;
  name: string;
  bytes?: File;
  /** Where it is in the project. That one is not copied. */
  path?: string;
  /** What to know about it before the start, such as that Claude Code cannot read its type. */
  note?: string;
}

/** The files, what to make of them, and whether the copies stay in the project. */
export interface Given {
  files: GivenFile[];
  text: string;
  keep: boolean;
}

/** A file of the project that was found by its name. */
export interface NamedFile {
  path: string;
  /** What people call it, where a canvas opens it: "deck". */
  kind?: string;
}

/** What the page can do with them. */
export interface GivingFiles {
  /**
   * Make a new file, store what Claude is to work from, ask for a first version, and open it. `say` is told
   * what is being done. It fails with a sentence for the person, and as `Halfway` once the file is made.
   * Asked again with the same title and kind, it goes on with that file, and only opens it where nothing
   * is given any more.
   */
  onStart: (
    title: string,
    kind: string,
    given: Given,
    say: (doing: string) => void,
  ) => Promise<void>;
  /** Files of the project by their names. `cut` says that not every folder was looked through. */
  onNamed: (words: string) => Promise<{ files: NamedFile[]; cut?: boolean }>;
}

/** The new file is there, and Claude was not asked. */
export class Halfway extends Error {
  readonly href: string;
  constructor(message: string, href: string) {
    super(message);
    this.href = href;
  }
}

export const NOTHING_GIVEN: Given = { files: [], text: '', keep: false };
/** What is asked where the person left the line empty. */
export const FIRST_VERSION = 'Write a first version from these files.';
/** As the engine has them (`given.rs`). */
export const LARGEST = 50 * 2 ** 20;
export const MOST = 20;
export const LONGEST_LINE = 2000;
export const TOO_MANY = `${THE_AI_FIRST} gets up to ${MOST} files at once, so not all were added.`;

const UNREAD =
  'Claude Code can’t read this type directly and may miss some of it. A PDF or a text file is safer.';
/** Types that it refuses by their names. Others are looked into. */
const REFUSED =
  /\.(docx?|xls[xmb]?|pptx?|od[tsp]|pages|numbers|key|zip|gz|tar|7z|rar|parquet|heic|heif|tiff?|bmp|psd|ai|sketch|fig|mp[34]|m4[av]|mov|avi|mkv|webm|wav|ogg|flac|exe|dll|dmg|iso|sqlite|db|ttf|otf|woff2?)$/i;
const READ = /\.(pdf|png|jpe?g|gif|webp|ipynb)$/i;

/** What to say about a file of the project, by its name. */
export const noteOnName = ({ path, kind }: NamedFile) =>
  !kind && REFUSED.test(path) ? UNREAD : undefined;

/** What to say about a file before Claude gets it, or nothing. */
export async function noteOn(file: File): Promise<string | undefined> {
  if (file.size === 0) return 'It is empty.';
  if (READ.test(file.name)) return undefined;
  if (REFUSED.test(file.name)) return UNREAD;
  try {
    // Text has no zero byte.
    const start = new Uint8Array(await file.slice(0, 8000).arrayBuffer());
    return start.includes(0) ? UNREAD : undefined;
  } catch {
    return undefined;
  }
}

let ids = 0;
const isSame = (a: File | undefined, b: File) =>
  a?.name === b.name && a.size === b.size && a.lastModified === b.lastModified;

/** Those that can be added to the ones that are there, and why others are not. */
export function sift(
  there: GivenFile[],
  files: File[],
  folders: string[] = [],
): { added: GivenFile[]; why: string | null } {
  const added: GivenFile[] = [];
  const why = folders.map((name) => `${said(name)} is a folder. Drop the files in it instead.`);
  let over = false;
  for (const bytes of files) {
    if ([...there, ...added].some((f) => isSame(f.bytes, bytes))) continue;
    if (bytes.size > LARGEST)
      why.push(`${said(bytes.name)} was not added. It is larger than ${LARGEST / 2 ** 20} MB.`);
    else if (there.length + added.length >= MOST) over = true;
    else added.push({ id: String(ids++), name: bytes.name, bytes });
  }
  if (over) why.push(TOO_MANY);
  return { added, why: why.join(' ') || null };
}

export const givenByName = (named: NamedFile): GivenFile => ({
  id: String(ids++),
  name: named.path,
  path: named.path,
  note: noteOnName(named),
});

const said = (name: string) => called({ title: name, path: '' });

/** Fails where a file was moved or deleted since it was chosen, before anything is made for it. */
export async function checkThere({ files }: Given): Promise<void> {
  for (const { name, bytes } of files) {
    try {
      await bytes?.slice(0, 1).arrayBuffer();
    } catch {
      throw new Error(`${said(name)} can’t be read any more. Take it out, or choose it again.`);
    }
  }
}

/** "820 bytes", "12 KB", "3.4 MB". */
export function sizeOf(bytes: number): string {
  if (bytes < 1000) return `${bytes} ${bytes === 1 ? 'byte' : 'bytes'}`;
  if (bytes < 999_500) return `${Math.round(bytes / 1000)} KB`;
  return `${(bytes / 1_000_000).toFixed(1)} MB`;
}
