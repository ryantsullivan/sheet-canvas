import { renderToStaticMarkup } from 'react-dom/server';
import { expect, test } from 'vitest';
import { csvOf } from '../src/csv';
import { plain, Said } from '../src/review/Said';

const drawn = (text: string) =>
  renderToStaticMarkup(<Said text={text} cite={(part) => part} />).replaceAll(
    ' class="sc-said-list"',
    '',
  );

test('lists, bold words and code show as such', () => {
  expect(drawn('**Costs** rose:\n- by `B4`\n- by 2 * 3\n\n1. Then *this*')).toBe(
    '<p><strong>Costs</strong> rose:</p><ul><li>by <code>B4</code></li><li>by 2 * 3</li></ul><ol><li>Then *this*</li></ol>',
  );
  expect(drawn('A - B, 2**3 and `')).toBe('<p>A - B, 2**3 and `</p>');
  expect(drawn('One\n\nTwo')).toBe('<p>One\n\nTwo</p>');
  expect(drawn('1. One\n\n2. Two\n\nWhy:\n3. Three')).toBe(
    '<ol><li>One</li><li>Two</li></ol><p>Why:</p><ol start="3"><li>Three</li></ol>',
  );
  expect(plain('**Costs** in `B4`')).toBe('Costs in B4');
});

test('a sheet as CSV has each cell as it shows', () => {
  const texts = [['Station', 'Revenue, all'], [null, '$1,150'], ['Say "hi"']];
  const sheet = {
    used: () => ({ top: 1, left: 1, bottom: 3, right: 2 }),
    cell: (row: number, col: number) => {
      const text = texts[row - 1]?.[col - 1];
      return text ? { text, kind: 'text' as const } : null;
    },
  };
  expect(csvOf(sheet)).toBe('Station,"Revenue, all"\r\n,"$1,150"\r\n"Say ""hi""",\r\n');
});
