import { beforeEach, describe, expect, it } from 'vitest';
import { MockSheet } from '../mock';
import { cellName, parseRange, rangeName } from '../src/address';
import { copyCells, inPercent, parseText, pasteFrom, pasteText, typed } from '../src/clipboard';
import { GridController, closeBrackets } from '../src/controller';
import { pressKey } from '../src/keyboard';
import { removableRows, type Range, type SheetSource } from '../src/model';
import { selectRange } from '../src/selection';

let sheet: MockSheet;
let grid: GridController;

/** Presses keys written as "Ctrl+Shift+ArrowDown". */
const press = (...keys: string[]) => {
  for (const combo of keys) {
    const parts = combo.split('+');
    const key = parts.pop() || '=';
    const has = (m: string) => parts.includes(m);
    pressKey(grid, { key, code: key, shiftKey: has('Shift'), altKey: has('Alt'), mod: has('Ctrl') }, { rows: 10, cols: 4 }); // prettier-ignore
  }
};
const type = (text: string) => {
  if (grid.state.edit) {
    const { edit } = grid.state;
    const all = edit.text.slice(0, edit.start) + text + edit.text.slice(edit.end);
    grid.type(all, edit.start + text.length, edit.start + text.length);
  } else grid.startEdit({ text });
};
const active = () => cellName(grid.state.selection.active);
const selected = () => grid.state.selection.ranges.map((r) => rangeName(r, 1000, 26)).join(' ');
const go = (row: number, col: number) => grid.selectCell({ row, col });
const inputs = (...addresses: string[]) =>
  addresses.map((a) => sheet.input(Number(a.slice(1)), a.charCodeAt(0) - 64));

beforeEach(() => {
  sheet = new MockSheet({
    cells: { B2: '1', B3: '2', B4: '3', B7: '9', C2: '=B2*10', D2: 'x', C3: 'y' },
  });
  grid = new GridController(sheet);
  grid.subscribe(() => {});
});

describe('moving about', () => {
  it('jumps along runs of filled cells, then to the edge', () => {
    go(2, 2);
    const seen = [];
    for (let i = 0; i < 3; i++) {
      press('Ctrl+ArrowDown');
      seen.push(active());
    }
    expect(seen).toEqual(['B4', 'B7', 'B1000']);
    press('Ctrl+ArrowUp', 'Ctrl+ArrowUp');
    expect(active()).toBe('B4');
  });
  it('stretches from the active cell, and back past it', () => {
    go(5, 5);
    press('Shift+ArrowDown', 'Shift+ArrowRight');
    expect(selected()).toBe('E5:F6');
    press('Shift+ArrowUp', 'Shift+ArrowUp');
    expect([selected(), active()]).toEqual(['E4:F5', 'E5']);
  });
  it('goes back to the first column on Enter after a run of Tabs', () => {
    go(5, 2);
    press('Tab', 'Tab', 'Enter');
    expect(active()).toBe('B6');
    press('Enter');
    expect(active()).toBe('B7');
  });
  it('stays inside a selection with Tab and Enter, wrapping round', () => {
    grid.selectRange({ top: 2, left: 2, bottom: 3, right: 3 });
    const seen = [];
    for (let i = 0; i < 4; i++) {
      press('Tab');
      seen.push(active());
    }
    expect(seen).toEqual(['C2', 'B3', 'C3', 'B2']);
    press('Shift+Enter');
    expect([active(), selected()]).toEqual(['C3', 'B2:C3']);
  });
  it('selects the block around the cell, then everything', () => {
    go(3, 2);
    press('Ctrl+a');
    expect(selected()).toBe('B2:D4');
    press('Ctrl+a');
    expect(grid.state.selection.ranges[0]).toEqual({ top: 1, left: 1, bottom: 1000, right: 26 });
  });
  it('knows Home, End, pages and whole rows and columns', () => {
    go(20, 5);
    press('Home');
    expect(active()).toBe('A20');
    press('Ctrl+End');
    expect(active()).toBe('D7');
    press('PageDown', 'Alt+PageDown');
    expect(active()).toBe('H17');
    press('Shift+ ');
    expect(selected()).toBe('17:17');
    go(4, 4);
    press('Ctrl+ ');
    expect(selected()).toBe('D:D');
  });
});

describe('typing', () => {
  it('takes the text on Enter and moves down', () => {
    go(10, 1);
    type('42');
    press('Enter');
    expect([inputs('A10'), active(), grid.state.edit]).toEqual([['42'], 'A11', null]);
  });
  it('leaves the cell alone on Escape', () => {
    go(2, 2);
    type('42');
    press('Escape');
    expect(inputs('B2')).toEqual(['1']);
  });
  it('leaves with an arrow after typing over, but not after F2', () => {
    go(10, 1);
    type('5');
    press('ArrowRight');
    expect([inputs('A10'), active()]).toEqual([['5'], 'B10']);
    press('F2', 'ArrowRight');
    expect(grid.state.edit).not.toBeNull();
  });
  it('points at cells with the arrows inside a formula', () => {
    go(6, 3);
    type('=');
    press('ArrowLeft', 'ArrowUp');
    expect(grid.state.edit?.text).toBe('=B5');
    press('Shift+ArrowUp', 'Shift+ArrowUp');
    expect(grid.state.edit?.text).toBe('=B3:B5');
    press('F4');
    type('+');
    press('ArrowRight');
    expect(grid.state.edit?.text).toBe('=$B$3:$B$5+D6');
    press('Enter');
    expect(inputs('C6')).toEqual(['=$B$3:$B$5+D6']);
  });
  it('fills every selected cell on Ctrl+Enter, moving references', () => {
    grid.selectRange({ top: 10, left: 1, bottom: 11, right: 2 });
    type('=C1');
    press('Ctrl+Enter');
    expect(inputs('A10', 'B10', 'A11', 'B11')).toEqual(['=C1', '=D1', '=C2', '=D2']);
  });
  it('closes the brackets left open', () => {
    expect(closeBrackets('=SUM(A1,(B1')).toBe('=SUM(A1,(B1))');
    expect(closeBrackets('="("')).toBe('="("');
    expect(closeBrackets('(a')).toBe('(a');
  });
  it('sums the numbers above', () => {
    go(5, 2);
    press('Alt+=');
    expect(grid.state.edit?.text).toBe('=SUM(B2:B4)');
  });
  it('changes nothing when it may only read', () => {
    grid = new GridController(sheet, true);
    go(2, 2);
    type('42');
    press('Delete', 'Ctrl+d', 'F2');
    expect([grid.state.edit, inputs('B2')]).toEqual([null, ['1']]);
  });
});

