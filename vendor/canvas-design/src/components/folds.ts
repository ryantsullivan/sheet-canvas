import { useLayoutEffect, useState, type RefObject } from 'react';

/**
 * What the top bar gives up as it gets less room, in this order: the words on its buttons, the canvas's own
 * views with redo, the word "Saved", and last Export.
 */
const FOLDS = ['words', 'views', 'saved', 'export'] as const;
export type Fold = (typeof FOLDS)[number];
/** The bar folds until this much of the title shows. A longer one is cut before the buttons go. */
const TITLE = 200;
/** From "Saved" on the title gets shorter first, down to this. */
const SHORT = 88;

/**
 * Folds the top bar that `inside` is in, and says what is folded. It goes by what fits and not by the width of
 * the window, since titles and canvases differ. The styles hide what `data-fold` names.
 */
export function useFolds(inside: RefObject<HTMLElement | null>): readonly Fold[] {
  const [folds, setFolds] = useState(0);
  useLayoutEffect(() => {
    const bar = inside.current?.closest<HTMLElement>('.dc-topbar');
    if (!bar) return;
    const actions = bar.querySelector<HTMLElement>('.dc-topbar-actions');
    const start = actions?.previousElementSibling as HTMLElement | null;
    const fits = (least: number) => {
      const title = bar.querySelector<HTMLElement>('.dc-title-field, [data-bar-title]');
      return (
        bar.scrollWidth <= bar.clientWidth &&
        (!start || start.scrollWidth <= start.clientWidth + 1) &&
        // Both are rounded, each its own way.
        (!title || title.clientWidth + 1 >= Math.min(title.scrollWidth, least))
      );
    };
    const fold = () => {
      // The buttons stay where they are while the title is retyped.
      const typing = document.activeElement?.matches('.dc-title-field, .dc-topbar input');
      if (typing && bar.scrollWidth <= bar.clientWidth) return;
      let n = 0;
      for (; n < FOLDS.length; n++) {
        bar.dataset.fold = FOLDS.slice(0, n).join(' ');
        if (fits(n < FOLDS.indexOf('saved') ? TITLE : SHORT)) break;
      }
      bar.dataset.fold = FOLDS.slice(0, n).join(' ');
      setFolds(n);
    };
    fold();
    // Only the bar, as what is in it changes size by folding. The fonts change it too.
    const sizes = new ResizeObserver(fold);
    sizes.observe(bar);
    void document.fonts?.ready.then(() => bar.isConnected && fold());
    const words = new MutationObserver(fold);
    words.observe(bar, { childList: true, characterData: true, subtree: true });
    return () => {
      sizes.disconnect();
      words.disconnect();
    };
  }, [inside]);
  return FOLDS.slice(0, folds);
}
