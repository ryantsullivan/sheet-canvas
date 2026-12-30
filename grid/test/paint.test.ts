import { expect, it } from 'vitest';
import { neededWidth } from '../src/paint';

it('a small chart keeps its width when a column is fitted', () => {
  const spark = { kind: 'line', values: [0, 1] };
  type Given = Parameters<typeof neededWidth>;
  const view = { text: '', mark: { spark } } as unknown as Given[1];
  // Nothing is measured for it.
  expect(neededWidth(null as unknown as Given[0], view, {} as Given[2])).toBe(96);
});