describe('changing cells', () => {
  it('clears, undoes and redoes', () => {
    grid.selectRange({ top: 2, left: 2, bottom: 4, right: 2 });
    press('Delete');
    expect(inputs('B2', 'B4')).toEqual(['', '']);
    press('Ctrl+z');
    expect(inputs('B2', 'B4')).toEqual(['1', '3']);
    press('Ctrl+y');
    expect(inputs('B2')).toEqual(['']);
  });
  it('fills down and right by copying', () => {
    grid.selectRange({ top: 2, left: 2, bottom: 4, right: 3 });
    press('Ctrl+d');
    expect(inputs('B3', 'B4', 'C3', 'C4')).toEqual(['1', '1', '=B3*10', '=B4*10']);
    go(2, 4);
    press('Ctrl+r');
    expect(inputs('D2')).toEqual(['=C2*10']);
  });
  it('fills a whole column only as far as the sheet is used', () => {
    grid.selectLines('col', 6, 6);
    type('1');
    press('Ctrl+Enter');
    expect(inputs('F1', 'F7', 'F8')).toEqual(['1', '1', '']);
  });
  it('drags the fill handle out, back in, and down beside a filled column', () => {
    grid.selectRange({ top: 2, left: 2, bottom: 3, right: 2 });
    grid.previewFill({ row: 5, col: 2 });
    grid.dropFill();
    expect(inputs('B4', 'B5')).toEqual(['3', '4']);
    expect(selected()).toBe('B2:B5');
    grid.previewFill({ row: 3, col: 2 });
    grid.dropFill();
    expect(inputs('B3', 'B4', 'B5')).toEqual(['2', '', '']);
    press('Ctrl+z');
    go(2, 3);
    grid.fillDownBeside();
    expect(inputs('C3', 'C5', 'C6')).toEqual(['=B3*10', '=B5*10', '']);
  });
});

describe('edges', () => {
  it('does not write back text that was only looked at', () => {
    go(2, 2);
    press('F2');
    sheet.apply([{ type: 'set', cells: [{ row: 2, col: 2, input: '99' }] }]);
    press('Enter');
    expect(inputs('B2')).toEqual(['99']);
  });
  it('never clears or floods a whole column from its fill handle', () => {
    grid.selectLines('col', 2, 2);
    grid.previewFill({ row: 1, col: 2 });
    grid.dropFill();
    expect(inputs('B2', 'B7')).toEqual(['1', '9']);
    const sent: number[] = [];
    const apply = sheet.apply.bind(sheet);
    sheet.apply = (edits) => {
      for (const e of edits) if (e.type === 'set') sent.push(e.cells.length);
      apply(edits);
    };
    grid.previewFill({ row: 1, col: 3 });
    grid.dropFill();
    expect([sent, inputs('C7'), selected()]).toEqual([[7], ['9'], 'B:C']);
  });
  it('keeps the active cell inside a selection that shrinks', () => {
    grid.selectRange({ top: 2, left: 2, bottom: 5, right: 2 });
    grid.select({ ...grid.state.selection, active: { row: 5, col: 2 } });
    grid.previewFill({ row: 3, col: 2 });
    grid.dropFill();
    expect(active()).toBe('B2');
  });
  it('fills all of a range at the bottom, and the active cell of a whole column', () => {
    grid.selectRange({ top: 990, left: 2, bottom: 1000, right: 2 });
    type('1');
    press('Ctrl+Enter');
    expect(sheet.input(1000, 2)).toBe('1');
    sheet = new MockSheet({ cells: { A7: '1' } });
    grid = new GridController(sheet);
    go(500, 6);
    press('Ctrl+ ');
    type('1');
    press('Ctrl+Enter');
    expect([sheet.input(500, 6), sheet.input(501, 6)]).toEqual(['1', '']);
  });
  it('takes only the used part of a long run to the end of the sheet', () => {
    sheet = new MockSheet({ rows: 1_048_576, cells: { B2: '1', B9: '2' } });
    grid = new GridController(sheet);
    grid.selectRange({ top: 3, left: 2, bottom: 1_048_576, right: 2 });
    expect(grid.copy()?.text.split('\n')).toHaveLength(7);
  });
  it('keeps other columns while one more is dragged over', () => {
    grid.selectLines('col', 2, 2);
    grid.selectLines('col', 4, 4, true);
    grid.stretchLines('col', 4, 5);
    expect(selected()).toBe('B:B D:E');
  });
  it('moves the caret, not the reference, after F2', () => {
    go(9, 9);
    type('=');
    press('ArrowUp', 'F2', 'ArrowLeft');
    expect(grid.state.edit?.text).toBe('=I8');
  });
  it('lets the keyboard out after Escape', () => {
    const tab = { key: 'Tab', shiftKey: false, altKey: false, mod: false };
    const page = { rows: 1, cols: 1 };
    expect(pressKey(grid, tab, page)).toBe(true);
    grid.copy();
    press('Escape');
    expect(pressKey(grid, tab, page)).toBe(true);
    press('Escape');
    go(5, 5);
    expect(pressKey(grid, tab, page)).toBe(true);
    press('Escape');
    expect(pressKey(grid, tab, page)).toBe(false);
    expect(pressKey(grid, tab, page)).toBe(true);
  });
  it('pastes a column longer than a call has room for arguments', () => {
    expect(pasteText('1\n'.repeat(200_000)).height).toBe(200_000);
  });
});

describe('copy and paste', () => {
  it('writes an exact number as a cell of percentages has to read it', () => {
    const read = ['12', '-0.5', '1.5e-7', '2026-01-05', 'x'].map(inPercent);
    expect(read).toEqual(['12e2%', '-0.5e2%', '1.5e-5%', '2026-01-05', 'x']);
  });
  it('has nothing to paste from a picture', () => {
    expect(pasteFrom('', '')).toBeNull();
    expect(pasteFrom('5', '')).not.toBeNull();
  });
  it('reads what Excel puts on the clipboard as text', () => {
    expect(parseText('a\tb\r\n1\t"two\nlines ""q"""\r\n')).toEqual([
      ['a', 'b'],
      ['1', 'two\nlines "q"'],
    ]);
    expect(parseText('5" pipe\tb')).toEqual([['5" pipe', 'b']]);
    expect(parseText('')).toEqual([['']]);
    expect(parseText('a\t\r\n')).toEqual([['a', '']]);
  });
  it('reads shown numbers as typed ones', () => {
    expect(['Phase (1)', '(Q4)', '(.5%)', '($3)'].map(typed)).toEqual(['Phase (1)', '(Q4)', '-.5%', '-$3']); // prettier-ignore
    expect(['(1,204.50)', '$ (12)', ' 7\u00a0', '(note)', 'f(2)x'].map(typed)).toEqual([
      '-1,204.50', '-$12', '7', '(note)', 'f(2)x',
    ]); // prettier-ignore
  });
  it('repeats over a selection the cells divide evenly, and spills out of one they do not', () => {
    grid.selectRange({ top: 10, left: 1, bottom: 13, right: 1 });
    grid.paste(pasteText('1\n2'), '1\n2');
    expect(inputs('A10', 'A11', 'A12', 'A13')).toEqual(['1', '2', '1', '2']);
    grid.selectRange({ top: 10, left: 1, bottom: 12, right: 1 });
    grid.paste(pasteText('7\t8\n9\t0'), '');
    expect(selected()).toBe('A10:B11');
    expect(inputs('A12')).toEqual(['1']);
  });
  it('moves cut cells instead of copying them', () => {
    grid.selectRange({ top: 2, left: 2, bottom: 3, right: 2 });
    const { text } = grid.copy(true)!;
    go(10, 4);
    grid.paste(pasteText(text), text.replace(/\n/g, '\r\n') + '\r\n');
    expect(inputs('B2', 'B3', 'D10', 'D11')).toEqual(['', '', '1', '2']);
    expect(grid.state.copied).toBeNull();
  });
  it('writes inputs into the HTML, safely', () => {
    sheet = new MockSheet({ cells: { A1: '<b>"x"&', B1: '=A1&"<"' } });
    const { html, text } = copyCells(sheet, { top: 1, left: 1, bottom: 1, right: 2 });
    expect(html).toContain('data-sheet-input="&lt;b&gt;&quot;x&quot;&amp;"');
    expect(html).not.toContain('<b>');
    expect(text.startsWith('<b>"x"&')).toBe(false);
  });
});

