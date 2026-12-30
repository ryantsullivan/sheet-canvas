import { readFileSync } from 'node:fs';
import { beforeEach, describe, expect, it } from 'vitest';
import { MockSheet } from '../mock';
import { GridController } from '../src/controller';
import { FUNCTIONS } from '../src/functions';
import { pressKey } from '../src/keyboard';
import { callAt, suggest } from '../src/suggest';

const NAMES = [{ name: 'Price', refersTo: 'B6' }, { name: 'TaxRate' }];
/** What is offered where the bar is in the text. */
const offered = (marked: string) => {
  const caret = marked.indexOf('|');
  return suggest(marked.replace('|', ''), caret, NAMES);
};
const names = (marked: string) => offered(marked)?.items.map((i) => i.name) ?? [];

describe('functions', () => {
  it('leaves out every function that conformance finds is not calculated', () => {
    const report = readFileSync(new URL('../../conformance/REPORT.md', import.meta.url), 'utf8');
    const table = report.split('| Not calculated |')[1]!.split('\n\n')[0]!;
    const missing = table.split('\n').flatMap((row) => row.split('|').at(-2)?.split(',') ?? []);
    const lacking = missing.map((n) => n.trim()).filter((n) => /^[A-Z]/.test(n));
    expect(lacking).toContain('GETPIVOTDATA');
    expect(lacking.filter((n) => FUNCTIONS.has(n))).toEqual([]);
  });
  it('reads every line of the list', () => {
    expect(FUNCTIONS.size).toBeGreaterThan(490);
    for (const f of FUNCTIONS.values()) {
      expect(f.about).toMatch(/^[\w#].*[^.]$/);
      expect(f.repeats).toBeLessThanOrEqual(f.args.length);
      for (const a of f.args) expect(a.name).toMatch(/^[A-Za-z][A-Za-z0-9_]*$/);
    }
    expect(FUNCTIONS.get('SUMIFS')).toMatchObject({ repeats: 2, common: true });
    expect(FUNCTIONS.get('PI')!.args).toEqual([]);
  });
});

describe('suggestions', () => {
  it('offers the everyday functions first', () => {
    expect(names('=su|').slice(0, 3)).toEqual(['SUM', 'SUMIF', 'SUMIFS']);
    expect(names('=SUM|')[0]).toBe('SUM');
    expect(names('=1+xl|')).toEqual(['XLOOKUP']);
    expect(names('=LOG1|')).toEqual(['LOG10']);
  });
  it('offers names before functions', () => {
    expect(names('=pri|').slice(0, 2)).toEqual(['Price', 'PRICE']);
    expect(names('=B2*tax|')).toEqual(['TaxRate']);
    expect(names('=TaxRate|')).toEqual([]);
  });
  it('puts what is typed in full before what only starts with it', () => {
    const found = suggest('=sum', 4, [{ name: 'Summary' }])!;
    expect(found.items.slice(0, 2).map((i) => i.name)).toEqual(['SUM', 'Summary']);
    expect(found.index).toBe(0);
  });
  it('chooses nothing when the word may be complete', () => {
    expect(offered('=su|')!.index).toBe(0);
    expect(offered('=price|')!.index).toBe(-1);
    expect(offered('=LOG1|')!.index).toBe(-1);
  });
  it.each(['su|', '="su|', '=A1|', '=$S|', '=B2:S|', '=s|um', '=su|(', '=Sales[su|', '=Plan!su|', '=|', '=1e|', "='My su|"])(
    'offers nothing in %s',
    (text) => expect(names(text)).toEqual([]),
  ); // prettier-ignore
});

describe('the function at the caret', () => {
  const at = (marked: string) => {
    const call = callAt(marked.replace('|', ''), marked.indexOf('|'));
    if (!call) return null;
    const names = call.args.map((i) => call.info.args[i]!.name);
    return `${call.info.name} ${names.join('|') || '-'}`;
  };
  it.each([
    ['=IF(|', 'IF logical_test'],
    ['=if(A1,|', 'IF value_if_true'],
    ['=IF(SUM(A1,B1),|', 'IF value_if_true'],
    ['=IF(SUM(A1,|', 'SUM number'],
    ['=IF(A1,(B1+|', 'IF value_if_true'],
    ['=SUM({1,2,|', 'SUM number'],
    ['=IF(",,(",|', 'IF value_if_true'],
    ['=SUMIFS(A:A,B:B,1,C:C,|', 'SUMIFS criteria'],
    ['=SUMIFS(A:A,B:B,1,|', 'SUMIFS criteria_range'],
    ['=ABS(1,|', 'ABS -'],
    ['=LET(x,|', 'LET name_value'],
    ['=LET(x,1,|', 'LET name|calculation'],
    ['=LET(x,1,y,|', 'LET name_value'],
    ['=LAMBDA(|', 'LAMBDA parameter|calculation'],
    ['=LAMBDA(a,b,|', 'LAMBDA parameter|calculation'],
    ['=MAP(|', 'MAP array'],
    ['=MAP(A1:A2,B1:B2,|', 'MAP array|lambda'],
    ['=SWITCH(A1,1,2,|', 'SWITCH value|default'],
    ['=IF(FOO(1,|', null],
    ['=IF(FOO((1,|', null],
    ['=IF(A1|,2', 'IF logical_test'],
    ['=IF(A1,2)|', null],
    ['=S|UM(1', null],
    ['IF(|', null],
  ])('%s is %s', (text, expected) => expect(at(text)).toBe(expected));
});

describe('the keyboard', () => {
  let sheet: MockSheet;
  let grid: GridController;
  const press = (key: string) =>
    pressKey(grid, { key, shiftKey: false, altKey: false, mod: false }, { rows: 9, cols: 4 });
  const type = (text: string) =>
    grid.state.edit
      ? grid.type(text, text.length, text.length)
      : grid.startEdit({ text, mode: 'enter' });
  const cell = { top: 6, left: 2, bottom: 6, right: 2 };

  beforeEach(() => {
    sheet = new MockSheet({ names: { Price: cell } });
    grid = new GridController(sheet);
  });

  it('takes the first with Tab, and adds its bracket', () => {
    type('=');
    type('=av');
    press('Tab');
    expect(grid.state.edit).toMatchObject({ text: '=AVERAGE(', start: 9, suggestions: null });
  });
  it('moves with the arrows, around the ends, and takes with Enter', () => {
    type('=av');
    press('ArrowUp');
    press('ArrowDown');
    press('ArrowDown');
    press('Enter');
    expect(grid.state.edit!.text).toBe('=AVERAGEIF(');
  });
  it('enters what was typed with Enter when nothing was chosen', () => {
    type('=price');
    press('Enter');
    expect([grid.state.edit, sheet.input(1, 1)]).toEqual([null, '=price']);
  });
  it('leaves the cell with Tab when the word is a name already', () => {
    type('=price');
    press('Tab');
    expect([grid.state.edit, sheet.input(1, 1)]).toEqual([null, '=price']);
  });
  it('closes with Escape first, and then stops typing', () => {
    type('=av');
    press('Escape');
    expect(grid.state.edit).toMatchObject({ text: '=av', suggestions: null });
    press('Escape');
    expect(grid.state.edit).toBeNull();
  });
  it('closes when the caret moves away', () => {
    type('=av');
    grid.setCaret(1, 1);
    expect(grid.state.edit!.suggestions).toBeNull();
  });
});
