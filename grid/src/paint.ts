import { colName, contains, intersect, single } from './address';
import type { GridState } from './controller';
import { rangesRead } from './formula';
import {
  headerAt,
  isFilled,
  type Cell,
  type BorderLine,
  type CellStyle,
  type CellView,
  type Edge,
  type Range,
  type SheetSource,
} from './model';
import {
  CHECK,
  HUES,
  ICON,
  ICON_ROOM,
  PILL,
  TINT,
  barUnder,
  blend,
  drawCheck,
  drawIcon,
  drawSpark,
  textOn,
} from './marks';
import type { Merges } from './merges';
import { coversCols, coversRows, last } from './selection';
import { sliced, textOf, wordStyle, type Run, type WordLook } from './words';
import {
  PAD_Y,
  FONT,
  fontOf,
  lineOf,
  pixelsOf,
  refColor,
  shownStyle,
  type Palette,
  type SheetLook,
} from './theme';
import { LANE, type Pane, type Rect, type Viewport } from './viewport';

const PAD = 6;
/** How much closer together the digits of a number are drawn before it shows as #. */
const NARROWEST = 0.8;
/** The room above and below a cell's text. */
const INDENT = 9;
/** How many empty cells to the left are searched for text that runs into view. */
const REACH = 24;
export const HANDLE = 7;

export interface OutlineOptions {
  color: string;
  /** Line width in CSS pixels. */
  width?: number;
  dashed?: boolean;
  /** Fills the range with the colour at this strength, from 0 to 1. */
  tint?: number;
}

/** What an overlay draws with. Places come from the viewport; colours may be design tokens. */
export interface GridFrame {
  ctx: CanvasRenderingContext2D;
  view: Viewport;
  color(value: string): string;
  /** Outlines a range across frozen panes, clipped to the cells. */
  outline(range: Range, options: OutlineOptions): void;
  /** A small mark in a cell's corner, such as an audit finding or a comment. */
  mark(cell: Cell, color: string, corner?: 'top-left' | 'top-right'): void;
  /** Runs `draw` once per pane that shows part of the range, clipped to that pane. */
  within(range: Range, draw: (rect: Rect, pane: Pane) => void): void;
}

/**
 * Something drawn with the cells: Claude's presence, a suggestion, a dependency path, an audit finding.
 * Give the grid a new array when an overlay changes, and it repaints.
 */
export interface GridOverlay {
  id: string;
  draw(frame: GridFrame): void;
  /** Words for a cell the overlay marks, read out after its value: colour is never the only sign. */
  describe?(row: number, col: number): string | null;
}

/** Where words that lead somewhere were drawn. */
export interface DrawnLink extends Rect {
  cell: Cell;
  link: string;
}

export interface Scene {
  /** Takes the links of words, as they are drawn. */
  links?: DrawnLink[];
  ctx: CanvasRenderingContext2D;
  view: Viewport;
  state: GridState;
  sheet: SheetSource;
  palette: Palette;
  look: SheetLook;
  overlays: readonly GridOverlay[];
  /** Physical pixels to a CSS pixel. */
  ratio: number;
  readOnly: boolean;
  /** Whether the grid has the focus; the selection is quieter when it does not. */
  focused: boolean;
}

/**
 * What the canvas is set to. Asking a canvas for its font, or setting the one it has, costs about as
 * much as drawing a word, so the grid remembers instead.
 */
const pen = { font: '', align: '', color: '' };
const lift = (): void => void (pen.font = pen.align = pen.color = '');

function setFont(ctx: CanvasRenderingContext2D, font: string): void {
  if (pen.font !== font) ctx.font = pen.font = font;
}
function setAlign(ctx: CanvasRenderingContext2D, align: CanvasTextAlign): void {
  if (pen.align !== align) ctx.textAlign = pen.align = align;
}
function setColor(ctx: CanvasRenderingContext2D, color: string): void {
  if (pen.color !== color) ctx.fillStyle = pen.color = color;
}

const widths = new Map<string, Map<string, number>>();

/** The width of a text, measured once for each font. */
export function textWidth(ctx: CanvasRenderingContext2D, font: string, text: string): number {
  let known = widths.get(font);
  if (!known) widths.set(font, (known = new Map()));
  let width = known.get(text);
  if (width === undefined) {
    setFont(ctx, font);
    width = ctx.measureText(text).width;
    if (known.size > 50_000) known.clear();
    known.set(text, width);
  }
  return width;
}

/** Forgets measured widths, once the web fonts have loaded. */
export const forgetWidths = (): void => {
  widths.clear();
  broken.clear();
  brokenRuns = new WeakMap();
};

const broken = new Map<string, string[]>();

/** Breaks text into lines between words, or inside a word that has no room of its own. */
export function wrapLines(
  ctx: CanvasRenderingContext2D,
  font: string,
  text: string,
  room: number,
): string[] {
  const key = `${room} ${font} ${text}`;
  const known = broken.get(key);
  if (known) return known;
  const lines = breakLines(text, (part) => textWidth(ctx, font, part) <= room).map(({ line }) => line); // prettier-ignore
  if (broken.size > 5000) broken.clear();
  broken.set(key, lines);
  return lines;
}

/** `fits` gets a part of the text, and where it starts. */
function breakLines(
  text: string,
  fits: (part: string, at: number) => boolean,
): { line: string; at: number }[] {
  const lines: { line: string; at: number }[] = [];
  let at = 0;
  for (const paragraph of text.split('\n')) {
    let line = '';
    const take = (end: string) => {
      lines.push({ line: end, at });
      at += line.length;
    };
    for (const word of paragraph.split(/(?<=[ -])/)) {
      if (!line || fits((line + word).trimEnd(), at)) line += word;
      else {
        take(line.trimEnd());
        line = word;
      }
      while (line.length > 1 && !fits(line.trimEnd(), at)) {
        let end = 1;
        while (fits(line.slice(0, end + 1), at)) end++;
        const rest = line.slice(end);
        line = line.slice(0, end);
        take(line);
        line = rest;
      }
    }
    take(line.trimEnd());
    at++;
  }
  return lines;
}

