import { expect, test } from 'vitest';
import { readNumber } from '../src/numbers';

test('commas stand between thousands, or before decimals where people write them so', () => {
  expect(readNumber('2,500', false)).toBe(2500);
  expect(readNumber(' -1,234.5 ', false)).toBe(-1234.5);
  expect(readNumber('2,5', false)).toBeNaN();
  expect(readNumber('2,5', true)).toBe(2.5);
  expect(readNumber('1.234,5', true)).toBe(1234.5);
  expect(readNumber('0.5', true)).toBe(0.5);
  expect(readNumber('', true)).toBeNaN();
  expect(readNumber('ten', true)).toBeNaN();
});
