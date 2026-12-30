import { describe, expect, it } from 'vitest';
import { fromHsv, toHsv } from '../src/hsv';

describe('colors chosen by eye', () => {
  it('come back as they were', () => {
    for (const color of [
      '#000000',
      '#ffffff',
      '#2456a6',
      '#ff0000',
      '#00ff80',
      '#7f7f7f',
      '#fedcba',
    ])
      expect(fromHsv(toHsv(color))).toBe(color);
  });

  it('know their hue', () => {
    expect(toHsv('#00ff00')).toEqual({ h: 120, s: 1, v: 1 });
    expect(fromHsv({ h: 360, s: 1, v: 1 })).toBe('#ff0000');
  });
});
