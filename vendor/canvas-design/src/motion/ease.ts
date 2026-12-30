import type { Ease } from './timeline';

type Curve = readonly [number, number, number, number];

/** The eases every kit has. `hold` is not a curve: it stays until the end. */
export const EASES: Readonly<Record<string, Curve | 'hold'>> = {
  linear: [0, 0, 1, 1],
  in: [0.32, 0, 0.67, 0],
  out: [0.33, 1, 0.68, 1],
  'in-out': [0.65, 0, 0.35, 1],
  back: [0.34, 1.56, 0.64, 1],
  hold: 'hold',
};

const along = (a: number, b: number, s: number) => {
  const r = 1 - s;
  return 3 * r * r * s * a + 3 * r * s * s * b + s * s * s;
};

/**
 * How far along a change is when `part` of its time has gone. Only sums and products, which every
 * JavaScript engine rounds alike, so that a preview and an export agree.
 */
export function eased(ease: Ease, part: number, more: Readonly<Record<string, Ease>> = {}): number {
  if (part <= 0) return 0;
  if (part >= 1) return 1;
  let curve: Ease | undefined = ease;
  if (typeof curve === 'string') {
    curve = Object.hasOwn(more, curve) ? more[curve] : curve;
    if (typeof curve === 'string') curve = EASES[curve] ?? EASES['in-out'];
  }
  if (curve === 'hold') return 0;
  const [x1, y1, x2, y2] = curve as Curve;
  if (x1 === y1 && x2 === y2) return part;
  // x only grows along the curve, so halving finds the point. 30 times is closer than a pixel needs.
  let [from, to] = [0, 1];
  for (let i = 0; i < 30; i++) {
    const middle = (from + to) / 2;
    if (along(x1, x2, middle) < part) from = middle;
    else to = middle;
  }
  return along(y1, y2, (from + to) / 2);
}
