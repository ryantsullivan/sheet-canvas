import { expect, it } from 'vitest';
import { placeAfter } from '../src/components/TextArea';

it('keeps a place in words that are changed around it', () => {
  expect(placeAfter('First', 'The First', 5)).toBe(9);
  expect(placeAfter('First', 'First one', 2)).toBe(2);
  expect(placeAfter('One two three', 'One three', 13)).toBe(9);
  expect(placeAfter('One two three', 'One three', 7)).toBe(5);
  expect(placeAfter('', 'New', 0)).toBe(0);
});
