import { memo, useId, type ReactNode } from 'react';
import { cellName, colName, contains, single } from './address';
import type { Axis } from './axis';
import type { GridState } from './controller';
import { isFormula } from './formula';
import { headerAt, inTotals, type Range, type SheetSource } from './model';
import type { GridOverlay } from './paint';
import { describeIcon } from './marks';
import { isSelected } from './selection';

const KINDS: Record<string, string> = {
  input: 'input',
  output: 'output',
  check: 'check',
  total: 'total',
};

/** A cell in words: its value, its formula, what it is for, and anything an overlay has to say. */
export function describeCell(
  sheet: SheetSource,
  overlays: readonly GridOverlay[],
  row: number,
  col: number,
  area: Range = single({ row, col }),
): string {
  const view = sheet.cell(row, col);
  const input = view ? sheet.input(row, col) : '';
  const check = view?.mark?.check;
  const shown = view?.mark?.spark?.words ?? (view?.text || 'empty');
  const parts = [check === undefined ? shown : `checkbox, ${check ? 'ticked' : 'not ticked'}`];
  if (view?.kind === 'error') parts.push('error');
  if (isFormula(input)) parts.push(`formula ${input}`);
  if (view?.role && KINDS[view.role]) parts.push(KINDS[view.role]!);
  if (view?.mark?.icon) parts.push(describeIcon(view.mark.icon));
  const limit = sheet.limits?.().find(({ range }) => contains(range, row, col));
  const { table } = view ?? {};
  if (table && table !== 'band' && table !== 'row' && table !== view?.role)
    parts.push(table === 'header' ? 'table header' : 'table total');
  if (table === 'header') {
    const header = headerAt(sheet, { row, col });
    if (header) parts.push(header.filtered ? 'filtered, has a menu' : 'has a menu');
  }
  if (limit?.limit.type === 'list' || inTotals(sheet, { row, col }))
    parts.push('has a list of choices');
  // A mark on any part of a merged cell is on all of it.
  const { bottom, right } = area;
  const words = new Set<string>();
  for (const o of overlays)
    for (let r = area.top; o.describe && r <= Math.min(bottom, area.top + 99); r++)
      for (let c = area.left; c <= Math.min(right, area.left + 99); c++) {
        const said = o.describe(r, c);
        if (said) words.add(said);
      }
  parts.push(...words);
  return parts.join(', ');
}

/**
 * The rows and columns to mirror: the frozen ones, the ones in view, and the active cell's, even when
 * it is hidden, since its text field holds the focus.
 */
export function mirrored(seen: Range, state: GridState): { rows: number[]; cols: number[] } {
  const { frozen, selection, rows, cols } = state;
  const list = (from: number, to: number, still: number, active: number, shown: (i: number) => boolean) => {
    const all = new Set<number>([active]);
    for (let i = 1; i <= still; i++) all.add(i);
    for (let i = from; i <= to; i++) all.add(i);
    return [...all].filter((i) => i === active || shown(i)).sort((a, b) => a - b);
  }; // prettier-ignore
  return {
    rows: list(seen.top, seen.bottom, frozen.rows, selection.active.row, (i) => !!rows.sizeOf(i)),
    cols: list(seen.left, seen.right, frozen.cols, selection.active.col, (i) => !!cols.sizeOf(i)),
  };
}

interface RowProps {
  sheet: SheetSource;
  version: number;
  overlays: readonly GridOverlay[];
  row: number;
  /** The columns, joined, so a row is only drawn again when they change. */
  cols: string;
  /** Which of the columns are selected, as a string of 0 and 1. */
  selected: string;
  /** For each column, the merged cell that starts there as `top left bottom right`, or `-` under one. */
  merged: string;
  readOnly: boolean;
  activeCol: number | null;
  /** What the outline has at this row. */
  outline: string;
  children?: ReactNode;
}

/** The groups that open or close at a row or column, for its header. */
function describeGroups(
  axis: Axis,
  at: number,
  name: (from: number, to: number) => string,
): string {
  return axis.groups
    .filter((g) => axis.buttonOf(g) === at)
    .map((g) => `, ${name(g.from, g.to)} grouped, ${g.closed ? 'closed' : 'open'}`)
    .join('');
}
const rowsName = (from: number, to: number) => (from === to ? `row ${from}` : `rows ${from} to ${to}`); // prettier-ignore
const colsName = (from: number, to: number) =>
  from === to ? `column ${colName(from)}` : `columns ${colName(from)} to ${colName(to)}`;

