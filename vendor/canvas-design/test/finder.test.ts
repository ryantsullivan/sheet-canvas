import { afterEach, expect, it, vi } from 'vitest';
import { fitOf, isHere, openedLast } from '../src/patterns/finder';
import { takeFound, takePlace } from '../src/patterns/place';
import type { HomeFile } from '../src/patterns/homeFiles';

const file = (title: string, more: Partial<HomeFile> = {}): HomeFile => ({
  path: `plans/${title.toLowerCase()}.md`,
  title,
  about: 'changed today',
  href: '/k/doc/?doc=x',
  ...more,
});

/** Stand on a page with this address, and read the one it has then. */
function standOn(address: string) {
  const at = new URL(address, 'http://127.0.0.1:4321');
  vi.stubGlobal('location', at);
  vi.stubGlobal('history', {
    state: null,
    replaceState: (_: unknown, __: string, to: URL) => (at.href = to.href),
  });
  return () => at.pathname + at.search;
}
afterEach(() => vi.unstubAllGlobals());

it('offers what was opened last, and only what can be opened', () => {
  const files = [
    file('Never'),
    file('Before', { opened: 1 }),
    file('Last', { opened: 3 }),
    file('Stopped', { opened: 4, href: undefined }),
    file('Between', { opened: 2 }),
  ];
  expect(openedLast(files, 2).map((f) => f.title)).toEqual(['Last', 'Between']);
});

it('finds a file by its title before one by its folder', () => {
  expect(fitOf(file('Harbour'), 'harb')).toBeGreaterThan(fitOf(file('Costs'), 'plans'));
  expect(fitOf(file('Costs'), 'harbour')).toBe(0);
});

it('knows the file that the page shows, however the canvas writes its address', () => {
  standOn('/k/doc/?doc=plans%2Fharbour.md&theme=dark');
  expect(isHere('/k/doc/?doc=doc:plans/harbour.md')).toBe(true);
  expect(isHere('/k/doc/?doc=doc:plans/harbour.md&at=dates&words=ship')).toBe(true);
  expect(isHere('/k/deck/?doc=doc:plans/harbour.md')).toBe(false);
  // A canvas with two kinds of file shows both at the address of either.
  standOn('/k/deck/?doc=doc:plans/harbour.md');
  expect(isHere('/k/doc/?doc=doc:plans/harbour.md')).toBe(true);
  expect(isHere('/k/doc/?doc=doc:plans/costs.md')).toBe(false);
  expect(isHere('/k/deck/?deck=deck:plans/harbour.md')).toBe(false);
});

it('takes the place out of the address the first time', () => {
  const address = standOn('/k/sheet/?sheet=costs.sheet&at=Costs%21A4%3AC4');
  expect(takePlace()).toBe('Costs!A4:C4');
  expect(address()).toBe('/k/sheet/?sheet=costs.sheet');
  expect(takePlace()).toBeNull();
  standOn('/k/doc/?doc=a.md&at=dates&words=the%20ship');
  expect(takeFound()).toEqual({ at: 'dates', words: 'the ship' });
  expect(takeFound()).toEqual({ at: null, words: null });
});
