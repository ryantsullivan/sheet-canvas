// What did not come along from a file of another program. The page of all files opens the file that was made
// of it, and the page of that file says these once.

const keyFor = (kind: string, path: string) => `dc-brought:${kind}:${path}`;

export const brought = {
  /** Keeps them for this tab, before it goes to the new file. */
  keep(kind: string, path: string, notes: string[] = []): void {
    try {
      if (notes.length) sessionStorage.setItem(keyFor(kind, path), JSON.stringify(notes));
      else sessionStorage.removeItem(keyFor(kind, path));
    } catch {
      // Without storage, Claude can say it.
    }
  },
  /** What is still to be read, which stays until `forget`. */
  read(kind: string, path: string): string[] {
    try {
      const notes: unknown = JSON.parse(sessionStorage.getItem(keyFor(kind, path)) ?? '[]');
      return Array.isArray(notes) ? notes.filter((note) => typeof note === 'string') : [];
    } catch {
      return [];
    }
  },
  /** The person has read them. */
  forget: (kind: string, path: string): void => brought.keep(kind, path),
};

const JUST_MADE = 'dc-just-made';

/**
 * The file that the page of all files has just made. The page of that file puts the cursor where the first
 * words go. A file that is only opened is not changed for that, so the page has to know the two apart.
 */
export const justMade = {
  /** Keeps it for this tab, before it goes to the new file. */
  keep(kind: string, path: string): void {
    try {
      sessionStorage.setItem(JUST_MADE, `${kind}:${path}`);
    } catch {
      // Without storage, the file opens as any other.
    }
  },
  /** Whether it is this file. The answer is yes only once. */
  take(kind: string, path: string): boolean {
    try {
      const last = sessionStorage.getItem(JUST_MADE);
      sessionStorage.removeItem(JUST_MADE);
      return last === `${kind}:${path}`;
    } catch {
      return false;
    }
  },
};