describe('sizes', () => {
  beforeEach(() => {
    sheet = new MockSheet({ cells: { A1: '1', C6: '2' } });
    grid = new GridController(sheet);
  });
  const sizes = () => [...sheet.rows().exceptions];

  it('fits each selected row by itself, as far as the sheet is used, in one step', () => {
    grid.selectLines('row', 2, 900);
    grid.fit('row', 3, (row) => (row === 5 ? 78 : 30));
    expect(sizes()).toEqual([[2, 30], [3, 30], [4, 30], [5, 78], [6, 30]]); // prettier-ignore
    grid.undo();
    expect(sizes()).toEqual([]);
  });
  it('sizes only the row itself when it is not selected with the others', () => {
    grid.selectLines('row', 2, 4);
    grid.fit('row', 8, () => 40);
    grid.resize('row', 3, 50);
    expect(sizes()).toEqual([[8, 40], [2, 50], [3, 50], [4, 50]]); // prettier-ignore
  });
});

describe('while edits are refused', () => {
  it('keeps typed text in its cell until edits are taken again', () => {
    go(5, 1);
    type('half');
    grid.setReadOnly(true);
    press('Enter');
    expect(grid.state.edit?.text).toBe('half');
    expect(active()).toBe('A5');
    grid.setReadOnly(false);
    press('Enter');
    expect(inputs('A5')).toEqual(['half']);
    expect(active()).toBe('A6');
  });
  it('closes a cell that was only looked at', () => {
    go(2, 3);
    press('F2');
    grid.setReadOnly(true);
    expect(grid.commit()).toBe(true);
    expect(grid.state.edit).toBeNull();
  });
  it('still moves cut cells once edits are taken again', () => {
    go(2, 2);
    const { text } = grid.copy(true)!;
    grid.setReadOnly(true);
    grid.setReadOnly(false);
    go(10, 4);
    grid.paste(pasteText(text), text);
    expect(inputs('B2', 'D10')).toEqual(['', '1']);
  });
});

describe('the summary of a selection', () => {
  it('counts a cell in two ranges once, and leaves text out of the numbers', () => {
    const b = { top: 2, left: 2, bottom: 4, right: 2 };
    const summary = sheet.summary([b, { top: 3, left: 2, bottom: 3, right: 3 }]);
    expect(summary).toMatchObject({ count: 4, numbers: { sum: '6', average: '2', min: '1' } });
    expect(sheet.summary([{ top: 2, left: 4, bottom: 2, right: 4 }])).toEqual({ count: 1 });
  });
});

describe('how cells look', () => {
  const view = () => sheet.cell(2, 2);
  beforeEach(() => go(2, 2));

  it('turns formatting on and off, with what the role gives counted in', () => {
    press('Ctrl+b');
    expect(view()?.style).toEqual({ bold: true });
    press('Ctrl+b');
    expect(view()?.style).toEqual({ bold: false });
    grid.dress({ role: 'total', style: null });
    press('Ctrl+b');
    expect(view()).toMatchObject({ role: 'total', style: { bold: false } });
  });
  it('sets one thing and leaves the rest, over the whole selection', () => {
    grid.selectRange({ top: 2, left: 2, bottom: 3, right: 2 });
    grid.dress({ style: { fill: 'accent-soft', bold: true } });
    grid.dress({ style: { fill: null }, format: 'percent0' });
    for (const row of [2, 3])
      expect(sheet.cell(row, 2)).toMatchObject({ style: { bold: true }, format: '0%' });
    expect(inputs('B2', 'B3')).toEqual(['1', '2']);
    grid.undo();
    expect(view()?.style?.fill).toBe('accent-soft');
  });
  it('takes a cell being typed in first', () => {
    type('7');
    grid.dress({ format: 'decimal2' });
    expect(view()?.text).toBe('7.00');
  });
  it('gives the focus to the sheet after typing in the formula bar', () => {
    grid.startEdit({ text: '12', place: 'bar' });
    const { focus } = grid.state;
    grid.toggle('bold');
    expect(grid.state.focus).toBeGreaterThan(focus);
    expect(inputs('B2')).toEqual(['12']);
  });
  it('leaves Ctrl+Shift with a letter to the browser', () => {
    press('Ctrl+Shift+I', 'Ctrl+Shift+B');
    expect(view()?.style).toBeUndefined();
  });
  it('shows a number too large for a date without failing', () => {
    type('1000000000');
    grid.dress({ format: 'date' });
    expect(view()?.text).toBe('####');
  });
});

describe('pointing at another sheet', () => {
  let other: GridController;
  beforeEach(() => {
    other = new GridController(new MockSheet({ name: 'Unit costs', cells: { B2: '5', B5: '6' } }));
    go(5, 1);
  });
  const text = () => grid.state.edit?.text;

  it('writes the sheet before the reference, with the mouse and the arrows', () => {
    type('=2*');
    grid.visit(other);
    expect(grid.state.edit?.place).toBe('bar');
    grid.pointAt({ row: 2, col: 2 });
    expect(text()).toBe("=2*'Unit costs'!B2");
    press('Shift+ArrowDown');
    expect(text()).toBe("=2*'Unit costs'!B2:B3");
    type('+');
    press('ArrowDown');
    expect(text()).toBe("=2*'Unit costs'!B2:B3+'Unit costs'!A2");
    // Back on its own sheet, the same reference is written anew.
    grid.visit();
    grid.pointAt({ row: 3, col: 2 }, true);
    expect(text()).toBe("=2*'Unit costs'!B2:B3+B3");
    expect(other.state.asker).toBeNull();
  });
  it('is for formulas only', () => {
    type('half');
    expect(grid.canVisit).toBe(false);
  });
});

