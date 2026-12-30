// What a person does with cells that are out of sight. The grid reads cells as if all of them were there,
// and here only those in sight are, so the rest is fetched before the grid acts on it.
import { useCallback, useEffect, useRef, type ClipboardEvent, type KeyboardEvent } from 'react';
import type { Direction, GridController, Range, Selection } from '@sheet-canvas/grid';
import type { LiveSheet } from '../src/live/LiveSheet';
import type { RemoteBook } from './RemoteBook';
import { areThere } from './sources';

const ARROWS: Record<string, Direction> = {
  ArrowUp: 'up',
  ArrowDown: 'down',
  ArrowLeft: 'left',
  ArrowRight: 'right',
};

const selected = (grid: GridController): Range => grid.state.selection.ranges.at(-1)!;

/** The handlers for the element around the grid. `say` tells the person why nothing was copied. */
export function useFar(
  grid: GridController,
  sheet: LiveSheet,
  id: string,
  book: RemoteBook,
  say: (what: string | null) => void,
) {
  const there = useCallback((range: Range) => areThere(sheet, id, book, range), [sheet, id, book]);
  /** What waits for its cells. */
  const waiting = useRef<{ range: Range; from: Selection; act: () => void } | null>(null);

  // What is selected is fetched before anyone copies it, and kept fresh.
  useEffect(() => {
    const look = () => {
      const range = selected(grid);
      if (range.top !== range.bottom || range.left !== range.right) there(range);
      const { current } = waiting;
      if (!current) return;
      // Whoever selected something else meanwhile is done with it.
      const moved = grid.state.selection !== current.from;
      if (!moved && !there(current.range)) return;
      waiting.current = null;
      if (moved) return;
      current.act();
    };
    const stops = [grid.subscribe(look), book.subscribe(look)];
    look();
    return () => stops.forEach((stop) => stop());
  }, [grid, book, there]);

  const onKeyDownCapture = (e: KeyboardEvent) => {
    waiting.current = null;
    const used = sheet.used();
    if (!(e.ctrlKey || e.metaKey) || e.altKey || !used) return;
    const dir = ARROWS[e.key];
    const all = e.key.toLowerCase() === 'a' && !e.shiftKey;
    if (!dir && !all) return;
    const extend = e.shiftKey;
    const { active, head } = grid.state.selection;
    const from = extend ? head : active;
    const range = { ...used };
    if (dir === 'up' || dir === 'down') range.left = range.right = from.col;
    else if (dir) range.top = range.bottom = from.row;
    const has = there(range);
    if (has) return;
    e.preventDefault();
    e.stopPropagation();
    const act = () => (dir ? grid.move(dir, { extend, far: true }) : grid.selectAll());
    if (has === false) waiting.current = { range, from: grid.state.selection, act };
    else if (!dir) grid.selectRange(used);
    else {
      // Too many to look through, so it goes to where the first or last of them can be.
      const axis = dir === 'up' || dir === 'down' ? 'row' : 'col';
      const [start, end] = axis === 'row' ? [used.top, used.bottom] : [used.left, used.right];
      const edges = dir === 'down' || dir === 'right' ? [start, end] : [end, start];
      const ahead = (edge: number) => (edges[0] === start ? edge > from[axis] : edge < from[axis]);
      const edge = edges.find(ahead);
      // Past them there is nothing to look through.
      if (edge === undefined) return act();
      const to = { ...from, [axis]: edge };
      if (extend) grid.extendTo(to);
      else grid.selectCell(to);
    }
  };

  const onCopyCapture = (e: ClipboardEvent) => {
    const has = there(selected(grid));
    say(null);
    if (has) return;
    // Never a copy with cells missing.
    e.preventDefault();
    e.stopPropagation();
    say(
      has === false
        ? 'Nothing was copied, as some of these cells are still on their way. Copy them again in a moment.'
        : 'These are too many cells to copy from here. Copy them in the canvas.',
    );
  };
  return { onKeyDownCapture, onCopyCapture, onCutCapture: onCopyCapture };
}