/** A piece of a line with one look, as it is drawn. */
interface Piece {
  text: string;
  look: WordLook;
  style: CellStyle;
  font: string;
}

const piecesOf = (runs: readonly Run[], style: CellStyle, look: SheetLook): Piece[] =>
  runs.map((run) => {
    const own = wordStyle(style, run);
    return { text: run.text, look: run, style: own, font: fontOf(own, look) };
  });

const lengthOf = (ctx: CanvasRenderingContext2D, pieces: readonly Piece[]): number =>
  pieces.reduce((all, { font, text }) => all + textWidth(ctx, font, text), 0);

let brokenRuns = new WeakMap<readonly Run[], { key: string; lines: Run[][] }>();

/** The lines of a text whose words look different, piece by piece. */
function wrapRuns(
  ctx: CanvasRenderingContext2D,
  runs: readonly Run[],
  style: CellStyle,
  look: SheetLook,
  room: number,
): Run[][] {
  const key = `${room} ${fontOf(style, look)}`;
  const known = brokenRuns.get(runs);
  if (known?.key === key) return known.lines;
  const fits = (part: string, at: number) =>
    lengthOf(ctx, piecesOf(sliced(runs, at, at + part.length), style, look)) <= room;
  const lines = breakLines(textOf(runs), fits).map(({ line, at }) => sliced(runs, at, at + line.length)); // prettier-ignore
  brokenRuns.set(runs, { key, lines });
  return lines;
}

/** The room that the button of a table's header takes, and the least that its cell needs to have one. */
const HEADER_BUTTON = 18;
const BUTTON_CELL = 32;

/** Where the button of a table's header is in its cell, or null where there is no room. */
export const headerButton = ({ x, y, width, height }: Rect): Rect | null =>
  width < BUTTON_CELL
    ? null
    : {
        x: x + width - HEADER_BUTTON - 1,
        y: y + Math.max(0, height - HEADER_BUTTON - 1),
        width: HEADER_BUTTON,
        height: Math.min(HEADER_BUTTON, height),
      };

/** An arrow down, or a funnel where the column chooses the rows that show. */
function paintButton({ ctx, palette }: Scene, cell: Rect, filtered: boolean, ink: string): void {
  const button = headerButton(cell);
  if (!button) return;
  const [x, y] = [button.x + button.width / 2, button.y + button.height / 2];
  ctx.save();
  ctx.beginPath();
  if (filtered) {
    ctx.fillStyle = palette.cell('accent');
    ctx.moveTo(x - 5.5, y - 5);
    ctx.lineTo(x + 5.5, y - 5);
    ctx.lineTo(x + 1.5, y);
    ctx.lineTo(x + 1.5, y + 5);
    ctx.lineTo(x - 1.5, y + 3.5);
    ctx.lineTo(x - 1.5, y);
    ctx.fill();
  } else {
    ctx.strokeStyle = ink;
    ctx.lineWidth = 1.5;
    ctx.lineCap = ctx.lineJoin = 'round';
    ctx.moveTo(x - 3.5, y - 1.5);
    ctx.lineTo(x, y + 2);
    ctx.lineTo(x + 3.5, y - 1.5);
    ctx.stroke();
  }
  ctx.restore();
}

/** How tall a row must be to show a cell whole. */
export function neededHeight(
  ctx: CanvasRenderingContext2D,
  view: CellView,
  look: SheetLook,
  width: number,
): number {
  const style = shownStyle(view, look);
  const line = lineOf(pixelsOf(style, look));
  const button = view.table === 'header' && width >= BUTTON_CELL ? HEADER_BUTTON : 0;
  const beside = (view.mark?.icon ? ICON_ROOM : 0) + (view.mark?.pill ? PILL * 2 : 0);
  const room = width - PAD * 2 - button - (style.indent ?? 0) * INDENT - beside;
  const lines = !style.wrap || view.kind !== 'text' ? 1 : view.words ? wrapRuns(ctx, view.words, style, look, room).length : wrapLines(ctx, fontOf(style, look), view.text, room).length; // prettier-ignore
  return lines * line + PAD_Y * 2;
}

/** The width that a small chart in a cell gets. `SPARK` in `sheet-live` is the same. */
const SPARK = 96;

/** How wide a column must be to show a cell on one line. */
export function neededWidth(
  ctx: CanvasRenderingContext2D,
  view: CellView,
  look: SheetLook,
): number {
  if (view.mark?.check !== undefined) return CHECK + PAD * 2;
  if (view.mark?.spark) return SPARK;
  const style = shownStyle(view, look);
  const long = view.words
    ? lengthOf(ctx, piecesOf(view.words, style, look))
    : textWidth(ctx, fontOf(style, look), view.text);
  return (
    Math.ceil(long) +
    PAD * 2 +
    2 +
    (style.indent ?? 0) * INDENT +
    (view.table === 'header' ? HEADER_BUTTON : 0) +
    (view.mark?.icon ? ICON_ROOM : 0) +
    (view.mark?.pill ? PILL * 2 : 0)
  );
}

export function paint(scene: Scene): void {
  const { ctx, view, palette, ratio, overlays } = scene;
  palette.dress(scene.look);
  ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
  ctx.textBaseline = 'middle';
  ctx.fillStyle = palette.cell('surface');
  ctx.fillRect(0, 0, view.width, view.height);
  // Everything is drawn every frame. Moving the last frame's picture along and drawing only the new
  // strip is slower, not faster: copying a canvas costs more than its text, whose shapes are cached.
  for (const pane of view.panes) {
    if (!pane.cells) continue;
    ctx.save();
    clipTo(ctx, pane);
    // Text to the left may run into view, up to a merged cell.
    const { cells } = pane;
    const merges = scene.state.merges.touching({ ...cells, left: cells.left - REACH });
    paintCells(scene, pane, cells, merges);
    lift();
    paintText(scene, pane, cells, merges);
    ctx.restore();
  }
  const frame = frameOf(scene);
  paintSelection(scene, frame);
  for (const o of overlays) guarded(ctx, () => o.draw(frame));
  paintHeaders(scene);
}

