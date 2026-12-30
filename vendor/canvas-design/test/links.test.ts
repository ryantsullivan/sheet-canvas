import { expect, test } from 'vitest';
import { saysLoss, saysUnknown, saysUnread, saysUse, type Usage } from '../src/patterns/links';

const words: Record<string, [string, string]> = {
  deck: ['deck', 'decks'],
  doc: ['document', 'documents'],
};
const kindOf = (id: string) => ({ one: words[id]![0], many: words[id]![1] });
const by = (...hows: ('shows' | 'copied' | 'links')[]): Usage => ({
  used: hows.map((how, i) => ({ path: `${i}`, title: `${i}`, places: [{ how }] })),
  unread: [],
});

test('a use is said with where it is and what it has', () => {
  expect(saysUse('deck', { how: 'shows', where: 'slide 4', part: 'Costs' })).toBe(
    'Deck, slide 4: shows “Costs”',
  );
  expect(saysUse('document', { how: 'links' })).toBe('Document: links to it');
  expect(saysUse('clip', { how: 'copied' })).toBe('Clip: has a copy of something in it');
  // A newer engine can say something that this page does not know.
  expect(saysUse('deck', { how: 'sings' as 'shows' })).toBe('Deck: uses it');
});

test('what could not be looked into is counted by kind', () => {
  const unread = [
    { kind: 'deck', count: 1 },
    { kind: 'doc', count: 1200 },
  ];
  expect(saysUnread({ used: [], unread }, kindOf)).toBe(
    '1 deck and 1,200 documents could not be looked into',
  );
  expect(saysUnread({ used: [], unread: [] }, kindOf)).toBeNull();
  expect(saysUnknown({ used: [], unread })).toBe('so it is not known whether they use it');
  expect(saysUnknown({ used: [], unread: unread.slice(0, 1) })).toBe(
    'so it is not known whether that one uses it',
  );
});

test('before a delete it is said what the others lose', () => {
  const file = { path: 'a', title: 'A', about: '' };
  const loss = (...hows: Parameters<typeof by>) => saysLoss(by(...hows), file);
  expect(loss('shows', 'links')).toBe(
    '“A” is used in 2 files. They show live blocks of it, which will be missing until it is put back.',
  );
  expect(loss('links')).toBe(
    '“A” is used in 1 file. Its links to it will lead nowhere until it is put back.',
  );
  expect(loss('copied', 'copied')).toContain('They keep their copies');
  expect(loss('copied')).toContain('It keeps its copy, which will not get newer.');
});
