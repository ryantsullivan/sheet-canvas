# @sheet-canvas/grid

The spreadsheet grid of sheet-canvas: cells drawn on a canvas, a real text field over the active cell,
and real rows and cells for screen readers. It knows nothing about files, servers or the calculation
library. It draws and edits anything that implements `SheetSource` (`src/model.ts`).

```tsx
const grid = useGrid(sheet); // one controller for each sheet
<FormulaBar grid={grid} />
<Grid grid={grid} label={sheet.name} look={kit} overlays={overlays} />
```

Import `@canvas/design/styles.css` and `@sheet-canvas/grid/styles.css` once.

## Parts

| File                                   | What it does                                                                                            |
| -------------------------------------- | ------------------------------------------------------------------------------------------------------- |
| `model.ts`                             | `SheetSource`: what the grid needs from a sheet. Synchronous; rows and columns count from one           |
| `controller.ts`, `keyboard.ts`         | Everything the grid can do, with no DOM: selection, editing, commands, Excel's keys                     |
| `formula.ts`                           | Finds references in a formula to colour, point at, make absolute (F4) and move when copied              |
| `suggest.ts`, `functions.ts`           | What to offer while a formula is typed, and the arguments of the function at the caret                  |
| `fill.ts`, `clipboard.ts`              | Series for the fill handle; text and HTML to and from other spreadsheets                                |
| `axis.ts`, `viewport.ts`               | Row and column sizes; where a cell is on the screen, with frozen panes                                  |
| `Floats.tsx`                           | Places what floats over the cells, and moves and resizes it                                             |
| `paint.ts`                             | Draws a frame, and gives overlays what they draw with                                                   |
| `Grid.tsx`, `Mirror.tsx`, `FormulaBar` | The elements: scrolling, the pointer, the text field, and the grid for screen readers                   |
| `mock/`                                | `MockSheet`, an in-memory sheet with a small calculator, for the demo and the tests                     |
| `fonts/sheet-figures.woff2`            | Inter's equal-width digits, since a canvas cannot turn them on (`scripts/build-figures.py` rebuilds it) |

## How cells look

A `CellStyle` has the shape of a style in the workbook's `styles.json` and in a kit's `sheet.json`, so
neither needs translating. `look` takes the kit as `crates/sheet-kit` writes it: `roles`, `failedCheck`,
`font` and `colors`. Colours are token names, and the kit's own values win over the page's inside the
cells. The headers, the selection and the formula bar always keep the page's colours.

## Overlays

Suggestions, Claude's presence, dependency paths and audit findings are overlays: objects with an
`id`, a `draw(frame)` and, for screen readers, a `describe(row, col)`. The frame can `outline` a range,
`mark` a cell's corner, or hand over the canvas clipped to each pane `within` a range. Pass a new array
to `overlays` when one changes. For a card beside a cell, use `onHover`, `rectOf` on the grid's handle
and `children`; `onView` says when to move it. `announce` tells screen readers what Claude did.

## What floats

A sheet's `floats()` are things that lie over its cells, such as charts: each has the cell its corner is
on and a size in pixels. The page draws what is in one, with `renderFloat`. The grid places them in the
same frame as the cells, and moves, resizes and removes them with the pointer or the keyboard, as `place`
and `lift` edits. Ctrl+Alt+5 goes to the first one. A part that has its own use for the pointer, such as
a table that scrolls, says so with `data-own-pointer`.

## Working on it

- `pnpm --filter @sheet-canvas/grid demo`, then open http://127.0.0.1:4770/. Add
  `?sheet=bookings&rows=100000`, `&theme=dark`, `&overlays=1`, `&floats=1` or `&readonly=1`.
- `pnpm --filter @sheet-canvas/grid test:e2e` runs the browser tests, with
  `PW_CHROMIUM_PATH=/opt/pw-browsers/chromium` where Chromium is already installed.
- `pnpm --filter @sheet-canvas/grid bench` measures scrolling through 100,000 rows.

## Limits to know about

- Excel on the desktop gives a browser only values, never formulas. A paste from it brings values;
  opening the `.xlsx` is the way to bring a model. Copies from this grid keep their formulas, as do
  copies from spreadsheets that mark formulas in their HTML.
- Past about 600,000 rows the scrollbar covers more than one pixel of the sheet per pixel, because
  browsers limit how tall an element can be.
