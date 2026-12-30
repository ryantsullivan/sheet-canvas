import { beforeEach, describe, expect, it } from 'vitest';
import { MockSheet } from '../mock';
import { copyCells } from '../src/clipboard';
import { GridController } from '../src/controller';
import { pressKey } from '../src/keyboard';
import { carried, isMarked, linksOf, spliced, typedOver, wordsFor, type Run } from '../src/words';

let sheet: MockSheet;
let grid: GridController;

const press = (key: string, mod = true) =>
  pressKey(grid, { key, code: key, shiftKey: false, altKey: false, mod }, { rows: 10, cols: 4 });
const pick = (word: string) => {
  const at = grid.state.edit!.text.indexOf(word);
  grid.setCaret(at, at + word.length);
};
/** What the field does when text is typed at the caret. */
const type = (text: string) => {
  const { edit } = grid.state;
  if (!edit) return grid.startEdit({ text });
  const at = edit.start + text.length;
  grid.type(edit.text.slice(0, edit.start) + text + edit.text.slice(edit.end), at, at);
};
const go = (row: number, col: number) => grid.selectCell({ row, col });
const words = (row: number, col: number) => sheet.cell(row, col)?.words;

const LATE: Run[] = [{ text: 'Late', bold: true }, { text: ' invoice' }];

beforeEach(() => {
  sheet = new MockSheet({
    cells: {
      A1: 'Pay on time',
      A2: { input: 'Late invoice', words: LATE },
      A3: { input: 'All of it', style: { bold: true } },
      A4: '=1+2',
      A5: '12',
    },
  });
  grid = new GridController(sheet);
});

describe('the pieces of a text', () => {
  const runs: Run[] = [
    { text: 'one ' },
    { text: 'two', bold: true },
    { text: ' see', link: 'https://a.example' },
  ];
  it('follow what is typed between them', () => {
    expect(carried(runs, 'one two! see', 8)).toEqual([runs[0], { text: 'two!', bold: true }, runs[2]]); // prettier-ignore
    expect(carried(runs, 'one 2 see', 5)).toEqual([runs[0], { text: '2', bold: true }, runs[2]]);
    expect(carried(runs, 'one two see', 11)).toEqual(runs);
    // The second of two equal letters, by where the caret is.
    expect(carried([{ text: 'a', bold: true }, { text: 'ab' }], 'aaab', 1)[0]).toEqual({ text: 'aa', bold: true }); // prettier-ignore
  });
  it('do not stretch a link by what is typed after it', () => {
    expect(carried(runs, 'one two see.', 12).at(-1)).toEqual({ text: '.' });
    expect(carried(runs, 'one two seee', 10).at(-1)?.text).toBe(' seee');
  });
  it('join when they look the same', () => {
    expect(spliced(runs, 4, 7, [{ text: 'x' }])[0]).toEqual({ text: 'one x' });
    expect(typedOver([{ text: 'a', bold: true }], 0, 1, '')).toEqual([]);
  });
  it('are left out for a formula, a plain text and one that became another', () => {
    expect(wordsFor('=A1', [{ text: '=A1', bold: true }])).toEqual({});
    expect(wordsFor('a', [{ text: 'a' }])).toEqual({});
    expect(wordsFor('ab', [{ text: 'a', bold: true }])).toEqual({});
    expect(wordsFor("'12 b", [{ text: "'12 " }, { text: 'b', bold: true }])).toEqual({
      words: [{ text: '12 ' }, { text: 'b', bold: true }],
    });
  });
});

