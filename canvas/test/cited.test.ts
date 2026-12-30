import { describe, expect, it } from 'vitest';
import { partsOf } from '../src/cited';
import type { SheetInfo } from '../src/workbook';

const sheets = [
  { id: 'plan', name: 'Plan' },
  { id: 'next', name: "Next year's plan" },
] as SheetInfo[];
const links = (text: string, here?: string) =>
  partsOf(text, sheets, here).flatMap(({ text, place }) => (place ? [[text, place.sheet]] : []));

describe('cells in a text', () => {
  it('finds an address with its sheet', () => {
    expect(partsOf("It reads Plan!B4 and 'Next year''s plan'!A1:B2.", sheets)).toEqual([
      { text: 'It reads ' },
      {
        text: 'Plan!B4',
        place: { sheet: 'plan', range: { top: 4, left: 2, bottom: 4, right: 2 } },
      },
      { text: ' and ' },
      {
        text: "'Next year''s plan'!A1:B2",
        place: { sheet: 'next', range: { top: 1, left: 1, bottom: 2, right: 2 } },
      },
      { text: '.' },
    ]);
    expect(links('(Plan!$B$4), Plan!B5; Gone!B6')).toEqual([
      ['Plan!$B$4', 'plan'],
      ['Plan!B5', 'plan'],
    ]);
  });

  it('takes an address without a sheet for one on the sheet that the text is about', () => {
    expect(links('Why is C7 lower than B2:B9?', 'plan')).toEqual([
      ['C7', 'plan'],
      ['B2:B9', 'plan'],
    ]);
    expect(links('Why is C7 lower?')).toEqual([]);
  });

  it('leaves words alone that only look like cells', () => {
    for (const text of [
      'Q1 and H2 of FY27',
      'LOG10(5)',
      'the b2 bomber',
      'CO2x',
      'v1.A2_b',
      'ZZZ1',
      'A0',
    ])
      expect(links(text, 'plan'), text).toEqual([]);
  });

  it('finds an address with quotes or punctuation around it', () => {
    for (const text of ['Plan!B4: typed', 'Look at Plan!B4!', "see 'Plan!B4'", '"Plan!B4"?'])
      expect(links(text), text).toEqual([['Plan!B4', 'plan']]);
    expect(links('Plan!B4:total and Gone!B4:B5', 'plan')).toEqual([]);
  });

  it('takes Q1 for a cell in a formula, and leaves its texts alone', () => {
    const formula = '=G1*H1+IF(Plan!Q1="H2",FY10,"B4")';
    const found = partsOf(formula, sheets, 'next', true).filter((p) => p.place);
    expect(found.map((p) => p.text)).toEqual(['G1', 'H1', 'Plan!Q1', 'FY10']);
    for (const text of ["=SUM('Q1'!A:A)", '=SUM(Orders[Q1])', '=Orders[[#All],[Q1]]', '=[@Q1]*2'])
      expect(partsOf(text, sheets, 'plan', true), text).toEqual([{ text }]);
    expect(partsOf("='Plan'!B4", sheets, 'next', true)[1]?.text).toBe("'Plan'!B4");
  });

  it('gives the whole text back', () => {
    for (const text of ['', 'Nothing here', 'Plan!B4', 'a Plan!B4 b C5'])
      expect(partsOf(text, sheets, 'plan').map((p) => p.text).join('')).toBe(text); // prettier-ignore
  });
});