function guarded(ctx: CanvasRenderingContext2D, draw: () => void): void {
  ctx.save();
  draw();
  ctx.restore();
}

function clipTo(ctx: CanvasRenderingContext2D, r: Rect): void {
  ctx.beginPath();
  ctx.rect(r.x, r.y, r.width, r.height);
  ctx.clip();
}

/** Grid lines and cell backgrounds. */
function paintCells(
  { ctx, view, sheet, palette, look, ratio }: Scene,
  pane: Pane,
  cells: Range,
  merges: Merges,
): void {
  const line = 1 / ratio;
  const right = Math.min(pane.x + pane.width, view.cols.end(cells.right) - pane.dx);
  const bottom = Math.min(pane.y + pane.height, view.rows.end(cells.bottom) - pane.dy);
  ctx.fillStyle = palette.color('var(--color-border)');
  // One pixel at the end of each cell, whatever the screen's pixel ratio.
  const snap = (v: number) => Math.round(v * ratio) / ratio - line;
  const lines = sheet.gridlines?.() ?? true;
  for (let col = cells.left; lines && col <= cells.right; col++)
    if (view.cols.sizeOf(col)) ctx.fillRect(snap(view.cols.end(col) - pane.dx), pane.y, line, bottom - pane.y); // prettier-ignore
  for (let row = cells.top; lines && row <= cells.bottom; row++)
    if (view.rows.sizeOf(row)) ctx.fillRect(pane.x, snap(view.rows.end(row) - pane.dy), right - pane.x, line); // prettier-ignore

  const borders: { edge: Edge; border: BorderLine; x: number; y: number; w: number; h: number; text: string }[] = []; // prettier-ignore
  const any = merges.ranges.length > 0;
  for (let row = cells.top; row <= cells.bottom; row++) {
    const h = view.rows.sizeOf(row);
    if (!h) continue;
    const y = view.rows.start(row) - pane.dy;
    for (let col = cells.left; col <= cells.right; col++) {
      const w = view.cols.sizeOf(col);
      const cell = w ? sheet.cell(row, col) : null;
      if (!cell || (any && merges.at({ row, col }))) continue;
      const style = shownStyle(cell, look);
      const fill = fillOf(cell, style, palette);
      const bar = cell.mark?.bar;
      if (!fill && !style.border && !bar) continue;
      const x = view.cols.start(col) - pane.dx;
      if (fill) {
        ctx.fillStyle = fill;
        ctx.fillRect(snap(x), snap(y), snap(x + w) - snap(x) + line, snap(y + h) - snap(y) + line);
      }
      if (bar) paintBar(ctx, palette, bar, style, fill, { x, y, width: w, height: h });
      if (style.border)
        for (const edge of EDGES) {
          const border = style.border[edge];
          if (border) borders.push({ edge, border, x, y, w, h, text: style.color ?? 'text' });
        }
    }
  }
  for (const m of merges.ranges) {
    const { x, y, width: w, height: h } = view.rectIn(pane, m);
    if (!w || !h) continue;
    const cell = sheet.cell(m.top, m.left);
    const style = cell ? shownStyle(cell, look) : {};
    // Over the lines between the cells it is made of. Without a fill, the ones around it stay.
    const fill = cell && fillOf(cell, style, palette);
    const edge = fill ? 0 : line;
    ctx.fillStyle = fill ?? palette.cell('surface');
    ctx.fillRect(snap(x) + edge, snap(y) + edge, snap(x + w) - snap(x) + line - 2 * edge, snap(y + h) - snap(y) + line - 2 * edge); // prettier-ignore
    if (cell?.mark?.bar)
      paintBar(ctx, palette, cell.mark.bar, style, fill, { x, y, width: w, height: h });
    for (const edge of EDGES) {
      const border = style.border?.[edge];
      if (border) borders.push({ edge, border, x, y, w, h, text: style.color ?? 'text' });
    }
  }
  // Borders lie on the grid lines, over the fills of the cells on both sides.
  for (const { edge, border, x, y, w, h, text } of borders) {
    ctx.fillStyle = palette.cell(border.color ?? text);
    const flat = edge === 'top' || edge === 'bottom';
    const end = edge === 'top' ? y : edge === 'bottom' ? y + h : edge === 'left' ? x : x + w;
    // The first cells of a pane have no line before them to draw on, so theirs is just inside.
    const start = flat ? pane.y : pane.x;
    const at = Math.abs(end - start) < 0.5 ? start : snap(end);
    const [from, to] = flat ? [snap(x), snap(x + w) + line] : [snap(y), snap(y + h) + line];
    const stroke = (offset: number, thick: number, dash = 0) => {
      const step = dash ? dash * 2 : to - from;
      for (let p = from; p < to; p += step) {
        const size = Math.min(dash || to - from, to - p);
        if (flat) ctx.fillRect(p, at + offset, size, thick);
        else ctx.fillRect(at + offset, p, thick, size);
      }
    };
    if (border.line === 'double') {
      stroke(-1, line);
      stroke(1, line);
    } else if (border.line === 'dashed') stroke(0, line, 4);
    else if (border.line === 'dotted') stroke(0, line, 1);
    else if (border.line === 'medium') stroke(line - 1, 2 * Math.max(line, 0.75));
    else if (border.line === 'thick') stroke(-1, 3);
    else stroke(0, line);
  }
}