const Row = memo(function Row(p: RowProps) {
  const cols = p.cols.split(',').map(Number);
  const merged = p.merged.split(',');
  return (
    <div role="row" aria-rowindex={p.row + 1}>
      <div role="rowheader" aria-colindex={1}>
        {p.row}
        {p.outline}
      </div>
      {cols.map((col, i) => {
        if (merged[i] === '-') return null;
        const [top = p.row, left = col, bottom = top, right = left] = merged[i] ? merged[i].split(' ').map(Number) : []; // prettier-ignore
        const area = { top, left, bottom, right };
        return (
          <div
            key={col}
            role="gridcell"
            aria-colindex={col + 1}
            aria-rowspan={merged[i] ? bottom - p.row + 1 : undefined}
            aria-colspan={merged[i] ? right - col + 1 : undefined}
            aria-selected={p.selected[i] === '1'}
            aria-readonly={p.readOnly || undefined}
            data-cell={cellName({ row: top, col: left })}
          >
            {col === p.activeCol ? p.children : describeCell(p.sheet, p.overlays, top, left, area)}
          </div>
        );
      })}
    </div>
  );
});

/**
 * The grid for screen readers: real rows and cells for what is in view, out of sight behind the canvas.
 * The active cell holds the text field that has the focus, so moving to a cell reads it out, and typing
 * in any language starts in a field that is already there.
 */
export function Mirror({
  sheet,
  state,
  seen,
  version,
  overlays,
  readOnly,
  label,
  children,
}: {
  sheet: SheetSource;
  state: GridState;
  seen: Range;
  version: number;
  overlays: readonly GridOverlay[];
  readOnly: boolean;
  label: string;
  /** The active cell's text field. */
  children: ReactNode;
}) {
  const { rows, cols } = mirrored(seen, state);
  const { selection } = state;
  const ends = [rows[0]!, rows.at(-1)!, cols[0]!, cols.at(-1)!] as const;
  const merges = state.merges.touching({ top: ends[0], bottom: ends[1], left: ends[2], right: ends[3] }); // prettier-ignore
  const mergedIn = (row: number, y: number) =>
    cols.map((col, x) => {
      const m = merges.at({ row, col });
      if (!m) return '';
      // The first of its cells here stands for all of it.
      if (rows[y - 1]! >= m.top || cols[x - 1]! >= m.left) return '-';
      return `${m.top} ${m.left} ${m.bottom} ${m.right}`;
    });
  const joined = cols.join(',');
  const help = useId();
  return (
    <div
      role="grid"
      aria-label={label}
      aria-rowcount={state.rows.count + 1}
      aria-colcount={state.cols.count + 1}
      aria-multiselectable="true"
      aria-readonly={readOnly || undefined}
      aria-describedby={help}
      className="sg-mirror"
    >
      <span id={help} hidden>
        Press Escape, then Tab, to leave the grid.
      </span>
      <div role="row" aria-rowindex={1}>
        <div role="columnheader" aria-colindex={1}>
          Row
        </div>
        {cols.map((col) => (
          <div key={col} role="columnheader" aria-colindex={col + 1}>
            {colName(col)}
            {describeGroups(state.cols, col, colsName)}
          </div>
        ))}
      </div>
      {rows.map((row, y) => {
        const active = row === selection.active.row;
        return (
          <Row
            key={row}
            sheet={sheet}
            version={version}
            overlays={overlays}
            row={row}
            outline={describeGroups(state.rows, row, rowsName)}
            cols={joined}
            selected={cols.map((col) => (isSelected(selection, row, col) ? 1 : 0)).join('')}
            merged={merges.ranges.length ? mergedIn(row, y).join(',') : ''}
            readOnly={readOnly}
            activeCol={active ? selection.active.col : null}
          >
            {active ? children : undefined}
          </Row>
        );
      })}
    </div>
  );
}

/** What to say when more than one cell is selected; nothing for one, which reads itself out. */
export function describeSelection({ selection, rows, cols, merges }: GridState): string {
  if (selection.ranges.length > 1) return `${selection.ranges.length} ranges selected`;
  const r = selection.ranges[0]!;
  if (merges.isOne(r)) return '';
  if (r.bottom >= rows.count && r.right >= cols.count && r.top === 1 && r.left === 1)
    return 'The whole sheet is selected';
  if (r.left === 1 && r.right >= cols.count)
    return r.top === r.bottom ? `Row ${r.top} selected` : `Rows ${r.top} to ${r.bottom} selected`;
  if (r.top === 1 && r.bottom >= rows.count)
    return r.left === r.right
      ? `Column ${colName(r.left)} selected`
      : `Columns ${colName(r.left)} to ${colName(r.right)} selected`;
  const ends = [single({ row: r.top, col: r.left }), single({ row: r.bottom, col: r.right })];
  const [a, b] = ends.map((e) => cellName({ row: e.top, col: e.left }));
  return `${a} to ${b} selected`;
}
