// Addresses of this page that open a dashboard at one tile, and cells named as `'My sheet'!A1:B2`.
import { useCallback, useEffect, useState } from 'react';
import { cellName, parseRange, type Range, type SheetSource } from '@sheet-canvas/grid';
import type { BookName, SheetInfo } from './workbook';

export interface Link {
  sheet: string;
  tile: string;
}

/** What `#sheet=dashboard&tile=revenue` names. */
export function readLink(hash: string): Link | null {
  const asked = new URLSearchParams(hash.replace(/^#/, ''));
  const [sheet, tile] = [asked.get('sheet'), asked.get('tile')];
  return sheet && tile ? { sheet, tile } : null;
}

export function linkTo(sheet: string, tile: string): string {
  const url = new URL(location.href);
  url.hash = new URLSearchParams({ sheet, tile }).toString();
  return url.href;
}

/** The link that this page was opened with, or the last one that was followed in it. */
export function useLink(): [link: Link | null, used: () => void] {
  const [link, setLink] = useState(() => readLink(location.hash));
  useEffect(() => {
    // Out of the address once it is read, so that the same link can be followed again.
    if (link) history.replaceState(history.state, '', location.pathname + location.search);
  }, [link]);
  useEffect(() => {
    const follow = () => setLink(readLink(location.hash));
    addEventListener('hashchange', follow);
    return () => removeEventListener('hashchange', follow);
  }, []);
  return [link, useCallback(() => setLink(null), [])];
}

/** The place in the workbook that a cell's link names, such as `Plan!B4`, or null when it goes to the web. */
export const placeIn = (link: string): string | null =>
  link.startsWith('#') ? link.slice(1).replaceAll('%20', ' ') : null;

/** A cell's link as a person reads it. */
export const linkWords = (link: string): string =>
  placeIn(link) ?? link.replace(/^(?:https?:\/\/|mailto:)/, '').replace(/^([^/?#]+)\/$/, '$1');

const HOST = /^(?:[\p{L}\p{N}_-]+\.)+\p{L}{2,}(?::\d{1,5})?(?:[/?#]|$)/u;

/**
 * What a link that a person types opens, in words, or null when it is no address. The workbook reads it
 * again when it takes it (`typed` in `crates/sheet-model/src/link.rs`).
 */
export function opens(text: string, sheet: string, sheets: readonly SheetInfo[]): string | null {
  if (/^(?:https?:\/\/|mailto:)[^\s]/i.test(text)) return `Opens ${text}`;
  if (/^[\p{L}\p{N}._%+'-]+@[^@\s]+$/u.test(text) && HOST.test(text.split('@')[1]!))
    return `Writes to ${text}`;
  const place = text.replace(/^#/, '');
  const whole = place.includes('!') || !parseRange(place) ? place : inSheet(sheet, place);
  if (placeOf(whole, sheets))
    return `Goes to ${place.includes('!') ? place : `${place} on this sheet`}`;
  return HOST.test(text) ? `Opens https://${text}` : null;
}

/** Cells such as `A1:B2` as an address with their sheet's name. */
export const inSheet = (sheet: string, cells: string): string =>
  `'${sheet.replaceAll("'", "''")}'!${cells}`;

/** As a person writes it, with quotes only where the name needs them. */
export const referenceTo = (sheet: string, cells: string): string =>
  /^[A-Za-z_]\w*$/.test(sheet) && !/^[A-Za-z]{1,3}\d+$/.test(sheet)
    ? `${sheet}!${cells}`
    : inSheet(sheet, cells);

/** The same for one cell. */
export const addressOf = (sheet: string, cell: { row: number; col: number }): string =>
  inSheet(sheet, cellName(cell));

/**
 * Where a view leads that another file shows of this workbook: `chart:costs`, `tile:board/revenue`, a sheet,
 * a table, a name, or cells. Null when it is not there.
 */
export function viewed(
  view: string,
  sheets: readonly SheetInfo[],
  sheetOf: (id: string) => Pick<SheetSource, 'floats' | 'resolveName'>,
  names: readonly BookName[] = [],
): { sheet: string; range?: Range; tile?: string } | null {
  const cells = placeOf(view, sheets);
  if (cells) return cells;
  const [, kind, id = ''] = /^(chart|tile):(.*)$/.exec(view) ?? [];
  if (kind === 'tile') {
    const [board = '', tile = ''] = id.split(/\/(.*)/s);
    const own = sheets.find((s) => s.id === board) ?? named(board, sheets);
    return own && tile ? { sheet: own.id, tile } : null;
  }
  const mark = view.lastIndexOf('!');
  const on = mark > 0 ? named(view.slice(0, mark), sheets) : undefined;
  if (!kind) {
    // As in a formula, a sheet's own name goes before the workbook's, and only on that sheet. Its cells can
    // be on another sheet.
    const lower = (on ? view.slice(mark + 1) : view).toLowerCase();
    const same = names.filter(({ name }) => name.toLowerCase() === lower);
    const own = on && same.find(({ scope }) => scope === on.id);
    const whole = own ?? same.find(({ scope }) => scope === null) ?? (on ? undefined : same[0]);
    const cells = whole && placeOf(whole.refersTo, sheets);
    if (cells) return cells;
  }
  for (const { id: sheet } of sheets) {
    if (kind) {
      const at = sheetOf(sheet)
        .floats?.()
        .find((float) => float.id === id)?.cell;
      if (at) return { sheet, range: { top: at.row, left: at.col, bottom: at.row, right: at.col } };
      continue;
    }
    const range = sheetOf(sheet).resolveName?.(view);
    if (range) return { sheet, range };
  }
  const range = on && sheetOf(on.id).resolveName?.(view.slice(mark + 1));
  if (range) return { sheet: on.id, range };
  const own = named(view, sheets);
  return own ? { sheet: own.id } : null;
}

/** The sheet of this name, which can be in quotes. */
const named = (name: string, sheets: readonly SheetInfo[]): SheetInfo | undefined => {
  const plain = name
    .replace(/^'(.*)'$/s, '$1')
    .replaceAll("''", "'")
    .toLowerCase();
  return sheets.find((s) => s.name.toLowerCase() === plain);
};

/** The sheet and the cells that an address with a sheet's name means. */
export function placeOf(
  text: string,
  sheets: readonly SheetInfo[],
): { sheet: string; range: Range } | null {
  const mark = text.lastIndexOf('!');
  const sheet = named(text.slice(0, Math.max(mark, 0)), sheets);
  const range = parseRange(text.slice(mark + 1));
  return sheet && range ? { sheet: sheet.id, range } : null;
}