/** The colour behind a cell's text, or null for none. */
function fillOf(cell: CellView, style: CellStyle, palette: Palette): string | null {
  // The system's own colours have one ground for text.
  if (palette.forced()) return null;
  const scale = cell.mark?.scale;
  if (scale) return blend(palette.cell(scale.from), palette.cell(scale.to), scale.part);
  return style.fill ? palette.cell(style.fill) : null;
}

function paintBar(
  ctx: CanvasRenderingContext2D,
  palette: Palette,
  bar: { from: number; to: number; color: string },
  style: CellStyle,
  fill: string | null,
  cell: Rect,
): void {
  if (palette.forced()) return;
  const text = palette.cell(style.color ?? 'text');
  ctx.fillStyle = barUnder(palette.cell(bar.color), text, fill ?? palette.cell('surface'));
  const width = cell.width - 4;
  ctx.fillRect(cell.x + 1 + width * bar.from, cell.y + 2, Math.max(1, width * (bar.to - bar.from)), cell.height - 5);
} // prettier-ignore

const EDGES: Edge[] = ['left', 'top', 'right', 'bottom'];

/** A small chart has no text, and an icon or a checkbox shows too where the number format hides the number. */
const shows = (cell: CellView | null): cell is CellView =>
  !!cell?.text || !!cell?.mark?.icon || !!cell?.mark?.spark || hasCheck(cell);
const hasCheck = (cell: CellView | null): boolean => cell?.mark?.check !== undefined;

function paintText(scene: Scene, pane: Pane, cells: Range, merges: Merges): void {
  const { view, sheet } = scene;
  const any = merges.ranges.length > 0;
  for (let row = cells.top; row <= cells.bottom; row++) {
    if (!view.rows.sizeOf(row)) continue;
    // Text that starts out of sight to the left may still run into view.
    if (!isFilled(sheet.cell(row, cells.left))) {
      const stop = Math.max(1, cells.left - REACH);
      for (let col = cells.left - 1; col >= stop; col--) {
        if (any && merges.at({ row, col })) break;
        if (!view.cols.sizeOf(col)) continue;
        const cell = sheet.cell(row, col);
        if (!isFilled(cell)) continue;
        if (cell.kind === 'text') paintCell(scene, pane, row, col, cell, merges);
        break;
      }
    }
    for (let col = cells.left; col <= cells.right; col++) {
      const cell = view.cols.sizeOf(col) ? sheet.cell(row, col) : null;
      if (shows(cell) && !(any && merges.at({ row, col })))
        paintCell(scene, pane, row, col, cell, merges);
    }
  }
  for (const m of merges.ranges) {
    const cell = sheet.cell(m.top, m.left);
    if (shows(cell) && intersect(m, cells)) paintCell(scene, pane, m.top, m.left, cell, merges, m);
  }
}

