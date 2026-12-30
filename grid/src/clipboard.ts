// Copy and paste as text and HTML, so cells travel to and from Excel, other spreadsheets and documents.
//
// Excel on the desktop puts only values on the clipboard that a browser can read, never formulas, so a
// paste from it brings values (or formulas, when the sheet was showing them). Cells copied here, and
// from spreadsheets that mark formulas in their HTML, keep their formulas, moved to the new place.
import { cellName, height, intersect, parseRange, width } from './address';
import { Merges } from './merges';
import { fromR1C1, shiftFormula, turnFormula } from './formula';
import { filteredRows, type Range, type SheetSource, type StyleChange } from './model';
import { looksOf } from './pastedLook';
import { addressIn, textOf, type Run } from './words';

/** Cells ready to paste: the input for a cell that lands on `row`, `col`. */
export interface Pasted {
  height: number;
  width: number;
  /** Null leaves the cell as it is, as under a merged cell. */
  at(y: number, x: number, row: number, col: number): string | null;
  /** The text of a cell piece by piece, when some of its words have a look of their own. */
  words?(y: number, x: number): readonly Run[] | undefined;
  /** Where a cell leads, for one that is pasted from a page. */
  link?(y: number, x: number): string | null;
  /** How a cell of another program looks. */
  look?(y: number, x: number): StyleChange | null;
  /** Its merged cells, counted from its own first cell as 0. */
  merges?: Range[];
  /** Copied from a sheet here, with more than its text on the clipboard. */
  own?: boolean;
  /** Its numbers are exact, and none of them means a percentage in a cell of those. */
  exact?: boolean;
  /** Its rows were the columns of what was copied. */
  turned?: boolean;
}

/** What of the clipboard is pasted: all of it, only what formulas come to, or its rows as columns. */
export type PasteWay = 'all' | 'values' | 'turned';

const escape = (text: string): string =>
  text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

const lines = (text: string): string => escape(text).replace(/\n/g, '<br>');

/** A piece of a cell's text for other programs. A color by name is one of the kit, which they don't know. */
function wordHtml({ text, bold, italic, underline, strike, color, link }: Run): string {
  let html = lines(text);
  if (color?.startsWith('#')) html = `<span style="color:${color}">${html}</span>`;
  if (strike) html = `<s>${html}</s>`;
  if (underline) html = `<u>${html}</u>`;
  if (italic) html = `<i>${html}</i>`;
  if (bold) html = `<b>${html}</b>`;
  // A place in this workbook means nothing elsewhere.
  return link && !link.startsWith('#') ? `<a href="${escape(link)}">${html}</a>` : html;
}

/** The pieces that a copy from a sheet here has with a cell. */
function ownWords(td: HTMLTableCellElement): readonly Run[] | null {
  try {
    const words: unknown = JSON.parse(td.getAttribute('data-sheet-words') ?? 'null');
    return Array.isArray(words) && words.every((run) => typeof run?.text === 'string')
      ? words
      : null;
  } catch {
    return null;
  }
}

