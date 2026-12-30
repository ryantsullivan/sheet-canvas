import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { buildTokensCss, flatten, tokens } from '../scripts/tokens.mjs';
import { CONTRAST_PAIRS, contrastRatio } from '../src/kit';

const css = readFileSync(new URL('../src/styles/tokens.css', import.meta.url), 'utf8');

describe('design tokens', () => {
  it('tokens.css is generated from the JSON (run `pnpm tokens`)', () => {
    expect(css).toBe(buildTokensCss());
  });

  it('both themes define the same colour roles', () => {
    const { light, dark } = tokens();
    expect(flatten(dark).map(([k]) => k)).toEqual(flatten(light).map(([k]) => k));
  });

  // WCAG 2.2 AA: 4.5:1 for text, 3:1 for focus rings and other non-text marks. The pairs live in
  // src/kit/contrast.ts so a brand kit is held to exactly the same list.
  for (const theme of ['light', 'dark'] as const) {
    const colors = Object.fromEntries(flatten(tokens()[theme])) as Record<string, string>;
    for (const { foreground, background, minimum } of CONTRAST_PAIRS) {
      it(`${theme}: ${foreground} on ${background} reaches ${minimum}:1`, () => {
        const ratio = contrastRatio(
          colors[`--color-${foreground}`]!,
          colors[`--color-${background}`]!,
        );
        expect(ratio).toBeGreaterThanOrEqual(minimum);
      });
    }
  }

  // Rule L7: the colors that content starts with do not look like the mark of the AI. The distance is
  // that of OKLab, times 100, where 15 is far enough to tell two marks apart at a glance.
  for (const theme of ['light', 'dark'] as const) {
    const colors = Object.fromEntries(flatten(tokens()[theme])) as Record<string, string>;
    for (const n of [1, 2, 3, 4, 5, 6]) {
      it(`${theme}: chart-${n} stands apart from the color of the AI`, () => {
        const [a, b] = [`chart-${n}`, 'claude'].map((name) => oklab(colors[`--color-${name}`]!));
        expect(100 * Math.hypot(...a!.map((value, at) => value - b![at]!))).toBeGreaterThan(15);
      });
    }
  }
});

function oklab(hex: string): number[] {
  const [r, g, b] = [1, 3, 5].map((at) => {
    const value = parseInt(hex.slice(at, at + 2), 16) / 255;
    return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;
  }) as [number, number, number];
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  return [
    0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
    1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
    0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
  ];
}