function paintCell(
  scene: Scene,
  pane: Pane,
  row: number,
  col: number,
  cell: CellView,
  merges: Merges,
  merged: Range | null = null,
): void {
  const { ctx, view, sheet, palette, look, state, ratio } = scene;
  const { edit } = state;
  if (edit && edit.place === 'cell' && edit.cell.row === row && edit.cell.col === col) return;
  const style = shownStyle(cell, look);
  const font = fontOf(style, look);
  const pixels = pixelsOf(style, look);
  const tall = lineOf(pixels);
  const box = view.rectIn(pane, merged ?? single({ row, col }));
  const { x, y, height: h } = box;
  if (merged && (!box.width || !h)) return;
  const check = cell.mark?.check;
  if (check !== undefined) {
    ctx.save();
    clipTo(ctx, box);
    drawCheck(ctx, check, box, (c) => palette.cell(c));
    ctx.restore();
    return lift();
  }
  // Without edits only a filter is worth telling. The text keeps clear of the button.
  const header = cell.table === 'header' ? headerAt(sheet, { row, col }) : null;
  const button = !!header && (header.filtered || !scene.readOnly) && !!headerButton(box);
  const w = box.width - (button ? HEADER_BUTTON : 0);
  const own = cell.kind === 'number' ? 'right' : cell.kind === 'text' ? 'left' : 'center';
  // The number of a bar is not written over it.
  if (cell.mark?.spark)
    return drawSpark(ctx, cell.mark.spark, { x, y, width: w, height: h }, (token) =>
      palette.cell(token),
    );
  const align = !style.align ? own : style.align === 'right' || style.align === 'center' ? style.align : 'left'; // prettier-ignore
  const indent = align === 'center' ? 0 : (style.indent ?? 0) * INDENT;
  const icon = cell.mark?.icon;
  // The icon is on the left, and the text keeps clear of it.
  const beside = icon ? ICON_ROOM : 0;
  const pill = palette.forced() ? undefined : cell.mark?.pill;
  // The color goes on a little on both sides of the words.
  const pad = PAD + (pill ? PILL : 0);
  const room = w - pad * 2 - indent - beside;
  const wrap = style.wrap && cell.kind === 'text';
  // As many whole lines as the row has room for, and one at least.
  const most = Math.max(1, Math.floor((h - PAD_Y * 2 + 2) / tall));
  // In a row of one line there is nothing to wrap to, so the words run on as they do without it.
  const wraps = wrap && most > 1;
  const runs = cell.words;
  let parts = wraps && runs ? wrapRuns(ctx, runs, style, look, room).slice(0, most) : [];
  let lines = wraps ? (runs ? parts.map(textOf) : wrapLines(ctx, font, cell.text, room).slice(0, most)) : []; // prettier-ignore
  let text = cell.text.includes('\n') ? cell.text.replace(/\n/g, ' ') : cell.text;
  // Measuring costs about as much as drawing, so text that is sure to fit is not measured.
  let size = lines.length > 1 || text.length * pixels < room ? 0 : runs ? lengthOf(ctx, piecesOf(runs, style, look)) : textWidth(ctx, font, text); // prettier-ignore
  // A column that holds a number in another program holds it here too: with less space beside it, and
  // then with its digits a little closer together.
  const widest = w - 2 - indent - beside;
  let tight = 0;
  if (size > room) {
    const isNumber = cell.kind === 'number';
    const shorter = isNumber && size <= widest ? null : cell.shorter?.find((one) => textWidth(ctx, font, one) <= room); // prettier-ignore
    if (shorter) size = textWidth(ctx, font, (text = shorter));
    else if (isNumber && size * NARROWEST <= widest) size = Math.min(size, (tight = widest));
  }
  let clip = false;
  let right = x + w;
  if (text && size > room && !tight) {
    if (cell.kind === 'number') {
      // Part of a number would read as another number, so none of it is shown.
      const hash = textWidth(ctx, font, '#');
      text = '#'.repeat(Math.max(1, Math.floor(room / hash)));
      size = hash * text.length;
      clip = size > room;
    } else {
      let end = col;
      let space = room;
      if (cell.kind === 'text' && align === 'left' && !wraps && !merged && !button && !pill)
        while (
          space < size &&
          end < view.cols.count &&
          !isFilled(sheet.cell(row, end + 1)) &&
          !hasCheck(sheet.cell(row, end + 1)) &&
          !(merges.ranges.length && merges.at({ row, col: end + 1 }))
        )
          space += view.cols.sizeOf(++end);
      clip = space < size;
      const line = 1 / ratio;
      // The grid lines under the words would cross them out. Each takes the colour of the cell it ends.
      for (let c = col; c < end && (sheet.gridlines?.() ?? true); c++) {
        const edge = view.cols.end(c) - pane.dx;
        if (edge > x + PAD + beside + indent + size + 2) break;
        const [here, next] = [c, c + 1].map((n) => {
          const view = n === col ? cell : sheet.cell(row, n);
          return view ? shownStyle(view, look) : {};
        }) as [CellStyle, CellStyle];
        // A border is meant to be there, and stays.
        if (here.border?.right || next.border?.left) continue;
        setColor(ctx, palette.cell(here.fill ?? 'surface'));
        ctx.fillRect(Math.round(edge * ratio) / ratio - line, y + line, line, h - 3 * line);
      }
      right = (merged || button ? x + w : view.cols.end(end) - pane.dx) - 2 * line;
    }
  }
  if (lines.length < 2) {
    lines = [text];
    if (runs) parts = [runs.map((run) => ({ ...run, text: run.text.replace(/\n/g, ' ') }))];
  }
  const block = tall * lines.length;
  // Wide text is cut at the last cell it runs into, and tall text at its tint row.
  const cut = (clip && cell.kind !== 'number') || block > h;
  if (cut) {
    ctx.save();
    ctx.beginPath();
    ctx.rect(x, y, right - x, h);
    ctx.clip();
  }
  setFont(ctx, font);
  const tint = cell.color ?? style.color;
  const inkOf = (tint: string | undefined) => {
    const plain = palette.ink(tint ?? 'text', style.fill ?? 'surface');
    // A fill that is the same in both themes, or that a rule mixed, may not suit the theme's own text.
    const fixed = style.fill?.startsWith('#') && !tint?.startsWith('#');
    const behind = (cell.mark?.scale || fixed) && fillOf(cell, style, palette);
    return behind ? textOn(behind, plain, [palette.cell('text'), palette.cell('surface')]) : plain;
  };
  const ink = pill ? palette.cell('text') : inkOf(cell.kind === 'error' ? 'danger' : tint);
  setColor(ctx, ink);
  // Text too long for its cell shows its beginning.
  const side = clip ? 'left' : align;
  setAlign(ctx, side);
  const at = tight ? (side === 'left' ? x + 1 + beside + indent : side === 'right' ? x + w - 1 - indent : x + (w + beside) / 2) : side === 'right' ? x + w - pad - indent : side === 'center' ? x + (w + beside) / 2 : x + pad + beside + indent; // prettier-ignore
  const top = style.vertical === 'top' ? y + PAD_Y : style.vertical === 'middle' ? y + (h - block) / 2 : y + h - block - PAD_Y; // prettier-ignore
  if (icon && w > ICON) {
    drawIcon(ctx, icon, { x: x + PAD - 1, y: top + (tall - ICON) / 2 }, (c) => palette.cell(c));
    lift();
    setFont(ctx, font);
    setAlign(ctx, side);
    setColor(ctx, ink);
  }
  if (pill) {
    const long = Math.min(
      room,
      Math.max(
        ...lines.map((one, i) =>
          parts[i] ? lengthOf(ctx, piecesOf(parts[i]!, style, look)) : textWidth(ctx, font, one),
        ),
      ),
    );
    const from = side === 'right' ? at - long : side === 'center' ? at - long / 2 : at;
    const high = Math.min(block, h - 4) + 2;
    ctx.beginPath();
    ctx.roundRect(from - PILL, Math.max(y + 1, top - 1), long + PILL * 2, high, Math.min(10, high / 2)); // prettier-ignore
    setColor(ctx, blend(palette.cell('surface'), HUES[pill], TINT));
    ctx.fill();
    setFont(ctx, font);
    setColor(ctx, ink);
  }
  lines.forEach((words, i) => {
    const middle = top + tall * (i + 0.5) + 0.5;
    if (parts[i]) {
      const pieces = piecesOf(parts[i]!, style, look);
      const long = lengthOf(ctx, pieces);
      let from = side === 'right' ? at - long : side === 'center' ? at - long / 2 : at;
      setAlign(ctx, 'left');
      for (const { text, look: own, style: dress, font } of pieces) {
        const wide = textWidth(ctx, font, text);
        setFont(ctx, font);
        setColor(ctx, own.color || own.link ? inkOf(dress.color) : ink);
        ctx.fillText(text, Math.round(from * ratio) / ratio, middle);
        if (dress.underline) ctx.fillRect(from, Math.round((middle + pixels * 0.45) * ratio) / ratio, wide, 1); // prettier-ignore
        if (dress.strike) ctx.fillRect(from, Math.round(middle * ratio) / ratio, wide, 1);
        // Only what shows can be pressed.
        const [x0, x1] = [Math.max(from, x, pane.x), Math.min(from + wide, right, pane.x + pane.width)]; // prettier-ignore
        const [y0, y1] = [Math.max(middle - tall / 2, y, pane.y), Math.min(middle + tall / 2, y + h, pane.y + pane.height)]; // prettier-ignore
        if (own.link && x1 > x0 && y1 > y0)
          scene.links?.push({ cell: { row, col }, link: own.link, x: x0, y: y0, width: x1 - x0, height: y1 - y0 }); // prettier-ignore
        from += wide;
      }
      return;
    }
    if (tight) ctx.fillText(words, at, middle, tight);
    else ctx.fillText(words, Math.round(at * ratio) / ratio, middle);
    if (!style.underline && !style.strike) return;
    const long = textWidth(ctx, font, words);
    setFont(ctx, font);
    const from = side === 'right' ? at - long : side === 'center' ? at - long / 2 : at;
    if (style.underline) ctx.fillRect(from, Math.round((middle + pixels * 0.45) * ratio) / ratio, long, 1); // prettier-ignore
    if (style.strike) ctx.fillRect(from, Math.round(middle * ratio) / ratio, long, 1);
  });
  if (cut) {
    ctx.restore();
    lift();
  }
  if (button) paintButton(scene, box, header.filtered, palette.cell('text-muted'));
}

