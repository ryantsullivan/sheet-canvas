// Colors as a person looks for them: a hue in degrees, and how strong and bright it is, from 0 to 1.

export interface Hsv {
  h: number;
  s: number;
  v: number;
}

/** From `#rrggbb`. */
export function toHsv(hex: string): Hsv {
  const [r, g, b] = [1, 3, 5].map((at) => parseInt(hex.slice(at, at + 2), 16) / 255) as [
    number,
    number,
    number,
  ];
  const v = Math.max(r, g, b);
  const spread = v - Math.min(r, g, b);
  const turn = !spread
    ? 0
    : v === r
      ? ((g - b) / spread + 6) % 6
      : v === g
        ? (b - r) / spread + 2
        : (r - g) / spread + 4;
  return { h: turn * 60, s: v && spread / v, v };
}

export function fromHsv({ h, s, v }: Hsv): string {
  const part = (n: number) => {
    const k = (n + h / 60) % 6;
    const value = v - v * s * Math.max(0, Math.min(k, 4 - k, 1));
    return Math.round(value * 255)
      .toString(16)
      .padStart(2, '0');
  };
  return `#${part(5)}${part(3)}${part(1)}`;
}
