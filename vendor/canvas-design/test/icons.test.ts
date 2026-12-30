import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import * as icons from '../src/icons';

// The names re-exported from lucide-react, as the source lists them.
const source = readFileSync(new URL('../src/icons.ts', import.meta.url), 'utf8');
const listed = /export \{([^}]*)\} from 'lucide-react';/
  .exec(source)![1]!
  .split(',')
  .map((s) => s.trim())
  .filter(Boolean);

describe('the icon set', () => {
  it('exports every listed icon as a component', () => {
    for (const name of listed) {
      const icon = (icons as Record<string, unknown>)[name];
      // lucide-react icons are forwardRef components: objects with a render function.
      expect(icon, name).toBeTypeOf('object');
      expect((icon as { render?: unknown }).render, name).toBeTypeOf('function');
    }
  });

  it('keeps the list in alphabetical order, so additions are easy to review', () => {
    expect(listed).toEqual([...listed].sort((a, b) => a.localeCompare(b)));
  });
});