describe('inserting and deleting lines', () => {
  it('moves the cells after them, and what formulas read', () => {
    sheet = new MockSheet({
      cells: { A1: '1', A2: '2', A3: '3', B1: '=SUM(A1:A3)+$A$3', B2: '=A2' },
      heights: { 3: 40 },
      names: { Last: { top: 3, left: 1, bottom: 3, right: 1 } },
    });
    grid = new GridController(sheet);
    grid.subscribe(() => {});
    grid.selectLines('row', 2, 3);
    press('Ctrl+Shift++');
    expect(selected()).toBe('2:3');
    expect(inputs('A1', 'A2', 'A4', 'A5', 'B1', 'B4')).toEqual([
      '1', '', '2', '3', '=SUM(A1:A5)+$A$5', '=A4',
    ]); // prettier-ignore
    expect([...sheet.rows().exceptions]).toEqual([[5, 40]]);
    expect(sheet.resolveName('last')?.top).toBe(5);
    grid.undo();
    expect(inputs('A3', 'B1')).toEqual(['3', '=SUM(A1:A3)+$A$3']);
  });
  it('leaves #REF! where the cells are gone, and shortens ranges', () => {
    grid.selectLines('row', 2, 2);
    grid.selectLines('row', 4, 4, true);
    grid.apply([{ type: 'set', cells: [{ row: 9, col: 1, input: '=SUM(B2:B7)' }] }]);
    press('Ctrl+-');
    expect(inputs('B2', 'B5', 'A7')).toEqual(['2', '9', '=SUM(B2:B5)']);
    grid.apply([{ type: 'set', cells: [{ row: 9, col: 1, input: '=B2+Other!B2' }] }]);
    grid.selectLines('col', 2, 2);
    press('Ctrl+-');
    expect(inputs('A9')).toEqual(['=#REF!+Other!B2']);
  });
  it('leaves the zoom keys alone when cells are selected', () => {
    go(2, 2);
    press('Ctrl+-');
    expect(inputs('B2')).toEqual(['1']);
  });
  it('hides lines and shows them again', () => {
    grid.resize('col', 2, 150);
    grid.selectLines('col', 2, 3);
    grid.hideLines('col');
    expect(grid.state.cols.sizeOf(2)).toBe(0);
    grid.selectLines('col', 1, 4);
    expect(grid.hasHidden('col')).toBe(true);
    grid.hideLines('col', false);
    expect([1, 2, 3].map((i) => grid.state.cols.sizeOf(i))).toEqual([96, 150, 96]);
  });
  it('works on each of several runs, and again on what moved up', () => {
    grid.selectLines('row', 2, 2);
    grid.selectLines('row', 4, 4, true);
    press('Ctrl+Shift++');
    expect(selected()).toBe('2:2 5:5');
    expect(inputs('B3', 'B4', 'B6')).toEqual(['1', '2', '3']);
    grid.undo();
    grid.selectLines('row', 2, 2);
    press('Ctrl+-', 'Ctrl+-');
    expect(inputs('B2')).toEqual(['3']);
  });
  it('keeps some lines, and pushes no cell off the sheet', () => {
    grid.selectLines('col', 1, 13);
    grid.selectLines('col', 14, 26, true);
    press('Ctrl+-');
    expect(inputs('B2')).toEqual(['1']);
    grid.apply([{ type: 'set', cells: [{ row: 1, col: 26, input: 'end' }] }]);
    grid.selectLines('col', 3, 3);
    expect(grid.canInsertLines('col')).toBe(false);
    expect(grid.canInsertLines('row')).toBe(false);
    grid.selectLines('row', 1000, 1000);
    expect(grid.canInsertLines('row')).toBe(true);
    expect(grid.canInsertLines('row', 'after')).toBe(false);
  });
  it('does not move cells that came to where others were cut', () => {
    go(2, 1);
    grid.insertLines('row');
    go(4, 2);
    const { text } = grid.copy(true)!;
    grid.undo();
    go(1, 4);
    grid.paste(pasteText(text), text);
    expect(inputs('B3', 'B4', 'D1')).toEqual(['2', '3', '2']);
  });
  it('takes plus before a number format on a keyboard where it is on a digit', () => {
    grid.selectLines('row', 2, 2);
    const plus = { key: '+', code: 'Digit1', shiftKey: true, altKey: false, mod: true };
    pressKey(grid, plus, { rows: 10, cols: 4 });
    expect(inputs('B3')).toEqual(['1']);
  });
});

