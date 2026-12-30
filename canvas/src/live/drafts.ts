// Asking Claude for a first draft of the whole workbook, and giving it files to work from.
import { begun, THE_AI, THE_AI_FIRST } from '@canvas/design';

/** What the person wants, and what Claude is to work from. */
export interface DraftAsk {
  text: string;
  files: File[];
  /** Whether the copies of the files stay in the project, for Git to keep. */
  keep: boolean;
  /** Whether nothing is in the workbook yet. */
  isEmpty: boolean;
}

/** Where the copies of files are, by whether they stay, so that trying again stores none twice. */
const stored = { true: new WeakMap<File, string>(), false: new WeakMap<File, string>() };

/** Why the engine did not do it, in its own words where it has some for people. */
async function why(response: Response, instead: string): Promise<string> {
  const said = (await response.text()).trim();
  if (response.headers.get('content-type')?.startsWith('text/plain') && said) return said;
  try {
    return (JSON.parse(said) as { why?: string }).why ?? instead;
  } catch {
    return instead;
  }
}

async function post<T>(where: string, body: File | object, failed: string): Promise<T> {
  const bytes = body instanceof File;
  const response = await fetch(`/api/${where}`, {
    method: 'POST',
    ...(!bytes && { headers: { 'content-type': 'application/json' } }),
    body: bytes ? body : JSON.stringify(body),
  }).catch(() => {
    throw new Error(`${failed}: the canvas has stopped. Try again once it is back.`);
  });
  if (!response.ok) throw new Error(await why(response, `${failed}. Try again in a moment.`));
  return (await response.json()) as T;
}

/** What is asked for where the person gave files and no words. */
const FROM_FILES = 'Write a first version from these files.';

/** Claude's draft goes around what the person types from now on, also before it begins. */
const expect = (path: string) => post('sheet/draft', { path }, '').catch(() => {});

/** The same for an empty workbook that was made and asked for on the page of all files. */
export function expectDraft(path: string): void {
  if (begun.all().some((one) => one.kind === 'sheet' && one.path === path)) void expect(path);
}

/**
 * Asks Claude for a first version of a workbook. `say` is told what is being done. It fails with a
 * sentence for the person.
 */
export async function askForDraft(
  { path, title }: { path: string; title: string },
  { text, files, keep, isEmpty }: DraftAsk,
  say: (doing: string) => void,
): Promise<void> {
  const copies: string[] = [];
  const known = stored[`${keep}`];
  for (const file of files) {
    let copy = known.get(file);
    if (!copy) {
      say(`Storing ${file.name}`);
      const query = new URLSearchParams({ name: file.name, of: path, keep: String(keep) });
      const failed = `${file.name} was not stored`;
      copy = (await post<{ path: string }>(`home/context?${query}`, file, failed)).path;
      known.set(file, copy);
    }
    copies.push(copy);
  }
  say(`Asking ${THE_AI}`);
  const ask = { text: text.trim() || FROM_FILES, file: { kind: 'sheet', path, title } };
  const { id } = await post<{ id: string }>(
    'home/ask',
    { ...ask, begins: isEmpty, files: copies },
    `${THE_AI_FIRST} was not asked`,
  ).catch((why: unknown) => {
    // One of the copies can be gone, so the next try stores them again.
    for (const file of files) known.delete(file);
    throw why;
  });
  // Without it Claude is asked all the same, and what it adds beside typed cells may wait as suggestions.
  await expect(path);
  begun.keep({ id, kind: 'sheet', path });
  // The card that says how it stands looks again when the page's place in the history changes.
  history.replaceState(history.state, '');
}