describe('words that look different', () => {
  it('are bold for the ones selected while typing, and again not', () => {
    go(1, 1);
    grid.startEdit();
    pick('on time');
    press('b');
    expect(grid.wordsLook?.style.bold).toBe(true);
    pick('time');
    press('i');
    press('b');
    press('Enter', false);
    expect(words(1, 1)).toEqual([
      { text: 'Pay ' },
      { text: 'on ', bold: true },
      { text: 'time', italic: true },
    ]);
    // Nothing but the look changed, and that is a change to undo.
    grid.undo();
    expect(words(1, 1)).toBeUndefined();
  });
  it('stay as they are when the cell is only looked at, and when other words are typed', () => {
    go(2, 1);
    grid.startEdit();
    grid.commit();
    expect(words(2, 1)).toBe(LATE);
    grid.startEdit();
    grid.setCaret(12, 12);
    type('s');
    grid.commit();
    expect(words(2, 1)).toEqual([LATE[0], { text: ' invoices' }]);
  });
  it('are plain when something is typed over the cell', () => {
    go(2, 1);
    type('L');
    type('ate invoice');
    grid.commit();
    expect([sheet.input(2, 1), words(2, 1)]).toEqual(['Late invoice', undefined]);
  });
  it('start at the caret with nothing selected', () => {
    go(6, 1);
    type('Due ');
    press('b');
    type('n');
    type('ow');
    press('b');
    type('!');
    grid.commit();
    expect(words(6, 1)).toEqual([{ text: 'Due ' }, { text: 'now', bold: true }, { text: '!' }]);
  });
  it('take bold from the cell for only some words not to be', () => {
    go(3, 1);
    grid.startEdit();
    pick('of it');
    expect(grid.wordsLook?.style.bold).toBe(true);
    press('b');
    expect(grid.wordsLook?.style.bold).toBeFalsy();
    grid.commit();
    expect(sheet.cell(3, 1)?.style?.bold).toBe(false);
    expect(words(3, 1)).toEqual([{ text: 'All ', bold: true }, { text: 'of it' }]);
  });
  it('are the look of the cell when all of them have it', () => {
    go(1, 1);
    grid.startEdit();
    grid.setCaret(0, 11);
    grid.dress({ style: { color: 'danger' } });
    pick('Pay');
    press('b');
    grid.commit();
    expect(sheet.cell(1, 1)?.style).toEqual({ color: 'danger' });
    expect(words(1, 1)).toEqual([{ text: 'Pay', bold: true }, { text: ' on time' }]);
  });
  it('are not in a formula or a number, whose cell takes the look', () => {
    go(4, 1);
    grid.startEdit();
    expect(press('b')).toBe(true);
    expect([grid.state.edit?.text, grid.wordsLook]).toEqual(['=1+2', null]);
    grid.cancelEdit();
    go(5, 1);
    grid.startEdit();
    grid.toggle('bold');
    expect([grid.state.edit, sheet.cell(5, 1)?.style?.bold]).toEqual([null, true]);
  });
  it('keep a look that is for whole cells for them', () => {
    go(2, 1);
    grid.startEdit();
    pick('Late');
    grid.dress({ style: { fill: 'highlight' } });
    expect([grid.state.edit, sheet.cell(2, 1)?.style]).toEqual([null, { fill: 'highlight' }]);
    expect(words(2, 1)).toEqual(LATE);
  });
  it('lead somewhere, but only when they are selected', () => {
    go(1, 1);
    grid.startEdit();
    grid.setCaret(3, 3);
    expect(grid.canLinkWords).toBe(false);
    grid.setCaret(0, 11);
    expect(grid.canLinkWords).toBe(false);
    pick('time');
    grid.linkWords('https://a.example');
    expect(grid.wordsLook?.own.link).toBe('https://a.example');
    grid.commit();
    expect(linksOf(sheet.cell(1, 1))).toEqual(['https://a.example']);
    grid.startEdit();
    pick('time');
    grid.linkWords(null);
    grid.commit();
    expect(words(1, 1)).toBeUndefined();
  });
  it('lead to an address that is pasted over them, unless they are one', () => {
    go(1, 1);
    grid.startEdit();
    pick('time');
    expect(grid.pasteAddress('https://a.example')).toBe(true);
    grid.commit();
    expect(words(1, 1)?.[1]).toEqual({ text: 'time', link: 'https://a.example' });
    go(9, 1);
    type('see https://old.example here');
    pick('https://old.example');
    grid.pasteAddress('https://new.example');
    grid.commit();
    expect([sheet.input(9, 1), words(9, 1)]).toEqual(['see https://new.example here', undefined]);
  });
  it('can have the color of their cell when a link would give them another', () => {
    sheet.apply([
      { type: 'look', ranges: [{ top: 9, left: 1, bottom: 9, right: 1 }], style: { color: 'danger' } }, // prettier-ignore
      { type: 'set', cells: [{ row: 9, col: 1, input: 'see it', words: [{ text: 'see ' }, { text: 'it', link: '#A1' }] }] }, // prettier-ignore
    ]);
    go(9, 1);
    grid.startEdit();
    pick('it');
    grid.dress({ style: { color: 'danger' } });
    grid.commit();
    expect(words(9, 1)?.[1]).toEqual({ text: 'it', link: '#A1', color: 'danger' });
  });
  it('go into every selected cell with Ctrl+Enter', () => {
    grid.selectRange({ top: 7, left: 1, bottom: 8, right: 1 });
    type('Due now');
    pick('now');
    press('b');
    grid.commit({ all: true });
    for (const row of [7, 8]) expect(words(row, 1)?.[1]).toEqual({ text: 'now', bold: true });
  });
  it('go along when their cell is filled, copied and replaced in', () => {
    go(2, 1);
    grid.previewFill({ row: 2, col: 2 });
    grid.dropFill();
    expect(words(2, 2)).toEqual(LATE);
    grid.selectCell({ row: 2, col: 1 });
    grid.previewMove({ row: 2, col: 1 }, { row: 2, col: 4 });
    grid.dropMove(true);
    expect(words(2, 4)).toEqual(LATE);
    const query = { text: 'late', matchCase: false, whole: false, formulas: true };
    grid.replace([{ row: 2, col: 4 }], query, 'Overdue');
    expect(words(2, 4)).toEqual([{ text: 'Overdue', bold: true }, { text: ' invoice' }]);
  });
  it('are on the clipboard for other programs', () => {
    const { html } = copyCells(sheet, { top: 2, left: 1, bottom: 2, right: 1 });
    expect(html).toContain('<b>Late</b> invoice</td>');
    expect(isMarked(LATE)).toBe(true);
  });
});