const quote = (text: string): string =>
  /[\t\n\r"]/.test(text) ? `"${text.replace(/"/g, '""')}"` : text;

/** The rows of a range that are copied: those that no filter hides. */
export function copiedRows(sheet: SheetSource, { top, bottom }: Range): number[] {
  const hidden = filteredRows(sheet);
  const all = Array.from({ length: bottom - top + 1 }, (_, i) => top + i);
  const shown = sheet.rows().filtered?.length ? all.filter((row) => !hidden(row)) : all;
  return shown.length ? shown : all;
}

/**
 * The rows and the columns that some blocks of cells make when they are put together, without what a filter
 * hides. Those with the same rows stand side by side, and those with the same columns below each other.
 * Null for any others.
 */
export function together(
  sheet: SheetSource,
  blocks: readonly Range[],
): { rows: number[]; cols: number[] } | null {
  const [first] = blocks;
  if (!first) return null;
  const sorted = (all: number[]) => [...new Set(all)].sort((a, b) => a - b);
  const colsOf = ({ left, right }: Range) =>
    Array.from({ length: right - left + 1 }, (_, i) => left + i);
  if (blocks.every(({ top, bottom }) => top === first.top && bottom === first.bottom))
    return { rows: copiedRows(sheet, first), cols: sorted(blocks.flatMap(colsOf)) };
  if (blocks.every(({ left, right }) => left === first.left && right === first.right))
    return { rows: sorted(blocks.flatMap((one) => copiedRows(sheet, one))), cols: colsOf(first) };
  return null;
}

/** The blocks have to go together, as `together` tells. */
export function copyCells(
  sheet: SheetSource,
  ...blocks: readonly Range[]
): { text: string; html: string } {
  const text: string[] = [];
  const html: string[] = [];
  const range = blocks.reduce((a, b) => ({
    top: Math.min(a.top, b.top),
    left: Math.min(a.left, b.left),
    bottom: Math.max(a.bottom, b.bottom),
    right: Math.max(a.right, b.right),
  }));
  const merges = new Merges(sheet.merges?.() ?? []).touching(range);
  const { rows, cols } = together(sheet, blocks) ?? { rows: [], cols: [] };
  const apart = cols.length <= range.right - range.left;
  for (const row of rows) {
    const line: string[] = [];
    let cells = '';
    for (const col of cols) {
      const view = sheet.cell(row, col);
      const shown = view?.text ?? '';
      line.push(quote(shown));
      const m = merges.at({ row, col });
      const own = m ? rows.filter((r) => m.top <= r && r <= m.bottom) : [row];
      const beside = m ? cols.filter((c) => m.left <= c && c <= m.right) : [col];
      if (row > own[0]! || col > beside[0]!) continue;
      const [down, across] = [own.length, beside.length];
      const spans =
        (down > 1 ? ` rowspan="${down}"` : '') + (across > 1 ? ` colspan="${across}"` : '');
      const align = view?.kind === 'number' ? ' style="text-align:right"' : '';
      const body = view?.words?.map(wordHtml).join('') ?? lines(shown);
      const words = view?.words ? ` data-sheet-words="${escape(JSON.stringify(view.words))}"` : '';
      const input = sheet.input(row, col);
      const value = view?.value === undefined ? '' : ` data-sheet-value="${escape(view.value)}"`;
      const at = apart ? ` data-sheet-col="${col}"` : '';
      cells += `<td${spans}${align}${at} data-sheet-input="${escape(input)}"${value}${words}>${body}</td>`;
    }
    text.push(line.join('\t'));
    html.push(`<tr data-sheet-row="${row}">${cells}</tr>`);
  }
  const from = cellName({ row: range.top, col: range.left });
  return {
    text: text.join('\n'),
    html: `<table data-sheet-from="${from}"><tbody>${html.join('')}</tbody></table>`,
  };
}

/** Splits tab-separated text, where a quoted cell may hold tabs, line breaks and doubled quotes. */
export function parseText(text: string): string[][] {
  const rows: string[][] = [[]];
  let at = 0;
  const cell = () => {
    if (text[at] === '"') {
      const m = /"((?:[^"]|"")*)"(?=[\t\r\n]|$)/y;
      m.lastIndex = at;
      const quoted = m.exec(text);
      if (quoted) {
        at = m.lastIndex;
        return quoted[1]!.replace(/""/g, '"').replace(/\r\n?/g, '\n');
      }
    }
    const from = at;
    while (at < text.length && !'\t\r\n'.includes(text[at]!)) at++;
    return text.slice(from, at);
  };
  for (;;) {
    rows[rows.length - 1]!.push(cell());
    if (at >= text.length) break;
    if (text[at] === '\t') {
      at++;
      continue;
    }
    at += text.startsWith('\r\n', at) ? 2 : 1;
    // Excel ends every row, the last one too, with a line break.
    if (at >= text.length) break;
    rows.push([]);
  }
  return rows;
}

/** A shown value as it would be typed: no stray spaces, and accountants' brackets as a minus sign. */
export function typed(shown: string): string {
  const text = shown.replace(/\u00a0/g, ' ').trim();
  const brackets = /^(\p{Sc}?)\s*\(\s*(\p{Sc}?\s*(?:\d[\d,]*\.?\d*|\.\d+)\s*%?)\s*\)$/u.exec(text);
  return brackets ? `-${brackets[1]}${brackets[2]!.replace(/\s/g, '')}` : text;
}

// Not Math.max over them all: a call takes only so many arguments, and a sheet has a million rows.
const widest = (rows: unknown[][]): number => rows.reduce((most, r) => Math.max(most, r.length), 1);

export function pasteText(text: string): Pasted {
  const rows = parseText(text);
  return {
    height: rows.length,
    width: widest(rows),
    at: (y, x) => typed(rows[y]?.[x] ?? ''),
  };
}

type Source = (row: number, col: number) => string | null;

/**
 * Reads the first table of a page from the clipboard; null when it has none. For `values`, formulas
 * become what they come to, and looks and merged cells stay behind.
 */
export function pasteHtml(html: string, way: PasteWay = 'all'): Pasted | null {
  const values = way === 'values';
  const page = new DOMParser().parseFromString(html, 'text/html');
  const table = page.querySelector('table');
  if (!table) return null;
  const from = parseRange(table.getAttribute('data-sheet-from') ?? '');
  const grid: Source[][] = [];
  const merges: Range[] = [];
  const links = new Map<string, string>();
  const words = new Map<string, readonly Run[]>();
  const looks = new Map<string, StyleChange>();
  const lookOf = from || values ? null : looksOf(page);
  [...table.rows].forEach((tr, y) => {
    // A copy leaves out the rows that a filter hides, so they may not follow each other.
    const row = from && (Number(tr.getAttribute('data-sheet-row')) || from.top + y);
    let x = 0;
    grid[y] ??= [];
    for (const td of tr.cells) {
      while (grid[y]?.[x]) x++;
      const down = Math.min(td.rowSpan || 1, table.rows.length - y);
      const area = { top: y, left: x, bottom: y + down - 1, right: x + td.colSpan - 1 };
      // Excel marks long text that only runs over the empty cells beside it.
      const running = /mso-ignore:\s*(col|row)span/i.test(td.getAttribute('style') ?? '');
      if (!running && (down > 1 || td.colSpan > 1) && !merges.some((m) => intersect(m, area)))
        merges.push(area);
      const to = from || values ? null : address(td);
      if (to) links.set(`${y} ${x}`, to);
      const look = lookOf?.cell(td, !!to);
      const pieces = values ? null : from ? ownWords(td) : lookOf!.words(td, leadsTo);
      // A fill goes on under text that runs over the cells beside it.
      if (look)
        for (let i = 0; i < (running ? td.colSpan : 1); i++) looks.set(`${y} ${x + i}`, look);
      // Nor may its columns, when blocks of cells were copied that stand apart.
      const col = from && (Number(td.getAttribute('data-sheet-col')) || from.left + x);
      const under = running || values ? () => '' : () => null;
      for (let dy = 0; dy < down; dy++)
        for (let dx = 0; dx < td.colSpan; dx++)
          (grid[y + dy] ??= [])[x + dx] ??= dy || dx ? under : read(td, from && { row: row!, col: col! }, way); // prettier-ignore
      const first = grid[y]![x]!;
      // What of it became another text, such as a number without its spaces, has no words to look at.
      if (pieces && (from || first(1, 1) === textOf(pieces))) words.set(`${y} ${x}`, pieces);
      x += td.colSpan;
    }
  });
  if (!grid.length) return null;
  const turned = way === 'turned';
  return (turned ? turn : <T>(p: T) => p)({
    height: grid.length,
    width: widest(grid),
    merges,
    ...(words.size && { words: (y: number, x: number) => words.get(`${y} ${x}`) }),
    ...(links.size && { link: (y: number, x: number) => links.get(`${y} ${x}`) ?? null }),
    ...(looks.size && { look: (y: number, x: number) => looks.get(`${y} ${x}`) ?? null }),
    ...(from && (values ? { exact: true } : { own: true })),
    at: (y, x, row, col) => {
      const cell = grid[y]?.[x];
      return cell ? cell(row, col) : '';
    },
  });
}

/** The same with its rows as columns. */
const turn = ({ height, width, merges, words, link, look, at, ...rest }: Pasted): Pasted => ({
  ...rest,
  turned: true,
  height: width,
  width: height,
  at: (y, x, row, col) => at(x, y, row, col),
  ...(words && { words: (y: number, x: number) => words(x, y) }),
  ...(link && { link: (y: number, x: number) => link(x, y) }),
  ...(look && { look: (y: number, x: number) => look(x, y) }),
  ...(merges && {
    merges: merges.map((m) => ({ top: m.left, left: m.top, bottom: m.right, right: m.bottom })),
  }),
});

/** What to paste from the texts of a clipboard; null when there is nothing for cells, as with a picture. */
export const pasteFrom = (text: string, html: string, way: PasteWay = 'all'): Pasted | null => {
  const cells = html && pasteHtml(html, way);
  if (cells) return cells;
  if (!text) return null;
  return way === 'turned' ? turn(pasteText(text)) : pasteText(text);
};

/** A number as it has to be typed in a cell of percentages, where 12 would mean 12%. */
export function inPercent(input: string): string {
  const [, digits, power = '0'] = /^(-?\d*\.?\d+)(?:e([+-]?\d+))?$/i.exec(input) ?? [];
  return digits ? `${digits}e${Number(power) + 2}%` : input;
}

/** The address that a cell of a page leads to, when all of it is one link that a browser follows. */
function address(td: HTMLTableCellElement): string | null {
  const [link, more] = td.querySelectorAll<HTMLAnchorElement>('a[href]');
  if (!link || more || link.textContent?.trim() !== td.textContent?.trim()) return null;
  return leadsTo(link);
}

const leadsTo = (link: HTMLAnchorElement): string | null =>
  addressIn(link.getAttribute('href') ?? '');

function read(
  td: HTMLTableCellElement,
  from: { row: number; col: number } | null,
  way: PasteWay,
): Source {
  const values = way === 'values';
  const value = values ? td.getAttribute('data-sheet-value') : null;
  if (value !== null) return () => value;
  const own = td.getAttribute('data-sheet-input');
  if (own !== null && from && !(values && own.startsWith('=')))
    return (row, col) =>
      way === 'turned'
        ? turnFormula(own, from, { row, col })
        : shiftFormula(own, row - from.row, col - from.col);
  const formula = td.getAttribute('data-sheets-formula');
  if (formula && way === 'all') return (row, col) => fromR1C1(formula, row, col);
  // Older Excel files keep the full number here, where the text may be rounded.
  const exact = td.getAttribute('x:num');
  if (exact) return () => exact;
  // Line breaks in the page's source are only spaces; the ones that are <br> are kept.
  td.innerHTML = td.innerHTML.replace(/\s+/g, ' ').replace(/<br[^>]*>/gi, '\n');
  const lines = (td.textContent ?? '').split('\n').map((l) => l.trim());
  const text = typed(lines.join('\n'));
  return () => text;
}

/** Where a paste lands: repeated over a selection it divides evenly, or once from the top left. */
export function pasteTarget(pasted: Pick<Pasted, 'height' | 'width'>, selected: Range): Range {
  const fits = (many: number, size: number) => many % size === 0;
  const rows = fits(height(selected), pasted.height) ? height(selected) : pasted.height;
  const cols = fits(width(selected), pasted.width) ? width(selected) : pasted.width;
  return {
    top: selected.top,
    left: selected.left,
    bottom: selected.top + rows - 1,
    right: selected.left + cols - 1,
  };
}

/** A chart on the clipboard. Other programs get its title. */
export const copyChart = (file: unknown, label: string): { text: string; html: string } => ({
  text: label,
  html: `<p data-sheet-chart="${escape(JSON.stringify(file))}">${escape(label)}</p>`,
});

/** The chart that was copied here, or null when the clipboard has something else. */
export function chartFrom(html: string): unknown {
  if (!html.includes('data-sheet-chart')) return null;
  const read = new DOMParser().parseFromString(html, 'text/html');
  try {
    const held = read.querySelector('[data-sheet-chart]')?.getAttribute('data-sheet-chart');
    return held ? JSON.parse(held) : null;
  } catch {
    return null;
  }
}
