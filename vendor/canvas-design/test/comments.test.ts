import { expect, it } from 'vitest';
import { whoTalked } from '../src/patterns/comments';

it('names who took part in a thread, each once', () => {
  expect(whoTalked(['You', 'You'])).toBe('You');
  expect(whoTalked(['You', 'AI', 'You'])).toBe('You and AI');
  expect(whoTalked(['Ada', 'AI', 'You'])).toBe('Ada and 2 more');
});