describe('merged cells', () => {
  const merge = (top: number, left: number, bottom: number, right: number) => {
    grid.selectRange({ top, left, bottom, right });
    grid.merge();
  };
  const merges = () => sheet.merges().map((r) => rangeName(r));

  it('keeps the first thing the cells hold, and undoes it whole', () => {
    grid.selectRange({ top: 1, left: 1, bottom: 3, right: 2 });
    expect(grid.mergeLoses()).toBe(true);
    grid.merge({ centre: true });
    expect([merges(), inputs('A1', 'B2', 'B3')]).toEqual([['A1:B3'], ['1', '', '']]);
    expect(sheet.cell(1, 1)?.style?.align).toBe('center');
    expect([selected(), active(), grid.canMerge]).toEqual(['A1:B3', 'A1', false]);
    grid.undo();
    expect([merges(), inputs('A1', 'B2', 'B3')]).toEqual([[], ['', '1', '2']]);
  });
  it('keeps cells that are merged alike when only values are pasted', () => {
    merge(5, 1, 5, 4);
    const at = (_: number, x: number) => (x ? '' : 'Title');
    const block = { height: 1, width: 4, at, exact: true };
    go(5, 1);
    grid.paste({ ...block, merges: [{ top: 0, left: 0, bottom: 0, right: 3 }] }, 'Title', true);
    expect([merges(), inputs('A5')]).toEqual([['A5:D5'], ['Title']]);
    grid.paste({ ...block, merges: [] }, 'Title', true);
    expect(merges()).toEqual([]);
  });
  it('merges each row on its own, and splits what the selection touches', () => {
    grid.selectRange({ top: 5, left: 4, bottom: 6, right: 6 });
    expect(grid.mergeLoses(true)).toBe(false);
    grid.merge({ eachRow: true });
    expect(merges()).toEqual(['D5:F5', 'D6:F6']);
    go(6, 5);
    grid.unmerge();
    expect(merges()).toEqual(['D5:F5']);
  });
  it('does not merge whole columns or ranges that overlap', () => {
    grid.selectLines('col', 1, 2);
    expect(grid.canMerge).toBe(false);
    grid.selectRange({ top: 1, left: 1, bottom: 2, right: 2 });
    grid.select({ ...grid.state.selection, ranges: [...grid.state.selection.ranges, { top: 2, left: 2, bottom: 4, right: 4 }] }); // prettier-ignore
    expect(grid.canMerge).toBe(false);
  });
  it('moves over them as one cell, and on in the column it came in', () => {
    merge(5, 1, 6, 3);
    go(4, 2);
    press('ArrowDown');
    expect([selected(), active()]).toEqual(['A5:C6', 'A5']);
    press('ArrowDown');
    expect(active()).toBe('B7');
    go(5, 3);
    press('ArrowRight');
    expect(active()).toBe('D5');
    press('Shift+ArrowLeft');
    expect([selected(), active()]).toEqual(['A5:D6', 'D5']);
    press('Shift+ArrowRight');
    expect(selected()).toBe('D5');
  });
  it('passes under none of their cells with Tab', () => {
    merge(8, 1, 8, 2);
    grid.selectRange({ top: 8, left: 1, bottom: 9, right: 3 });
    const seen = [];
    for (let i = 0; i < 5; i++) {
      press('Tab');
      seen.push(active());
    }
    expect(seen).toEqual(['C8', 'A9', 'B9', 'C9', 'A8']);
  });
  it('types into the first cell, and once for Ctrl+Enter', () => {
    merge(8, 1, 9, 2);
    go(9, 2);
    type('7');
    press('Ctrl+Enter');
    expect(inputs('A8', 'B8', 'A9')).toEqual(['7', '', '']);
  });
  it('is read by its first cell in a formula', () => {
    merge(8, 1, 9, 2);
    go(1, 5);
    type('=');
    grid.pointAt({ row: 9, col: 2 });
    expect(grid.state.edit?.text).toBe('=A8');
    grid.pointAt({ row: 9, col: 3 }, true);
    expect(grid.state.edit?.text).toBe('=A8:C9');
  });
  it('takes one value into the cells there are, and lets a block bring its own', () => {
    merge(8, 1, 8, 3);
    grid.paste(pasteText('5'), '5');
    expect([merges(), inputs('A8', 'B8')]).toEqual([['A8:C8'], ['5', '']]);
    grid.paste(pasteText('1\t2\t3'), '1\t2\t3');
    expect([merges(), inputs('A8', 'B8', 'C8')]).toEqual([[], ['1', '2', '3']]);
    const block = { height: 1, width: 2, at: () => 'x', merges: [{ top: 0, left: 0, bottom: 0, right: 1 }] }; // prettier-ignore
    grid.selectRange({ top: 10, left: 1, bottom: 11, right: 2 });
    grid.paste(block, '');
    expect(merges()).toEqual(['A10:B10', 'A11:B11']);
  });
  it('copies them with their shape, and moves them when they are cut', () => {
    merge(8, 1, 9, 2);
    type('9');
    press('Enter');
    grid.selectRange({ top: 8, left: 1, bottom: 9, right: 2 });
    const { html, text } = grid.copy(true)!;
    expect(html.match(/<td/g)).toHaveLength(1);
    expect(html).toContain('rowspan="2" colspan="2"');
    go(12, 4);
    grid.paste(pasteText(text), text);
    expect([merges(), inputs('D12')]).toEqual([['D12:E13'], ['9']]);
  });
  it('widens with a new column inside, and selects whole lines as they are', () => {
    merge(8, 1, 8, 3);
    grid.selectLines('col', 2, 2);
    expect(selected()).toBe('B:B');
    grid.insertLines('col');
    expect(merges()).toEqual(['A8:D8']);
  });
  it('keeps the active cell in a picked line that cuts through them', () => {
    merge(1, 1, 1, 3);
    grid.selectLines('col', 2, 2);
    expect([selected(), active()]).toEqual(['B:B', 'B2']);
    press('Enter');
    expect(active()).toBe('B3');
  });
  it('takes all of one that reaches past the filled cells', () => {
    grid.apply([{ type: 'set', cells: [{ row: 1, col: 1, input: 'Title' }] }]);
    merge(1, 1, 1, 6);
    grid.selectLines('row', 1, 1);
    const { text } = grid.copy(true)!;
    go(20, 1);
    grid.paste(pasteText(text), text);
    expect(merges()).toEqual(['A20:F20']);
  });
  it('fills on with the same shape', () => {
    merge(8, 1, 8, 2);
    type('Total');
    press('Enter');
    grid.apply([{ type: 'set', cells: [{ row: 11, col: 2, input: '7' }] }]);
    go(8, 1);
    grid.previewFill({ row: 10, col: 1 });
    grid.dropFill();
    expect(merges()).toEqual(['A8:B8', 'A9:B9', 'A10:B10']);
    expect(inputs('A9', 'A10', 'B10', 'B11')).toEqual(['Total', 'Total', '', '7']);
  });
  it('fills up and across too, and leaves out one that does not fit', () => {
    merge(10, 1, 11, 1);
    type('x');
    press('Enter');
    go(10, 1);
    grid.previewFill({ row: 7, col: 1 });
    grid.dropFill();
    expect(merges()).toEqual(['A10:A11', 'A8:A9']);
    grid.undo();
    go(10, 1);
    grid.previewFill({ row: 10, col: 3 });
    grid.dropFill();
    expect([merges(), inputs('C10', 'C11')]).toEqual([
      ['A10:A11', 'B10:B11', 'C10:C11'],
      ['x', ''],
    ]);
  });
  it('takes the cell above with Ctrl+D', () => {
    merge(8, 2, 9, 2);
    press('Ctrl+d');
    expect(inputs('B8', 'B9')).toEqual(['9', '']);
  });
  it('lands a block once, whatever the size of the merged cell', () => {
    merge(8, 1, 9, 1);
    grid.apply([{ type: 'set', cells: [{ row: 9, col: 2, input: 'kept' }] }]);
    go(8, 1);
    grid.paste(pasteText('1\t2'), '1\t2');
    expect(inputs('A8', 'B8', 'A9', 'B9')).toEqual(['1', '2', '', 'kept']);
  });
  it('keeps the look of the first cell when a later one holds the value', () => {
    grid.apply([{ type: 'look', ranges: [{ top: 2, left: 1, bottom: 2, right: 1 }], role: 'header' }]); // prettier-ignore
    merge(2, 1, 2, 2);
    expect(sheet.cell(2, 1)).toMatchObject({ text: '1', role: 'header' });
  });
  it('goes on below its first column after a drag', () => {
    go(5, 1);
    grid.extendTo({ row: 5, col: 3 });
    grid.merge();
    type('Title');
    press('Enter');
    expect(active()).toBe('A6');
  });
  it('keeps what is typed when someone merges the cells meanwhile', () => {
    go(9, 2);
    type('typed');
    sheet.apply([{ type: 'merge', ranges: [{ top: 9, left: 1, bottom: 9, right: 3 }] }]);
    press('Enter');
    expect(inputs('A9', 'B9')).toEqual(['typed', '']);
  });
  it('counts one beside the cells as filled, and its number in a sum', () => {
    merge(8, 1, 9, 1);
    type('5');
    press('Enter');
    grid.apply([{ type: 'set', cells: [{ row: 8, col: 2, input: '=A8' }] }]);
    go(8, 2);
    grid.fillDownBeside();
    expect(inputs('B9', 'B10')).toEqual(['=A9', '']);
    go(10, 1);
    grid.startSum();
    expect(grid.state.edit?.text).toBe('=SUM(A8:A9)');
  });
  it('sums only what the column holds, not a wide cell that begins before it', () => {
    merge(9, 1, 9, 3);
    type('5');
    press('Enter');
    go(10, 2);
    grid.startSum();
    expect(grid.state.edit?.text).toBe('=SUM()');
  });
  it('goes on from the active cell once the merged cell is split', () => {
    merge(5, 1, 6, 3);
    go(4, 2);
    press('ArrowDown');
    grid.unmerge();
    press('ArrowDown');
    expect(active()).toBe('A6');
  });
  it('is quick on a selection that reaches the end of a large sheet', () => {
    const start = performance.now();
    grid = new GridController(new MockSheet({ rows: 1_048_576, cols: 16_384 }));
    grid.selectRange({ top: 2, left: 2, bottom: 1_048_576, right: 16_384 });
    expect([grid.canMerge, grid.mergeLoses()]).toEqual([true, false]);
    sheet = new MockSheet({ rows: 1_048_576, cells: { A4: 'x' } });
    grid = new GridController(sheet);
    grid.selectRange({ top: 2, left: 1, bottom: 1_048_576, right: 2 });
    grid.merge({ eachRow: true });
    expect(merges()).toEqual(['A2:B2', 'A3:B3', 'A4:B4']);
    expect(performance.now() - start).toBeLessThan(1000);
  });
  it('moves a later value to the first cell, so that formulas follow it', () => {
    const seen: string[] = [];
    const apply = sheet.apply.bind(sheet);
    sheet.apply = (edits) => {
      seen.push(...edits.map((e) => e.type));
      apply(edits);
    };
    merge(2, 1, 2, 2);
    expect([seen, inputs('A2', 'B2')]).toEqual([
      ['move', 'merge'],
      ['1', ''],
    ]);
  });
  it('fills one merged cell from the one above, and leaves its shape', () => {
    merge(8, 1, 8, 2);
    type('=C2');
    press('Enter');
    merge(9, 1, 10, 2);
    press('Ctrl+d');
    expect([merges(), inputs('A9', 'B9', 'A10')]).toEqual([
      ['A8:B8', 'A9:B10'],
      ['=C3', '', ''],
    ]);
  });
  it('selects the whole sheet on the second Ctrl+A', () => {
    merge(4, 3, 4, 5);
    go(2, 2);
    press('Ctrl+a');
    expect(selected()).toBe('B2:E4');
    press('Ctrl+a');
    expect(grid.state.selection.ranges[0]).toMatchObject({ bottom: 1000, right: 26 });
  });
  it('stays quick with tens of thousands of them', () => {
    const ranges = Array.from({ length: 20_000 }, (_, i) => ({ top: i + 1, left: 1, bottom: i + 1, right: 2 })); // prettier-ignore
    sheet = new MockSheet({ rows: 30_000, merges: ranges, generate: { range: { top: 1, left: 1, bottom: 20_000, right: 3 }, cell: (_, col) => (col === 2 ? null : { input: '1' }) } }); // prettier-ignore
    grid = new GridController(sheet);
    go(1, 1);
    const start = performance.now();
    press('Ctrl+a', 'Ctrl+ArrowDown');
    expect(active()).toBe('A20000');
    expect(performance.now() - start).toBeLessThan(2000);
  });
});

