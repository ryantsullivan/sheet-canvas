import { useEffect, useEffectEvent } from 'react';
import type { GridController } from '@sheet-canvas/grid';
import type { WorkbookState } from './workbook';
import type { Keeper } from './words';

/**
 * What is typed in an open cell when the page closes goes into the workbook. A formula may be half
 * written, and what the cell refuses can't go in, so those open again with the page. While the engine
 * is away the browser asks first, as this page is the only one that has the changes.
 */
export function useWordsKept(
  words: Keeper | undefined,
  { connection, unsent }: WorkbookState,
  typing: GridController | null,
  sheet: string | undefined,
): void {
  const leave = useEffectEvent(() => {
    const edit = typing?.state.edit;
    if (!edit || !sheet || edit.text === edit.original) return;
    const waits = edit.text.startsWith('=') || connection !== 'connected';
    if (waits || !typing.commit({ focus: false }))
      words?.set('cell', { sheet, ...edit.cell, text: edit.text });
  });
  // The browser can bring the page back as it was, with the cell still open.
  const back = useEffectEvent((e: PageTransitionEvent) => {
    if (e.persisted) words?.set('cell', undefined);
  });
  useEffect(() => {
    const [hide, show] = [() => leave(), (e: PageTransitionEvent) => back(e)];
    addEventListener('pagehide', hide);
    addEventListener('pageshow', show);
    return () => {
      removeEventListener('pagehide', hide);
      removeEventListener('pageshow', show);
    };
  }, []);

  const asks = connection === 'offline' && !!unsent;
  useEffect(() => {
    if (!asks) return;
    const ask = (e: BeforeUnloadEvent) => e.preventDefault();
    addEventListener('beforeunload', ask);
    return () => removeEventListener('beforeunload', ask);
  }, [asks]);
}