function frameOf({ ctx, view, palette, ratio, state }: Scene): GridFrame {
  const color = (value: string) => palette.color(value);
  const within: GridFrame['within'] = (range, draw) => {
    for (const pane of view.panes) {
      if (!pane.cells || !intersect(range, pane.cells)) continue;
      const r = view.rectIn(pane, range);
      // Hidden rows and columns have nothing to mark.
      if (r.width <= 0 || r.height <= 0) continue;
      // A whole column is millions of pixels tall; far beyond the pane it makes no difference.
      const [x0, y0] = [Math.max(r.x, pane.x - 50), Math.max(r.y, pane.y - 50)];
      const x1 = Math.min(r.x + r.width, pane.x + pane.width + 50);
      const y1 = Math.min(r.y + r.height, pane.y + pane.height + 50);
      ctx.save();
      clipTo(ctx, pane);
      draw({ x: x0, y: y0, width: x1 - x0, height: y1 - y0 }, pane);
      ctx.restore();
    }
  };
  return {
    ctx,
    view,
    color,
    within,
    outline(range, { color: value, width = 2, dashed = false, tint = 0 }) {
      within(range, (r) => {
        if (tint) {
          ctx.globalAlpha = tint;
          ctx.fillStyle = color(value);
          ctx.fillRect(r.x, r.y, r.width, r.height);
          ctx.globalAlpha = 1;
        }
        ctx.strokeStyle = color(value);
        ctx.lineWidth = width;
        ctx.setLineDash(dashed ? [4, 3] : []);
        const line = 1 / ratio;
        // On the grid lines, but a first row or column keeps its line clear of the headers.
        const x = Math.max(r.x - line, r.x >= view.headerWidth ? view.headerWidth - line : r.x) + width / 2; // prettier-ignore
        const y = Math.max(r.y - line, r.y >= view.headerHeight ? view.headerHeight - line : r.y) + width / 2; // prettier-ignore
        ctx.strokeRect(x, y, r.x + r.width - x - width / 2, r.y + r.height - y - width / 2);
      });
    },
    mark(cell, value, corner = 'top-right') {
      within(state.merges.area(cell), (r) => {
        const right = corner === 'top-right';
        const x = right ? r.x + r.width : r.x;
        ctx.fillStyle = color(value);
        ctx.beginPath();
        ctx.moveTo(x, r.y);
        ctx.lineTo(x + (right ? -7 : 7), r.y);
        ctx.lineTo(x, r.y + 7);
        ctx.fill();
      });
    },
  };
}

function paintSelection(
  { ctx, sheet, state, palette, focused, view, readOnly }: Scene,
  frame: GridFrame,
): void {
  const { selection, edit, copied, painting, filling, moving, merges } = state;
  const accent = 'var(--color-accent)';
  const { active, ranges } = selection;
  const area = merges.area(active);
  ctx.fillStyle = palette.color(accent);
  for (const range of ranges) {
    if (merges.isOne(range)) continue;
    frame.within(range, (r, pane) => {
      ctx.globalAlpha = 0.1;
      ctx.beginPath();
      ctx.rect(r.x, r.y, r.width, r.height);
      if (contains(range, active.row, active.col)) {
        const a = view.rectIn(pane, area);
        ctx.rect(a.x, a.y, a.width, a.height);
      }
      ctx.fill('evenodd');
    });
  }
  // The formula may be another sheet's. Then only what names this sheet is on it.
  const { asker } = state;
  const typed = (asker?.state ?? state).edit?.text ?? '';
  const read = rangesRead(typed, sheet.name, (n) => (!asker && sheet.resolveName?.(n)) || null);
  const colors = typed ? refOrder(typed, asker?.sheet ?? sheet) : new Map<string, number>();
  for (const { key, range, token } of read)
    if (!asker || token.sheet !== undefined)
      frame.outline(merges.isOne(range) ? merges.grow(range) : range, {
        color: refColor(colors.get(key) ?? 0),
        width: 1.5,
        tint: 0.08,
      });

  // Over the selection, which is on the same cells right after a copy: its gaps show the sheet.
  const outlineCopied = () => {
    for (const range of painting ? [painting.range] : (copied?.ranges ?? [])) {
      frame.outline(range, { color: 'var(--color-surface)' });
      frame.outline(range, { color: accent, dashed: true });
    }
  };
  const now = last(selection);
  if (!edit) {
    const color = focused ? accent : 'var(--color-text-faint)';
    if (ranges.length === 1) frame.outline(now, { color });
    if (ranges.length > 1 || !merges.isOne(now)) frame.outline(area, { color, width: ranges.length > 1 ? 2 : 1 }); // prettier-ignore
    const going = filling ?? moving;
    if (going) frame.outline(going, { color: accent, width: 1.5, dashed: true });
    outlineCopied();
    const handle = !readOnly && handleRect(view, state);
    if (handle) {
      ctx.fillStyle = palette.color('var(--color-surface)');
      ctx.fillRect(handle.x - 1, handle.y - 1, HANDLE + 2, HANDLE + 2);
      ctx.fillStyle = palette.color(color);
      ctx.fillRect(handle.x, handle.y, HANDLE, HANDLE);
    }
  } else {
    outlineCopied();
    if (edit.place === 'bar') frame.outline(merges.area(edit.cell), { color: accent });
  }
}

