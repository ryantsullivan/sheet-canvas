/** A colour by its hue in degrees, and how strong and how light it is from 0 to 1. */
export interface Hsv {
  h: number;
  s: number;
  v: number;
}

const HEX = /^#?([\da-f]{3}|[\da-f]{6})$/i;

/** The six signs of a hex colour, or null when it is none. */
export function sixOf(text: string): string | null {
  const own = HEX.exec(text.trim())?.[1]?.toLowerCase();
  if (!own) return null;
  return own.length === 3 ? [...own].map((c) => c + c).join('') : own;
}

/** `was` gives the hue and the strength that a grey or a black has no more. */
export function hsvOf(hex: string, was: Hsv = { h: 210, s: 0, v: 0 }): Hsv {
  const six = sixOf(hex);
  if (!six) return was;
  const [r, g, b] = [0, 2, 4].map((at) => parseInt(six.slice(at, at + 2), 16) / 255) as [
    number,
    number,
    number,
  ];
  const v = Math.max(r, g, b);
  const by = v - Math.min(r, g, b);
  if (v === 0) return { ...was, v };
  if (by === 0) return { h: was.h, s: 0, v };
  const h = v === r ? (g - b) / by : v === g ? (b - r) / by + 2 : (r - g) / by + 4;
  return { h: (h * 60 + 360) % 360, s: by / v, v };
}

export function hexOf({ h, s, v }: Hsv): string {
  const part = (n: number) => {
    const k = (n + h / 60) % 6;
    const one = v - v * s * Math.max(0, Math.min(k, 4 - k, 1));
    return Math.round(one * 255)
      .toString(16)
      .padStart(2, '0');
  };
  return `#${part(5)}${part(3)}${part(1)}`;
}