describe('borders and text size', () => {
  const edges = (row: number, col: number) =>
    Object.entries(sheet.cell(row, col)?.style?.border ?? {})
      .map(([edge, { line }]) => `${edge} ${line}`)
      .sort();
  it('draws around a range, and between its cells', () => {
    grid.selectRange({ top: 10, left: 1, bottom: 11, right: 2 });
    press('Ctrl+Shift+Digit7');
    expect([edges(10, 1), edges(11, 2)]).toEqual([
      ['left thin', 'top thin'],
      ['bottom thin', 'right thin'],
    ]);
    grid.border('total');
    expect([edges(10, 1), edges(11, 1)]).toEqual([
      ['left thin', 'top thin'],
      ['bottom double', 'left thin'],
    ]);
    grid.border('all');
    expect(edges(10, 1)).toEqual(['bottom thin', 'left thin', 'right thin', 'top thin']);
    grid.undo();
    expect(edges(10, 1)).toEqual(['left thin', 'top thin']);
  });
  it('takes away the lines around cells that belong to those beside them', () => {
    go(11, 2);
    grid.border('all');
    go(10, 2);
    grid.border('none');
    expect(edges(11, 2)).toEqual(['bottom thin', 'left thin', 'right thin']);
  });
  it('draws below a whole merged cell', () => {
    grid.selectRange({ top: 10, left: 1, bottom: 12, right: 2 });
    grid.merge();
    grid.border('bottom');
    expect(edges(10, 1)).toEqual(['bottom thin']);
  });
  it('gives larger text the height it needs, in one step', () => {
    const before = grid.state.rows.sizeOf(3);
    grid.selectRange({ top: 3, left: 1, bottom: 4, right: 1 });
    grid.textSize(24);
    expect(sheet.cell(3, 1)?.style?.size).toBe(24);
    expect(grid.state.rows.sizeOf(4)).toBeGreaterThan(40);
    grid.textSize(9);
    expect(grid.state.rows.sizeOf(4)).toBeGreaterThan(40);
    grid.undo();
    grid.undo();
    expect(grid.state.rows.sizeOf(3)).toBe(before);
  });
});

describe('borders and sizes at the edges', () => {
  it('leaves the last row of the sheet alone when a whole column is outlined', () => {
    grid.selectLines('col', 1, 1);
    grid.border('outside');
    expect(sheet.cell(1000, 1)?.style?.border?.bottom).toBeUndefined();
    expect(sheet.cell(1, 1)?.style?.border?.top).toEqual({ line: 'thin' });
  });
  it('takes away lines beside a whole column below its last value too', () => {
    grid.selectRange({ top: 21, left: 2, bottom: 30, right: 2 });
    grid.border('left');
    grid.selectLines('col', 1, 1);
    grid.border('none');
    expect(sheet.cell(25, 2)?.style?.border).toBeUndefined();
  });
  it('gives no height to the rows of a merged cell that has room', () => {
    const before = grid.state.rows.sizeOf(8);
    grid.selectRange({ top: 8, left: 1, bottom: 11, right: 1 });
    grid.merge();
    grid.textSize(24);
    expect(grid.state.rows.sizeOf(8)).toBe(before);
  });
});

describe('dragging cells', () => {
  it('moves them, and keeps them on the sheet', () => {
    grid.selectRange({ top: 2, left: 2, bottom: 4, right: 2 });
    grid.previewMove({ row: 3, col: 2 }, { row: 1, col: 1 });
    expect(rangeName(grid.state.moving!)).toBe('A1:A3');
    grid.previewMove({ row: 3, col: 2 }, { row: 6, col: 5 });
    grid.dropMove();
    expect(inputs('E5', 'E6', 'E7', 'B2')).toEqual(['1', '2', '3', '']);
    expect([selected(), active(), grid.state.moving]).toEqual(['E5:E7', 'E5', null]);
  });
  it('copies them with looks, formulas and merged cells', () => {
    go(2, 3);
    grid.toggle('bold');
    grid.selectRange({ top: 2, left: 3, bottom: 2, right: 4 });
    grid.merge();
    grid.previewMove({ row: 2, col: 3 }, { row: 8, col: 4 });
    grid.dropMove(true);
    expect(inputs('C2', 'D8')).toEqual(['=B2*10', '=C8*10']);
    expect(sheet.cell(8, 4)?.style?.bold).toBe(true);
    expect(sheet.merges().map((r) => rangeName(r))).toEqual(['C2:D2', 'D8:E8']);
  });
  it('copies the look before the text, which is read by it', () => {
    const seen: string[] = [];
    const apply = sheet.apply.bind(sheet);
    sheet.apply = (edits) => {
      seen.push(...edits.map((e) => e.type));
      apply(edits);
    };
    go(2, 2);
    grid.dress({ format: 'percent0' });
    grid.previewMove({ row: 2, col: 2 }, { row: 8, col: 5 });
    grid.dropMove(true);
    expect(seen).toEqual(['look', 'look', 'set', 'carry']);
    expect(sheet.cell(8, 5)?.formatName).toBe('percent0');
  });
  it('leaves whole columns where they are', () => {
    grid.selectLines('col', 2, 2);
    expect(grid.canDrag).toBe(false);
  });
  it('keeps the rows that a filter hides when others go, unless their table does', () => {
    const range = { top: 5, left: 1, bottom: 8, right: 2 };
    const some = {
      ...sheet,
      rows: () => ({ count: 1000, size: 24, exceptions: new Map(), filtered: [[6, 6], [8, 8]] }), // prettier-ignore
      tables: () => [{ range }],
    } as unknown as SheetSource;
    expect(removableRows(some, [{ from: 5, to: 6 }])).toEqual([{ from: 5, to: 5 }]);
    expect(removableRows(some, [{ from: 6, to: 9 }])).toEqual([{ from: 7, to: 7 }, { from: 9, to: 9 }]); // prettier-ignore
    expect(removableRows(some, [{ from: 4, to: 9 }])).toEqual([{ from: 4, to: 9 }]);
  });
  it('goes past the rows that a filter hides', () => {
    const rows = sheet.rows.bind(sheet);
    Object.assign(sheet, { rows: () => ({ ...rows(), filtered: [[3, 3]] }) });
    expect(copyCells(sheet, { top: 2, left: 2, bottom: 4, right: 2 }).text).toBe('1\n3');

    grid.select(selectRange({ top: 2, left: 6, bottom: 4, right: 6 }));
    type('7');
    press('Ctrl+Enter');
    expect(inputs('F2', 'F3', 'F4')).toEqual(['7', '', '7']);

    grid.select(selectRange({ top: 2, left: 7, bottom: 4, right: 7 }));
    grid.paste(pasteText('5'), '5');
    expect(inputs('G2', 'G3', 'G4')).toEqual(['5', '', '5']);
  });
  it('pastes its own copies with their looks', () => {
    go(2, 2);
    grid.toggle('bold');
    const { text } = grid.copy()!;
    grid.selectRange({ top: 8, left: 5, bottom: 9, right: 5 });
    // Without the HTML, as with Ctrl+Shift+V, only the text comes along.
    grid.paste(pasteText(text), text);
    expect(sheet.cell(8, 5)?.style?.bold).toBeUndefined();
    grid.paste({ ...pasteText(text), own: true }, text);
    expect([8, 9].map((row) => sheet.cell(row, 5)?.style?.bold)).toEqual([true, true]);
  });
});