/** The colour of each reference by key, in the same order as the formula bar gives them. */
function refOrder(text: string, sheet: SheetSource): Map<string, number> {
  const order = new Map<string, number>();
  // References to other sheets take a colour too, so the ones here match the formula's text.
  for (const { key } of rangesRead(text, sheet.name, (n) => sheet.resolveName?.(n) ?? null, true))
    order.set(key, order.size);
  return order;
}

/** Whether a place is on the outline of the selection, by which its cells can be dragged. */
export function onOutline(view: Viewport, range: Range, x: number, y: number): boolean {
  const { zone, cell } = view.hit(x, y);
  if (zone !== 'cell' || !contains(range, cell.row, cell.col)) return false;
  const r = view.cellRect(cell);
  // A low or narrow cell keeps most of itself to click on.
  const reach = (size: number) => Math.min(EDGE, size / 6);
  const [across, down] = [reach(r.width), reach(r.height)];
  return (
    (cell.col === range.left && x - r.x <= across) ||
    (cell.col === range.right && r.x + r.width - x <= across) ||
    (cell.row === range.top && y - r.y <= down) ||
    (cell.row === range.bottom && r.y + r.height - y <= down)
  );
}
const EDGE = 4;

/** Where the fill handle is, or null when it is out of sight or there are several ranges. */
export function handleRect(view: Viewport, state: GridState): Rect | null {
  const { selection, edit, asker } = state;
  if (edit || asker || selection.ranges.length !== 1) return null;
  const r = last(selection);
  const whole = [coversRows(r, state), coversCols(r, state)];
  if (whole[0] && whole[1]) return null;
  // On whole rows and columns it sits by the headers, where it can be reached.
  const corner = {
    row: whole[1] ? (view.main.cells?.top ?? 1) : r.bottom,
    col: whole[0] ? (view.main.cells?.left ?? 1) : r.right,
  };
  const cell = view.cellRect(corner);
  const seen = view.visibleRect(single(corner));
  const x = whole[0] ? view.headerWidth : cell.x + cell.width - HANDLE + 2;
  const y = whole[1] ? view.headerHeight : cell.y + cell.height - HANDLE + 2;
  if (!seen || x > view.width || y > view.height) return null;
  if (!whole[0] && seen.x + seen.width < cell.x + cell.width - 1) return null;
  if (!whole[1] && seen.y + seen.height < cell.y + cell.height - 1) return null;
  return { x, y, width: HANDLE, height: HANDLE };
}

function paintHeaders({ ctx, view, state, palette, ratio, focused }: Scene): void {
  const { headerWidth: hw, headerHeight: hh, width, height, rows, cols } = view;
  // The outline is outside the numbers and letters.
  const { width: ow, height: oh } = view.outline;
  const c = (token: string) => palette.color(`var(--color-${token})`);
  const line = 1 / ratio;
  const snap = (v: number) => Math.round(v * ratio) / ratio - line;
  ctx.fillStyle = c('surface-sunken');
  ctx.fillRect(0, 0, width, hh);
  ctx.fillRect(0, 0, hw, height);
  ctx.textAlign = 'center';
  const font = `450 12px ${FONT}`;
  const strong = `600 12px ${FONT}`;
  const { ranges } = state.selection;
  lift();

  const strip = (isCol: boolean, pane: Pane, cells: Range) => {
    const axis = isCol ? cols : rows;
    const [from, to] = isCol ? [cells.left, cells.right] : [cells.top, cells.bottom];
    ctx.save();
    clipTo(ctx, isCol ? { x: pane.x, y: oh, width: pane.width, height: hh - oh } : { x: ow, y: pane.y, width: hw - ow, height: pane.height }); // prettier-ignore
    for (let i = from; i <= to; i++) {
      const size = axis.sizeOf(i);
      const at = axis.start(i) - (isCol ? pane.dx : pane.dy);
      const hidden = axis.sizeOf(i + 1) === 0 && i < axis.count;
      if (!size) continue;
      const inside = ranges.filter((r) => (isCol ? i >= r.left && i <= r.right : i >= r.top && i <= r.bottom)); // prettier-ignore
      const whole = inside.some((r) => (isCol ? coversCols(r, state) : coversRows(r, state)));
      if (inside.length) {
        ctx.fillStyle = c(whole && focused ? 'accent' : focused ? 'accent-soft' : 'surface-active');
        if (isCol) ctx.fillRect(at, oh, size, hh - oh);
        else ctx.fillRect(ow, at, hw - ow, size);
      }
      ctx.fillStyle = c(hidden ? 'text-muted' : 'border');
      const edge = snap(at + size);
      const thick = hidden ? 2 : line;
      if (isCol)
        ctx.fillRect(
          edge - thick + line,
          oh + (hidden ? 0 : 5),
          thick,
          hh - oh - (hidden ? 0 : 10),
        );
      else ctx.fillRect(ow, edge - thick + line, hw - ow, thick);
      const f = inside.length ? strong : font;
      setFont(ctx, f);
      ctx.fillStyle = c(whole && focused ? 'accent-text' : inside.length ? 'text' : 'text-muted');
      if (isCol) ctx.fillText(colName(i), at + size / 2, (oh + hh) / 2 + 0.5);
      else ctx.fillText(String(i), (ow + hw) / 2, at + size / 2 + 0.5);
    }
    ctx.restore();
    lift();
  };
  const across = view.frozen.cols ? 2 : 1;
  view.panes.forEach((pane, i) => {
    if (pane.cells && i < across) strip(true, pane, pane.cells);
    if (pane.cells && i % across === 0) strip(false, pane, pane.cells);
  });

  if (ow || oh) paintOutline(ctx, view, c, line);
  ctx.fillStyle = c('surface-sunken');
  ctx.fillRect(ow, oh, hw - ow, hh - oh);
  ctx.fillStyle = c('border-strong');
  ctx.fillRect(0, hh - line, width, line);
  ctx.fillRect(hw - line, 0, line, height);
  // Frozen panes end in a stronger line, so it is clear what stays.
  if (view.frozen.cols) ctx.fillRect(view.left - line, 0, line, height);
  if (view.frozen.rows) ctx.fillRect(0, view.top - line, width, line);
}

