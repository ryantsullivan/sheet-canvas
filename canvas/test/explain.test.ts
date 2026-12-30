import { expect, test } from 'vitest';
import { valueOf } from '../src/explain';

test('only a blank cell is called empty', () => {
  const address = 'Plan!B4';
  expect(valueOf({ address })).toBe('Empty');
  expect(valueOf({ address, shows: [''] })).toBe('Shows nothing');
  expect(valueOf({ address, shows: ['$12'] })).toBe('$12');
  expect(valueOf({ address, shows: ['', '2'], filled: 1 })).toBe('1 filled cell');
});