describe('groups', () => {
  const groups = (axis: 'rows' | 'cols' = 'rows') =>
    grid.state[axis].groups.map((g) => `${g.level}:${g.from}-${g.to}${g.closed ? ' closed' : ''}`);

  it('groups whole rows with the keys, and closes and opens them', () => {
    grid.selectLines('row', 2, 6);
    press('Alt+Shift+ArrowRight');
    grid.selectLines('row', 3, 4);
    press('Alt+Shift+ArrowRight');
    expect(groups()).toEqual(['1:2-6', '2:3-4']);
    // The group around the active cell closes, and its button is where the keys go on.
    go(3, 2);
    press('Alt+Shift+ArrowUp');
    expect(groups()).toEqual(['1:2-6', '2:3-4 closed']);
    expect(active()).toBe('B5');
    press('Alt+Shift+ArrowUp');
    expect(groups()).toEqual(['1:2-6 closed']);
    expect(active()).toBe('B7');
    press('Alt+Shift+ArrowDown');
    expect(groups()).toEqual(['1:2-6', '2:3-4 closed']);
    grid.undo();
    expect(groups()).toEqual(['1:2-6 closed']);
  });

  it('groups columns when they are selected, and never all of them', () => {
    grid.selectLines('col', 2, 3);
    press('Alt+Shift+ArrowRight');
    expect(groups('cols')).toEqual(['1:2-3']);
    press('Alt+Shift+ArrowLeft');
    expect(groups('cols')).toEqual([]);
    grid.selectSheet();
    expect(grid.canGroup('row', 1)).toBe(false);
  });

  it('shows as many levels as asked', () => {
    grid.selectLines('row', 2, 6);
    grid.group('row', 1);
    grid.selectLines('row', 3, 4);
    grid.group('row', 1);
    grid.foldTo('row', 2);
    expect(groups()).toEqual(['1:2-6', '2:3-4 closed']);
    grid.foldTo('row', 1);
    expect(groups()).toEqual(['1:2-6 closed']);
    grid.foldTo('row', 3);
    expect(groups()).toEqual(['1:2-6', '2:3-4']);
  });

  it('keeps new rows in the groups around them', () => {
    grid.selectLines('row', 2, 3);
    grid.group('row', 1);
    grid.selectLines('row', 4, 6);
    grid.group('row', 1);
    grid.group('row', 1);
    expect(groups()).toEqual(['1:2-6', '2:4-6']);
    grid.selectLines('row', 4, 4);
    grid.insertLines('row');
    expect(groups()).toEqual(['1:2-7', '2:5-7']);
    grid.removeLines('row');
    expect(groups()).toEqual(['1:2-6', '2:4-6']);
  });

  it('opens a closed group that a deleted row joins to an open one', () => {
    grid.selectLines('row', 2, 4);
    grid.group('row', 1);
    grid.selectLines('row', 6, 8);
    grid.group('row', 1);
    grid.fold('row', grid.state.rows.groups[0]!);
    expect(groups()).toEqual(['1:2-4 closed', '1:6-8']);
    grid.selectLines('row', 5, 5);
    grid.removeLines('row');
    expect(groups()).toEqual(['1:2-7']);
    grid.undo();
    grid.fold('row', grid.state.rows.groups[1]!);
    grid.selectLines('row', 5, 5);
    grid.removeLines('row');
    // Both were closed, so the one they become is.
    expect(groups()).toEqual(['1:2-7 closed']);
  });

  it('never leaves the active cell in a closed group', () => {
    grid.selectLines('row', 5, 8);
    grid.group('row', 1);
    grid.foldTo('row', 1);
    // Deleting the row before the group goes on after it.
    grid.selectLines('row', 4, 4);
    grid.removeLines('row');
    expect(active()).toBe('A8');
    grid.undo();
    grid.foldTo('row', 2);
    go(6, 2);
    grid.undo();
    expect(groups()).toEqual(['1:5-8 closed']);
    expect(active()).toBe('B9');
  });

  it('goes on from the button of a group that closed, in a merged cell and after Tab', () => {
    sheet.apply([{ type: 'merge', ranges: [{ top: 5, bottom: 8, left: 6, right: 6 }] }]);
    grid.selectLines('row', 4, 6);
    grid.group('row', 1);
    go(4, 6);
    press('Alt+Shift+ArrowUp');
    expect(active()).toBe('F5');
    grid.selectLines('col', 2, 3);
    grid.group('col', 1);
    go(12, 2);
    press('Tab');
    grid.fold('col', grid.state.cols.groups[0]!);
    expect(active()).toBe('D12');
    press('Enter');
    expect(active()).toBe('D13');
  });

  it('leaves the outline alone when it is only read', () => {
    grid.selectLines('row', 2, 3);
    grid.group('row', 1);
    grid.setReadOnly(true);
    grid.foldTo('row', 1);
    grid.fold('row', grid.state.rows.groups[0]!);
    expect(groups()).toEqual(['1:2-3']);
  });
});

