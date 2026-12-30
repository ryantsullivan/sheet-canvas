// What the page of all files is told about where a file is used, and how it says that.
import { capital, called, type FileKind, type HomeFile } from './homeFiles';

/** One place in a file that uses another. */
export interface UsedPlace {
  /** It has a live block of the other file, has a copy of something in it, or has a link to it. */
  how: 'shows' | 'copied' | 'links';
  /** Where in the file it is, in people's words: "slide 4". */
  where?: string;
  /** Which part of the other file it has: "Costs by month". */
  part?: string;
  /** Where the file opens at that place. */
  href?: string;
}

/** A file that uses another. */
export interface UsedBy {
  kind?: string;
  path: string;
  title: string;
  places: UsedPlace[];
}

export interface Usage {
  used: UsedBy[];
  /** How many files of a kind could not be looked into, as their canvas does not run or cannot say. */
  unread: { kind: string; count: number }[];
}

/** What a live block in another file can show of a file. */
export interface FilePart {
  view: string;
  title: string;
}

/** What a part looks like, or why it cannot be shown elsewhere. */
export type PartLook = { picture: string } | { problem: string };

/** What the page can do to place a live block of a file in another. */
export interface Placing {
  /** The parts of the file, the likeliest first. With none, there is only the whole file. */
  parts: (file: HomeFile) => Promise<FilePart[]>;
  look: (file: HomeFile, view?: string) => Promise<PartLook>;
  /** Put it at the end of the file `into`, and open that there. Fails with a sentence for the person. */
  place: (file: HomeFile, view: string | undefined, into: HomeFile) => Promise<void>;
}

const count = (n: number, { one, many }: Pick<FileKind, 'one' | 'many'>) =>
  `${n.toLocaleString('en')} ${n === 1 ? one : many}`;

/** "Deck, slide 4: shows “Costs by month”". */
export function saysUse(one: string, { how, where, part }: UsedPlace): string {
  const of = part && `“${part}”`;
  const does = {
    shows: `shows ${of ?? 'it'}`,
    copied: `has a copy of ${of ?? 'something in it'}`,
    links: 'links to it',
  }[how];
  return `${capital(one)}${where ? `, ${where}` : ''}: ${does ?? 'uses it'}`;
}

/** "2 decks and 1 document could not be looked into", or null where every file was. */
export function saysUnread(
  { unread }: Usage,
  kindOf: (id: string) => Pick<FileKind, 'one' | 'many'>,
): string | null {
  const parts = unread.filter((u) => u.count > 0).map((u) => count(u.count, kindOf(u.kind)));
  if (parts.length === 0) return null;
  const last = parts.pop()!;
  return `${parts.length > 0 ? `${parts.join(', ')} and ${last}` : last} could not be looked into`;
}

/** Said after that, wherever the file is or is not deleted. */
export function saysUnknown({ unread }: Usage): string {
  const one = unread.reduce((n, u) => n + u.count, 0) === 1;
  return `so it is not known whether ${one ? 'that one uses' : 'they use'} it`;
}

/** What is said before a file that others use is deleted. */
export function saysLoss({ used }: Usage, file: HomeFile): string {
  const files = used.length === 1 ? '1 file' : `${used.length} files`;
  const hows = new Set(used.flatMap((u) => u.places.map((p) => p.how)));
  const [they, their, keep] =
    used.length === 1
      ? ['That file shows', 'Its links', 'It keeps its copy']
      : ['They show', 'Their links', 'They keep their copies'];
  const lost = hows.has('shows')
    ? `${they} live blocks of it, which will be missing until it is put back.`
    : hows.has('links')
      ? `${their} to it will lead nowhere until it is put back.`
      : `${keep}, which will not get newer.`;
  return `${called(file)} is used in ${files}. ${lost}`;
}
