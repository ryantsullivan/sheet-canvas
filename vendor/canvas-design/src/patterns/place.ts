/**
 * The place in the file that the page was asked to open at, as `at` in its address: the id of a slide, a
 * range of cells or the slug of a heading. It is taken out of the address, so that the page opens where the
 * person was when it is loaded again. Null where none was asked for, and the second time.
 */
export const takePlace = (): string | null => takeFound().at;

/**
 * The place, with the words that a search found there, as `words` in the address. A canvas whose places can be
 * longer than the window goes on to the words themselves.
 */
export function takeFound(): { at: string | null; words: string | null } {
  const to = new URL(location.href);
  const [at, words] = [to.searchParams.get('at'), to.searchParams.get('words')];
  if (at === null && words === null) return { at, words };
  to.searchParams.delete('at');
  to.searchParams.delete('words');
  history.replaceState(history.state, '', to);
  return { at: at || null, words: words || null };
}

/** Marks some words of the page until the person goes on. */
export function pointOutWords(words: globalThis.Range): void {
  // An older browser only goes there.
  if (typeof Highlight === 'undefined') return;
  CSS.highlights.set('dc-found', new Highlight(words));
  const done = new AbortController();
  const gone = () => (CSS.highlights.delete('dc-found'), done.abort());
  for (const what of ['pointerdown', 'keydown'])
    addEventListener(what, gone, { signal: done.signal, capture: true });
}

/** Shows for a moment which place the page opened at, where nothing there can be selected as a whole. */
export function pointOut(place: HTMLElement): void {
  const color = getComputedStyle(place).getPropertyValue('--color-accent-soft');
  if (color) place.animate({ backgroundColor: [color, color, 'transparent'] }, { duration: 2500 });
}