describe('cells that take only some values', () => {
  beforeEach(() => {
    const range = { top: 5, left: 5, bottom: 6, right: 5 };
    const words = 'Late or On time';
    const all = ['On time', 'Late', 'Very late'];
    const limited: Partial<SheetSource> = {
      limits: () => [{ at: 0, range, limit: { type: 'list', source: 'States' }, words }],
      choices: () => all.map((text) => ({ text, input: text })),
      refusal: (_, input) => (all.includes(input) ? null : `Not ${input}.`),
    };
    Object.assign(sheet, limited);
  });

  it('keep a wrong entry open, with all of it selected', () => {
    go(5, 5);
    type('soon');
    press('Enter');
    expect(grid.state.edit).toMatchObject({ refused: 'Not soon.', start: 0, end: 4, mode: 'edit' });
    grid.type('soone', 5, 5);
    expect(grid.state.edit?.refused).toBeNull();
    press('Escape');
    expect(inputs('E5')).toEqual(['']);
    // Others take anything, and so do these from a paste, as in Excel.
    go(5, 6);
    type('soon');
    press('Enter');
    expect(inputs('F5')).toEqual(['soon']);
  });

  it('are checked where Ctrl+Enter fills them', () => {
    grid.selectRange({ top: 4, left: 5, bottom: 5, right: 5 });
    type('soon');
    press('Ctrl+Enter');
    expect(grid.state.edit?.refused).toBe('Not soon.');
    expect(inputs('E4', 'E5')).toEqual(['', '']);
  });

  it('offer what fits, what is typed in full first', () => {
    go(5, 5);
    type('late');
    expect(grid.state.edit?.suggestions?.items.map((i) => i.name)).toEqual(['Late', 'Very late']);
    press('Tab');
    expect([inputs('E5')[0], active()]).toEqual(['Late', 'F5']);
    // Enter never takes one that the person did not mean.
    go(5, 5);
    type('e');
    expect(grid.state.edit?.suggestions).toMatchObject({ index: -1, items: { length: 3 } });
    press('Enter');
    expect(grid.state.edit?.refused).toBe('Not e.');
    press('Escape');
    type('v');
    press('Enter');
    expect([inputs('E5')[0], active()]).toEqual(['Very late', 'E6']);
  });

  it('open their list with the keyboard and stay there', () => {
    sheet.apply([{ type: 'set', cells: [{ row: 5, col: 5, input: 'Late' }] }]);
    go(5, 5);
    press('Alt+ArrowDown');
    expect(grid.state.edit?.suggestions?.index).toBe(1);
    press('ArrowDown', 'Enter');
    expect([inputs('E5')[0], active()]).toEqual(['Very late', 'E5']);
    press('Alt+ArrowDown', 'ArrowUp', 'Escape');
    expect([inputs('E5')[0], grid.state.edit]).toEqual(['Very late', null]);
    go(1, 1);
    press('Alt+ArrowDown');
    expect(grid.state.edit).toBeNull();
  });
});

describe('the total row of a table', () => {
  beforeEach(() => {
    const range = { top: 1, left: 7, bottom: 4, right: 8 };
    const table = {
      id: 't',
      name: 'T',
      range,
      columns: ['A', 'B'],
      totals: true,
      banded: true,
      filters: [],
    };
    const tables: Partial<SheetSource> = {
      tables: () => [table],
      choices: () => [{ text: 'Average', input: '=SUBTOTAL(101,T[B])' }],
    };
    Object.assign(sheet, tables);
  });

  it('offers its totals when they are asked for', () => {
    go(4, 8);
    press('Alt+ArrowDown', 'ArrowDown', 'Enter');
    expect(sheet.input(4, 8)).toBe('=SUBTOTAL(101,T[B])');
    go(3, 8);
    press('Alt+ArrowDown');
    expect(grid.state.edit).toBeNull();
  });

  it('opens the menu of a header, where there is one', () => {
    go(1, 8);
    press('Alt+ArrowDown');
    expect(grid.state.header).toBeNull();
    Object.assign(sheet, { column: () => null });
    press('Alt+ArrowDown');
    expect(grid.state.header).toEqual({ row: 1, col: 8 });
    grid.closeHeader();
    go(2, 8);
    press('Alt+ArrowDown');
    expect(grid.state.header).toBeNull();
  });

  it('keeps words that are typed there as words', () => {
    go(4, 7);
    type('Average');
    expect(grid.state.edit?.suggestions).toBeNull();
    press('Enter');
    expect(sheet.input(4, 7)).toBe('Average');
  });
});

describe('sums of several cells', () => {
  const summed = (cells: Record<string, string>, range: Range) => {
    const sheet = new MockSheet({ cells });
    const grid = new GridController(sheet);
    grid.select(selectRange(range));
    grid.startSum();
    expect(grid.state.edit).toBeNull();
    return (a1: string) => {
      const { top, left } = parseRange(a1)!;
      return sheet.input(top, left);
    };
  };
  const block = { B4: '1', B5: '2', C4: '3', C5: '4' };
  const at = (a1: string) => parseRange(a1)!;

  it('go under the numbers, which stay', () => {
    const cell = summed({ B4: '1', B5: '2' }, at('B4:B5'));
    expect([cell('B4'), cell('B5'), cell('B6')]).toEqual(['1', '2', '=SUM(B4:B5)']);
    expect(summed({ B4: '1', B5: '2', B6: 'x' }, at('B4:B5'))('B7')).toBe('=SUM(B4:B5)');
    expect(summed({ B4: '1', C4: '2' }, at('B4:C4'))('D4')).toBe('=SUM(B4:C4)');
  });
  it('go in the empty row and column that were selected with them', () => {
    const cell = summed(block, at('B4:D6'));
    expect(['B6', 'C6', 'D4', 'D5', 'D6'].map(cell)).toEqual(['=SUM(B4:B5)', '=SUM(C4:C5)', '=SUM(B4:C4)', '=SUM(B5:C5)', '=SUM(D4:D5)']); // prettier-ignore
  });
  it('fill an empty total row, or column', () => {
    const row = summed(block, at('B6:C6'));
    expect([row('B6'), row('C6')]).toEqual(['=SUM(B4:B5)', '=SUM(C4:C5)']);
    const col = summed(block, at('D4:D5'));
    expect([col('D4'), col('D5')]).toEqual(['=SUM(B4:C4)', '=SUM(B5:C5)']);
  });
  it('leave words alone where there is nothing to add up', () => {
    const cell = summed({ B4: 'a', B5: 'b' }, at('B4:B5'));
    expect([cell('B4'), cell('B5'), cell('B6')]).toEqual(['a', 'b', '']);
  });
});

describe('freezing', () => {
  it('leaves room for the rest to scroll', () => {
    const grid = new GridController(new MockSheet({}));
    expect(grid.canFreeze(500, 0)).toBe(true);
    grid.room = { width: 900, height: 600 };
    expect(grid.canFreeze(1, 1)).toBe(true);
    expect(grid.canFreeze(10, 0)).toBe(true);
    expect(grid.canFreeze(199, 0)).toBe(false);
    expect(grid.canFreeze(0, 30)).toBe(false);
  });
});

describe('checkboxes', () => {
  const box = (input: string, check: boolean) => ({ input, mark: { check } });
  beforeEach(() => {
    sheet = new MockSheet({
      cells: {
        A1: box('TRUE', true),
        A2: box('', false),
        A3: box('=1=1', true),
        B1: { input: 'TRUE' },
      },
    });
    grid = new GridController(sheet);
  });

  it('are ticked with Space, all as the active one', () => {
    press(' ');
    expect(sheet.input(1, 1)).toBe('FALSE');
    grid.select(selectRange(parseRange('A1:B3')!));
    sheet.apply([{ type: 'set', cells: [{ row: 1, col: 1, input: 'TRUE' }] }]);
    press(' ');
    // What a formula says stays, and so does what has no box.
    expect([1, 2, 3].map((row) => sheet.input(row, 1))).toEqual(['FALSE', 'FALSE', '=1=1']);
    expect(sheet.input(1, 2)).toBe('TRUE');
  });

  it('leave Space to other cells, and stay as they are where nothing can be changed', () => {
    grid.selectCell({ row: 1, col: 2 });
    expect(grid.tick()).toBe(false);
    // One that a formula elsewhere fills holds nothing itself.
    const cell = sheet.cell.bind(sheet);
    sheet.cell = (row, col) => ({ ...cell(row, col)!, kind: 'boolean' });
    expect(grid.isBox({ row: 2, col: 1 })).toBe(false);
    sheet.cell = cell;
    expect(grid.isBox({ row: 2, col: 1 })).toBe(true);
    grid.selectCell({ row: 1, col: 1 });
    grid.setReadOnly(true);
    expect(grid.tick()).toBe(false);
  });
});
