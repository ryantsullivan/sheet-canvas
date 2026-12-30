import { colName } from '../src/address';
import type { CellStyle, Float, IconSet } from '../src/model';
import { MockSheet, type MockCell } from './MockSheet';

/** A small operating plan for a made-up company, with one of every role. */
export function planSheet(): MockSheet {
  const cells: Record<string, MockCell | string> = {
    A1: { input: 'Harbour Kayaks: five-year plan', style: { bold: true } },
    A3: { input: 'Assumptions', role: 'header' },
    A4: { input: 'Rentals in the first year', role: 'label' },
    B4: { input: '18400', role: 'input', format: 'integer' },
    A5: { input: 'Growth a year', role: 'label' },
    B5: { input: '0.08', role: 'input', format: 'percent1' },
    A6: { input: 'Price of a rental', role: 'label' },
    B6: { input: '42.5', role: 'input', format: 'decimal2' },
    A7: { input: 'Cost of a rental', role: 'label' },
    B7: { input: '19.75', role: 'input', format: 'decimal2' },
    A8: { input: 'Fixed costs', role: 'label' },
    B8: { input: '310000', role: 'input', format: 'integer' },
    A10: { input: 'Plan', role: 'header' },
    A11: { input: 'Rentals', role: 'label' },
    A12: { input: 'Revenue', role: 'label' },
    A13: { input: 'Variable costs', role: 'label' },
    A14: { input: 'Fixed costs', role: 'label' },
    A15: { input: 'Operating profit', role: 'total' },
    A16: { input: 'Margin', role: 'output' },
    A18: { input: 'Check: profit ties to its parts', role: 'label' },
    B18: { input: '=ROUND(SUM(B15:F15)-SUM(B12:F12)+SUM(B13:F14),2)=0', role: 'check' },
    A20: {
      input: 'Notes run over the empty cells beside them, and stop at the first that is not.',
    },
  };
  for (let col = 2; col <= 6; col++) {
    const [c, before] = [colName(col), colName(col - 1)];
    cells[`${c}3`] = { input: '', role: 'header' };
    cells[`${c}10`] = { input: `FY${2027 + col - 2}`, role: 'header', style: { align: 'right' } };
    cells[`${c}11`] = { input: col === 2 ? '=B4' : `=${before}11*(1+$B$5)`, role: 'calc', format: 'integer' }; // prettier-ignore
    cells[`${c}12`] = { input: `=${c}11*Price`, role: 'calc', format: 'integer' };
    cells[`${c}13`] = { input: `=${c}11*$B$7`, role: 'calc', format: 'integer' };
    cells[`${c}14`] = { input: '=$B$8', role: 'link', format: 'integer' };
    cells[`${c}15`] = { input: `=${c}12-${c}13-${c}14`, role: 'total', format: 'integer' };
    cells[`${c}16`] = { input: `=${c}15/${c}12`, role: 'output', format: 'percent1' };
  }
  return new MockSheet({
    name: 'Plan',
    widths: { 1: 220 },
    names: { Price: { top: 6, left: 2, bottom: 6, right: 2 } },
    cells,
  });
}

