import { StrictMode, useMemo, useRef } from 'react';
import { createRoot } from 'react-dom/client';
import { TooltipProvider } from '@canvas/design';
import '@canvas/design/styles.css';
import '../src/grid.css';
import './demo.css';
import { FormulaBar, Grid, useGrid, type Float, type GridHandle, type GridOverlay } from '../src';
import { bookingsSheet, planSheet, stylesSheet } from '../mock';

// ?sheet=plan|bookings|styles, &rows=100000, &theme=light|dark, &overlays=1, &readonly=1, &floats=1
const query = new URLSearchParams(location.search);
const theme = query.get('theme');
if (theme) document.documentElement.dataset.theme = theme;

/** Stand-ins for what Claude will draw, to try the places overlays plug into. */
const OVERLAYS: GridOverlay[] = [
  {
    id: 'presence',
    draw: (f) => f.outline({ top: 11, left: 2, bottom: 13, right: 6 }, { color: 'var(--color-claude)', tint: 0.08 }), // prettier-ignore
    describe: (row, col) =>
      row >= 11 && row <= 13 && col >= 2 && col <= 6 ? 'the AI is working here' : null,
  },
  {
    id: 'audit',
    draw: (f) => f.mark({ row: 14, col: 2 }, 'var(--color-warning)'),
    describe: (row, col) => (row === 14 && col === 2 ? 'audit finding' : null),
  },
];

/** Two things that float: one over the cells, and one that begins in the frozen row. */
const FLOATS: Float[] = [
  { id: 'boats', label: 'Boats', cell: { row: 4, col: 4 }, width: 300, height: 180 },
  { id: 'hours', label: 'Hours', cell: { row: 1, col: 9 }, width: 240, height: 160 },
];

function Demo() {
  const sheet = useMemo(
    () =>
      query.get('sheet') === 'bookings'
        ? bookingsSheet(Number(query.get('rows') ?? 100_000), 26, query.has('floats') ? FLOATS : [])
        : query.get('sheet') === 'styles'
          ? stylesSheet()
          : planSheet(),
    [],
  );
  const grid = useGrid(sheet, query.has('readonly'));
  const handle = useRef<GridHandle>(null);
  Object.assign(window, { sheet, grid, handle });
  return (
    <main className="demo">
      <h1 className="dc-sr-only">Spreadsheet grid</h1>
      <FormulaBar grid={grid} />
      <div className="demo-grid">
        <Grid
          ref={handle}
          grid={grid}
          label={sheet.name}
          renderFloat={(float) => (
            <div className="demo-float">
              {float.label} <button type="button">More</button>
              <div tabIndex={0} role="group" aria-label={`Inside ${float.label}`} />
            </div>
          )}
          {...(query.has('overlays') ? { overlays: OVERLAYS } : {})}
        />
      </div>
    </main>
  );
}

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <TooltipProvider>
      <Demo />
    </TooltipProvider>
  </StrictMode>,
);
