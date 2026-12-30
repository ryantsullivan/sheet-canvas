import { describe, expect, it } from 'vitest';
import { hexOf, hsvOf, sixOf } from '../src/components/hsv';

describe('colours by hue', () => {
  it('goes there and back', () => {
    for (const hex of ['#2456c7', '#ff0000', '#00ff7f', '#abcdef', '#ffffff', '#010203', '#c7247e'])
      expect(hexOf(hsvOf(hex))).toBe(hex);
  });
  it('keeps the hue that a grey has not', () => {
    const was = { h: 300, s: 0.5, v: 0.5 };
    expect(hsvOf('#808080', was)).toMatchObject({ h: 300, s: 0 });
    expect(hsvOf('#000', was)).toEqual({ h: 300, s: 0.5, v: 0 });
  });
  it('reads three and six signs', () => {
    expect([sixOf('#FA0'), sixOf('2456c7'), sixOf('#12')]).toEqual(['ffaa00', '2456c7', null]);
  });
});
