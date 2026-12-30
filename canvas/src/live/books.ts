// The workbooks in the project, as the engine finds them on disk, and the files it makes of them.
import { brought, readExport, THE_AI } from '@canvas/design';
import { many } from '../review/words';
import type { Exported } from '../workbook';

export interface Listed {
  path: string;
  name?: string;
  /** What is wrong with its files. */
  problem?: string;
  /** The same in the words of what reads them, for Claude. */
  detail?: string;
  /** Stands for the project that it is in. */
  project?: string;
  /** How many sheets it has. */
  sheets?: number;
  /** When its files changed last, in milliseconds. */
  changed?: number;
  /** Whether there may be a picture of it. */
  picture?: boolean;
}

/** The address of a workbook's page. */
export const opens = (path: string) => `?${new URLSearchParams({ sheet: path })}`;

/** What the engine answers to a request that changes files, or an error with why it did not. */
async function send<T>(path: string, body: Blob | string): Promise<T> {
  const response = await fetch(`/api/sheet/${path}`, {
    method: 'POST',
    ...(typeof body === 'string' && { headers: { 'content-type': 'application/json' } }),
    body,
  }).catch(() => {
    throw new Error('The canvas has stopped, so nothing was done. Try again once it is back.');
  });
  const answer = (await response.json().catch(() => null)) as (T & { problem?: string }) | null;
  if (!response.ok) throw new Error(answer?.problem ?? 'That did not work. Try again.');
  return answer as T;
}

/** Makes, renames, copies, deletes or brings back a whole workbook. */
export const inFiles = <T>(ask: object): Promise<T> => send('files', JSON.stringify(ask));

/** Makes a workbook of an Excel file. Its page then says what did not come along. */
export async function importFile(file: File): Promise<{ path: string }> {
  const query = new URLSearchParams({ name: file.name });
  const made = await send<{ path: string; notes: string[] }>(`import?${query}`, file);
  brought.keep('sheet', made.path, made.notes);
  return made;
}

/** What did not come along from the Excel file that a workbook was made of, until the person closes it. */
export const leftBehind = {
  read: (path: string): string[] => brought.read('sheet', path),
  forget: (path: string): void => brought.forget('sheet', path),
};

async function ask<T>(path: string): Promise<T> {
  const response = await fetch(`/api/sheet/${path}`, { cache: 'no-store' });
  if (!response.ok) throw new Error(String(response.status));
  return (await response.json()) as T;
}

/** The ones a person would look for. Hidden folders and packages are left out. */
export const list = async (): Promise<Listed[]> =>
  (await ask<{ workbooks: Listed[] }>('workbooks')).workbooks;

/** One workbook, wherever it is, or null when nothing is there. */
export const describe = (path: string): Promise<Listed | null> =>
  ask(`workbook?${new URLSearchParams({ path })}`);

/** The name that the person's commits have, if there is one. */
export const person = async (): Promise<string | undefined> =>
  (await ask<{ name: string | null }>('person')).name ?? undefined;

/** What is wrong with a workbook's files, as a sentence. */
export const mistake = (problem: string): string => `Its file ${problem}.`;

/** What to ask Claude about a workbook that does not open. */
export const repair = ({ path, problem, detail }: Listed): string => {
  const why = problem && `The canvas says: ${problem}${detail ? ` (${detail})` : ''}`;
  return `Please repair the workbook \`${path}\`. ${why || 'It does not open in the canvas.'}`;
};

/** What the engine says of a file that it made, as Claude's tool does. */
interface Said {
  file: string;
  warnings: Exported['warnings'];
  notes: string[];
  moreNotes?: number;
  moreWarnings?: number;
  openSuggestions?: number;
  notCalculated?: string;
  kitNote?: string;
  /** How much of the workbook is in the web page of a dashboard. */
  cells?: string;
  problems?: string[];
}

/** Of any length: the bytes go through in parts, as a call takes only so many arguments. */
function base64(bytes: Uint8Array): string {
  let text = '';
  for (let at = 0; at < bytes.length; at += 8192)
    text += String.fromCharCode(...bytes.subarray(at, at + 8192));
  return btoa(text);
}

/** An Excel file of a workbook, or a web page of a dashboard in it, with every edit in `seen`, a snapshot of its document. */
export async function exportFile(
  path: string,
  seen: Uint8Array,
  signal: AbortSignal,
  dashboard?: string,
): Promise<Exported> {
  const response = await fetch('/api/sheet/export', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ path, dashboard, seen: base64(seen) }),
    signal,
  }).catch(() => {
    throw new Error('The engine did not answer. Try again when the workbook is connected.');
  });
  if (!response.ok) throw new Error(await response.text());
  const [said, content] = await readExport<Said>(await response.blob());
  const more = (said.moreNotes ?? 0) + (said.moreWarnings ?? 0);
  const open = said.openSuggestions ?? 0;
  const notes = [
    said.cells,
    said.notCalculated,
    ...(said.problems ?? []),
    open > 0 && `${many(open, 'open suggestion')} ${open === 1 ? 'is' : 'are'} not in the file.`,
    ...said.notes,
    said.kitNote,
    more > 0 && `There is more: ask ${THE_AI} to check the workbook.`,
  ];
  return {
    file: said.file,
    content,
    warnings: said.warnings,
    notes: notes.filter((note): note is string => !!note),
  };
}
