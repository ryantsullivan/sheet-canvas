import { describe, expect, it, test } from 'vitest';
import { homePage, outOfDate } from '../scripts/home-page.mjs';
import { ago, awaits, deletedOf, filesOf, kindsOf, type Listing } from '../src/patterns/listed';
import type { Ask } from '../src/patterns/AskClaude';

test('the home page in the engine is built from its sources', async () => {
  expect(await outOfDate(await homePage()), 'Run pnpm home:page and commit the result.').toEqual(
    [],
  );
});

const now = Date.UTC(2026, 5, 10, 12);
const HOUR = 3_600_000;
const listing: Listing = {
  kinds: [
    {
      kind: 'deck',
      one: 'deck',
      many: 'decks',
      canvas: 'deck-canvas',
      state: 'here',
      canBegin: true,
    },
    {
      kind: 'sheet',
      one: 'workbook',
      many: 'workbooks',
      canvas: 'sheet-canvas',
      state: 'stopped',
    },
    { kind: 'motion', one: 'clip', many: 'clips', canvas: 'motion-canvas', state: 'elsewhere' },
    { kind: 'doc', one: 'document', many: 'documents', canvas: 'doc-canvas', state: 'here' },
  ],
  files: [
    {
      kind: 'deck',
      path: 'a.deck',
      title: 'A',
      size: '7 slides',
      changed: now - 2 * HOUR,
      href: '/k/deck/?deck=a',
      cover: '/api/deck/cover?v=1',
      can: ['rename', 'delete'],
    },
    { kind: 'sheet', path: 'costs.sheet', title: 'costs', changed: now },
    { kind: 'motion', path: 'clips/one', title: ' ', changed: now },
    {
      kind: 'doc',
      path: 'README.md',
      title: 'Read me',
      changed: now,
      href: '/x',
      unopened: true,
    },
  ],
  deleted: [{ id: 'x', kind: 'deck', path: 'b.deck', title: 'B', at: now - HOUR }],
};

describe('what the engine answers', () => {
  it('becomes cards, and lines for what is out of the way', () => {
    const [deck, sheet, clip, doc] = filesOf(listing, now);
    expect(deck).toMatchObject({
      about: '7 slides, changed 2 h ago',
      can: ['rename', 'delete'],
      picture: '/api/deck/cover?v=1',
    });
    expect(deck!.ask).toBeUndefined();
    expect(sheet).toMatchObject({
      aside: 'Workbooks that need sheet-canvas',
      about: 'needs sheet-canvas',
      ask: expect.stringContaining('It needs the sheet-canvas plugin'),
      can: [],
    });
    expect(clip).toMatchObject({ title: 'clips/one', ask: 'Please open the clip `clips/one`.' });
    expect(clip!.aside).toBeUndefined();
    expect(doc!.aside).toBe('Other Markdown files');
  });

  it('takes only what nobody opened and nothing here can open for what was there before', () => {
    const [doc] = listing.files.slice(-1);
    const unread = { ...doc!, href: undefined, problem: 'It is not text.' };
    const unmade = (state: 'here' | 'elsewhere' | 'stopped') =>
      filesOf(
        { ...listing, kinds: listing.kinds.map((k) => ({ ...k, state })), files: [unread] },
        now,
      )[0]!.unmade;
    expect([unmade('here'), unmade('elsewhere'), unmade('stopped')]).toEqual([
      undefined,
      undefined,
      true,
    ]);
  });

  it('says which kinds can be made, and what was deleted', () => {
    expect(kindsOf(listing, { file: 'any', deck: 'slides' })).toMatchObject([
      { id: 'deck', make: true, icon: 'slides' },
      { id: 'sheet', make: false, icon: 'any' },
      { id: 'motion', make: false },
      { id: 'doc', make: false },
    ]);
    expect(deletedOf(listing, now)).toMatchObject([{ id: 'x', title: 'B', when: '1 h ago' }]);
  });

  it('is read often while an answer is on its way to the page', () => {
    const asked = (state: Ask['state'], there?: boolean) =>
      awaits({ ...listing, asks: [{ id: 'a', text: 'A plan', state, there }] });
    expect(awaits(listing)).toBe(false);
    expect([asked('waiting'), asked('seen')]).toEqual([true, true]);
    expect([asked('seen', true), asked('away'), asked('answered')]).toEqual([false, false, false]);
  });

  it('says when in few words', () => {
    expect(ago(now + 5000, now)).toBe('just now');
    expect(ago(now - 5 * 60_000, now)).toBe('5 min ago');
    expect(ago(Date.UTC(2025, 0, 5, 12), now)).toMatch(/2025/);
    expect(ago(Date.UTC(2026, 0, 5, 12), now)).not.toMatch(/2026/);
  });
});