/** One of every way a cell can look. */
export function stylesSheet(): MockSheet {
  const words = 'Rentals in the first year, by place';
  const looks: [string, CellStyle][] = [
    ['Underline', { underline: true }],
    ['Strike', { strike: true }],
    ['Large', { size: 14 }],
    ['Fill', { fill: '#dfe8d8', color: '#223311' }],
    ['Centre', { align: 'center' }],
    ['Right', { align: 'right' }],
    ['Indent', { indent: 2 }],
    ['Top', { vertical: 'top' }],
    ['Middle', { vertical: 'middle' }],
    ['Wrap', { wrap: true }],
    ['Wrap, right', { wrap: true, align: 'right', vertical: 'top', underline: true }],
  ];
  const lines = ['thin', 'medium', 'thick', 'dashed', 'dotted', 'double'] as const;
  const cells: Record<string, MockCell | string> = {
    F2: { input: 'A header that wraps', role: 'header' },
    F4: { input: '=1=1', role: 'check' },
    F5: { input: '=1=2', role: 'check' },
    F7: { input: words, style: { fill: 'accent-soft' } },
    G7: { input: '', style: { fill: 'surface-sunken' } },
  };
  looks.forEach(([name, style], i) => {
    cells[`A${i + 2}`] = name;
    cells[`B${i + 2}`] = { input: words, style };
  });
  const sets = ['arrows3', 'arrows5', 'lights3', 'signs3', 'flags3', 'ratings5'] as const;
  const count = (set: IconSet) => (set.endsWith('5') ? 5 : 3);
  sets.forEach((set, i) => {
    for (let at = 0; at < count(set); at++)
      cells[`${'NOPQR'[at]}${i + 9}`] = { input: String(at * 1250), mark: { icon: { set, at } } };
  });
  for (let i = 0; i < 5; i++) {
    const col = 'NOPQR'[i];
    const input = String(i * 20 - 20);
    const scale = i < 2 ? { from: 'danger', to: 'surface', part: i / 2 } : { from: 'surface', to: 'success', part: (i - 2) / 2 }; // prettier-ignore
    cells[`${col}2`] = { input, mark: { scale } };
    cells[`${col}3`] = { input, mark: { scale: { from: '#ffeb84', to: '#f8696b', part: i / 4 } } };
    const bar = i ? { from: 0.25, to: 0.25 + (i - 1) / 4, color: 'accent' } : { from: 0, to: 0.25, color: 'danger' }; // prettier-ignore
    cells[`${col}5`] = { input, mark: i === 1 ? {} : { bar } };
    cells[`${col}6`] = { input, mark: { style: i > 2 ? { fill: 'delete-soft', color: 'danger', bold: true } : {} } }; // prettier-ignore
  }
  lines.forEach((line, i) => {
    const edge = { line, color: 'accent' };
    cells[`D${i * 2 + 2}`] = {
      input: line,
      style: { border: { top: edge, right: edge, bottom: edge, left: edge } },
    };
  });
  const box = { line: 'medium', color: 'danger' } as const;
  const around = { top: box, right: box, bottom: box, left: box };
  cells.A1 = { input: 'A box in the first cell', style: { border: around } };
  cells.J2 = { input: 'Merged and centred', style: { align: 'center', fill: 'accent-soft' } };
  cells.J4 = {
    input: `${words}, in one cell of six`,
    style: { wrap: true, vertical: 'middle', border: around },
  };
  cells.J8 = 'Long words stop at a merged cell';
  cells.K8 = '';
  cells.L4 = '4';
  cells.F9 = { input: 'Tall', style: { size: 36 } };
  cells.F12 = { input: 'Taller', style: { size: 36 } };
  cells.H13 = { input: 'Tallest', style: { size: 36 } };
  return new MockSheet({
    name: 'Styles',
    widths: { 2: 160 },
    merges: [
      { top: 2, left: 10, bottom: 2, right: 12 },
      { top: 4, left: 10, bottom: 6, right: 11 },
      { top: 8, left: 11, bottom: 9, right: 12 },
    ],
    heights: { 2: 40, 9: 48, 10: 48, 11: 48, 12: 60 },
    cells,
  });
}

const PLACES = ['North pier', 'Old harbour', 'Lagoon', 'River mouth', 'East beach'];
const HEADS = ['Booking', 'Date', 'Place', 'Boats', 'Hours', 'Price', 'Discount', 'Total'];

/** A long table: a header row, then a booking to a row. Each total is a formula. */
export function bookingsSheet(rows = 100_000, cols = 26, floats?: Float[]): MockSheet {
  const day = Date.UTC(2020, 0, 1) / 86_400_000;
  // A fixed scramble of the row number, so the numbers look real and never change.
  const mix = (row: number, col: number) => ((row * 2_654_435_761 + col * 40_503) >>> 7) % 1000;
  const cell = (row: number, col: number): MockCell => {
    if (row === 1)
      return { input: HEADS[col - 1] ?? `Reading ${col - 8}`, role: 'header', style: col > 3 ? { align: 'right' } : {} }; // prettier-ignore
    switch (col) {
      case 1:
        return { input: `HK-${String(row - 1).padStart(6, '0')}` };
      case 2:
        return { input: new Date((day + ((row / 40) | 0)) * 86_400_000).toISOString().slice(0, 10) }; // prettier-ignore
      case 3:
        return { input: PLACES[mix(row, 3) % PLACES.length]! };
      case 4:
        return { input: String(1 + (mix(row, 4) % 9)), role: 'input', format: 'integer' };
      case 5:
        return { input: String(1 + (mix(row, 5) % 16) / 2), role: 'input' };
      case 6:
        return { input: String(18 + mix(row, 6) / 20), role: 'input', format: 'decimal2' };
      case 7:
        return { input: String((mix(row, 7) % 4) * 0.05), role: 'input', format: 'percent1' };
      case 8:
        return { input: `=D${row}*E${row}*F${row}*(1-G${row})`, role: 'calc', format: 'decimal2' };
      default:
        return { input: String(mix(row, col) * 13.37), format: 'decimal2' };
    }
  };
  return new MockSheet({
    name: 'Bookings',
    rows: Math.max(rows, 1000),
    cols,
    frozen: { rows: 1, cols: 1 },
    widths: { 3: 120 },
    ...(floats && { floats }),
    generate: { range: { top: 1, left: 1, bottom: rows, right: cols }, cell },
  });
}