/** The side of a group's button. */
const BUTTON = 13;

/** The groups beside the headers: a line along each, the button that closes it, and one for each level. */
function paintOutline(
  ctx: CanvasRenderingContext2D,
  view: Viewport,
  c: (token: string) => string,
  line: number,
): void {
  const { headerWidth: hw, headerHeight: hh, outline, rows, cols } = view;
  const middle = (level: number) => Math.round((level - 0.5) * LANE);
  /** `x` and `y` are its middle. */
  const button = (x: number, y: number, draw: () => void) => {
    const [left, top] = [Math.round(x - BUTTON / 2), Math.round(y - BUTTON / 2)];
    ctx.fillStyle = c('border-strong');
    ctx.fillRect(left, top, BUTTON, BUTTON);
    ctx.fillStyle = c('surface');
    ctx.fillRect(left + line, top + line, BUTTON - 2 * line, BUTTON - 2 * line);
    ctx.fillStyle = c('text-muted');
    draw();
  };
  const along = (isCol: boolean, pane: Pane, cells: Range) => {
    const axis = isCol ? cols : rows;
    const [from, to, shift] = isCol ? [cells.left, cells.right, pane.dx] : [cells.top, cells.bottom, pane.dy]; // prettier-ignore
    ctx.save();
    clipTo(ctx, isCol ? { x: pane.x, y: 0, width: pane.width, height: outline.height } : { x: 0, y: pane.y, width: outline.width, height: pane.height }); // prettier-ignore
    // From one place along the lines to another, `off` from the middle of the lane.
    const bar = (lane: number, off: number, start: number, end: number, thick: number) => {
      if (isCol) ctx.fillRect(start, lane + off, end - start, thick);
      else ctx.fillRect(lane + off, start, thick, end - start);
    };
    for (const group of axis.groups) {
      const lane = middle(group.level);
      const at = axis.buttonOf(group);
      const inView = at !== null && at >= from && at <= to;
      if (!group.closed && group.from <= to && group.to >= from) {
        const before = at !== null && at < group.from;
        const centre = at === null ? 0 : axis.start(at) + axis.sizeOf(at) / 2;
        const start = (before ? centre : axis.start(group.from)) - shift;
        const end = (at === null || before ? axis.end(group.to) : centre) - shift;
        // Up to the button, with a foot at the other end.
        ctx.fillStyle = c('text-muted');
        bar(lane, -1, start + (before ? 0 : 3), end - (before ? 3 : 0), 1);
        const foot = before ? end - 4 : start + 3;
        bar(lane, -1, foot, foot + 1, 5);
      }
      if (!inView) continue;
      const place = axis.start(at) - shift + axis.sizeOf(at) / 2;
      const [x, y] = isCol ? [place, lane] : [lane, place];
      button(x, y, () => {
        const [mx, my] = [Math.round(x - 0.5), Math.round(y - 0.5)];
        ctx.fillRect(mx - 3, my, 7, 1);
        if (group.closed) ctx.fillRect(mx, my - 3, 1, 7);
      });
    }
    ctx.restore();
  };
  const across = view.frozen.cols ? 2 : 1;
  ctx.fillStyle = c('surface-sunken');
  ctx.fillRect(0, 0, outline.width, view.height);
  ctx.fillRect(0, 0, view.width, outline.height);
  view.panes.forEach((pane, i) => {
    if (pane.cells && outline.height && i < across) along(true, pane, pane.cells);
    if (pane.cells && outline.width && i % across === 0) along(false, pane, pane.cells);
  });
  // The corner covers what scrolls under it.
  ctx.fillStyle = c('surface-sunken');
  ctx.fillRect(0, 0, outline.width, hh);
  ctx.fillRect(0, 0, hw, outline.height);
  setFont(ctx, `500 10px ${FONT}`);
  ctx.textAlign = 'center';
  for (const [depth, isCol] of [[cols.depth, true], [rows.depth, false]] as const)
    for (let level = 1; depth && level <= depth + 1; level++) {
      const lane = middle(level);
      const [x, y] = isCol ? [(outline.width + hw) / 2, lane] : [lane, (outline.height + hh) / 2];
      button(x, y, () => ctx.fillText(String(level), x, y + 0.5));
    }
} // prettier-ignore
